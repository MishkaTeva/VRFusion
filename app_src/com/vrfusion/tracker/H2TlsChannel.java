package com.vrfusion.tracker;

import java.io.ByteArrayOutputStream;
import java.io.Closeable;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.PublicKey;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;
import java.security.cert.Certificate;
import java.security.interfaces.ECPublicKey;
import java.security.interfaces.RSAPublicKey;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;
import javax.net.ssl.KeyManager;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLHandshakeException;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;

/** Dedicated H2 TLS transport implementation. An explicitly selected, trusted
 * out-of-band owner must supply the fresh expected certificate pin and scope.
 * No provider registration, default trust, listener, ADB command, automatic
 * retry, device identity claim or legacy video dispatch is added here. */
final class H2TlsChannel implements Closeable {
    enum Role { PC, PHONE }
    interface Lifetime { boolean current(H2DecoderAck.Scope scope); }
    private static final int TIMEOUT_MS=2000;
    private final SSLSocket socket;
    private final Role role;
    private final H2DecoderAck.Scope scope;
    private final String challenge;
    private final Lifetime owner;
    private final DeadlineInput in;
    private final OutputStream out;
    private final AtomicBoolean retired=new AtomicBoolean();
    private H2AuFrame.Reader reader;
    private boolean offered,configured,visibleSeen;
    private long decoder,ordinal,pendingVisible,lastVisible;

    private H2TlsChannel(SSLSocket socket,Role role,H2DecoderAck.Scope scope,String challenge,Lifetime owner)throws IOException{
        this.socket=socket;this.role=role;this.scope=scope;this.challenge=challenge;this.owner=owner;
        in=new DeadlineInput(socket);out=socket.getOutputStream();
    }
    /** A peer cannot extend a record indefinitely by delivering one byte at a
     * time. A controller still closes the socket on owner/handshake expiry. */
    private static final class DeadlineInput extends InputStream {
        private final SSLSocket socket;private final InputStream input;private long deadline;
        DeadlineInput(SSLSocket socket)throws IOException{this.socket=socket;input=socket.getInputStream();}
        void begin(){deadline=System.nanoTime()+TIMEOUT_MS*1_000_000L;}
        private void remaining()throws IOException{long left=deadline-System.nanoTime();if(left<=0)throw new SocketTimeoutException("H2 record deadline");socket.setSoTimeout((int)Math.max(1,(left+999_999L)/1_000_000L));}
        @Override public int read()throws IOException{remaining();return input.read();}
        @Override public int read(byte[] b,int at,int len)throws IOException{remaining();return input.read(b,at,len);}
    }
    static byte[] pin(X509Certificate certificate)throws GeneralSecurityException{
        return MessageDigest.getInstance("SHA-256").digest(certificate.getEncoded());
    }
    private static boolean current(Lifetime owner,H2DecoderAck.Scope scope){
        try{return owner.current(scope);}catch(RuntimeException unavailable){return false;}
    }
    private static boolean allowedCipher(String suite){
        return "TLS_AES_128_GCM_SHA256".equals(suite)||"TLS_AES_256_GCM_SHA384".equals(suite)||"TLS_CHACHA20_POLY1305_SHA256".equals(suite)||
                "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256".equals(suite)||"TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384".equals(suite)||
                "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256".equals(suite)||"TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384".equals(suite)||
                "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256".equals(suite)||"TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256".equals(suite);
    }
    /** A pin authenticates the exact ephemeral leaf and TLS proves possession.
     * The pin itself must come from the trusted selected peer, not the socket.
     * This deliberately does not enable public CA or hostname fallback. */
    static final class ExactPeer implements X509TrustManager {
        private final byte[] expected;
        private final Role peer;
        ExactPeer(byte[] expected,Role peer){
            if(expected==null||expected.length!=32||peer==null)throw new IllegalArgumentException();
            boolean nonzero=false;for(byte b:expected)nonzero|=b!=0;if(!nonzero)throw new IllegalArgumentException();
            this.expected=expected.clone();this.peer=peer;
        }
        private void check(X509Certificate[] chain,String authType,Role supplied)throws CertificateException{
            if(supplied!=peer||chain==null||chain.length!=1||chain[0]==null||authType==null||authType.isEmpty())throw new CertificateException("unselected peer");
            try{
                X509Certificate c=chain[0];
                if(!MessageDigest.isEqual(expected,pin(c)))throw new CertificateException("unselected peer");
                c.checkValidity();
                if(c.getBasicConstraints()!=-1||!c.getSubjectX500Principal().equals(c.getIssuerX500Principal()))throw new CertificateException("invalid leaf identity");
                c.verify(c.getPublicKey());
                PublicKey key=c.getPublicKey();
                if(key instanceof RSAPublicKey){if(((RSAPublicKey)key).getModulus().bitLength()<2048)throw new CertificateException("weak peer key");}
                else if(key instanceof ECPublicKey){if(((ECPublicKey)key).getParams().getCurve().getField().getFieldSize()<256)throw new CertificateException("weak peer key");}
                else throw new CertificateException("unsupported peer key");
                boolean[] usage=c.getKeyUsage();if(usage!=null&&(usage.length==0||!usage[0]))throw new CertificateException("wrong key usage");
                List<String> eku=c.getExtendedKeyUsage();String oid=supplied==Role.PC?"1.3.6.1.5.5.7.3.2":"1.3.6.1.5.5.7.3.1";
                if(eku!=null&&!eku.contains(oid))throw new CertificateException("wrong peer role");
            }catch(CertificateException e){throw e;}catch(GeneralSecurityException|RuntimeException e){throw new CertificateException("invalid leaf identity",e);}
        }
        @Override public void checkClientTrusted(X509Certificate[] c,String a)throws CertificateException{check(c,a,Role.PC);}
        @Override public void checkServerTrusted(X509Certificate[] c,String a)throws CertificateException{check(c,a,Role.PHONE);}
        @Override public X509Certificate[] getAcceptedIssuers(){return new X509Certificate[0];}
    }

