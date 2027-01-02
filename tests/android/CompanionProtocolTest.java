package com.vrfusion.tracker;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

public final class CompanionProtocolTest {
    private static void check(boolean ok){if(!ok)throw new AssertionError("companion contract");}
    private static byte[] request(byte[] token,long seq){return ByteBuffer.allocate(32).order(ByteOrder.LITTLE_ENDIAN).putInt(0x31513146).putInt(1).put(token).putLong(seq).array();}
    public static void main(String[] args){
        String code="0123456789abcdef0123456789abcdef",other="1123456789abcdef0123456789abcdef";
        byte[] token=CompanionProtocol.token(code);check(token!=null&&token.length==16);
        check(CompanionProtocol.token(code.toUpperCase(java.util.Locale.ROOT))==null&&CompanionProtocol.token(code+"0")==null&&CompanionProtocol.token("00000000000000000000000000000000")==null);
        byte[] q=request(token,1);check(CompanionProtocol.request(q,token,0)==1&&CompanionProtocol.request(q,token,1)==0);
        check(CompanionProtocol.request(q,CompanionProtocol.token(other),0)==0&&CompanionProtocol.request(request(token,2),token,0)==0);
        check(CompanionProtocol.request(java.util.Arrays.copyOf(q,33),token,0)==0);q[0]=0;check(CompanionProtocol.request(q,token,0)==0);
        CompanionProtocol.Pointer p=CompanionProtocol.pointer(0.25,1,true);byte[] b=CompanionProtocol.response(token,7,p);
        ByteBuffer r=ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN);check(b.length==48&&r.getInt()==0x31503146&&r.getInt()==1);byte[] actual=new byte[16];r.get(actual);
        check(CompanionProtocol.same(actual,token)&&r.getLong()==7&&r.getInt()==16384&&r.getInt()==65535&&r.getInt()==1&&r.getInt()==0);
        check(CompanionProtocol.pointer(Double.NaN,0,true)==CompanionProtocol.NEUTRAL&&CompanionProtocol.pointer(-1,0,true)==CompanionProtocol.NEUTRAL&&CompanionProtocol.pointer(.5,.5,false)==CompanionProtocol.NEUTRAL);
        // Screen presentation is not an authority grant. Setup is visible
        // for every non-connected or unavailable state; only the exact live,
        // idle and focused connection gets a full-size pad.
        for(CompanionGate.State state:CompanionGate.State.values())for(boolean idle:new boolean[]{false,true})for(boolean focus:new boolean[]{false,true}){
            boolean free=state==CompanionGate.State.OFF||state==CompanionGate.State.RETIRED;
            check(CompanionPresentation.canEdit(state)==free);
            check(CompanionPresentation.canArm(state,idle,focus)==(free&&idle&&focus));
            check(CompanionPresentation.showPad(state,idle,focus)==(state==CompanionGate.State.CONNECTED&&idle&&focus));
            check(!CompanionPresentation.canArm(state,idle,focus)||!CompanionPresentation.showPad(state,idle,focus));
        }
        check(!CompanionPresentation.canEdit(null)&&!CompanionPresentation.canArm(null,true,true)&&!CompanionPresentation.showPad(null,true,true));
        CompanionTouchGesture presented=new CompanionTouchGesture();
        presented.scope(CompanionPresentation.showPad(CompanionGate.State.CONNECTED,true,true),10);
        presented.event(CompanionTouchGesture.Action.DOWN,true,1,1,.2,.3,11,11,11);check(presented.active());
        presented.scope(CompanionPresentation.showPad(CompanionGate.State.RETIRED,true,true),12);check(!presented.active());
        presented.scope(CompanionPresentation.showPad(CompanionGate.State.CONNECTED,true,true),13);
        presented.event(CompanionTouchGesture.Action.MOVE,true,1,1,.4,.5,11,14,14);check(!presented.active());
        presented.event(CompanionTouchGesture.Action.DOWN,true,1,1,.4,.5,15,15,15);check(presented.active());
        presented.scope(CompanionPresentation.showPad(CompanionGate.State.CONNECTED,true,false),16);check(!presented.active());
        CompanionTouchGesture g=new CompanionTouchGesture();
        CompanionTouchGesture.Action down=CompanionTouchGesture.Action.DOWN,move=CompanionTouchGesture.Action.MOVE,end=CompanionTouchGesture.Action.END;
        // Finger held while connection becomes ready cannot become a pointer.
        g.scope(false,100);g.event(down,false,1,7,.2,.3,100,100,100);g.scope(true,110);
        g.event(move,true,1,7,.3,.4,100,111,111);check(!g.active()&&g.x()==0&&g.y()==0);
        // Queued DOWN from before readiness also stays neutral.
        g.event(down,true,1,7,.2,.3,109,109,112);check(!g.active());
        g.event(down,true,1,7,.2,.3,113,113,113);check(g.active()&&g.x()==.2&&g.y()==.3);
        g.event(move,true,1,7,.4,.5,113,114,114);check(g.active()&&g.x()==.4);
        g.event(move,true,2,7,.6,.7,113,115,115);g.event(move,true,1,7,.6,.7,113,116,116);check(!g.active());
        g.event(down,true,1,8,.1,.2,117,117,117);g.event(move,true,1,7,.2,.3,117,118,118);g.event(move,true,1,8,.3,.4,117,119,119);check(!g.active());
        g.event(down,true,1,8,.1,.2,120,120,120);g.event(move,false,1,8,.2,.3,120,121,121);g.scope(true,122);g.event(move,true,1,8,.3,.4,120,123,123);check(!g.active());
        g.event(down,true,1,8,.1,.2,124,124,124);g.scope(false,125);g.scope(true,126);g.event(move,true,1,8,.3,.4,124,127,127);check(!g.active());
        g.event(down,true,1,8,.1,.2,128,128,128);g.event(end,true,1,8,.2,.3,128,129,129);g.event(move,true,1,8,.3,.4,128,130,130);check(!g.active());
        g.event(down,true,1,8,Double.NaN,.2,131,131,131);g.event(move,true,1,8,.3,.4,131,132,132);check(!g.active());
        g.event(down,true,1,8,0,1,133,133,133);check(g.active()&&g.x()==0&&g.y()==1);
        g.event(move,true,1,8,.4,.5,134,135,135);check(!g.active()); // ID reuse with a different down time
        g.event(down,true,1,8,.1,.2,140,140,139);check(!g.active()); // future event
        g.scope(true,136);check(!g.active()); // regressing uptime retires scope
        g.event(down,true,1,8,.1,.2,137,137,137);check(!g.active());
        g.scope(true,138);g.event(down,true,1,8,.1,.2,139,139,139);check(g.active());g.scope(false,140);
        // Actual pad pixel conversion must not hide an out-of-view MOVE.
        check(CompanionTouchGesture.normalized(0,100)==0&&CompanionTouchGesture.normalized(100,100)==1
                &&CompanionTouchGesture.normalized(25,100)==.25);
        for(double invalid:new double[]{-0.01,100.01,Double.NaN,Double.POSITIVE_INFINITY,Double.NEGATIVE_INFINITY})
            check(Double.isNaN(CompanionTouchGesture.normalized(invalid,100)));
        check(Double.isNaN(CompanionTouchGesture.normalized(0,0))&&Double.isNaN(CompanionTouchGesture.normalized(0,-1)));
        long at=200;
        CompanionTouchGesture pad=new CompanionTouchGesture();pad.scope(true,at++);
        for(double[] outside:new double[][]{{-1,50},{101,50},{50,-1},{50,101}}){
            long pressed=at++;
            pad.event(down,true,1,1,.5,.5,pressed,pressed,pressed);check(pad.active());
            pad.event(move,true,1,1,CompanionTouchGesture.normalized(outside[0],100),
                    CompanionTouchGesture.normalized(outside[1],100),pressed,at,at);at++;
            check(!pad.active()&&pad.x()==0&&pad.y()==0&&CompanionProtocol.pointer(pad.x(),pad.y(),pad.active())==CompanionProtocol.NEUTRAL);
            pad.event(move,true,1,1,.5,.5,pressed,at,at);at++;
            check(!pad.active()); // re-entry does not re-arm; next fresh DOWN may do so
        }
        long freshDown=at;
        pad.event(down,true,1,2,CompanionTouchGesture.normalized(0,100),CompanionTouchGesture.normalized(100,100),freshDown,freshDown,freshDown);
        check(pad.active()&&pad.x()==0&&pad.y()==1);
        // A held pointer must not reappear after a UI heartbeat stalls, even
        // if Android queues an old DOWN/MOVE while the UI thread is blocked.
        CompanionTouchGesture stalled=new CompanionTouchGesture();
        stalled.scope(true,1000);stalled.event(down,true,1,1,.1,.2,1001,1001,1001);
        check(stalled.active());
        stalled.scope(true,1099);check(stalled.active());
        stalled.scope(true,1199);check(!stalled.active()&&stalled.x()==0&&stalled.y()==0);
        stalled.event(move,true,1,1,.2,.3,1001,1198,1199);check(!stalled.active());
        stalled.event(down,true,1,1,.3,.4,1198,1198,1199);check(!stalled.active());
        stalled.event(down,true,1,1,.3,.4,1200,1200,1200);check(stalled.active());
        stalled.event(move,true,1,1,.5,.5,1200,1210,1210);check(stalled.active());
        stalled.event(move,true,1,1,.2,.2,1200,1209,1211);check(!stalled.active()); // reversed move time
        stalled.event(down,true,1,1,.2,.2,1212,1212,1212);check(stalled.active());
        stalled.event(end,true,1,1,.2,.2,1212,1213,1213);check(!stalled.active());
        stalled.event(down,true,1,1,.2,.2,1212,1212,1214);check(!stalled.active()); // replay after END
        stalled.event(down,true,1,1,.3,.3,1215,1215,1215);check(stalled.active());
        stalled.event(down,true,1,2,.4,.4,1216,1216,1216);check(!stalled.active()); // a second DOWN is not ownership
        stalled.event(down,true,1,2,.4,.4,1217,1217,1217);check(stalled.active());
        // Event path can be first callback after stall; no scope tick required.
        stalled.event(move,true,1,2,.7,.7,1217,1317,1317);check(!stalled.active());
        stalled.scope(true,1318);
        stalled.event(down,true,1,2,.4,.4,1319,1319,1419);check(!stalled.active());
        stalled.event(down,true,1,2,.4,.4,1420,1420,1420);check(stalled.active());
        Object owner=new Object(),foreign=new Object();CompanionGate gate=new CompanionGate();
        check(!CompanionRole.reserve(owner,false));check(CompanionRole.reserve(owner,true));check(!CompanionRole.reserve(foreign,true));
        check(gate.arm(foreign,code,100)==null);CompanionGate.Ticket t=gate.arm(owner,code,100);check(t!=null);
        check(gate.claim(0,code,101)==null&&gate.claim(2000,other,102)==null);
        check(gate.claim(2000,code,103)==t&&gate.claim(2000,code,104)==null);
        check(gate.connected(t,105));check(gate.poll(t,105)==CompanionProtocol.NEUTRAL);
        gate.localTouch(foreign,.5,.5,true,106);check(gate.poll(t,106)==CompanionProtocol.NEUTRAL);
        gate.localTouch(owner,.5,.5,true,107);check(gate.poll(t,108).active);check(gate.poll(t,199).active);check(gate.poll(t,207)==CompanionProtocol.NEUTRAL);
        check(gate.poll(t,307)==null&&gate.status(owner,308)==CompanionGate.State.RETIRED);check(gate.connected(t,309)==false);
        gate.cancel(foreign);check(gate.status(owner,310)==CompanionGate.State.RETIRED);gate.cancel(owner);check(gate.arm(owner,code,311)==null);
        CompanionGate.Ticket fresh=gate.arm(owner,other,312);check(fresh!=null);check(gate.claim(2000,other,313)==fresh);check(gate.connected(fresh,314));gate.retire(t);check(gate.poll(fresh,315)!=null);
        CompanionRole.release(foreign);check(CompanionRole.active());CompanionRole.release(owner);check(!CompanionRole.active()&&gate.poll(fresh,316)==null);gate.cancel(owner);
        check(CompanionRole.reserve(owner,true));CompanionGate expiry=new CompanionGate();CompanionGate.Ticket exp=expiry.arm(owner,code,10);check(exp!=null&&expiry.claim(2000,code,30010)==null&&expiry.status(owner,30011)==CompanionGate.State.RETIRED);
        CompanionRole.release(owner);
        // Keep the wire session alive while only the phone-local heartbeat
        // lapses. A stale active heartbeat must be neutral until an explicit
        // release, whether poll or localTouch is first to observe expiration.
        check(CompanionRole.reserve(owner,true));
        CompanionGate gap=new CompanionGate();
        CompanionGate.Ticket gapTicket=gap.arm(owner,code,1000);
        check(gapTicket!=null&&gap.claim(2000,code,1001)==gapTicket&&gap.connected(gapTicket,1002));
        gap.localTouch(owner,.3,.4,true,1003);check(gap.poll(gapTicket,1050).active);
        check(gap.poll(gapTicket,1103)==CompanionProtocol.NEUTRAL);
        gap.localTouch(owner,.3,.4,true,1104);check(gap.poll(gapTicket,1105)==CompanionProtocol.NEUTRAL);
        gap.localTouch(foreign,0,0,false,1106);
        gap.localTouch(owner,.3,.4,true,1107);check(gap.poll(gapTicket,1108)==CompanionProtocol.NEUTRAL);
        gap.localTouch(owner,0,0,false,1109);gap.localTouch(owner,.3,.4,true,1110);
        check(gap.poll(gapTicket,1150).active);
        gap.localTouch(owner,.3,.4,true,1210);check(gap.poll(gapTicket,1211)==CompanionProtocol.NEUTRAL);
        gap.localTouch(owner,0,0,false,1212);gap.localTouch(owner,.3,.4,true,1213);check(gap.poll(gapTicket,1214).active);
        CompanionRole.release(owner);System.out.println("F1_COMPANION_PROTOCOL_PASS");
    }
}
