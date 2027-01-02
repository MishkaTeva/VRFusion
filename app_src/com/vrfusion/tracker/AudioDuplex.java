package com.vrfusion.tracker;

import android.Manifest;
import android.content.pm.PackageManager;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.AudioDeviceInfo;
import android.media.MediaRecorder;
import android.media.MicrophoneInfo;
import android.os.Build;
import android.os.SystemClock;
import android.util.Log;
import android.util.Pair;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.IOException;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;

/** Selected PC, one authenticated session, independently opt-in playback and capture. */
final class AudioDuplex implements AutoCloseable {
    private static final String TAG="VRFusionAudio";
    // Native capture ownership outlives a cancelled Java socket if a vendor call stalls.
    private static final java.util.concurrent.atomic.AtomicBoolean CAPTURE_OWNED=new java.util.concurrent.atomic.AtomicBoolean();
    private static final AudioCapture<AudioRecord> CAPTURE = new AudioCapture<>(
            AudioRecord::stop, AudioRecord::release,
            () -> Log.w(TAG,"AudioRecord release uncertain; capture quarantined until process restart"));
    // Playback ownership also survives a cancelled socket or a stalled vendor
    // write/configure/release. Never overlap two native playback tracks.
    private static final AudioWire.PlaybackOwner<AudioTrack> PLAYBACK = new AudioWire.PlaybackOwner<>(AudioDuplex::releasePlaybackTrack);
    // The exact playback worker owns this handle until release returns. Silence
    // before retiring queued native PCM, even if the session has been revoked.
    // A gain refusal must not prevent release; uncertain release still quarantines.
    private static void releasePlaybackTrack(AudioTrack track){
        try{
            if(track.setVolume(0f)!=AudioTrack.SUCCESS)Log.w(TAG,"Playback retirement gain rejected");
        }catch(RuntimeException e){Log.w(TAG,"Playback retirement gain unavailable",e);}
        finally{track.release();}
    }
    private final VRFusionService service;
    private final InetAddress selectedPc;
    private final String token;
    private final PcTrackingLease.AudioLease lease;
    private volatile boolean closed, ready;
    private volatile ServerSocket listener;
    private volatile Socket accepting;
    private volatile Connection current;
    AudioDuplex(VRFusionService service,InetAddress selectedPc,String token){this.service=service;this.selectedPc=selectedPc;this.token=token;this.lease=new PcTrackingLease.AudioLease(token,SystemClock.elapsedRealtime());}
    static boolean captureUncertain(){return CAPTURE.uncertain();}
    boolean matches(String t,InetAddress pc){return fresh()&&token.equals(t)&&selectedPc.equals(pc);}
    private boolean fresh(){return !closed&&lease.live(SystemClock.elapsedRealtime());}
    boolean renew(String requested,long now){return !closed&&lease.renew(requested,now);}
    boolean expire(long now){return closed||lease.expire(now);}
    boolean matchesToken(String t){return !closed&&token.equals(t);}
    boolean connected(){Connection c=current;return fresh()&&c!=null&&!c.closed;}
    boolean playing(){Connection c=current;return fresh()&&c!=null&&c.isPlaybackActive();}
    AudioWire.AgeDrops.Snapshot localAgeDrops(){
        Connection c=current;
        if(!fresh()||c==null||c.closed||!service.ownsPlaybackDiagnostic(this))return null;
        AudioWire.AgeDrops.Snapshot snapshot=c.ageDrops.snapshot();
        return fresh()&&current==c&&!c.closed&&service.ownsPlaybackDiagnostic(this)?snapshot:null;
    }
    PlaybackRouteRequest beginPlaybackRoute(){Connection c=current;return fresh()&&c!=null?c.beginPlaybackRoute():null;}
    /** Exact already-playing track only. Cancel/stop invalidates the ticket before or after a vendor read. */
    final class PlaybackRouteRequest {
        private final Connection owner;private final AudioTrack track;private final Object lifetime,muteEpoch;private final long epoch;
        private final PlaybackRouteEvidence.Request evidence;
        private PlaybackRouteRequest(Connection owner,AudioTrack track,Object lifetime,Object muteEpoch,long epoch,long requested){
            this.owner=owner;this.track=track;this.lifetime=lifetime;this.muteEpoch=muteEpoch;this.epoch=epoch;
            evidence=new PlaybackRouteEvidence.Request(requested);
        }
        boolean current(){return evidence.current(SystemClock::elapsedRealtime,owner.routeCurrent(this));}
        PlaybackRouteEvidence.Kind read(){return evidence.read(SystemClock::elapsedRealtime,()->owner.routeCurrent(this),()->readPlaybackRoute(track));}
        void cancel(){evidence.cancel();}
    }
    private static PlaybackRouteEvidence.Kind readPlaybackRoute(AudioTrack track){
        AudioDeviceInfo device=track.getRoutedDevice();
        if(device==null||!device.isSink())return PlaybackRouteEvidence.Kind.UNKNOWN;
        switch(device.getType()){
            case AudioDeviceInfo.TYPE_BUILTIN_SPEAKER:case AudioDeviceInfo.TYPE_BUILTIN_SPEAKER_SAFE:return PlaybackRouteEvidence.Kind.SPEAKER;
            case AudioDeviceInfo.TYPE_BUILTIN_EARPIECE:return PlaybackRouteEvidence.Kind.EARPIECE;
            case AudioDeviceInfo.TYPE_WIRED_HEADSET:case AudioDeviceInfo.TYPE_WIRED_HEADPHONES:case AudioDeviceInfo.TYPE_LINE_ANALOG:return PlaybackRouteEvidence.Kind.WIRED;
            case AudioDeviceInfo.TYPE_BLUETOOTH_A2DP:case AudioDeviceInfo.TYPE_BLUETOOTH_SCO:case AudioDeviceInfo.TYPE_HEARING_AID:
            case AudioDeviceInfo.TYPE_BLE_HEADSET:case AudioDeviceInfo.TYPE_BLE_SPEAKER:case AudioDeviceInfo.TYPE_BLE_BROADCAST:return PlaybackRouteEvidence.Kind.BLUETOOTH;
            case AudioDeviceInfo.TYPE_USB_DEVICE:case AudioDeviceInfo.TYPE_USB_ACCESSORY:case AudioDeviceInfo.TYPE_USB_HEADSET:return PlaybackRouteEvidence.Kind.USB;
            case AudioDeviceInfo.TYPE_HDMI:case AudioDeviceInfo.TYPE_HDMI_ARC:case AudioDeviceInfo.TYPE_HDMI_EARC:return PlaybackRouteEvidence.Kind.HDMI;
            default:return PlaybackRouteEvidence.Kind.OTHER;
        }
    }
    PlaybackDiagnostic beginPlaybackDiagnostic(){Connection c=current;return fresh()&&c!=null?c.beginPlaybackDiagnostic():null;}
    /** A local explicit observation handle, never an audio authorization. */
    final class PlaybackDiagnostic {
        private final Connection owner;
        private final long epoch;
        private final Object muteEpoch;
        private final PlaybackQueueSample sample;
        private PlaybackDiagnostic(Connection owner,long epoch,Object muteEpoch,long now,int frames){
            this.owner=owner;this.epoch=epoch;this.muteEpoch=muteEpoch;
            sample=new PlaybackQueueSample(now,frames);
        }
        PlaybackQueueSample.State poll(){synchronized(owner){return owner.diagnosticCurrent(this)
                ?sample.expire(SystemClock.elapsedRealtime()):PlaybackQueueSample.State.UNKNOWN;}}
        PlaybackQueueSample.Result result(){synchronized(owner){return owner.diagnosticCurrent(this)
                ?sample.result(SystemClock.elapsedRealtime()):null;}}
        void cancel(){synchronized(owner){if(owner.playbackDiagnostic==this)owner.retireDiagnostic();else sample.retire();}}
    }
    int micChannels(){
        Connection c=current;if(!fresh()||c==null)return 0;
        int channels=c.visibleMic();
        return fresh()&&current==c&&!c.closed?channels:0;
    }
    boolean ready(){return ready&&fresh();}
    void start(){new Thread(this::listen,"VRFusion-AudioListener").start();}
    private void listen(){
        try(ServerSocket server=new ServerSocket()){
            listener=server;
            if(!fresh())return;
            server.setReuseAddress(true);server.bind(new java.net.InetSocketAddress(AudioWire.PORT));ready=true;
            while(fresh()){
                try(Socket peer=server.accept()){
                    accepting=peer;
                    if(!fresh()||(!selectedPc.equals(peer.getInetAddress())&&!peer.getInetAddress().isLoopbackAddress()))continue;
                    peer.setTcpNoDelay(true);peer.setSoTimeout(2500);peer.setReceiveBufferSize(16*1024);peer.setSendBufferSize(16*1024);
                    InputStream in=peer.getInputStream();OutputStream out=peer.getOutputStream();
                    if(!AudioWire.handshake(in,token)||!fresh()||
                            !lease.claimConnection(token,SystemClock.elapsedRealtime()))continue;
                    Connection c=new Connection(peer,in,out);
                    current=c;
                    try{AudioWire.ack(out);c.run();}finally{
                        // This explicit offer has now served its sole authenticated
                        // peer. PC_RENEW cannot reopen it; a new PC_START may.
                        c.close();close();c.awaitWorkers();if(current==c)current=null;
                    }
                }catch(IOException|RuntimeException e){if(!closed)Log.w(TAG,"Audio peer ended",e);}
                finally{accepting=null;}
            }
        }catch(IOException|RuntimeException e){if(!closed)Log.w(TAG,"Audio listener unavailable",e);}
        finally{ready=false;closed=true;listener=null;}
    }
    boolean toggleLocalMic(){Connection c=current;return c!=null&&c.toggleLocalMic();}
    void revokeScreenMic(){Connection c=current;if(c!=null)c.revokeScreenMic();}
    void muteLocalMic(){Connection c=current;if(c!=null)c.muteLocalMic();}
    @Override public void close(){
        closed=true;ready=false;lease.close();
        Connection c=current;if(c!=null)c.close();
        Socket s=accepting;if(s!=null)try{s.close();}catch(IOException ignored){}
        ServerSocket server=listener;if(server!=null)try{server.close();}catch(IOException ignored){}
    }

