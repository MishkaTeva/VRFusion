package com.vrfusion.tracker;

public final class AdjustmentInputSessionTest {
    private static void check(boolean value,String what){if(!value)throw new AssertionError(what);}
    public static void main(String[] args){
        AdjustmentInputSession session=new AdjustmentInputSession();
        check(!session.changed(false),"no-op non-touch action not saved");
        check(session.changed(true),"keyboard or accessibility set-progress commits without touch-stop");
        check(session.changed(true)&&!session.finishTouch(),"each changed discrete action saves exactly once");
        check(!session.discrete(false)&&session.discrete(true)&&!session.finishTouch(),"explicit +/- no-op and changed value");
        session.beginTouch();
        check(!session.changed(false)&&!session.finishTouch(),"unchanged touch no save");
        session.beginTouch();
        check(!session.changed(true)&&!session.changed(true)&&!session.changed(false),"drag changes deferred");
        session.beginTouch(); // duplicate start must not forget a dirty drag or save again
        check(session.finishTouch()&&!session.finishTouch(),"dirty gesture committed once even duplicate start/stop");
        session.beginTouch();check(!session.changed(true),"interrupted drag applies now, save pending");
        check(session.finishTouch()&&!session.finishTouch(),"focus loss/dismiss/pause consume pending save once");
        check(session.changed(true),"keyboard edit after interruption remains immediate");
        session.beginTouch();check(!session.changed(true),"pending drag");
        check(!session.discrete(false)&&session.finishTouch(),"no-op +/- cannot discard or save pending change");
        session.beginTouch();check(!session.changed(true),"pending drag before changed step");
        check(session.discrete(true)&&!session.finishTouch(),"changed step saves already accepted same-row value, no duplicate stop");
        session.beginTouch();check(!session.changed(true),"drag before another changed step");
        check(session.discrete(true)&&!session.changed(true)&&session.finishTouch(),"changed step does not end an ongoing drag; later changed value persists on stop");
        AdjustmentInputSession second=new AdjustmentInputSession();
        session.beginTouch();second.beginTouch();session.changed(true);second.changed(true);
        boolean save=session.finishTouch();save|=second.finishTouch();
        check(save&&!session.finishTouch()&&!second.finishTouch(),"retiring whole panel consumes all dirty rows without short circuit");
        System.out.println("ADJUSTMENT_INPUT_SESSION_PASS");
    }
}
