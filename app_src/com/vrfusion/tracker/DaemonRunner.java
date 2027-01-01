package com.vrfusion.tracker;

import android.content.Context;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Looper;
import android.os.SystemClock;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.lang.reflect.Method;

public class DaemonRunner {
    public static void main(String[] args) {
        System.out.println("VRFusion Standalone Daemon started!");
        try {
            Looper.prepare();

            // Reflection to get system Context
            Class<?> activityThreadClass = Class.forName("android.app.ActivityThread");
            Method currentActivityThreadMethod = activityThreadClass.getMethod("currentActivityThread");
            Object activityThread = currentActivityThreadMethod.invoke(null);
            if (activityThread == null) {
                Method systemMainMethod = activityThreadClass.getMethod("systemMain");
                activityThread = systemMainMethod.invoke(null);
            }
            Method getSystemContextMethod = activityThreadClass.getMethod("getSystemContext");
            Context context = (Context) getSystemContextMethod.invoke(activityThread);

            SensorManager sm = (SensorManager) context.getSystemService(Context.SENSOR_SERVICE);
            Sensor rotSensor = sm.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR);
            if (rotSensor == null) {
                rotSensor = sm.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR);
            }

            DatagramSocket socket = new DatagramSocket();
            InetAddress pcAddr = InetAddress.getByName("192.168.31.2");
            int port = 9550;

            final float[] q = new float[4];
            final byte[] buf = new byte[64];

            sm.registerListener(new DaemonSensorListener(socket, pcAddr, port, q, buf),
                    rotSensor, SensorManager.SENSOR_DELAY_FASTEST);

            System.out.println("Sensor loop active and transmitting to 192.168.31.2:9550");
            Looper.loop();
        } catch (Exception e) {
            e.printStackTrace();
        }
    }

    static class DaemonSensorListener implements SensorEventListener {
        private final DatagramSocket socket;
        private final InetAddress pcAddr;
        private final int port;
        private final float[] q;
        private final byte[] buf;
        private long lastStampUs;

        DaemonSensorListener(DatagramSocket socket, InetAddress pcAddr, int port, float[] q, byte[] buf) {
            this.socket = socket;
            this.pcAddr = pcAddr;
            this.port = port;
            this.q = q;
            this.buf = buf;
        }

        @Override
        public void onSensorChanged(SensorEvent event) {
            long uptime=System.nanoTime();
            long elapsed=SystemClock.elapsedRealtimeNanos();
            long stamp=KvriPacket.sensorStampUs(event.timestamp,elapsed,uptime,lastStampUs);
            if(stamp==0)return;
            SensorManager.getQuaternionFromVector(q,event.values);
            for(float component:q)if(!Float.isFinite(component))return;
            KvriPacket.write(buf,(short)0,stamp,q[0],q[1],q[2],q[3],0f,0f,0f);
            try {
                if(!KvriPacket.rotationFresh(event.timestamp,SystemClock.elapsedRealtimeNanos()))return;
                socket.send(new DatagramPacket(buf,KvriPacket.SIZE,pcAddr,port));
                lastStampUs=stamp;
            } catch (Exception ignored) {}
        }

        @Override
        public void onAccuracyChanged(Sensor sensor, int accuracy) {}
    }
}
