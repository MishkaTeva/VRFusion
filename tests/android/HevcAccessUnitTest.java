package com.vrfusion.tracker;

import java.io.ByteArrayOutputStream;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

public final class HevcAccessUnitTest {
    private static void check(boolean ok, String message) { if (!ok) throw new AssertionError(message); }
    private static byte[] nal(int type, int payload) {
        return new byte[] {0, 0, 0, 1, (byte)(type << 1), 1, (byte)payload, 0x55};
    }
    private static byte[] join(byte[]... nals) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        for (byte[] n : nals) b.write(n, 0, n.length);
        return b.toByteArray();
    }
    private static final class Record implements HevcAccessUnit.Sink {
        final List<byte[]> units = new ArrayList<>();
        final List<String> info = new ArrayList<>();
        int losses;
        final List<Integer> dolbyRpu = new ArrayList<>();
        @Override public void complete(byte[] data, int length, boolean idr, boolean headers, int hdr) {
            units.add(Arrays.copyOf(data, length));
            info.add(idr + ":" + headers + ":" + hdr);
        }
        @Override public void completeDolby(byte[] data,int length,boolean idr,boolean headers,int hdr,int rpu) {
            dolbyRpu.add(rpu); complete(data,length,idr,headers,hdr);
        }
        @Override public void lost() { losses++; }
    }
    private static void add(HevcAccessUnit a, byte[] nal) { a.accept(nal, 0, nal.length, 4, 0); }
    private static void verifyCraRecovery(byte[] aud, byte[] vps, byte[] sps, byte[] pps, byte[] p) {
        byte[] cra = nal(21, 0x80); // CRA is not an IDR, even with repeated parameter sets.
        for (int idrType : new int[]{19, 20}) {
            byte[] idr = nal(idrType, 0x80);
            HevcAccessUnit.Recovery state = new HevcAccessUnit.Recovery();
            List<String> decisions = new ArrayList<>();
            int[] flushes = {0};
            boolean[] timedOutFirstIdr = {false};
            HevcAccessUnit au = new HevcAccessUnit(256, new HevcAccessUnit.Sink() {
                @Override public void complete(byte[] data, int length, boolean isIdr, boolean headers, int hdr) {
                    boolean accepted = state.accept(isIdr, headers);
                    decisions.add(isIdr + ":" + headers + ":" + accepted);
                    if (accepted) {
                        if (!timedOutFirstIdr[0]) {
                            // Model the initial dequeueInputBuffer timeout: accept did not submit.
                            check(isIdr && headers && state.awaiting(), "accept alone must not initialize decoder");
                            check(!state.lost(false) && state.awaiting(), "initial timeout needs no flush");
                            timedOutFirstIdr[0] = true;
                        } else state.submitted(); // model successful input submission only
                    }
                }
                @Override public void lost() { if (state.lost(false)) flushes[0]++; }
            });
            add(au,vps); add(au,sps); add(au,pps); add(au,cra); add(au,aud);
            check(state.awaiting(), "CRA cannot initialize a fresh decoder");
            add(au,vps); add(au,sps); add(au,pps); add(au,idr); add(au,aud);
            check(timedOutFirstIdr[0] && state.awaiting(), "initial IDR timeout leaves decoder awaiting");
            add(au,vps); add(au,sps); add(au,pps); add(au,cra); add(au,aud);
            add(au,p); add(au,aud);
            check(state.awaiting(), "CRA and P cannot recover initial timeout");
            add(au,vps); add(au,sps); add(au,pps); add(au,idr); add(au,aud);
            check(!state.awaiting(), "next complete IDR with successful submission initializes decoder");
            add(au,vps); add(au,sps); add(au,pps); add(au,cra); add(au,aud);
            check(!state.awaiting(), "CRA is allowed in a healthy stream");
            au.lostNal();
            check(state.awaiting() && flushes[0] == 1, "loss revokes healthy stream");
            add(au,vps); add(au,sps); add(au,pps); add(au,cra); add(au,aud);
            check(state.awaiting(), "CRA with full config cannot recover after loss");
            add(au,idr); add(au,aud);
            check(state.awaiting(), "IDR without repeated config cannot recover");
            // Adjacent incomplete AUs must not pool their parameter sets.
            byte[][] config = {vps, sps, pps};
            for (int missing = 0; missing < config.length; missing++) {
                for (int i = 0; i < config.length; i++) {
                    if (i != missing) add(au, config[i]);
                }
                add(au,idr); add(au,aud);
                check(state.awaiting(), "IDR recovered without parameter set " + (32 + missing));
            }
            add(au,vps); add(au,sps); add(au,pps); add(au,idr); add(au,aud);
            check(!state.awaiting(), "real IDR with repeated config recovers after loss");
            add(au,p); add(au,aud);
            check(decisions.equals(Arrays.asList("false:true:false", "true:true:true", "false:true:false",
                    "false:false:false", "true:true:true", "false:true:true",
                    "false:true:false", "true:false:false",
                    "true:false:false", "true:false:false", "true:false:false",
                    "true:true:true", "false:false:true")),
                    "parser-to-recovery decisions for CRA and IDR type " + idrType);
        }
    }

    private static void verifyAbandonedAud(byte[] aud, byte[] vps, byte[] sps, byte[] pps) {
        Record r=new Record(); HevcAccessUnit a=new HevcAccessUnit(256,r);
        add(a,aud);add(a,vps);add(a,sps); // abandoned header-only AU
        add(a,aud);add(a,pps);add(a,nal(19,0x80));add(a,aud);
        check(r.losses==1&&r.units.size()==1&&r.info.get(0).equals("true:false:0"),
                "parameter sets from abandoned AUD incorrectly pooled");
        check(Arrays.equals(r.units.get(0),join(aud,pps,nal(19,0x80))),
                "abandoned header bytes leaked into subsequent picture");
        add(a,vps);add(a,sps);add(a,pps);add(a,nal(20,0x80));add(a,aud);
        check(r.units.size()==2&&r.info.get(1).equals("true:true:0"),"fresh config not accepted");
        // Header-before-first-AUD remains supported for legacy producers.
        Record legacy=new Record(); HevcAccessUnit b=new HevcAccessUnit(256,legacy);
        add(b,vps);add(b,sps);add(b,pps);add(b,aud);add(b,nal(19,0x80));add(b,aud);
        check(legacy.losses==0&&legacy.units.size()==1&&legacy.info.get(0).equals("true:true:0"),
                "header-before-first-AUD compatibility lost");
    }

    private static void verifyUniformVcl(byte[] aud, byte[] vps, byte[] sps, byte[] pps) {
        final int[] defined={0,1,2,3,4,5,6,7,8,9,16,17,18,19,20,21};
        for(int first:defined) for(int continuation:defined) {
            Record r=new Record(); HevcAccessUnit a=new HevcAccessUnit(256,r);
            byte[] leading=nal(first,0x80), trailing=nal(continuation,0x20);
            add(a,aud);add(a,vps);add(a,sps);add(a,pps);
            add(a,leading);add(a,trailing);add(a,aud);
            if(first==continuation) {
                check(r.losses==0&&r.units.size()==1&&Arrays.equals(r.units.get(0),
                        join(aud,vps,sps,pps,leading,trailing)), "uniform VCL slices must retain exact AU bytes");
                check(r.info.get(0).equals((first==19||first==20)+":true:0"), "correct IDR/config label");
            } else {
                check(r.losses==1&&r.units.isEmpty(), "mixed VCL picture accepted: "+first+"/"+continuation);
                // No parameter-set or slice from the malformed picture may
                // become recovery evidence for the next clean picture.
                add(a,nal(19,0x80));add(a,aud);
                check(r.units.size()==1&&r.info.get(0).equals("true:false:0"),"mixed AU leaked configuration");
                add(a,vps);add(a,sps);add(a,pps);add(a,nal(20,0x80));add(a,nal(20,0x20));add(a,aud);
                check(r.units.size()==2&&r.info.get(1).equals("true:true:0"),"fresh uniform IDR/config not recovered");
            }
        }
        // Every possible chunk split through Annex-B framing, including an
        // interrupted continuation followed by the next genuine IDR.
        byte[] stream=join(aud,vps,sps,pps,nal(19,0x80),nal(1,0x20),aud,vps,sps,pps,nal(20,0x80),nal(20,0x20),aud,nal(1,0x80));
        for(int split=0;split<=stream.length;split++) {
            Record r=new Record(); HevcAccessUnit a=new HevcAccessUnit(256,r);
            AnnexBReader reader=new AnnexBReader(64,(n,o,l)->a.accept(n,o,l,AnnexBReader.headerOffset(n,o,l),0),a::lostNal);
            reader.append(Arrays.copyOfRange(stream,0,split),split);
            reader.append(Arrays.copyOfRange(stream,split,stream.length),stream.length-split);
            check(r.losses==1&&r.units.size()==1&&r.info.get(0).equals("true:true:0"),
                    "fragmentation leaked mixed AU at split "+split);
        }
    }

    public static void main(String[] args) {
        byte[] aud = nal(35,0x10), vps=nal(32,0x40), sps=nal(33,0x40), pps=nal(34,0x40);
        byte[] prefix=nal(39,0x55), suffix=nal(40,0x33), idr=nal(19,0x80), slice=nal(19,0x20);
        byte[] p=nal(1,0x80), p2=nal(1,0x81);
        Record r = new Record();
        HevcAccessUnit a = new HevcAccessUnit(256, r);
        add(a,aud); add(a,vps); add(a,sps); add(a,pps);
        a.accept(prefix, 0, prefix.length, 4, 2);
        add(a,idr); add(a,slice); a.accept(suffix,0,suffix.length,4,1);
        check(r.units.isEmpty(), "must not submit incomplete access unit");
        add(a,aud);
        check(r.units.size()==1 && Arrays.equals(r.units.get(0),join(aud,vps,sps,pps,prefix,idr,slice,suffix)),"exact bytes incl prefix and suffix metadata");
        check("true:true:3".equals(r.info.get(0)),"IDR, config and metadata counters");
        add(a,p); add(a,p2); // legacy stream without AUD uses first-slice boundary
        check(r.units.size()==2 && Arrays.equals(r.units.get(1),join(aud,p)), "first-slice boundary without AUD");
        add(a,vps); add(a,sps); add(a,pps); add(a,aud); // headers may precede AUD
        check(r.units.size()==3 && Arrays.equals(r.units.get(2),p2), "prefix belongs to next picture");
        add(a,idr); add(a,p);
        check(r.units.size()==4 && Arrays.equals(r.units.get(3),join(vps,sps,pps,aud,idr)), "headers preceding AUD retained");
        a.lostNal(); a.lostNal(); add(a,slice); // report only one loss during discarding
        check(r.losses==1, "drop and ignore continuations");
        add(a,vps); add(a,sps); add(a,pps); add(a,idr); add(a,p);
        check(r.units.size()==5 && Arrays.equals(r.units.get(4),join(vps,sps,pps,idr)), "recover only from original complete frame data");
        Record small = new Record(); HevcAccessUnit bounded = new HevcAccessUnit(16, small);
        add(bounded,aud); add(bounded,idr); add(bounded,slice); // overflow
        add(bounded,slice); add(bounded,p); add(bounded,p2);
        check(small.losses==1 && small.units.size()==1 && Arrays.equals(small.units.get(0),p), "overflow bounded and no partial emission");
        byte[] invalid=nal(1,0x80); invalid[5]=0; add(bounded,invalid);
        check(small.losses==2, "invalid HEVC header detected");
        Record dv = new Record(); HevcAccessUnit dolby = new HevcAccessUnit(256,dv);
        byte[] rpu=nal(62,0x19);
        add(dolby,vps);add(dolby,sps);add(dolby,pps);add(dolby,idr);add(dolby,rpu);add(dolby,aud);
        check(dv.dolbyRpu.get(0)==1 && Arrays.equals(dv.units.get(0),join(vps,sps,pps,idr,rpu)),"exact one RPU preserved");
        add(dolby,p);add(dolby,rpu);add(dolby,rpu);add(dolby,aud);
        check(dv.dolbyRpu.get(1)==2,"duplicate RPU detected");
        add(dolby,p);add(dolby,aud);check(dv.dolbyRpu.get(2)==0,"missing RPU detected");
        add(dolby,rpu);add(dolby,p);add(dolby,aud);check(dv.dolbyRpu.get(3)==-1,"RPU before first picture invalid");
        int[] dropped={0}; AnnexBReader reader = new AnnexBReader(8,(n,o,l)->{},()->dropped[0]++);
        byte[] giant=join(nal(1,0x80),new byte[]{5,5,5,5,5,5,5,5},nal(35,0x10));
        reader.append(giant,giant.length); check(dropped[0]==1,"oversized NAL loss signal");
        HevcAccessUnit.Recovery gate = new HevcAccessUnit.Recovery();
        check(!gate.accept(false,true) && !gate.accept(true,false) && gate.accept(true,true),"initial real IDR plus config required");
        gate.submitted(); check(gate.accept(false,false) && !gate.awaiting(),"healthy P frame allowed");
        check(gate.lost(false) && gate.awaiting() && !gate.accept(false,true),"loss flushes and blocks P frames");
        check(!gate.lost(false) && gate.lost(true),"hold release requires flush even while awaiting IDR");
        check(gate.accept(true,true),"recovery IDR accepted");
        verifyCraRecovery(aud, vps, sps, pps, p);
        verifyUniformVcl(aud,vps,sps,pps);
        verifyAbandonedAud(aud,vps,sps,pps);
        // 2-byte EOS_NUT (36) and EOB_NUT (37) must emit/reset cleanly without calling lost().
        Record eosRec = new Record();
        HevcAccessUnit eosAu = new HevcAccessUnit(256, eosRec);
        byte[] eos2 = {0, 0, 0, 1, (byte)(36 << 1), 1};
        byte[] eob2 = {0, 0, 0, 1, (byte)(37 << 1), 1};
        add(eosAu, vps); add(eosAu, sps); add(eosAu, pps); add(eosAu, idr); add(eosAu, eos2);
        check(eosRec.losses == 0 && eosRec.units.size() == 1
                && Arrays.equals(eosRec.units.get(0), join(vps, sps, pps, idr, eos2)),
                "2-byte EOS_NUT emits picture without loss");
        add(eosAu, vps); add(eosAu, eob2);
        check(eosRec.losses == 0 && eosRec.units.size() == 1,
                "2-byte EOB_NUT without picture resets without loss");
        byte[] shortSlice = {0, 0, 0, 1, (byte)(1 << 1), 1};
        add(eosAu, shortSlice);
        check(eosRec.losses == 1, "2-byte non-EOS/EOB NAL still reports loss");
        System.out.println("Legacy HEVC full AU: exact bytes/SEI, multi-slice, AUD-less, bounded loss, 2-byte EOS/EOB, CRA/IDR recovery passed");
    }
}
