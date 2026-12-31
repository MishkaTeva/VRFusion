package com.vrfusion.tracker;

/** One consumed, local-only undo receipt after an explicit display import.
 * No disk, network, sensor, UI or automatic restore. Main-thread owner only. */
final class DisplayRecipeRollback {
    static final long LIMIT_MS=60_000L;
    static final class State {
        final float scale,hud;
        final int vertical,divider;
        State(float scale,int vertical,int divider,float hud){
            this.scale=scale;this.vertical=vertical;this.divider=divider;this.hud=hud;
        }
        boolean valid(){
            return Float.isFinite(scale)&&scale>=.5f&&scale<=1.5f
                    &&Float.isFinite(hud)&&hud>=.5f&&hud<=1.6f
                    &&vertical>=-400&&vertical<=400&&divider>=0&&divider<=200;
        }
        boolean same(State other){
            return other!=null&&Float.floatToIntBits(scale)==Float.floatToIntBits(other.scale)
                    &&Float.floatToIntBits(hud)==Float.floatToIntBits(other.hud)
                    &&vertical==other.vertical&&divider==other.divider;
        }
    }
    private Object owner;
    private FullPanelAlignmentSession.Scope scope;
    private State before,applied;
    private long opened,last=-1;

    private static boolean scopeMatches(FullPanelAlignmentSession.Scope scope,State state){
        return scope!=null&&scope.valid()&&state!=null&&state.valid()
                &&Float.floatToIntBits(scope.scale)==Float.floatToIntBits(state.scale)
                &&scope.offset==state.vertical&&scope.divider==state.divider;
    }
    boolean arm(Object owner,FullPanelAlignmentSession.Scope scope,State before,State applied,boolean eligible,long now){
        clear();
        if(!eligible||owner==null||!scopeMatches(scope,applied)||before==null
                ||!before.valid()||before.same(applied)||now<0||now<last)return false;
        this.owner=owner;this.scope=scope;this.before=before;this.applied=applied;opened=last=now;
        return true;
    }
    boolean current(Object owner,FullPanelAlignmentSession.Scope scope,State state,boolean eligible,long now){
        if(this.owner==null)return false;
        if(!eligible||this.owner!=owner||!scopeMatches(scope,state)||!this.scope.same(scope)
                ||!applied.same(state)||now<last||now<opened||now-opened>=LIMIT_MS){
            clear();return false;
        }
        last=now;return true;
    }
    State consume(Object owner,FullPanelAlignmentSession.Scope scope,State state,boolean eligible,long now){
        if(!current(owner,scope,state,eligible,now))return null;
        State result=before;clear();return result;
    }
    void clear(){owner=null;scope=null;before=applied=null;}
}
