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
        CompanionRole.release(owner);System.out.println("F1_COMPANION_PROTOCOL_PASS");
    }
}
