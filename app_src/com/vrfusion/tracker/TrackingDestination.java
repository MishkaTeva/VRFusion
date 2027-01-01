package com.vrfusion.tracker;

import java.net.IDN;
import java.net.Inet6Address;
import java.net.InetAddress;
import java.util.Locale;

/** Explicit tracking destination syntax. No DNS, sockets, services or default PC. */
final class TrackingDestination {
    private static boolean unicast(InetAddress address) {
        if(address==null||address.isAnyLocalAddress()||address.isLoopbackAddress()||address.isMulticastAddress())return false;
        byte[] bytes=address.getAddress();
        if(bytes.length==4){
            int first=bytes[0]&255;
            return first>0&&first<224;
        }
        return bytes.length==16;
    }
    static boolean usableResolved(InetAddress address) {
        if(!unicast(address))return false;
        if(address instanceof Inet6Address&&address.isLinkLocalAddress()){
            Inet6Address v6=(Inet6Address)address;
            return v6.getScopeId()>0||v6.getScopedInterface()!=null;
        }
        return true;
    }
    /** DNS answers retain OS order, but an unusable first address is not a
     * reason to discard a later unicast answer for the same explicit host. */
    static InetAddress firstUsable(InetAddress[] answers) {
        if(answers==null)return null;
        for(InetAddress candidate:answers)if(usableResolved(candidate))return candidate;
        return null;
    }
    static String normalize(String raw) {
        if(raw==null||raw.length()>1024)return null;
        for(int i=0;i<raw.length();i++){
            char c=raw.charAt(i);
            if(Character.isISOControl(c)&&c!='\t'&&c!='\r'&&c!='\n')return null;
        }
        String value=raw.trim();
        if(value.isEmpty()||value.length()>254)return null;
        for(int i=0;i<value.length();i++){
            char c=value.charAt(i);
            if(Character.isWhitespace(c)||Character.isISOControl(c))return null;
        }
        InetAddress numeric=NumericIp.parseV4(value);
        if(numeric==null)numeric=NumericIp.parseV6(value);
        if(numeric!=null)return usableResolved(numeric)?value:null;
        if(!NumericIp.canResolveHost(value))return null;
        if(value.indexOf(':')>=0||value.indexOf('[')>=0||value.indexOf(']')>=0){
            // NumericIp already checked the zone grammar and underlying IPv6.
            int zone=value.indexOf('%');
            if(zone<0)return null;
            String base=value.substring(value.startsWith("[")?1:0,zone);
            return unicast(NumericIp.parseV6(base))?value:null;
        }
        // DNS names are validated, not looked up. Preserve an explicit root dot.
        try{
            String ascii=IDN.toASCII(value,IDN.USE_STD3_ASCII_RULES).toLowerCase(Locale.ROOT);
            String labels=ascii.endsWith(".")?ascii.substring(0,ascii.length()-1):ascii;
            if(labels.isEmpty()||labels.length()>253||labels.equals("localhost")||labels.endsWith(".localhost")
                    ||!NumericIp.canResolveHost(ascii)||NumericIp.parseV4(ascii)!=null)return null;
            for(String label:labels.split("\\.",-1)){
                if(label.isEmpty()||label.length()>63||label.startsWith("-")||label.endsWith("-"))return null;
            }
            return ascii;
        }catch(IllegalArgumentException invalid){return null;}
    }
}