    private final class Connection implements AutoCloseable {
        final Socket peer;final InputStream in;final OutputStream out;
        final AudioWire.FrameQueue playback=new AudioWire.FrameQueue(4*AudioWire.MAX_FRAMES); // 40ms at 48kHz
        final ArrayDeque<AudioWire.Packet> mic=new ArrayDeque<>(2);
        final AudioWire.MicSequence micSequence=new AudioWire.MicSequence();
        final AudioWire.AgeDrops ageDrops=new AudioWire.AgeDrops();
        final ArrayDeque<byte[]> freeMicBuffers=new ArrayDeque<>(3);
        int activeMicBytes;
        final byte[] readHeader=new byte[AudioWire.HEADER], writeHeader=new byte[AudioWire.HEADER];
        volatile boolean closed,playWanted;
        // A playback track belongs to one authorization generation. Never
        // reuse a pre-revocation track or its ramp after an off/on ABA.
        private volatile long playbackEpoch;
        private AudioTrack routedTrack;
        private Object routedLifetime;
        private synchronized PlaybackRouteRequest beginPlaybackRoute(){
            if(routedTrack==null||!isPlaybackActive()||!service.ownsPlaybackDiagnostic(AudioDuplex.this)||current!=this)return null;
            return new PlaybackRouteRequest(this,routedTrack,routedLifetime,playbackMuteProofEpoch,playbackEpoch,SystemClock.elapsedRealtime());
        }
        private synchronized boolean routeCurrent(PlaybackRouteRequest r){
            return current==this&&service.ownsPlaybackDiagnostic(AudioDuplex.this)&&routedTrack==r.track&&routedLifetime==r.lifetime
                    &&playbackEpoch==r.epoch&&playbackMuteProofEpoch==r.muteEpoch&&isPlaybackActive();
        }
        private void clearRouteObservation(){routedTrack=null;routedLifetime=null;}
        final AudioCapture.Intent micIntent = new AudioCapture.Intent();
        volatile int micChannels;
        private volatile long screenMicApproval; // epoch 0 is only the first interactive service lifetime
        final AudioWire.ControlState control=new AudioWire.ControlState();
        final AudioWire.PlaybackFreshness playbackProof=new AudioWire.PlaybackFreshness();
        final AudioWire.MicFreshness micProof=new AudioWire.MicFreshness();
        private Object playbackMuteProofEpoch;
        private PlaybackDiagnostic playbackDiagnostic;
        int lastStatus=-1,lastChannels=-1, nextPlaybackSequence;
        private volatile long lastControlAt;
        long lastStatusAt;
        Thread playThread,micThread,writerThread;
        Connection(Socket peer,InputStream in,OutputStream out){this.peer=peer;this.in=in;this.out=out;}
        void run()throws IOException {
            if(closed||!fresh())return;
            writerThread=new Thread(this::writeLoop,"VRFusion-AudioWriter");
            // Before starting either the receiver or playback worker: startup PCM
            // must also be fenced against an effective mute ABA before scheduling.
            final Object initialMuteEpoch=MainActivity.playbackMuteState().epoch;
            playThread=new Thread(()->playLoop(initialMuteEpoch),"VRFusion-AudioPlayback");
            micThread=new Thread(this::micLoop,"VRFusion-AudioMic");
            lastControlAt=SystemClock.elapsedRealtime();
            writerThread.start();playThread.start();micThread.start();
            while(!closed&&fresh()){
                // Stamp before the potentially blocking read. A delayed pre-mute packet
                // must not enter a newer unmuted generation after its queue was cleared.
                Object readMuteEpoch=MainActivity.playbackMuteState().epoch;
                AudioWire.Packet packet=AudioWire.read(in,readHeader);
                if(packet.type==AudioWire.CONTROL){setRemote(packet.sequence,SystemClock.elapsedRealtime());}
                else if(packet.type==AudioWire.PLAYBACK){
                    // Timestamp before queue-lock contention; no cross-device clock inference.
                    packet=packet.receivedPlayback(SystemClock.elapsedRealtime());
                    synchronized(this){
                        // The same monitor protects queue clearing and removal. Sequence
                        // and the strict consumer CONTROL lifetime are checked at insertion,
                        // even when muted PCM is discarded. Lock wait consumes that lifetime.
                        if(closed||!fresh())throw new IOException("audio session expired");
                        nextPlaybackSequence=AudioWire.acceptPlaybackSequence(nextPlaybackSequence,packet.sequence,
                                lastControlAt,SystemClock.elapsedRealtime());
                        if(playWanted&&MainActivity.playbackMuteState().allows(readMuteEpoch)){
                            int dropped=playback.offerLatest(packet);
                            PlaybackDiagnostic d=playbackDiagnostic;
                            if(d!=null&&diagnosticCurrent(d))d.sample.queued(SystemClock.elapsedRealtime(),packet.frames,dropped,playback.frames());
                            notifyAll();
                        }
                    }
                }
                else throw new IOException("unexpected PC audio packet");
            }
        }
        private AudioWire.Packet offerLatest(ArrayDeque<AudioWire.Packet> queue,AudioWire.Packet packet,int max){
            AudioWire.Packet dropped=queue.size()>=max?queue.removeFirst():null;
            queue.addLast(packet);
            return dropped;
        }
        private byte[] acquireMicBuffer(int size){
            synchronized(this){
                if(activeMicBytes!=size){freeMicBuffers.clear();activeMicBytes=size;}
                byte[] recycled=freeMicBuffers.pollFirst();
                if(recycled!=null&&recycled.length==size)return recycled;
            }
            return new byte[size];
        }
        private void recycleMicBuffer(byte[] data){
            if(data!=null&&data.length==activeMicBytes&&freeMicBuffers.size()<4)freeMicBuffers.addLast(data);
        }
        private synchronized void setRemote(int flags,long now){
            // Renewal publishes the timestamp only after flags are applied.
            // An expired playback generation cannot retain queued PCM or write proof
            // even if the new CONTROL packet repeats the same desired playback bit.
            boolean expired=!PlaybackFadeIn.controlFresh(lastControlAt,now);
            if(expired&&((control.remoteFlags|flags)&AudioWire.MIC_MASK)!=0)
                control.revokeStaleMic();
            if(expired&&playWanted&&(flags&AudioWire.PLAY_MASK)!=0){
                if(playbackEpoch==Long.MAX_VALUE){close();return;}
                ++playbackEpoch;retireDiagnostic();clearRouteObservation();playback.clear();playbackProof.failed();
            }
            control.remote(flags);applyControl();lastControlAt=now;
            if(expired)notifyAll();
        }
        private boolean screenMicAllowed(){return service.screenMicAllowed(screenMicApproval);}
        synchronized boolean toggleLocalMic(){
            long now=SystemClock.elapsedRealtime();
            if(closed||!fresh()||!PlaybackFadeIn.controlFresh(lastControlAt,now)){
                revokeStaleMic();return false; // do not rearm on a stale connection
            }
            if((control.remoteFlags&AudioWire.MIC_MASK)==0)return false;
            // A new local approval never makes the prior screen epoch's intent current.
            if(!screenMicAllowed())control.revokeStaleMic();
            long approval=service.screenMicLocalApproval();
            if(approval==AudioWire.ScreenMicGate.DENIED){applyControl();return false;}
            screenMicApproval=approval;
            control.toggleLocalMic();applyControl();return screenMicAllowed();
        }
        synchronized void revokeScreenMic(){control.revokeStaleMic();applyControl();}
        // Serialized with setRemote and local toggles. The existing intent
        // epoch releases the record; no stale samples survive in the queue.
        private synchronized void revokeStaleMic(){
            if((control.remoteFlags&AudioWire.MIC_MASK)!=0&&
                    !PlaybackFadeIn.controlFresh(lastControlAt,SystemClock.elapsedRealtime())){
                control.revokeStaleMic();applyControl();
            }
        }
        synchronized void muteLocalMic(){control.muteLocalMic();applyControl();}
        private void applyControl(){
            if(playbackDiagnostic!=null&&(!control.playback||(control.remoteFlags&AudioWire.MIC_MASK)!=0))retireDiagnostic();
            if(!screenMicAllowed())control.revokeStaleMic();
            boolean playbackChanged=playWanted!=control.playback;
            boolean changed=playbackChanged||micIntent.wanted()!=control.microphone;
            if(playbackChanged){
                if(playbackEpoch==Long.MAX_VALUE){close();return;}
                ++playbackEpoch;
            }
            playWanted=control.playback;micIntent.setWanted(control.microphone);
            playbackProof.control(playWanted&&!closed);
            if(!playWanted)playback.clear();
            if(!micIntent.wanted()){mic.clear();micChannels=0;micProof.failed();}
            if(changed)notifyAll();
        }
        private synchronized PlaybackDiagnostic beginPlaybackDiagnostic(){
            retireDiagnostic();
            if(!isPlaybackActive()||(control.remoteFlags&AudioWire.MIC_MASK)!=0||current!=this)return null;
            Object muted=MainActivity.playbackMuteState().epoch;
            PlaybackDiagnostic d=new PlaybackDiagnostic(this,playbackEpoch,muted,SystemClock.elapsedRealtime(),playback.frames());
            playbackDiagnostic=d;
            return diagnosticCurrent(d)?d:null;
        }
        // Every caller holds this Connection monitor. A new track, mute ABA,
        // microphone request or changed connection retires the exact receipt.
        private boolean diagnosticCurrent(PlaybackDiagnostic d){
            if(playbackDiagnostic!=d)return false;
            if(!service.ownsPlaybackDiagnostic(AudioDuplex.this)||current!=this||playbackEpoch!=d.epoch||(control.remoteFlags&AudioWire.MIC_MASK)!=0
                    ||!MainActivity.playbackMuteState().allows(d.muteEpoch)||!isPlaybackActive()){
                retireDiagnostic();return false;
            }
            return true;
        }
        private void retireDiagnostic(){
            if(playbackDiagnostic!=null){playbackDiagnostic.sample.retire();playbackDiagnostic=null;}
        }
        synchronized boolean isPlaybackActive(){
            long now=SystemClock.elapsedRealtime();
            PlaybackMute.Snapshot mute=MainActivity.playbackMuteState();
            return playbackCurrent(playbackEpoch,now)&&mute.allows(playbackMuteProofEpoch)&&playbackProof.active(now)
                    &&MainActivity.playbackMuteState().allows(mute.epoch);
        }
        private boolean playbackCurrent(long epoch,long now){
            // Acquire the published CONTROL timestamp before the flags/epoch
            // so a renewed timestamp cannot validate an older epoch snapshot.
            long controlAt=lastControlAt;
            return PlaybackFadeIn.controlFresh(controlAt,now)&&!closed&&fresh()&&playWanted&&playbackEpoch==epoch;
        }
        private boolean playbackCurrent(long epoch){return playbackCurrent(epoch,SystemClock.elapsedRealtime());}
        private synchronized boolean playbackWritten(long epoch,Object muteEpoch,AudioWire.Packet packet,long startedAt,int frames,AudioTrack track){
            boolean was=isPlaybackActive();long now=SystemClock.elapsedRealtime();
            if(!playbackCurrent(epoch,now)||!MainActivity.playbackMuteState().allows(muteEpoch)
                    ||!playbackProof.wrote(packet,startedAt,now)){
                // A vendor write may have accepted bytes while stale, including
                // the final write. Never publish this as fresh output.
                playbackFailed();if(was)notifyAll();return false;
            }
            if(!was)retireDiagnostic();
            playbackMuteProofEpoch=muteEpoch;
            if(!was||routedTrack!=track){routedTrack=track;routedLifetime=new Object();}
            PlaybackDiagnostic d=playbackDiagnostic;if(d!=null&&diagnosticCurrent(d))d.sample.nativeWrite(now,frames,playback.frames());
            if(was!=isPlaybackActive())notifyAll();
            return true;
        }
        private synchronized void playbackFailed(){
            retireDiagnostic();clearRouteObservation();
            boolean was=playbackProof.active(SystemClock.elapsedRealtime());playbackMuteProofEpoch=null;playbackProof.failed();if(was)notifyAll();
        }
        private synchronized void discardMutedPlayback(){playback.clear();playbackFailed();}

