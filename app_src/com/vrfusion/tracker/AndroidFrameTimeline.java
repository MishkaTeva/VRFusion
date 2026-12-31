package com.vrfusion.tracker;

import android.annotation.TargetApi;
import android.os.Build;
import android.os.SystemClock;
import android.view.Choreographer;

/** Isolate API 33 types so older runtimes never construct a VsyncCallback. */
final class AndroidFrameTimeline {
    interface Sink {boolean observe(long id,long deadline,long expected,long monoNow,long receipt);}
    interface Handle {void start();void cancel();}
    static Handle create(Sink sink){return Build.VERSION.SDK_INT>=33?new Api33(sink):null;}
    @TargetApi(33)
    private static final class Api33 implements Handle {
        private final Choreographer clock=Choreographer.getInstance();
        private final Sink sink;
        private final FrameTimelineFlight flight=new FrameTimelineFlight();
        private Armed armed;
        private final class Armed implements Choreographer.VsyncCallback {
            final FrameTimelineFlight.Ticket ticket;
            Armed(FrameTimelineFlight.Ticket ticket){this.ticket=ticket;}
            @Override public void onVsync(Choreographer.FrameData data){sample(this,data);}
        }
        Api33(Sink sink){this.sink=sink;}
        private void post(FrameTimelineFlight.Ticket ticket){
            Armed a=new Armed(ticket);armed=a;
            try{clock.postVsyncCallback(a);}catch(RuntimeException failure){cancel();throw failure;}
        }
        public void start(){FrameTimelineFlight.Ticket t=flight.start();if(t!=null)post(t);}
        public void cancel(){
            flight.retire();Armed a=armed;armed=null;
            if(a!=null)try{clock.removeVsyncCallback(a);}catch(RuntimeException ignored){}
        }
        private void sample(Armed current,Choreographer.FrameData data){
            if(armed!=current||!flight.enter(current.ticket))return;
            armed=null;
            final long mono=System.nanoTime(),receipt=SystemClock.elapsedRealtimeNanos();
            long id=0,deadline=0,expected=0;
            try{Choreographer.FrameTimeline t=data.getPreferredFrameTimeline();id=t.getVsyncId();deadline=t.getDeadlineNanos();expected=t.getExpectedPresentationTimeNanos();}
            catch(RuntimeException unavailable){id=0;}
            // Framework-owned data does not escape callback; scalar observation only.
            boolean again=sink.observe(id,deadline,expected,mono,receipt);
            FrameTimelineFlight.Ticket next=flight.finish(current.ticket,again);
            if(next!=null)try{post(next);}catch(RuntimeException unavailable){sink.observe(0,0,0,System.nanoTime(),SystemClock.elapsedRealtimeNanos());}
        }
    }
}
