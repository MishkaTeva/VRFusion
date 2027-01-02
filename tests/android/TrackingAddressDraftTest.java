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
        // Preserve the unsaved manual editor text even if a PC-owned session
        // overlays it immediately before Activity destruction. Never save the
        // displayed endpoint or turn restoration into a Start action.
        TrackingAddressDraft oldActivity = new TrackingAddressDraft();
        equal("  pc-next.local  ", oldActivity.manualForRecreation("  pc-next.local  "));
        equal("192.0.2.15", oldActivity.observe(true, "  pc-next.local  ", "192.0.2.15"));
        equal("192.0.2.16", oldActivity.observe(true, "192.0.2.15", "192.0.2.16"));
        String saved = oldActivity.manualForRecreation("192.0.2.16");
        equal("  pc-next.local  ", saved);
        TrackingAddressDraft newActivity = new TrackingAddressDraft();
        String initial = TrackingAddressDraft.initialText(saved, "last-start.local");
        equal("192.0.2.17", newActivity.observe(true, initial, "192.0.2.17"));
        equal("  pc-next.local  ", newActivity.observe(false, "192.0.2.17", null));
        equal("", TrackingAddressDraft.initialText("", "last-start.local"));
        equal("last-start.local", TrackingAddressDraft.initialText(null, "last-start.local"));
        String cap = new String(new char[1024]).replace('\0', 'x');
        equal(cap, TrackingAddressDraft.initialText(cap, "last-start.local"));
        if (newActivity.manualForRecreation(cap + "x") != null) throw new AssertionError("oversized draft saved");
        equal("last-start.local", TrackingAddressDraft.initialText(cap + "x", "last-start.local"));
        equal("", TrackingAddressDraft.initialText(null, cap + "x"));
        System.out.println("TRACKING_ADDRESS_DRAFT_PASS");
    }
}
