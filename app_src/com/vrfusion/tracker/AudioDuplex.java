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
    private static volatile boolean captureUncertain;
    private final VRFusionService service;
    private final InetAddress selectedPc;
    private final String token;
    private final PcTrackingLease.AudioLease lease;
    private volatile boolean closed, ready;
    private volatile ServerSocket listener;
    private volatile Socket accepting;
    private volatile Connection current;
    AudioDuplex(VRFusionService service,InetAddress selectedPc,String token){this.service=service;this.selectedPc=selectedPc;this.token=token;this.lease=new PcTrackingLease.AudioLease(token,SystemClock.elapsedRealtime());}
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
        final ArrayDeque<AudioWire.Packet> playback=new ArrayDeque<>(2), mic=new ArrayDeque<>(2);
        volatile boolean closed,playWanted,micWanted;
        volatile int micChannels;
        final AudioWire.ControlState control=new AudioWire.ControlState();
        final AudioWire.PlaybackFreshness playbackProof=new AudioWire.PlaybackFreshness();
        int lastStatus=-1,lastChannels=-1, nextPlaybackSequence, nextMicSequence;
        long lastControlAt, lastStatusAt;
        Thread playThread,micThread,writerThread;
        Connection(Socket peer,InputStream in,OutputStream out){this.peer=peer;this.in=in;this.out=out;}
        void run()throws IOException {
            writerThread=new Thread(this::writeLoop,"VRFusion-AudioWriter");
            playThread=new Thread(this::playLoop,"VRFusion-AudioPlayback");
            micThread=new Thread(this::micLoop,"VRFusion-AudioMic");
            lastControlAt=SystemClock.elapsedRealtime();
            writerThread.start();playThread.start();micThread.start();
            while(!closed&&fresh()){
                AudioWire.Packet packet=AudioWire.read(in);
                if(packet.type==AudioWire.CONTROL){lastControlAt=SystemClock.elapsedRealtime();setRemote(packet.sequence);}
                else if(packet.type==AudioWire.PLAYBACK){
                    if(packet.sequence!=nextPlaybackSequence++)throw new IOException("invalid playback sequence");
                    if(SystemClock.elapsedRealtime()-lastControlAt>2500)throw new IOException("audio control lease expired");
                    synchronized(this){if(playWanted){offerLatest(playback,packet);notifyAll();}}
                }
                else throw new IOException("unexpected PC audio packet");
            }
        }
        private void offerLatest(ArrayDeque<AudioWire.Packet> queue,AudioWire.Packet packet){if(queue.size()==2)queue.removeFirst();queue.addLast(packet);}
        private synchronized void setRemote(int flags){control.remote(flags);applyControl();}
        synchronized void toggleLocalMic(){control.toggleLocalMic();applyControl();}
        synchronized void muteLocalMic(){control.muteLocalMic();applyControl();}
        private void applyControl(){
            boolean changed=playWanted!=control.playback||micWanted!=control.microphone;
            playWanted=control.playback;micWanted=control.microphone;
            playbackProof.control(playWanted&&!closed);
            if(!playWanted)playback.clear();
            if(!micWanted){mic.clear();micChannels=0;}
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
        private synchronized void statusMic(int channels){
            int actual=micWanted&&!closed?channels:0;if(actual!=micChannels){micChannels=actual;notifyAll();}
        }
        private void writeLoop(){
            try{
                while(!closed&&fresh()){
                    AudioWire.Packet packet;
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
                    }
                    if(packet.type!=AudioWire.MIC)AudioWire.write(out,packet);
                    else if(!closed&&fresh()&&micWanted&&micChannels==packet.channels)AudioWire.write(out,new AudioWire.Packet(AudioWire.MIC,packet.channels,packet.frames,nextMicSequence++,packet.data));
                }
            }catch(IOException|InterruptedException|RuntimeException e){close();}
        }
        private AudioTrack createTrack(){
            int min=AudioTrack.getMinBufferSize(AudioWire.RATE,AudioFormat.CHANNEL_OUT_STEREO,AudioFormat.ENCODING_PCM_16BIT);
            if(min<=0)return null;
            AudioTrack.Builder b=new AudioTrack.Builder().setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                .setAudioFormat(new AudioFormat.Builder().setSampleRate(AudioWire.RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build())
                .setTransferMode(AudioTrack.MODE_STREAM).setBufferSizeInBytes(Math.max(min,AudioWire.MAX_FRAMES*8));
            if(Build.VERSION.SDK_INT>=26)b.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY);
            AudioTrack t=b.build();
            if(t.getState()!=AudioTrack.STATE_INITIALIZED||t.getSampleRate()!=AudioWire.RATE||t.getChannelCount()!=2){t.release();return null;}
            return t;
        }
        private void playLoop(){
            AudioTrack track=null;boolean failed=false;
            try{
                while(!closed&&fresh()){
                    if(!playWanted){if(track!=null){track.release();track=null;}failed=false;playbackFailed();synchronized(this){if(!closed&&!playWanted)wait(100);}continue;}
                    if(track==null&&!failed){try{track=createTrack();if(track==null)failed=true;else{track.setVolume(MainActivity.phoneAudioMuted?0f:1f);track.play();}}catch(RuntimeException e){failed=true;Log.w(TAG,"Playback unavailable",e);if(track!=null){track.release();track=null;}}}
                    AudioWire.Packet packet;
                    synchronized(this){if(playback.isEmpty()&&!closed&&playWanted)wait(100);packet=playback.pollFirst();}
                    if(packet==null)continue; // transient queue wake does not erase real write proof
                    if(track==null||!playWanted)continue;
                    track.setVolume(MainActivity.phoneAudioMuted?0f:1f);
                    int offset=0;long deadline=SystemClock.elapsedRealtime()+20;
                    while(!closed&&fresh()&&playWanted&&offset<packet.data.length&&SystemClock.elapsedRealtime()<deadline){
                        int written=track.write(packet.data,offset,packet.data.length-offset,AudioTrack.WRITE_NON_BLOCKING);
                        if(written<0)throw new IOException("AudioTrack write failed");if(written==0){Thread.sleep(2);continue;}offset+=written;playbackWritten();
                    }
                }
            }catch(Exception e){if(!closed)Log.w(TAG,"Playback interrupted",e);}
            finally{playbackFailed();if(track!=null)try{track.release();}catch(RuntimeException ignored){}}
        }
        private AudioRecord createRecord(int channels){
            int mask=channels==2?AudioFormat.CHANNEL_IN_STEREO:AudioFormat.CHANNEL_IN_MONO;
            int min=AudioRecord.getMinBufferSize(AudioWire.RATE,mask,AudioFormat.ENCODING_PCM_16BIT);
            if(min<=0)return null;
            AudioRecord r=new AudioRecord(MediaRecorder.AudioSource.MIC,AudioWire.RATE,mask,AudioFormat.ENCODING_PCM_16BIT,Math.max(min,AudioWire.MAX_FRAMES*channels*4));
            if(r.getState()!=AudioRecord.STATE_INITIALIZED||r.getSampleRate()!=AudioWire.RATE||r.getChannelCount()!=channels){r.release();return null;}
            try{r.startRecording();if(r.getRecordingState()!=AudioRecord.RECORDSTATE_RECORDING){r.release();return null;}return r;}
            catch(RuntimeException e){r.release();return null;}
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
        private void releaseRecord(AudioRecord r){if(r!=null){try{r.stop();}catch(RuntimeException ignored){}try{r.release();}catch(RuntimeException uncertain){captureUncertain=true;Log.w(TAG,"AudioRecord release uncertain; capture quarantined until process restart");}}}
        private void micLoop(){
            AudioRecord record=null;int channels=0,fill=0;byte[] buffer=null;boolean failed=false,foreground=false,captureOwned=false;long nextRouteCheck=0;
            try{
                while(!closed&&fresh()){
                    if(!micWanted){releaseRecord(record);record=null;channels=0;fill=0;failed=false;statusMic(0);if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}synchronized(this){if(!closed&&!micWanted)wait(100);}continue;}
                    if(record==null&&!failed){
                        if(service.checkSelfPermission(Manifest.permission.RECORD_AUDIO)!=PackageManager.PERMISSION_GRANTED||captureUncertain||!CAPTURE_OWNED.compareAndSet(false,true)){failed=true;statusMic(0);continue;}
                        captureOwned=true;
                        if(!service.prepareAudioMic(AudioDuplex.this)){CAPTURE_OWNED.set(false);captureOwned=false;failed=true;statusMic(0);continue;}
                        foreground=true;
                        try{if(Build.VERSION.SDK_INT>=28){record=createRecord(2);if(!trueStereo(record)){releaseRecord(record);record=null;}}if(record!=null)channels=2;else{record=createRecord(1);channels=1;}}
                        catch(RuntimeException e){releaseRecord(record);record=null;try{record=createRecord(1);channels=1;}catch(RuntimeException ignored){record=null;}}
                        if(record==null){failed=true;statusMic(0);service.finishAudioMic(AudioDuplex.this);foreground=false;CAPTURE_OWNED.set(false);captureOwned=false;continue;}
                        buffer=new byte[AudioWire.MAX_FRAMES*channels*2];fill=0;nextRouteCheck=SystemClock.elapsedRealtime()+1000;
                    }
                    if(record==null){synchronized(this){if(!closed)wait(100);}continue;}
                    if(channels==2&&SystemClock.elapsedRealtime()>=nextRouteCheck){nextRouteCheck=SystemClock.elapsedRealtime()+1000;if(!trueStereo(record)){releaseRecord(record);record=null;statusMic(0);try{record=createRecord(1);}catch(RuntimeException ignored){}channels=1;fill=0;buffer=new byte[AudioWire.MAX_FRAMES*2];if(record==null){failed=true;if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}continue;}}}
                    int read=record.read(buffer,fill,buffer.length-fill,AudioRecord.READ_NON_BLOCKING);
                    if(read<0){releaseRecord(record);record=null;statusMic(0);failed=true;if(foreground){service.finishAudioMic(AudioDuplex.this);foreground=false;}if(captureOwned){CAPTURE_OWNED.set(false);captureOwned=false;}continue;}
                    if(read==0){Thread.sleep(2);continue;}
                    fill+=read;
                    if(fill==buffer.length){synchronized(this){if(!closed&&fresh()&&micWanted){offerLatest(mic,new AudioWire.Packet(AudioWire.MIC,channels,AudioWire.MAX_FRAMES,0,buffer.clone()));statusMic(channels);notifyAll();}}fill=0;}
                }
            }catch(Exception e){if(!closed)Log.w(TAG,"Mic unavailable",e);}
            finally{releaseRecord(record);statusMic(0);if(foreground)service.finishAudioMic(AudioDuplex.this);if(captureOwned)CAPTURE_OWNED.set(false);}
        }
        @Override public synchronized void close(){closed=true;playWanted=micWanted=false;playbackProof.control(false);micChannels=0;playback.clear();mic.clear();notifyAll();try{peer.close();}catch(IOException ignored){}}
        void awaitWorkers(){for(Thread t:new Thread[]{writerThread,playThread,micThread})if(t!=null)try{t.join(1000);}catch(InterruptedException ignored){Thread.currentThread().interrupt();}}
    }
}
