package com.vrfusion.tracker;

/** Playback-thread-only fade-in for already authorized local stereo PCM16.
 * No sample generation, network output, microphone handling, or fade-out tail.
 * A packet is prepared once and retried unchanged; progress follows only the
 * complete frames accepted by the real sink. Abandoned packets reset to silence.
 * A surviving local queue sequence gap restarts the ramp; it is not native underrun proof.
 */
final class PlaybackFadeIn {
    static final int FRAMES=144, FRAME_BYTES=4; // 3 ms at 48 kHz
    static final long CONTROL_MAX_AGE_MS=2500;
    // Elapsed-realtime milliseconds are nonnegative and never cross clocks.
    static boolean controlFresh(long last,long now){
        return last>=0&&now>=last&&now-last<CONTROL_MAX_AGE_MS;
    }
    static long controlRemaining(long last,long now){
        return controlFresh(last,now)?CONTROL_MAX_AGE_MS-(now-last):0L;
    }
    private int progress, pendingBytes, acceptedBytes;
    private int expectedSequence,pendingSequence;
    private boolean haveExpectedSequence,pendingSequenced;

    void reset(){
        progress=pendingBytes=acceptedBytes=0;
        expectedSequence=pendingSequence=0;haveExpectedSequence=pendingSequenced=false;
    }

    private void checkPrepare(byte[] pcm){
        if(pendingBytes!=0)throw new IllegalStateException("playback packet already prepared");
        if(pcm==null||pcm.length==0||pcm.length%FRAME_BYTES!=0)
            throw new IllegalArgumentException("unaligned playback PCM");
    }
    void prepare(byte[] pcm){
        checkPrepare(pcm);haveExpectedSequence=pendingSequenced=false;
        prepareChecked(pcm);
    }
    /** The receiver has already validated exact modulo-32 wire order; only
     * the bounded local playback queue can omit an otherwise valid packet. */
    void preparePacket(int sequence,byte[] pcm){
        checkPrepare(pcm);
        if(haveExpectedSequence&&sequence!=expectedSequence)reset();
        pendingSequence=sequence;pendingSequenced=true;
        prepareChecked(pcm);
    }
    private void prepareChecked(byte[] pcm){
        pendingBytes=pcm.length;
        acceptedBytes=0;
        final int count=Math.min(FRAMES-progress,pcm.length/FRAME_BYTES);
        for(int i=0;i<count;i++){
            final double gain=.5*(1.-Math.cos(Math.PI*(progress+i)/FRAMES));
            scale(pcm,i*FRAME_BYTES,gain);
            scale(pcm,i*FRAME_BYTES+2,gain);
        }
    }

    /** False means the sink returned an impossible or non-frame-aligned count.
     * Caller abandons the endpoint: never continue a split stereo frame.
     */
    boolean accept(int bytes){
        if(pendingBytes==0||bytes<0||bytes>pendingBytes-acceptedBytes||bytes%FRAME_BYTES!=0){
            reset();return false;
        }
        acceptedBytes+=bytes;
        progress=Math.min(FRAMES,progress+bytes/FRAME_BYTES);
        return true;
    }

    /** Advance only proven written frames. A timed-out/muted/revoked packet
     * has an unknown discontinuity, so do not retain its fade state.
     */
    boolean finish(){
        if(pendingBytes==0||acceptedBytes!=pendingBytes){reset();return false;}
        if(pendingSequenced){
            // Java int addition deliberately wraps the 32-bit wire sequence.
            expectedSequence=pendingSequence+1;haveExpectedSequence=true;
        }else haveExpectedSequence=false;
        pendingSequenced=false;pendingBytes=acceptedBytes=0;return true;
    }

    int progressFrames(){return progress;}

    private static void scale(byte[] pcm,int at,double gain){
        final short s=(short)((pcm[at]&255)|((pcm[at+1]&255)<<8));
        final int n=s>=0?(int)Math.round(s*gain):-(int)Math.round(-s*gain);
        pcm[at]=(byte)n;pcm[at+1]=(byte)(n>>8);
    }
}
