package com.vrfusion.tracker;

public final class TrackingAddressDraftTest {
    private static void equal(String expected, String actual) {
        if (!expected.equals(actual)) throw new AssertionError("manual draft mismatch");
    }
    public static void main(String[] args) {
        TrackingAddressDraft draft = new TrackingAddressDraft();
        equal("  pc.local  ", draft.observe(false, "  pc.local  ", "ignored"));
        equal("192.0.2.10", draft.observe(true, "  pc.local  ", "192.0.2.10"));
        equal("192.0.2.11", draft.observe(true, "192.0.2.10", "192.0.2.11"));
        equal("192.0.2.11", draft.observe(true, "192.0.2.11", null));
        equal("  pc.local  ", draft.observe(false, "192.0.2.11", null));
        equal("new-draft", draft.observe(false, "new-draft", "late-old-target"));
        equal("new-draft", draft.observe(true, "new-draft", ""));
        equal("192.0.2.12", draft.observe(true, "new-draft", "192.0.2.12"));
        equal("new-draft", draft.observe(false, "192.0.2.12", "late-old-target"));
        equal("192.0.2.13", draft.observe(true, "", "192.0.2.13"));
        equal("", draft.observe(false, "192.0.2.13", null));
        // A recreated Activity starts with its manually persisted value,
        // never the endpoint from a previous Activity's snapshot.
        TrackingAddressDraft recreated = new TrackingAddressDraft();
        equal("192.0.2.14", recreated.observe(true, "saved-manual", "192.0.2.14"));
        equal("saved-manual", recreated.observe(false, "192.0.2.14", null));
        equal("", recreated.observe(false, null, null));
        System.out.println("TRACKING_ADDRESS_DRAFT_PASS");
    }
}
