package com.vrfusion.tracker;

/** Local, advertised metadata only. No decoder, display, sensor or session operations. */
final class LocalCodecAdvertisement {
    static final long MAX_AGE_MS = 5000L;
    enum Support { UNKNOWN, NO, YES }

    static Support codecSupport(CodecStatusTelemetry.Support value) {
        return value == CodecStatusTelemetry.Support.YES ? Support.YES
                : value == CodecStatusTelemetry.Support.NO ? Support.NO : Support.UNKNOWN;
    }
    static Support hdrSupport(HdrStatusTelemetry.Support value) {
        return value == HdrStatusTelemetry.Support.YES ? Support.YES
                : value == HdrStatusTelemetry.Support.NO ? Support.NO : Support.UNKNOWN;
    }
    private static Support known(Support value) {
        return value == null ? Support.UNKNOWN : value;
    }

    /** A rate is a vendor metadata upper bound for this size, not measured FPS. */
    static final class Rate {
        static final Rate UNKNOWN = new Rate(Support.UNKNOWN, Double.NaN);
        final Support support;
        final Double maximumFps;
        Rate(Support support, double rate) {
            this.support = known(support);
            maximumFps = this.support == Support.YES && Double.isFinite(rate) && rate > 0
                    ? rate : null;
        }
        static Rate fromSurvey(CodecStatusTelemetry.Survey survey) {
            return survey == null ? UNKNOWN : new Rate(codecSupport(survey.support()), survey.maximum());
        }
    }

    /** Android's public HDR type codes 1..4 only; future types are never emitted raw.
     * Invalid entries cannot establish a negative for any unreported type.
     * A genuinely empty array is known absence, unlike null or invalid placeholders. */
    static final class DisplayTypes {
        final Support dolbyVision, hdr10, hlg, hdr10Plus, other;
        private DisplayTypes(Support dolbyVision, Support hdr10, Support hlg,
                Support hdr10Plus, Support other) {
            this.dolbyVision = dolbyVision;
            this.hdr10 = hdr10;
            this.hlg = hlg;
            this.hdr10Plus = hdr10Plus;
            this.other = other;
        }
        static DisplayTypes fromReported(int[] types) {
            int mask = 0;
            boolean uncertain = types == null;
            boolean other = false;
            if (types != null) {
                for (int type : types) {
                    if (type <= 0) uncertain = true;
                    else if (type <= 4) mask |= 1 << (type - 1);
                    else other = true;
                }
            }
            Support absent = uncertain ? Support.UNKNOWN : Support.NO;
            return new DisplayTypes((mask & 1) != 0 ? Support.YES : absent,
                    (mask & 2) != 0 ? Support.YES : absent,
                    (mask & 4) != 0 ? Support.YES : absent,
                    (mask & 8) != 0 ? Support.YES : absent,
                    other ? Support.YES : absent);
        }
    }

    /** Fixed independent rows. No arbitrary strings, identifiers or raw arrays retained. */
    static final class Report {
        final Rate h264Stream, h264Uhd, hevcStream, hevcUhd, p81, h264Preview, hevcPreview;
        final Support main10, hdr10Plus;
        final DisplayTypes display;
        Report(Rate h264Stream, Rate h264Uhd, Rate hevcStream, Rate hevcUhd,
                Support main10, Support hdr10Plus, Rate p81, DisplayTypes display) {
            this(h264Stream,h264Uhd,hevcStream,hevcUhd,main10,hdr10Plus,p81,display,null,null);
        }
        Report(Rate h264Stream, Rate h264Uhd, Rate hevcStream, Rate hevcUhd,
                Support main10, Support hdr10Plus, Rate p81, DisplayTypes display,
                Rate h264Preview, Rate hevcPreview) {
            this.h264Preview = h264Preview == null ? Rate.UNKNOWN : h264Preview;
            this.hevcPreview = hevcPreview == null ? Rate.UNKNOWN : hevcPreview;
            this.h264Stream = h264Stream == null ? Rate.UNKNOWN : h264Stream;
            this.h264Uhd = h264Uhd == null ? Rate.UNKNOWN : h264Uhd;
            this.hevcStream = hevcStream == null ? Rate.UNKNOWN : hevcStream;
            this.hevcUhd = hevcUhd == null ? Rate.UNKNOWN : hevcUhd;
            this.main10 = known(main10);
            this.hdr10Plus = known(hdr10Plus);
            this.p81 = p81 == null ? Rate.UNKNOWN : p81;
            this.display = display == null ? DisplayTypes.fromReported(null) : display;
        }
        static Report unknown() { return new Report(null, null, null, null, null, null, null, null); }
    }

    /** The caller supplies an opaque owner (one visible dialog/request scope).
     * Cancellation invalidates publication but never releases the occupied worker slot.
     * Only the exact worker completion (or a failed thread launch with no worker)
     * releases it. No clock manipulation, timeout kill or retry. */
    static final class Flight {
        static final class Ticket {
            private final Object owner;
            private final long startedAt;
            private boolean revoked;
            private Ticket(Object owner, long startedAt) {
                this.owner = owner;
                this.startedAt = startedAt;
            }
        }
        private Ticket active;
        private long lastNow = -1L;

        private boolean observeNow(long now) {
            if (now < 0 || (lastNow >= 0 && now < lastNow)) {
                if (active != null) active.revoked = true;
                // Never lower the observed monotonic high-water mark.
                return false;
            }
            lastNow = now;
            return true;
        }

        synchronized boolean busy() { return active != null; }

        synchronized Ticket begin(Object owner, long now) {
            if (!observeNow(now) || active != null || owner == null) return null;
            active = new Ticket(owner, now);
            return active;
        }

        /** Reconcile every observed UI lifecycle/scope change, including expiry. */
        synchronized boolean current(Ticket ticket, Object owner, long now, boolean eligible) {
            if (ticket == null || ticket != active) return false;
            if (!observeNow(now) || !eligible || ticket.owner != owner
                    || now < ticket.startedAt || now - ticket.startedAt > MAX_AGE_MS) {
                ticket.revoked = true;
            }
            return !ticket.revoked;
        }

        synchronized void cancel(Ticket ticket) {
            if (ticket != null && ticket == active) ticket.revoked = true;
        }

        /** Called only after actual worker completion, on the UI handoff (or on
         * a failed launch/undeliverable completion with eligible=false). Both
         * completion and handoff must be within the original request window. */
        synchronized Report complete(Ticket ticket, Object owner, long workerFinishedAt,
                long handoffAt, boolean eligible, Report report) {
            if (ticket == null || ticket != active) return null;
            boolean valid = current(ticket, owner, handoffAt, eligible);
            active = null;
            if (!valid || report == null || workerFinishedAt < ticket.startedAt
                    || workerFinishedAt > handoffAt
                    || workerFinishedAt - ticket.startedAt > MAX_AGE_MS) return null;
            return report;
        }
    }

    private LocalCodecAdvertisement() {}
}
