package com.vrfusion.tracker;

import java.util.Locale;

/** In-memory ownership of the Android tracking service. Tokens are opaque,
 * never persisted or advertised. Manual tracking is not a PC stream lease. */
final class PcTrackingLease {
    static final long TTL_MS = 15_000L;
    enum Claim { OWNED, MANUAL, CONFLICT, INVALID }
    enum Status { OWNED, MANUAL, STALE, EXPIRED, STOPPED }
    /** Independent audio offer. A borrowed manual tracker never inherits PC audio lifetime. */
    static final class AudioLease {
        private String token;
        private long deadline,createdAt,lastGrantedAt;
        private boolean connectionClaimed;
        AudioLease(String token,long now) {
            if (!validToken(token)||!canGrantAt(now)) throw new IllegalArgumentException("invalid audio offer");
            this.token=token;createdAt=lastGrantedAt=now;deadline=now+TTL_MS;
        }
        // A playback/status thread may have sampled its clock just before a
        // current renewal; that observation is not permission to re-grant.
        synchronized boolean live(long now) { return token!=null && now>=createdAt && now<deadline; }
        synchronized boolean matches(String requested,long now) { return live(now) && token.equals(requested); }
        /** One authenticated peer per explicit offer; renewal preserves its
         * lifetime but can never authorize a second connection. */
        synchronized boolean claimConnection(String requested,long now) {
            if(connectionClaimed||now<lastGrantedAt||!matches(requested,now))return false;
            connectionClaimed=true;return true;
        }
        synchronized boolean renew(String requested,long now) {
            if (!canGrantAt(now)||now<lastGrantedAt||!matches(requested,now)) return false;
            lastGrantedAt=now;deadline=now+TTL_MS;
            return true;
        }
        synchronized boolean expire(long now) {
            if (token==null || now<deadline) return false;
            close();return true;
        }
        synchronized void close() { token=null;deadline=createdAt=lastGrantedAt=0; }
    }

    /** Main-looper order for accepted tracking requests, independent of other service actions. */
    static final class StartOrder {
        static final long RESOLUTION_TIMEOUT_MS=10_000L;
        private int latestStartId;
        private long generation;
        private long resolvingSince=-1L;
        private String pendingTarget;

        void observe(int startId) { latestStartId = startId; }
        int latestStartId() { return latestStartId; }
        boolean pending() { return pendingTarget != null; }
        enum RejectedAction { RETIRE_IDLE, KEEP_MANUAL, KEEP_PC }
        // Rejected actions advance the Android startId only. They never
        // replace an accepted pending resolver generation or its owner.
        RejectedAction rejectedAction(boolean running,boolean pcOwned) {
            if(pcOwned)return RejectedAction.KEEP_PC;
            return running||pending()?RejectedAction.KEEP_MANUAL:RejectedAction.RETIRE_IDLE;
        }
        long begin(String target) { pendingTarget = normalizeTarget(target); resolvingSince=-1L; return ++generation; }
        // The resolver's deadline does not follow a same-target PC renewal.
        // A newly accepted intent gets its own generation and receipt.
        boolean armResolution(long ticket,long now) {
            if(!pending()||ticket!=generation||now<0||resolvingSince>=0)return false;
            resolvingSince=now;return true;
        }
        boolean resolutionCurrent(long ticket,long now) {
            return pending()&&ticket==generation&&resolvingSince>=0&&now>=resolvingSince
                    &&now-resolvingSince<RESOLUTION_TIMEOUT_MS;
        }
        boolean matchesPendingTarget(String target) {
            return pendingTarget != null && pendingTarget.equals(normalizeTarget(target));
        }
        boolean canBorrowManual(boolean knownRunningDestination) {
            return knownRunningDestination && !pending();
        }
        boolean finish(long ticket) {
            if (!pending() || ticket != generation) return false;
            pendingTarget = null; resolvingSince=-1L;
            return true;
        }
        void cancel() { pendingTarget = null; resolvingSince=-1L; generation++; }

