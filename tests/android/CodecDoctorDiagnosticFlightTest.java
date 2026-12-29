package com.vrfusion.tracker;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

public final class CodecDoctorDiagnosticFlightTest {
    private static void check(boolean yes,String message) { if(!yes)throw new AssertionError(message); }
    private static VideoSession.Requests stopped() {
        VideoSession.Requests requests=new VideoSession.Requests();
        long token=requests.localManualStop(10);
        check(requests.confirmLocalStop(token,10),"explicit Stop ACK");return requests;
    }
    private static void waitFor(CountDownLatch latch) {
        try { check(latch.await(2,TimeUnit.SECONDS),"worker latch timed out"); }
        catch(InterruptedException e){throw new AssertionError(e);}
    }
    private static void waitIdle(CodecDoctorDiagnosticFlight flight) throws Exception {
        long end=System.nanoTime()+TimeUnit.SECONDS.toNanos(3);
        while(flight.busy()&&System.nanoTime()<end)Thread.sleep(5);
        check(!flight.busy(),"independent reaper did not retire flight");
    }
    private static void startFailure() {
        VideoSession.Gate gate=new VideoSession.Gate();
        VideoSession.Requests requests=stopped();
        AtomicBoolean called=new AtomicBoolean();
        CodecDoctorDiagnosticFlight flight=new CodecDoctorDiagnosticFlight(gate,()->10L,task->{throw new IllegalStateException();});
        check(flight.begin(requests,requests.localStopReceipt(),lease->{called.set(true);return true;})==null,
                "no reaper means no native worker");
        check(!called.get()&&!flight.busy()&&gate.diagnosticAvailable(),"unstarted reservation retired");
    }
    private static void naturalAndStale() throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();VideoSession.Requests requests=stopped();
        AtomicLong clock=new AtomicLong(20);
        CodecDoctorDiagnosticFlight flight=new CodecDoctorDiagnosticFlight(gate,clock::get);
        CodecDoctorDiagnosticFlight.Ticket ticket=flight.begin(requests,requests.localStopReceipt(),lease->true);
        check(ticket!=null,"flight began");waitIdle(flight);
        check(ticket.deliverable(20)&&gate.diagnosticAvailable(),"confirmed cleanup and exact termination");
        check(!ticket.deliverable(20+CodecDoctorDiagnosticFlight.MAX_AGE_MS),"result expired");
        check(!ticket.deliverable(19),"result rollback");
        requests.revokeDiagnosticAuthority();
        check(!ticket.deliverable(20),"accepted start revokes even completed ticket");
        requests=stopped();
        CodecDoctorDiagnosticFlight.Ticket newer=flight.begin(requests,requests.localStopReceipt(),lease->true);
        check(newer!=null,"new exact flight");flight.cancel(ticket);waitIdle(flight);
        check(newer.deliverable(20),"stale cancel cannot revoke newer flight");
    }
    private static void blocked(boolean deadline,boolean rollback,boolean confirmed) throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();VideoSession.Requests requests=stopped();
        AtomicLong clock=new AtomicLong(20);
        CodecDoctorDiagnosticFlight flight=new CodecDoctorDiagnosticFlight(gate,clock::get);
        CountDownLatch entered=new CountDownLatch(1),unblock=new CountDownLatch(1);
        CodecDoctorDiagnosticFlight.Ticket ticket=flight.begin(requests,requests.localStopReceipt(),lease->{
            entered.countDown();waitFor(unblock);return confirmed;
        });
        check(ticket!=null,"blocked flight began");waitFor(entered);
        check(ticket.release()==null&&!gate.diagnosticAvailable(),"no early release");
        check(flight.begin(requests,requests.localStopReceipt(),lease->true)==null,"no overlapping flight");
        if(deadline||rollback) {
            clock.set(deadline?20+CodecDoctorDiagnosticFlight.MAX_AGE_MS:19);
            long end=System.nanoTime()+TimeUnit.SECONDS.toNanos(1);
            while(!ticket.cancelled()&&System.nanoTime()<end)Thread.sleep(5);
            check(ticket.cancelled(),"process deadline or rollback revokes worker without UI");
        } else flight.cancelCurrent();
        check(ticket.cancelled()&&flight.busy()&&!gate.diagnosticAvailable(),"cancel cannot free blocked worker");
        unblock.countDown();waitIdle(flight);
        check(!ticket.deliverable(clock.get()),"cancelled result hidden");
        check(gate.isQuarantined()!=confirmed,"uncertain release quarantines");
    }
    public static void main(String[] args) throws Exception {
        startFailure();naturalAndStale();blocked(false,false,true);blocked(true,false,true);
        blocked(false,true,true);blocked(false,false,false);
        System.out.println("CODEC_DOCTOR_DIAGNOSTIC_FLIGHT_PASS");
    }
}
