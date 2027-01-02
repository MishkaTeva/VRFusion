package com.vrfusion.tracker;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URI;
import java.net.URL;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.function.LongSupplier;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Pure-Java GitHub Releases update checker (no android.* dependencies so JVM
 * unit tests verify parsing, semver comparison and URL validation directly).
 */
public final class UpdateChecker {
    public static final String CURRENT_VERSION_FALLBACK = "2.2.0";
    public static final String RELEASES_API_URL =
            "https://api.github.com/repos/MishkaTeva/VRFusion/releases/latest";
    public static final String ALLOWED_URL_PREFIX =
            "https://github.com/MishkaTeva/VRFusion/releases/";
    public static final String ALLOWED_DOWNLOAD_PREFIX =
            "https://github.com/MishkaTeva/VRFusion/releases/download/";
    public static final int MAX_RESPONSE_BYTES = 65536;
    public static final long MAX_APK_BYTES = 100L * 1024L * 1024L;
    private static final int MAX_JSON_DEPTH = 32;
    static final long CHECK_BUDGET_NS=30_000_000_000L,DOWNLOAD_BUDGET_NS=600_000_000_000L;

    private UpdateChecker() {}

    public static final class UpdateInfo {
        public final String tag;
        public final int major;
        public final int minor;
        public final int patch;
        public final String url;
        public final String apkUrl;
        public final String apkSha256;
        public final long apkSize;

        public UpdateInfo(String tag, int major, int minor, int patch, String url,
                          String apkUrl, String apkSha256, long apkSize) {
            this.tag = tag;
            this.major = major;
            this.minor = minor;
            this.patch = patch;
            this.url = url;
            this.apkUrl = apkUrl;
            this.apkSha256 = apkSha256;
            this.apkSize = apkSize;
        }

        public boolean hasApk() {
            return apkUrl != null && apkSha256 != null && apkSize > 0;
        }
    }

    public static int[] parseSemver(String raw) {
        if (raw == null || raw.isEmpty() || raw.length() > 32) return null;
        String body = (raw.startsWith("v") || raw.startsWith("V")) ? raw.substring(1) : raw;
        // Reserve the release tag prefix, matching the PC updater and packager.
        if (body.length() > 31) return null;
        int firstDot = body.indexOf('.');
        if (firstDot <= 0) return null;
        int secondDot = body.indexOf('.', firstDot + 1);
        if (secondDot <= firstDot + 1 || body.indexOf('.', secondDot + 1) >= 0) return null;
        Integer major = parsePart(body.substring(0, firstDot));
        Integer minor = parsePart(body.substring(firstDot + 1, secondDot));
        Integer patch = parsePart(body.substring(secondDot + 1));
        if (major == null || minor == null || patch == null) return null;
        return new int[] { major, minor, patch };
    }

    private static Integer parsePart(String part) {
        if (part.isEmpty() || (part.length() > 1 && part.charAt(0) == '0')) return null;
        long value = 0;
        for (int i = 0; i < part.length(); i++) {
            char c = part.charAt(i);
            if (c < '0' || c > '9') return null;
            value = value * 10 + (c - '0');
            if (value > Integer.MAX_VALUE) return null;
        }
        return (int) value;
    }

    public static boolean isNewer(int[] latest, int[] current) {
        if (latest == null || current == null || latest.length != 3 || current.length != 3) {
            return false;
        }
        for (int i = 0; i < 3; i++) {
            if (latest[i] != current[i]) return latest[i] > current[i];
        }
        return false;
    }

    public static boolean validReleaseUrl(String url) {
        if (url == null || url.length() <= ALLOWED_URL_PREFIX.length() || url.length() > 256) {
            return false;
        }
        if (!url.startsWith(ALLOWED_URL_PREFIX)) return false;
        String rest = url.substring(ALLOWED_URL_PREFIX.length());
        if (rest.isEmpty() || rest.contains("..") || rest.contains("//")) return false;
        for (int i = 0; i < rest.length(); i++) {
            char c = rest.charAt(i);
            boolean ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
                    || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == '/';
            if (!ok) return false;
        }
        return true;
    }