        private boolean captureAllowed(long intent) {
            long controlAt=lastControlAt;
            return PlaybackFadeIn.controlFresh(controlAt,SystemClock.elapsedRealtime()) &&
                    !closed && fresh() && screenMicAllowed() && micIntent.current(intent);
        }
        private boolean micStatusEligible(){return current==this&&!closed&&fresh()&&screenMicAllowed();}
        private synchronized int visibleMic(){return visibleMic(SystemClock.elapsedRealtime());}
        private synchronized int visibleMic(long now){
            return micProof.visible(micIntent.stamp(),screenMicApproval,lastControlAt,now,micStatusEligible());
        }
        private synchronized void statusMic(int channels){
            int actual=micIntent.wanted()&&!closed&&screenMicAllowed()?channels:0;
            if(actual==0)micProof.failed();
            if(actual!=micChannels){micChannels=actual;notifyAll();}
        }
        private void writeLoop(){
            try{
                while(!closed&&fresh()){
                    AudioWire.Packet packet;
                    long intent;
                    synchronized(this){
                        int visibleMic=visibleMic(SystemClock.elapsedRealtime());
                        int flags=(isPlaybackActive()?1:0)|(visibleMic>0?2:0);
                        while(!closed&&fresh()&&mic.isEmpty()&&flags==lastStatus&&visibleMic==lastChannels&&SystemClock.elapsedRealtime()-lastStatusAt<800){
                            long now=SystemClock.elapsedRealtime();
                            long delay=Math.min(800-(now-lastStatusAt),playbackProof.remaining(now));
                            if((flags&AudioWire.PLAY_MASK)!=0)delay=Math.min(delay,PlaybackFadeIn.controlRemaining(lastControlAt,now));
                            if(visibleMic>0)delay=Math.min(delay,micProof.remaining(micIntent.stamp(),screenMicApproval,lastControlAt,now,micStatusEligible()));
                            // A proof can expire between the snapshot above and
                            // this wait calculation. Recheck instead of sleeping
                            // for the periodic status interval in that case.
                            int currentMic=visibleMic(now);
                            if(currentMic!=visibleMic){visibleMic=currentMic;flags=(isPlaybackActive()?1:0)|(visibleMic>0?2:0);continue;}
                            wait(Math.max(1,delay));visibleMic=visibleMic(SystemClock.elapsedRealtime());flags=(isPlaybackActive()?1:0)|(visibleMic>0?2:0);
                        }
                        if(closed||!fresh())return;
                        if(flags!=lastStatus||visibleMic!=lastChannels||SystemClock.elapsedRealtime()-lastStatusAt>=800){
                            lastStatus=flags;lastChannels=visibleMic;lastStatusAt=SystemClock.elapsedRealtime();packet=new AudioWire.Packet(AudioWire.STATUS,lastChannels,0,flags,new byte[0]);
                        }else packet=mic.removeFirst();
                        intent=micIntent.stamp();
                    }
                    if(packet.type!=AudioWire.MIC)AudioWire.write(out,packet,writeHeader);
                    else{
                        try{if(captureAllowed(intent)&&micChannels==packet.channels&&!micSequence.writeFresh(out,packet,writeHeader,SystemClock.elapsedRealtime()))ageDrops.mic();}
                        finally{synchronized(this){recycleMicBuffer(packet.data);}}
                    }
                }
            }catch(IOException|InterruptedException|RuntimeException e){close();}
        }
        private boolean playbackAudible(long epoch,Object muteEpoch){
            return playbackCurrent(epoch)&&MainActivity.playbackMuteState().allows(muteEpoch);
        }
        private AudioTrack createTrack(AudioWire.PlaybackOwner.Lease<AudioTrack> owner,long epoch,Object muteEpoch){
            int min=AudioTrack.getMinBufferSize(AudioWire.RATE,AudioFormat.CHANNEL_OUT_STEREO,AudioFormat.ENCODING_PCM_16BIT);
            if(min<=0)return null;
            AudioTrack.Builder b=new AudioTrack.Builder().setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                .setAudioFormat(new AudioFormat.Builder().setSampleRate(AudioWire.RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build())
                .setTransferMode(AudioTrack.MODE_STREAM).setBufferSizeInBytes(Math.max(min,AudioWire.MAX_FRAMES*16));
            if(Build.VERSION.SDK_INT>=26)b.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY);
            if(!playbackAudible(epoch,muteEpoch))return null;
            return owner.allocate(b::build);
        }
        private void retirePlayback(AudioWire.PlaybackOwner.Lease<AudioTrack> owner){
            if(owner!=null&&!owner.retire())Log.w(TAG,"Playback release uncertain; playback quarantined until process restart");
        }
        // Called only by the owner playback thread. A refused gain write
        // cannot be treated as applied, especially at zero/mute.
        private void checkedTrackVolume(AudioTrack track,float volume)throws IOException{
            if(track.setVolume(volume)!=AudioTrack.SUCCESS)throw new IOException("AudioTrack gain rejected");
        }
        private void playLoop(Object muteEpoch){
            try{android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);}catch(RuntimeException ignored){}
            AudioTrack track=null;boolean failed=false;float lastVolume=-1f;
            AudioWire.PlaybackOwner.Lease<AudioTrack> trackOwner=null;
            long trackEpoch=-1L;
            final AudioWire.PlaybackOwner.BusyRetry busyRetry=new AudioWire.PlaybackOwner.BusyRetry();
            final PlaybackFadeIn fade=new PlaybackFadeIn();
            try{
                while(!closed&&fresh()){
                    PlaybackMute.Snapshot muteState=MainActivity.playbackMuteState();
                    if(muteEpoch!=muteState.epoch){
                        muteEpoch=muteState.epoch;fade.reset();discardMutedPlayback();
                        // Native PCM is not in the Java queue. Even a mute ABA
                        // observed after reopening must retire the old native
                        // stream, rather than make any queued PCM audible again.
                        if(trackOwner!=null){retirePlayback(trackOwner);trackOwner=null;track=null;lastVolume=-1f;}
                        failed=busyRetry.resetForAuthorization(failed,PLAYBACK.uncertain());
                    }
                    long epoch=playbackEpoch;
                    if(trackEpoch!=epoch){
                        if(trackOwner!=null){retirePlayback(trackOwner);trackOwner=null;track=null;}
                        trackEpoch=epoch;failed=false;lastVolume=-1f;busyRetry.reset();fade.reset();playbackFailed();
                    }
                    if(!playWanted){if(trackOwner!=null){retirePlayback(trackOwner);trackOwner=null;track=null;lastVolume=-1f;}failed=false;busyRetry.reset();fade.reset();playbackFailed();synchronized(this){if(!closed&&!playWanted)wait(100);}continue;}
                    if(!playbackCurrent(trackEpoch)){
                        if(trackOwner!=null){retirePlayback(trackOwner);trackOwner=null;track=null;lastVolume=-1f;}
                        fade.reset();playbackFailed();
                        synchronized(this){
                            if(!closed&&playWanted&&!PlaybackFadeIn.controlFresh(lastControlAt,SystemClock.elapsedRealtime())){
                                playback.clear();wait(100);
                            }
                        }
                        continue;
                    }
                    if(muteState.muted()){
                        // Do not allocate/start an idle native stream while muted.
                        synchronized(this){if(!closed&&playWanted&&MainActivity.playbackMuteState().epoch==muteEpoch)wait(100);}
                        continue;
                    }
                    if(!playbackAudible(trackEpoch,muteEpoch))continue;
                    if(track==null&&!failed){
                        // Lease the exact remote and effective mute epochs; revoke
                        // even a preempted empty reservation before native allocation.
                        final long allocationEpoch=trackEpoch;
                        final Object allocationMuteEpoch=muteEpoch;
                        trackOwner=PLAYBACK.reserve(busyRetry,SystemClock::elapsedRealtime,
                                ()->playbackAudible(allocationEpoch,allocationMuteEpoch));
                        if(trackOwner==null&&(PLAYBACK.uncertain()||busyRetry.terminal()))failed=true;
                        if(trackOwner!=null){
                            busyRetry.reset();boolean keep=false;
                            try{
                                if(!playbackAudible(trackEpoch,muteEpoch))continue;
                                track=createTrack(trackOwner,trackEpoch,muteEpoch);
                                // A revoked allocation is not a broken endpoint.
                                if(!playbackAudible(trackEpoch,muteEpoch))continue;
                                if(track==null||track.getState()!=AudioTrack.STATE_INITIALIZED
                                        ||track.getSampleRate()!=AudioWire.RATE||track.getChannelCount()!=2){
                                    if(playbackAudible(trackEpoch,muteEpoch))failed=true;continue;
                                }
                                PlaybackMute.Snapshot volumeState=MainActivity.playbackMuteState();
                                if(!volumeState.allows(muteEpoch)||!playbackAudible(trackEpoch,muteEpoch))continue;
                                lastVolume=volumeState.gain();checkedTrackVolume(track,lastVolume);
                                if(!playbackAudible(trackEpoch,muteEpoch))continue;
                                track.play();keep=playbackAudible(trackEpoch,muteEpoch);
                            }catch(RuntimeException e){
                                // A late allocation/configure failure must not
                                // poison the subsequent authorization epoch.
                                if(playbackAudible(trackEpoch,muteEpoch)){failed=true;Log.w(TAG,"Playback unavailable",e);}
                            }catch(IOException e){if(playbackAudible(trackEpoch,muteEpoch))throw e;}
                            finally{
                                if(!keep){retirePlayback(trackOwner);trackOwner=null;track=null;lastVolume=-1f;fade.reset();playbackFailed();}
                            }
                        }
                    }
                    // Positive attenuation is live, even on an empty queue.
                    // An effective mute instead retires this native generation.
                    if(track!=null){
                        PlaybackMute.Snapshot volumeState=MainActivity.playbackMuteState();
                        if(!volumeState.allows(muteEpoch)||!playbackAudible(trackEpoch,muteEpoch))continue;
                        float volume=volumeState.gain();
                        if(volume!=lastVolume){
                            checkedTrackVolume(track,volume);lastVolume=volume;
                        }
                    }
                    AudioWire.Packet packet;
                    synchronized(this){
                        if(playback.isEmpty()&&!closed&&playWanted)wait(100);
                        if(!playbackAudible(trackEpoch,muteEpoch))continue;
                        packet=playback.pollFirst();
                        PlaybackDiagnostic d=playbackDiagnostic;if(d!=null&&diagnosticCurrent(d))d.sample.observedQueue(SystemClock.elapsedRealtime(),playback.frames());
                    }
                    if(packet==null)continue; // queue empty is not proof of native underrun
                    if(!packet.playbackFresh(SystemClock.elapsedRealtime())){
                        if(playbackCurrent(trackEpoch)&&MainActivity.playbackMuteState().allows(muteEpoch))ageDrops.playback();
                        fade.reset();playbackFailed();continue;
                    }
                    if(track==null||!playbackAudible(trackEpoch,muteEpoch))continue;
                    muteState=MainActivity.playbackMuteState();
                    // Mute/unmute can happen while waiting. Discard this old
                    // packet, clear the queue and retire the track at the next epoch.
                    if(!muteState.allows(muteEpoch)||!playbackAudible(trackEpoch,muteEpoch))continue;
                    float vol=muteState.gain();
                    if(vol!=lastVolume){checkedTrackVolume(track,vol);lastVolume=vol;}
                    // Only transform a queued PLAYBACK packet, once. Retried partial
                    // writes use the same bytes; progress counts actual accepted frames.
                    fade.preparePacket(packet.sequence,packet.data);
                    int offset=0;long startedAt=SystemClock.elapsedRealtime();boolean receiptsCurrent=true;
                    while(offset<packet.data.length){
                        long now=SystemClock.elapsedRealtime();
                        if(!playbackCurrent(trackEpoch,now)||!MainActivity.playbackMuteState().allows(muteEpoch)
                                ||!AudioWire.PlaybackFreshness.writeWindow(packet,startedAt,now))break;
                        // No monitor held across JNI; once the native syscall begins,
                        // its already-entered write cannot be atomically recalled.
                        int written=track.write(packet.data,offset,packet.data.length-offset,AudioTrack.WRITE_NON_BLOCKING);
                        if(written<0)throw new IOException("AudioTrack write failed");
                        if(written==0){Thread.sleep(2);continue;}
                        if(!fade.accept(written)){
                            // Framing is no longer trustworthy. Fail this endpoint
                            // closed until playback authorization changes.
                            playbackFailed();retirePlayback(trackOwner);trackOwner=null;track=null;failed=true;lastVolume=-1f;break;
                        }
                        // Account for bytes actually accepted before checking
                        // receipt freshness. Never retry late accepted bytes.
                        offset+=written;
                        if(!playbackWritten(trackEpoch,muteEpoch,packet,startedAt,written/4,track)){
                            receiptsCurrent=false;break;
                        }
                    }
                    // An observed revoke/mute cannot leave even a completed write's
                    // sequence proof behind. Already-entered native writes are not recalled.
                    if(offset<packet.data.length&&!packet.playbackFresh(SystemClock.elapsedRealtime())){
                        if(track!=null&&playbackCurrent(trackEpoch)&&MainActivity.playbackMuteState().allows(muteEpoch))ageDrops.playback();
                        playbackFailed();
                    }
                    if(receiptsCurrent&&playbackCurrent(trackEpoch)&&MainActivity.playbackMuteState().allows(muteEpoch))fade.finish();
                    else fade.reset(); // late final write also breaks sequence continuity
                }
            }catch(Exception e){if(!closed){Log.w(TAG,"Playback interrupted",e);close();}}
            finally{fade.reset();playbackFailed();retirePlayback(trackOwner);}
        }
        // Written only by the mic worker. Diagnostics do not authorize any native call.
        private AudioWire.StereoReason stereoReason=AudioWire.StereoReason.CREATE_UNAVAILABLE;
        private AudioRecord createRecord(int channels,long intent){
            if(!captureAllowed(intent)||CAPTURE.uncertain())return null;
            final boolean stereo=channels==2;
            if(stereo)stereoReason=AudioWire.StereoReason.CREATE_UNAVAILABLE;
            int mask=stereo?AudioFormat.CHANNEL_IN_STEREO:AudioFormat.CHANNEL_IN_MONO;
            final int min;
            try{min=AudioRecord.getMinBufferSize(AudioWire.RATE,mask,AudioFormat.ENCODING_PCM_16BIT);}
            catch(RuntimeException e){if(stereo)stereoReason=AudioWire.StereoReason.RECORD_EXCEPTION;throw e;}
            if(min<=0){if(stereo)stereoReason=AudioWire.StereoReason.MIN_BUFFER;return null;}
            if(!captureAllowed(intent))return null;
            return CAPTURE.start(
                    () -> captureAllowed(intent),
                    () -> {
                        try{return new AudioRecord(MediaRecorder.AudioSource.MIC,AudioWire.RATE,mask,
                                AudioFormat.ENCODING_PCM_16BIT,Math.max(min,AudioWire.MAX_FRAMES*channels*4));}
                        catch(RuntimeException e){if(stereo)stereoReason=AudioWire.StereoReason.RECORD_EXCEPTION;throw e;}
                    },
                    r -> {
                        try{
                            if(r.getState()!=AudioRecord.STATE_INITIALIZED){if(stereo)stereoReason=AudioWire.StereoReason.INIT_STATE;return false;}
                            if(r.getSampleRate()!=AudioWire.RATE){if(stereo)stereoReason=AudioWire.StereoReason.RATE;return false;}
                            if(r.getChannelCount()!=channels){if(stereo)stereoReason=AudioWire.StereoReason.CHANNEL_COUNT;return false;}
                            return true;
                        }catch(RuntimeException e){if(stereo)stereoReason=AudioWire.StereoReason.RECORD_EXCEPTION;throw e;}
                    },
                    r -> {
                        try{
                            r.startRecording();
                            if(!captureAllowed(intent))return false;
                            if(r.getRecordingState()!=AudioRecord.RECORDSTATE_RECORDING){if(stereo)stereoReason=AudioWire.StereoReason.RECORD_STATE;return false;}
                            return true;
                        }catch(RuntimeException e){if(stereo)stereoReason=AudioWire.StereoReason.RECORD_EXCEPTION;throw e;}
                    });
        }
        private boolean trueStereo(AudioRecord r){
            if(Build.VERSION.SDK_INT<28||r==null||r.getChannelCount()!=2){stereoReason=AudioWire.StereoReason.CHANNEL_COUNT;return false;}
            try{
                List<MicrophoneInfo> active=r.getActiveMicrophones();ArrayList<Integer> ids=new ArrayList<>(),ch=new ArrayList<>();
                boolean hadNonDirect=false;
                for(int i=0;i<active.size();i++)for(Pair<Integer,Integer> map:active.get(i).getChannelMapping())
                    if(map.second==MicrophoneInfo.CHANNEL_MAPPING_DIRECT){ids.add(active.get(i).getId());ch.add(map.first);}
                    else hadNonDirect=true;
                int[] a=new int[ids.size()],b=new int[ch.size()];for(int i=0;i<a.length;i++){a[i]=ids.get(i);b[i]=ch.get(i);}
                stereoReason=AudioWire.directStereoReason(a,b,hadNonDirect);
                return stereoReason==AudioWire.StereoReason.VERIFIED;
            }catch(Exception unavailable){stereoReason=AudioWire.StereoReason.MAPPING_EXCEPTION;return false;}
        }
        private void releaseRecord(AudioRecord r){CAPTURE.close(r);}
        private void micLoop(){
            try{android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);}catch(RuntimeException ignored){}
            AudioRecord record=null;int channels=0,fill=0;byte[] buffer=null;boolean failed=false,foreground=false,captureOwned=false;long nextRouteCheck=0,activeIntent=-1,lastScreenAudit=-1;
            AudioCapture.OwnershipAttempt ownershipAttempt=new AudioCapture.OwnershipAttempt();
            AudioWire.StereoReport stereoReport=new AudioWire.StereoReport();boolean routeDowngrade=false;
            AudioWire.MicFillDeadline fillDeadline=new AudioWire.MicFillDeadline();
            try{
                while(!closed&&fresh()){
                    // Per-read socket timeouts alone do not bound an incomplete
                    // packet trickle. Revoke stale capture even with a live lease.
                    revokeStaleMic();
                    long requestedIntent=micIntent.stamp();
                    if(!micIntent.current(requestedIntent)||activeIntent!=requestedIntent){
                        releaseRecord(record);record=null;channels=0;fill=0;fillDeadline.reset();failed=false;ownershipAttempt.reset();statusMic(0);
                        stereoReport.reset();routeDowngrade=false;stereoReason=AudioWire.StereoReason.CREATE_UNAVAILABLE;
                        if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}
                        if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}
                        activeIntent=requestedIntent;lastScreenAudit=-1;
                        if(!micIntent.current(requestedIntent)){synchronized(this){if(!closed&&!micIntent.wanted())wait(100);}continue;}
                    }
                    final long intent=activeIntent;
                    if(!captureAllowed(intent))continue;
                    // Audit independently of the broadcast, only on the owning mic worker.
                    // A false/unknown result revokes the epoch before any subsequent read/send.
                    long auditNow=SystemClock.elapsedRealtime();
                    if(AudioWire.ScreenMicGate.auditDue(lastScreenAudit,auditNow)){
                        lastScreenAudit=auditNow;
                        if(!service.auditScreenMic(AudioDuplex.this)){revokeScreenMic();continue;}
                    }
                    if(!captureAllowed(intent))continue;
                    if(record==null&&!failed){
                        AudioCapture.Ownership ownership=ownershipAttempt.attempt(CAPTURE_OWNED,
                                () -> captureAllowed(intent),
                                () -> service.checkSelfPermission(Manifest.permission.RECORD_AUDIO)==PackageManager.PERMISSION_GRANTED,
                                CAPTURE::uncertain,SystemClock::elapsedRealtime);
                        if(ownership==AudioCapture.Ownership.REVOKED)continue;
                        if(ownership==AudioCapture.Ownership.BUSY){
                            statusMic(0);
                            synchronized(this){if(captureAllowed(intent))wait(100);}
                            continue;
                        }
                        if(ownership!=AudioCapture.Ownership.ACQUIRED){failed=true;statusMic(0);continue;}
                        captureOwned=true;
                        if(!captureAllowed(intent)||!service.prepareAudioMic(AudioDuplex.this,screenMicApproval)){CAPTURE_OWNED.set(false);captureOwned=false;failed=true;statusMic(0);continue;}
                        foreground=true;
                        if(!captureAllowed(intent))continue;
                        boolean tryingStereo=false;
                        try{
                            if(Build.VERSION.SDK_INT<28)stereoReason=AudioWire.StereoReason.SDK_UNSUPPORTED;
                            if(Build.VERSION.SDK_INT>=28&&captureAllowed(intent)){
                                tryingStereo=true;record=createRecord(2,intent);
                                if(record!=null&&(!captureAllowed(intent)||!trueStereo(record)||!captureAllowed(intent))){
                                    releaseRecord(record);record=null;
                                }
                            }
                            if(record!=null)channels=2;
                            else if(captureAllowed(intent)&&!CAPTURE.uncertain()){tryingStereo=false;record=createRecord(1,intent);channels=1;}
                        }catch(RuntimeException e){
                            if(tryingStereo)stereoReason=AudioWire.StereoReason.RECORD_EXCEPTION;
                            releaseRecord(record);record=null;
                            if(captureAllowed(intent)&&!CAPTURE.uncertain()){try{record=createRecord(1,intent);channels=1;}catch(RuntimeException ignored){record=null;}}
                        }
                        if(record!=null&&!captureAllowed(intent)){releaseRecord(record);record=null;}
                        if(record==null){failed=true;statusMic(0);service.finishAudioMic(AudioDuplex.this);foreground=false;CAPTURE_OWNED.set(false);captureOwned=false;continue;}
                        buffer=acquireMicBuffer(AudioWire.MAX_FRAMES*channels*2);fill=0;fillDeadline.reset();nextRouteCheck=SystemClock.elapsedRealtime()+1000;
                    }
                    if(record==null){synchronized(this){if(!closed)wait(100);}continue;}
                    if(!captureAllowed(intent))continue;
                    if(channels==2&&SystemClock.elapsedRealtime()>=nextRouteCheck){
                        nextRouteCheck=SystemClock.elapsedRealtime()+1000;
                        if(!trueStereo(record)||!captureAllowed(intent)){
                            routeDowngrade=true;
                            releaseRecord(record);record=null;statusMic(0);
                            if(captureAllowed(intent)&&!CAPTURE.uncertain()){try{record=createRecord(1,intent);}catch(RuntimeException ignored){}}
                            if(record!=null&&!captureAllowed(intent)){releaseRecord(record);record=null;}
                            if(record==null){failed=true;if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}continue;}
                            channels=1;fill=0;fillDeadline.reset();buffer=acquireMicBuffer(AudioWire.MAX_FRAMES*2);
                        }
                    }
                    if(!captureAllowed(intent))continue;
                    if(!fillDeadline.beforeRead(fill,SystemClock.elapsedRealtime())){if(fill>0)ageDrops.mic();fill=0;fillDeadline.reset();continue;}
                    int read=record.read(buffer,fill,buffer.length-fill,AudioRecord.READ_NON_BLOCKING);
                    if(!captureAllowed(intent))continue;
                    if(read<0){releaseRecord(record);record=null;statusMic(0);failed=true;if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}continue;}
                    if(!fillDeadline.fresh(SystemClock.elapsedRealtime())){if(fill>0||read>0)ageDrops.mic();fill=0;fillDeadline.reset();continue;}
                    if(read==0){Thread.sleep(2);continue;}
                    fill+=read;
                    if(fill==buffer.length){
                        boolean queued=false;
                        synchronized(this){
                            if(captureAllowed(intent)&&fillDeadline.fresh(SystemClock.elapsedRealtime())){
                                AudioWire.Packet dropped=offerLatest(mic,fillDeadline.stamp(new AudioWire.Packet(AudioWire.MIC,channels,AudioWire.MAX_FRAMES,0,buffer)),2);
                                if(dropped!=null)recycleMicBuffer(dropped.data);
                                long receiptAt=SystemClock.elapsedRealtime();
                                if(captureAllowed(intent)&&fillDeadline.fresh(receiptAt))
                                    micProof.queued(intent,screenMicApproval,channels,receiptAt);
                                statusMic(channels);
                                notifyAll();
                                queued=true;
                            }else if(captureAllowed(intent)){ageDrops.mic();}
                        }
                        if(queued){
                            buffer=acquireMicBuffer(AudioWire.MAX_FRAMES*channels*2);
                            String diagnostic=stereoReport.queued(channels,stereoReason,routeDowngrade);
                            // Local, fixed-format event only on actual authorized PCM publication.
                            if(diagnostic!=null)try{Log.i(TAG,diagnostic);}catch(RuntimeException ignored){}
                        }
                        fill=0;fillDeadline.reset();
                    }
                }
            }catch(Exception e){if(!closed)Log.w(TAG,"Mic unavailable",e);}
            finally{releaseRecord(record);statusMic(0);if(foreground)service.finishAudioMic(AudioDuplex.this);if(captureOwned)CAPTURE_OWNED.set(false);}
        }
        @Override public synchronized void close(){clearRouteObservation();retireDiagnostic();closed=true;playWanted=false;micIntent.setWanted(false);playbackProof.control(false);micChannels=0;micProof.failed();playback.clear();mic.clear();notifyAll();try{peer.close();}catch(IOException ignored){}}
        void awaitWorkers(){
            boolean interrupted=Thread.interrupted();
            try {
                for(Thread t:new Thread[]{writerThread,playThread,micThread}){
                    if(t==null)continue;
                    long deadline=SystemClock.elapsedRealtime()+1000;
                    while(t.isAlive()){
                        long remaining=deadline-SystemClock.elapsedRealtime();
                        if(remaining<=0)break;
                        try{t.join(remaining);}catch(InterruptedException ignored){interrupted=true;}
                    }
                }
            }finally{if(interrupted)Thread.currentThread().interrupt();}
        }
    }
}
