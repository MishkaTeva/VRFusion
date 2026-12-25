package com.vrfusion.tracker;

/** In-memory ownership of the Android tracking service. Tokens are opaque,
 * never persisted or advertised. Manual tracking is not a PC stream lease. */
final class PcTrackingLease {
    static final long TTL_MS = 15_000L;
    enum Claim { OWNED, MANUAL, CONFLICT, INVALID }
    enum Status { OWNED, MANUAL, STALE, EXPIRED, STOPPED }
    /** Independent audio offer. A borrowed manual tracker never inherits PC audio lifetime. */
    static final class AudioLease {
        private String token;
        private long deadline;
        AudioLease(String token,long now) {
            if (!validToken(token)) throw new IllegalArgumentException("audio token");
            this.token=token;deadline=now+TTL_MS;
        }
        synchronized boolean live(long now) { return token!=null && now<deadline; }
        synchronized boolean matches(String requested,long now) { return live(now) && token.equals(requested); }
        synchronized boolean renew(String requested,long now) {
            if (!matches(requested,now)) return false;
            deadline=now+TTL_MS;
            return true;
        }
        synchronized boolean expire(long now) {
            if (token==null || now<deadline) return false;
            close();return true;
        }
        synchronized void close() { token=null;deadline=0; }
    }

    private String owner;
    private boolean manual;
    private long deadline;

    static boolean validToken(String token) {
        return token != null && token.matches("[0-9a-f]{32}");
    }

    /** Explicit Activity start owns the tracker independently of PC streaming. */
    synchronized void manualStart() {
        owner = null;
        deadline = 0;
        manual = true;
    }

    /** ADB explicitly started the same selected destination. A manual tracker
     * is only borrowed, never converted into a PC-owned tracker. */
    synchronized Claim claim(String token, boolean sameDestination, long now) {
        if (!validToken(token)) return Claim.INVALID;
        if ((manual || owner != null) && !sameDestination) return Claim.CONFLICT;
        if (manual) return Claim.MANUAL;
        // A delayed ADB start from an old launcher must never steal a
        // still-owned service. Stop/expiry releases ownership explicitly.
        if (owner != null && (!owner.equals(token) || now >= deadline)) return Claim.CONFLICT;
        owner = token;
        deadline = now + TTL_MS;
        return Claim.OWNED;
    }

    synchronized boolean isPcOwned() { return owner != null; }

    synchronized Status renew(String token, long now) {
        if (manual) return Status.MANUAL;
        if (!validToken(token) || !token.equals(owner)) return Status.STALE;
        if (now >= deadline) return Status.EXPIRED;
        deadline = now + TTL_MS;
        return Status.OWNED;
    }

    /** Called only by the service main looper before releasing resources. */
    synchronized Status release(String token) {
        if (manual) return Status.MANUAL;
        if (!validToken(token) || !token.equals(owner)) return Status.STALE;
        clear();
        return Status.STOPPED;
    }

    /** Atomic with renew: a fresh heartbeat cannot be stopped by a stale timer. */
    synchronized boolean expire(long now) {
        if (owner == null || now < deadline) return false;
        clear();
        return true;
    }

    synchronized void clear() {
        owner = null;
        manual = false;
        deadline = 0;
    }
}
