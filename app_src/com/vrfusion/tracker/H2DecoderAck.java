package com.vrfusion.tracker;

/**
 * Offline H2 acceptance model. Serialized calls for one attempt only.
 * No transport, authentication or MediaCodec side effects. A new connection,
 * surface, route or epoch needs a new attempt and verified binding.
 */
final class H2DecoderAck {
    enum Phase { OFF, ARMED, OFFERED, CONFIGURED, VISIBLE, RETIRED }
    enum Event { OFFER, CONFIGURED, AU, VISIBLE, REVOKE, CHECK }

    static final class Scope {
        final long attempt, revision, generation, epoch;
        final int codec, width, height, fpsMilli;

        Scope(long attempt, long revision, long generation, long epoch,
              int codec, int width, int height, int fpsMilli) {
            this.attempt = attempt;
            this.revision = revision;
            this.generation = generation;
            this.epoch = epoch;
            this.codec = codec;
            this.width = width;
            this.height = height;
            this.fpsMilli = fpsMilli;
        }

        boolean valid() {
            // Preserve all 64 producer generation bits. Codecs 1/2 are SDR8 AVC/HEVC.
            return attempt > 0 && revision > 0 && generation != 0 && epoch > 0 &&
                    (codec == 1 || codec == 2) && height >= 540 && height < 1080 &&
                    height % 2 == 0 && width == 2 * height && fpsMilli >= 1000 && fpsMilli <= 120000;
        }

        boolean matches(Scope s) {
            return attempt == s.attempt && revision == s.revision && generation == s.generation &&
                    epoch == s.epoch && codec == s.codec && width == s.width &&
                    height == s.height && fpsMilli == s.fpsMilli;
        }
    }

    // External verified owner, never reconstructed from a message. The owner
    // permanently invalidates retired lifetimes even on same-address reconnect.
    // Decoder zero denotes the stage before a decoder instance is bound.
    interface VerifiedBinding {
        boolean current(Scope scope, long decoder);
    }

    static final class Output {
        final int width, height, cropMask, left, top, right, bottom;

        Output(int width, int height, int cropMask, int left, int top, int right, int bottom) {
            this.width = width;
            this.height = height;
            this.cropMask = cropMask;
            this.left = left;
            this.top = top;
            this.right = right;
            this.bottom = bottom;
        }

        boolean matches(Scope s) {
            if (cropMask == 0) {
                return left == 0 && top == 0 && right == 0 && bottom == 0 &&
                        width == s.width && height == s.height;
            }
            // Partial crop metadata cannot establish visible dimensions.
            return cropMask == 15 && left >= 0 && top >= 0 && right >= left && bottom >= top &&
                    right < width && bottom < height && right - left + 1 == s.width &&
                    bottom - top + 1 == s.height;
        }
    }

    // Model budgets only, not hardware measurements.
    private static final long LEASE_MS = 1000, STARTUP_LIMIT = 8;
    private Phase phase = Phase.OFF;
    private Scope intent;
    private VerifiedBinding owner;
    private long since, last, decoder, sent, observed, renewalFloor;
    private long pending; // One presentation, zero when consumed or superseded.

    Phase state() { return phase; } // diagnostic only

    private boolean retire() {
        phase = Phase.RETIRED;
        return false;
    }

    private boolean enter(Phase next, long now) {
        phase = next;
        since = now;
        return true;
    }

    private static boolean current(VerifiedBinding binding, Scope scope, long decoder) {
        try {
            return binding.current(scope, decoder);
        } catch (RuntimeException unavailable) {
            return false;
        }
    }

    boolean arm(Scope selection, VerifiedBinding binding, long now) {
        if (phase != Phase.OFF || binding == null || selection == null || now < 0 ||
                !selection.valid() || !current(binding, selection, 0)) return false;
        intent = selection;
        owner = binding;
        last = now;
        return enter(Phase.ARMED, now);
    }

    // Local monotonic milliseconds only. AU is local admission before send,
    // numbered from one independently of producer skips. VISIBLE requires an
    // actual decoded buffer matched to the admitted ordinal. Call CHECK once
    // at presentation with that buffer's ordinal. REVOKE never grants access.
    boolean accept(Event event, VerifiedBinding binding, Scope scope, long now,
                   long instance, long ordinal, boolean idrWithHeaders, Output output) {
        if (phase == Phase.OFF || phase == Phase.RETIRED) return false;
        if (now < last || now - since >= LEASE_MS || !current(owner, intent, decoder)) return retire();
        last = now;
        if (binding != owner || scope == null || scope.attempt != intent.attempt) return false;
        if (!intent.matches(scope) || event == Event.REVOKE) return retire();
        if (event == Event.OFFER) {
            if (phase != Phase.ARMED || instance != 0) return false;
            return enter(Phase.OFFERED, now);
        }
        if (event == Event.CONFIGURED && phase == Phase.OFFERED) {
            if (instance <= 0 || !current(owner, intent, instance)) return retire();
            decoder = instance;
            return enter(Phase.CONFIGURED, now);
        }
        if (phase != Phase.CONFIGURED && phase != Phase.VISIBLE) return false;
        if (instance != decoder) return retire();
        if (event == Event.AU) {
            if (ordinal <= sent || ordinal - 1 != sent || (sent == 0 && !idrWithHeaders) ||
                    (phase == Phase.CONFIGURED && sent >= STARTUP_LIMIT)) return false;
            sent = ordinal;
            return true;
        }
        if (event == Event.VISIBLE) {
            if (ordinal <= observed || ordinal > sent) return false;
            if (output == null || !output.matches(intent)) return retire();
            observed = ordinal;
            // A newer output supersedes the old one. Delayed output already
            // in flight at the last ACK earns neither a lease nor a grant.
            pending = 0;
            if (ordinal <= renewalFloor) return false;
            renewalFloor = sent;
            pending = ordinal;
            return enter(Phase.VISIBLE, now);
        }
        if (event != Event.CHECK || phase != Phase.VISIBLE || ordinal <= 0 || ordinal != pending)
            return false;
        pending = 0;
        return true;
    }
}
