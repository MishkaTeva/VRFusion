package com.vrfusion.tracker;

import java.io.IOException;
import java.io.InputStream;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.util.function.LongSupplier;

/** One command per connection, bounded in bytes and elapsed time (including queue delay). */
final class TcpCommandLine {
    static final int MAX_BYTES = 1024;
    static final long TIMEOUT_MS = 2000L;

    interface Timeout {
        void setMillis(int timeout) throws IOException;
    }

    static String read(InputStream input, Timeout timeout, LongSupplier now, long deadline) throws IOException {
        byte[] line = new byte[MAX_BYTES];
        byte[] block = new byte[256];
        int length = 0;
        for (;;) {
            long remaining = deadline - now.getAsLong();
            if (remaining <= 0) throw new SocketTimeoutException("Command deadline expired");
            timeout.setMillis((int) Math.min(remaining, Integer.MAX_VALUE));
            int count = input.read(block);
            if (now.getAsLong() >= deadline) throw new SocketTimeoutException("Command deadline expired");
            if (count < 0) return length == 0 ? null : new String(line, 0, length, StandardCharsets.UTF_8);
            for (int i = 0; i < count; i++) {
                byte c = block[i];
                // Preserve BufferedReader.readLine's CR, LF and EOF behavior.
                if (c == '\r' || c == '\n') return new String(line, 0, length, StandardCharsets.UTF_8);
                if (length == line.length) throw new IOException("Command exceeds byte limit");
                line[length++] = c;
            }
        }
    }

    private TcpCommandLine() {}
}
