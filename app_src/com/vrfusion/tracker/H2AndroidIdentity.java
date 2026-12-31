package com.vrfusion.tracker;

import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import java.math.BigInteger;
import java.net.Socket;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.Principal;
import java.security.PrivateKey;
import java.security.cert.X509Certificate;
import java.security.spec.ECGenParameterSpec;
import java.util.Date;
import java.util.Enumeration;
import java.util.UUID;
import javax.net.ssl.SSLEngine;
import javax.net.ssl.X509ExtendedKeyManager;
import javax.security.auth.x500.X500Principal;

/** One non-exportable app-owned key. No system trust changes or key export.
 * All store operations are serialized by H2AndroidPairing's worker. */
final class H2AndroidIdentity implements AutoCloseable {
    private static final String PREFIX="vrfusion.h2.ephemeral.";
    final X509Certificate leaf;
    private final KeyStore store;
    private final String alias;
    private PrivateKey key;

    private H2AndroidIdentity(KeyStore store,String alias,PrivateKey key,X509Certificate leaf){
        this.store=store;this.alias=alias;this.key=key;this.leaf=leaf;
    }
    static H2AndroidIdentity create() throws Exception {
        KeyStore store=KeyStore.getInstance("AndroidKeyStore");store.load(null);
        // Only our exact dedicated namespace. The worker serializes creation
        // and retirement; no active key is ever swept by a second gesture.
        Enumeration<String> aliases=store.aliases();
        while(aliases.hasMoreElements()){
            String name=aliases.nextElement();
            if(name.startsWith(PREFIX)&&name.substring(PREFIX.length()).matches("[0-9a-f]{32}"))store.deleteEntry(name);
        }
        String alias=PREFIX+UUID.randomUUID().toString().replace("-","");
        long now=System.currentTimeMillis();boolean ok=false;
        try{
            KeyPairGenerator generator=KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC,"AndroidKeyStore");
            generator.initialize(new KeyGenParameterSpec.Builder(alias,KeyProperties.PURPOSE_SIGN|KeyProperties.PURPOSE_VERIFY)
                    .setAlgorithmParameterSpec(new ECGenParameterSpec("secp256r1"))
                    .setDigests(KeyProperties.DIGEST_NONE,KeyProperties.DIGEST_SHA256)
                    .setCertificateSubject(new X500Principal("CN=VRFusion H2 phone"))
                    .setCertificateSerialNumber(BigInteger.ONE)
                    .setCertificateNotBefore(new Date(now-60_000L))
                    .setCertificateNotAfter(new Date(now+300_000L)).build());
            generator.generateKeyPair();
            X509Certificate cert=(X509Certificate)store.getCertificate(alias);
            PrivateKey key=(PrivateKey)store.getKey(alias,null);
            if(cert==null||key==null||key.getEncoded()!=null)throw new IllegalStateException("H2 identity unavailable");
            cert.checkValidity();cert.verify(cert.getPublicKey());
            if(cert.getBasicConstraints()!=-1)throw new IllegalStateException("H2 identity not leaf");
            H2AndroidIdentity result=new H2AndroidIdentity(store,alias,key,cert);ok=true;return result;
        }finally{if(!ok)store.deleteEntry(alias);}
    }
    /** Only the selected server identity is offered. Never enumerate unrelated keys. */
    X509ExtendedKeyManager manager(){return new X509ExtendedKeyManager(){
        private boolean ec(String type){return "EC".equals(type)||"EC_EC".equals(type);}
        @Override public String[] getClientAliases(String type,Principal[] issuers){return null;}
        @Override public String chooseClientAlias(String[] types,Principal[] issuers,Socket socket){return null;}
        @Override public String[] getServerAliases(String type,Principal[] issuers){return ec(type)&&live()?new String[]{alias}:null;}
        @Override public String chooseServerAlias(String type,Principal[] issuers,Socket socket){return ec(type)&&live()?alias:null;}
        @Override public String chooseEngineServerAlias(String type,Principal[] issuers,SSLEngine engine){return ec(type)&&live()?alias:null;}
        @Override public X509Certificate[] getCertificateChain(String selected){return alias.equals(selected)&&live()?new X509Certificate[]{leaf}:null;}
        @Override public PrivateKey getPrivateKey(String selected){synchronized(H2AndroidIdentity.this){return alias.equals(selected)?key:null;}}
    };}
    private synchronized boolean live(){return key!=null;}
    @Override public synchronized void close() throws Exception {
        key=null;store.deleteEntry(alias);
    }
}
