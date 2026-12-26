package com.vrfusion.tracker;

import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayDeque;

/** VR audio wire protocol: bounded 48 kHz PCM16LE frames, never arbitrary-size data. */
final class AudioWire {
    static final int RATE=48000, MAX_FRAMES=480, PORT=6005, HEADER=12;
    static final int PLAYBACK=1, MIC=2, CONTROL=3, STATUS=4;
    static final int PLAY_MASK=1, MIC_MASK=2;
    private static final byte[] MAGIC={'V','R','A','1'};
    /** Identical heartbeat does not undo a phone-local mic mute. */
    static final class ControlState {
        int remoteFlags;
        boolean playback, microphone;
        void remote(int flags) {
            int changed=flags^remoteFlags;remoteFlags=flags;
            if((changed&PLAY_MASK)!=0)playback=(flags&PLAY_MASK)!=0;
            if((changed&MIC_MASK)!=0)microphone=(flags&MIC_MASK)!=0;
        }
        void toggleLocalMic(){if((remoteFlags&MIC_MASK)!=0)microphone=!microphone;}
        void muteLocalMic(){microphone=false;}
    }
    /** Actual AudioTrack write proof, not a queue-occupancy or desired-state indicator. */
    static final class PlaybackFreshness {
        static final long MAX_AGE_MS=350;
        private boolean enabled;
        private long lastWrite=-1;
        void control(boolean wanted) { enabled=wanted; if(!wanted) lastWrite=-1; }
        void wrote(long now) { if(enabled && now>=0) lastWrite=now; }
        void failed() { lastWrite=-1; }
        boolean active(long now) { return enabled && lastWrite>=0 && now>=lastWrite && now-lastWrite<MAX_AGE_MS; }
        long remaining(long now) { return active(now) ? MAX_AGE_MS-(now-lastWrite) : Long.MAX_VALUE; }
    }
    static final class Packet {
        final int type, channels, frames, sequence;
        final byte[] data;
        Packet(int type,int channels,int frames,int sequence,byte[] data){
            this.type=type;this.channels=channels;this.frames=frames;this.sequence=sequence;this.data=data;
        }
    }
    /** Bound by audio duration, not arbitrary TCP packet fragmentation. Caller serializes access. */
    static final class FrameQueue {
        private final ArrayDeque<Packet> packets = new ArrayDeque<>();
        private final int limit;
        private int frames;
        FrameQueue(int limit) { if(limit<MAX_FRAMES)throw new IllegalArgumentException("frame limit");this.limit=limit; }
        void offerLatest(Packet packet) {
            if(packet.frames<1||packet.frames>MAX_FRAMES)throw new IllegalArgumentException("frame count");
            while(frames+packet.frames>limit)pollFirst();
            packets.addLast(packet);frames+=packet.frames;
        }
        Packet pollFirst() { Packet packet=packets.pollFirst();if(packet!=null)frames-=packet.frames;return packet; }
        boolean isEmpty(){return packets.isEmpty();}
        int frames(){return frames;}
        void clear(){packets.clear();frames=0;}
    }
    /** Sequence belongs to the single writer, never to the capture/queue producer. */
    static final class MicSequence {
        private int next;
        MicSequence(){this(0);}
        MicSequence(int initial){next=initial;}
        void write(OutputStream out,Packet packet,byte[] headerBuf)throws IOException {
            if(packet.type!=MIC)throw new IOException("expected mic packet");
            writeWithSequence(out,packet,next++,headerBuf);
        }
    }
    static boolean handshake(InputStream in,String token) throws IOException {
        if (!PcTrackingLease.validToken(token)) return false;
        byte[] expected=("VRA1 "+token+"\n").getBytes(StandardCharsets.US_ASCII);
        byte[] received=new byte[expected.length];
        readFully(in,received,0,received.length);
        return MessageDigest.isEqual(expected,received);
    }
    static void ack(OutputStream out)throws IOException {out.write("VRA1 OK\n".getBytes(StandardCharsets.US_ASCII));out.flush();}
    private static void readFully(InputStream in,byte[] data,int offset,int size)throws IOException {
        while(size>0){int n=in.read(data,offset,size);if(n<0)throw new EOFException();if(n==0)continue;offset+=n;size-=n;}
    }
    private static int bytesFor(int type,int channels,int frames,int seq)throws IOException {
        if(type==PLAYBACK && channels==2 && frames>=1 && frames<=MAX_FRAMES)return frames*4;
        if(type==MIC && (channels==1||channels==2)&&frames>=1&&frames<=MAX_FRAMES)return frames*channels*2;
        if(type==CONTROL&&channels==0&&frames==0&&(seq&~3)==0)return 0;
        if(type==STATUS&&channels>=0&&channels<=2&&frames==0&&(seq&~3)==0
                && ((seq&MIC_MASK)!=0)==(channels>0))return 0;
        throw new IOException("invalid audio frame shape");
    }
    static Packet read(InputStream in)throws IOException {
        return read(in,new byte[HEADER]);
    }
    static Packet read(InputStream in,byte[] headerBuf)throws IOException {
        if(headerBuf==null||headerBuf.length<HEADER)throw new IllegalArgumentException("header buffer");
        readFully(in,headerBuf,0,HEADER);
        for(int i=0;i<4;i++)if(headerBuf[i]!=MAGIC[i])throw new IOException("bad audio magic");
        int type=headerBuf[4]&255,ch=headerBuf[5]&255,frames=(headerBuf[6]&255)|((headerBuf[7]&255)<<8);
        int seq=(headerBuf[8]&255)|((headerBuf[9]&255)<<8)|((headerBuf[10]&255)<<16)|((headerBuf[11]&255)<<24);
        int size=bytesFor(type,ch,frames,seq);byte[] data=new byte[size];readFully(in,data,0,size);
        return new Packet(type,ch,frames,seq,data);
    }
    static void write(OutputStream out,Packet p)throws IOException {
        write(out,p,new byte[HEADER]);
    }
    static void write(OutputStream out,Packet p,byte[] headerBuf)throws IOException {
        writeWithSequence(out,p,p.sequence,headerBuf);
    }
    private static void writeWithSequence(OutputStream out,Packet p,int sequence,byte[] headerBuf)throws IOException {
        if(headerBuf==null||headerBuf.length<HEADER)throw new IllegalArgumentException("header buffer");
        int size=bytesFor(p.type,p.channels,p.frames,sequence);
        if(p.data==null||p.data.length!=size)throw new IOException("bad audio payload length");
        System.arraycopy(MAGIC,0,headerBuf,0,4);headerBuf[4]=(byte)p.type;headerBuf[5]=(byte)p.channels;
        headerBuf[6]=(byte)p.frames;headerBuf[7]=(byte)(p.frames>>>8);
        for(int i=0;i<4;i++)headerBuf[8+i]=(byte)(sequence>>>(i*8));
        out.write(headerBuf,0,HEADER);if(size>0)out.write(p.data);out.flush();
    }
    /** At most two independent DIRECT channels mapped from different physical microphones. */
    static boolean distinctDirectStereo(int[] microphoneIds,int[] channels) {
        if(microphoneIds==null||channels==null||microphoneIds.length!=channels.length)return false;
        int left=-1,right=-1;
        for(int i=0;i<channels.length;i++){
            if(microphoneIds[i]<0)continue;
            if(channels[i]==0){if(left>=0&&left!=microphoneIds[i])return false;left=microphoneIds[i];}
            if(channels[i]==1){if(right>=0&&right!=microphoneIds[i])return false;right=microphoneIds[i];}
        }
        return left>=0&&right>=0&&left!=right;
    }
}
