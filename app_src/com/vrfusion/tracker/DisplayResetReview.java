package com.vrfusion.tracker;

/** A bounded local settings reset review. It grants no service/driver authority
 * and performs no setting writes. The exact current UI may consume it once. */
final class DisplayResetReview {
    static final long LIMIT_MS=30_000;

    static final class State {
        final float picture,hud;
        final int vertical,divider,shift,shade,camera;
        final boolean link,roll,flip,auto;
        State(float picture,float hud,int vertical,int divider,int shift,int shade,int camera,
              boolean link,boolean roll,boolean flip,boolean auto) {
            this.picture=picture;this.hud=hud;this.vertical=vertical;this.divider=divider;
            this.shift=shift;this.shade=shade;this.camera=camera;
            this.link=link;this.roll=roll;this.flip=flip;this.auto=auto;
        }
        boolean valid(){return Float.isFinite(picture)&&picture>=.5f&&picture<=1.5f
                &&Float.isFinite(hud)&&hud>=.5f&&hud<=1.6f&&vertical>=-400&&vertical<=400
                &&divider>=0&&divider<=200&&shift>=-100&&shift<=100&&shade>=0&&shade<=35&&camera>=0&&camera<=4;}
        boolean same(State other){return other!=null&&Float.floatToIntBits(picture)==Float.floatToIntBits(other.picture)
                &&Float.floatToIntBits(hud)==Float.floatToIntBits(other.hud)&&vertical==other.vertical
                &&divider==other.divider&&shift==other.shift&&shade==other.shade&&camera==other.camera
                &&link==other.link&&roll==other.roll&&flip==other.flip&&auto==other.auto;}
    }
    static final State DEFAULTS=new State(1f,1f,0,0,0,0,0,true,false,false,true);

    /** Exact Activity-observed tracking lifetime. Destination is in-memory only;
     * never included in the review text or any persisted receipt. */
    static final class Scope {
        final Object generation,service;
        final boolean active;
        final String destination;
        Scope(Object generation,Object service,boolean active,String destination){
            this.generation=generation;this.service=service;this.active=active;this.destination=destination;
        }
        boolean valid(){return generation!=null&&destination!=null
                &&(active?service!=null&&!destination.isEmpty():destination.isEmpty());}
        boolean same(Scope other){return other!=null&&generation==other.generation&&service==other.service
                &&active==other.active&&destination.equals(other.destination);}
    }
    static final class Ticket {
        final Object owner,window;
        final Scope scope;
        final State before;
        final long opened;
        private Ticket(Object owner,Object window,Scope scope,State before,long opened){
            this.owner=owner;this.window=window;this.scope=scope;this.before=before;this.opened=opened;
        }
    }
    private Ticket pending;
    private long highWater=-1;
    Ticket open(Object owner,Object window,Scope scope,State before,boolean eligible,long now){
        if(pending!=null||owner==null||window==null||scope==null||!scope.valid()
                ||before==null||!before.valid()||!eligible||now<0||now<highWater)return null;
        highWater=now;return pending=new Ticket(owner,window,scope,before,now);
    }
    boolean current(Ticket ticket,Object owner,Object window,Scope scope,State state,boolean eligible,long now){
        if(ticket==null||ticket!=pending)return false;
        if(owner!=ticket.owner||window!=ticket.window||!eligible||scope==null||!scope.valid()||!ticket.scope.same(scope)
                ||state==null||!state.valid()||!ticket.before.same(state)||now<highWater||now<ticket.opened
                ||now-ticket.opened>=LIMIT_MS){pending=null;return false;}
        highWater=now;return true;
    }
    boolean consume(Ticket ticket,Object owner,Object window,Scope scope,State state,boolean eligible,long now){
        if(!current(ticket,owner,window,scope,state,eligible,now))return false;
        pending=null;return true;
    }
    void close(Ticket ticket){if(ticket!=null&&ticket==pending)pending=null;}
}
