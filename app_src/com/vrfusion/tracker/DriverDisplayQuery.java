package com.vrfusion.tracker;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.nio.charset.StandardCharsets;
import java.util.function.LongSupplier;

/** A bounded read-only display query. A fresh socket isolates queued command replies. */
final class DriverDisplayQuery {
    private static final long TIMEOUT_MS=180;
    private static final int MAX_REPLIES=16;
    private DriverDisplayQuery() {}

    static DisplayRefreshTelemetry.DriverDisplayReceipt query(InetAddress peer,int port,long generation,LongSupplier clock) {
        if(peer==null||port<1||port>65535||clock==null) return null;
        try (DatagramSocket socket = new DatagramSocket()) {
            socket.connect(peer,port);
            byte[] data = "GET_DISPLAY_CONTROLS".getBytes(StandardCharsets.US_ASCII);
            long requestedAt=clock.getAsLong();
            if(requestedAt<0||requestedAt>Long.MAX_VALUE-TIMEOUT_MS)return null;
            socket.send(new DatagramPacket(data,data.length,peer,port));
            byte[] reply = new byte[128];
            DatagramPacket packet = new DatagramPacket(reply,reply.length);
            long deadline=requestedAt+TIMEOUT_MS;
            long highWater=requestedAt;
            for(int attempts=0;attempts<MAX_REPLIES;attempts++) {
                long before=clock.getAsLong();
                if(before<highWater||before>=deadline) break;
                socket.setSoTimeout((int)(deadline-before));
                packet.setLength(reply.length);
                socket.receive(packet);
                long receivedAt=clock.getAsLong();
                if(receivedAt<before||receivedAt>=deadline) break;
                // Even an ignored datagram advances the monotonic receipt fence.
                highWater=receivedAt;
                if (!peer.equals(packet.getAddress()) || packet.getPort()!=port || packet.getLength()>=reply.length) continue;
                DisplayRefreshTelemetry.DriverDisplayState parsed=DisplayRefreshTelemetry.parseDriverDisplayState(
                        new String(reply,0,packet.getLength(),StandardCharsets.US_ASCII));
                if(parsed!=null) return new DisplayRefreshTelemetry.DriverDisplayReceipt(parsed,peer,generation,requestedAt,receivedAt);
            }
        } catch(Exception ignored) { }
        return null;
    }
}
