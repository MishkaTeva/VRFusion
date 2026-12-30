import android.os.SystemClock;
import java.net.*;
import java.util.Arrays;

// F8 opt-in synthetic 64-byte UDP diagnostic. No production IMU, mic or settings.
public final class F8DscpProbe {
    public static void main(String[] args) throws Exception {
        if(args.length!=3||!args[0].matches("[0-9]{1,3}([.][0-9]{1,3}){3}")||!args[2].matches("[a-fA-F0-9]{16}"))throw new IllegalArgumentException("args");
        InetAddress dest=InetAddress.getByName(args[0]);
        if(!(dest instanceof Inet4Address)||!dest.isSiteLocalAddress())throw new IllegalArgumentException("private LAN only");
        int port=Integer.parseInt(args[1]);
        if(port<1024||port>65535)throw new IllegalArgumentException("port");
        byte[] nonce=args[2].getBytes("US-ASCII");
        try(DatagramSocket socket=new DatagramSocket()){
            byte[] data=new byte[64];System.arraycopy(new byte[]{'F','8','P','1'},0,data,0,4);
            System.arraycopy(nonce,0,data,4,16);
            DatagramPacket packet=new DatagramPacket(data,data.length,dest,port);
            int sent=0;long start=SystemClock.elapsedRealtime();
            for(int group=0;group<4;group++){
                int tos=(group==1||group==2)?184:0;
                try {socket.setTrafficClass(tos);System.out.println("requested="+tos+" readback="+socket.getTrafficClass());}
                catch(SocketException e){System.out.println("requested="+tos+" rejected");}
                for(int i=0;i<100;i++){
                    int seq=group*100+i;
                    data[20]=(byte)(seq>>8);data[21]=(byte)seq;data[22]=(byte)tos;
                    Arrays.fill(data,23,data.length,(byte)(seq&255));
                    socket.send(packet);++sent;Thread.sleep(5L);
                }
            }
            System.out.println("F8_UDP_SENT="+sent+" elapsed_ms="+(SystemClock.elapsedRealtime()-start));
        }
    }
}
