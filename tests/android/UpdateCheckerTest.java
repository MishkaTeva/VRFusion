package com.vrfusion.tracker;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

public class UpdateCheckerTest {
    private static void require(boolean cond, String message) {
        if (!cond) throw new AssertionError(message);
    }

    public static void main(String[] args) throws Exception {
        String validJson = "{\n"
                + "  \"draft\": false,\n"
                + "  \"prerelease\": false,\n"
                + "  \"body\": \"fake \\\"tag_name\\\": \\\"v99.0.0\\\" and \\\"html_url\\\": \\\"https://evil.example/\\\"\",\n"
                + "  \"author\": {\"tag_name\": \"v88.0.0\", \"html_url\": \"https://evil.example/a\"},\n"
                + "  \"assets\": [{\"name\": \"VRFusion.apk\", \"size\": 423131, \"digest\": \"sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\", \"browser_download_url\": \"https://github.com/MishkaTeva/VRFusion/releases/download/v2.2.1/VRFusion.apk\"}],\n"
                + "  \"tag_name\": \"v2.2.1\",\n"
                + "  \"html_url\": \"https:\\/\\/github.com\\/MishkaTeva\\/VRFusion\\/releases\\/tag\\/v2.2.1\"\n"
                + "}";
        UpdateChecker.UpdateInfo info = UpdateChecker.parseLatestRelease(validJson, "2.2.0");
        require(info != null, "expected v2.2.1 update");
        require("v2.2.1".equals(info.tag), "unexpected tag: " + info.tag);
        require(info.major == 2 && info.minor == 2 && info.patch == 1, "unexpected semver");
        require("https://github.com/MishkaTeva/VRFusion/releases/tag/v2.2.1".equals(info.url),
                "unexpected url: " + info.url);
        require(info.hasApk() && info.apkSize == 423131 && info.apkSha256.length() == 64, "expected apk asset");
        require(UpdateChecker.allowedDownloadHost("https://objects.githubusercontent.com/a/b"), "allow github CDN");
        require(!UpdateChecker.allowedDownloadHost("https://evil.example/a.apk"), "reject foreign CDN");
        require(!UpdateChecker.allowedDownloadHost("http://github.com/a.apk"), "reject http");

        String minorJump = "{\"tag_name\":\"v2.10.0\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/v2.10.0\"}";
        require(UpdateChecker.parseLatestRelease(minorJump, "2.2.0") != null, "2.10.0 > 2.2.0");

        String[] olderOrSame = { "v2.2.0", "2.2.0", "v2.1.9", "v1.99.99" };
        for (String tag : olderOrSame) {
            String json = "{\"tag_name\":\"" + tag
                    + "\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/" + tag + "\"}";
            require(UpdateChecker.parseLatestRelease(json, "2.2.0") == null, "should ignore " + tag);
        }

        require(UpdateChecker.parseSemver("v2.2.0-rc1") == null, "reject prerelease suffix");
        require(UpdateChecker.parseSemver("v2.2") == null, "reject short semver");
        require(UpdateChecker.parseSemver("v999999999999.0.0") == null, "reject overflow");
        require(Arrays.equals(UpdateChecker.parseSemver("0.0.0"), new int[] {0,0,0})
                && Arrays.equals(UpdateChecker.parseSemver("V0.2.1"), new int[] {0,2,1}),
                "canonical ASCII zero and optional version prefix");
        String limit = "2147483647.2147483647.214748364";
        require(limit.length() == 31 && Arrays.equals(UpdateChecker.parseSemver(limit),
                new int[] {2147483647,2147483647,214748364})
                && Arrays.equals(UpdateChecker.parseSemver("v" + limit), UpdateChecker.parseSemver(limit)),
                "31-character version body and signed Int32 boundary");
        for (String tag : new String[] {"v02.2.1","00.0.0","0.00.0","0.0.00",
                "2147483647.2147483647.2147483647","v2147483647.2147483647.2147483647",
                "2147483648.0.0","+1.0.0","-1.0.0","1.\u0660.0","1.0.0 "}) {
            require(UpdateChecker.parseSemver(tag) == null, "reject noncanonical or oversized version");
        }
        for (String tag : new String[] {"v02.2.1","2147483647.2147483647.2147483647"}) {
            String json = "{\"tag_name\":\"" + tag + "\",\"html_url\":\"" + UpdateChecker.ALLOWED_URL_PREFIX + "tag/" + tag + "\"}";
            require(UpdateChecker.parseLatestRelease(json, "2.2.0") == null, "reject noncanonical release selection");
        }

        String[] rejected = {
            "{\"draft\":true,\"prerelease\":false,\"tag_name\":\"v3.0.0\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0\"}",
            "{\"draft\":false,\"prerelease\":true,\"tag_name\":\"v3.0.0\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0\"}",
            "{\"draft\":\"false\",\"tag_name\":\"v3.0.0\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0\"}",
            "{\"tag_name\":\"v3.0.0\",\"tag_name\":\"v3.0.1\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0\"}",
            "{\"tag_name\":\"v3.0.0\",\"html_url\":\"https://evil.example/VRFusion/releases/tag/v3.0.0\"}",
            "{\"tag_name\":\"v3.0.0\",\"html_url\":\"http://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0\"}",
            "{\"tag_name\":\"v3.0.0\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0&calc\"}",
            "{\"tag_name\":\"v3.0.0\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/../v3.0.0\"}",
            "{\"tag_name\":\"v3.0.0\",\"html_url\":\"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0\"} trailing",
        };
        for (String json : rejected) {
            require(UpdateChecker.parseLatestRelease(json, "2.2.0") == null, "should reject " + json);
        }

        require(!UpdateChecker.validReleaseUrl("https://github.com/MishkaTeva/VRFusion/releases/"),
                "reject bare prefix");
        require(!UpdateChecker.validReleaseUrl("https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0?x=1"),
                "reject query string");
        strictMetadataAndUris(info);
        downloadAndState();
        System.out.println("UpdateCheckerTest PASS (strict JSON/URL, fake HTTPS, digest and lifecycle)");
    }

