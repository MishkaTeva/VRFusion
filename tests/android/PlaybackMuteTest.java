package com.vrfusion.tracker;

public final class PlaybackMuteTest {
    private static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    public static void main(String[] args) throws Exception {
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
        check(!new PlaybackMute().snapshot().muted(),"process restart default, no persistence");
        System.out.println("PLAYBACK_MUTE_PASS");
    }
}
