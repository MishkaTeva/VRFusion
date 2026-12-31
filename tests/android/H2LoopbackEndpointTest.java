package com.vrfusion.tracker;

import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

public final class H2LoopbackEndpointTest {
    private static void check(boolean b){if(!b)throw new AssertionError("H2 loopback endpoint");}
    private static Socket connect(int port)throws IOException{Socket s=new Socket();s.connect(new InetSocketAddress(InetAddress.getByName("127.0.0.1"),port),1000);return s;}
    private static void rejected(H2LoopbackEndpoint ep)throws Exception{try{ep.accept();throw new AssertionError("accepted twice");}catch(IOException expected){}}
    public static void main(String[] args)throws Exception{
        String pin="1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
        String challenge="0123456789abcdef0123456789abcdef";
        String offer=pin+":"+challenge+":1:2:fffffffffffffffd:4:1:1600:800:60000";
        H2ProvisionedOffer parsed=H2ProvisionedOffer.parse(offer,pin);
        check(parsed!=null&&parsed.scope.generation==-3L&&parsed.pcPinBytes().length==32);
        for(String bad:new String[]{offer+":0",offer.replace(":1:2:",":01:2:"),offer.replace(":1600:800:",":1601:800:"),offer.replace(challenge,"00000000000000000000000000000000"),offer.replace(pin,"a"+pin.substring(1)),offer.replace(":60000",":9223372036854775808"),offer.replace("fffffffffffffffd","FFFFFFFFFFFFFFFD")})check(H2ProvisionedOffer.parse(bad,pin)==null);
        try{H2LoopbackEndpoint.bind(()->false,1000);throw new AssertionError("unauthorized bind");}catch(IOException expected){}
        AtomicBoolean owner=new AtomicBoolean(true);
        try(H2LoopbackEndpoint ep=H2LoopbackEndpoint.bind(owner::get,2000);Socket client=connect(ep.port())){
            try(Socket accepted=ep.accept()){
                check(accepted.getLocalAddress().isLoopbackAddress()&&accepted.getInetAddress().isLoopbackAddress());
                rejected(ep);client.getOutputStream().write(17);check(accepted.getInputStream().read()==17);
                owner.set(false);check(!ep.current()&&accepted.isClosed());owner.set(true);check(!ep.current());
            }
        }
        // Close wakes a blocked accept, even if its owner had no peer yet.
        H2LoopbackEndpoint ep=H2LoopbackEndpoint.bind(()->true,2000);
        try{
            CountDownLatch waiting=new CountDownLatch(1),retired=new CountDownLatch(1);AtomicReference<Throwable> failure=new AtomicReference<>();
            Thread t=new Thread(()->{waiting.countDown();try{ep.accept();failure.set(new AssertionError("unexpected accept"));}catch(IOException expected){}finally{retired.countDown();}});t.start();check(waiting.await(1,TimeUnit.SECONDS));ep.close();check(retired.await(1,TimeUnit.SECONDS)&&failure.get()==null);t.join();
        }finally{ep.close();}
        // A silent peer cannot keep a raw connection/handshake alive beyond
        // the absolute lease timer; no read timeout is required to exercise it.
        try(H2LoopbackEndpoint timed=H2LoopbackEndpoint.bind(()->true,1000);Socket client=connect(timed.port());Socket accepted=timed.accept()){
            check(client.getInetAddress().isLoopbackAddress());
            CountDownLatch done=new CountDownLatch(1);AtomicReference<Throwable> failure=new AtomicReference<>();
            Thread t=new Thread(()->{try{accepted.getInputStream().read();failure.set(new AssertionError("no data expected"));}catch(IOException expected){}finally{done.countDown();}});t.start();check(done.await(3,TimeUnit.SECONDS)&&failure.get()==null&&accepted.isClosed()&&!timed.current());t.join();
        }
        System.out.println("H2 provisioned scope and one-shot timed loopback socket PASS");
    }
}
