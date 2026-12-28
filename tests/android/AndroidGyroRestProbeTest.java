package com.vrfusion.tracker;

import java.util.ArrayList;
import java.util.List;

public final class AndroidGyroRestProbeTest {
    private static final long MS = 1_000_000L;

    private static void check(boolean yes) {
        if (!yes) throw new AssertionError();
    }

    // Only synthetic callbacks, clock and timer. No Android imports or sensor
    // calls. All events are deliberately serialized like the main looper.
    private static final class Fixture implements AndroidGyroRestProbe.Clock,
            AndroidGyroRestProbe.Source, AndroidGyroRestProbe.Timer,
            AndroidGyroRestProbe.Scope, AndroidGyroRestProbe.Sink {
        long now = 1000 * MS;
        boolean eligible = true;
        final AndroidGyroRestProbe probe = new AndroidGyroRestProbe(this, this, this);
        final List<AndroidGyroRestProbe.Kind> registrations = new ArrayList<>();
        final List<AndroidGyroRestProbe.Completion> completions = new ArrayList<>();
        AndroidGyroRestProbe.Listener listener;
        Runnable task;
        long delay;
        int unregisters, schedules, cancels;
        int failRegistration, throwRegistration;
        boolean failSchedule, throwUnregister;
        Runnable duringRegister, duringUnregister;

        @Override public long nowNs() { return now; }
        @Override public boolean current() { return eligible; }

        @Override public boolean register(AndroidGyroRestProbe.Kind kind,
                                          AndroidGyroRestProbe.Listener target) {
            if (listener == null) listener = target;
            check(listener == target);
            registrations.add(kind);
            int call = registrations.size();
            if (duringRegister != null) duringRegister.run();
            if (throwRegistration == call) throw new IllegalStateException();
            return failRegistration != call;
        }

        @Override public void unregister(AndroidGyroRestProbe.Listener target) {
            check(listener == target);
            check(!probe.running()); // authority revoked BEFORE external cleanup
            unregisters++;
            listener = null;
            // Deliberately deliver a late callback inline during unregister.
            target.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, now, 0, 0, 0);
            if (duringUnregister != null) duringUnregister.run();
            if (throwUnregister) throw new IllegalStateException();
        }

        @Override public boolean schedule(Runnable runnable, long delayNs) {
            check(task == null);
            schedules++;
            task = runnable;
            delay = delayNs;
            return !failSchedule; // failure may have partially posted a task
        }

        @Override public void cancel(Runnable runnable) {
            check(task == runnable);
            check(!probe.running());
            cancels++;
            task = null;
            // Even an already queued timer cannot resurrect revoked authority.
            runnable.run();
        }

        @Override public void complete(AndroidGyroRestProbe.Completion completion) {
            check(!probe.running());
            check(listener == null && task == null);
            check((completion.end == AndroidGyroRestProbe.End.MEASURED)
                    == (completion.result != null));
            completions.add(completion);
        }

        AndroidGyroRestProbe.Start start() { return probe.start(this, this); }