    /** One context and one handshake per attempt; cannot reconnect using an
     * old challenge or session cache. The caller owns the connected socket
     * (e.g. exact selected ADB-forwarded loopback) and closes it on revocation. */
    static final class Attempt {
        private final Role role;
        private final H2DecoderAck.Scope scope;
        private final String challenge;
        private final Lifetime owner;
        private final SSLContext context;
        private final ExactPeer peer;
        private final byte[] localPin;
        private final AtomicBoolean consumed=new AtomicBoolean();
        Attempt(Role role,H2DecoderAck.Scope scope,String challenge,Lifetime owner,KeyManager[] identity,byte[] localPin,byte[] peerPin)throws GeneralSecurityException{
            if(role==null||scope==null||!scope.valid()||owner==null||identity==null||identity.length==0||
                    H2Wire.encode(new H2Wire.Record(H2Wire.Kind.OFFER,scope,0,0,null),challenge)==null)throw new IllegalArgumentException();
            this.role=role;this.scope=scope;this.challenge=challenge;this.owner=owner;
            if(localPin==null||localPin.length!=32||peerPin==null||MessageDigest.isEqual(localPin,peerPin))throw new IllegalArgumentException();
            this.localPin=localPin.clone();
            context=SSLContext.getInstance("TLS");peer=new ExactPeer(peerPin,role==Role.PC?Role.PHONE:Role.PC);
            context.init(identity.clone(),new TrustManager[]{peer},null);
        }
        H2TlsChannel open(Socket connected)throws IOException{
            if(connected==null)throw new IllegalArgumentException();
            SSLSocket tls=null;boolean success=false;
            try{
                if(!consumed.compareAndSet(false,true)||!connected.isConnected()||connected.isClosed()||!current(owner,scope))throw new SSLHandshakeException("retired H2 attempt");
                // Constant label, no DNS lookup or route selection: the caller
                // already opened the exact socket. No trust-store fallback.
                tls=(SSLSocket)context.getSocketFactory().createSocket(connected,"h2.selected",connected.getPort(),true);
                tls.setUseClientMode(role==Role.PC);
                if(role==Role.PHONE)tls.setNeedClientAuth(true);
                List<String> protocols=new ArrayList<>();for(String p:tls.getSupportedProtocols())if("TLSv1.2".equals(p)||"TLSv1.3".equals(p))protocols.add(p);
                if(protocols.isEmpty())throw new SSLHandshakeException("TLS 1.2 unavailable");
                List<String> suites=new ArrayList<>();for(String s:tls.getSupportedCipherSuites())if(allowedCipher(s))suites.add(s);
                if(suites.isEmpty())throw new SSLHandshakeException("no permitted cipher suites");
                tls.setEnabledProtocols(protocols.toArray(new String[0]));tls.setEnabledCipherSuites(suites.toArray(new String[0]));tls.setSoTimeout(TIMEOUT_MS);
                tls.startHandshake();
                // Even if a provider unexpectedly resumed a session, require a
                // real peer certificate and the exact still-current owner.
                String protocol=tls.getSession().getProtocol();
                Certificate[] remote=tls.getSession().getPeerCertificates(),local=tls.getSession().getLocalCertificates();
                if(!"TLSv1.2".equals(protocol)&&!"TLSv1.3".equals(protocol)||!allowedCipher(tls.getSession().getCipherSuite())||remote.length!=1||!(remote[0] instanceof X509Certificate)||local==null||local.length!=1||!(local[0] instanceof X509Certificate)||!current(owner,scope))throw new SSLHandshakeException("retired H2 attempt");
                try{peer.check(new X509Certificate[]{(X509Certificate)remote[0]},"TLS",role==Role.PC?Role.PHONE:Role.PC);if(!MessageDigest.isEqual(localPin,pin((X509Certificate)local[0])))throw new CertificateException("unselected local identity");}
                catch(GeneralSecurityException e){throw new SSLHandshakeException("unselected H2 identity");}
                H2TlsChannel result=new H2TlsChannel(tls,role,scope,challenge,owner);success=true;return result;
            }finally{if(!success){try{if(tls!=null)tls.close();else connected.close();}catch(IOException ignored){}}}
        }
    }
    boolean current(){
        if(retired.get())return false;
        if(current(owner,scope)&&!socket.isClosed())return true;
        // Once revocation has been observed, a later identical route or
        // restored caller state must never resurrect this TLS lifetime.
        try{close();}catch(IOException ignored){}return false;
    }
    private void requireCurrent()throws IOException{if(!current())throw new IOException("retired H2 channel");}
    private IOException fail() {try{close();}catch(IOException ignored){}return new IOException("invalid H2 channel record");}
    private boolean controlAllowed(H2Wire.Record r,boolean sending){
        if(r==null||r.scope==null||!scope.matches(r.scope))return false;
        boolean pc=sending?role==Role.PC:role==Role.PHONE;
        // PC -> phone: exactly one OFFER, then complete AUs only. Revocation
        // after that boundary is closing TLS, never ambiguous in-band sniffing.
        if(pc)return !offered&&r.kind==H2Wire.Kind.OFFER;
        if(!offered)return false;
        if(r.kind==H2Wire.Kind.REVOKE)return r.decoder==decoder;
        if(r.kind==H2Wire.Kind.CONFIGURED)return !configured&&r.decoder>0;
        return configured&&r.kind==H2Wire.Kind.VISIBLE&&r.decoder==decoder&&r.ordinal>lastVisible&&r.ordinal<=ordinal&&
                (!sending||pendingVisible==r.ordinal);
    }
    private void record(H2Wire.Record r)throws IOException{
        if(r.kind==H2Wire.Kind.OFFER)offered=true;
        else if(r.kind==H2Wire.Kind.CONFIGURED){configured=true;decoder=r.decoder;if(role==Role.PHONE)reader=new H2AuFrame.Reader(scope.codec,in);}
        else if(r.kind==H2Wire.Kind.VISIBLE){lastVisible=r.ordinal;visibleSeen=true;pendingVisible=0;}
        else if(r.kind==H2Wire.Kind.REVOKE)close();
    }
    // Serialized on each endpoint's owner thread; a coordinator may close
    // the socket concurrently on revocation, never write from another owner.
    void writeControl(H2Wire.Record r)throws IOException{
        boolean ok=false;try{
            requireCurrent();if(!controlAllowed(r,true))throw fail();
            String line=H2Wire.encode(r,challenge);if(line==null)throw fail();
            out.write(line.getBytes(StandardCharsets.US_ASCII));out.flush();requireCurrent();record(r);ok=true;
        }finally{if(!ok)close();}
    }
    H2Wire.Record readControl()throws IOException{
        boolean ok=false;try{
            requireCurrent();if(role==Role.PHONE&&offered)throw fail();in.begin();
            ByteArrayOutputStream bytes=new ByteArrayOutputStream(H2Wire.MAX_LINE_BYTES);
            for(int i=0;i<H2Wire.MAX_LINE_BYTES;i++){
                int b=in.read();if(b<0||b!=10&&(b<32||b>126))throw fail();bytes.write(b);
                if(b==10){requireCurrent();H2Wire.Record r=H2Wire.parse(new String(bytes.toByteArray(),StandardCharsets.US_ASCII),challenge,scope);
                    if(!controlAllowed(r,false))throw fail();record(r);ok=true;return r;}
            }
            throw fail();
        }finally{if(!ok)close();}
    }
    /** PC-side framed send for actual TLS interoperability. Admission/lease
     * checks still belong to the separate decoder ACK owner. */
    void writeAu(long next,byte[] au)throws IOException{
        boolean ok=false;try{
            requireCurrent();if(role!=Role.PC||!configured||!visibleSeen&&ordinal>=8||ordinal==Long.MAX_VALUE||next!=ordinal+1||au==null||!H2AuFrame.validPayload(scope.codec,au,au.length,ordinal==0))throw fail();
            byte[] h=new byte[H2AuFrame.HEADER_BYTES];h[0]='H';h[1]='2';h[2]='A';h[3]='1';
            for(int i=0;i<4;i++)h[4+i]=(byte)(au.length>>>(24-8*i));for(int i=0;i<8;i++)h[8+i]=(byte)(next>>>(56-8*i));
            out.write(h);out.write(au);out.flush();requireCurrent();ordinal=next;ok=true;
        }finally{if(!ok)close();}
    }
    boolean readAu(H2AuFrame.Submit submit)throws IOException{
        boolean ok=false;try{
            requireCurrent();if(role!=Role.PHONE||reader==null||submit==null||!visibleSeen&&ordinal>=8||ordinal==Long.MAX_VALUE)throw fail();in.begin();
            if(!reader.next((n,a,l,s)->current()?submit.complete(n,a,l,s):0)||!current())throw fail();
            ordinal++;ok=true;return true;
        }finally{if(!ok)close();}
    }
    long released(long pts,boolean rendered)throws IOException{
        boolean ok=false;try{requireCurrent();if(reader==null)throw fail();long result=reader.released(pts,rendered);if(reader.retired()||!current())throw fail();pendingVisible=result>lastVisible?result:0;ok=true;return result;}finally{if(!ok)close();}
    }
    @Override public void close()throws IOException{
        if(retired.compareAndSet(false,true)){socket.close();}
    }
}
