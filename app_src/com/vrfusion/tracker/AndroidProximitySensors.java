package com.vrfusion.tracker;

import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;

/** Dedicated local TYPE_PROXIMITY adapter. No registration on construction. */
final class AndroidProximitySensors {
    private static final LocalProximityProbe.ProcessGate PROCESS_GATE = new LocalProximityProbe.ProcessGate();
    private AndroidProximitySensors() {}

    static LocalProximityProbe create(SensorManager manager) {
        Handler handler=new Handler(Looper.getMainLooper());
        LocalProximityProbe.Source source=new DedicatedSource(manager,handler);
        LocalProximityProbe.Timer timer=new LocalProximityProbe.Timer() {
            @Override public boolean schedule(Runnable task,long delayNs) {
                if (delayNs<=0) return false;
                long delayMs=delayNs/1_000_000L+(delayNs%1_000_000L==0?0:1);
                return handler.postDelayed(task,delayMs);
            }
            @Override public void cancel(Runnable task) { handler.removeCallbacks(task); }
        };
        return new LocalProximityProbe(SystemClock::elapsedRealtimeNanos,source,timer);
    }

    private static final class DedicatedSource implements LocalProximityProbe.Source {
        private final SensorManager manager;
        private final Handler handler;
        private Registration current;
        private LocalProximityProbe.Listener gateOwner;

        private final class Registration implements SensorEventListener {
            final LocalProximityProbe.Listener target;
            final Sensor sensor;
            final float maxRange;
            Registration(LocalProximityProbe.Listener target,Sensor sensor,float maxRange) {
                this.target=target;this.sensor=sensor;this.maxRange=maxRange;
            }
            @Override public void onSensorChanged(SensorEvent event) {
                if (current!=this) return;
                if (event==null || event.sensor==null) {
                    target.sample(-1L,Double.NaN,maxRange);
                    return;
                }
                if (event.sensor!=sensor || event.sensor.getType()!=Sensor.TYPE_PROXIMITY) return;
                // Do not retain Android's recycled event/value array. No
                // device identifier, raw distance or sensor metadata escapes.
                double distance=event.values==null||event.values.length<1?Double.NaN:event.values[0];
                target.sample(event.timestamp,distance,maxRange);
            }
            @Override public void onAccuracyChanged(Sensor sensor,int accuracy) {
                // Proximity accuracy metadata is not a physical validation.
            }
        }

        DedicatedSource(SensorManager manager,Handler handler) { this.manager=manager;this.handler=handler; }

        @Override public boolean register(LocalProximityProbe.Listener target) {
            if (manager==null || target==null || gateOwner!=null || !PROCESS_GATE.acquire(target)) return false;
            gateOwner=target;
            // Prefer a non-wakeup proximity sensor. Devices may expose only
            // Android's default wake-up proximity sensor; no app lock or
            // display policy is requested, and collection is foreground-only.
            Sensor sensor=manager.getDefaultSensor(Sensor.TYPE_PROXIMITY,false);
            if (sensor==null) sensor=manager.getDefaultSensor(Sensor.TYPE_PROXIMITY);
            if (sensor==null || sensor.getType()!=Sensor.TYPE_PROXIMITY
                    || sensor.getReportingMode()!=Sensor.REPORTING_MODE_ON_CHANGE) return false;
            float range=sensor.getMaximumRange();
            if (!Float.isFinite(range) || range<=0f) return false;
            current=new Registration(target,sensor,range);
            return manager.registerListener(current,sensor,SensorManager.SENSOR_DELAY_NORMAL,handler);
        }

        @Override public void unregister(LocalProximityProbe.Listener target) {
            if (target==null || gateOwner!=target) return;
            Registration owned=current;
            current=null;gateOwner=null;
            boolean retired=false;
            try {
                if (owned!=null) manager.unregisterListener(owned);
                retired=true;
            } finally { PROCESS_GATE.release(target,retired); }
        }
    }
}
