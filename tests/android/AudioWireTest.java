package com.vrfusion.tracker;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
public final class AudioWireTest {
    static void check(boolean b,String m){if(!b)throw new AssertionError(m);}
    static void bad(byte[] bytes)throws Exception {try{AudioWire.read(new ByteArrayInputStream(bytes));throw new AssertionError("accepted invalid framing");}catch(IOException expected){}}
    public static void main(String[] args)throws Exception {
        byte[] tone=new byte[1920]; // synthetic stereo PCM impulse pattern, no recorded audio
        for(int i=0;i<tone.length;i++)tone[i]=(byte)(i&255);
        ByteArrayOutputStream out=new ByteArrayOutputStream();
        AudioWire.write(out,new AudioWire.Packet(AudioWire.PLAYBACK,2,480,0x76543210,tone));
        byte[] bytes=out.toByteArray();
        check(bytes.length==1932&&Arrays.equals(Arrays.copyOf(bytes,12),new byte[]{'V','R','A','1',1,2,(byte)0xe0,1,0x10,0x32,0x54,0x76}),"golden LE stereo header");
        AudioWire.Packet p=AudioWire.read(new FilterInputStream(new ByteArrayInputStream(bytes)){@Override public int read(byte[] b,int o,int l)throws IOException{return super.read(b,o,Math.min(l,3));}});
        check(p.channels==2&&p.frames==480&&p.sequence==0x76543210&&Arrays.equals(p.data,tone),"fragmented TCP stereo payload exact");
        out.reset();AudioWire.write(out,new AudioWire.Packet(AudioWire.MIC,1,480,-1,new byte[960]));
        check(AudioWire.read(new ByteArrayInputStream(out.toByteArray())).sequence==-1,"mono and sequence wrap");
        out.reset();AudioWire.write(out,new AudioWire.Packet(AudioWire.CONTROL,0,0,3,new byte[0]));
        check(AudioWire.read(new ByteArrayInputStream(out.toByteArray())).sequence==3,"independent toggles");
        out.reset();AudioWire.write(out,new AudioWire.Packet(AudioWire.STATUS,2,0,2,new byte[0]));
        check(AudioWire.read(new ByteArrayInputStream(out.toByteArray())).channels==2,"stereo capture status");
        byte[] invalid=bytes.clone();invalid[6]=(byte)0xff;invalid[7]=(byte)0xff;bad(invalid);bad(Arrays.copyOf(bytes,13));
        invalid=bytes.clone();invalid[0]=0;bad(invalid);invalid=bytes.clone();invalid[5]=1;bad(invalid);
        String token="0123456789abcdef0123456789abcdef";
        check(AudioWire.handshake(new ByteArrayInputStream(("VRA1 "+token+"\n").getBytes(StandardCharsets.US_ASCII)),token),"lease token exact");
        check(!AudioWire.handshake(new ByteArrayInputStream(("VRA1 "+token.replace('0','1')+"\n").getBytes(StandardCharsets.US_ASCII)),token),"wrong token denied");
        check(AudioWire.distinctDirectStereo(new int[]{0,1},new int[]{0,1}),"physical stereo");
        check(!AudioWire.distinctDirectStereo(new int[]{0,0},new int[]{0,1})&&!AudioWire.distinctDirectStereo(new int[]{0},new int[]{0}),"no false duplicated stereo");
        AudioWire.ControlState c=new AudioWire.ControlState();check(!c.microphone&&!c.playback,"default off");
        c.toggleLocalMic();check(!c.microphone,"no unsolicited capture");c.remote(3);check(c.microphone&&c.playback,"explicit enable");
        c.toggleLocalMic();c.remote(3);check(!c.microphone&&c.playback,"heartbeat cannot unmute");
        c.remote(1);c.remote(3);check(c.microphone,"explicit off/on re-arms mic");c.remote(0);check(!c.microphone&&!c.playback,"disable both");
        AudioWire.PlaybackFreshness proof=new AudioWire.PlaybackFreshness();
        proof.wrote(100);check(!proof.active(100),"disabled writes never activate playback");
        proof.control(true);check(!proof.active(100),"requested playback not actual output");
        proof.wrote(100);check(proof.active(100)&&proof.active(449)&&proof.remaining(449)==1,"recent write remains active across empty queue wakes");
        check(!proof.active(450)&&proof.remaining(450)==Long.MAX_VALUE,"real stall expires at bounded age");
        proof.wrote(500);proof.control(true);check(proof.active(549),"heartbeat preserves actual write evidence");
        proof.control(false);check(!proof.active(550),"explicit disable immediate");
        proof.control(true);check(!proof.active(551),"new enable needs fresh write");
        proof.wrote(600);proof.failed();check(!proof.active(601),"write failure immediate");
        proof.wrote(700);check(!proof.active(699),"monotonic regression cannot falsely activate");
        byte[] hdr=new byte[AudioWire.HEADER];
        out.reset();AudioWire.write(out,new AudioWire.Packet(AudioWire.PLAYBACK,2,480,0x11223344,tone),hdr);
        AudioWire.Packet reused=AudioWire.read(new ByteArrayInputStream(out.toByteArray()),hdr);
        check(reused.sequence==0x11223344&&Arrays.equals(reused.data,tone),"buffer-reusing read/write exact");
        AudioWire.FrameQueue queue=new AudioWire.FrameQueue(1920);
        for(int i=0;i<40;i++)queue.offerLatest(new AudioWire.Packet(AudioWire.PLAYBACK,2,48,i,new byte[192]));
        check(queue.frames()==1920&&queue.pollFirst().sequence==0,"40 fragmented packets retain 40ms, not 4ms");
        queue.offerLatest(new AudioWire.Packet(AudioWire.PLAYBACK,2,480,40,new byte[1920]));
        check(queue.frames()==1920&&queue.pollFirst().sequence==10,"latency cap drops enough oldest frames");
        queue.clear();check(queue.frames()==0&&queue.isEmpty()&&queue.pollFirst()==null,"clear resets duration");
        AudioWire.MicSequence sequence=new AudioWire.MicSequence();
        AudioWire.FrameQueue micQueue=new AudioWire.FrameQueue(960);
        for(int i=0;i<3;i++)micQueue.offerLatest(new AudioWire.Packet(AudioWire.MIC,2,480,99+i,new byte[1920]));
        out.reset();sequence.write(out,micQueue.pollFirst(),hdr); // first enqueued packet dropped
        micQueue.clear(); // muted/revoked pending packet does not consume sequence
        micQueue.offerLatest(new AudioWire.Packet(AudioWire.MIC,2,480,200,new byte[1920]));
        micQueue.pollFirst(); // channel no longer active; not sent
        sequence.write(out,new AudioWire.Packet(AudioWire.MIC,1,480,300,new byte[960]),hdr);
        AudioWire.write(out,new AudioWire.Packet(AudioWire.STATUS,1,0,2,new byte[0]),hdr);
        sequence.write(out,new AudioWire.Packet(AudioWire.MIC,1,480,301,new byte[960]),hdr);
        ByteArrayInputStream stream=new ByteArrayInputStream(out.toByteArray());
        check(AudioWire.read(stream).sequence==0&&AudioWire.read(stream).sequence==1,"drop, clear and route change keep real wire sequence contiguous");
        check(AudioWire.read(stream).type==AudioWire.STATUS&&AudioWire.read(stream).sequence==2,"status independent of mic sequence");
        sequence=new AudioWire.MicSequence(-1);out.reset();
        AudioWire.Packet sample=new AudioWire.Packet(AudioWire.MIC,1,1,123,new byte[2]);
        sequence.write(out,sample,hdr);sequence.write(out,sample,hdr);
        stream=new ByteArrayInputStream(out.toByteArray());
        check(AudioWire.read(stream).sequence==-1&&AudioWire.read(stream).sequence==0,"uint32 wire wrap without reset");
        System.out.println("Audio VRA1: synthetic PCM, fragmentation, bounds, exact token, stereo proof, buffer reuse and explicit controls passed");
    }
}
