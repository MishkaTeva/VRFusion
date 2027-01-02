package com.vrfusion.tracker;

/** Presentation only. The Activity and protocol must still check exact local
 * ownership, decoder/tracking state, focus, layout and gesture readiness. */
final class CompanionPresentation {
    private CompanionPresentation(){}
    static boolean canEdit(CompanionGate.State state){
        return state==CompanionGate.State.OFF||state==CompanionGate.State.RETIRED;
    }
    static boolean canArm(CompanionGate.State state,boolean idle,boolean focused){
        return idle&&focused&&canEdit(state);
    }
    static boolean showPad(CompanionGate.State state,boolean idle,boolean focused){
        return idle&&focused&&state==CompanionGate.State.CONNECTED;
    }
}
