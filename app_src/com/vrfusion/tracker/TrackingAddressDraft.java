package com.vrfusion.tracker;

/** Activity-local display state. An active endpoint is not a manual draft. */
final class TrackingAddressDraft {
    private String beforeActive;
    /** Match the existing address parser's raw input cap. Never put an
     * unbounded paste or the active endpoint overlay into saved UI state. */
    private static final int MAX_SAVED_CHARS = 1024;
    private static String bounded(String text) {
        return text != null && text.length() <= MAX_SAVED_CHARS ? text : null;
    }
    String manualForRecreation(String editorText) {
        return bounded(beforeActive != null ? beforeActive : editorText);
    }
    static String initialText(String restoredManual, String lastExplicitStart) {
        String restored = bounded(restoredManual);
        if (restored != null) return restored; // explicit blank is not absence
        String fallback = bounded(lastExplicitStart);
        return fallback != null ? fallback : "";
    }

    /**
     * While active, keep the exact pre-session editor text privately and
     * display only the current destination when available. On retirement,
     * restore once even after multiple active retargets. No prefs, DNS, or I/O.
     */
    String observe(boolean active, String editorText, String activeDestination) {
        String current = editorText == null ? "" : editorText;
        if (active) {
            if (beforeActive == null) beforeActive = current;
            return activeDestination == null || activeDestination.isEmpty()
                    ? current : activeDestination;
        }
        if (beforeActive == null) return current;
        String restore = beforeActive;
        beforeActive = null;
        return restore;
    }
}
