package com.vrfusion.tracker;

import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.Semaphore;
import java.util.function.LongSupplier;

/** Host-only test peer: actual TCP framing, lease, and read-only query.
 * The service lifecycle and decoder retirement observations are synthetic. */
public final class OwnedVideoIdleLoopback {
    private final PcTrackingLease lease=new PcTrackingLease();
    private final VideoSession.PeerIdleBarrier barrier=new VideoSession.PeerIdleBarrier();
    private final List<String> observations=new ArrayList<>();
    private final boolean expired, dropFirstRenewReply;
    private long leaseNow=100;
    private int renewals,renewalsAtReadiness=-1,stops;
    private boolean done;
    private OwnedVideoIdleLoopback(boolean expired,boolean dropFirstRenewReply){
        this.expired=expired;
        this.dropFirstRenewReply=dropFirstRenewReply;
        OwnedVideoIdleQueryTest.equal(PcTrackingLease.Claim.OWNED,
                lease.claim(OwnedVideoIdleQueryTest.TOKEN,true,leaseNow));
        barrier.listenerReady();barrier.accepted();
    }
    private TcpCommandLine.Reply reply(String raw){
        String command=TcpCommandLine.commandBody(raw);
        if("GET_STAT".equals(command))return new TcpCommandLine.Reply(
                "STAT:YAW=0;DISPLAY_HZ=60;PC_SESSION_V1=1;VIDEO_IDLE_V1=1\n",false);
        String[] parts=command.split(" ",-1);
        if(command.startsWith("PC_VIDEO_IDLE")){
            if(renewalsAtReadiness<0)renewalsAtReadiness=renewals;
            if(expired)leaseNow=100+PcTrackingLease.TTL_MS;
            String result=OwnedVideoIdleQuery.read(command,lease,()->true,()->leaseNow,()->barrier.observed(false));
            observations.add(result.substring("PC_VIDEO_IDLE:".length()));
            // Deliberately model BUSY -> no confirmed EOF -> retired. A real
            // decoder is not running, and the query itself never changes it.
            if(!expired&&observations.size()==1)barrier.retired(false,true);
            else if(!expired&&observations.size()==2)barrier.retired(true,true);
            return new TcpCommandLine.Reply(result+"\n",false);
        }
        if(parts.length!=2||!PcTrackingLease.validToken(parts[1]))
            return new TcpCommandLine.Reply("PC_SESSION:INVALID\n",false);
        if("PC_RENEW".equals(parts[0])){
            renewals++;
            PcTrackingLease.Status status=lease.renew(parts[1],leaseNow);
            OwnedVideoIdleQueryTest.equal(PcTrackingLease.Status.OWNED,status);
            if(dropFirstRenewReply&&renewals==1)return new TcpCommandLine.Reply("",true);
            return new TcpCommandLine.Reply("PC_SESSION:"+status.name()+"\n",false);
        }
        if("PC_STOP".equals(parts[0])){
            stops++;
            PcTrackingLease.Status status=lease.release(parts[1]);
            done=status==PcTrackingLease.Status.STOPPED;
            return new TcpCommandLine.Reply("PC_SESSION:"+status.name()+"\n",true);
        }
        return new TcpCommandLine.Reply("PC_SESSION:INVALID\n",false);
    }
    private void run() throws Exception {
        final long origin=System.nanoTime();
        LongSupplier ioNow=()->(System.nanoTime()-origin)/1_000_000L+1;
        ScheduledThreadPoolExecutor deadlines=TcpCommandLine.writeDeadlines();
        Semaphore slots=TcpCommandLine.persistentSlots();
        try(ServerSocket listener=new ServerSocket(0,4,InetAddress.getByName("127.0.0.1"))){
            listener.setSoTimeout(10000);
            System.out.println("PORT "+listener.getLocalPort());System.out.flush();
            for(int count=0;count<16&&!done&&ioNow.getAsLong()<20000;count++){
                try(Socket client=listener.accept()){
                    TcpCommandLine.serve(client,deadlines,ioNow,ioNow.getAsLong()+TcpCommandLine.TIMEOUT_MS,
                            slots,()->!done,()->()->true,this::reply);
                }
            }
            OwnedVideoIdleQueryTest.equal(true,done);
            OwnedVideoIdleQueryTest.equal(false,lease.isPcOwned());
            // Confirm-PhoneTrackingLease deliberately retries an unobserved
            // ACK with the same exact token. Do not equate transport retries
            // on a slow runner with a second session. Once the fake lease
            // clock is frozen for readiness, no further renewal is due.
            if(renewals<(dropFirstRenewReply?2:1)||renewals>16)throw new AssertionError("Unexpected renewals: "+renewals);
            OwnedVideoIdleQueryTest.equal(renewalsAtReadiness,renewals);
            OwnedVideoIdleQueryTest.equal(1,stops);
            String actual=String.join(",",observations);
            if(!actual.matches(expired?"DENIED(?:,DENIED)*":"BUSY,UNKNOWN,IDLE(?:,IDLE)*"))
                throw new AssertionError("Unexpected readiness observations: "+actual);
            System.out.println("RESULT renew="+renewals+" stop=1 owner=false observations="+actual);
        }finally{deadlines.shutdownNow();}
    }
    public static void main(String[] args) throws Exception {
        if(args.length!=1||!("owned".equals(args[0])||"owned_retry".equals(args[0])||"expired".equals(args[0])))throw new IllegalArgumentException("scenario");
        new OwnedVideoIdleLoopback("expired".equals(args[0]),"owned_retry".equals(args[0])).run();
    }
}