    static boolean validHex64(String s) {
        if (s == null || s.length() != 64) return false;
        for (int i = 0; i < 64; i++) {
            char c = s.charAt(i);
            boolean ok = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');
            if (!ok) return false;
        }
        return true;
    }

    static boolean allowedDownloadHost(String url) {
        try {
            URI parsed = new URI(url);
            if (!"https".equalsIgnoreCase(parsed.getScheme()) || parsed.getRawUserInfo() != null
                    || parsed.getRawFragment() != null || (parsed.getPort() != -1 && parsed.getPort() != 443))
                return false;
            String host = parsed.getHost();
            String authority = parsed.getRawAuthority();
            if (host == null || (!host.equalsIgnoreCase(authority)
                    && !(host + ":443").equalsIgnoreCase(authority))) return false;
            return "github.com".equalsIgnoreCase(host)
                    || "objects.githubusercontent.com".equalsIgnoreCase(host)
                    || "release-assets.githubusercontent.com".equalsIgnoreCase(host);
        } catch (Exception ignored) {
            return false;
        }
    }

    private static String toHex(byte[] bytes) {
        final char[] hex = "0123456789abcdef".toCharArray();
        char[] out = new char[bytes.length * 2];
        for (int i = 0; i < bytes.length; i++) {
            int v = bytes[i] & 0xff;
            out[i * 2] = hex[v >>> 4];
            out[i * 2 + 1] = hex[v & 0x0f];
        }
        return new String(out);
    }

    private static boolean validTag(String tag) {
        if (tag == null || tag.isEmpty() || tag.length() > 32) return false;
        for (int i = 0; i < tag.length(); i++) {
            char c = tag.charAt(i);
            if (!((c >= '0' && c <= '9') || c == 'v' || c == 'V' || c == '.')) return false;
        }
        return true;
    }

    private static final class JsonCursor {
        final String s;
        int pos;

        JsonCursor(String s) {
            this.s = s;
        }

        void skipWs() {
            while (pos < s.length()) {
                char c = s.charAt(pos);
                if (c == ' ' || c == '\t' || c == '\r' || c == '\n') pos++;
                else break;
            }
        }

        int peek() {
            return pos < s.length() ? s.charAt(pos) : -1;
        }

        boolean expect(char c) {
            if (peek() != c) return false;
            pos++;
            return true;
        }

        Integer readHex4() {
            if (pos + 4 > s.length()) return null;
            int val = 0;
            for (int i = 0; i < 4; i++) {
                char c = s.charAt(pos++);
                int digit;
                if (c >= '0' && c <= '9') digit = c - '0';
                else if (c >= 'a' && c <= 'f') digit = c - 'a' + 10;
                else if (c >= 'A' && c <= 'F') digit = c - 'A' + 10;
                else return null;
                val = (val << 4) | digit;
            }
            return val;
        }

        String readString() {
            if (!expect('"')) return null;
            StringBuilder out = new StringBuilder();
            while (pos < s.length()) {
                char c = s.charAt(pos++);
                if (c == '"') return out.toString();
                if (c < 0x20) return null;
                if (c == '\\') {
                    if (pos >= s.length()) return null;
                    char esc = s.charAt(pos++);
                    char decoded;
                    switch (esc) {
                        case '"': decoded = '"'; break;
                        case '\\': decoded = '\\'; break;
                        case '/': decoded = '/'; break;
                        case 'b': decoded = '\b'; break;
                        case 'f': decoded = '\f'; break;
                        case 'n': decoded = '\n'; break;
                        case 'r': decoded = '\r'; break;
                        case 't': decoded = '\t'; break;
                        case 'u':
                            Integer code = readHex4();
                            if (code == null) return null;
                            if (code >= 0xD800 && code <= 0xDBFF) {
                                if (pos + 2 > s.length() || s.charAt(pos) != '\\'
                                        || s.charAt(pos + 1) != 'u') return null;
                                pos += 2;
                                Integer low = readHex4();
                                if (low == null || low < 0xDC00 || low > 0xDFFF) return null;
                                out.append((char) code.intValue());
                                out.append((char) low.intValue());
                                continue;
                            }
                            if (code >= 0xDC00 && code <= 0xDFFF) return null;
                            decoded = (char) code.intValue();
                            break;
                        default:
                            return null;
                    }
                    out.append(decoded);
                } else {
                    if (Character.isHighSurrogate(c)) {
                        if (pos >= s.length() || !Character.isLowSurrogate(s.charAt(pos))) return null;
                        out.append(c).append(s.charAt(pos++));
                    } else {
                        if (Character.isLowSurrogate(c)) return null;
                        out.append(c);
                    }
                }
            }
            return null;
        }