    private static String asset(String tag, String sha, String size) {
        return "{\"name\":\"VRFusion.apk\",\"size\":" + size
                + ",\"digest\":\"sha256:" + sha + "\",\"browser_download_url\":\""
                + UpdateChecker.ALLOWED_DOWNLOAD_PREFIX + tag + "/VRFusion.apk\"}";
    }
    private static String release(String assets) {
        return "{\"tag_name\":\"v2.2.1\",\"html_url\":\"" + UpdateChecker.ALLOWED_URL_PREFIX
                + "tag/v2.2.1\",\"assets\":" + assets + "}";
    }

    private static void strictMetadataAndUris(UpdateChecker.UpdateInfo info) {
        String a = asset(info.tag, info.apkSha256, "1");
        String b = asset(info.tag, info.apkSha256, "2");
        UpdateChecker.UpdateInfo first = UpdateChecker.parseLatestRelease(release("[" + a + "," + b + "]"), "2.2.0");
        require(first != null && first.hasApk() && first.apkSize == 1, "first valid matching asset wins");
        String wrong = asset("v9.9.9", info.apkSha256, "3");
        first = UpdateChecker.parseLatestRelease(release("[" + wrong + "," + b + "]"), "2.2.0");
        require(first != null && first.hasApk() && first.apkSize == 2, "wrong tag cannot override exact match");
        for (String invalid : new String[] {wrong, asset(info.tag, info.apkSha256, "0"),
                asset(info.tag, info.apkSha256, "104857601"), asset(info.tag, info.apkSha256, "\"1\""),
                asset(info.tag, "0", "1"), asset(info.tag, info.apkSha256, "1e2"),
                a.replace("/VRFusion.apk", "/other.apk")}) {
            UpdateChecker.UpdateInfo noApk = UpdateChecker.parseLatestRelease(release("[" + invalid + "]"), "2.2.0");
            require(noApk != null && !noApk.hasApk(), "invalid asset can only offer release page");
        }
        for (String ambiguous : new String[] {
                release("[" + a.replace("\"size\":1", "\"size\":1,\"size\":2") + "]"),
                release("[" + a.replace("\"size\":1", "\"size\":1,\"si\\u007ae\":2") + "]"),
                release("[" + a + "]").replace("\"assets\":", "\"assets\":[],\"assets\":"),
                release("[" + a + "]").replace("tag/v2.2.1", "tag/v2.2.2"),
                release("[" + a + "]").replace("tag/v2.2.1", "download/v2.2.1/VRFusion.apk"),
                release("[" + a + "]").replace("\"size\":1", "\"size\":01"),
                release("[" + a + ",]"), release("[" + a + "]").replace("}]", "},null]")}) {
            require(UpdateChecker.parseLatestRelease(ambiguous, "2.2.0") == null, "reject ambiguous/malformed release");
        }
        for (String url : new String[] {
                "https://github.com/x", "https://github.com:443/x",
                "https://release-assets.githubusercontent.com/file?sig=example",
                "https://objects.githubusercontent.com/file?key=value"}) {
            require(UpdateChecker.allowedDownloadHost(url), "allow exact HTTPS host");
        }
        for (String url : new String[] {
                "https://u@github.com/x", "https://@github.com/x", "https://github.com:8443/x",
                "https://github.com:/x", "https://github.com:0443/x", "https://github.com./x",
                "https://github.com.evil.example/x", "https://github.com/x#fragment",
                "http://github.com/x", "/file", "//github.com/file", "file:///tmp/file"}) {
            require(!UpdateChecker.allowedDownloadHost(url), "reject noncanonical redirect authority");
        }
        require(UpdateChecker.exactApkUri(UpdateChecker.APK_CONTENT_URI), "provider exact URI");
        for (String uri : new String[] {UpdateChecker.APK_CONTENT_URI + "?q=1",
                UpdateChecker.APK_CONTENT_URI + "#x", UpdateChecker.APK_CONTENT_URI.replace("/VR", "/%56R"),
                UpdateChecker.APK_CONTENT_URI.replace("/VR", "//VR"), UpdateChecker.APK_CONTENT_URI.replace("content:", "file:")})
            require(!UpdateChecker.exactApkUri(uri), "provider rejects URI alias");
    }

