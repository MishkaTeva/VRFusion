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
    /** Exact modulo-32 playback order and the same strict CONTROL lifetime
     * as the consumer. Caller checks under the queue monitor, even while muted. */
    static int acceptPlaybackSequence(int expected,int observed,long controlAt,long now)throws IOException {
        if(observed!=expected)throw new IOException("invalid playback sequence");
        if(!PlaybackFadeIn.controlFresh(controlAt,now))throw new IOException("audio control lease expired");
        return expected+1;
    }

    private static final byte[] MAGIC={'V','R','A','1'};
    /** Screen consent is per service epoch and per connection approval. A wake or
     * remote reconnect never certifies a new local gesture. Read one immutable snapshot. */
    static final class ScreenMicGate {
        static final long DENIED=-1,AUDIT_MS=250;
        static boolean auditDue(long last,long now){return last<0||now<0||now<last||now-last>=AUDIT_MS;}
        private static final class State {
            final boolean initialized,interactive;final long epoch;
            State(boolean initialized,boolean interactive,long epoch){this.initialized=initialized;this.interactive=interactive;this.epoch=epoch;}
        }
        private volatile State state=new State(false,false,0);
        static long advance(long epoch){return epoch<0||epoch==Long.MAX_VALUE?DENIED:epoch+1;}
        synchronized void initialize(boolean interactive){
            if(!state.initialized)state=new State(true,interactive,interactive?0:1);
        }
        synchronized void screenChanged(boolean interactive){
            State old=state;
            if(!old.initialized){state=new State(true,interactive,1);return;}
            if(old.interactive==interactive)return;
            state=new State(true,interactive,interactive?old.epoch:advance(old.epoch));
        }
        boolean allows(long approval){State s=state;return s.initialized&&s.interactive&&s.epoch>=0&&approval==s.epoch;}
        long localApproval(boolean verifiedGesture,boolean freshRemoteMic){
            State s=state;
            return verifiedGesture&&freshRemoteMic&&s.initialized&&s.interactive&&s.epoch>=0?s.epoch:DENIED;
        }
    }
    /** Identical heartbeat does not undo a phone-local mic mute. */
    static final class ControlState {
        int remoteFlags;
        boolean playback, microphone;
        private boolean micRequiresLocalRearm;
        void remote(int flags) {
            int changed=flags^remoteFlags;remoteFlags=flags;
            if((changed&PLAY_MASK)!=0)playback=(flags&PLAY_MASK)!=0;
            if((changed&MIC_MASK)!=0)microphone=(flags&MIC_MASK)!=0&&!micRequiresLocalRearm;
        }
        // Caller permits toggling to on only with fresh CONTROL.
        void toggleLocalMic(){
            if((remoteFlags&MIC_MASK)!=0){
                microphone=!microphone;
                if(microphone)micRequiresLocalRearm=false;
            }
        }
        void muteLocalMic(){microphone=false;}
        // Expiry revokes local consent, not merely the last remote bit.
        // Even a later remote off/on needs a new explicit local toggle.
        void revokeStaleMic(){microphone=false;micRequiresLocalRearm=true;}
    }
    /** Actual AudioTrack write proof, not a queue-occupancy or desired-state indicator. */
    static final class PlaybackFreshness {
        static final long MAX_AGE_MS=350, WRITE_BUDGET_MS=20;
        private boolean enabled;
        private long lastWrite=-1;
        void control(boolean wanted) { enabled=wanted; if(!wanted) lastWrite=-1; }
        // The entire packet shares one strict write budget. Check both before
        // entering JNI and at the synchronized receipt, not just at admission.
        static boolean writeWindow(Packet packet,long startedAt,long now){
            return packet!=null&&startedAt>=0&&now>=startedAt
                    &&now-startedAt<WRITE_BUDGET_MS&&packet.playbackFresh(now);
        }
        // Late accepted native bytes cannot be recalled, but cannot prove
        // fresh playback or diagnostic progress. No age-drop counter here:
        // only an unaccepted expired remainder is actually discarded.
        boolean wrote(Packet packet,long startedAt,long now){
            if(!enabled||!writeWindow(packet,startedAt,now)||(lastWrite>=0&&now<lastWrite)){
                failed();return false;
            }
            lastWrite=now;return true;
        }
        void failed() { lastWrite=-1; }
        boolean active(long now) { return enabled && lastWrite>=0 && now>=lastWrite && now-lastWrite<MAX_AGE_MS; }
        long remaining(long now) { return active(now) ? MAX_AGE_MS-(now-lastWrite) : Long.MAX_VALUE; }
    }
    /** Recent authorized capture receipt, not a desired-state indicator or
     * proof that the remote PC has received or rendered the PCM. Connection
     * monitor serializes publication, revocation and visibility. */
    static final class MicFreshness {
        static final long MAX_AGE_MS=350;
        private long stamp,screenEpoch=-1,lastQueued=-1;
        private int channels;
        void queued(long intent,long approval,int actual,long now) {
            if((intent&1L)==0||approval<0||(actual!=1&&actual!=2)||now<0
                    ||(lastQueued>=0&&now<lastQueued)){
                failed();return;
            }
            stamp=intent;screenEpoch=approval;channels=actual;lastQueued=now;
        }
        void failed(){channels=0;screenEpoch=lastQueued=-1;}
        int visible(long intent,long approval,long controlAt,long now,boolean eligible){
            return eligible&&(intent&1L)!=0&&stamp==intent&&approval==screenEpoch
                    &&screenEpoch>=0&&lastQueued>=0&&now>=lastQueued
                    &&now-lastQueued<MAX_AGE_MS&&PlaybackFadeIn.controlFresh(controlAt,now)?channels:0;
        }
        long remaining(long intent,long approval,long controlAt,long now,boolean eligible){
            return visible(intent,approval,controlAt,now,eligible)!=0
                    ?Math.min(MAX_AGE_MS-(now-lastQueued),PlaybackFadeIn.controlRemaining(controlAt,now)):Long.MAX_VALUE;
        }
    }
    /** Process-local playback resource ownership. Socket close is not native
     * release proof. Only the exact allocating worker can retire its lease;
     * no native audio operation runs while the ownership monitor is held. */
    static final class PlaybackOwner<T> {
        private final java.util.function.Consumer<T> release;
        private Lease<T> active;
        private boolean uncertain;
        PlaybackOwner(java.util.function.Consumer<T> release){this.release=release;}
        synchronized boolean uncertain(){return uncertain;}
        Lease<T> reserve(BusyRetry budget,java.util.function.LongSupplier clock){
            return reserve(budget,clock,()->true);
        }
        // The worker's exact authorization generation follows the reservation
        // to native allocation. Callbacks run outside the ownership monitor.
        Lease<T> reserve(BusyRetry budget,java.util.function.LongSupplier clock,java.util.function.BooleanSupplier allowed){
            if(!allowed.getAsBoolean()||!budget.retry(clock.getAsLong()))return null;
            Lease<T> lease=reserveSlot(allowed);
            if(lease==null)return null;
            // Recheck after the actual slot acquisition, before handing it to
            // the caller for native allocation. A preempted/expired waiter
            // retires only its empty reservation. No clock callback under lock.
            boolean accepted=false;
            try{accepted=budget.retry(clock.getAsLong())&&allowed.getAsBoolean();return accepted?lease:null;}
            finally{if(!accepted)lease.retire();}
        }
        private synchronized Lease<T> reserveSlot(java.util.function.BooleanSupplier allowed){
            if(uncertain||active!=null)return null;
            active=new Lease<>(this,Thread.currentThread(),allowed);return active;
        }
        static final class Lease<T> {
            private final PlaybackOwner<T> owner;
            private final Thread worker;
            private final java.util.function.BooleanSupplier allowed;
            private T resource;
            private boolean attempted,allocating,retiring;
            private Lease(PlaybackOwner<T> owner,Thread worker,java.util.function.BooleanSupplier allowed){this.owner=owner;this.worker=worker;this.allowed=allowed;}
            T allocate(java.util.function.Supplier<T> factory){
                synchronized(owner){
                    if(owner.active!=this||worker!=Thread.currentThread()||attempted||retiring)
                        throw new IllegalStateException("playback allocation owner");
                    attempted=allocating=true;
                }
                try{
                    // Reject an observed mute/revoke after reserve and before
                    // native allocation. A call which has already entered
                    // retains its exact handle for retirement.
                    if(!allowed.getAsBoolean())return null;
                    resource=factory.get();return resource;
                }finally{synchronized(owner){allocating=false;}}
            }
            boolean retire(){return owner.retire(this);}
        }
        private boolean retire(Lease<T> lease){
            synchronized(this){
                if(active!=lease||lease.worker!=Thread.currentThread()||lease.allocating||lease.retiring)return false;
                lease.retiring=true;
            }
            boolean confirmed=false;
            try{
                if(lease.resource!=null)release.accept(lease.resource);
                confirmed=true;return true;
            }catch(RuntimeException unavailable){return false;}
            finally{
                synchronized(this){
                    // Keep the reservation through the actual release call.
                    // Any exception (including Error) quarantines the process.
                    if(!confirmed)uncertain=true;
                    lease.resource=null;active=null;
                }
            }
        }
        /** Retry a known busy old worker only within one explicit playback
         * authorization generation. An invalid clock or exhausted budget
         * stays terminal until a new authorization. */
        static final class BusyRetry {
            static final long MAX_MS=2000;
            private long since=-1,last=-1;
            private boolean terminal;
            void reset(){since=last=-1;terminal=false;}
            // A mute generation can revoke a wait, not a genuine endpoint
            // failure or uncertain native release. A new unmute must not
            // inherit elapsed time from a previous busy generation.
            boolean resetForAuthorization(boolean failed,boolean uncertain){
                boolean retainFailure=uncertain||(failed&&!terminal);
                reset();return retainFailure;
            }
            boolean terminal(){return terminal;}
            boolean retry(long now){
                if(terminal||now<0||now<last||(since>=0&&now-since>=MAX_MS)){terminal=true;return false;}
                if(since<0)since=now;
                last=now;return true;
            }
        }
    }
    // Local application age only, not hardware capture or acoustic latency.
    static final long MAX_LOCAL_AUDIO_AGE_MS=80;
    private static boolean localAudioFresh(long start,long now){
        return start>=0&&now>=start&&now-start<MAX_LOCAL_AUDIO_AGE_MS;
    }
    /** Local count-only observation; owned by exactly one audio connection.
     * Each increment represents one age-discarded block or remainder, not bytes,
     * samples, hardware underruns, remote loss or capture proof. */
    static final class AgeDrops {
        static final class Snapshot {
            final long playback,mic;
            Snapshot(long playback,long mic){this.playback=playback;this.mic=mic;}
        }
        private long playback,mic;
        static long increment(long n){return n==Long.MAX_VALUE?n:n+1;}
        synchronized void playback(){playback=increment(playback);}
        synchronized void mic(){mic=increment(mic);}
        synchronized Snapshot snapshot(){return new Snapshot(playback,mic);}
    }
    /** Capture worker only: preserve the first read attempt of each nonempty fill. */
    static final class MicFillDeadline {
        private long started=-1;
        void reset(){started=-1;}
        boolean beforeRead(int fill,long now){
            if(fill==0)started=now;
            return fresh(now);
        }
        boolean fresh(long now){return localAudioFresh(started,now);}
        Packet stamp(Packet packet){return packet.capturedMic(started);}
    }
    static final class Packet {
        final int type, channels, frames, sequence;
        final byte[] data;
        private final long localReceivedAt;
        Packet(int type,int channels,int frames,int sequence,byte[] data){
            this(type,channels,frames,sequence,data,-1);
        }
        private Packet(int type,int channels,int frames,int sequence,byte[] data,long receivedAt){
            this.type=type;this.channels=channels;this.frames=frames;this.sequence=sequence;this.data=data;
            localReceivedAt=receivedAt;
        }
        Packet receivedPlayback(long now){
            if(type!=PLAYBACK||localReceivedAt!=-1||now<0)throw new IllegalArgumentException("playback receipt");
            return new Packet(type,channels,frames,sequence,data,now);
        }
        boolean playbackFresh(long now){
            return type==PLAYBACK&&localAudioFresh(localReceivedAt,now);
        }
        Packet capturedMic(long firstReadAt){
            if(type!=MIC||localReceivedAt!=-1||firstReadAt<0)throw new IllegalArgumentException("mic capture receipt");
            return new Packet(type,channels,frames,sequence,data,firstReadAt);
        }
        boolean micFresh(long now){
            return type==MIC&&localAudioFresh(localReceivedAt,now);
        }
    }
    /** Bound by audio duration, not arbitrary TCP packet fragmentation. Caller serializes access. */
    static final class FrameQueue {
        private final ArrayDeque<Packet> packets = new ArrayDeque<>();
        private final int limit;
        private int frames;
        FrameQueue(int limit) { if(limit<MAX_FRAMES)throw new IllegalArgumentException("frame limit");this.limit=limit; }
        int offerLatest(Packet packet) {
            if(packet.frames<1||packet.frames>MAX_FRAMES)throw new IllegalArgumentException("frame count");
            int dropped=0;
            while(frames+packet.frames>limit){Packet old=pollFirst();if(old==null)throw new IllegalStateException("queue ledger");dropped+=old.frames;}
            packets.addLast(packet);frames+=packet.frames;return dropped;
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
        boolean writeFresh(OutputStream out,Packet packet,byte[] headerBuf,long now)throws IOException {
            if(packet.type!=MIC)throw new IOException("expected mic packet");
            if(!packet.micFresh(now))return false;
            writeWithSequence(out,packet,next++,headerBuf);
            return true;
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
    /** Fixed coarse reasons, never physical microphone metadata or native exception text. */
    enum StereoReason {
        SDK_UNSUPPORTED, CREATE_UNAVAILABLE, MIN_BUFFER, INIT_STATE, RATE, CHANNEL_COUNT,
        RECORD_STATE, RECORD_EXCEPTION, MAPPING_ABSENT, MAPPING_NON_DIRECT,
        MAPPING_INCOMPLETE, MAPPING_SAME_SOURCE, MAPPING_AMBIGUOUS, MAPPING_EXCEPTION, VERIFIED
    }
    /** Same acceptance as the original DIRECT-only proof; processed mappings
     * explain failure but cannot replace or tighten a valid distinct DIRECT pair. */
    static StereoReason directStereoReason(int[] microphoneIds,int[] channels,boolean hadNonDirect) {
        if(microphoneIds==null||channels==null||microphoneIds.length!=channels.length)return StereoReason.MAPPING_INCOMPLETE;
        int left=-1,right=-1;
        for(int i=0;i<channels.length;i++){
            if(microphoneIds[i]<0)continue;
            if(channels[i]==0){if(left>=0&&left!=microphoneIds[i])return StereoReason.MAPPING_AMBIGUOUS;left=microphoneIds[i];}
            if(channels[i]==1){if(right>=0&&right!=microphoneIds[i])return StereoReason.MAPPING_AMBIGUOUS;right=microphoneIds[i];}
        }
        if(left>=0&&right>=0)return left!=right?StereoReason.VERIFIED:StereoReason.MAPPING_SAME_SOURCE;
        if(hadNonDirect)return StereoReason.MAPPING_NON_DIRECT;
        return microphoneIds.length==0?StereoReason.MAPPING_ABSENT:StereoReason.MAPPING_INCOMPLETE;
    }
    static boolean distinctDirectStereo(int[] microphoneIds,int[] channels) {
        return directStereoReason(microphoneIds,channels,false)==StereoReason.VERIFIED;
    }
    /** Caller supplies only an already queued, authorized full PCM frame.
     * One local log per actual channel transition, reset on new capture intent. */
    static final class StereoReport {
        private int reported;
        void reset(){reported=0;}
        String queued(int channels,StereoReason reason,boolean routeDowngrade) {
            if((channels!=1&&channels!=2)||channels==reported)return null;
            reported=channels;
            return "MIC_CHANNELS="+channels+";STEREO_REASON="+reason.name()+";ROUTE_DOWNGRADE="+(routeDowngrade?1:0);
        }
    }
}
