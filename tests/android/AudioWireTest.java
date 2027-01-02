package com.vrfusion.tracker;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
public final class AudioWireTest {
    static void check(boolean b,String m){if(!b)throw new AssertionError(m);}
    static void bad(byte[] bytes)throws Exception {try{AudioWire.read(new ByteArrayInputStream(bytes));throw new AssertionError("accepted invalid framing");}catch(IOException expected){}}
    private static void waitFor(java.util.concurrent.CountDownLatch latch)throws Exception{
        check(latch.await(3,java.util.concurrent.TimeUnit.SECONDS),"playback worker phase timed out");
    }
    private static void waitWorker(Thread worker)throws Exception{
        worker.join(3000);check(!worker.isAlive(),"playback worker retirement timed out");
    }
    private static <T> AudioWire.PlaybackOwner.Lease<T> reserve(AudioWire.PlaybackOwner<T> owner){
        return owner.reserve(new AudioWire.PlaybackOwner.BusyRetry(),()->0L);
    }
    private static void playbackOwnership()throws Exception{
        final java.util.concurrent.CountDownLatch allocating=new java.util.concurrent.CountDownLatch(1),
                allocated=new java.util.concurrent.CountDownLatch(1),writing=new java.util.concurrent.CountDownLatch(1),
                wrote=new java.util.concurrent.CountDownLatch(1),retiring=new java.util.concurrent.CountDownLatch(1),
                released=new java.util.concurrent.CountDownLatch(1);
        final java.util.concurrent.atomic.AtomicReference<AudioWire.PlaybackOwner.Lease<Object>> old=new java.util.concurrent.atomic.AtomicReference<>();
        final java.util.concurrent.atomic.AtomicReference<Throwable> error=new java.util.concurrent.atomic.AtomicReference<>();
        final java.util.concurrent.atomic.AtomicInteger releases=new java.util.concurrent.atomic.AtomicInteger();
        final Object handle=new Object();
        AudioWire.PlaybackOwner<Object> owner=new AudioWire.PlaybackOwner<>(resource->{
            check(resource==handle,"exact allocated playback handle");
            releases.incrementAndGet();retiring.countDown();
            try{waitFor(released);}catch(Exception e){throw new AssertionError(e);}
        });
        Thread worker=new Thread(()->{
            try{
                AudioWire.PlaybackOwner.Lease<Object> lease=reserve(owner);check(lease!=null,"first playback owner");old.set(lease);
                check(lease.allocate(()->{allocating.countDown();try{waitFor(allocated);}catch(Exception e){throw new AssertionError(e);}return handle;})==handle,"retain returned handle");
                writing.countDown();waitFor(wrote); // synthetic native write, may outlive socket close
                check(lease.retire(),"same worker confirmed native release");
                check(!lease.retire(),"duplicate retirement blocked");
            }catch(Throwable failure){error.set(failure);}
        });worker.setDaemon(true);worker.start();
        waitFor(allocating);check(reserve(owner)==null,"startup already owns native slot");
        check(!old.get().retire(),"foreign thread cannot retire in-flight allocation");
        allocated.countDown();waitFor(writing);
        check(reserve(owner)==null&&!old.get().retire(),"blocked old write still owns after logical revoke");
        wrote.countDown();waitFor(retiring);check(reserve(owner)==null&&!old.get().retire(),"release in progress is not proof");
        // A waiter sees busy, is preempted before its next reserve, and
        // the old JNI release finishes after the budget. The fresh clock
        // check inside reserve must reject even though now physically idle.
        AudioWire.PlaybackOwner.BusyRetry deadline=new AudioWire.PlaybackOwner.BusyRetry();
        java.util.concurrent.atomic.AtomicLong clock=new java.util.concurrent.atomic.AtomicLong(100);
        check(owner.reserve(deadline,clock::get)==null&&!deadline.terminal(),"first busy observation");
        clock.set(2099);check(owner.reserve(deadline,clock::get)==null&&!deadline.terminal(),"last eligible millisecond still busy");
        java.util.concurrent.atomic.AtomicInteger reads=new java.util.concurrent.atomic.AtomicInteger();
        check(owner.reserve(deadline,()->{
            if(reads.getAndIncrement()==0){
                // Preemption after an eligible clock sample, before slot lock:
                // the old native release completes at the strict deadline.
                clock.set(2100);released.countDown();
                try{waitWorker(worker);}catch(Exception e){throw new AssertionError(e);}
                return 2099;
            }
            return clock.get();
        })==null&&deadline.terminal()&&reads.get()==2,"expired waiter retires empty acquired slot");
        check(error.get()==null&&releases.get()==1,"exact worker release once; expired reservation never touched native resource");
        clock.set(2099);check(owner.reserve(deadline,clock::get)==null,"rollback cannot revive expired acquisition");
        deadline.reset();AudioWire.PlaybackOwner.Lease<Object> next=owner.reserve(deadline,clock::get);check(next!=null&&!old.get().retire(),"old lease cannot retire replacement ABA");
        check(reserve(owner)==null&&next.retire(),"unallocated replacement may retire without native call");
        check(releases.get()==1&&!owner.uncertain(),"empty reservation did not release another track");
        // Validation/play failure after a returned handle still releases it.
        java.util.concurrent.atomic.AtomicInteger partial=new java.util.concurrent.atomic.AtomicInteger();
        AudioWire.PlaybackOwner<Object> candidate=new AudioWire.PlaybackOwner<>(resource->{check(resource==handle,"partial exact handle");partial.incrementAndGet();});
        AudioWire.PlaybackOwner.Lease<Object> lease=reserve(candidate);
        try{lease.allocate(()->handle);throw new IllegalStateException("synthetic validation failure");}
        catch(IllegalStateException expected){}finally{check(lease.retire(),"partial resource retired");}
        AudioWire.PlaybackOwner.Lease<Object> afterPartial=reserve(candidate);
        check(partial.get()==1&&afterPartial!=null&&afterPartial.retire(),"partial release allows later explicit playback");
        AudioWire.PlaybackOwner<Object> noHandle=new AudioWire.PlaybackOwner<>(resource->{throw new AssertionError("no handle release");});
        AudioWire.PlaybackOwner.Lease<Object> absent=reserve(noHandle);
        try{absent.allocate(()->{throw new IllegalArgumentException("allocation failed before returning handle");});throw new AssertionError("expected failure");}
        catch(IllegalArgumentException expected){}finally{check(absent.retire(),"no returned handle");}
        AudioWire.PlaybackOwner.Lease<Object> afterAbsent=reserve(noHandle);
        check(afterAbsent!=null&&afterAbsent.retire(),"allocation refusal can be retried only by caller");
        AudioWire.PlaybackOwner<Object> quarantine=new AudioWire.PlaybackOwner<>(resource->{throw new IllegalStateException("uncertain release");});
        AudioWire.PlaybackOwner.Lease<Object> uncertain=reserve(quarantine);uncertain.allocate(()->handle);
        check(!uncertain.retire()&&quarantine.uncertain()&&reserve(quarantine)==null,"uncertain release quarantines process");
        AudioWire.PlaybackOwner<Object> fatal=new AudioWire.PlaybackOwner<>(resource->{throw new AssertionError("fatal release");});
        AudioWire.PlaybackOwner.Lease<Object> fatalLease=reserve(fatal);fatalLease.allocate(()->handle);
        try{fatalLease.retire();throw new IllegalStateException("fatal swallowed");}catch(AssertionError expected){}
        check(fatal.uncertain()&&reserve(fatal)==null,"fatal release also quarantines");
        AudioWire.PlaybackOwner.BusyRetry retry=new AudioWire.PlaybackOwner.BusyRetry();
        check(retry.retry(100)&&retry.retry(2099)&&!retry.retry(2100)&&!retry.retry(100),"strict bounded retry, never revive after expiry");
        retry.reset();check(retry.retry(50)&&retry.retry(60)&&!retry.retry(59)&&!retry.retry(61),"clock rollback above initial tick also retires retry");
        retry.reset();check(retry.retry(0),"new explicit generation resets retry");
    }
    private static void playbackMuteOwnership()throws Exception {
        final PlaybackMute mute=new PlaybackMute();
        final java.util.concurrent.atomic.AtomicInteger allocations=new java.util.concurrent.atomic.AtomicInteger(),
                releases=new java.util.concurrent.atomic.AtomicInteger();
        final class NativeTrack {
            int queued;boolean released;
            NativeTrack(int buffered){queued=buffered;allocations.incrementAndGet();}
        }
        AudioWire.PlaybackOwner<NativeTrack> owner=new AudioWire.PlaybackOwner<>(resource->{
            check(!resource.released,"exact native track retired once");
            resource.released=true;resource.queued=0;releases.incrementAndGet();
        });
        // Muted startup cannot reserve the native slot or start the busy clock.
        mute.setLocal(true);final Object muted=mute.snapshot().epoch;
        AudioWire.PlaybackOwner.BusyRetry budget=new AudioWire.PlaybackOwner.BusyRetry();
        check(owner.reserve(budget,()->{throw new AssertionError("muted startup touched clock");},
                ()->mute.snapshot().allows(muted))==null&&!budget.terminal(),"muted startup owns no native slot");
        mute.setLocal(false);final Object beforeReserve=mute.snapshot().epoch;
        java.util.concurrent.atomic.AtomicInteger ticks=new java.util.concurrent.atomic.AtomicInteger();
        // Simulate preemption after reserving the slot, but before final admission.
        check(owner.reserve(budget,()->{
            if(ticks.incrementAndGet()==2){mute.setLocalGain(0);mute.setLocalGain(60);}
            return 0L;
        },()->mute.snapshot().allows(beforeReserve))==null&&ticks.get()==2&&releases.get()==0,
                "mute ABA after slot acquisition retires only the empty reservation");
        final Object beforeAllocate=mute.snapshot().epoch;
        AudioWire.PlaybackOwner.Lease<NativeTrack> revoked=owner.reserve(budget,()->0L,()->mute.snapshot().allows(beforeAllocate));
        check(revoked!=null,"fresh epoch acquires freed slot");
        mute.setRemote(true);mute.setRemote(false);
        check(revoked.allocate(()->new NativeTrack(9))==null&&allocations.get()==0&&revoked.retire(),
                "mute ABA after reservation cannot enter native allocation");
        // A native call which already entered can return a handle despite an
        // epoch change. It remains owned until its exact worker releases it.
        final Object beforeNative=mute.snapshot().epoch;
        AudioWire.PlaybackOwner.Lease<NativeTrack> stale=owner.reserve(budget,()->0L,()->mute.snapshot().allows(beforeNative));
        NativeTrack buffered=stale.allocate(()->{
            mute.setLocal(true);mute.setLocal(false);return new NativeTrack(19);
        });
        final Object afterNative=mute.snapshot().epoch;
        check(buffered!=null&&!mute.snapshot().allows(beforeNative)&&mute.snapshot().allows(afterNative),"entered native handle cannot revive old epoch");
        check(owner.reserve(budget,()->0L,()->mute.snapshot().allows(afterNative))==null&&buffered.queued==19,
                "fresh epoch cannot overlap stale native stream with buffered PCM");
        check(stale.retire()&&buffered.released&&buffered.queued==0&&releases.get()==1,"exact old native queue retired");
        // A new stream starts empty. Positive attenuation alone must not
        // invalidate the lease, but zero followed by gain restores a new epoch.
        AudioWire.PlaybackOwner.Lease<NativeTrack> live=owner.reserve(budget,()->0L,()->mute.snapshot().allows(afterNative));
        mute.setLocalGain(33);
        NativeTrack clean=live.allocate(()->new NativeTrack(0));
        check(clean!=null&&clean!=buffered&&clean.queued==0&&allocations.get()==2&&mute.snapshot().allows(afterNative),
                "fresh stream and positive attenuation retain exact admission");
        mute.setLocalGain(0);mute.setLocalGain(80);
        check(!mute.snapshot().allows(afterNative)&&live.retire()&&releases.get()==2&&!owner.uncertain(),
                "zero-gain ABA still requires distinct native stream");
        // An uncertain old native release blocks a later unmuted epoch as well.
        AudioWire.PlaybackOwner<NativeTrack> uncertain=new AudioWire.PlaybackOwner<>(resource->{throw new IllegalStateException("release uncertain");});
        final Object stuckEpoch=mute.snapshot().epoch;
        AudioWire.PlaybackOwner.Lease<NativeTrack> stuck=uncertain.reserve(budget,()->0L,()->mute.snapshot().allows(stuckEpoch));
        check(stuck.allocate(()->new NativeTrack(2))!=null,"uncertain release fixture owns a track");
        mute.setLocal(true);mute.setLocal(false);final Object replacement=mute.snapshot().epoch;
        check(!stuck.retire()&&uncertain.uncertain()&&uncertain.reserve(budget,()->0L,()->mute.snapshot().allows(replacement))==null,
                "unmute cannot bypass quarantine");
    }
    private static void playbackBusyReauthorization()throws Exception {
        final PlaybackMute mute=new PlaybackMute();
        for(long reopenedAt:new long[]{1999L,2000L,2001L}){
            java.util.concurrent.atomic.AtomicInteger releases=new java.util.concurrent.atomic.AtomicInteger();
            AudioWire.PlaybackOwner<Object> owner=new AudioWire.PlaybackOwner<>(resource->releases.incrementAndGet());
            AudioWire.PlaybackOwner.Lease<Object> old=reserve(owner);old.allocate(Object::new);
            AudioWire.PlaybackOwner.BusyRetry waiting=new AudioWire.PlaybackOwner.BusyRetry();
            final Object original=mute.snapshot().epoch;
            check(owner.reserve(waiting,()->0L,()->mute.snapshot().allows(original))==null,"busy old native worker");
            check(owner.reserve(waiting,()->1999L,()->mute.snapshot().allows(original))==null&&!waiting.terminal(),"last eligible millisecond busy");
            // The old release completes while muted. The playback worker may
            // observe just the resulting ABA (without ever seeing mute=true).
            mute.setLocal(true);check(old.retire()&&releases.get()==1,"exact old worker released during mute");
            mute.setLocal(false);final Object reopened=mute.snapshot().epoch;
            check(!waiting.resetForAuthorization(false,owner.uncertain())&&!waiting.terminal(),"new effective mute generation resets busy budget");
            AudioWire.PlaybackOwner.Lease<Object> fresh=owner.reserve(waiting,()->reopenedAt,()->mute.snapshot().allows(reopened));
            check(fresh!=null&&fresh.allocate(Object::new)!=null&&fresh.retire()&&releases.get()==2,
                    "fresh epoch must acquire free slot at "+reopenedAt);
        }
        AudioWire.PlaybackOwner.BusyRetry expired=new AudioWire.PlaybackOwner.BusyRetry();
        check(expired.retry(0)&&!expired.retry(2000)&&expired.terminal(),"old busy wait already terminal");
        check(!expired.resetForAuthorization(true,false)&&expired.retry(2001),"new authorization clears only busy expiry failure");
        expired.reset();check(expired.resetForAuthorization(true,false),"native/framing failure not a busy expiry");
        check(expired.resetForAuthorization(false,true)&&!expired.terminal(),"uncertain release still a hard failure");
        // If a factory fails after a mute ABA, the old exact admission is
        // revoked; it must not be used to attribute failure to the new epoch.
        AudioWire.PlaybackOwner<Object> available=new AudioWire.PlaybackOwner<>(resource->{throw new AssertionError("no returned native handle");});
        final Object entering=mute.snapshot().epoch;
        java.util.function.BooleanSupplier admission=()->mute.snapshot().allows(entering);
        AudioWire.PlaybackOwner.Lease<Object> revoked=available.reserve(expired,()->2001L,admission);
        check(revoked!=null,"late allocation exception fixture reserved");
        try{revoked.allocate(()->{mute.setLocalGain(0);mute.setLocalGain(40);throw new IllegalStateException("old native allocation failed");});throw new AssertionError("expected allocation failure");}
        catch(IllegalStateException expected){check(!admission.getAsBoolean(),"failure belongs only to revoked epoch");}
        finally{check(revoked.retire(),"exact empty release after exception");}
        final Object after=mute.snapshot().epoch;
        check(!expired.resetForAuthorization(false,available.uncertain()),"revoked failure cannot poison new generation");
        AudioWire.PlaybackOwner.Lease<Object> newLease=available.reserve(expired,()->2002L,()->mute.snapshot().allows(after));
        check(newLease!=null&&newLease.retire(),"later allowed epoch gets a clean reservation");
    }
    private static void playbackIngress()throws Exception {
        check(AudioWire.acceptPlaybackSequence(0,0,100,100)==1,"first playback sequence");
        check(AudioWire.acceptPlaybackSequence(Integer.MAX_VALUE,Integer.MAX_VALUE,100,2599)==Integer.MIN_VALUE,"signed rollover");
        check(AudioWire.acceptPlaybackSequence(-1,-1,100,2599)==0,"wire rollover");
        for(long now:new long[]{99,2600,2601,-1,Long.MAX_VALUE}) {
            try{AudioWire.acceptPlaybackSequence(0,0,100,now);throw new AssertionError("expired/future playback control accepted: "+now);}
            catch(IOException expected){check(expected.getMessage().equals("audio control lease expired"),"incorrect rejection");}
        }
        try{AudioWire.acceptPlaybackSequence(0,0,-1,0);throw new AssertionError("unknown control accepted");}
        catch(IOException expected){check(expected.getMessage().equals("audio control lease expired"),"incorrect rejection");}
        try{AudioWire.acceptPlaybackSequence(0,1,100,100);throw new AssertionError("wrong sequence accepted");}
        catch(IOException expected){check(expected.getMessage().equals("invalid playback sequence"),"incorrect rejection");}
    }

