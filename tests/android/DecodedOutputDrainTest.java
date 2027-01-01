package com.vrfusion.tracker;

import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

public final class DecodedOutputDrainTest {
    private static final class Fake implements DecodedOutputDrain.CodecOutput {
        final int[] ids;
        final List<String> releases = new ArrayList<>();
        long[] times;
        int next, formats, stopAt = -1, invalidId = -1, failRelease = -1;
        boolean failFormat, valid = true, suppressRender;
        int freshChecks, expireAt=Integer.MAX_VALUE;
        long localNow=0;
        @Override public boolean presentationFresh(long pts){
            return ++freshChecks<expireAt&&(localNow==0||LocalVideoAge.fresh(pts,localNow));
        }
        Fake(int... ids) { this.ids = ids; }
        Fake pts(long... times) { this.times = times; return this; }
        @Override public int pollOutput() { return next < ids.length ? ids[next++] : -1; }
        @Override public long presentationTimeUs() { return times == null ? next : times[next - 1]; }
        @Override public boolean displayable() { return ids[next - 1] != invalidId; }
        @Override public void formatChanged() {
            formats++;
            if (failFormat) throw new IllegalStateException("format");
        }
        @Override public boolean stopped() { return stopAt >= 0 && next >= stopAt; }
        @Override public boolean canRender() { return valid; }
        @Override public boolean releaseOutput(int id, boolean render) {
            render = render && !suppressRender;
            releases.add(id + ":" + render);
            if (id == failRelease) throw new IllegalStateException("release");
            return render;
        }
    }