    private static final class Reply extends HttpURLConnection {
        final int status;
        final String location;
        final byte[] data;
        volatile boolean closed;final AtomicInteger disconnects=new AtomicInteger();
        Runnable onStatus,onEof;int maxRead=Integer.MAX_VALUE;
        Reply(int status, String location, byte[] data) throws Exception {
            super(new URL("https://github.com/fixture"));
            this.status = status; this.location = location; this.data = data;
        }
        public void connect() {}
        public boolean usingProxy() { return false; }
        public void disconnect() { disconnects.incrementAndGet();closed = true; }
        public int getResponseCode() { if(onStatus!=null)onStatus.run();return status; }
        public String getHeaderField(String key) { return "Location".equals(key) ? location : null; }
        public InputStream getInputStream() throws IOException {
            if (data == null) throw new IOException("fixture read failure");
            return new ByteArrayInputStream(data){@Override public synchronized int read(byte[] b,int off,int len){int n=super.read(b,off,Math.min(len,maxRead));if(n==-1&&onEof!=null)onEof.run();return n;}};
        }
    }
    private static final class Network implements UpdateChecker.ConnectionFactory {
        final ArrayDeque<Reply> remaining;
        final List<URL> opened = new ArrayList<>();
        final Reply[] replies;
        Network(Reply... replies) {
            this.replies = replies;
            remaining = new ArrayDeque<>(Arrays.asList(replies));
        }
        public HttpURLConnection open(URL url) throws IOException {
            opened.add(url);
            if (remaining.isEmpty()) throw new IOException("unexpected fixture request");
            return remaining.removeFirst();
        }
        void closed(int count) {
            require(opened.size() == count, "exact request count");
            for (int i = 0; i < count; i++) require(replies[i].closed&&replies[i].disconnects.get()==1,
                    "all ordinary opened connections cleaned up exactly once");
        }
        void cancelledClosed(){
            require(opened.size()==1&&replies[0].closed&&replies[0].disconnects.get()>=1&&replies[0].disconnects.get()<=2,
                    "one exact cancelled hop, bounded abort and final close");
        }
    }