    private static void micLocalDeadline()throws Exception {
        AudioWire.MicFillDeadline fill=new AudioWire.MicFillDeadline();
        AudioWire.Packet raw=new AudioWire.Packet(AudioWire.MIC,1,1,0,new byte[2]);
        check(!raw.micFresh(0),"wire lacks local capture timing");
        check(fill.beforeRead(0,100)&&fill.beforeRead(1,179)&&fill.fresh(179),"partial fill retains first attempt");
        AudioWire.Packet stamped=fill.stamp(raw);
        check(stamped.data==raw.data&&stamped.micFresh(179)&&!stamped.playbackFresh(179),"mic receipt preserves bytes and role");
        check(!fill.beforeRead(1,180)&&!stamped.micFresh(180)&&!stamped.micFresh(99),"strict expiry and rollback");
        check(!stamped.micFresh(Long.MAX_VALUE),"large clock age expires");
        try{stamped.capturedMic(179);throw new AssertionError("restamped mic");}catch(IllegalArgumentException expected){}
        try{raw.receivedPlayback(100);throw new AssertionError("wrong receipt type");}catch(IllegalArgumentException expected){}
        fill.reset();check(!fill.fresh(180),"route reset");
        check(fill.beforeRead(0,200)&&!fill.fresh(280),"native read can expire before return");
        check(fill.beforeRead(0,300)&&fill.beforeRead(0,400)&&fill.fresh(479),"empty retries do not age later capture");
        AudioWire.Packet fresh=fill.stamp(raw);
        ByteArrayOutputStream out=new ByteArrayOutputStream();byte[] hdr=new byte[AudioWire.HEADER];
        AudioWire.MicSequence seq=new AudioWire.MicSequence();
        check(!seq.writeFresh(out,stamped,hdr,180)&&!seq.writeFresh(out,raw,hdr,400)&&out.size()==0,"stale and unstamped never begin wire");
        check(seq.writeFresh(out,fresh,hdr,479),"fresh starts wire");
        AudioWire.Packet wire=AudioWire.read(new ByteArrayInputStream(out.toByteArray()));
        check(wire.sequence==0&&!wire.micFresh(479),"drops didn't consume sequence; timing is not transmitted");
    }

