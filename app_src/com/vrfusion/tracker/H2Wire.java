package com.vrfusion.tracker;

/** Candidate-only H2 control record codec for a separately negotiated channel.
 * Never probe legacy Annex-B for these bytes. A challenge is correlation,
 * not authentication; the external verified binding is still mandatory. */
final class H2Wire {
    static final int MAX_LINE_BYTES=256;
    enum Kind { OFFER, CONFIGURED, VISIBLE, REVOKE }
    static final class Record {
        final Kind kind;
        final H2DecoderAck.Scope scope;
        final long decoder,ordinal;
        final H2DecoderAck.Output output;
        Record(Kind kind,H2DecoderAck.Scope scope,long decoder,long ordinal,H2DecoderAck.Output output){
            this.kind=kind;this.scope=scope;this.decoder=decoder;this.ordinal=ordinal;this.output=output;
        }
    }
    private H2Wire(){}
    private static boolean hex(String raw,int n){
        if(raw==null||raw.length()!=n)return false;
        boolean nonzero=false;
        for(int i=0;i<n;i++){
            char c=raw.charAt(i);if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return false;
            nonzero|=c!='0';
        }
        return nonzero;
    }
    private static long decimal(String raw){
        if(raw.isEmpty()||(raw.length()>1&&raw.charAt(0)=='0'))throw new IllegalArgumentException();
        long value=0;
        for(int i=0;i<raw.length();i++){
            int d=raw.charAt(i)-'0';if(d<0||d>9||value>(Long.MAX_VALUE-d)/10)throw new IllegalArgumentException();
            value=value*10+d;
        }
        return value;
    }
    private static int small(String raw){long value=decimal(raw);if(value>Integer.MAX_VALUE)throw new IllegalArgumentException();return (int)value;}
    // Canonical sixteen-hex representation preserves all 64 bits, including
    // the sign bit, without requiring newer Android unsigned-number APIs.
    private static long generation(String raw){
        long bits=0;for(int i=0;i<raw.length();i++){
            char c=raw.charAt(i);bits=(bits<<4)|(c<='9'?c-'0':c-'a'+10);
        }
        return bits;
    }
    private static boolean valid(Record r){
        if(r==null||r.kind==null||r.scope==null||!r.scope.valid()||r.decoder<0||r.ordinal<0)return false;
        switch(r.kind){
            case OFFER:return r.decoder==0&&r.ordinal==0&&r.output==null;
            case CONFIGURED:return r.decoder>0&&r.ordinal==0&&r.output==null;
            case REVOKE:return r.ordinal==0&&r.output==null;
            case VISIBLE:return r.decoder>0&&r.ordinal>0&&r.output!=null&&r.output.width>0&&r.output.height>0
                    &&r.output.width<=4096&&r.output.height<=4096&&r.output.matches(r.scope);
            default:return false;
        }
    }
    /** One complete LF-delimited ASCII record; expected scope and challenge
     * come from the already selected attempt, never from untrusted input. */
    static Record parse(String line,String challenge,H2DecoderAck.Scope expected){
        if(!hex(challenge,32)||expected==null||!expected.valid()||line==null||line.length()<2
                ||line.length()>MAX_LINE_BYTES||line.charAt(line.length()-1)!='\n')return null;
        for(int i=0;i<line.length()-1;i++){char c=line.charAt(i);if(c<0x20||c>0x7e)return null;}
        String[] f=line.substring(0,line.length()-1).split(" ",-1);
        if(f.length<11||!"H2V1".equals(f[0])||!challenge.equals(f[2])||!hex(f[5],16))return null;
        try{
            Kind kind=Kind.valueOf(f[1]);
            int count=kind==Kind.OFFER?11:kind==Kind.VISIBLE?20:12;
            if(f.length!=count)return null;
            H2DecoderAck.Scope s=new H2DecoderAck.Scope(decimal(f[3]),decimal(f[4]),generation(f[5]),
                    decimal(f[6]),small(f[7]),small(f[8]),small(f[9]),small(f[10]));
            if(!expected.matches(s))return null;
            long decoder=count>11?decimal(f[11]):0,ordinal=count==20?decimal(f[12]):0;
            H2DecoderAck.Output o=count==20?new H2DecoderAck.Output(small(f[13]),small(f[14]),small(f[15]),small(f[16]),small(f[17]),small(f[18]),small(f[19])):null;
            Record r=new Record(kind,s,decoder,ordinal,o);return valid(r)?r:null;
        }catch(IllegalArgumentException invalid){return null;}
    }
    static String encode(Record r,String challenge){
        if(!hex(challenge,32)||!valid(r))return null;
        H2DecoderAck.Scope s=r.scope;
        String gen=Long.toHexString(s.generation);
        StringBuilder b=new StringBuilder("H2V1 ").append(r.kind.name()).append(' ').append(challenge)
                .append(' ').append(s.attempt).append(' ').append(s.revision).append(' ');
        for(int i=gen.length();i<16;i++)b.append('0');
        b.append(gen).append(' ').append(s.epoch).append(' ').append(s.codec).append(' ').append(s.width)
                .append(' ').append(s.height).append(' ').append(s.fpsMilli);
        if(r.kind!=Kind.OFFER)b.append(' ').append(r.decoder);
        if(r.kind==Kind.VISIBLE){H2DecoderAck.Output o=r.output;
            b.append(' ').append(r.ordinal).append(' ').append(o.width).append(' ').append(o.height).append(' ').append(o.cropMask)
                    .append(' ').append(o.left).append(' ').append(o.top).append(' ').append(o.right).append(' ').append(o.bottom);}
        b.append('\n');return b.length()<=MAX_LINE_BYTES?b.toString():null;
    }
}