        boolean skipNumber() {
            if (peek() == '-') pos++;
            int first = peek();
            if (first == '0') {
                pos++;
            } else if (first >= '1' && first <= '9') {
                while (peek() >= '0' && peek() <= '9') pos++;
            } else {
                return false;
            }
            if (peek() == '.') {
                pos++;
                if (peek() < '0' || peek() > '9') return false;
                while (peek() >= '0' && peek() <= '9') pos++;
            }
            int exp = peek();
            if (exp == 'e' || exp == 'E') {
                pos++;
                int sign = peek();
                if (sign == '+' || sign == '-') pos++;
                if (peek() < '0' || peek() > '9') return false;
                while (peek() >= '0' && peek() <= '9') pos++;
            }
            return true;
        }

        // A number is not a JSON string; retain the bounded lexical spelling.
        Object value(int depth) {
            if (depth > MAX_JSON_DEPTH) throw new IllegalArgumentException("JSON depth");
            skipWs();
            if (expect('{')) {
                Map<String,Object> fields = new LinkedHashMap<>();
                skipWs();
                if (expect('}')) return fields;
                do {
                    skipWs();
                    String key = readString();
                    if (key == null || fields.containsKey(key)) throw new IllegalArgumentException("JSON key");
                    skipWs();
                    if (!expect(':')) throw new IllegalArgumentException("JSON colon");
                    fields.put(key, value(depth + 1));
                    skipWs();
                    if (expect('}')) return fields;
                } while (expect(','));
            } else if (expect('[')) {
                List<Object> items = new ArrayList<>();
                skipWs();
                if (expect(']')) return items;
                do {
                    items.add(value(depth + 1));
                    skipWs();
                    if (expect(']')) return items;
                } while (expect(','));
            } else if (peek() == '"') {
                String text = readString();
                if (text != null) return text;
            } else if (s.startsWith("true", pos)) { pos += 4; return Boolean.TRUE; }
            else if (s.startsWith("false", pos)) { pos += 5; return Boolean.FALSE; }
            else if (s.startsWith("null", pos)) { pos += 4; return null; }
            else {
                int start = pos;
                if (skipNumber()) return new JsonNumber(s.substring(start, pos));
            }
            throw new IllegalArgumentException("JSON value");
        }
    }

    private static final class JsonNumber {
        final String text;
        JsonNumber(String text) { this.text = text; }
        long positiveLong() {
            try { return Math.max(0, Long.parseLong(text)); }
            catch (NumberFormatException ignored) { return 0; }
        }
    }

    private static String string(Object value) { return value instanceof String ? (String)value : null; }

    private static boolean validApk(UpdateInfo info) {
        return info != null && validTag(info.tag) && parseSemver(info.tag) != null
                && (ALLOWED_DOWNLOAD_PREFIX + info.tag + "/VRFusion.apk").equals(info.apkUrl)
                && validHex64(info.apkSha256) && info.apkSize > 0 && info.apkSize <= MAX_APK_BYTES;
    }

    public static UpdateInfo parseLatestRelease(String json, String currentVersion) {
        return classifyRelease(json, currentVersion).info;
    }

    private static CheckResult classifyRelease(String json, String currentVersion) {
        int[] current = parseSemver(currentVersion);
        UpdateInfo release = current == null ? null : parseRelease(json);
        if (release == null) return CheckResult.FAILED;
        return isNewer(new int[] {release.major, release.minor, release.patch}, current)
                ? new CheckResult(CheckStatus.AVAILABLE, release) : CheckResult.CURRENT;
    }

