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
    private static void completionReceipts() throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();VideoSession.Requests requests=stopped();
        AtomicLong clock=new AtomicLong(20);
        CodecDoctorDiagnosticFlight flight=new CodecDoctorDiagnosticFlight(gate,clock::get);
        CountDownLatch entered=new CountDownLatch(1),unblock=new CountDownLatch(1);
        CodecDoctorDiagnosticFlight.Ticket first=flight.begin(requests,requests.localStopReceipt(),lease->{
            entered.countDown();waitFor(unblock);return true;
        });
        check(first!=null,"first exact ticket");waitFor(entered);
        check(first.takeCompletion(20)==null,"no receipt before physical termination");
        unblock.countDown();waitIdle(flight);
        CodecDoctorDiagnosticFlight.Completion receipt=first.takeCompletion(20);
        check(receipt!=null&&receipt.current(first,20)&&receipt.covers(first.lease,20),"exact retired lease receipt");
        check(first.takeCompletion(20)==null,"receipt is one shot");
        check(!receipt.current(null,20)&&!receipt.covers(null,20),"missing identity rejected");
        // Same local Stop, same fixture, different flight: publication epoch
        // must not revive the first result even after the second retires.
        CodecDoctorDiagnosticFlight.Ticket second=flight.begin(requests,requests.localStopReceipt(),lease->true);
        check(second!=null,"new exact flight");waitIdle(flight);
        check(!receipt.current(first,20)&&!receipt.covers(second.lease,20),"old receipt revoked by new epoch");
        CodecDoctorDiagnosticFlight.Completion current=second.takeCompletion(20);
        check(current!=null&&!current.current(first,20)&&current.current(second,21),"only exact ticket matches");
        check(!current.current(second,20)&&!current.current(second,21),"delivery clock rollback permanently revokes");
        CodecDoctorDiagnosticFlight.Ticket third=flight.begin(requests,requests.localStopReceipt(),lease->true);
        check(third!=null,"third flight");waitIdle(flight);
        CodecDoctorDiagnosticFlight.Completion age=third.takeCompletion(20);
        long end=20+CodecDoctorDiagnosticFlight.MAX_AGE_MS;
        check(age!=null&&age.current(third,end-1),"strict expiry boundary");
        check(!age.current(third,end)&&!age.current(third,end-1),"expired receipt cannot revive");
        CodecDoctorDiagnosticFlight.Ticket fourth=flight.begin(requests,requests.localStopReceipt(),lease->true);
        check(fourth!=null,"fourth flight");waitIdle(flight);
        CodecDoctorDiagnosticFlight.Completion conflict=fourth.takeCompletion(20);
        check(conflict!=null,"fourth receipt");
        VideoSession.Gate.DiagnosticLease other=gate.tryReserveDiagnostic(requests,requests.localStopReceipt());
        // Deliberately do not observe the intervening reservation. It models
        // failure to allocate a Flight ticket after Gate already reserved.
        check(other!=null&&gate.cancelDiagnostic(other)&&gate.diagnosticAvailable(),"unobserved reservation/cancel ABA");
        check(!conflict.current(fourth,20),"gate identity prevents unseen idle ABA revival");
        CodecDoctorDiagnosticFlight.Ticket fifth=flight.begin(requests,requests.localStopReceipt(),lease->true);
        check(fifth!=null,"fifth flight");waitIdle(flight);
        CodecDoctorDiagnosticFlight.Completion revoked=fifth.takeCompletion(20);
        check(revoked!=null,"fifth receipt");
        // Exercise real Gate production start/stop with host-only workers,
        // holding the same diagnostic local request to isolate Gate identity.
        CountDownLatch productionEntered=new CountDownLatch(1),productionRelease=new CountDownLatch(1);
        VideoSession production=new VideoSession(VideoSession.AVC){
            void receive() throws Exception {productionRelease.await();}
            Decoder openDecoder(String mime){productionEntered.countDown();return new Decoder(){
                public void feed(byte[] data,int offset,int length,int header){}
                public void drain(){}
                public void close(){}
            };}
            void error(String where,Exception failure){throw new AssertionError(where,failure);}
        };
        gate.start(production);waitFor(productionEntered);gate.stop(production);productionRelease.countDown();
        long retiredAt=System.nanoTime()+TimeUnit.SECONDS.toNanos(3);
        while(!gate.diagnosticAvailable()&&System.nanoTime()<retiredAt)Thread.sleep(5);
        check(gate.diagnosticAvailable()&&!revoked.current(fifth,20),"unobserved production start/stop cannot revive receipt");
        CodecDoctorDiagnosticFlight.Ticket sixth=flight.begin(requests,requests.localStopReceipt(),lease->true);
        check(sixth!=null,"sixth flight");waitIdle(flight);
        CodecDoctorDiagnosticFlight.Completion local=sixth.takeCompletion(20);
        check(local!=null&&requests.acceptedStart(),"real local start authority revocation");
        check(!local.current(sixth,20),"explicit Stop authority revocation invalidates receipt");
        VideoSession.Requests fresh=stopped();
        CodecDoctorDiagnosticFlight.Ticket uncertain=flight.begin(fresh,fresh.localStopReceipt(),lease->false);
        check(uncertain!=null,"uncertain worker began");waitIdle(flight);
        check(uncertain.takeCompletion(20)==null&&gate.isQuarantined(),"uncertain cleanup cannot produce completion");
    }
    public static void main(String[] args) throws Exception {
        completionReceipts();startFailure();naturalAndStale();blocked(false,false,true);blocked(true,false,true);
        blocked(false,true,true);blocked(false,false,false);
        System.out.println("CODEC_DOCTOR_DIAGNOSTIC_FLIGHT_PASS");
    }
}
