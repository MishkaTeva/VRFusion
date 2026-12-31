package com.vrfusion.tracker;

/** Activity-local display state. An active endpoint is not a manual draft. */
final class TrackingAddressDraft {
    private String beforeActive;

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
