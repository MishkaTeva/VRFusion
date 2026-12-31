package com.vrfusion.tracker;

/** Canonical public parameters supplied on the separately authorized selected
 * ADB route, never reconstructed from the subsequent network OFFER. */
final class H2ProvisionedOffer {
    final String pcPin,challenge;
    final H2DecoderAck.Scope scope;
    private H2ProvisionedOffer(String pin,String challenge,H2DecoderAck.Scope scope){this.pcPin=pin;this.challenge=challenge;this.scope=scope;}
    private static long decimal(String s){
        if(s.isEmpty()||s.length()>19||s.length()>1&&s.charAt(0)=='0')throw new IllegalArgumentException();
        long n=0;for(int i=0;i<s.length();i++){int d=s.charAt(i)-'0';if(d<0||d>9||n>(Long.MAX_VALUE-d)/10)throw new IllegalArgumentException();n=n*10+d;}return n;
    }
    private static int small(String s){long n=decimal(s);if(n>Integer.MAX_VALUE)throw new IllegalArgumentException();return (int)n;}
    private static long bits(String s){
        if(s.length()!=16)throw new IllegalArgumentException();long n=0;
        for(int i=0;i<16;i++){char c=s.charAt(i);int d=c>='0'&&c<='9'?c-'0':c>='a'&&c<='f'?c-'a'+10:-1;if(d<0)throw new IllegalArgumentException();n=(n<<4)|d;}return n;
    }
    static H2ProvisionedOffer parse(String raw,String locallySelectedPin){
        if(raw==null||raw.length()>256||H2PairingGate.pin(locallySelectedPin)==null)return null;
        String[] x=raw.split(":",-1);if(x.length!=10||!locallySelectedPin.equals(x[0]))return null;
        try{
            H2DecoderAck.Scope scope=new H2DecoderAck.Scope(decimal(x[2]),decimal(x[3]),bits(x[4]),decimal(x[5]),small(x[6]),small(x[7]),small(x[8]),small(x[9]));
            if(H2Wire.encode(new H2Wire.Record(H2Wire.Kind.OFFER,scope,0,0,null),x[1])==null)return null;
            return new H2ProvisionedOffer(x[0],x[1],scope);
        }catch(IllegalArgumentException unavailable){return null;}
    }
    byte[] pcPinBytes(){byte[] p=new byte[32];for(int i=0;i<32;i++)p[i]=(byte)Integer.parseInt(pcPin.substring(i*2,i*2+2),16);return p;}
}
