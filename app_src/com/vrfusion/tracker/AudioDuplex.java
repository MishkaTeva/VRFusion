package com.vrfusion.tracker;

import android.Manifest;
import android.content.pm.PackageManager;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.AudioTrack;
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
    int micChannels(){Connection c=current;return fresh()&&c!=null&&!c.closed?c.micChannels:0;}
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
                    if(!AudioWire.handshake(in,token)||!fresh())continue;
                    Connection c=new Connection(peer,in,out);
                    current=c;
                    try{AudioWire.ack(out);c.run();}finally{c.close();c.awaitWorkers();if(current==c)current=null;}
                }catch(IOException|RuntimeException e){if(!closed)Log.w(TAG,"Audio peer ended",e);}
                finally{accepting=null;}
            }
        }catch(IOException|RuntimeException e){if(!closed)Log.w(TAG,"Audio listener unavailable",e);}
        finally{ready=false;closed=true;listener=null;}
    }
    void toggleLocalMic(){Connection c=current;if(c!=null)c.toggleLocalMic();}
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
        final ArrayDeque<byte[]> freeMicBuffers=new ArrayDeque<>(3);
        int activeMicBytes;
        final byte[] readHeader=new byte[AudioWire.HEADER], writeHeader=new byte[AudioWire.HEADER];
        volatile boolean closed,playWanted;
        final AudioCapture.Intent micIntent = new AudioCapture.Intent();
        volatile int micChannels;
        final AudioWire.ControlState control=new AudioWire.ControlState();
        final AudioWire.PlaybackFreshness playbackProof=new AudioWire.PlaybackFreshness();
        int lastStatus=-1,lastChannels=-1, nextPlaybackSequence;
        long lastControlAt, lastStatusAt;
        Thread playThread,micThread,writerThread;
        Connection(Socket peer,InputStream in,OutputStream out){this.peer=peer;this.in=in;this.out=out;}
        void run()throws IOException {
            if(closed||!fresh())return;
            writerThread=new Thread(this::writeLoop,"VRFusion-AudioWriter");
            playThread=new Thread(this::playLoop,"VRFusion-AudioPlayback");
            micThread=new Thread(this::micLoop,"VRFusion-AudioMic");
            lastControlAt=SystemClock.elapsedRealtime();
            writerThread.start();playThread.start();micThread.start();
            while(!closed&&fresh()){
                AudioWire.Packet packet=AudioWire.read(in,readHeader);
                if(packet.type==AudioWire.CONTROL){lastControlAt=SystemClock.elapsedRealtime();setRemote(packet.sequence);}
                else if(packet.type==AudioWire.PLAYBACK){
                    if(packet.sequence!=nextPlaybackSequence++)throw new IOException("invalid playback sequence");
                    if(SystemClock.elapsedRealtime()-lastControlAt>2500)throw new IOException("audio control lease expired");
                    synchronized(this){if(playWanted){playback.offerLatest(packet);notifyAll();}}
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
        private synchronized void setRemote(int flags){control.remote(flags);applyControl();}
        synchronized void toggleLocalMic(){control.toggleLocalMic();applyControl();}
        synchronized void muteLocalMic(){control.muteLocalMic();applyControl();}
        private void applyControl(){
            boolean changed=playWanted!=control.playback||micIntent.wanted()!=control.microphone;
            playWanted=control.playback;micIntent.setWanted(control.microphone);
            playbackProof.control(playWanted&&!closed);
            if(!playWanted)playback.clear();
            if(!micIntent.wanted()){mic.clear();micChannels=0;}
            if(changed)notifyAll();
        }
        synchronized boolean isPlaybackActive(){return !closed&&fresh()&&playbackProof.active(SystemClock.elapsedRealtime());}
        private synchronized void playbackWritten(){
            long now=SystemClock.elapsedRealtime();boolean was=playbackProof.active(now);
            if(!closed&&fresh()&&playWanted)playbackProof.wrote(now);
            if(was!=playbackProof.active(now))notifyAll();
        }
        private synchronized void playbackFailed(){
            boolean was=playbackProof.active(SystemClock.elapsedRealtime());playbackProof.failed();if(was)notifyAll();
        }
        private boolean captureAllowed(long intent) {
            return !closed && fresh() && micIntent.current(intent);
        }
        private synchronized void statusMic(int channels){
            int actual=micIntent.wanted()&&!closed?channels:0;if(actual!=micChannels){micChannels=actual;notifyAll();}
        }
        private void writeLoop(){
            try{
                while(!closed&&fresh()){
                    AudioWire.Packet packet;
                    long intent;
                    synchronized(this){
                        int flags=(isPlaybackActive()?1:0)|(micChannels>0?2:0);
                        while(!closed&&fresh()&&mic.isEmpty()&&flags==lastStatus&&micChannels==lastChannels&&SystemClock.elapsedRealtime()-lastStatusAt<800){
                            long now=SystemClock.elapsedRealtime();
                            long delay=Math.min(800-(now-lastStatusAt),playbackProof.remaining(now));
                            wait(Math.max(1,delay));flags=(isPlaybackActive()?1:0)|(micChannels>0?2:0);
                        }
                        if(closed||!fresh())return;
                        if(flags!=lastStatus||micChannels!=lastChannels||SystemClock.elapsedRealtime()-lastStatusAt>=800){
                            lastStatus=flags;lastChannels=micChannels;lastStatusAt=SystemClock.elapsedRealtime();packet=new AudioWire.Packet(AudioWire.STATUS,lastChannels,0,flags,new byte[0]);
                        }else packet=mic.removeFirst();
                        intent=micIntent.stamp();
                    }
                    if(packet.type!=AudioWire.MIC)AudioWire.write(out,packet,writeHeader);
                    else{
                        try{if(captureAllowed(intent)&&micChannels==packet.channels)micSequence.write(out,packet,writeHeader);}
                        finally{synchronized(this){recycleMicBuffer(packet.data);}}
                    }
                }
            }catch(IOException|InterruptedException|RuntimeException e){close();}
        }
        private AudioTrack createTrack(){
            int min=AudioTrack.getMinBufferSize(AudioWire.RATE,AudioFormat.CHANNEL_OUT_STEREO,AudioFormat.ENCODING_PCM_16BIT);
            if(min<=0)return null;
            AudioTrack.Builder b=new AudioTrack.Builder().setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                .setAudioFormat(new AudioFormat.Builder().setSampleRate(AudioWire.RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build())
                .setTransferMode(AudioTrack.MODE_STREAM).setBufferSizeInBytes(Math.max(min,AudioWire.MAX_FRAMES*16));
            if(Build.VERSION.SDK_INT>=26)b.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY);
            AudioTrack t=b.build();
            if(t.getState()!=AudioTrack.STATE_INITIALIZED||t.getSampleRate()!=AudioWire.RATE||t.getChannelCount()!=2){t.release();return null;}
            return t;
        }
        private void playLoop(){
            try{android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);}catch(RuntimeException ignored){}
            AudioTrack track=null;boolean failed=false;float lastVolume=-1f;
            try{
                while(!closed&&fresh()){
                    if(!playWanted){if(track!=null){track.release();track=null;lastVolume=-1f;}failed=false;playbackFailed();synchronized(this){if(!closed&&!playWanted)wait(100);}continue;}
                    if(track==null&&!failed){try{track=createTrack();if(track==null)failed=true;else{lastVolume=MainActivity.phoneAudioMuted?0f:1f;track.setVolume(lastVolume);track.play();}}catch(RuntimeException e){failed=true;lastVolume=-1f;Log.w(TAG,"Playback unavailable",e);if(track!=null){track.release();track=null;}}}
                    AudioWire.Packet packet;
                    synchronized(this){if(playback.isEmpty()&&!closed&&playWanted)wait(100);packet=playback.pollFirst();}
                    if(packet==null)continue; // transient queue wake does not erase real write proof
                    if(track==null||!playWanted)continue;
                    float vol=MainActivity.phoneAudioMuted?0f:1f;
                    if(vol!=lastVolume){track.setVolume(vol);lastVolume=vol;}
                    int offset=0;long deadline=SystemClock.elapsedRealtime()+20;
                    while(!closed&&fresh()&&playWanted&&offset<packet.data.length&&SystemClock.elapsedRealtime()<deadline){
                        int written=track.write(packet.data,offset,packet.data.length-offset,AudioTrack.WRITE_NON_BLOCKING);
                        if(written<0)throw new IOException("AudioTrack write failed");if(written==0){Thread.sleep(2);continue;}offset+=written;playbackWritten();
                    }
                }
            }catch(Exception e){if(!closed){Log.w(TAG,"Playback interrupted",e);close();}}
            finally{playbackFailed();if(track!=null)try{track.release();}catch(RuntimeException ignored){}}
        }
        private AudioRecord createRecord(int channels,long intent){
            if(!captureAllowed(intent)||CAPTURE.uncertain())return null;
            int mask=channels==2?AudioFormat.CHANNEL_IN_STEREO:AudioFormat.CHANNEL_IN_MONO;
            int min=AudioRecord.getMinBufferSize(AudioWire.RATE,mask,AudioFormat.ENCODING_PCM_16BIT);
            if(min<=0||!captureAllowed(intent))return null;
            return CAPTURE.start(
                    () -> captureAllowed(intent),
                    () -> new AudioRecord(MediaRecorder.AudioSource.MIC,AudioWire.RATE,mask,
                            AudioFormat.ENCODING_PCM_16BIT,Math.max(min,AudioWire.MAX_FRAMES*channels*4)),
                    r -> r.getState()==AudioRecord.STATE_INITIALIZED&&r.getSampleRate()==AudioWire.RATE&&r.getChannelCount()==channels,
                    r -> {
                        r.startRecording();
                        return captureAllowed(intent)&&r.getRecordingState()==AudioRecord.RECORDSTATE_RECORDING;
                    });
        }
        private boolean trueStereo(AudioRecord r){
            if(Build.VERSION.SDK_INT<28||r==null||r.getChannelCount()!=2)return false;
            try{
                List<MicrophoneInfo> active=r.getActiveMicrophones();ArrayList<Integer> ids=new ArrayList<>(),ch=new ArrayList<>();
                for(int i=0;i<active.size();i++)for(Pair<Integer,Integer> map:active.get(i).getChannelMapping())
                    if(map.second==MicrophoneInfo.CHANNEL_MAPPING_DIRECT){ids.add(active.get(i).getId());ch.add(map.first);}
                int[] a=new int[ids.size()],b=new int[ch.size()];for(int i=0;i<a.length;i++){a[i]=ids.get(i);b[i]=ch.get(i);}return AudioWire.distinctDirectStereo(a,b);
            }catch(Exception unavailable){return false;}
        }
        private void releaseRecord(AudioRecord r){CAPTURE.close(r);}
        private void micLoop(){
            try{android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);}catch(RuntimeException ignored){}
            AudioRecord record=null;int channels=0,fill=0;byte[] buffer=null;boolean failed=false,foreground=false,captureOwned=false;long nextRouteCheck=0,activeIntent=-1;
            AudioCapture.OwnershipAttempt ownershipAttempt=new AudioCapture.OwnershipAttempt();
            try{
                while(!closed&&fresh()){
                    long requestedIntent=micIntent.stamp();
                    if(!micIntent.current(requestedIntent)||activeIntent!=requestedIntent){
                        releaseRecord(record);record=null;channels=0;fill=0;failed=false;ownershipAttempt.reset();statusMic(0);
                        if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}
                        if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}
                        activeIntent=requestedIntent;
                        if(!micIntent.current(requestedIntent)){synchronized(this){if(!closed&&!micIntent.wanted())wait(100);}continue;}
                    }
                    final long intent=activeIntent;
                    if(!captureAllowed(intent))continue;
                    if(record==null&&!failed){
                        AudioCapture.Ownership ownership=ownershipAttempt.attempt(CAPTURE_OWNED,
                                () -> captureAllowed(intent),
                                () -> service.checkSelfPermission(Manifest.permission.RECORD_AUDIO)==PackageManager.PERMISSION_GRANTED,
                                CAPTURE::uncertain,SystemClock.elapsedRealtime());
                        if(ownership==AudioCapture.Ownership.REVOKED)continue;
                        if(ownership==AudioCapture.Ownership.BUSY){
                            statusMic(0);
                            synchronized(this){if(captureAllowed(intent))wait(100);}
                            continue;
                        }
                        if(ownership!=AudioCapture.Ownership.ACQUIRED){failed=true;statusMic(0);continue;}
                        captureOwned=true;
                        if(!captureAllowed(intent)||!service.prepareAudioMic(AudioDuplex.this)){CAPTURE_OWNED.set(false);captureOwned=false;failed=true;statusMic(0);continue;}
                        foreground=true;
                        if(!captureAllowed(intent))continue;
                        try{
                            if(Build.VERSION.SDK_INT>=28&&captureAllowed(intent)){
                                record=createRecord(2,intent);
                                if(record!=null&&(!captureAllowed(intent)||!trueStereo(record)||!captureAllowed(intent))){
                                    releaseRecord(record);record=null;
                                }
                            }
                            if(record!=null)channels=2;
                            else if(captureAllowed(intent)&&!CAPTURE.uncertain()){record=createRecord(1,intent);channels=1;}
                        }catch(RuntimeException e){
                            releaseRecord(record);record=null;
                            if(captureAllowed(intent)&&!CAPTURE.uncertain()){try{record=createRecord(1,intent);channels=1;}catch(RuntimeException ignored){record=null;}}
                        }
                        if(record!=null&&!captureAllowed(intent)){releaseRecord(record);record=null;}
                        if(record==null){failed=true;statusMic(0);service.finishAudioMic(AudioDuplex.this);foreground=false;CAPTURE_OWNED.set(false);captureOwned=false;continue;}
                        buffer=acquireMicBuffer(AudioWire.MAX_FRAMES*channels*2);fill=0;nextRouteCheck=SystemClock.elapsedRealtime()+1000;
                    }
                    if(record==null){synchronized(this){if(!closed)wait(100);}continue;}
                    if(!captureAllowed(intent))continue;
                    if(channels==2&&SystemClock.elapsedRealtime()>=nextRouteCheck){
                        nextRouteCheck=SystemClock.elapsedRealtime()+1000;
                        if(!trueStereo(record)||!captureAllowed(intent)){
                            releaseRecord(record);record=null;statusMic(0);
                            if(captureAllowed(intent)&&!CAPTURE.uncertain()){try{record=createRecord(1,intent);}catch(RuntimeException ignored){}}
                            if(record!=null&&!captureAllowed(intent)){releaseRecord(record);record=null;}
                            if(record==null){failed=true;if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}continue;}
                            channels=1;fill=0;buffer=acquireMicBuffer(AudioWire.MAX_FRAMES*2);
                        }
                    }
                    if(!captureAllowed(intent))continue;
                    int read=record.read(buffer,fill,buffer.length-fill,AudioRecord.READ_NON_BLOCKING);
                    if(!captureAllowed(intent))continue;
                    if(read<0){releaseRecord(record);record=null;statusMic(0);failed=true;if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}continue;}
                    if(read==0){Thread.sleep(2);continue;}
                    fill+=read;
                    if(fill==buffer.length){
                        boolean queued=false;
                        synchronized(this){
                            if(captureAllowed(intent)){
                                AudioWire.Packet dropped=offerLatest(mic,new AudioWire.Packet(AudioWire.MIC,channels,AudioWire.MAX_FRAMES,0,buffer),2);
                                if(dropped!=null)recycleMicBuffer(dropped.data);
                                statusMic(channels);
                                notifyAll();
                                queued=true;
                            }
                        }
                        if(queued)buffer=acquireMicBuffer(AudioWire.MAX_FRAMES*channels*2);
                        fill=0;
                    }
                }
            }catch(Exception e){if(!closed)Log.w(TAG,"Mic unavailable",e);}
            finally{releaseRecord(record);statusMic(0);if(foreground)service.finishAudioMic(AudioDuplex.this);if(captureOwned)CAPTURE_OWNED.set(false);}
        }
        @Override public synchronized void close(){closed=true;playWanted=false;micIntent.setWanted(false);playbackProof.control(false);micChannels=0;playback.clear();mic.clear();notifyAll();try{peer.close();}catch(IOException ignored){}}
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
