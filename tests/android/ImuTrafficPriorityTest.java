package com.vrfusion.tracker;

/** Host-only tests; no socket, network, device or permission calls. */
public final class ImuTrafficPriorityTest {
    private static void check(boolean value){if(!value)throw new AssertionError();}
    private static final String A="192.168.1.7",B="192.168.1.8";
    private static final class Options implements ImuTrafficPriority.SocketOptions {
        int sets,gets,read=184;boolean badSet,badGet;
        public void set(int value)throws Exception{sets++;check(value==184);if(badSet)throw new Exception();}
        public int get()throws Exception{gets++;if(badGet)throw new Exception();return read;}
    }
    private static final class Socket { boolean closed; }
    private static final class Route implements ImuTrafficPriority.SocketRoute<Socket> {
        final Socket old=new Socket(),fresh=new Socket();String order="";boolean failOpen,failClose,closeIgnored,same;
        public Socket fresh()throws Exception{order+="open;";if(failOpen)throw new Exception();return same?old:fresh;}
        public void close(Socket s){order+=s==old?"old;":"fresh;";if(s==old&&failClose)throw new IllegalStateException();if(s!=old||!closeIgnored)s.closed=true;}
        public boolean closed(Socket s){return s.closed;}
    }
    private static void routeTests()throws Exception{
        Route r=new Route();check(ImuTrafficPriority.unmarkedReplacement(r.old,r)==r.fresh);check(r.old.closed&&!r.fresh.closed&&r.order.equals("open;old;"));
        for(int mode=0;mode<5;mode++){
            Route f=new Route();f.failOpen=mode==0;f.failClose=mode==1;f.closeIgnored=mode==2;f.same=mode==3;f.fresh.closed=mode==4;
            try{ImuTrafficPriority.unmarkedReplacement(f.old,f);throw new AssertionError();}catch(Exception expected){/* failure cannot publish */}
            check(!f.old.closed);
            if(mode==0||mode==3)check(!f.fresh.closed&&f.order.equals("open;"));
            else check(f.fresh.closed&&f.order.endsWith("fresh;"));
        }
    }
    public static void main(String[] args)throws Exception{
        for(String ok:new String[]{A,B,"10.1.0.2","172.16.0.2","172.31.0.2"})check(ImuTrafficPriority.privateV4(ok));
        for(String bad:new String[]{null,"","localhost","127.0.0.1","172.32.0.2","192.168.1.0","192.168.1.255","192.168.001.7","8.8.8.8","::1"," 192.168.1.7"})check(!ImuTrafficPriority.privateV4(bad));
        Object owner=new Object(),other=new Object();ImuTrafficPriority.Consent c=new ImuTrafficPriority.Consent();
        check(c.issue(owner,A,1)==null&&!c.take("forged",A,1));
        check(!c.arm(owner,A,0)&&!c.arm(owner,A,Long.MAX_VALUE-1));
        check(c.arm(owner,A,100)&&c.armed(owner,A,110)&&!c.armed(other,A,110));
        String ticket=c.issue(owner,A,120);check(ticket!=null&&c.issue(owner,A,120)==null);
        check(!c.take("forged",A,121)&&c.take(ticket,A,122)&&!c.take(ticket,A,123));
        check(c.arm(owner,A,1000));ticket=c.issue(owner,A,1010);check(!c.take(ticket,B,1020)&&!c.take(ticket,A,1020));
        check(c.arm(owner,A,2000));check(!c.armed(owner,B,2010)&&!c.armed(owner,A,2011));
        check(c.arm(owner,A,3000));ticket=c.issue(owner,A,3010);c.cancel(owner);check(!c.take(ticket,A,3020));
        check(c.arm(owner,A,4000));ticket=c.issue(owner,A,4010);check(c.arm(other,B,4020));check(!c.take(ticket,A,4021));
        String next=c.issue(other,B,4022);check(next!=null&&!next.equals(ticket));c.cancel(owner);check(c.take(next,B,4023));
        check(c.arm(owner,A,5000));ticket=c.issue(owner,A,5001);check(!c.take(ticket,A,35000));
        check(c.arm(owner,A,6000));ticket=c.issue(owner,A,6010);check(!c.take(ticket,A,6009)&&!c.take(ticket,A,6011));
        check(c.arm(owner,A,7000));ticket=c.issue(owner,A,7001);c.clear();check(!c.take(ticket,A,7002));
        Options o=new Options();check(ImuTrafficPriority.request(false,o)==ImuTrafficPriority.Readback.OFF&&o.sets==0&&o.gets==0);
        check(ImuTrafficPriority.request(true,o)==ImuTrafficPriority.Readback.LOCAL_MATCH&&o.sets==1&&o.gets==1);
        o.read=0;check(ImuTrafficPriority.request(true,o)==ImuTrafficPriority.Readback.NOT_CONFIRMED&&o.sets==2&&o.gets==2);
        o.badGet=true;check(ImuTrafficPriority.request(true,o)==ImuTrafficPriority.Readback.NOT_CONFIRMED&&o.sets==3&&o.gets==3);
        o.badSet=true;check(ImuTrafficPriority.request(true,o)==ImuTrafficPriority.Readback.NOT_CONFIRMED&&o.sets==4&&o.gets==3);
        check(ImuTrafficPriority.request(true,null)==ImuTrafficPriority.Readback.NOT_CONFIRMED);
        routeTests();
        System.out.println("ImuTrafficPriorityTest PASS");
    }
}
