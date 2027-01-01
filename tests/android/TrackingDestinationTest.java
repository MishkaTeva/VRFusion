package com.vrfusion.tracker;

import java.net.InetAddress;

public final class TrackingDestinationTest {
    private static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    public static void main(String[] args){
        for(String invalid:new String[]{null,"","  ","127.0.0.1","0.0.0.0","0.1.2.3","224.1.2.3","255.255.255.255",
                "::","::1","ff02::1","::ffff:127.0.0.1","fe80::1","[::1]","[fe80::1%]","localhost","LOCALHOST.",
                "pc.localhost","pc:9550","https://pc.example","pc/path","pc example","pc..local","-pc.local",
                "pc.local-","pc.local\u0000","\u0000pc.local","192.168.010.1","127.1","2130706433","0x7f000001","pc\u0000.local","１２７.０.０.１"})
            check(TrackingDestination.normalize(invalid)==null,"invalid accepted: "+invalid);
        check("192.168.4.2".equals(TrackingDestination.normalize(" 192.168.4.2\n")),"outer paste whitespace");
        for(String valid:new String[]{"10.0.0.1","172.16.4.2","8.8.8.8","2001:db8::1","[2001:db8::1]","fe80::1%wlan0","[fe80::1%1]","pc.local","pc","pc.example.","0x7f.example.invalid"})
            check(valid.equals(TrackingDestination.normalize(valid)),"valid refused: "+valid);
        check("pc.local".equals(TrackingDestination.normalize("PC.LOCAL")),"canonical hostname");
        check("xn--bcher-kva.example".equals(TrackingDestination.normalize("bücher.example")),"IDN ASCII");
        check(!TrackingDestination.usableResolved(NumericIp.parseV4("127.0.0.1")),"DNS loopback refusal");
        check(!TrackingDestination.usableResolved(NumericIp.parseV6("fe80::1")),"unscoped link-local refusal");
        check(TrackingDestination.usableResolved(NumericIp.parseV4("192.168.4.2")),"unicast result");
        InetAddress loopback=NumericIp.parseV4("127.0.0.1"),unscoped=NumericIp.parseV6("fe80::1");
        InetAddress accepted=NumericIp.parseV4("192.168.4.2"),next=NumericIp.parseV6("2001:db8::1");
        check(TrackingDestination.firstUsable(new InetAddress[]{loopback,null,unscoped,accepted,next})==accepted,
                "unusable first DNS answer must not hide a later usable selected-host address");
        check(TrackingDestination.firstUsable(new InetAddress[]{next,accepted})==next,"preserve OS DNS answer order");
        check(TrackingDestination.firstUsable(new InetAddress[]{loopback,unscoped,null})==null,"reject all unusable answers");
        check(TrackingDestination.firstUsable(null)==null&&TrackingDestination.firstUsable(new InetAddress[0])==null,
                "empty answer set cannot grant a route");
        System.out.println("TRACKING_DESTINATION_PASS");
    }
}