    /** The complete bounded JSON must be valid; ambiguous duplicate members are rejected. */
    private static UpdateInfo parseRelease(String json) {
        if (json == null || json.isEmpty() || json.length() > MAX_RESPONSE_BYTES) return null;
        try {
            JsonCursor cursor = new JsonCursor(json);
            Object parsed = cursor.value(0);
            cursor.skipWs();
            if (cursor.pos != json.length() || !(parsed instanceof Map)) return null;
            Map<?,?> release = (Map<?,?>)parsed;
            for (String flag : new String[] {"draft", "prerelease"})
                if (release.containsKey(flag) && !Boolean.FALSE.equals(release.get(flag))) return null;
            String tag = string(release.get("tag_name")), url = string(release.get("html_url"));
            if (!validTag(tag) || !(ALLOWED_URL_PREFIX + "tag/" + tag).equals(url)) return null;
            int[] latest = parseSemver(tag);
            if (latest == null) return null;
            Object assets = release.get("assets");
            if (release.containsKey("assets") && !(assets instanceof List)) return null;
            if (assets instanceof List) {
                for (Object item : (List<?>)assets)
                    if (!(item instanceof Map)) return null;
                for (Object item : (List<?>)assets) {
                    Map<?,?> asset = (Map<?,?>)item;
                    if (!"VRFusion.apk".equals(asset.get("name"))) continue;
                    String apkUrl = string(asset.get("browser_download_url")), digest = string(asset.get("digest"));
                    Object size = asset.get("size");
                    long bytes = size instanceof JsonNumber ? ((JsonNumber)size).positiveLong() : 0;
                    String sha = digest != null && digest.startsWith("sha256:") ? digest.substring(7) : null;
                    UpdateInfo info = new UpdateInfo(tag, latest[0], latest[1], latest[2], url,
                            apkUrl, sha == null ? null : sha.toLowerCase(Locale.ROOT), bytes);
                    if (validApk(info)) return info; // never overwrite the first exact valid match
                }
            }
            return new UpdateInfo(tag, latest[0], latest[1], latest[2], url, null, null, 0);
        } catch (IllegalArgumentException ignored) {
            return null;
        }
    }

    interface ConnectionFactory { HttpURLConnection open(URL url) throws IOException; }
    interface Progress {void transferred(long bytes);}
    private static final Progress NO_PROGRESS=bytes->{};
    /** One revocable gesture, shared by the main looper, downloader and APK proof. */
    static final class DownloadCancellation {
        private final AtomicBoolean cancelled=new AtomicBoolean();
        private ConnectionLease active;
        synchronized boolean attach(ConnectionLease lease){
            if(cancelled()||active!=null)return false;
            active=lease;return true;
        }
        synchronized void detach(ConnectionLease lease){if(active==lease)active=null;}
        boolean cancel(){
            final ConnectionLease exact;
            synchronized(this){
                if(!cancelled.compareAndSet(false,true))return false;
                exact=active;
            }
            // Cancellation must not call a vendor network close on the UI
            // thread. Capture this exact hop, once, before leaving the lock.
            if(exact!=null)try{
                Thread abort=new Thread(exact::abort,"vrfusion-apk-cancel");
                abort.setDaemon(true);abort.start();
            }catch(RuntimeException unavailable){/* original budget/worker still owns retirement */}
            return true;
        }
        boolean cancelled(){return cancelled.get();}
    }
    /** One exact connection per hop. Only the download worker waits for
     * retirement; asynchronous abort cannot release a different hop or job. */
    private static final class ConnectionLease {
        final HttpURLConnection connection;
        final DownloadCancellation cancellation;
        private final AtomicBoolean closing=new AtomicBoolean();
        private final CountDownLatch closed=new CountDownLatch(1);
        private boolean retired; // download/check worker only
        ConnectionLease(HttpURLConnection connection,DownloadCancellation cancellation){
            this.connection=connection;this.cancellation=cancellation;
        }
        boolean attach(){return cancellation==null||cancellation.attach(this);}
        private void firstDisconnect(){try{disconnect(connection);}finally{closed.countDown();}}
        void abort(){if(closing.compareAndSet(false,true))firstDisconnect();}
        void retire(){
            if(retired)return;
            retired=true;
            if(cancellation!=null)cancellation.detach(this);
            if(closing.compareAndSet(false,true)){firstDisconnect();return;}
            // Some Android network stacks cannot promptly interrupt DNS, TLS
            // or a native read. Do not promise forced cancellation, or let a
            // replacement download race cleanup of the same private filename.
            boolean interrupted=false;
            for(;;)try{closed.await();break;}catch(InterruptedException ignored){interrupted=true;}
            // The async disconnect could race just before a native call opens
            // its socket. After that call returns, finish with one final close
            // of the same exact object. Never overlap vendor disconnect calls.
            disconnect(connection);
            if(interrupted)Thread.currentThread().interrupt();
        }
    }
    /** One monotonic budget spans connection, redirects, body, verification and publication.
     * Per-call socket timeouts are capped by it; a late OS return cannot publish proof. */
    private static final class Budget {
        final LongSupplier clock;final long started,limit;long high;
        final DownloadCancellation cancellation;
        Budget(LongSupplier clock,long limit){this(clock,limit,null);}
        Budget(LongSupplier clock,long limit,DownloadCancellation cancellation){
            this.clock=clock;this.limit=limit;this.cancellation=cancellation;started=clock.getAsLong();
        }
        long remaining()throws IOException{
            if(cancellation!=null&&cancellation.cancelled())throw new IOException("update cancelled");
            long elapsed=clock.getAsLong()-started;
            if(elapsed<0||elapsed<high||elapsed>=limit)throw new IOException("update budget expired");
            high=elapsed;return limit-elapsed;
        }
        int timeout(int cap)throws IOException{return (int)Math.min(cap,(remaining()+999_999L)/1_000_000L);}
        void check()throws IOException{remaining();}
    }
    private static final ConnectionFactory HTTPS = url -> (HttpURLConnection)url.openConnection();

