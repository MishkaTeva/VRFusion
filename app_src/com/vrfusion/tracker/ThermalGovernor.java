package com.vrfusion.tracker;

/**
 * Pure thermal / energy governor ladder with hysteresis (B3 / D8, VRFUSION_IDEAS.md).
 *
 * Advisory-only state machine: NEVER mutates system settings, HDR mode, or user codec
 * preferences automatically. Combines:
 *   - Android PowerManager thermal headroom (0.0..1.0+, primary responsive signal)
 *   - Battery temperature in tenths of °C (inertial secondary signal; e.g. 420 = 42.0°C)
 * Codec instability is surfaced separately as a non-thermal advisory (codecAdvisory /
 * Action.ADVISORY_CHECK_CODEC when thermal level is NORMAL) and NEVER escalates thermal Level
 * or sets thermalLimited=true on its own.
 * Unknown/unavailable telemetry or negative timestamps fail closed to Level.UNKNOWN
 * (never falsely NORMAL). Duplicate timestamps do NOT advance consecutive hysteresis streaks.
 * Zero Android SDK dependency; compiles cleanly with javac --release 8.
 */
final class ThermalGovernor {
    enum Level { UNKNOWN, NORMAL, WARM, HOT, CRITICAL }

    enum Action {
        NONE,
        ADVISORY_CHECK_CODEC,
        ADVISORY_REDUCE_BITRATE,
        ADVISORY_LOWER_FPS_TIER,
        ADVISORY_PAUSE_OR_COOL
    }

    static final class Sample {
        final boolean hasHeadroom;
        final float headroom;      // PowerManager.getThermalHeadroom() (~1.0 = severe throttling)
        final boolean hasTemp;
        final int batteryTempC10;  // tenths of °C (e.g., 385 = 38.5°C)
        final boolean codecStable;
        final long nowMs;          // non-negative monotonic clock in ms (e.g., elapsedRealtime)

        Sample(boolean hasHeadroom, float headroom, boolean hasTemp, int batteryTempC10,
               boolean codecStable, long nowMs) {
            this.hasHeadroom = hasHeadroom;
            this.headroom = headroom;
            this.hasTemp = hasTemp;
            this.batteryTempC10 = batteryTempC10;
            this.codecStable = codecStable;
            this.nowMs = nowMs;
        }
    }

    static final class Decision {
        final Level level;
        final Action action;
        final boolean thermalLimited;
        final boolean codecAdvisory;

        Decision(Level level, Action action, boolean thermalLimited, boolean codecAdvisory) {
            this.level = level;
            this.action = action;
            this.thermalLimited = thermalLimited;
            this.codecAdvisory = codecAdvisory;
        }
    }

    // Enter thresholds (conservative starting points; tune only after device measurements).
    static final float ENTER_WARM_HEADROOM = 0.75f;
    static final float EXIT_WARM_HEADROOM = 0.65f;
    static final float ENTER_HOT_HEADROOM = 0.90f;
    static final float EXIT_HOT_HEADROOM = 0.80f;
    static final float ENTER_CRIT_HEADROOM = 1.00f;

    static final int ENTER_WARM_TEMP_C10 = 400;  // 40.0°C
    static final int EXIT_WARM_TEMP_C10 = 380;   // 38.0°C
    static final int ENTER_HOT_TEMP_C10 = 430;   // 43.0°C
    static final int EXIT_HOT_TEMP_C10 = 410;    // 41.0°C
    static final int ENTER_CRIT_TEMP_C10 = 460;  // 46.0°C

    static final int MIN_TEMP_VALID_C10 = -200;  // -20.0°C
    static final int MAX_TEMP_VALID_C10 = 1000;  // 100.0°C
    static final int CONSECUTIVE_ENTER = 3;
    static final int CONSECUTIVE_EXIT = 4;
    static final long MAX_SAMPLE_GAP_MS = 15_000L;

    private Level level = Level.UNKNOWN;
    private int warmStreak;
    private int hotStreak;
    private int recoverStreak;
    // Highest pressure observed from each individual validated source during
    // this warning episode (including its preceding consecutive enter streak).
    // A lower-level contributor need not block a higher-level recovery, but
    // it must provide its own recovery evidence before crossing its level.
    private Level headroomPressure = Level.NORMAL, temperaturePressure = Level.NORMAL;
    private boolean lastCodecUnstable;
    private boolean hasLastTime;
    private long lastTimeMs;

