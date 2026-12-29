package com.vrfusion.tracker;

/**
 * F6 preparation: pure, single-flight collector for one explicitly requested,
 * idle synthetic SDR probe. The caller owns hardware/worker lifecycle; this
 * class never launches a probe, alters a session, saves a cache, or enables audio.
 * Every accepted scope and callback must use one monotonic clock source. The
 * caller must report each observed scope change, including A->B->A, promptly.
 * A cancelled worker retains its reservation until actual worker termination.
 */
final class CodecDoctorRun {
    static final int MAX_FRAMES = 600;
    static final int MAX_READBACK_SAMPLES = 64;
    static final int MAX_SAMPLE_TOLERANCE = 20;
    static final long MAX_STAGE_MS = 5_000L;
    static final long MAX_RUN_MS = 12_000L;
    static final long MIN_SURFACE_NS = 2_000_000_000L;
    static final int MIN_RATE_PERMILLE = 950;
    static final long NS_PER_MS = 1_000_000L;

    /** Canonical synthetic fixture labels for this coordinator only; do not infer
     * SDR from substring checks or arbitrary legacy cache keys. The adapter must
     * independently verify the actual fixture and decoder format before selection. */
    enum Fixture {
        H264_SDR_8BIT("h264-sdr-8bit"),
        HEVC_SDR_8BIT("hevc-sdr-8bit");
        final String cacheProfile;
        static final String CACHE_COLOR_FORMAT = "yuv420-8bit";
        Fixture(String cacheProfile) { this.cacheProfile = cacheProfile; }
        boolean matches(CodecDoctorCache.CacheKey key) {
            return key != null && cacheProfile.equals(key.profile)
                    && CACHE_COLOR_FORMAT.equals(key.colorFormat);
        }
    }

    static final class Scope {
        final Object owner, surface;
        final long epoch;
        final Fixture fixture;
        final CodecDoctorCache.CacheKey key;
        /** owner/surface are opaque generation tokens, never actual Activity/Surface handles.
         * The adapter must independently verify a supported 8-bit SDR fixture before opting in. */
        Scope(Object owner, Object surface, long epoch, Fixture fixture,
              CodecDoctorCache.CacheKey key) {
            this.owner = owner; this.surface = surface; this.epoch = epoch;
            this.fixture = fixture; this.key = key;
        }
        private boolean valid() {
            if (owner == null || surface == null || epoch < 0 || fixture == null || !fixture.matches(key)) return false;
            return key.width <= 4096 && key.height <= 4096
                    && (long) key.width * key.height <= 3840L * 2160L
                    && (key.targetHz == 60 || key.targetHz == 90 || key.targetHz == 120);
        }
        private boolean same(Scope other) {
            return other != null && owner == other.owner && surface == other.surface
                    && epoch == other.epoch && fixture == other.fixture && key.equals(other.key);
        }
    }

    static final class Ticket { private Ticket() {} }
    enum Kind { IMAGE_READER, SURFACE_VIEW }
    static final class Stage {
        final Kind kind;
        private Stage(Kind kind) { this.kind = kind; }
    }
    static final class Start {
        final Ticket ticket;
        final CodecDoctorCache.SkipReason reason;
        private Start(Ticket ticket, CodecDoctorCache.SkipReason reason) {
            this.ticket = ticket; this.reason = reason;
        }
    }

    /** Deliberately not a cache Record; no advertised or recovery PASS is manufactured. */
    static final class Result {
        final CodecDoctorCache.Evidence imageReader, surfaceView;
        final int readbackFrames, attemptedFrames, uniqueSubmittedFrames, droppedFrames;
        private final Scope scope;
        private Result(Scope scope, CodecDoctorCache.Evidence imageReader, CodecDoctorCache.Evidence surfaceView,
                       int readbackFrames, int attemptedFrames, int uniqueSubmittedFrames, int droppedFrames) {
            this.scope = scope; this.imageReader = imageReader; this.surfaceView = surfaceView;
            this.readbackFrames = readbackFrames; this.attemptedFrames = attemptedFrames;
            this.uniqueSubmittedFrames = uniqueSubmittedFrames; this.droppedFrames = droppedFrames;
        }
        /** Snapshot only: callers must also invalidate on observed lifecycle changes. */
        boolean matchesScope(Scope current) { return scope.same(current); }
    }