        static boolean sameTarget(String a,String b) {
            return a!=null&&b!=null&&normalizeTarget(a).equals(normalizeTarget(b));
        }
        private static String normalizeTarget(String raw) {
            String s = raw == null ? "" : raw.trim();
            if (s.length() >= 2 && s.charAt(0) == '[' && s.charAt(s.length() - 1) == ']' && s.indexOf(':') >= 0)
                s = s.substring(1, s.length() - 1);
            // DNS names and IPv6 hex are case-insensitive, but scope/interface IDs are not.
            int scope = s.indexOf('%');
            if (scope >= 0 && s.indexOf(':') >= 0)
                return s.substring(0, scope).toLowerCase(Locale.ROOT) + s.substring(scope);
            return s.toLowerCase(Locale.ROOT);
        }
    }

    private String owner;
    private boolean manual;
    private long deadline;
    private long lastGrantedAt;

    static boolean validToken(String token) {
        if(token==null||token.length()!=32)return false;
        for(int i=0;i<32;i++){
            char c=token.charAt(i);
            if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return false;
        }
        return true;
    }

    enum AudioOffer { REUSE, CONFLICT, REPLACE }
    static AudioOffer audioOffer(boolean sameLiveOffer,boolean otherLiveOffer) {
        if(sameLiveOffer)return AudioOffer.REUSE;
        return otherLiveOffer?AudioOffer.CONFLICT:AudioOffer.REPLACE;
    }
    /** OWNED is independent sensor ownership; MANUAL needs exact audio offer proof. */
    static String renewReply(Status tracking,boolean hasAudio,boolean renewedAudio,boolean sameAudioToken) {
        if(tracking!=Status.MANUAL)return tracking.name();
        if(renewedAudio)return Status.MANUAL.name();
        if(!hasAudio)return "PENDING"; // initial explicit PC_START can still be queued on the looper
        return sameAudioToken?Status.EXPIRED.name():Status.STALE.name();
    }

    /** Explicit Activity start owns the tracker independently of PC streaming. */
    synchronized void manualStart() {
        owner = null;
        deadline = 0;
        lastGrantedAt = 0;
        manual = true;
    }

    /** ADB explicitly started the same selected destination. A manual tracker
     * is only borrowed, never converted into a PC-owned tracker. */
    synchronized Claim claim(String token, boolean sameDestination, long now) {
        if (!validToken(token) || !canGrantAt(now)) return Claim.INVALID;
        if ((manual || owner != null) && !sameDestination) return Claim.CONFLICT;
        if (manual) return Claim.MANUAL;
        // A delayed ADB start from an old launcher must never steal a
        // still-owned service. Stop/expiry releases ownership explicitly.
        if (owner != null && (!owner.equals(token) || now < lastGrantedAt || now >= deadline)) return Claim.CONFLICT;
        owner = token;
        lastGrantedAt = now;
        deadline = now + TTL_MS;
        return Claim.OWNED;
    }

    synchronized boolean isPcOwned() { return owner != null; }

    private static boolean canGrantAt(long now){return now>=0&&now<=Long.MAX_VALUE-TTL_MS;}

    /** Non-renewing check for asynchronous start or read-only video barrier.
     * A stale/regressing clock sample cannot grant authority or extend TTL. */
    synchronized boolean liveOwner(String token, long now) {
        return owner != null && owner.equals(token) && now>=lastGrantedAt && now < deadline;
    }

    synchronized Status renew(String token, long now) {
        if (manual) return Status.MANUAL;
        if (!validToken(token) || !token.equals(owner)) return Status.STALE;
        if (!canGrantAt(now) || now < lastGrantedAt || now >= deadline) return Status.EXPIRED;
        lastGrantedAt = now;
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
        lastGrantedAt = 0;
    }
}