        void pair(long time) {
            now = time;
            AndroidGyroRestProbe.Listener target = listener;
            check(target != null);
            target.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, time, .001, -.002, 0);
            // The first callback may retire the measurement. Its counterpart
            // is then a deliberately late event and must be ignored.
            target.sample(AndroidGyroRestProbe.Kind.ACCELEROMETER, time,
                    0, 0, GyroRestDiagnostic.GRAVITY);
        }

        void only(AndroidGyroRestProbe.End end) {
            check(completions.size() == 1 && completions.get(0).end == end);
        }
    }

    private static void explicitStartAndNoCallbackTimeout() {
        Fixture f = new Fixture();
        check(!f.probe.running() && f.registrations.isEmpty() && f.schedules == 0);
        f.eligible = false;
        check(f.start() == AndroidGyroRestProbe.Start.INELIGIBLE);
        check(f.registrations.isEmpty() && f.schedules == 0 && f.completions.isEmpty());
        f.eligible = true;
        check(f.start() == AndroidGyroRestProbe.Start.STARTED);
        check(f.probe.running() && f.registrations.size() == 2 && f.schedules == 1);
        check(f.registrations.get(0) == AndroidGyroRestProbe.Kind.GYROSCOPE);
        check(f.registrations.get(1) == AndroidGyroRestProbe.Kind.ACCELEROMETER);
        check(f.delay == GyroRestDiagnostic.MAX_DURATION_NS);
        check(f.start() == AndroidGyroRestProbe.Start.BUSY);
        check(f.registrations.size() == 2 && f.schedules == 1);
        Runnable timeout = f.task;
        AndroidGyroRestProbe.Listener old = f.listener;
        f.now += GyroRestDiagnostic.MAX_DURATION_NS;
        timeout.run();
        f.only(AndroidGyroRestProbe.End.UNKNOWN);
        check(f.unregisters == 1 && f.cancels == 1);
        timeout.run();
        old.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, f.now, 0,0,0);
        f.probe.cancel();
        f.only(AndroidGyroRestProbe.End.UNKNOWN);
        check(f.unregisters == 1 && f.cancels == 1);
    }

    private static void partialRegistrationAndSchedulingFailExactlyOnce() {
        for (int fail = 1; fail <= 2; fail++) {
            for (boolean throwing : new boolean[]{false,true}) {
                Fixture f = new Fixture();
                if (throwing) f.throwRegistration = fail; else f.failRegistration = fail;
                check(f.start() == AndroidGyroRestProbe.Start.UNAVAILABLE);
                check(!f.probe.running() && f.registrations.size() == fail);
                check(f.unregisters == 1 && f.schedules == 0 && f.cancels == 0);
                check(f.completions.isEmpty());
                f.probe.cancel(); check(f.unregisters == 1);
            }
        }
        Fixture f = new Fixture();
        f.failSchedule = true;
        check(f.start() == AndroidGyroRestProbe.Start.UNAVAILABLE);
        check(f.registrations.size() == 2 && f.unregisters == 1 && f.schedules == 1 && f.cancels == 1);
        check(!f.probe.running() && f.completions.isEmpty());

        Fixture reentrant = new Fixture();
        reentrant.duringRegister = reentrant.probe::cancel;
        check(reentrant.start() == AndroidGyroRestProbe.Start.INELIGIBLE);
        check(reentrant.registrations.size() == 1 && reentrant.unregisters == 1);
        check(reentrant.schedules == 0 && reentrant.completions.isEmpty());
    }

    private static void scopeLossAndOldGenerationCannotPublish() {
        Fixture f = new Fixture();
        check(f.start() == AndroidGyroRestProbe.Start.STARTED);
        AndroidGyroRestProbe.Listener old = f.listener;
        Runnable oldTimer = f.task;
        f.eligible = false;
        f.now += 20*MS;
        old.sample(AndroidGyroRestProbe.Kind.ACCELEROMETER, f.now,0,0,GyroRestDiagnostic.GRAVITY);
        check(!f.probe.running() && f.unregisters == 1 && f.cancels == 1);
        check(f.completions.isEmpty());
        f.eligible = true;
        check(f.start() == AndroidGyroRestProbe.Start.STARTED);
        check(f.listener != old && f.registrations.size() == 4 && f.schedules == 2);
        // A stale event has motion values and a fresh clock, but no authority.
        old.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, f.now, 1,0,0);
        oldTimer.run();
        check(f.probe.running() && f.completions.isEmpty() && f.unregisters == 1);
        f.probe.cancel();
        check(!f.probe.running() && f.completions.isEmpty());
        check(f.unregisters == 2 && f.cancels == 2);

        Fixture timeout = new Fixture();
        check(timeout.start() == AndroidGyroRestProbe.Start.STARTED);
        timeout.eligible = false;
        timeout.now += GyroRestDiagnostic.MAX_DURATION_NS;
        timeout.task.run();
        check(timeout.completions.isEmpty() && timeout.unregisters == 1);

        Fixture cleanupScope = new Fixture();
        check(cleanupScope.start() == AndroidGyroRestProbe.Start.STARTED);
        cleanupScope.duringUnregister = () -> cleanupScope.eligible = false;
        cleanupScope.now += GyroRestDiagnostic.MAX_DURATION_NS;
        cleanupScope.task.run();
        check(cleanupScope.completions.isEmpty() && cleanupScope.unregisters == 1);

        Fixture cleanupCancel = new Fixture();
        check(cleanupCancel.start() == AndroidGyroRestProbe.Start.STARTED);
        cleanupCancel.duringUnregister = cleanupCancel.probe::cancel;
        cleanupCancel.now += GyroRestDiagnostic.MAX_DURATION_NS;
        cleanupCancel.task.run();
        check(cleanupCancel.completions.isEmpty() && cleanupCancel.unregisters == 1);
    }

    private static void actualEstimatorMeasurementAndTerminalSample() {
        Fixture f = new Fixture();
        check(f.start() == AndroidGyroRestProbe.Start.STARTED);
        long start = f.now;
        // Pre-click cached sample is ignored rather than attributed to rest.
        f.listener.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, start-1, 1,0,0);
        check(f.probe.running() && f.completions.isEmpty());
        Runnable oldTimer = f.task;
        AndroidGyroRestProbe.Listener old = f.listener;
        for (int i = 1; i <= 120 && f.probe.running(); i++) {
            f.pair(start + i*20*MS);
        }
        f.only(AndroidGyroRestProbe.End.MEASURED);
        GyroRestDiagnostic.Result result = f.completions.get(0).result;
        check(result.elapsedNs >= GyroRestDiagnostic.MIN_SPAN_NS);
        check(result.pairCount >= GyroRestDiagnostic.MIN_PAIRS);
        check(Math.abs(result.meanX-.001) < 1e-12 && Math.abs(result.meanY+.002) < 1e-12);
        check(f.unregisters == 1 && f.cancels == 1);
        oldTimer.run();
        old.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, f.now, 1,0,0);
        f.only(AndroidGyroRestProbe.End.MEASURED);

        Fixture motion = new Fixture();
        check(motion.start() == AndroidGyroRestProbe.Start.STARTED);
        motion.now += 20*MS;
        motion.listener.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, motion.now, 1,0,0);
        motion.only(AndroidGyroRestProbe.End.MOTION);
        check(motion.unregisters == 1 && motion.cancels == 1);

        Fixture malformed = new Fixture();
        check(malformed.start() == AndroidGyroRestProbe.Start.STARTED);
        malformed.now += 20*MS;
        malformed.listener.sample(AndroidGyroRestProbe.Kind.ACCELEROMETER, malformed.now+1, 0,0,9.8);
        malformed.only(AndroidGyroRestProbe.End.UNKNOWN);
        check(malformed.unregisters == 1 && malformed.cancels == 1);
    }

    private static void wallClockAndCleanupFailuresFailClosed() {
        Fixture early = new Fixture();
        check(early.start() == AndroidGyroRestProbe.Start.STARTED);
        early.now += 100*MS;
        early.task.run();
        early.only(AndroidGyroRestProbe.End.UNKNOWN);
        check(early.schedules == 1 && early.unregisters == 1); // no retry

        Fixture late = new Fixture();
        check(late.start() == AndroidGyroRestProbe.Start.STARTED);
        late.now += GyroRestDiagnostic.MAX_DURATION_NS + 1;
        late.listener.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, late.now, 0,0,0);
        late.only(AndroidGyroRestProbe.End.UNKNOWN);
        check(late.unregisters == 1);

        Fixture rollback = new Fixture();
        check(rollback.start() == AndroidGyroRestProbe.Start.STARTED);
        rollback.pair(rollback.now + 20*MS);
        rollback.now -= 1;
        rollback.listener.sample(AndroidGyroRestProbe.Kind.GYROSCOPE, rollback.now, 0,0,0);
        rollback.only(AndroidGyroRestProbe.End.UNKNOWN);

        Fixture broken = new Fixture();
        check(broken.start() == AndroidGyroRestProbe.Start.STARTED);
        broken.throwUnregister = true;
        broken.now += GyroRestDiagnostic.MAX_DURATION_NS;
        broken.task.run();
        broken.only(AndroidGyroRestProbe.End.UNAVAILABLE);
        check(broken.start() == AndroidGyroRestProbe.Start.UNAVAILABLE);
        check(broken.registrations.size() == 2 && broken.unregisters == 1);

        Fixture clock = new Fixture();
        clock.now = Long.MAX_VALUE;
        check(clock.start() == AndroidGyroRestProbe.Start.UNAVAILABLE);
        check(clock.registrations.isEmpty() && clock.schedules == 0);
    }

    private static void processGateCannotBypassUncertainRetirement() {
        AndroidGyroRestProbe.ProcessGate gate = new AndroidGyroRestProbe.ProcessGate();
        Object oldActivity = new Object(), newActivity = new Object(), laterActivity = new Object();
        check(!gate.acquire(null));
        check(gate.acquire(oldActivity));
        check(!gate.acquire(oldActivity) && !gate.acquire(newActivity));
        gate.release(newActivity, true); // not the actual owner
        check(!gate.acquire(newActivity));
        gate.release(oldActivity, true);
        check(gate.acquire(newActivity)); // clean retirement permits explicit next owner
        gate.release(newActivity, false); // native unregister threw
        check(!gate.acquire(oldActivity) && !gate.acquire(laterActivity));
        gate.release(newActivity, true); // late/wrong release cannot repair uncertainty
        check(!gate.acquire(laterActivity));
    }

    public static void main(String[] args) {
        processGateCannotBypassUncertainRetirement();
        explicitStartAndNoCallbackTimeout();
        partialRegistrationAndSchedulingFailExactlyOnce();
        scopeLossAndOldGenerationCannotPublish();
        actualEstimatorMeasurementAndTerminalSample();
        wallClockAndCleanupFailuresFailClosed();
        System.out.println("ANDROID_GYRO_REST_PROBE_PASS");
    }
}
