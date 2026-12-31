package com.vrfusion.tracker;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.List;

public final class H2WireTest {
    private static final String CHALLENGE="0123456789abcdef0123456789abcdef";
    private static final H2DecoderAck.Scope INTENT=new H2DecoderAck.Scope(7,9,0x8000000000000001L,11,2,1440,720,90000);
    public static void main(String[] args)throws Exception{
        List<String> rows=Files.readAllLines(Paths.get(args.length==1?args[0]:"tests/fixtures/h2_wire.tsv"),StandardCharsets.US_ASCII);
        if(rows.size()!=26||!rows.get(0).equals("valid\tline"))throw new AssertionError("fixture shape");
        int accepted=0;
        for(int i=1;i<rows.size();i++){
            String[] row=rows.get(i).split("\t",-1);if(row.length!=2)throw new AssertionError("fixture row");
            String line=row[1]+"\n";H2Wire.Record r=H2Wire.parse(line,CHALLENGE,INTENT);
            if((r!=null)!=row[0].equals("1"))throw new AssertionError("fixture row "+i);
            if(r!=null){accepted++;if(!line.equals(H2Wire.encode(r,CHALLENGE)))throw new AssertionError("round trip "+i);}
        }
        String good=rows.get(1).split("\t",-1)[1]+"\n";
        // A byte stream adapter must present precisely one complete line.
        for(String bad:new String[]{good.substring(0,good.length()-1),good+good,good.replace("\n","\r\n"),
                good.replace("OFFER ","OFFER  "),good.replace(" 7 ","\t7 "),good.replace(" 7 "," \uFF17 "),good+"x"}){
            if(H2Wire.parse(bad,CHALLENGE,INTENT)!=null)throw new AssertionError("framing");
        }
        if(H2Wire.parse(good,CHALLENGE,null)!=null||H2Wire.parse(good,CHALLENGE.toUpperCase(java.util.Locale.ROOT),INTENT)!=null)
            throw new AssertionError("external attempt");
        H2Wire.Record forged=new H2Wire.Record(H2Wire.Kind.OFFER,INTENT,5,0,null);
        if(H2Wire.encode(forged,CHALLENGE)!=null||accepted!=6)throw new AssertionError("local shape");
        // Parsing is not authority: the independently owned state machine
        // still needs exact local admission, a matching output and one check.
        H2DecoderAck.VerifiedBinding owner=(scope,decoder)->scope.matches(INTENT)&&(decoder==0||decoder==5);
        H2DecoderAck machine=new H2DecoderAck();
        if(!machine.arm(INTENT,owner,10))throw new AssertionError("arm");
        H2Wire.Record offer=H2Wire.parse(good,CHALLENGE,INTENT);
        H2Wire.Record configured=H2Wire.parse(rows.get(2).split("\t",-1)[1]+"\n",CHALLENGE,INTENT);
        H2Wire.Record visible=H2Wire.parse(rows.get(3).split("\t",-1)[1]+"\n",CHALLENGE,INTENT);
        if(!machine.accept(H2DecoderAck.Event.OFFER,owner,offer.scope,11,offer.decoder,0,false,null)
                ||!machine.accept(H2DecoderAck.Event.CONFIGURED,owner,configured.scope,12,configured.decoder,0,false,null)
                ||machine.accept(H2DecoderAck.Event.VISIBLE,owner,visible.scope,13,visible.decoder,visible.ordinal,false,visible.output)
                ||!machine.accept(H2DecoderAck.Event.AU,owner,INTENT,14,5,1,true,null)
                ||!machine.accept(H2DecoderAck.Event.VISIBLE,owner,visible.scope,15,visible.decoder,visible.ordinal,false,visible.output)
                ||!machine.accept(H2DecoderAck.Event.CHECK,owner,INTENT,16,5,1,false,null)
                ||machine.accept(H2DecoderAck.Event.CHECK,owner,INTENT,17,5,1,false,null))throw new AssertionError("local gate");
        H2Wire.Record revoke=H2Wire.parse(rows.get(6).split("\t",-1)[1]+"\n",CHALLENGE,INTENT);
        if(machine.accept(H2DecoderAck.Event.REVOKE,owner,revoke.scope,18,revoke.decoder,0,false,null)
                ||machine.state()!=H2DecoderAck.Phase.RETIRED)throw new AssertionError("revocation");
        System.out.println("H2_WIRE_JAVA_PASS "+(rows.size()-1)+" cases");
    }
}
