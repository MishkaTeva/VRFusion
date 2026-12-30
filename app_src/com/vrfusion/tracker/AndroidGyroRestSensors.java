package com.vrfusion.tracker;

import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;

/**
 * Dedicated calibrated standard-sensor adapter for the explicit rest probe.
 * Construction does not query, register or activate any sensor. No access to
 * tracking listeners, pose, network, recenter, permissions or configuration.
 */
final class AndroidGyroRestSensors {
    // Diagnostic-only process lifetime. A failed native unregister cannot
    // be bypassed by opening another dialog or recreating an Activity.
    // Shared with the separate magnetic-field observation: no overlapping
    // inertial diagnostic listeners, including uncertain native retirement.
    static final AndroidGyroRestProbe.ProcessGate PROCESS_GATE = new AndroidGyroRestProbe.ProcessGate();
    private AndroidGyroRestSensors() {}

    static AndroidGyroRestProbe create(SensorManager manager) {
        Handler handler = new Handler(Looper.getMainLooper());
        AndroidGyroRestProbe.Source source = new DedicatedSource(manager, handler);
        AndroidGyroRestProbe.Timer timer = new AndroidGyroRestProbe.Timer() {
            @Override
            public boolean schedule(Runnable task, long delayNs) {
                // Round up; never schedule earlier than the requested duration.
                if (delayNs <= 0) return false;
                long delayMs = delayNs / 1_000_000L + (delayNs % 1_000_000L == 0 ? 0 : 1);
                return handler.postDelayed(task, delayMs);
            }

            @Override
            public void cancel(Runnable task) {
                handler.removeCallbacks(task); // only this generation's timer
            }
        };
        return new AndroidGyroRestProbe(SystemClock::elapsedRealtimeNanos, source, timer);
    }

    private static final class DedicatedSource implements AndroidGyroRestProbe.Source {
        private final SensorManager manager;
        private final Handler handler;
        private Registration current;
        private AndroidGyroRestProbe.Listener gateOwner;

        DedicatedSource(SensorManager manager, Handler handler) {
            this.manager = manager;
            this.handler = handler;
        }

        private final class Registration implements SensorEventListener {
            final AndroidGyroRestProbe.Listener target;
            final Sensor gyro;
            final Sensor accel;

            Registration(AndroidGyroRestProbe.Listener target, Sensor gyro, Sensor accel) {
                this.target = target;
                this.gyro = gyro;
                this.accel = accel;
            }

            @Override
            public void onSensorChanged(SensorEvent event) {
                if (current != this || event == null || event.sensor == null) return;
                AndroidGyroRestProbe.Kind kind;
                if (event.sensor == gyro && event.sensor.getType() == Sensor.TYPE_GYROSCOPE) {
                    kind = AndroidGyroRestProbe.Kind.GYROSCOPE;
                } else if (event.sensor == accel && event.sensor.getType() == Sensor.TYPE_ACCELEROMETER) {
                    kind = AndroidGyroRestProbe.Kind.ACCELEROMETER;
                } else return;
                // Do not retain Android's recycled event/value array. Invalid
                // known-source vectors let the pure estimator fail closed.
                if (event.values == null || event.values.length < 3) {
                    target.sample(kind, event.timestamp, Double.NaN, Double.NaN, Double.NaN);
                } else {
                    target.sample(kind, event.timestamp, event.values[0], event.values[1], event.values[2]);
                }
            }

            @Override
            public void onAccuracyChanged(Sensor sensor, int accuracy) {
                // No sensor control, fusion or calibration side effect here.
            }
        }

        @Override
        public boolean register(AndroidGyroRestProbe.Kind kind, AndroidGyroRestProbe.Listener target) {
            if (manager == null || target == null || kind == null) return false;
            if (current == null) {
                if (gateOwner != null || !PROCESS_GATE.acquire(target)) return false;
                gateOwner = target; // cleanup also handles missing sensor/lookup throw
                // Exact standard calibrated gyro + accelerometer. No game
                // rotation vector, uncalibrated gyro, or fallback sensors.
                Sensor gyro = manager.getDefaultSensor(Sensor.TYPE_GYROSCOPE);
                Sensor accel = manager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER);
                if (gyro == null || gyro.getType() != Sensor.TYPE_GYROSCOPE
                        || accel == null || accel.getType() != Sensor.TYPE_ACCELEROMETER) return false;
                current = new Registration(target, gyro, accel);
            }
            if (gateOwner != target || current.target != target) return false;
            Sensor sensor = kind == AndroidGyroRestProbe.Kind.GYROSCOPE ? current.gyro : current.accel;
            return manager.registerListener(current, sensor, SensorManager.SENSOR_DELAY_GAME, handler);
        }

        @Override
        public void unregister(AndroidGyroRestProbe.Listener target) {
            if (gateOwner != target || target == null) return;
            Registration owned = current;
            current = null; // old callbacks cannot forward into a new lifetime
            gateOwner = null;
            boolean retired = false;
            try {
                if (owned != null) manager.unregisterListener(owned); // exactly this listener, both registrations
                // A failed sensor lookup before Registration did not register
                // anything. Otherwise only successful native return retires.
                retired = true;
            } finally {
                PROCESS_GATE.release(target, retired);
            }
        }
    }
}
