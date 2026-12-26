package com.vrfusion.tracker;

public final class AudioCaptureTest {
    private static final class Resource {
        int stopped, released;
        boolean stopFails, releaseFails;
        Runnable onRelease = () -> {};
        void stop() {
            stopped++;
            if (stopFails) throw new IllegalStateException("stop");
        }
        void release() {
            released++;
            onRelease.run();
            if (releaseFails) throw new IllegalStateException("release");
        }
    }

    private static void equal(Object expected, Object actual) {
        if (!java.util.Objects.equals(expected, actual))
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    public static void main(String[] args) {
        int[] notifications = {0};
        AudioCapture<Resource> capture = new AudioCapture<>(Resource::stop, Resource::release,
                () -> notifications[0]++);
        Resource valid = new Resource();
        equal(valid, capture.start(() -> true, () -> valid, r -> true, r -> true));
        equal(0, valid.released); // ownership transferred; do not close early
        capture.close(valid);
        equal(1, valid.stopped);
        equal(1, valid.released);
        equal(false, capture.uncertain());

        Resource invalid = new Resource();
        equal(null, capture.start(() -> true, () -> invalid, r -> false, r -> true));
        equal(1, invalid.stopped);
        equal(1, invalid.released);
        Resource thrown = new Resource();
        equal(null, capture.start(() -> true, () -> thrown, r -> { throw new IllegalStateException("init"); }, r -> true));
        equal(1, thrown.stopped);
        equal(1, thrown.released);
        equal(null, capture.start(() -> true, () -> { throw new IllegalStateException("allocate"); }, r -> true, r -> true));
        equal(false, capture.uncertain());

        Resource stopFailure = new Resource();
        stopFailure.stopFails = true;
        equal(null, capture.start(() -> true, () -> stopFailure, r -> false, r -> true));
        equal(1, stopFailure.stopped);
        equal(1, stopFailure.released);
        equal(false, capture.uncertain()); // successful release is sufficient

        Resource partial = new Resource();
        partial.releaseFails = true;
        equal(null, capture.start(() -> true, () -> partial, r -> false, r -> true));
        equal(1, partial.stopped);
        equal(1, partial.released);
        equal(true, capture.uncertain());
        equal(1, notifications[0]);
        int[] allocations = {0};
        equal(null, capture.start(() -> true, () -> { allocations[0]++; return new Resource(); }, r -> true, r -> true));
        equal(0, allocations[0]); // no mono fallback or later session after uncertain release

        AudioCapture<Resource> activeCapture = new AudioCapture<>(Resource::stop, Resource::release,
                () -> notifications[0]++);
        Resource active = new Resource();
        active.releaseFails = true;
        equal(active, activeCapture.start(() -> true, () -> active, r -> true, r -> true));
        activeCapture.close(active);
        equal(true, activeCapture.uncertain());
        equal(1, active.released);
        equal(null, activeCapture.start(() -> true, () -> { allocations[0]++; return new Resource(); }, r -> true, r -> true));
        equal(0, allocations[0]);
        equal(2, notifications[0]);

        // Production capture-intent stamps prevent an off/on transition from
        // reviving a partial resource or a fallback from the previous opt-in.
        AudioCapture<Resource> guarded = new AudioCapture<>(Resource::stop, Resource::release,
                () -> { throw new AssertionError("unexpected uncertain release"); });
        AudioCapture.Intent intent = new AudioCapture.Intent();
        long disabled = intent.stamp();
        equal(null, guarded.start(() -> intent.current(disabled),
                () -> { allocations[0]++; return new Resource(); }, r -> true, r -> true));
        equal(0, allocations[0]);
        intent.setWanted(true);
        long creating = intent.stamp();
        intent.setWanted(true); // identical heartbeat keeps the same opt-in
        equal(true, intent.current(creating));
        Resource creatingResource = new Resource();
        int[] initialized = {0}, activated = {0};
        equal(null, guarded.start(() -> intent.current(creating),
                () -> { intent.setWanted(false); intent.setWanted(true); return creatingResource; },
                r -> { initialized[0]++; return true; }, r -> { activated[0]++; return true; }));
        equal(0, initialized[0]);
        equal(0, activated[0]);
        equal(1, creatingResource.released);
        equal(false, intent.current(creating));
        equal(true, intent.wanted());
        equal(null, guarded.start(() -> intent.current(creating),
                () -> { allocations[0]++; return new Resource(); }, r -> true, r -> true));
        equal(0, allocations[0]);

        long initializing = intent.stamp();
        Resource initializingResource = new Resource();
        equal(null, guarded.start(() -> intent.current(initializing), () -> initializingResource,
                r -> { intent.setWanted(false); return true; }, r -> { activated[0]++; return true; }));
        equal(0, activated[0]);
        equal(1, initializingResource.released);

        intent.setWanted(true);
        long starting = intent.stamp();
        Resource startingResource = new Resource();
        boolean[] liveLease = {true};
        equal(null, guarded.start(() -> intent.current(starting) && liveLease[0],
                () -> startingResource, r -> true, r -> { activated[0]++; liveLease[0] = false; return true; }));
        equal(1, activated[0]);
        equal(1, startingResource.released); // activation returned after lease expired
        equal(null, guarded.start(() -> intent.current(starting) && liveLease[0],
                () -> { allocations[0]++; return new Resource(); }, r -> true, r -> true));
        equal(0, allocations[0]);

        Resource rejectedStereo = new Resource();
        rejectedStereo.onRelease = () -> intent.setWanted(false);
        equal(null, guarded.start(() -> intent.current(starting), () -> rejectedStereo, r -> false, r -> true));
        equal(1, rejectedStereo.released);
        equal(null, guarded.start(() -> intent.current(starting),
                () -> { allocations[0]++; return new Resource(); }, r -> true, r -> true));
        equal(0, allocations[0]); // revocation happened in the rejected stereo resource's release
        intent.setWanted(true);
        long renewed = intent.stamp();
        Resource next = new Resource();
        equal(next, guarded.start(() -> intent.current(renewed), () -> next, r -> true, r -> true));
        guarded.close(next);
        equal(1, next.released);
        equal(false, guarded.uncertain());
        // Old mic worker still owns the native resource during reconnect.
        // This is a known temporary conflict, not a failed allocation.
        java.util.concurrent.atomic.AtomicBoolean occupied = new java.util.concurrent.atomic.AtomicBoolean(true);
        AudioCapture.OwnershipAttempt attempt = new AudioCapture.OwnershipAttempt();
        AudioCapture.Intent retryIntent = new AudioCapture.Intent();
        retryIntent.setWanted(true);
        long retryStamp = retryIntent.stamp();
        boolean[] permission = {true}, fresh = {true}, uncertain = {false};
        java.util.function.BooleanSupplier allowed = () -> retryIntent.current(retryStamp) && fresh[0];
        equal(AudioCapture.Ownership.BUSY, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 100));
        equal(AudioCapture.Ownership.BUSY, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 1150));
        equal(true, occupied.get()); // never clear the former owner's flag
        occupied.set(false); // old worker proved release and surrendered ownership
        equal(AudioCapture.Ownership.ACQUIRED, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 1250));
        equal(true, occupied.get());

        // The deadline is absolute; a later release cannot revive this attempt.
        attempt.reset();
        equal(AudioCapture.Ownership.BUSY, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 3000));
        occupied.set(false);
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 5000));
        equal(false, occupied.get());
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 5001));

        // Permission denial and uncertain cleanup are terminal, not retryable.
        attempt.reset();
        permission[0] = false;
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 6000));
        permission[0] = true;
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 6001));
        equal(false, occupied.get());
        attempt.reset();
        occupied.set(true);
        equal(AudioCapture.Ownership.BUSY, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 7000));
        uncertain[0] = true;
        occupied.set(false);
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed, () -> permission[0], () -> uncertain[0], 7100));
        equal(false, occupied.get());

        // If uncertainty appears during handoff, the new, unused flag is released.
        attempt.reset();
        uncertain[0] = false;
        int[] checks = {0};
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed, () -> permission[0],
                () -> ++checks[0] == 2, 8000));
        equal(false, occupied.get());
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed, () -> permission[0], () -> false, 8001));

        // Permission revoked immediately after acquisition is also terminal.
        attempt.reset();
        checks[0] = 0;
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed,
                () -> ++checks[0] == 1, () -> false, 8500));
        equal(false, occupied.get());
        equal(AudioCapture.Ownership.UNAVAILABLE, attempt.attempt(occupied, allowed,
                () -> true, () -> false, 8501));

        // A stale lease or off/on stamp cannot acquire even after old ownership clears.
        attempt.reset();
        fresh[0] = false;
        equal(AudioCapture.Ownership.REVOKED, attempt.attempt(occupied, allowed, () -> permission[0], () -> false, 9000));
        fresh[0] = true;
        retryIntent.setWanted(false);
        retryIntent.setWanted(true);
        equal(AudioCapture.Ownership.REVOKED, attempt.attempt(occupied, allowed, () -> permission[0], () -> false, 9001));
        equal(false, occupied.get());
        long newStamp = retryIntent.stamp();
        attempt.reset();
        equal(AudioCapture.Ownership.ACQUIRED, attempt.attempt(occupied, () -> retryIntent.current(newStamp),
                () -> permission[0], () -> false, 9002));
        equal(true, occupied.get());

        // Revocation concurrent with acquisition cannot leave the new unused flag held.
        occupied.set(false);
        attempt.reset();
        checks[0] = 0;
        equal(AudioCapture.Ownership.REVOKED, attempt.attempt(occupied, () -> ++checks[0] == 1,
                () -> true, () -> false, 10000));
        equal(false, occupied.get());
        System.out.println("Audio capture: partial cleanup, revocable opt-in, transfer, fail-closed quarantine and bounded ownership retry passed");
    }
}