    void reset() {
        invalidateEvidence();
        hasLastTime = false;
        lastTimeMs = 0L;
    }

    // Missing or regressing telemetry invalidates the decision, but it does
    // not rewind this owner's timestamp. Only an explicit reset does that.
    private void invalidateEvidence() {
        level = Level.UNKNOWN;
        warmStreak = 0;
        hotStreak = 0;
        recoverStreak = 0;
        clearPressure();
        lastCodecUnstable = false;
    }

    private void clearPressure() {
        headroomPressure = temperaturePressure = Level.NORMAL;
    }

    Level level() { return level; }

    Decision observe(Sample s) {
        if (s == null) {
            invalidateEvidence();
            return decisionFor(Level.UNKNOWN, false);
        }
        final boolean codecUnstable = !s.codecStable;
        final boolean validHeadroom = s.hasHeadroom && Float.isFinite(s.headroom) && s.headroom >= 0.0f && s.headroom <= 5.0f;
        final boolean validTemp = s.hasTemp && s.batteryTempC10 >= MIN_TEMP_VALID_C10 && s.batteryTempC10 <= MAX_TEMP_VALID_C10;
        if (s.nowMs < 0L || (hasLastTime && s.nowMs < lastTimeMs)) {
            invalidateEvidence();
            return decisionFor(Level.UNKNOWN, codecUnstable);
        }
        if (hasLastTime && s.nowMs == lastTimeMs) {
            // Duplicate timestamp must never advance hysteresis streaks or flip advisory state.
            return decisionFor(level, lastCodecUnstable);
        }
        if (hasLastTime && isOutOfOrderOrStaleGap(lastTimeMs, s.nowMs)) {
            warmStreak = 0;
            hotStreak = 0;
            recoverStreak = 0;
            if (level == Level.UNKNOWN || level == Level.NORMAL) clearPressure();
        }
        hasLastTime = true;
        lastTimeMs = s.nowMs;
        if (!validHeadroom && !validTemp) {
            invalidateEvidence();
            lastCodecUnstable = codecUnstable;
            return decisionFor(Level.UNKNOWN, codecUnstable);
        }
        lastCodecUnstable = codecUnstable;

        // Critical is entered immediately on either validated sensor.
        final boolean critical = (validHeadroom && s.headroom >= ENTER_CRIT_HEADROOM)
                || (validTemp && s.batteryTempC10 >= ENTER_CRIT_TEMP_C10);
        if (critical) {
            notePressure(validHeadroom, s.headroom, validTemp, s.batteryTempC10);
            level = Level.CRITICAL;
            warmStreak = 0;
            hotStreak = 0;
            recoverStreak = 0;
            return decisionFor(level, codecUnstable);
        }

        final Level candidate = classifyEnter(validHeadroom, s.headroom, validTemp, s.batteryTempC10);
        if ((level == Level.UNKNOWN || level == Level.NORMAL) && candidate == Level.NORMAL) clearPressure();
        else notePressure(validHeadroom, s.headroom, validTemp, s.batteryTempC10);
        if (level == Level.UNKNOWN) {
            level = Level.NORMAL;
            warmStreak = 0;
            hotStreak = 0;
            recoverStreak = 0;
            if (candidate == Level.HOT) {
                hotStreak = 1;
                warmStreak = 1;
            } else if (candidate == Level.WARM) {
                warmStreak = 1;
            }
            return decisionFor(level, codecUnstable);
        }

        if (candidate == Level.HOT) {
            if (hotStreak < CONSECUTIVE_ENTER) ++hotStreak;
            if (warmStreak < CONSECUTIVE_ENTER) ++warmStreak;
            recoverStreak = 0;
            if (level.ordinal() < Level.HOT.ordinal() && hotStreak >= CONSECUTIVE_ENTER) {
                level = Level.HOT;
                hotStreak = 0;
                warmStreak = 0;
            } else if (level == Level.NORMAL && warmStreak >= CONSECUTIVE_ENTER) {
                level = Level.WARM;
                warmStreak = 0;
            }
        } else if (candidate == Level.WARM) {
            hotStreak = 0;
            if (level == Level.NORMAL) {
                if (warmStreak < CONSECUTIVE_ENTER) ++warmStreak;
                recoverStreak = 0;
                if (warmStreak >= CONSECUTIVE_ENTER) {
                    level = Level.WARM;
                    warmStreak = 0;
                }
            } else {
                warmStreak = 0;
                if (canStepDown(level, validHeadroom, s.headroom, validTemp, s.batteryTempC10)) {
                    if (++recoverStreak >= CONSECUTIVE_EXIT) {
                        level = Level.values()[level.ordinal() - 1];
                        recoverStreak = 0;
                    }
                } else {
                    recoverStreak = 0;
                }
            }
        } else {
            warmStreak = 0;
            hotStreak = 0;
            if (canStepDown(level, validHeadroom, s.headroom, validTemp, s.batteryTempC10)) {
                if (++recoverStreak >= CONSECUTIVE_EXIT) {
                    level = Level.values()[level.ordinal() - 1];
                    recoverStreak = 0;
                }
            } else {
                recoverStreak = 0;
            }
        }
        // A proven return to NORMAL starts a new warning episode. While
        // merely pending enter evidence, preserve its contributing sources.
        if (level == Level.NORMAL && warmStreak == 0 && hotStreak == 0) clearPressure();
        return decisionFor(level, codecUnstable);
    }

