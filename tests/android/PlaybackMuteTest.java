package com.vrfusion.tracker;

public final class PlaybackMuteTest {
    private static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    private static void quickControl()throws Exception{
        PlaybackMute mute=new PlaybackMute();PlaybackMute.Snapshot shown=mute.snapshot();
        check(shown.quickState()==PlaybackMute.QuickState.UNMUTED&&!mute.toggleLocalIf(null),"not a connection proof; no missing display revision");
        mute.setRemote(true);mute.setLocalGain(0);PlaybackMute.Snapshot pc=mute.snapshot();
        check(pc.quickState()==PlaybackMute.QuickState.REMOTE_MUTED&&pc.localRevision==shown.localRevision,"remote and gain cannot change local action identity");
        check(mute.toggleLocalIf(shown.localRevision),"explicit rendered local mute remains valid across independent PC/gain changes");
        PlaybackMute.Snapshot both=mute.snapshot();
        check(both.local&&both.remote&&both.gainPercent==0&&both.quickState()==PlaybackMute.QuickState.BOTH_MUTED
                &&both.epoch==pc.epoch&&both.localRevision!=shown.localRevision,"quick mute changes local latch only, effective already muted");
        check(!mute.toggleLocalIf(shown.localRevision)&&mute.snapshot()==both,"duplicate stale tap cannot unmute");
        check(mute.toggleLocalIf(both.localRevision),"clear exact rendered local latch");
        PlaybackMute.Snapshot stillPc=mute.snapshot();
        check(!stillPc.local&&stillPc.remote&&stillPc.gainPercent==0&&stillPc.muted()&&stillPc.quickState()==PlaybackMute.QuickState.REMOTE_MUTED,"local release cannot clear PC or gain mute");
        mute.setRemote(false);PlaybackMute.Snapshot zero=mute.snapshot();
        check(zero.quickState()==PlaybackMute.QuickState.ZERO_GAIN&&zero.localRevision==stillPc.localRevision,"zero gain remains after PC clear");
        check(mute.toggleLocalIf(zero.localRevision)&&mute.snapshot().quickState()==PlaybackMute.QuickState.LOCAL_MUTED,"local toggle atop zero gain");
        check(mute.toggleLocalIf(mute.snapshot().localRevision)&&mute.snapshot().quickState()==PlaybackMute.QuickState.ZERO_GAIN,"unmute local still leaves zero gain");
        Object idleRevision=mute.snapshot().localRevision;Object mutedEpoch=mute.snapshot().epoch;
        mute.setLocalGain(45);PlaybackMute.Snapshot audible=mute.snapshot();
        check(audible.quickState()==PlaybackMute.QuickState.UNMUTED&&audible.gainPercent==45&&audible.epoch!=mutedEpoch&&audible.localRevision==idleRevision,"positive gain opens effective epoch without changing local action");
        // Both button and Settings can change the local latch. Even a local
        // on/off ABA with the same final Boolean must reject an old HUD tap.
        Object stale=audible.localRevision;
        mute.setLocal(true);mute.setLocal(false);PlaybackMute.Snapshot afterAba=mute.snapshot();
        check(!afterAba.local&&afterAba.localRevision!=stale&&!mute.toggleLocalIf(stale)&&mute.snapshot()==afterAba,"stale rendered local ABA rejected");
        // PC toggles can race a user action; the exact local revision stays
        // valid and the PC parity/gain remains independent.
        Thread remote=new Thread(()->{for(int i=0;i<10001;i++)mute.toggleRemote();});remote.start();
        check(mute.toggleLocalIf(afterAba.localRevision),"local action independent of remote race");remote.join();
        PlaybackMute.Snapshot concurrent=mute.snapshot();
        check(concurrent.local&&concurrent.remote&&concurrent.gainPercent==45,"remote parity and selected gain preserved");
        check(mute.toggleLocalIf(concurrent.localRevision)&&mute.snapshot().muted()&&mute.snapshot().remote,"quick clear never overrides PC mute");
    }
    public static void main(String[] args) throws Exception {
        quickControl();
        PlaybackMute mute=new PlaybackMute();
        PlaybackMute.Snapshot initial=mute.snapshot();
        check(!initial.local&&!initial.remote&&!initial.muted()&&initial.allows(initial.epoch),"ordinary default");
        check(!mute.setRemote(false)&&mute.snapshot()==initial,"idempotent remote off");
        check(mute.setRemote(true),"remote mute");
        PlaybackMute.Snapshot remote=mute.snapshot();
        check(remote.remote&&!remote.local&&remote.muted()&&!remote.allows(initial.epoch),"remote only");
        check(mute.toggleRemote()&&!mute.snapshot().muted(),"legacy remote toggle");
        PlaybackMute.Snapshot unmuted=mute.snapshot();
        check(unmuted.epoch!=initial.epoch&&!unmuted.allows(initial.epoch),"mute ABA invalidates old write proof");
        check(mute.setLocal(true),"local mute");
        PlaybackMute.Snapshot local=mute.snapshot();
        check(local.local&&!local.remote&&local.muted(),"local only");
        check(!mute.setRemote(false)&&mute.snapshot()==local,"remote clear cannot override local");
        check(mute.toggleRemote(),"remote toggle on while local");
        PlaybackMute.Snapshot both=mute.snapshot();
        check(both.local&&both.remote&&both.muted()&&both.epoch==local.epoch,"effective mute epoch stable while already muted");
        check(mute.toggleRemote()&&mute.snapshot().local&&!mute.snapshot().remote&&mute.snapshot().epoch==local.epoch,"remote toggles remote bit only");
        check(mute.setRemote(true)&&mute.setLocal(false),"local release while remote muted");
        check(!mute.snapshot().local&&mute.snapshot().remote&&mute.snapshot().muted()&&mute.snapshot().epoch==local.epoch,"remote latch remains");
        check(mute.setRemote(false),"remote releases last latch");
        PlaybackMute.Snapshot reopened=mute.snapshot();
        check(!reopened.muted()&&reopened.epoch!=local.epoch&&!reopened.allows(unmuted.epoch)&&reopened.allows(reopened.epoch),"fresh write proof only");
        // A blocking receiver read may finish only after the playback worker has
        // observed and cleared a newer epoch. No packet from that read may enqueue.
        Object beforeRead=mute.snapshot().epoch;
        mute.setLocal(true);
        Object mutedRead=mute.snapshot().epoch;
        check(!mute.snapshot().allows(mutedRead),"drop PCM even when read starts and ends muted");
        mute.setLocal(false);
        check(!mute.snapshot().allows(beforeRead),"delayed read after mute ABA cannot enqueue");
        check(!mute.snapshot().allows(mutedRead),"muted read completing after release cannot enqueue");
        Object newRead=mute.snapshot().epoch;
        check(mute.snapshot().allows(newRead),"fresh unmuted read may enqueue");
        mute.setRemote(true);
        check(!mute.snapshot().allows(newRead),"remote mute invalidates read generation too");
        mute.setRemote(false);
        // A connection can read an unmuted packet before the playback thread
        // is scheduled. Its initial worker epoch must be captured before reads.
        Object initialWorkerEpoch=mute.snapshot().epoch;
        Object queuedBeforeWorker=mute.snapshot().epoch;
        check(mute.snapshot().allows(queuedBeforeWorker),"startup PCM may be queued");
        mute.setLocal(true);mute.setLocal(false);
        check(mute.snapshot().epoch!=initialWorkerEpoch,"first worker pass detects startup ABA and clears");
        check(!mute.snapshot().allows(queuedBeforeWorker),"old startup PCM cannot be played");
        check(mute.snapshot().allows(mute.snapshot().epoch),"new startup PCM generation valid");
        // Concurrent remote toggles are atomic RMW: no lost parity and no local override.
        mute.setLocal(true);Object latched=mute.snapshot().epoch;
        Thread a=new Thread(()->{for(int i=0;i<10001;i++)mute.toggleRemote();});
        Thread b=new Thread(()->{for(int i=0;i<10001;i++)mute.toggleRemote();});
        a.start();b.start();a.join();b.join();
        check(mute.snapshot().local&&!mute.snapshot().remote&&mute.snapshot().epoch==latched,"concurrent toggles preserve latch/parity");
        mute.setLocal(false);check(!mute.snapshot().muted()&&mute.snapshot().epoch!=latched,"local explicit release");
        PlaybackMute gain=new PlaybackMute();
        PlaybackMute.Snapshot defaultGain=gain.snapshot();
        check(defaultGain.gainPercent==100&&defaultGain.gain()==1f,"unity gain default");
        check(gain.setLocalGain(35)&&gain.snapshot().gain()==.35f&&gain.snapshot().allows(defaultGain.epoch),"positive attenuation preserves current write proof");
        PlaybackMute.Snapshot reduced=gain.snapshot();
        check(!gain.setLocalGain(35)&&!gain.setLocalGain(-1)&&!gain.setLocalGain(101)&&gain.snapshot()==reduced,"gain bounds and idempotence");
        check(gain.setLocalGain(0)&&gain.snapshot().muted()&&gain.snapshot().gain()==0f&&!gain.snapshot().allows(reduced.epoch),"zero is a mute boundary");
        Object zeroEpoch=gain.snapshot().epoch;
        gain.setRemote(true);gain.setLocal(true);gain.setRemote(false);
        check(gain.snapshot().epoch==zeroEpoch&&gain.snapshot().muted(),"gain zero is independent of latches");
        check(gain.setLocalGain(65)&&gain.snapshot().gain()==0f&&gain.snapshot().gainPercent==65&&gain.snapshot().epoch==zeroEpoch,"volume cannot release local mute");
        gain.setLocal(false);
        check(gain.snapshot().gain()==.65f&&!gain.snapshot().allows(reduced.epoch)&&!gain.snapshot().allows(zeroEpoch),"unmute resumes chosen gain with fresh epoch");
        check(gain.setRemote(true)&&gain.setLocalGain(10)&&gain.snapshot().gain()==0f,"remote mute dominates new gain");
        gain.setRemote(false);check(gain.snapshot().gain()==.1f,"remote clear resumes local attenuation");
        check(!new PlaybackMute().snapshot().muted()&&new PlaybackMute().snapshot().gain()==1f,"process restart default, no persistence");
        PlaybackMute restore=new PlaybackMute();Object startup=restore.snapshot().epoch;
        check(restore.restoreGainOnce(true,0)&&restore.snapshot().muted()&&restore.snapshot().gain()==0f,"remembered zero is real mute");
        check(!restore.snapshot().allows(startup)&&!restore.restoreGainOnce(true,80)&&restore.snapshot().gainPercent==0,"once only, no late unmute");
        restore.setLocalGain(25);check(!restore.snapshot().muted()&&restore.snapshot().gain()==.25f,"explicit edit after restore");
        PlaybackMute optedOut=new PlaybackMute();check(!optedOut.restoreGainOnce(false,10)&&optedOut.snapshot().gain()==1f,"default off");
        check(!optedOut.restoreGainOnce(true,10),"disabled initialization cannot later alter live gain");
        PlaybackMute invalid=new PlaybackMute();check(!invalid.restoreGainOnce(true,-1)&&invalid.snapshot().gain()==1f,"invalid stored value ignored");
        check(!invalid.restoreGainOnce(true,30),"invalid startup still resolves once");
        PlaybackMute editFirst=new PlaybackMute();editFirst.setLocalGain(40);check(!editFirst.restoreGainOnce(true,100)&&editFirst.snapshot().gainPercent==40,"user edit wins late restoration");
        PlaybackMute remoteFirst=new PlaybackMute();remoteFirst.setRemote(true);check(remoteFirst.restoreGainOnce(true,20)&&remoteFirst.snapshot().gain()==0f,"restore never releases remote mute");
        remoteFirst.setRemote(false);check(remoteFirst.snapshot().gain()==.2f,"remote release keeps saved attenuation");
        System.out.println("PLAYBACK_MUTE_PASS");
    }
}