    public static void main(String[] args)throws Exception {
        micLocalDeadline();
        AudioWire.AgeDrops drops=new AudioWire.AgeDrops();
        check(drops.snapshot().playback==0&&drops.snapshot().mic==0,"new connection starts at zero");
        drops.playback();drops.mic();drops.mic();
        AudioWire.AgeDrops.Snapshot local=drops.snapshot();
        drops.playback();
        check(local.playback==1&&local.mic==2&&drops.snapshot().playback==2,"immutable count-only local snapshot");
        check(AudioWire.AgeDrops.increment(Long.MAX_VALUE)==Long.MAX_VALUE,"saturating counter");
        check(new AudioWire.AgeDrops().snapshot().mic==0,"new connection never inherits count");
        playbackIngress();
        playbackOwnership();
        playbackMuteOwnership();
        playbackBusyReauthorization();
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
        AudioWire.StereoReason verified=AudioWire.StereoReason.VERIFIED;
        AudioWire.StereoReason same=AudioWire.StereoReason.MAPPING_SAME_SOURCE;
        check(AudioWire.directStereoReason(new int[]{0,1},new int[]{0,1},true)==verified,"processed extras do not change DIRECT proof");
        check(AudioWire.directStereoReason(new int[]{0,0},new int[]{0,1},false)==same,"same physical source");
        check(AudioWire.directStereoReason(new int[]{0,1,2},new int[]{0,1,0},false)==AudioWire.StereoReason.MAPPING_AMBIGUOUS,"ambiguous mapping");
        check(AudioWire.directStereoReason(new int[0],new int[0],false)==AudioWire.StereoReason.MAPPING_ABSENT,"empty mapping");
        check(AudioWire.directStereoReason(new int[0],new int[0],true)==AudioWire.StereoReason.MAPPING_NON_DIRECT,"processed-only mapping");
        check(AudioWire.directStereoReason(new int[]{0},new int[]{0},true)==AudioWire.StereoReason.MAPPING_NON_DIRECT,"partial DIRECT plus processed");
        check(AudioWire.directStereoReason(new int[]{0},new int[]{0},false)==AudioWire.StereoReason.MAPPING_INCOMPLETE,"missing channel");
        check(AudioWire.directStereoReason(null,new int[0],false)==AudioWire.StereoReason.MAPPING_INCOMPLETE,"malformed mapping");
        check(AudioWire.directStereoReason(new int[]{-1,0,1,2},new int[]{0,0,1,9},false)==verified,"legacy ignored entries");
        // Independent legacy oracle: exhaustive bounded twelve-valued slot combinations.
        for(int combination=0;combination<20736;combination++){
            int n=combination;int[] ids=new int[4],map=new int[4];int left=-1,right=-1;boolean ok=true;
            for(int i=0;i<4;i++){ids[i]=n%4-1;n/=4;map[i]=n%3;n/=3;
                if(ids[i]<0)continue;
                if(map[i]==0){if(left>=0&&left!=ids[i])ok=false;left=ids[i];}
                if(map[i]==1){if(right>=0&&right!=ids[i])ok=false;right=ids[i];}
            }
            ok=ok&&left>=0&&right>=0&&left!=right;
            check(AudioWire.distinctDirectStereo(ids,map)==ok&&(AudioWire.directStereoReason(ids,map,true)==verified)==ok,"DIRECT acceptance parity");
        }
        AudioWire.StereoReport report=new AudioWire.StereoReport();
        check(report.queued(0,same,false)==null,"no unqueued/off report");
        check("MIC_CHANNELS=2;STEREO_REASON=VERIFIED;ROUTE_DOWNGRADE=0".equals(report.queued(2,verified,false)),"actual stereo event");
        check(report.queued(2,verified,false)==null,"no periodic stereo event");
        check("MIC_CHANNELS=1;STEREO_REASON=MAPPING_SAME_SOURCE;ROUTE_DOWNGRADE=1".equals(report.queued(1,same,true)),"one route fallback event");
        check(report.queued(1,same,true)==null,"no repeat mono event");report.reset();
        check("MIC_CHANNELS=1;STEREO_REASON=MIN_BUFFER;ROUTE_DOWNGRADE=0".equals(report.queued(1,AudioWire.StereoReason.MIN_BUFFER,false)),"new intent reports anew");
        AudioWire.ControlState c=new AudioWire.ControlState();check(!c.microphone&&!c.playback,"default off");
        c.toggleLocalMic();check(!c.microphone,"no unsolicited capture");c.remote(3);check(c.microphone&&c.playback,"explicit enable");
        c.toggleLocalMic();c.remote(3);check(!c.microphone&&c.playback,"heartbeat cannot unmute");
        c.remote(1);c.remote(3);check(c.microphone,"explicit off/on re-arms mic");c.remote(0);check(!c.microphone&&!c.playback,"disable both");
        c.remote(3);check(c.microphone&&c.playback,"ordinary explicit enable unchanged");
        c.revokeStaleMic();check(!c.microphone&&c.playback,"stale control revokes only mic");
        c.remote(3);check(!c.microphone&&c.playback,"fresh heartbeat cannot restore stale mic consent");
        c.remote(1);c.remote(3);check(!c.microphone&&c.playback,"remote off/on cannot restore stale mic consent");
        c.remote(0);c.toggleLocalMic();check(!c.microphone,"local toggle needs remote mic opt-in");
        c.remote(3);check(!c.microphone&&c.playback,"stale latch persists across both directions off/on");
        c.toggleLocalMic();check(c.microphone&&c.playback,"explicit local rearm under fresh control");
        c.remote(1);c.remote(3);check(c.microphone,"normal remote opt-in restored after explicit local rearm");
        c.remote(0);
        AudioWire.ControlState newOffer=new AudioWire.ControlState();
        newOffer.remote(2);check(newOffer.microphone&&!newOffer.playback,"new explicit audio offer is independent");
        check(AudioWire.ScreenMicGate.auditDue(-1,0)&&AudioWire.ScreenMicGate.auditDue(100,99)
                &&AudioWire.ScreenMicGate.auditDue(100,350)&&!AudioWire.ScreenMicGate.auditDue(100,349)
                &&!AudioWire.ScreenMicGate.auditDue(100,100),"screen live audit first/backward/exact250ms boundary");
        AudioWire.ScreenMicGate screen=new AudioWire.ScreenMicGate();
        check(!screen.allows(0)&&screen.localApproval(true,true)==-1,"unknown screen fails closed");
        screen.initialize(true);check(screen.allows(0),"first interactive PC opt-in preserved");
        screen.screenChanged(false);check(!screen.allows(0)&&screen.localApproval(true,true)==-1,"screen off revokes and forbids local approval");
        screen.screenChanged(false);screen.screenChanged(true);
        check(!screen.allows(0)&&screen.localApproval(false,true)==-1&&screen.localApproval(true,false)==-1,"wake, remote and stale local request cannot rearm");
        long approved=screen.localApproval(true,true);check(approved==1&&screen.allows(approved),"fresh visible local approval");
        check(!screen.allows(0),"replacement connection or new PC token still denied");
        screen.screenChanged(false);screen.screenChanged(true);
        check(!screen.allows(approved)&&screen.localApproval(true,true)==2,"second screen transition revokes prior approval");
        screen.screenChanged(false); // observed live audit denial even without broadcast
        check(!screen.allows(2)&&screen.localApproval(true,true)==-1,"audit revokes local epoch");
        screen.screenChanged(true); // only an explicit current local gesture may recover false audit
        check(!screen.allows(2)&&screen.localApproval(true,true)==3,"recovery cannot bless old approval");
        AudioWire.ScreenMicGate initiallyOff=new AudioWire.ScreenMicGate();initiallyOff.initialize(false);initiallyOff.screenChanged(true);
        check(!initiallyOff.allows(0)&&initiallyOff.localApproval(true,true)==1,"service started locked requires local approval after wake");
        initiallyOff.initialize(true);check(!initiallyOff.allows(0),"late initialize cannot erase epoch");
        AudioWire.ScreenMicGate firstEvent=new AudioWire.ScreenMicGate();firstEvent.screenChanged(true);
        check(!firstEvent.allows(0),"unknown startup cannot acquire implicit epoch from wake");
        check(AudioWire.ScreenMicGate.advance(Long.MAX_VALUE)==-1&&AudioWire.ScreenMicGate.advance(-1)==-1,"epoch overflow stays denied");
        AudioWire.ControlState suspended=new AudioWire.ControlState();suspended.remote(3);suspended.revokeStaleMic();suspended.remote(1);suspended.remote(3);
        check(!suspended.microphone&&suspended.playback,"screen revocation preserves playback and remote cannot rearm");
        suspended.toggleLocalMic();check(suspended.microphone&&suspended.playback,"local control rearm remains explicit");
        AudioWire.PlaybackFreshness proof=new AudioWire.PlaybackFreshness();
        AudioWire.Packet proofBlock=new AudioWire.Packet(AudioWire.PLAYBACK,2,1,7,new byte[4]);
        check(!proof.wrote(proofBlock.receivedPlayback(100),100,100)&&!proof.active(100),"disabled writes never activate playback");
        proof.control(true);check(!proof.active(100),"requested playback not actual output");
        check(proof.wrote(proofBlock.receivedPlayback(100),100,100)&&proof.active(100)&&proof.active(449)&&proof.remaining(449)==1,"recent write remains active across empty queue wakes");
        check(!proof.active(450)&&proof.remaining(450)==Long.MAX_VALUE,"real stall expires at bounded age");
        check(proof.wrote(proofBlock.receivedPlayback(500),500,500),"fresh heartbeat receipt");proof.control(true);check(proof.active(549),"heartbeat preserves actual write evidence");
        proof.control(false);check(!proof.active(550),"explicit disable immediate");
        proof.control(true);check(!proof.active(551),"new enable needs fresh write");
        check(proof.wrote(proofBlock.receivedPlayback(600),600,600),"fresh write");proof.failed();check(!proof.active(601),"write failure immediate");
        check(proof.wrote(proofBlock.receivedPlayback(700),700,700)&&!proof.active(699),"monotonic regression cannot falsely activate");
        // Simulate an already-entered native call completing after either
        // local fence. The preceding timely partial receipt must not survive
        // a late final receipt, and fresh evidence must recover normally.
        AudioWire.Packet timed=proofBlock.receivedPlayback(1000);
        check(AudioWire.PlaybackFreshness.writeWindow(timed,1000,1019),"19ms admission");
        check(!AudioWire.PlaybackFreshness.writeWindow(timed,1000,1020),"20ms exact write deadline");
        check(!AudioWire.PlaybackFreshness.writeWindow(timed,1000,1021),"21ms write deadline");
        check(proof.wrote(timed,1000,1005)&&proof.wrote(timed,1000,1019)&&proof.active(1019),"partial and final timely receipts");
        check(!proof.wrote(timed,1000,1020)&&!proof.active(1020),"late final receipt retires prior timely proof");
        check(!proof.wrote(timed,1000,1021)&&!proof.active(1021),"late return cannot resurrect proof");
        check(proof.wrote(timed,1065,1079)&&proof.active(1079),"79ms PCM receipt accepted");
        check(!proof.wrote(timed,1065,1080)&&!proof.active(1080),"80ms exact packet deadline");
        check(!proof.wrote(timed,1065,1081)&&!proof.active(1081),"81ms packet deadline");
        check(!proof.wrote(proofBlock,1100,1100),"unstamped PCM never proves playback");
        check(!proof.wrote(timed,1070,1069),"write clock rollback");
        check(!proof.wrote(timed,-1,1000),"unknown write start");
        check(!proof.wrote(timed,1000,999),"receipt clock rollback");
        AudioWire.Packet nearMax=proofBlock.receivedPlayback(Long.MAX_VALUE-19);
        check(proof.wrote(nearMax,Long.MAX_VALUE-19,Long.MAX_VALUE),"non-overflowing write budget");
        AudioWire.MicFreshness micProof=new AudioWire.MicFreshness();
        check(micProof.visible(1,0,100,100,true)==0,"capture intent alone is not capture status");
        micProof.queued(1,0,2,100);
        check(micProof.visible(1,0,100,449,true)==2&&micProof.remaining(1,0,100,449,true)==1,"349ms recent authorized stereo capture");
        check(micProof.visible(1,0,100,450,true)==0&&micProof.remaining(1,0,100,450,true)==Long.MAX_VALUE,"350ms capture stall expires");
        check(micProof.visible(1,0,100,451,true)==0,"351ms capture stall stays inactive");
        micProof.queued(1,0,1,451);
        check(micProof.visible(1,0,100,451,true)==1,"new authorized mono capture resumes status");
        check(micProof.visible(1,0,100,450,true)==0,"capture clock rollback");
        check(micProof.visible(1,0,100,451,false)==0,"closed, replaced, or denied screen owner");
        check(micProof.visible(1,1,100,451,true)==0,"screen ABA cannot revive capture proof");
        check(micProof.visible(3,0,100,451,true)==0&&micProof.visible(2,0,100,451,true)==0,"intent toggle cannot revive old capture");
        micProof.failed();
        check(micProof.visible(1,0,100,451,true)==0,"capture failure clears evidence");
        micProof.queued(3,1,2,2599);
        check(micProof.visible(3,1,100,2599,true)==2&&micProof.remaining(3,1,100,2599,true)==1,"CONTROL is the earlier deadline");
        check(micProof.visible(3,1,100,2600,true)==0&&micProof.visible(3,1,100,2601,true)==0,"expired CONTROL cannot claim capture");
        micProof.failed();micProof.queued(5,2,1,2601);
        check(micProof.visible(5,2,2601,2601,true)==1,"new current approval and evidence resume");
        micProof.queued(6,2,1,2602);
        check(micProof.visible(6,2,2601,2602,true)==0,"disabled receipt rejected");
        micProof.queued(7,2,3,2603);
        check(micProof.visible(7,2,2601,2603,true)==0,"invalid channel receipt rejected");
        micProof.queued(7,2,2,2603);micProof.queued(7,2,2,2602);
        check(micProof.visible(7,2,2601,2603,true)==0,"out-of-order capture evidence rejected");
        byte[] hdr=new byte[AudioWire.HEADER];
        out.reset();AudioWire.write(out,new AudioWire.Packet(AudioWire.PLAYBACK,2,480,0x11223344,tone),hdr);
        AudioWire.Packet reused=AudioWire.read(new ByteArrayInputStream(out.toByteArray()),hdr);
        check(reused.sequence==0x11223344&&Arrays.equals(reused.data,tone),"buffer-reusing read/write exact");
        // A queue with very few packets can still contain arbitrarily old PCM.
        AudioWire.Packet unstamped=new AudioWire.Packet(AudioWire.PLAYBACK,2,480,7,new byte[1920]);
        check(!unstamped.playbackFresh(1000),"wire packet is not local timing proof");
        AudioWire.Packet received=unstamped.receivedPlayback(1000);
        check(received.data==unstamped.data&&received.sequence==7,"receipt preserves wire bytes and order");
        check(received.playbackFresh(1000)&&received.playbackFresh(1079),"strict local playback window");
        check(!received.playbackFresh(1080)&&!received.playbackFresh(999)&&!received.playbackFresh(Long.MAX_VALUE),"expiry and clock rollback fail closed");
        try{received.receivedPlayback(1079);throw new AssertionError("old receipt renewed");}catch(IllegalArgumentException expected){}
        AudioWire.FrameQueue delayed=new AudioWire.FrameQueue(1920);
        delayed.offerLatest(received);delayed.offerLatest(unstamped.receivedPlayback(1075));
        check(delayed.frames()==960&&!delayed.pollFirst().playbackFresh(1080)&&delayed.pollFirst().playbackFresh(1080),"sparse queue can hold stale and fresh packets");
        AudioWire.FrameQueue queue=new AudioWire.FrameQueue(1920);
        for(int i=0;i<40;i++)queue.offerLatest(new AudioWire.Packet(AudioWire.PLAYBACK,2,48,i,new byte[192]));
        check(queue.frames()==1920&&queue.pollFirst().sequence==0,"40 fragmented packets retain 40ms, not 4ms");
        queue.offerLatest(new AudioWire.Packet(AudioWire.PLAYBACK,2,480,40,new byte[1920]));
        check(queue.frames()==1920&&queue.pollFirst().sequence==10,"latency cap drops enough oldest frames");
        queue.clear();check(queue.frames()==0&&queue.isEmpty()&&queue.pollFirst()==null,"clear resets duration");
        AudioWire.MicSequence sequence=new AudioWire.MicSequence();
        AudioWire.FrameQueue micQueue=new AudioWire.FrameQueue(960);
        for(int i=0;i<3;i++)micQueue.offerLatest(new AudioWire.Packet(AudioWire.MIC,2,480,99+i,new byte[1920]));
        out.reset();sequence.writeFresh(out,micQueue.pollFirst().capturedMic(100),hdr,100); // first enqueued packet dropped
        micQueue.clear(); // muted/revoked pending packet does not consume sequence
        micQueue.offerLatest(new AudioWire.Packet(AudioWire.MIC,2,480,200,new byte[1920]));
        micQueue.pollFirst(); // channel no longer active; not sent
        sequence.writeFresh(out,new AudioWire.Packet(AudioWire.MIC,1,480,300,new byte[960]).capturedMic(100),hdr,100);
        AudioWire.write(out,new AudioWire.Packet(AudioWire.STATUS,1,0,2,new byte[0]),hdr);
        sequence.writeFresh(out,new AudioWire.Packet(AudioWire.MIC,1,480,301,new byte[960]).capturedMic(100),hdr,100);
        ByteArrayInputStream stream=new ByteArrayInputStream(out.toByteArray());
        check(AudioWire.read(stream).sequence==0&&AudioWire.read(stream).sequence==1,"drop, clear and route change keep real wire sequence contiguous");
        check(AudioWire.read(stream).type==AudioWire.STATUS&&AudioWire.read(stream).sequence==2,"status independent of mic sequence");
        sequence=new AudioWire.MicSequence(-1);out.reset();
        AudioWire.Packet sample=new AudioWire.Packet(AudioWire.MIC,1,1,123,new byte[2]);
        sequence.writeFresh(out,sample.capturedMic(100),hdr,100);sequence.writeFresh(out,sample.capturedMic(101),hdr,101);
        stream=new ByteArrayInputStream(out.toByteArray());
        check(AudioWire.read(stream).sequence==-1&&AudioWire.read(stream).sequence==0,"uint32 wire wrap without reset");
        System.out.println("Audio VRA1: synthetic PCM, fragmentation, bounds, exact token, stereo proof, buffer reuse and explicit controls passed");
    }
}
