package com.vrfusion.tracker;

/** Transactional registration-rate change, confined to the tracking service lock.
 * No sensor/clock/pose knowledge: the port fences and publishes the actual epoch. */
final class SensorRateTransition {
    enum Result { INACTIVE, UNCHANGED, REFENCED, CHANGED, RESTORED, FAILED }
    interface Port {
        void retire();
        void unregister();
        boolean register(int delay);
        void publish();
    }
    private static final int NO_DELAY = -1;
    private int activeDelay = NO_DELAY;
    private int requestedDelay = NO_DELAY;

    void started(int actualDelay) { activeDelay = requestedDelay = actualDelay; }
    void stopped() { activeDelay = requestedDelay = NO_DELAY; }
    int activeDelay() { return activeDelay; }

    Result transition(int requested, Port port) {
        if (activeDelay == NO_DELAY) return Result.INACTIVE;
        // A duplicate screen event does not retry a rate which just failed.
        if (requestedDelay == requested) return Result.UNCHANGED;
        requestedDelay = requested;
        if (activeDelay == requested) {
            // A genuine screen boundary following rollback may already have the
            // desired rate. Keep vendor registration intact, but revoke queued
            // and in-flight evidence from the preceding display lifetime.
            port.retire();
            port.publish();
            return Result.REFENCED;
        }
        int previous = activeDelay;
        // Retire old queued and in-flight callbacks before any vendor invocation.
        port.retire();
        activeDelay = NO_DELAY;
        if (replace(requested, port)) {
            activeDelay = requested;
            port.publish();
            return Result.CHANGED;
        }
        // A failed registration can have partially registered another listener.
        // Clean it up and try the previously verified rate only once.
        if (replace(previous, port)) {
            activeDelay = previous;
            port.publish();
            return Result.RESTORED;
        }
        // Leave the epoch retired; the caller owns existing full service stop.
        return Result.FAILED;
    }

    private static boolean replace(int delay, Port port) {
        try {
            port.unregister();
            return port.register(delay);
        } catch (RuntimeException unavailable) {
            return false;
        }
    }
}
