package com.vrfusion.tracker;

import java.util.Arrays;

/** Synthetic PCM only: no AudioTrack, device, mic, or network. */
public final class PlaybackFadeInTest {
    private static void check(boolean ok){if(!ok)throw new AssertionError("playback fade-in");}
    private static byte[] pcm(int frames,int left,int right){
        byte[] b=new byte[frames*4];
        for(int i=0;i<frames;i++){
            b[i*4]=(byte)left;b[i*4+1]=(byte)(left>>8);
            b[i*4+2]=(byte)right;b[i*4+3]=(byte)(right>>8);
        }
        return b;
    }
    private static int sample(byte[] b,int frame,int channel){
        int p=frame*4+channel*2;return (short)((b[p]&255)|((b[p+1]&255)<<8));
    }
    private static void full(PlaybackFadeIn f,byte[] b){f.prepare(b);check(f.accept(b.length));check(f.finish());}
    private static void fullPacket(PlaybackFadeIn f,int sequence,byte[] b){f.preparePacket(sequence,b);check(f.accept(b.length));check(f.finish());}
    private static void rejected(Runnable op){try{op.run();throw new AssertionError("expected rejection");}catch(IllegalArgumentException|IllegalStateException expected){}}

    public static void main(String[] args){
        // CONTROL freshness is distinct from the outer tracking lease and
        // current mute. Exact deadline, invalid clock and large times fail closed.
        check(PlaybackFadeIn.controlFresh(100,100));
        check(PlaybackFadeIn.controlFresh(100,2599));
        check(PlaybackFadeIn.controlRemaining(100,2599)==1);
        check(!PlaybackFadeIn.controlFresh(100,2600)&&PlaybackFadeIn.controlRemaining(100,2600)==0);
        check(!PlaybackFadeIn.controlFresh(100,2601));
        check(!PlaybackFadeIn.controlFresh(100,99)&&!PlaybackFadeIn.controlFresh(-1,0));
        check(!PlaybackFadeIn.controlFresh(0,-1));
        check(PlaybackFadeIn.controlFresh(Long.MAX_VALUE-2499,Long.MAX_VALUE));
        check(!PlaybackFadeIn.controlFresh(0,Long.MAX_VALUE));
        final PlaybackFadeIn whole=new PlaybackFadeIn();
        byte[] reference=pcm(200,32767,-32768);full(whole,reference);
        check(whole.progressFrames()==144);
        check(sample(reference,0,0)==0&&sample(reference,0,1)==0);
        for(int i=1;i<144;i++){
            check(sample(reference,i,0)>=sample(reference,i-1,0));
            check(sample(reference,i,1)<=sample(reference,i-1,1));
        }
        check(sample(reference,72,0)==16383||sample(reference,72,0)==16384);
        check(sample(reference,72,1)==-16384);
        for(int i=144;i<200;i++)check(sample(reference,i,0)==32767&&sample(reference,i,1)==-32768);

        // Arbitrary packet partitioning must match one packet byte-for-byte.
        PlaybackFadeIn fragmented=new PlaybackFadeIn();
        byte[] combined=new byte[reference.length];int at=0;
        for(int frames:new int[]{1,17,60,66,56}){
            byte[] b=pcm(frames,32767,-32768);full(fragmented,b);
            System.arraycopy(b,0,combined,at,b.length);at+=b.length;
        }
        check(Arrays.equals(reference,combined));

        // Nonblocking short/zero writes do not prepare a packet twice and
        // progress cannot advance on an unaccepted byte. Retries reuse bytes.
        PlaybackFadeIn retry=new PlaybackFadeIn();byte[] b=pcm(200,32767,-32768);
        retry.prepare(b);byte[] prepared=b.clone();check(Arrays.equals(prepared,reference));
        check(retry.progressFrames()==0&&retry.accept(0)&&retry.progressFrames()==0);
        check(retry.accept(4*17)&&retry.progressFrames()==17);
        check(retry.accept(0)&&retry.progressFrames()==17&&Arrays.equals(b,prepared));
        check(retry.accept(4*127)&&retry.progressFrames()==144);
        check(retry.accept(4*56)&&retry.finish()&&Arrays.equals(b,prepared));
        byte[] unchanged=pcm(4,-1234,5678),original=unchanged.clone();full(retry,unchanged);
        check(Arrays.equals(unchanged,original));

        // A timeout/mute/revoke abandons prior progress. New authorization or
        // track starts from zero again; no helper exists to emit a held tail.
        retry.reset();b=pcm(100,16000,-16000);retry.prepare(b);
        check(retry.accept(40)&&retry.progressFrames()==10);
        check(!retry.finish()&&retry.progressFrames()==0);
        byte[] next=pcm(5,16000,-16000);full(retry,next);
        check(sample(next,0,0)==0&&sample(next,0,1)==0);
        retry.reset();b=pcm(2,10000,-10000);retry.prepare(b);
        check(retry.accept(4));retry.reset();check(retry.progressFrames()==0);
        check(!retry.accept(4)&&retry.progressFrames()==0);

        // Fail closed on impossible or split-frame native write counts.
        for(int bad:new int[]{-1,1,2,3,5,12}){
            retry.reset();byte[] two=pcm(2,100,-100);retry.prepare(two);
            check(!retry.accept(bad)&&retry.progressFrames()==0&&!retry.finish());
        }
        rejected(()->retry.prepare(new byte[0]));rejected(()->retry.prepare(new byte[3]));
        retry.prepare(pcm(1,1,-1));rejected(()->retry.prepare(pcm(1,1,-1)));retry.reset();
        // Production sequence-aware packets preserve ordinary contiguous bytes,
        // including both signed int and unsigned wire rollover boundaries.
        for(int start:new int[]{0,Integer.MAX_VALUE,-1}){
            PlaybackFadeIn sequenced=new PlaybackFadeIn();
            byte[] first=pcm(200,32767,-32768);fullPacket(sequenced,start,first);
            check(Arrays.equals(first,reference));
            byte[] second=pcm(200,-1234,5678),same=second.clone();fullPacket(sequenced,start+1,second);
            check(Arrays.equals(second,same)&&sequenced.progressFrames()==144);
        }
        PlaybackFadeIn sequenceFade=new PlaybackFadeIn();fullPacket(sequenceFade,0,pcm(200,16000,-16000));
        // The real bounded queue drops its oldest whole packet, not wire-sequence
        // validation. Only the surviving packet's exact gap triggers a new fade.
        AudioWire.FrameQueue queue=new AudioWire.FrameQueue(4*AudioWire.MAX_FRAMES);
        for(int seq=1;seq<=5;seq++)queue.offerLatest(new AudioWire.Packet(AudioWire.PLAYBACK,2,480,seq,pcm(480,16000,-16000)));
        AudioWire.Packet survivor=queue.pollFirst();check(survivor.sequence==2&&queue.frames()==3*480);
        sequenceFade.preparePacket(survivor.sequence,survivor.data);
        check(sample(survivor.data,0,0)==0&&sample(survivor.data,0,1)==0);
        byte[] survivorPrepared=survivor.data.clone();
        check(sequenceFade.accept(0)&&sequenceFade.progressFrames()==0);
        check(sequenceFade.accept(4*17)&&sequenceFade.progressFrames()==17);
        rejected(()->sequenceFade.preparePacket(3,pcm(2,1,-1)));
        check(Arrays.equals(survivor.data,survivorPrepared)&&sequenceFade.progressFrames()==17);
        check(sequenceFade.accept(survivor.data.length-4*17)&&sequenceFade.finish());
        AudioWire.Packet nextSurvivor=queue.pollFirst();byte[] exact=nextSurvivor.data.clone();
        fullPacket(sequenceFade,nextSurvivor.sequence,nextSurvivor.data);check(Arrays.equals(exact,nextSurvivor.data));
        // Malformed prepare does not destroy a valid completed-packet baseline.
        rejected(()->sequenceFade.preparePacket(99,new byte[3]));
        byte[] contiguous=pcm(4,-1234,5678),copy=contiguous.clone();fullPacket(sequenceFade,4,contiguous);check(Arrays.equals(copy,contiguous));
        // A partial/invalid write abandons sequence evidence and the existing ramp.
        sequenceFade.preparePacket(5,pcm(200,16000,-16000));check(sequenceFade.accept(4*7));check(!sequenceFade.finish());
        byte[] restart=pcm(5,16000,-16000);fullPacket(sequenceFade,6,restart);check(sample(restart,0,0)==0);
        sequenceFade.preparePacket(7,pcm(8,16000,-16000));check(!sequenceFade.accept(3));
        restart=pcm(5,16000,-16000);fullPacket(sequenceFade,7,restart);check(sample(restart,0,0)==0);
        sequenceFade.reset();restart=pcm(5,16000,-16000);fullPacket(sequenceFade,8,restart);check(sample(restart,0,0)==0);
        // A gap while a fade is still in progress restarts at zero, no new samples.
        sequenceFade.reset();fullPacket(sequenceFade,10,pcm(3,10000,-10000));
        byte[] gap=pcm(4,10000,-10000);fullPacket(sequenceFade,12,gap);
        check(gap.length==16&&sample(gap,0,0)==0&&sequenceFade.progressFrames()==4);
        // Known silence stays silence, and exact zero does not create payload.
        byte[] silent=pcm(480,0,0);full(retry,silent);check(Arrays.equals(silent,new byte[silent.length]));
        System.out.println("PLAYBACK_FADE_IN_PASS");
    }
}