    private Ticket ticket;
    private Scope scope;
    private Stage stage;
    private long runStart, stageStart, lastNow = -1L, surfaceStartNs;
    private boolean cancelled, malformed, matchedFormat, matchedRange, matchedMetadata, matchedPixels;
    private int frameLimit, imageCount, attempts, submissions, drops;
    // 0=unseen; ImageReader: 1=readback seen; SurfaceView: 1=attempt, 2=submitted, 3=dropped.
    private byte[] frameStates;
    private CodecDoctorCache.Evidence image, surface;

    synchronized Start begin(Scope requested, long nowMs, boolean explicitUserRequest,
                             boolean sessionIdle, boolean hardwareDecoder, boolean profileSupported) {
        CodecDoctorCache.SkipReason skip = CodecDoctorProbePolicy.checkPreflight(
                explicitUserRequest, sessionIdle, hardwareDecoder, profileSupported);
        if (skip != CodecDoctorCache.SkipReason.NONE) return new Start(null, skip);
        if (ticket != null) return new Start(null, CodecDoctorCache.SkipReason.BUSY_SESSION);
        if (requested == null || !requested.valid() || nowMs < 0 || nowMs < lastNow)
            return new Start(null, CodecDoctorCache.SkipReason.ERROR);
        scope = requested;
        ticket = new Ticket();
        runStart = lastNow = nowMs;
        return new Start(ticket, CodecDoctorCache.SkipReason.NONE);
    }

    /** Call on observed focus/owner/surface/epoch/key/session change, not from stale workers. */
    synchronized boolean observeScope(Scope current, long nowMs, boolean sessionIdle) {
        if (ticket == null || cancelled) return false;
        if (nowMs < lastNow) { retire(); return false; }
        // Keep the monotonic high-water even on a scope invalidation or expiry.
        lastNow = nowMs;
        if (!sessionIdle || !scope.same(current)
                || !CodecDoctorProbePolicy.isIntervalValid(runStart, nowMs, MAX_RUN_MS)
                || (stage != null && !CodecDoctorProbePolicy.isIntervalValid(stageStart, nowMs, MAX_STAGE_MS))) {
            retire();
            return false;
        }
        return true;
    }

    synchronized boolean cancel(Ticket t) {
        if (t == null || ticket != t) return false;
        retire();
        return true;
    }

    synchronized Stage startImage(Ticket t, Scope current, long nowMs,
                                  boolean sessionIdle, int expectedFrames) {
        if (!canStart(t, current, nowMs, sessionIdle, expectedFrames) || image != null || surface != null)
            return null;
        return start(Kind.IMAGE_READER, nowMs, expectedFrames);
    }

    synchronized Stage startSurface(Ticket t, Scope current, long nowMs, long nowNs,
                                    boolean sessionIdle, int frameCap) {
        if (!canStart(t, current, nowMs, sessionIdle, frameCap) || image == null || surface != null)
            return null;
        if (nowNs < 0) { retire(); return null; }
        surfaceStartNs = nowNs;
        return start(Kind.SURFACE_VIEW, nowMs, frameCap);
    }

    private boolean canStart(Ticket t, Scope current, long nowMs, boolean idle, int count) {
        if (t == null || t != ticket || !observeScope(current, nowMs, idle) || stage != null)
            return false;
        if (count < 1 || count > MAX_FRAMES) { retire(); return false; }
        return true;
    }

    private Stage start(Kind kind, long nowMs, int count) {
        stage = new Stage(kind);
        stageStart = nowMs;
        frameLimit = count;
        frameStates = new byte[count];
        malformed = false;
        matchedFormat = matchedRange = matchedMetadata = matchedPixels = true;
        return stage;
    }

    private boolean accepts(Stage s, Kind expected, Scope current, long nowMs, boolean idle) {
        // Old stage callbacks cannot mutate the current run or clock baseline.
        return s != null && stage == s && s.kind == expected && observeScope(current, nowMs, idle);
    }

    /**
     * Consume one bounded synthetic fixture's 8-bit readback samples immediately.
     * The caller supplies the known reference for this fixture frame (not the
     * observed pixels as the reference). A missing or mismatched readback can
     * never PASS. No sample arrays are retained and no complete frame is needed.
     */
    synchronized boolean imageReadback(Stage s, Scope current, long nowMs, boolean idle,
            int frameId, byte[] reference, byte[] actual, int tolerance,
            boolean formatMatched, boolean rangeMatched, boolean metadataMatched) {
        if (!accepts(s, Kind.IMAGE_READER, current, nowMs, idle)) return false;
        if (!idValid(frameId) || frameStates[frameId] != 0) { malformed = true; return false; }
        frameStates[frameId] = 1;
        imageCount++;
        matchedFormat &= formatMatched;
        matchedRange &= rangeMatched;
        matchedMetadata &= metadataMatched;
        boolean pixels = matchesReadback(reference, actual, tolerance);
        matchedPixels &= pixels;
        return pixels && formatMatched && rangeMatched && metadataMatched;
    }

