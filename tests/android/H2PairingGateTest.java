package com.vrfusion.tracker;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicInteger;

public final class H2PairingGateTest {
    private static void require(boolean condition){if(!condition)throw new AssertionError("H2 pairing gate");}
    private static final String PC="1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
    public static void main(String[] args)throws Exception {
        H2PairingGate<Object> gate=new H2PairingGate<>();Object a=new Object(),b=new Object(),key=new Object();
        require(H2PairingGate.pin(PC)!=null);require(H2PairingGate.pin(PC.toUpperCase(java.util.Locale.ROOT))==null);
        require(H2PairingGate.pin(PC+"0")==null);require(H2PairingGate.pin(PC.substring(1))==null);
        require(H2PairingGate.pin("0000000000000000000000000000000000000000000000000000000000000000")==null);
        require(gate.claim(2000,PC,10)==null);require(gate.arm(a,PC,-1)==null);
        require(gate.arm(a,PC,Long.MAX_VALUE)==null);
        H2PairingGate.Ticket first=gate.arm(a,PC,10);require(first!=null);
        require(gate.status(a,10)==H2PairingGate.Status.WAITING&&gate.status(b,10)==H2PairingGate.Status.OFF);
        require(gate.arm(b,PC,11)==null);require(gate.claim(0,PC,11)==null);require(gate.claim(1000,PC,11)==null);
        require(gate.claim(10001,PC,11)==null);require(gate.claim(2000,"a"+PC.substring(1),11)==null);
        require(gate.claim(2000,PC,12)==first);require(gate.claim(2000,PC,13)==null);require(gate.status(a,13)==H2PairingGate.Status.PREPARING);
        require(gate.publish(first,key,14));require(!gate.publish(first,new Object(),15));require(gate.status(a,15)==H2PairingGate.Status.EXCHANGED);
        require(gate.cancel(b)==null&&gate.active(first,16));require(gate.cancel(a)==key);
        require(!gate.active(first,17));require(!gate.publish(first,key,17));require(gate.status(a,17)==H2PairingGate.Status.OFF);
        H2PairingGate.Ticket next=gate.arm(a,PC,18);require(next!=null&&next!=first);
        require(gate.retire(first)==null&&gate.active(next,19));require(gate.claim(2000,PC,20)==next);
        require(!gate.active(next,19));require(!gate.active(next,21));require(!gate.publish(next,key,21));gate.retire(next);
        next=gate.arm(a,PC,100);require(gate.claim(2000,PC,30100)==null);require(gate.claim(2000,PC,29999)==null);gate.retire(next);
        next=gate.arm(a,PC,100);require(gate.claim(2000,PC,30099)==next);require(!gate.publish(next,key,30100));gate.retire(next);
        next=gate.arm(a,PC,200);require(gate.claim(2000,PC,201)==next);gate.cancel(a);require(!gate.publish(next,key,202));
        final H2PairingGate.Ticket race=gate.arm(a,PC,300);AtomicInteger winners=new AtomicInteger();CountDownLatch go=new CountDownLatch(1);
        Thread[] threads=new Thread[16];for(int i=0;i<threads.length;i++){
            threads[i]=new Thread(()->{try{go.await();if(gate.claim(2000,PC,301)==race)winners.incrementAndGet();}catch(InterruptedException e){Thread.currentThread().interrupt();}});threads[i].start();
        }
        go.countDown();for(Thread t:threads)t.join();require(winners.get()==1);require(gate.publish(race,key,302));require(gate.retire(race)==key);
        H2PairingGate.Ticket handoff=gate.arm(a,PC,400);require(handoff!=null);
        require(gate.transfer(a,401)==null);require(gate.claim(2000,PC,402)==handoff);require(gate.publish(handoff,key,403));
        require(gate.transfer(b,404)==null);H2PairingGate.Transfer<Object> transfer=gate.transfer(a,405);
        require(transfer!=null&&transfer.ticket==handoff&&transfer.identity==key&&gate.retire(handoff)==null);
        require(gate.transfer(a,406)==null&&gate.status(a,406)==H2PairingGate.Status.OFF);
        System.out.println("H2 pairing gate: exact pin, UID, expiry, one-shot, cancellation, rollback, 16-way race PASS");
    }
}