    private static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }
    private static void expect(Fake f, String... releases) {
        if (!f.releases.equals(Arrays.asList(releases))) throw new AssertionError(f.releases.toString());
    }
    private static void fails(DecodedOutputDrain drain, Fake f) {
        try {
            drain.drain(f);
            throw new AssertionError("codec error swallowed");
        } catch (IllegalStateException expected) {}
    }

    public static void main(String[] args) {
        DecodedOutputDrain.FormatSignature format = new DecodedOutputDrain.FormatSignature(3);
        int[] values = {2160,1080,6};
        ByteBuffer hdr = ByteBuffer.wrap(new byte[]{1,2,3}); hdr.position(1);
        check(format.changed(values,hdr) && hdr.position()==1);
        for (int i=0;i<120;i++) check(!format.changed(values,hdr)); // dynamic-only events
        hdr.put(2,(byte)4); check(format.changed(values,hdr)); // static HDMI metadata changed
        values[0]=1920; check(format.changed(values,hdr) && !format.changed(values,hdr));
        check(format.changed(values,null) && !format.changed(values,null));
        DecodedOutputDrain drain = new DecodedOutputDrain();
        Fake single = new Fake(1);
        check(drain.drain(single));
        expect(single, "1:true");
        check(drain.readyFrames() == 1 && drain.coalescedFrames() == 0);
        Fake batch = new Fake(1, -2, 2, -3, 3, 4).pts(8, 0, 10, 0, 9, 15);
        batch.invalidId = 4;
        check(drain.drain(batch) && batch.formats == 1);
        expect(batch, "1:false", "3:false", "4:false", "2:true");
        check(drain.readyFrames() == 3 && drain.coalescedFrames() == 2);
        Fake late = new Fake(5,6).pts(7,10);
        check(!drain.drain(late));
        expect(late,"5:false","6:false");
        check(drain.readyFrames()==2 && drain.staleFrames()==2 && drain.coalescedFrames()==0);
        Fake mixed=new Fake(7,8,9,10).pts(9,11,12,10);
        check(drain.drain(mixed));expect(mixed,"7:false","8:false","10:false","9:true");
        check(drain.readyFrames()==4&&drain.staleFrames()==2&&drain.coalescedFrames()==1);
        Fake revoked=new Fake(11).pts(20);revoked.suppressRender=true;
        check(!drain.drain(revoked));expect(revoked,"11:false");
        Fake afterRevocation=new Fake(12).pts(13);
        check(drain.drain(afterRevocation));expect(afterRevocation,"12:true");
        Fake duplicate=new Fake(13).pts(13);
        check(!drain.drain(duplicate));expect(duplicate,"13:false");
        Fake failedSubmit=new Fake(14).pts(30);failedSubmit.failRelease=14;
        fails(drain,failedSubmit);expect(failedSubmit,"14:true");
        Fake afterFailure=new Fake(15).pts(14);
        check(drain.drain(afterFailure));expect(afterFailure,"15:true");
        Fake oldByAge=new Fake(16).pts(15);oldByAge.localNow=100015;
        check(!drain.drain(oldByAge));expect(oldByAge,"16:false");
        check(drain.staleFrames()==1);
        Fake expireAfterPoll=new Fake(17).pts(16);expireAfterPoll.expireAt=2;
        check(!drain.drain(expireAfterPoll));expect(expireAfterPoll,"17:false");
        check(drain.staleFrames()==1);
        Fake recovered=new Fake(18).pts(17);
        check(drain.drain(recovered));expect(recovered,"18:true");
        check(!drain.drain(new Fake()));
        check(drain.readyFrames() == 0 && drain.coalescedFrames() == 0);
        // The following unrelated fixtures each model a new decoder lifetime.
        drain = new DecodedOutputDrain();
        Fake bound = new Fake(1, 2, 3, 4, 5, 6, 7, 8, 9);
        check(drain.drain(bound) && bound.next == 8);
        expect(bound, "1:false", "2:false", "3:false", "4:false", "5:false", "6:false", "7:false", "8:true");
        drain = new DecodedOutputDrain();
        Fake stop = new Fake(1, 2, 3);
        stop.stopAt = 2;
        check(!drain.drain(stop) && stop.next == 2);
        expect(stop, "1:false", "2:false");
        check(drain.readyFrames() == 2 && drain.coalescedFrames() == 0);
        drain = new DecodedOutputDrain();
        Fake invalid = new Fake(1);
        invalid.valid = false;
        check(!drain.drain(invalid));
        expect(invalid, "1:false");
        check(drain.readyFrames() == 1 && drain.coalescedFrames() == 0);
        drain = new DecodedOutputDrain();
        Fake formatFailure = new Fake(1, -2);
        formatFailure.failFormat = true;
        fails(drain, formatFailure);
        expect(formatFailure, "1:false");
        drain = new DecodedOutputDrain();
        Fake releaseFailure = new Fake(1, 2, 3);
        releaseFailure.failRelease = 1;
        fails(drain, releaseFailure);
        expect(releaseFailure, "1:false", "2:false", "3:false");
        // Per-frame HDR metadata events must not consume the 8 data-buffer poll budget.
        drain = new DecodedOutputDrain();
        Fake interleaved = new Fake(-2, 1, -2, 2, -2, 3, -2, 4, -2, 5, -2, 6, -2, 7, -2, 8, 9)
                .pts(0, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0, 8, 9);
        check(drain.drain(interleaved) && interleaved.formats == 8 && interleaved.next == 16);
        expect(interleaved, "1:false", "2:false", "3:false", "4:false", "5:false", "6:false", "7:false", "8:true");
        check(drain.readyFrames() == 8 && drain.coalescedFrames() == 7);
        // Continuous metadata storm must still terminate at the bounded metadata cap (16).
        Fake storm = new Fake(-2, -3, -2, -3, -2, -3, -2, -3, -2, -3, -2, -3, -2, -3, -2, -3, -2, 1);
        check(!drain.drain(storm) && storm.next == 16 && storm.formats == 8);
        System.out.println("Decoded output: monotonic confirmed Surface submission, 8-data-poll + 16-metadata cap, Stop and failures passed");
    }
}
