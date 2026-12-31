package com.vrfusion.tracker;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.List;

public final class H2AuFrameTest {
    private static byte[] hex(String s){byte[] a=new byte[s.length()/2];for(int i=0;i<a.length;i++)a[i]=(byte)Integer.parseInt(s.substring(2*i,2*i+2),16);return a;}
    private static void check(boolean ok){if(!ok)throw new AssertionError();}
    private static byte[] frame(byte[] a,long ordinal)throws IOException{
        ByteArrayOutputStream bytes=new ByteArrayOutputStream();DataOutputStream out=new DataOutputStream(bytes);
        out.writeBytes("H2A1");out.writeInt(a.length);out.writeLong(ordinal);out.write(a);return bytes.toByteArray();
    }
    private static byte[] both(byte[] a,byte[] b){byte[] r=Arrays.copyOf(a,a.length+b.length);System.arraycopy(b,0,r,a.length,b.length);return r;}
    public static void main(String[] args)throws Exception{
        List<String> rows=Files.readAllLines(Paths.get("tests/fixtures/h2_au_frame.tsv"),StandardCharsets.US_ASCII);
        check(rows.size()==22);
        for(int i=1;i<rows.size();i++){String[] row=rows.get(i).split("\t");byte[] a=hex(row[3]);check(H2AuFrame.validPayload(Integer.parseInt(row[0]),a,a.length,row[1].equals("1"))==row[2].equals("1"));}
        byte[] key=hex("00000001674255000001684255000001658055"),p=hex("00000121805500000001214255");
        byte[] first=frame(key,1),second=frame(p,2),stream=both(first,second);
        check(Arrays.equals(Arrays.copyOf(first,16),hex("48324131000000130000000000000001")));
        if(args.length==1){byte[] nativeFrames=Files.readAllBytes(Paths.get(args[0]));check(Arrays.equals(stream,nativeFrames));stream=nativeFrames;}
        for(int width=1;width<=20;width++){
            final int limit=width;
            H2AuFrame.Reader reader=new H2AuFrame.Reader(1,new ByteArrayInputStream(stream){@Override public synchronized int read(byte[] b,int at,int len){return super.read(b,at,Math.min(len,limit));}});
            long[] last={0};H2AuFrame.Submit submit=(ordinal,a,n,startup)->{check(ordinal==++last[0]&&startup==(ordinal==1)&&Arrays.equals(a,ordinal==1?key:p));return ordinal*11111;};
            check(reader.next(submit)&&reader.next(submit)&&last[0]==2&&!reader.retired());
            check(reader.released(22222,true)==2&&reader.released(11111,false)==0&&!reader.retired());
            check(!reader.next(submit)&&reader.retired()&&!reader.next(submit));
        }
        for(int n=0;n<first.length;n++){
            H2AuFrame.Reader r=new H2AuFrame.Reader(1,new ByteArrayInputStream(Arrays.copyOf(first,n)));
            check(!r.next((o,a,l,s)->{throw new AssertionError("truncated submit");})&&r.retired());
        }
        for(byte[] malformed:new byte[][]{frame(p,1),frame(key,2),frame(key,-1),hex("483241317fffffff0000000000000001"),hex("48324131000000000000000000000001"),hex("58324131000000130000000000000001")}){
            H2AuFrame.Reader r=new H2AuFrame.Reader(1,new ByteArrayInputStream(both(malformed,first)));
            check(!r.next((o,a,l,s)->{throw new AssertionError("invalid submit");})&&r.retired());
        }
        H2AuFrame.Reader rejected=new H2AuFrame.Reader(1,new ByteArrayInputStream(stream));
        check(!rejected.next((o,a,l,s)->0)&&rejected.retired()&&!rejected.next((o,a,l,s)->1));
        H2AuFrame.Reader duplicate=new H2AuFrame.Reader(1,new ByteArrayInputStream(stream));
        check(duplicate.next((o,a,l,s)->7)&&duplicate.released(7,true)==1&&duplicate.released(7,true)==0&&duplicate.retired());
        H2AuFrame.Reader reusedPts=new H2AuFrame.Reader(1,new ByteArrayInputStream(stream));
        check(reusedPts.next((o,a,l,s)->7)&&!reusedPts.next((o,a,l,s)->7)&&reusedPts.retired()&&reusedPts.released(7,true)==0);
        H2AuFrame.Reader forged=new H2AuFrame.Reader(1,new ByteArrayInputStream(stream));
        check(forged.next((o,a,l,s)->7)&&forged.released(1,true)==0&&forged.retired()&&forged.released(7,true)==0);
        H2AuFrame.Reader revoked=new H2AuFrame.Reader(1,new ByteArrayInputStream(stream));
        check(!revoked.next((o,a,l,s)->{revoked.retire();return 7;})&&revoked.retired()&&revoked.released(7,true)==0);
        ByteArrayOutputStream backlog=new ByteArrayOutputStream();backlog.write(first);for(int i=2;i<=33;i++)backlog.write(frame(p,i));
        H2AuFrame.Reader full=new H2AuFrame.Reader(1,new ByteArrayInputStream(backlog.toByteArray()));
        for(int i=1;i<=32;i++)check(full.next((o,a,l,s)->o));
        check(!full.next((o,a,l,s)->{throw new AssertionError("overflow submit");})&&full.retired()&&full.released(1,true)==0);
        H2DecoderAck.Scope scope=new H2DecoderAck.Scope(1,2,-3,4,1,1440,720,90000);
        H2DecoderAck.VerifiedBinding owner=(s,d)->s.matches(scope)&&(d==0||d==5);
        H2DecoderAck gate=new H2DecoderAck();
        check(gate.arm(scope,owner,10)&&gate.accept(H2DecoderAck.Event.OFFER,owner,scope,11,0,0,false,null)
                &&gate.accept(H2DecoderAck.Event.CONFIGURED,owner,scope,12,5,0,false,null));
        H2AuFrame.Reader r=new H2AuFrame.Reader(1,new ByteArrayInputStream(stream));
        H2DecoderAck.Output geometry=new H2DecoderAck.Output(1440,720,0,0,0,0,0);
        check(!gate.accept(H2DecoderAck.Event.VISIBLE,owner,scope,13,5,1,false,geometry));
        check(r.next((o,a,l,s)->gate.accept(H2DecoderAck.Event.AU,owner,scope,14,5,o,s,null)?100000:0));
        long presented=r.released(100000,true);
        check(presented==1&&gate.accept(H2DecoderAck.Event.VISIBLE,owner,scope,15,5,presented,false,geometry)
                &&gate.accept(H2DecoderAck.Event.CHECK,owner,scope,16,5,presented,false,null));
        check(r.next((o,a,l,s)->gate.accept(H2DecoderAck.Event.AU,owner,scope,17,5,o,s,null)?111111:0));
        check(r.released(111111,false)==0&&!gate.accept(H2DecoderAck.Event.CHECK,owner,scope,18,5,2,false,null));
        System.out.println("H2_AU_JAVA_PASS 21 cases / 20 fragmentation widths / "+first.length+" truncation boundaries");
    }
}
