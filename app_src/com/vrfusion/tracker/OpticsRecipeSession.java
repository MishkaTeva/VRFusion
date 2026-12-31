package com.vrfusion.tracker;

/** One local draft review, exact window/surface/owner and base. No setting writes. */
final class OpticsRecipeSession {
    static final long LIMIT_MS=30_000L;
    static final class Ticket {
        final Object owner;final FullPanelAlignmentSession.Scope scope;final PortableOpticsRecipe.Local before;
        final long opened;private Ticket(Object owner,FullPanelAlignmentSession.Scope scope,PortableOpticsRecipe.Local before,long opened){this.owner=owner;this.scope=scope;this.before=before;this.opened=opened;}
    }
    static final class Review {final Ticket ticket;final PortableOpticsRecipe.Local after;private Review(Ticket ticket,PortableOpticsRecipe.Local after){this.ticket=ticket;this.after=after;}}
    private Ticket active;private Review review;private long last=-1;
    Ticket open(Object owner,FullPanelAlignmentSession.Scope scope,PortableOpticsRecipe.Local base,boolean eligible,long now){
        if(active!=null||owner==null||scope==null||!scope.valid()||base==null||!base.valid()||!eligible||now<0||now<last)return null;
        last=now;return active=new Ticket(owner,scope,base,now);
    }
    boolean current(Ticket t,Object owner,FullPanelAlignmentSession.Scope scope,PortableOpticsRecipe.Local base,boolean eligible,long now){
        if(t==null||t!=active)return false;
        if(!eligible||t.owner!=owner||scope==null||!scope.valid()||!t.scope.same(scope)||base==null||!t.before.same(base)||now<last||now<t.opened||now-t.opened>=LIMIT_MS){close(t);return false;}
        last=now;return true;
    }
    Review prepare(Ticket t,Object owner,FullPanelAlignmentSession.Scope scope,PortableOpticsRecipe.Local base,boolean eligible,long now,String raw){
        if(!current(t,owner,scope,base,eligible,now))return null;
        review=null;PortableOpticsRecipe.Local values=PortableOpticsRecipe.parse(raw);
        if(values==null){close(t);return null;}return review=new Review(t,values);
    }
    void edited(Ticket t){if(t!=null&&t==active)review=null;}
    PortableOpticsRecipe.Local consume(Review r,Object owner,FullPanelAlignmentSession.Scope scope,PortableOpticsRecipe.Local base,boolean eligible,long now){
        if(r==null||r!=review||!current(r.ticket,owner,scope,base,eligible,now))return null;
        PortableOpticsRecipe.Local result=r.after;close(r.ticket);return result;
    }
    void close(Ticket t){if(t!=null&&t==active){review=null;active=null;}}
}