    private static void await(CountDownLatch latch,String message) throws InterruptedException {
        require(latch.await(5,TimeUnit.SECONDS),message);
    }
    private static void blockedIo(CountDownLatch latch) throws IOException {
        try{if(!latch.await(15,TimeUnit.SECONDS))throw new IOException("fixture timeout");}
        catch(InterruptedException interrupted){Thread.currentThread().interrupt();throw new IOException(interrupted);}
    }
    private static final class BlockingReply extends HttpURLConnection {
        final boolean header;
        final CountDownLatch reading=new CountDownLatch(1),unblock=new CountDownLatch(1),returned=new CountDownLatch(1),
                disconnectEntered=new CountDownLatch(1),allowDisconnect=new CountDownLatch(1);
        final AtomicInteger disconnects=new AtomicInteger(),disconnecting=new AtomicInteger();
        final AtomicBoolean lateSocket=new AtomicBoolean(),overlap=new AtomicBoolean();
        final AtomicReference<Thread> closer=new AtomicReference<>();
        BlockingReply(boolean header)throws Exception{super(new URL("https://github.com/fixture"));this.header=header;}
        @Override public void connect(){}
        @Override public boolean usingProxy(){return false;}
        private void nativeRead()throws IOException{
            reading.countDown();blockedIo(unblock);
            // Model a vendor call whose socket becomes live after the first
            // interrupting close began. The worker must close it once more.
            lateSocket.set(true);returned.countDown();
        }
        @Override public int getResponseCode()throws IOException{if(header)nativeRead();return 200;}
        @Override public InputStream getInputStream(){return new InputStream(){
            @Override public int read()throws IOException{nativeRead();return -1;}
            @Override public int read(byte[] b,int off,int len)throws IOException{nativeRead();return -1;}
        };}
        @Override public void disconnect(){
            disconnects.incrementAndGet();closer.compareAndSet(null,Thread.currentThread());
            if(disconnecting.incrementAndGet()>1)overlap.set(true);
            lateSocket.set(false);disconnectEntered.countDown();
            unblock.countDown(); // wake the blocked header/body, but keep retirement incomplete
            try{blockedIo(allowDisconnect);}catch(IOException timeout){throw new IllegalStateException(timeout);}
            finally{disconnecting.decrementAndGet();}
        }
        void release(){unblock.countDown();allowDisconnect.countDown();}
    }
    private static void cancellationWhileBlocked(UpdateChecker.UpdateInfo info,File part,File apk,boolean header,boolean redirect)throws Exception{
        byte[] previous=Files.readAllBytes(apk.toPath());
        UpdateChecker.VerifiedApk proof=new UpdateChecker.VerifiedApk();
        UpdateChecker.DownloadCancellation cancellation=new UpdateChecker.DownloadCancellation();
        BlockingReply blocked=new BlockingReply(header);
        Reply first=redirect?new Reply(302,"https://release-assets.githubusercontent.com/fixture",null):null;
        AtomicInteger opened=new AtomicInteger();
        AtomicReference<Boolean> success=new AtomicReference<>(),accepted=new AtomicReference<>();
        AtomicReference<Throwable> failure=new AtomicReference<>();
        CountDownLatch finished=new CountDownLatch(1),cancelReturned=new CountDownLatch(1);
        Thread worker=new Thread(()->{
            try{success.set(proof.download(info,part,apk,url->{
                int index=opened.getAndIncrement();
                if(first!=null&&index==0)return first;
                if(index==(first==null?0:1))return blocked;
                throw new IOException("unexpected request");
            },n->{},()->0L,cancellation));}
            catch(Throwable error){failure.set(error);}finally{finished.countDown();}
        },"fixture-download");
        Thread gesture=new Thread(()->{try{accepted.set(cancellation.cancel());}finally{cancelReturned.countDown();}},"fixture-ui");
        worker.setDaemon(true);gesture.setDaemon(true);worker.start();
        try{
            await(blocked.reading,"native header/body entered");
            if(first!=null)require(first.closed&&first.disconnects.get()==1,"old redirect already retired");
            gesture.start();await(cancelReturned,"cancel gesture may not block on vendor disconnect");
            require(Boolean.TRUE.equals(accepted.get())&&!cancellation.cancel(),"one cancellation worker per gesture");
            await(blocked.disconnectEntered,"cancel must proactively disconnect active network call");
            require(blocked.closer.get()!=gesture&&blocked.closer.get()!=worker,"disconnect off UI while old worker is blocked");
            await(blocked.returned,"abort woke the old native read");
            require(!finished.await(150,TimeUnit.MILLISECONDS),"download must retain its lifetime until exact disconnect retires");
            require(proof.resolve(apk)==null,"cancel immediately revokes provider proof");
        }finally{blocked.release();worker.join(5000);if(gesture.isAlive())gesture.join(5000);}
        require(!worker.isAlive()&&failure.get()==null&&Boolean.FALSE.equals(success.get()),"cancelled worker retired without proof");
        require(blocked.disconnects.get()==2&&!blocked.lateSocket.get()&&!blocked.overlap.get()&&opened.get()==(first==null?1:2),
                "one exact connection abort and final sequential close, no late socket/replacement hop");
        if(first!=null)require(first.disconnects.get()==1,"cancel cannot touch retired redirect");
        require(!part.exists()&&proof.resolve(apk)==null&&Arrays.equals(previous,Files.readAllBytes(apk.toPath())),
                "cancel cleanup preserves prior cache and removes only part");
    }
    private static void cancellationBeforeAttach(UpdateChecker.UpdateInfo info,File part,File apk)throws Exception{
        UpdateChecker.VerifiedApk proof=new UpdateChecker.VerifiedApk();
        UpdateChecker.DownloadCancellation cancellation=new UpdateChecker.DownloadCancellation();
        Reply reply=new Reply(200,null,new byte[0]);
        AtomicInteger responses=new AtomicInteger();reply.onStatus=responses::incrementAndGet;
        CountDownLatch opening=new CountDownLatch(1),returnConnection=new CountDownLatch(1);
        AtomicReference<Boolean> success=new AtomicReference<>();
        Thread worker=new Thread(()->success.set(proof.download(info,part,apk,url->{
            opening.countDown();blockedIo(returnConnection);return reply;
        },n->{},()->0L,cancellation)),"fixture-opening");
        worker.setDaemon(true);worker.start();
        try{await(opening,"factory entered");require(cancellation.cancel(),"cancel before connection attach");}
        finally{returnConnection.countDown();worker.join(5000);}
        require(!worker.isAlive()&&Boolean.FALSE.equals(success.get())&&responses.get()==0
                &&reply.disconnects.get()==1&&!part.exists()&&proof.resolve(apk)==null,
                "connection returned after cancel retired once, with no request/body/proof");
    }
    private static void downloadAndState() throws Exception {
        byte[] bytes = "non-APK local update fixture".getBytes(StandardCharsets.UTF_8);
        byte[] sha = MessageDigest.getInstance("SHA-256").digest(bytes);
        StringBuilder digest = new StringBuilder();
        for (byte value : sha) digest.append(String.format("%02x", value & 255));
        String hex = digest.toString();
        byte[] metadata = release("[" + asset("v2.2.1", hex, Integer.toString(bytes.length)) + "]")
                .getBytes(StandardCharsets.UTF_8);
        Network probe = new Network(new Reply(200, null, metadata));
        UpdateChecker.CheckResult available = UpdateChecker.fetchLatest("2.2.0", probe);
        probe.closed(1);
        UpdateChecker.UpdateInfo info = available.info;
        require(available.status == UpdateChecker.CheckStatus.AVAILABLE && info != null && info.hasApk(),
                "valid newer response");
        Network currentProbe = new Network(new Reply(200, null, metadata));
        UpdateChecker.CheckResult current = UpdateChecker.fetchLatest("2.2.1", currentProbe);
        currentProbe.closed(1);
        require(current.status == UpdateChecker.CheckStatus.CURRENT && current.info == null, "valid same version");
        for (Reply failure : new Reply[] {new Reply(403, null, null), new Reply(503, null, null),
                new Reply(200, null, null), new Reply(200, null, new byte[] {1,2})}) {
            Network failedProbe = new Network(failure);
            UpdateChecker.CheckResult result = UpdateChecker.fetchLatest("2.2.0", failedProbe);
            failedProbe.closed(1);
            require(result.status == UpdateChecker.CheckStatus.FAILED && result.info == null,
                    "HTTP or parse failure must not look current");
        }
        long[] clock={0L};
        Reply lateStatus=new Reply(200,null,metadata);lateStatus.onStatus=()->clock[0]=UpdateChecker.CHECK_BUDGET_NS;
        Network lateMeta=new Network(lateStatus);require(UpdateChecker.fetchLatest("2.2.0",lateMeta,()->clock[0]).status==UpdateChecker.CheckStatus.FAILED,"metadata status at deadline denied");lateMeta.closed(1);
        clock[0]=0;Reply lateEof=new Reply(200,null,metadata);lateEof.onEof=()->clock[0]=UpdateChecker.CHECK_BUDGET_NS;
        Network lateBody=new Network(lateEof);require(UpdateChecker.fetchLatest("2.2.0",lateBody,()->clock[0]).status==UpdateChecker.CheckStatus.FAILED,"metadata EOF at deadline denied");lateBody.closed(1);
        clock[0]=0;Reply validEdge=new Reply(200,null,metadata);validEdge.onEof=()->clock[0]=UpdateChecker.CHECK_BUDGET_NS-1;
        Network edgeMeta=new Network(validEdge);require(UpdateChecker.fetchLatest("2.2.0",edgeMeta,()->clock[0]).status==UpdateChecker.CheckStatus.AVAILABLE,"metadata one ns inside deadline");edgeMeta.closed(1);
        clock[0]=0;Reply nearStatus=new Reply(200,null,metadata);nearStatus.onStatus=()->clock[0]=UpdateChecker.CHECK_BUDGET_NS-1;
        Network capMeta=new Network(nearStatus);require(UpdateChecker.fetchLatest("2.2.0",capMeta,()->clock[0]).status==UpdateChecker.CheckStatus.AVAILABLE&&nearStatus.getReadTimeout()==1,"read timeout capped to remaining budget");capMeta.closed(1);
        File dir = Files.createTempDirectory("vrf-update-fixture").toFile();
        File part = new File(dir, "VRFusion.apk.part"), apk = new File(dir, "VRFusion.apk");
        try {
            // Previous-process cached file is NOT a valid provider response.
            Files.write(apk.toPath(), new byte[] {1, 2, 3});
            UpdateChecker.VerifiedApk proof = new UpdateChecker.VerifiedApk();
            require(proof.resolve(apk) == null, "stale file must never be served");
            for (Reply response : new Reply[] {
                    new Reply(200, null, Arrays.copyOf(bytes, bytes.length - 1)),
                    new Reply(200, null, Arrays.copyOf(bytes, bytes.length + 1)),
                    new Reply(200, null, new byte[bytes.length]),
                    new Reply(200, null, null), new Reply(404, null, bytes)}) {
                Network net = new Network(response);
                require(!proof.download(info, part, apk, net), "wrong size/digest/status/read rejected");
                net.closed(1);
                require(proof.resolve(apk) == null && !part.exists(), "failed download not published; temp cleaned");
                require(Arrays.equals(Files.readAllBytes(apk.toPath()), new byte[] {1,2,3}), "old file intact");
            }
            for (String location : new String[] {"/relative", "//github.com/relative",
                    "https://outside.example/asset", "https://u@github.com/asset",
                    "https://github.com:8443/asset", "http://github.com/asset"}) {
                Network net = new Network(new Reply(302, location, null));
                require(!UpdateChecker.downloadApk(info, part, apk, net), "reject redirect before opening it");
                net.closed(1);
            }
            Reply[] loops = new Reply[5];
            for (int i = 0; i < loops.length; i++) loops[i] = new Reply(302, "https://github.com/again", null);
            Network loop = new Network(loops);
            require(!UpdateChecker.downloadApk(info, part, apk, loop), "bounded redirect attempts");
            loop.closed(5);
            Network never = new Network();
            require(!UpdateChecker.downloadApk(info, apk, apk, never), "part may not alias final");
            require(!UpdateChecker.downloadApk(new UpdateChecker.UpdateInfo("v9.9.9",9,9,9,
                    info.url, info.apkUrl, info.apkSha256, info.apkSize), part, apk, never),
                    "manually manufactured wrong-tag asset rejected too");
            require(!UpdateChecker.downloadApk(new UpdateChecker.UpdateInfo("v02.2.1",2,2,1,
                    UpdateChecker.ALLOWED_URL_PREFIX + "tag/v02.2.1",
                    UpdateChecker.ALLOWED_DOWNLOAD_PREFIX + "v02.2.1/VRFusion.apk", info.apkSha256, info.apkSize),
                    part, apk, never), "padded manually supplied release cannot start a download");
            never.closed(0);
            clock[0]=0;Reply redirectDeadline=new Reply(302,"https://github.com/again",null);redirectDeadline.onStatus=()->clock[0]=UpdateChecker.DOWNLOAD_BUDGET_NS;
            Network redirectLate=new Network(redirectDeadline);require(!UpdateChecker.downloadApk(info,part,apk,redirectLate,()->clock[0],n->{}),"redirect cannot reset original deadline");redirectLate.closed(1);
            clock[0]=0;Reply eofDeadline=new Reply(200,null,bytes);eofDeadline.onEof=()->clock[0]=UpdateChecker.DOWNLOAD_BUDGET_NS;
            Network expiredBody=new Network(eofDeadline);List<Long> expiredProgress=new ArrayList<>();require(!UpdateChecker.downloadApk(info,part,apk,expiredBody,()->clock[0],expiredProgress::add),"exact bytes but EOF at deadline cannot publish");expiredBody.closed(1);
            require(expiredProgress.equals(Arrays.asList((long)bytes.length))&&!part.exists()&&Arrays.equals(Files.readAllBytes(apk.toPath()),new byte[]{1,2,3}),"progress is not proof; old file intact");
            clock[0]=0;Network callbackLate=new Network(new Reply(200,null,bytes));require(!UpdateChecker.downloadApk(info,part,apk,callbackLate,()->clock[0],n->clock[0]=UpdateChecker.DOWNLOAD_BUDGET_NS),"late progress callback cannot publish");callbackLate.closed(1);
            require(!part.exists()&&Arrays.equals(Files.readAllBytes(apk.toPath()),new byte[]{1,2,3}),"late callback cleanup");
            clock[0]=0;Network clockBack=new Network(new Reply(200,null,bytes));require(!UpdateChecker.downloadApk(info,part,apk,clockBack,()->clock[0],n->clock[0]=-1L),"clock regression retires download");clockBack.closed(1);
            Files.delete(apk.toPath()); // simulate cold-process exact cache cleanup
            clock[0]=0;Reply chunked=new Reply(200,null,bytes);chunked.maxRead=5;Network progressNet=new Network(chunked);List<Long> progress=new ArrayList<>();
            require(UpdateChecker.downloadApk(info,part,apk,progressNet,()->clock[0],progress::add),"complete exact budget progress fixture");progressNet.closed(1);
            require(progress.size()>1&&progress.get(progress.size()-1)==bytes.length,"progress reaches exact length");for(int i=1;i<progress.size();i++)require(progress.get(i)>progress.get(i-1),"monotonic progress");
            Files.delete(apk.toPath());
            Network latePublish=new Network(new Reply(200,null,bytes));
            require(!proof.download(info,part,apk,latePublish,n->{},()->apk.isFile()?UpdateChecker.DOWNLOAD_BUDGET_NS:0),"late rename cannot publish provider proof");latePublish.closed(1);
            require(apk.isFile()&&proof.resolve(apk)==null&&!part.exists(),"unverified late bytes not exposed");Files.delete(apk.toPath());
            Network ok = new Network(new Reply(302, "https://release-assets.githubusercontent.com/asset?sig=local", null),
                    new Reply(200, null, bytes));
            require(proof.download(info, part, apk, ok), "approved absolute redirect and matching bytes");
            ok.closed(2);
            require(!part.exists() && apk.equals(proof.resolve(apk)), "only verified current file served");
            require(Arrays.equals(Files.readAllBytes(apk.toPath()), bytes), "exact bytes published");
            require(new UpdateChecker.VerifiedApk().resolve(apk) == null, "process restart revokes proof");
            Files.write(apk.toPath(), new byte[] {0});
            require(proof.resolve(apk) == null, "changed cache file not served");

            // Cancellation before the worker begins never opens a connection.
            UpdateChecker.DownloadCancellation before=new UpdateChecker.DownloadCancellation();
            require(before.cancel()&&!before.cancel(),"cancel token is one-shot");
            Network untouched=new Network();
            require(!proof.download(info,part,apk,untouched,n->{},()->0L,before),"pre-cancelled worker rejected");
            untouched.closed(0);
            require(!part.exists()&&proof.resolve(apk)==null,"pre-cancelled proof unavailable");
            // Cancellation in the progress callback after exact bytes arrived
            // may not publish a file or leave the partial download around.
            UpdateChecker.DownloadCancellation during=new UpdateChecker.DownloadCancellation();
            Network stopped=new Network(new Reply(200,null,bytes));
            require(!proof.download(info,part,apk,stopped,n->{require(n==bytes.length,"fixture exact bytes");during.cancel();},()->0L,during),
                    "cancel after bytes but before verification rejected");
            stopped.cancelledClosed();
            require(!part.exists()&&proof.resolve(apk)==null&&Arrays.equals(Files.readAllBytes(apk.toPath()),new byte[]{0}),
                    "cancellation keeps prior untrusted cache and removes only part");
            // A cancellation can beat the queued main-looper completion even
            // after proof was published. The provider must revoke that proof.
            Files.delete(apk.toPath());
            UpdateChecker.DownloadCancellation lateCancel=new UpdateChecker.DownloadCancellation();
            Network verified=new Network(new Reply(200,null,bytes));
            require(proof.download(info,part,apk,verified,n->{},()->0L,lateCancel),"verified fixture ready");
            verified.closed(1);
            require(apk.equals(proof.resolve(apk))&&lateCancel.cancel()&&proof.resolve(apk)==null,
                    "late cancellation revokes current-process provider authority");
            // A new explicit job has a new token; cancellation of the old one
            // cannot poison a valid replacement or reuse an old completion.
            Files.delete(apk.toPath());
            Network retryNet=new Network(new Reply(200,null,bytes));
            require(proof.download(info,part,apk,retryNet),"replacement succeeds");retryNet.closed(1);
            require(apk.equals(proof.resolve(apk)),"replacement proof independent of cancelled token");
            cancellationWhileBlocked(info,part,apk,true,false);
            cancellationWhileBlocked(info,part,apk,false,true);
            cancellationBeforeAttach(info,part,apk);
        } finally {
            Files.deleteIfExists(part.toPath());
            Files.deleteIfExists(apk.toPath());
            Files.delete(dir.toPath());
        }

        UpdateChecker.State flow = new UpdateChecker.State();
        long now = 100L;
        require(flow.beginCheck(now, false) && !flow.beginCheck(now, false), "one check across Activities");
        flow.finishCheck(now, available);
        require(flow.takeCompletion() == UpdateChecker.State.Completion.NONE, "automatic check stays silent");
        require(flow.fresh(now) && flow.info() == info && flow.beginDownload(now), "one explicit install request");
        require(!flow.beginDownload(now) && !flow.beginCheck(now, false), "no duplicate work whilst downloading");
        UpdateChecker.State.DownloadTicket previous=flow.downloadTicket();require(previous!=null&&flow.downloadPercent()==0,"initial progress");
        require(flow.reportProgress(previous,bytes.length/2)&&flow.downloadPercent()>0&&flow.downloadPercent()<100,"partial exact ticket progress");
        require(!flow.reportProgress(previous,1)&&!flow.reportProgress(previous,bytes.length+1),"regress and overflow rejected");
        require(flow.reportProgress(previous,bytes.length)&&flow.downloadPercent()==100&&flow.takeCompletion()==UpdateChecker.State.Completion.NONE,"100 percent means checking not ready");
        flow.finishDownload(previous,true);require(flow.downloadPercent()==-1,"completed progress cleared");
        require(flow.busy() && !flow.beginDownload(now), "completed while paused stays pending");
        require(flow.takeCompletion() == UpdateChecker.State.Completion.READY
                && UpdateChecker.State.installBlock(true, true) == UpdateChecker.State.InstallBlock.TRACKING
                && UpdateChecker.State.installBlock(true, false) == UpdateChecker.State.InstallBlock.TRACKING,
                "tracking started during download: do not open installer");
        require(flow.takeCompletion() == UpdateChecker.State.Completion.NONE
                && UpdateChecker.State.installBlock(false, true) == UpdateChecker.State.InstallBlock.NONE,
                "stopping tracking cannot launch an old completion");
        require(flow.beginDownload(now), "explicit retry allowed");
        UpdateChecker.State.DownloadTicket next=flow.downloadTicket();require(next!=previous&&flow.downloadPercent()==0,"fresh progress identity");
        require(!flow.reportProgress(previous,bytes.length),"stale job cannot update current progress");flow.finishDownload(previous,true);
        require(flow.busy()&&flow.takeCompletion()==UpdateChecker.State.Completion.NONE,"stale completion cannot finish new job");
        flow.finishDownload(next,true);
        require(flow.takeCompletion() == UpdateChecker.State.Completion.READY
                && UpdateChecker.State.installBlock(false, false) == UpdateChecker.State.InstallBlock.PERMISSION
                && flow.takeCompletion() == UpdateChecker.State.Completion.NONE, "revoked install permission is not a deferred launch");
        require(flow.beginDownload(now), "later explicit retry");
        flow.finishDownload(false);
        require(flow.takeCompletion() == UpdateChecker.State.Completion.FAILED, "failure clears busy state");
        long later = now + 30L * 60L * 1000L;
        require(!flow.fresh(later) && !flow.beginDownload(later), "expired release cannot be installed");
        require(flow.beginCheck(later, true) && flow.info() == null, "manual recheck removes stale notice");
        flow.finishCheck(later, UpdateChecker.CheckResult.FAILED);
        require(flow.info() == null && flow.takeCompletion() == UpdateChecker.State.Completion.CHECK_FAILED
                && flow.takeCompletion() == UpdateChecker.State.Completion.NONE
                && !flow.beginCheck(later + 299999L, false), "failed explicit check reports once and backs off");
        long retry = later + 300000L;
        require(flow.beginCheck(retry, true), "five minute failure cooldown");
        flow.finishCheck(retry, current);
        require(flow.takeCompletion() == UpdateChecker.State.Completion.CHECK_CURRENT && flow.info() == null
                && !flow.beginCheck(retry + 1799999L, false), "successful current check reports once and cools down");
        long success = retry + 1800000L;
        require(flow.beginCheck(success, true), "thirty minute successful cooldown");
        flow.finishCheck(success, available);
        // A release from the future cannot authorize an install; rollback
        // must retire the cached release even after the clock catches up.
        // A live transfer remains visible and cancellable even when its
        // release receipt expires, but never becomes installable again.
        UpdateChecker.State cancelled=new UpdateChecker.State();
        require(cancelled.beginCheck(now,false),"cancel flow receipt");cancelled.finishCheck(now,available);
        require(cancelled.beginDownload(now),"cancel flow starts");
        UpdateChecker.State.DownloadTicket cancelledTicket=cancelled.downloadTicket();
        require(!cancelled.fresh(later)&&cancelled.info()==null&&cancelled.downloadInfo()==info,
                "expired metadata must not remove active transfer controls");
        require(cancelled.reportProgress(cancelledTicket,bytes.length)&&cancelled.downloadPercent()==100,
                "owned transfer progress independent of stale receipt");
        require(cancelled.cancelDownload()&&!cancelled.cancelDownload()&&cancelled.cancelling()&&cancelled.busy(),
                "cancellation stays busy until worker retirement");
        require(!cancelled.reportProgress(cancelledTicket,bytes.length)&&!cancelled.beginCheck(later,true)&&!cancelled.beginDownload(later),
                "cancelled worker cannot publish progress or overlap retry");
        cancelled.finishDownload(cancelledTicket,true); // worker verified, result queued before cancel
        require(cancelled.takeCompletion()==UpdateChecker.State.Completion.CANCELLED&&cancelled.takeCompletion()==UpdateChecker.State.Completion.NONE
                &&!cancelled.busy()&&cancelled.downloadInfo()==null&&!cancelled.cancelling(),
                "late success is replaced by one cancellation notice, never READY");
        require(cancelled.beginCheck(later,true),"retry once worker retired and receipt expired");
        cancelled.finishCheck(later,available);require(cancelled.takeCompletion()==UpdateChecker.State.Completion.CHECK_AVAILABLE,"explicit refresh");
        require(cancelled.beginDownload(later),"new explicit gesture after refresh");
        cancelled.finishDownload(cancelledTicket,true); // stale completion cannot retire new worker
        require(cancelled.busy()&&!cancelled.downloadTicket().cancellation.cancelled(),"replacement ticket remains active");

        UpdateChecker.State rollback = new UpdateChecker.State();
        require(rollback.beginCheck(1000L,false), "start timestamp fence fixture");
        rollback.finishCheck(1001L,available);
        require(rollback.fresh(1001L), "current release");
        require(!rollback.fresh(1000L) && !rollback.beginDownload(1000L), "clock regression retires authority");
        require(!rollback.fresh(1002L), "old release cannot resurrect");
        UpdateChecker.State late = new UpdateChecker.State();
        require(late.beginCheck(1000L,true), "start delayed result fixture");
        late.finishCheck(31000L,available);
        require(!late.fresh(31000L) && late.takeCompletion()==UpdateChecker.State.Completion.CHECK_FAILED,
                "late worker result cannot renew release evidence");
        UpdateChecker.State extreme = new UpdateChecker.State();
        require(extreme.beginCheck(Long.MAX_VALUE-2L,false), "bounded clock fixture");
        extreme.finishCheck(Long.MAX_VALUE-1L,available);
        require(extreme.fresh(Long.MAX_VALUE) && !extreme.beginCheck(Long.MAX_VALUE,false), "no cooldown arithmetic overflow");
        require(flow.info() == info && flow.takeCompletion() == UpdateChecker.State.Completion.CHECK_AVAILABLE
                && flow.takeCompletion() == UpdateChecker.State.Completion.NONE, "newer explicit result needs a second tap");
    }
}
