package com.vrfusion.tracker;

import java.io.IOException;
import java.io.InputStream;
import java.io.ByteArrayOutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.security.KeyStore;
import java.security.cert.X509Certificate;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import javax.net.ssl.KeyManager;
import javax.net.ssl.KeyManagerFactory;

/** Real JSSE mutual TLS over ephemeral loopback sockets. No Android device,
 * media decoder, external endpoint, persistence or user certificate store. */
public final class H2TlsChannelTest {
    private static final String PASSWORD="h2-test-fixture-only";
    private static final String CHALLENGE="0123456789abcdef0123456789abcdef";
    private static final H2DecoderAck.Scope SCOPE=new H2DecoderAck.Scope(1,2,-3,4,1,1440,720,90000);
    private static final H2DecoderAck.Output GEOMETRY=new H2DecoderAck.Output(1440,720,0,0,0,0,0);
    private static final byte[] KEY={0,0,0,1,0x67,0x42,0x55,0,0,1,0x68,0x42,0x55,0,0,1,0x65,(byte)0x80,0x55};
    private static final byte[] P={0,0,1,0x21,(byte)0x80,0x55};
    private static final InetAddress LOOP=InetAddress.getLoopbackAddress();
    private static void check(boolean ok){if(!ok)throw new AssertionError();}
    private static H2Wire.Record rec(H2Wire.Kind kind,long decoder,long ordinal){return new H2Wire.Record(kind,SCOPE,decoder,ordinal,kind==H2Wire.Kind.VISIBLE?GEOMETRY:null);}
    private static final class Identity {
        final KeyManager[] managers;final byte[] pin;final X509Certificate cert;
        Identity(Path path,String eku)throws Exception{
            Path exe=Paths.get(System.getProperty("java.home"),"bin",System.getProperty("os.name").startsWith("Windows")?"keytool.exe":"keytool");
            Process p=new ProcessBuilder(exe.toString(),"-genkeypair","-alias","fixture","-keyalg","RSA","-keysize","2048","-validity","1","-dname","CN=H2 synthetic test","-ext","BC=ca:false","-ext","KU=digitalSignature","-ext","EKU="+eku,"-storetype","PKCS12","-keystore",path.toString(),"-storepass",PASSWORD,"-keypass",PASSWORD,"-noprompt").redirectErrorStream(true).start();
            try{if(!p.waitFor(20,TimeUnit.SECONDS)||p.exitValue()!=0)throw new AssertionError("fixture keytool failed");}
            finally{p.destroyForcibly();p.getInputStream().close();}
            KeyStore store=KeyStore.getInstance("PKCS12");try(InputStream in=Files.newInputStream(path)){store.load(in,PASSWORD.toCharArray());}
            cert=(X509Certificate)store.getCertificate("fixture");pin=H2TlsChannel.pin(cert);
            KeyManagerFactory f=KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm());f.init(store,PASSWORD.toCharArray());managers=f.getKeyManagers();
        }
    }
    private static H2TlsChannel.Attempt attempt(H2TlsChannel.Role role,Identity local,byte[] remote,AtomicBoolean live)throws Exception{
        return new H2TlsChannel.Attempt(role,SCOPE,CHALLENGE,s->live.get()&&SCOPE.matches(s),local.managers,local.pin,remote);
    }
    private static ServerSocket listener()throws IOException{ServerSocket s=new ServerSocket();s.bind(new InetSocketAddress(LOOP,0));s.setSoTimeout(3000);return s;}
    private static Socket connect(ServerSocket listener)throws IOException{Socket s=new Socket();s.connect(new InetSocketAddress(LOOP,listener.getLocalPort()),1000);return s;}
    private static void good(ExecutorService pool,Identity pc,Identity phone)throws Exception{
        AtomicBoolean live=new AtomicBoolean(true);H2TlsChannel.Attempt a=attempt(H2TlsChannel.Role.PC,pc,phone.pin,live),b=attempt(H2TlsChannel.Role.PHONE,phone,pc.pin,live);
        try(ServerSocket s=listener()){
            Future<Boolean> receiver=pool.submit(()->{
                try(H2TlsChannel channel=b.open(s.accept())){
                    H2DecoderAck.VerifiedBinding binding=(scope,decoder)->live.get()&&scope.matches(SCOPE)&&(decoder==0||decoder==7);
                    H2DecoderAck gate=new H2DecoderAck();check(gate.arm(SCOPE,binding,10));
                    H2Wire.Record offer=channel.readControl();check(offer.kind==H2Wire.Kind.OFFER&&gate.accept(H2DecoderAck.Event.OFFER,binding,SCOPE,11,0,0,false,null));
                    check(gate.accept(H2DecoderAck.Event.CONFIGURED,binding,SCOPE,12,7,0,false,null));channel.writeControl(rec(H2Wire.Kind.CONFIGURED,7,0));
                    check(channel.readAu((ordinal,au,len,startup)->gate.accept(H2DecoderAck.Event.AU,binding,SCOPE,13,7,ordinal,startup,null)?11111:0));
                    long rendered=channel.released(11111,true);check(rendered==1&&gate.accept(H2DecoderAck.Event.VISIBLE,binding,SCOPE,14,7,rendered,false,GEOMETRY));
                    channel.writeControl(rec(H2Wire.Kind.VISIBLE,7,rendered));check(gate.accept(H2DecoderAck.Event.CHECK,binding,SCOPE,15,7,rendered,false,null));
                    check(channel.readAu((ordinal,au,len,startup)->gate.accept(H2DecoderAck.Event.AU,binding,SCOPE,16,7,ordinal,startup,null)?22222:0));check(channel.released(22222,false)==0);
                    channel.writeControl(rec(H2Wire.Kind.REVOKE,7,0));check(!channel.current());return true;
                }
            });
            try(H2TlsChannel sender=a.open(connect(s))){
                sender.writeControl(rec(H2Wire.Kind.OFFER,0,0));check(sender.readControl().kind==H2Wire.Kind.CONFIGURED);
                sender.writeAu(1,KEY);H2Wire.Record visible=sender.readControl();check(visible.kind==H2Wire.Kind.VISIBLE&&visible.ordinal==1);
                sender.writeAu(2,P);check(sender.readControl().kind==H2Wire.Kind.REVOKE&&!sender.current());
            }
            check(receiver.get(8,TimeUnit.SECONDS));
            try(Socket unused=connect(s)){try{a.open(unused);throw new AssertionError("attempt reused");}catch(IOException expected){check(unused.isClosed());}}
        }
    }
    private static void wrongPin(ExecutorService pool,Identity pc,Identity phone,boolean onPc)throws Exception{
        AtomicBoolean live=new AtomicBoolean(true);byte[] wrong=(onPc?phone.pin:pc.pin).clone();wrong[0]^=1;
        H2TlsChannel.Attempt a=attempt(H2TlsChannel.Role.PC,pc,onPc?wrong:phone.pin,live),b=attempt(H2TlsChannel.Role.PHONE,phone,onPc?pc.pin:wrong,live);
        try(ServerSocket s=listener()){
            Future<Boolean> receiver=pool.submit(()->{try(H2TlsChannel channel=b.open(s.accept())){channel.readControl();return false;}catch(IOException expected){return true;}});
            boolean refused=false;try(H2TlsChannel sender=a.open(connect(s))){sender.writeControl(rec(H2Wire.Kind.OFFER,0,0));sender.readControl();}catch(IOException expected){refused=true;}
            check(refused&&receiver.get(8,TimeUnit.SECONDS));
        }
    }
    private static void revoked(Identity pc,Identity phone)throws Exception{
        AtomicBoolean live=new AtomicBoolean(false);H2TlsChannel.Attempt a=attempt(H2TlsChannel.Role.PC,pc,phone.pin,live);
        try(ServerSocket s=listener();Socket connected=connect(s)){try{a.open(connected);throw new AssertionError("revoked owner");}catch(IOException expected){check(connected.isClosed());}}
        try{new H2TlsChannel.ExactPeer(pc.pin,H2TlsChannel.Role.PHONE).checkServerTrusted(new X509Certificate[]{pc.cert},"RSA");throw new AssertionError("wrong certificate role");}catch(java.security.cert.CertificateException expected){}
    }
    private static void uncorrelatedVisible(ExecutorService pool,Identity pc,Identity phone)throws Exception{
        AtomicBoolean live=new AtomicBoolean(true);H2TlsChannel.Attempt a=attempt(H2TlsChannel.Role.PC,pc,phone.pin,live),b=attempt(H2TlsChannel.Role.PHONE,phone,pc.pin,live);
        try(ServerSocket s=listener()){
            Future<Boolean> receiver=pool.submit(()->{try(H2TlsChannel c=b.open(s.accept())){c.readControl();c.writeControl(rec(H2Wire.Kind.CONFIGURED,7,0));c.readAu((n,buf,len,startup)->100);
                try{c.writeControl(rec(H2Wire.Kind.VISIBLE,7,1));return false;}catch(IOException expected){return !c.current();}}});
            try(H2TlsChannel c=a.open(connect(s))){c.writeControl(rec(H2Wire.Kind.OFFER,0,0));c.readControl();c.writeAu(1,KEY);
                try{c.readControl();throw new AssertionError("uncorrelated visible accepted");}catch(IOException expected){check(!c.current());}}
            check(receiver.get(8,TimeUnit.SECONDS));
        }
    }
    private static void startupLimit(ExecutorService pool,Identity pc,Identity phone)throws Exception{
        AtomicBoolean live=new AtomicBoolean(true);H2TlsChannel.Attempt a=attempt(H2TlsChannel.Role.PC,pc,phone.pin,live),b=attempt(H2TlsChannel.Role.PHONE,phone,pc.pin,live);
        try(ServerSocket s=listener()){
            Future<Boolean> receiver=pool.submit(()->{try(H2TlsChannel c=b.open(s.accept())){c.readControl();c.writeControl(rec(H2Wire.Kind.CONFIGURED,7,0));
                for(int i=1;i<=8;i++)check(c.readAu((n,buf,len,startup)->n*100));
                try{c.readAu((n,buf,len,startup)->{throw new AssertionError("ninth startup AU");});return false;}catch(IOException expected){return !c.current();}}});
            try(H2TlsChannel c=a.open(connect(s))){c.writeControl(rec(H2Wire.Kind.OFFER,0,0));c.readControl();for(int i=1;i<=8;i++)c.writeAu(i,i==1?KEY:P);
                try{c.writeAu(9,P);throw new AssertionError("ninth startup AU sent");}catch(IOException expected){check(!c.current());}}
            check(receiver.get(8,TimeUnit.SECONDS));
        }
    }
    private static void ownerRevocation(ExecutorService pool,Identity pc,Identity phone)throws Exception{
        AtomicBoolean pcLive=new AtomicBoolean(true),phoneLive=new AtomicBoolean(true);
        H2TlsChannel.Attempt a=attempt(H2TlsChannel.Role.PC,pc,phone.pin,pcLive),b=attempt(H2TlsChannel.Role.PHONE,phone,pc.pin,phoneLive);
        try(ServerSocket s=listener()){
            Future<Boolean> receiver=pool.submit(()->{try(H2TlsChannel c=b.open(s.accept())){c.readControl();c.writeControl(rec(H2Wire.Kind.CONFIGURED,7,0));
                try{c.readAu((n,buf,len,startup)->{throw new AssertionError("retired owner sent data");});return false;}catch(IOException expected){return !c.current();}}});
            try(H2TlsChannel c=a.open(connect(s))){c.writeControl(rec(H2Wire.Kind.OFFER,0,0));c.readControl();pcLive.set(false);check(!c.current());pcLive.set(true);check(!c.current());
                try{c.writeAu(1,KEY);throw new AssertionError("owner resurrected");}catch(IOException expected){check(!c.current());}}
            check(receiver.get(8,TimeUnit.SECONDS));
        }
    }
    private static String hex(byte[] data){StringBuilder s=new StringBuilder();for(byte b:data){s.append(Character.forDigit((b>>>4)&15,16)).append(Character.forDigit(b&15,16));}return s.toString();}
    private static byte[] readPublicPin()throws IOException{
        ByteArrayOutputStream bytes=new ByteArrayOutputStream();for(int i=0;i<71;i++){int b=System.in.read();if(b==-1)throw new IOException("truncated fixture pin");if(b=='\n')break;bytes.write(b);}
        String s=new String(bytes.toByteArray(),java.nio.charset.StandardCharsets.US_ASCII);if(s.length()!=70||!s.startsWith("PCPIN "))throw new IOException("invalid fixture pin");byte[] pin=new byte[32];for(int i=0;i<32;i++){int a=Character.digit(s.charAt(6+i*2),16),b=Character.digit(s.charAt(7+i*2),16);if(a<0||b<0)throw new IOException("invalid fixture pin");pin[i]=(byte)(a*16+b);}return pin;
    }
    /** Cross-engine fixture ONLY. Public DER and pin on the test process pipe;
     * no real device identity or private key leaves the fixture. */
    private static void rustPeer(Path phonePath)throws Exception{
        Identity phone=new Identity(phonePath,"serverAuth");AtomicBoolean live=new AtomicBoolean(true);
        try(H2LoopbackEndpoint endpoint=H2LoopbackEndpoint.bind(live::get,15000L)){
            System.out.println("READY "+endpoint.port()+" "+hex(phone.cert.getEncoded())+" "+hex(phone.pin));System.out.flush();
            byte[] pcPin=readPublicPin();H2TlsChannel.Attempt b=new H2TlsChannel.Attempt(H2TlsChannel.Role.PHONE,SCOPE,CHALLENGE,s->endpoint.current()&&SCOPE.matches(s),phone.managers,phone.pin,pcPin);
            try(H2TlsChannel c=endpoint.open(b)){
                check(c.readControl().kind==H2Wire.Kind.OFFER);c.writeControl(rec(H2Wire.Kind.CONFIGURED,7,0));
                check(c.readAu((n,buf,len,startup)->{check(n==1&&startup&&java.util.Arrays.equals(buf,KEY));return 100;}));
                check(c.released(100,true)==1);c.writeControl(rec(H2Wire.Kind.VISIBLE,7,1));
                check(c.readAu((n,buf,len,startup)->{check(n==2&&!startup&&java.util.Arrays.equals(buf,P));return 200;}));check(c.released(200,false)==0);
                c.writeControl(rec(H2Wire.Kind.REVOKE,7,0));check(!c.current());
            }
            System.out.println("H2_JAVA_RUST_TLS_PASS");
        }
    }
    public static void main(String[] args)throws Exception{
        Path dir=Files.createTempDirectory("vrfusion-h2-tls-fixtures-");Path pcPath=dir.resolve("pc.p12"),phonePath=dir.resolve("phone.p12");ExecutorService pool=Executors.newSingleThreadExecutor();
        try{if(args.length==1&&"--rust-peer".equals(args[0])){rustPeer(phonePath);return;}Identity pc=new Identity(pcPath,"clientAuth"),phone=new Identity(phonePath,"serverAuth");good(pool,pc,phone);wrongPin(pool,pc,phone,true);wrongPin(pool,pc,phone,false);revoked(pc,phone);uncorrelatedVisible(pool,pc,phone);startupLimit(pool,pc,phone);ownerRevocation(pool,pc,phone);System.out.println("H2_TLS_JSSE_PASS mutual pin / encrypted H2V1 + H2A1 / revoke / pin substitution / one-use / startup8 / exact release / owner ABA");}
        finally{pool.shutdownNow();pool.awaitTermination(8,TimeUnit.SECONDS);Files.deleteIfExists(pcPath);Files.deleteIfExists(phonePath);Files.deleteIfExists(dir);}
    }
}
