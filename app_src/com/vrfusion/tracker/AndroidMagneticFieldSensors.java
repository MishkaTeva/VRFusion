package com.vrfusion.tracker;

import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;

/** Dedicated foreground TYPE_MAGNETIC_FIELD listener, never a tracker. */
final class AndroidMagneticFieldSensors {
    private AndroidMagneticFieldSensors() {}
    static MagneticFieldProbe create(SensorManager manager){
        Handler handler=new Handler(Looper.getMainLooper());
        return new MagneticFieldProbe(SystemClock::elapsedRealtimeNanos,new Source(manager,handler),new MagneticFieldProbe.Timer(){
            public boolean schedule(Runnable task,long delayNs){
                if(delayNs<=0)return false;
                return handler.postDelayed(task,delayNs/1_000_000L+(delayNs%1_000_000L==0?0:1));
            }
            public void cancel(Runnable task){handler.removeCallbacks(task);}
        });
    }
    private static final class Source implements MagneticFieldProbe.Source {
        final SensorManager manager;final Handler handler;
        Registration current;MagneticFieldProbe.Listener owner;
        Source(SensorManager manager,Handler handler){this.manager=manager;this.handler=handler;}
        private final class Registration implements SensorEventListener {
            final MagneticFieldProbe.Listener target;final Sensor sensor;
            Registration(MagneticFieldProbe.Listener target,Sensor sensor){this.target=target;this.sensor=sensor;}
            public void onSensorChanged(SensorEvent event){
                if(current!=this)return;
                if(event==null||event.sensor==null){target.sample(-1,0,Double.NaN,Double.NaN,Double.NaN);return;}
                if(event.sensor!=sensor||event.sensor.getType()!=Sensor.TYPE_MAGNETIC_FIELD)return;
                if(event.values==null||event.values.length<3){target.sample(event.timestamp,0,Double.NaN,Double.NaN,Double.NaN);return;}
                target.sample(event.timestamp,event.accuracy,event.values[0],event.values[1],event.values[2]);
            }
            public void onAccuracyChanged(Sensor sensor,int accuracy){/* the actual sample carries accuracy */}
        }
        public boolean register(MagneticFieldProbe.Listener target){
            if(manager==null||target==null||owner!=null||!AndroidGyroRestSensors.PROCESS_GATE.acquire(target))return false;
            owner=target;
            Sensor sensor=manager.getDefaultSensor(Sensor.TYPE_MAGNETIC_FIELD,false);
            if(sensor==null||sensor.getType()!=Sensor.TYPE_MAGNETIC_FIELD||sensor.getReportingMode()!=Sensor.REPORTING_MODE_CONTINUOUS)return false;
            current=new Registration(target,sensor);
            return manager.registerListener(current,sensor,SensorManager.SENSOR_DELAY_GAME,handler);
        }
        public void unregister(MagneticFieldProbe.Listener target){
            if(target==null||owner!=target)return;
            Registration owned=current;current=null;owner=null;boolean retired=false;
            try{if(owned!=null)manager.unregisterListener(owned);retired=true;}
            finally{AndroidGyroRestSensors.PROCESS_GATE.release(target,retired);}
        }
    }
}