    private static ConnectionLease get(URL url, ConnectionFactory factory, int connectMs, int readMs,
                                       String version,Budget budget) throws IOException {
        budget.check();HttpURLConnection conn = factory.open(url);
        ConnectionLease lease=new ConnectionLease(conn,budget.cancellation);
        try {
            // Cancellation during factory.open cannot arm a new request.
            if(!lease.attach())throw new IOException("update cancelled or connection already owned");
            budget.check();
            conn.setRequestMethod("GET");
            conn.setInstanceFollowRedirects(false);
            conn.setUseCaches(false);
            conn.setConnectTimeout(budget.timeout(connectMs));
            conn.setReadTimeout(budget.timeout(readMs));
            conn.setRequestProperty("User-Agent", "VRFusion-Android/" + version);
            conn.setRequestProperty("Accept-Encoding", "identity");
            budget.check();return lease;
        } catch (IOException | RuntimeException failure) {
            lease.retire();
            throw failure;
        }
    }
    private static void disconnect(HttpURLConnection conn) {
        if (conn != null) try { conn.disconnect(); } catch (RuntimeException ignored) {}
    }
    private static boolean redirect(int status) {
        return status == 301 || status == 302 || status == 303 || status == 307 || status == 308;
    }

    public static boolean downloadApk(UpdateInfo info, File destPart, File destFinal) {
        return downloadApk(info, destPart, destFinal, HTTPS);
    }
    static boolean downloadApk(UpdateInfo info, File destPart, File destFinal, ConnectionFactory factory) {
        return downloadApk(info,destPart,destFinal,factory,System::nanoTime,NO_PROGRESS);
    }
    static boolean downloadApk(UpdateInfo info, File destPart, File destFinal, ConnectionFactory factory,LongSupplier clock,Progress progress) {
        if(clock==null||progress==null)return false;
        return downloadApk(info,destPart,destFinal,factory,new Budget(clock,DOWNLOAD_BUDGET_NS),progress);
    }
    private static boolean downloadApk(UpdateInfo info,File destPart,File destFinal,ConnectionFactory factory,Budget budget,Progress progress){
        if(!validApk(info)||destPart==null||destFinal==null)return false;
        // Never allow the temporary write to alias the final APK.
        try {
            destPart = destPart.getCanonicalFile();
            destFinal = destFinal.getCanonicalFile();
        } catch (IOException ignored) { return false; }
        File parent = destFinal.getParentFile();
        if (destPart.equals(destFinal) || parent == null || !parent.equals(destPart.getParentFile())
                || (!parent.isDirectory() && !parent.mkdirs() && !parent.isDirectory())) return false;
        HttpURLConnection conn = null;
        ConnectionLease lease=null;
        try {
            String current = info.apkUrl;
            for (int hop = 0; hop < 5; hop++) {
                // Absolute approved HTTPS locations only, including after each redirect.
                if (!allowedDownloadHost(current)) return false;
                lease=get(new URL(current),factory,8000,15000,CURRENT_VERSION_FALLBACK,budget);
                conn=lease.connection;
                int status = conn.getResponseCode();budget.check();
                if (redirect(status)) {
                    current = conn.getHeaderField("Location");
                    lease.retire();lease=null;conn=null;
                    if (current == null) return false;
                    continue;
                }
                if (status != HttpURLConnection.HTTP_OK) return false;
                break;
            }
            if (conn == null) return false;
            MessageDigest sha = MessageDigest.getInstance("SHA-256");
            long total=0;int lastPercent=-1;
            conn.setReadTimeout(budget.timeout(15000));
            try (InputStream in = conn.getInputStream(); FileOutputStream out = new FileOutputStream(destPart)) {
                budget.check();byte[] buf = new byte[16384];
                for (;;) {
                    conn.setReadTimeout(budget.timeout(15000));int n=in.read(buf);budget.check();
                    if(n==-1)break;total+=n;
                    if(n<=0||total>info.apkSize)return false;
                    sha.update(buf,0,n);out.write(buf,0,n);budget.check();
                    int percent=(int)(total*100/info.apkSize);
                    if(percent!=lastPercent){lastPercent=percent;progress.transferred(total);budget.check();}
                }
                if (total != info.apkSize || !info.apkSha256.equalsIgnoreCase(toHex(sha.digest()))) return false;
                budget.check();out.getFD().sync();budget.check();
            }
            // Same filesystem, atomic rename on Android. A late return cannot
            // create current-process verification proof (even if bytes moved).
            budget.check();if(!destPart.renameTo(destFinal))return false;budget.check();return true;
        } catch (Exception ignored) {
            return false;
        } finally {
            if(lease!=null)lease.retire();
            if (destPart.isFile()) destPart.delete();
        }
    }