    private void notePressure(boolean validH, float h, boolean validT, int t) {
        if (validH) {
            Level source = h >= ENTER_CRIT_HEADROOM ? Level.CRITICAL : classifyEnter(true, h, false, 0);
            if (source.ordinal() > headroomPressure.ordinal()) headroomPressure = source;
        }
        if (validT) {
            Level source = t >= ENTER_CRIT_TEMP_C10 ? Level.CRITICAL : classifyEnter(false, 0, true, t);
            if (source.ordinal() > temperaturePressure.ordinal()) temperaturePressure = source;
        }
    }

    private static boolean isOutOfOrderOrStaleGap(long lastMs, long nowMs) {
        if (nowMs < lastMs) return true;
        return lastMs < Long.MAX_VALUE - MAX_SAMPLE_GAP_MS && nowMs > lastMs + MAX_SAMPLE_GAP_MS;
    }

    private static Level classifyEnter(boolean validH, float h, boolean validT, int t) {
        if ((validH && h >= ENTER_HOT_HEADROOM) || (validT && t >= ENTER_HOT_TEMP_C10)) {
            return Level.HOT;
        }
        if ((validH && h >= ENTER_WARM_HEADROOM) || (validT && t >= ENTER_WARM_TEMP_C10)) {
            return Level.WARM;
        }
        return Level.NORMAL;
    }

    private boolean canStepDown(Level cur, boolean validH, float h, boolean validT, int t) {
        // Missing data from a source that participated at this warning level
        // cannot serve as evidence that the source cooled. If that source
        // never exerted this level of pressure, the valid other sensor may
        // recover normally. All currently valid sensors must still be below
        // their existing exit thresholds.
        if ((!validH && headroomPressure.ordinal() >= cur.ordinal())
                || (!validT && temperaturePressure.ordinal() >= cur.ordinal())) return false;
        switch (cur) {
            case CRITICAL:
                return (!validH || h < ENTER_HOT_HEADROOM) && (!validT || t < ENTER_HOT_TEMP_C10);
            case HOT:
                return (!validH || h < EXIT_HOT_HEADROOM) && (!validT || t < EXIT_HOT_TEMP_C10);
            case WARM:
                return (!validH || h < EXIT_WARM_HEADROOM) && (!validT || t < EXIT_WARM_TEMP_C10);
            default:
                return false;
        }
    }

    private static Decision decisionFor(Level l, boolean codecUnstable) {
        switch (l) {
            case WARM:
                return new Decision(l, Action.ADVISORY_REDUCE_BITRATE, true, codecUnstable);
            case HOT:
                return new Decision(l, Action.ADVISORY_LOWER_FPS_TIER, true, codecUnstable);
            case CRITICAL:
                return new Decision(l, Action.ADVISORY_PAUSE_OR_COOL, true, codecUnstable);
            case NORMAL:
                return new Decision(l, codecUnstable ? Action.ADVISORY_CHECK_CODEC : Action.NONE, false, codecUnstable);
            default:
                return new Decision(Level.UNKNOWN, Action.NONE, false, codecUnstable);
        }
    }
}
