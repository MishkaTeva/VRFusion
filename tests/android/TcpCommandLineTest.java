package com.vrfusion.tracker;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

public final class TcpCommandLineTest {
    private static void equal(Object expected, Object actual) {
        if (!java.util.Objects.equals(expected, actual))
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    private static String read(byte[] bytes) throws IOException {
        return TcpCommandLine.read(new ByteArrayInputStream(bytes), timeout -> {}, () -> 100L, 2100L);
    }

    private static String read(String s) throws IOException {
        return read(s.getBytes(StandardCharsets.UTF_8));
    }

    private interface Checked {
        void run() throws IOException;
    }

    private static void rejects(Class<? extends IOException> type, Checked action) throws IOException {
        try { action.run(); }
        catch (IOException expected) {
            if (!type.isInstance(expected)) throw new AssertionError(expected);
            return;
        }
        throw new AssertionError("Expected " + type.getSimpleName());
    }

    /** One read advances an injected monotonic clock; supports fragmented UTF-8/line endings. */
    private static final class Fragments extends InputStream {
        final long[] now;
        final byte[][] chunks;
        final long advance;
        int reads;
        Fragments(long[] now, long advance, byte[][] chunks) {
            this.now = now; this.advance = advance; this.chunks = chunks;
        }
        @Override public int read() { throw new AssertionError("unexpected one-byte read"); }
        @Override public int read(byte[] bytes, int offset, int length) {
            now[0] += advance;
            if (reads == chunks.length) return -1;
            byte[] chunk = chunks[reads++];
            if (chunk.length > length) throw new AssertionError("test chunk too large");
            System.arraycopy(chunk, 0, bytes, offset, chunk.length);
            return chunk.length;
        }
    }

    public static void main(String[] args) throws Exception {
        equal(null, read(""));
        equal("", read("\n"));
        equal("CMD:GET_STAT", read("CMD:GET_STAT\r\nignored"));
        equal("PING", read("PING\n"));
        equal("PC_RENEW 0123456789abcdef0123456789abcdef", read("PC_RENEW 0123456789abcdef0123456789abcdef"));
        equal("CODEC HEVC", read("CODEC HEVC\r"));
        equal("SCALE 1.25", read("SCALE 1.25\nsecond command"));

        byte[] limit = new byte[TcpCommandLine.MAX_BYTES];
        Arrays.fill(limit, (byte) 'x');
        equal(TcpCommandLine.MAX_BYTES, read(limit).length());
        byte[] line = Arrays.copyOf(limit, limit.length + 1);
        line[limit.length] = '\n';
        equal(TcpCommandLine.MAX_BYTES, read(line).length());
        line[limit.length] = 'x';
        rejects(IOException.class, () -> read(line));

        long[] now = {100L};
        List<Integer> timeouts = new ArrayList<>();
        byte[] multibyte = "\u0410".getBytes(StandardCharsets.UTF_8);
        Fragments fragments = new Fragments(now, 100L,
                new byte[][]{{multibyte[0]}, {multibyte[1]}, {'\r'}, {'\n'}});
        equal("\u0410", TcpCommandLine.read(fragments, timeouts::add, () -> now[0], 500L));
        equal(Arrays.asList(400, 300, 200), timeouts);

        now[0] = 100L;
        Fragments queued = new Fragments(now, 0L, new byte[][]{{'P', '\n'}});
        rejects(SocketTimeoutException.class, () -> TcpCommandLine.read(queued, timeout -> {}, () -> now[0], 100L));
        equal(0, queued.reads); // deadline already exhausted in the queue

        now[0] = 100L;
        timeouts.clear();
        Fragments slow = new Fragments(now, 700L, new byte[][]{{'P'}, {'I'}, {'N', 'G', '\n'}});
        rejects(SocketTimeoutException.class, () -> TcpCommandLine.read(slow, timeouts::add, () -> now[0], 2100L));
        equal(Arrays.asList(2000, 1300, 600), timeouts);
        equal(3, slow.reads); // input arriving at or after the total deadline is not a request
        System.out.println("TCP command line: wire compatibility, byte limit and absolute deadline passed");
    }
}