    enum CheckStatus { AVAILABLE, CURRENT, FAILED }
    static final class CheckResult {
        static final CheckResult FAILED = new CheckResult(CheckStatus.FAILED, null);
        static final CheckResult CURRENT = new CheckResult(CheckStatus.CURRENT, null);
        final CheckStatus status;
        final UpdateInfo info;
        private CheckResult(CheckStatus status, UpdateInfo info) { this.status = status; this.info = info; }
    }

    static CheckResult fetchLatest(String currentVersion) { return fetchLatest(currentVersion, HTTPS); }
    static CheckResult fetchLatest(String currentVersion,LongSupplier clock){return fetchLatest(currentVersion,HTTPS,clock);}

    static CheckResult fetchLatest(String currentVersion, ConnectionFactory factory) {return fetchLatest(currentVersion,factory,System::nanoTime);}
    static CheckResult fetchLatest(String currentVersion, ConnectionFactory factory,LongSupplier clock) {
        ConnectionLease lease=null;
        try {
            Budget budget=new Budget(clock,CHECK_BUDGET_NS);
            String version = parseSemver(currentVersion) != null ? currentVersion : CURRENT_VERSION_FALLBACK;
            lease=get(new URL(RELEASES_API_URL),factory,4000,4000,version,budget);
            HttpURLConnection conn=lease.connection;
            conn.setRequestProperty("Accept", "application/vnd.github+json");
            int status=conn.getResponseCode();budget.check();if(status!=HttpURLConnection.HTTP_OK)return CheckResult.FAILED;
            ByteArrayOutputStream out=new ByteArrayOutputStream();conn.setReadTimeout(budget.timeout(4000));
            try(InputStream in=conn.getInputStream()){
                budget.check();byte[] buf=new byte[4096];
                for(;;){conn.setReadTimeout(budget.timeout(4000));int n=in.read(buf);budget.check();if(n==-1)break;
                    if(n<=0||out.size()+n>MAX_RESPONSE_BYTES)return CheckResult.FAILED;out.write(buf,0,n);}
            }
            budget.check();String body=StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(out.toByteArray())).toString();
            CheckResult result=classifyRelease(body,currentVersion);budget.check();return result;
        } catch (Exception ignored) {
            return CheckResult.FAILED;
        } finally { if(lease!=null)lease.retire(); }
    }

    static final String APK_CONTENT_URI = "content://com.vrfusion.tracker.updates/VRFusion.apk";
    static boolean exactApkUri(String uri) { return APK_CONTENT_URI.equals(uri); }

    /** Only the downloader in the current process may publish proof to the private provider.
     * Files from an earlier process (including an aborted download) are never trusted.
     * Callers synchronize on this object across resolve+open or proof publication. */
    static final class VerifiedApk {
        private File file;
        private long bytes, modified;
        private DownloadCancellation proofCancellation;
        synchronized void clear() { file = null; proofCancellation = null; }
        boolean download(UpdateInfo info, File part, File apk, ConnectionFactory factory) {return download(info,part,apk,factory,NO_PROGRESS);}
        boolean download(UpdateInfo info,File part,File apk,ConnectionFactory factory,Progress progress){return download(info,part,apk,factory,progress,System::nanoTime);}
        boolean download(UpdateInfo info,File part,File apk,ConnectionFactory factory,Progress progress,LongSupplier clock){
            return download(info,part,apk,factory,progress,clock,new DownloadCancellation());
        }
        boolean download(UpdateInfo info,File part,File apk,ConnectionFactory factory,Progress progress,LongSupplier clock,DownloadCancellation cancellation){
            if(cancellation==null)return false;
            clear();Budget budget=new Budget(clock,DOWNLOAD_BUDGET_NS,cancellation);
            if(!downloadApk(info,part,apk,factory,budget,progress))return false;
            synchronized(this){
                if(!apk.isFile()||apk.length()!=info.apkSize)return false;
                long actual=apk.length(),changed=apk.lastModified();
                try{budget.check();}catch(IOException expired){return false;}
                bytes=actual;modified=changed;file=apk;proofCancellation=cancellation;return !cancellation.cancelled();
            }
        }
        boolean download(UpdateInfo info,File part,File apk,Progress progress,LongSupplier clock,DownloadCancellation cancellation){
            return download(info,part,apk,HTTPS,progress,clock,cancellation);
        }
        synchronized File resolve(File apk) {
            // Cancel may win even after rename/proof publication, before the
            // main looper consumes completion. Such an APK is never exposed.
            return proofCancellation!=null&&!proofCancellation.cancelled()&&apk.equals(file)
                    && apk.isFile() && apk.length() == bytes && apk.lastModified() == modified
                    ? apk : null;
        }
    }

    /** Main-looper state survives Activity replacement; workers post immutable results. */
    static final class State {
        enum Completion { NONE, READY, FAILED, CANCELLED, CHECK_AVAILABLE, CHECK_CURRENT, CHECK_FAILED }
        enum InstallBlock { NONE, TRACKING, PERMISSION }
        static InstallBlock installBlock(boolean trackingBusy, boolean permission) {
            return trackingBusy ? InstallBlock.TRACKING
                    : permission ? InstallBlock.NONE : InstallBlock.PERMISSION;
        }
        private static final long SUCCESS_MS = 30L * 60L * 1000L, RETRY_MS = 5L * 60L * 1000L;
        private static final long CHECK_MAX_MS = 30000L;
        private long highWater = -1L, checkStarted = -1L, cooldownStarted = -1L, cooldownMs, infoSince = -1L;
        private UpdateInfo info;
        private boolean checking, downloading, explicitCheck, checkInvalid;
        static final class DownloadTicket{
            final UpdateInfo source;
            final DownloadCancellation cancellation=new DownloadCancellation();
            private DownloadTicket(UpdateInfo source){this.source=source;}
        }
        private DownloadTicket downloadTicket;private long downloadBytes;
        DownloadTicket downloadTicket(){return downloadTicket;}
        // Transfer identity outlives the refresh receipt solely for progress
        // and cancellation. The installer itself still needs fresh metadata.
        UpdateInfo downloadInfo(){return downloading&&downloadTicket!=null?downloadTicket.source:null;}
        boolean cancelling(){return downloading&&downloadTicket!=null&&downloadTicket.cancellation.cancelled();}
        boolean cancelDownload(){return downloading&&downloadTicket!=null&&downloadTicket.cancellation.cancel();}
        int downloadPercent(){return downloading&&downloadTicket!=null?(int)(downloadBytes*100/downloadTicket.source.apkSize):-1;}
        boolean reportProgress(DownloadTicket ticket,long bytes){
            if(!downloading||ticket==null||ticket!=downloadTicket||ticket.cancellation.cancelled()||bytes<downloadBytes||bytes>ticket.source.apkSize)return false;
            int before=downloadPercent();downloadBytes=bytes;return downloadPercent()!=before;
        }
        private Completion completion = Completion.NONE;
        UpdateInfo info() { return info; }
        boolean busy() { return downloading || completion != Completion.NONE; }
        private static boolean within(long since,long now,long limit) {
            return since>=0 && now>=since && now-since<limit;
        }
        private boolean observeClock(long now) {
            if(now<0 || now<highWater) {
                info=null;infoSince=-1L;
                if(checking)checkInvalid=true;
                return false;
            }
            highWater=now;
            return true;
        }
        boolean fresh(long now) {
            if(!observeClock(now))return false;
            if(info!=null&&!within(infoSince,now,SUCCESS_MS)){info=null;infoSince=-1L;}
            return !checking&&info!=null;
        }
        boolean beginCheck(long now, boolean explicit) {
            if(!observeClock(now))return false;
            if (checking) {
                explicitCheck |= explicit;
                return false;
            }
            if (busy() || within(cooldownStarted,now,cooldownMs)) return false;
            checking = true; explicitCheck = explicit; checkInvalid=false;checkStarted=now;info=null;infoSince=-1L;
            return true;
        }
        void finishCheck(long now, CheckResult result) {
            if (!checking) return;
            if(!observeClock(now)||checkInvalid||!within(checkStarted,now,CHECK_MAX_MS)||result==null)
                result=CheckResult.FAILED;
            checking=false;info=result.info;infoSince=info!=null?checkStarted:-1L;
            // A late worker/looper result cannot renew the source receipt.
            // Store start + duration separately, avoiding deadline overflow.
            cooldownStarted=result.status==CheckStatus.FAILED?highWater:checkStarted;
            cooldownMs=result.status==CheckStatus.FAILED?RETRY_MS:SUCCESS_MS;
            checkStarted=-1L;checkInvalid=false;
            if (explicitCheck) {
                switch (result.status) {
                    case AVAILABLE: completion = Completion.CHECK_AVAILABLE; break;
                    case CURRENT: completion = Completion.CHECK_CURRENT; break;
                    default: completion = Completion.CHECK_FAILED; break;
                }
            }
            explicitCheck = false;
        }
        boolean beginDownload(long now) {
            if (busy() || !fresh(now) || !validApk(info)) return false;
            downloading=true;downloadTicket=new DownloadTicket(info);downloadBytes=0;
            return true;
        }
        void finishDownload(boolean success){finishDownload(downloadTicket,success);}
        void finishDownload(DownloadTicket ticket,boolean success){
            if(!downloading||ticket==null||ticket!=downloadTicket)return;
            downloading=false;downloadTicket=null;downloadBytes=0;
            completion=ticket.cancellation.cancelled()?Completion.CANCELLED:success?Completion.READY:Completion.FAILED;
        }
        Completion takeCompletion() {
            Completion current = completion; completion = Completion.NONE; return current;
        }
    }
}