    private static boolean matchesReadback(byte[] reference, byte[] actual, int tolerance) {
        if (reference == null || actual == null || reference.length == 0
                || reference.length > MAX_READBACK_SAMPLES || actual.length != reference.length
                || tolerance < 0 || tolerance > MAX_SAMPLE_TOLERANCE) return false;
        for (int i = 0; i < reference.length; ++i)
            if (Math.abs((reference[i] & 255) - (actual[i] & 255)) > tolerance) return false;
        return true;
    }

    synchronized boolean finishImage(Stage s, Scope current, long nowMs, boolean idle, boolean codecError) {
        if (!accepts(s, Kind.IMAGE_READER, current, nowMs, idle)) return false;
        image = CodecDoctorProbePolicy.classifyImageReader(stageStart, nowMs, MAX_STAGE_MS, imageCount,
                matchedFormat && matchedPixels && imageCount == frameLimit,
                matchedRange, matchedMetadata, codecError || malformed);
        clearStage();
        return true;
    }

    private boolean idValid(int id) { return id >= 0 && id < frameLimit; }

    synchronized boolean surfaceAttempt(Stage s, Scope current, long nowMs, boolean idle, int frameId) {
        if (!accepts(s, Kind.SURFACE_VIEW, current, nowMs, idle)) return false;
        if (!idValid(frameId) || frameStates[frameId] != 0) { malformed = true; return false; }
        frameStates[frameId] = 1;
        attempts++;
        return true;
    }

    synchronized boolean surfaceOutcome(Stage s, Scope current, long nowMs, boolean idle,
                                        int frameId, boolean submitted) {
        if (!accepts(s, Kind.SURFACE_VIEW, current, nowMs, idle)) return false;
        if (!idValid(frameId) || frameStates[frameId] != 1) { malformed = true; return false; }
        frameStates[frameId] = submitted ? (byte) 2 : (byte) 3;
        if (submitted) submissions++; else drops++;
        return true;
    }

    synchronized boolean finishSurface(Stage s, Scope current, long nowMs, long nowNs,
                                       boolean idle, boolean codecError) {
        if (!accepts(s, Kind.SURFACE_VIEW, current, nowMs, idle)) return false;
        if (nowNs < surfaceStartNs) { retire(); return false; }
        long elapsedNs = nowNs - surfaceStartNs;
        // The accepted stage interval is at most 5s, so this product cannot
        // overflow. Two samples of the same monotonic clock may differ by at
        // most 1ms through millisecond quantization. Reject both directions:
        // a shortened ns window would inflate throughput despite valid counts.
        long elapsedFromMsNs = (nowMs - stageStart) * NS_PER_MS;
        boolean inconsistentClock = Math.abs(elapsedNs - elapsedFromMsNs) > NS_PER_MS;
        // Within tolerance, use the larger duration for rate (never inflate
        // throughput), but do not promote a shorter-than-minimum ns window.
        long conservativeNs = elapsedNs < MIN_SURFACE_NS
                ? elapsedNs : Math.max(elapsedNs, elapsedFromMsNs);
        surface = CodecDoctorProbePolicy.classifySurfaceView(stageStart, nowMs, MAX_STAGE_MS,
                MIN_SURFACE_NS, conservativeNs, scope.key.targetHz,
                attempts, submissions, drops, MIN_RATE_PERMILLE, codecError || malformed || inconsistentClock);
        clearStage();
        return true;
    }

    /**
     * Call ONLY after the real worker has ended and released its decoder/surface.
     * A stale ticket never releases another worker's reservation. Partial,
     * cancelled, or scope-invalid runs return no result and cannot be cached.
     */
    synchronized Result workerFinished(Ticket t, Scope current, long nowMs, boolean idle) {
        if (t == null || t != ticket) return null;
        Result result = observeScope(current, nowMs, idle) && stage == null && image != null && surface != null
                ? new Result(scope, image, surface, imageCount, attempts, submissions, drops) : null;
        if (nowMs >= lastNow) lastNow = nowMs;
        reset();
        return result;
    }

    private void clearStage() { stage = null; frameStates = null; frameLimit = 0; }
    private void retire() { cancelled = true; clearStage(); image = surface = null; }
    private void reset() {
        retire();
        ticket = null; scope = null; cancelled = false;
        imageCount = attempts = submissions = drops = 0;
    }
}
