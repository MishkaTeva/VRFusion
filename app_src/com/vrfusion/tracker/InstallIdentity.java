package com.vrfusion.tracker;

import java.io.File;
import java.io.IOException;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import java.net.InetAddress;
import java.util.Objects;

/**
 * Persistent random installation identity (G3/N2, 089 contract).
 *
 * Stores a canonical lowercase UUIDv4 in a caller-supplied no-backup directory.
 * Never derives identity from Android ID, IMEI, MAC, or USB serial.
 * On corrupt, oversized, or unreadable existing files, returns null (unknown)
 * WITHOUT silently rotating or overwriting the file.
 * Never logs the UUID or descriptor. Java IO intentionally supports Android API 24/25.
 */
final class InstallIdentity {
    static final String FILE_NAME = "vrfusion_install_id.v1";
    static final int UUID_LEN = 36;
    static final int MAX_FILE_BYTES = UUID_LEN;
    static final int MAX_DESCRIPTOR_LEN = 64;

    private InstallIdentity() {}

    /** Strict canonical lowercase UUIDv4 (8-4-4-4-12, version=4, variant=8/9/a/b). */
    static boolean isValidUuidV4(String value) {
        if (value == null || value.length() != UUID_LEN) return false;
        for (int i = 0; i < UUID_LEN; i++) {
            char c = value.charAt(i);
            if (i == 8 || i == 13 || i == 18 || i == 23) {
                if (c != '-') return false;
            } else if (i == 14) {
                if (c != '4') return false;
            } else if (i == 19) {
                if (c != '8' && c != '9' && c != 'a' && c != 'b') return false;
            } else if (!isLowerHex(c)) {
                return false;
            }
        }
        return true;
    }

    private static boolean isLowerHex(char c) {
        return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
    }

    /** Bounded printable ASCII descriptor (informational only; NEVER an identity key). */
    static String sanitizeDescriptor(String raw, int maxLen) {
        if (raw == null || maxLen <= 0) return "";
        StringBuilder sb = new StringBuilder(Math.min(raw.length(), maxLen));
        for (int i = 0; i < raw.length() && sb.length() < maxLen; i++) {
            char c = raw.charAt(i);
            if (c >= 0x20 && c <= 0x7E && c != ';' && c != '=' && c != ',') {
                sb.append(c);
            }
        }
        return sb.toString().trim();
    }

    /** Strictly bounded exact read: no trim, no trailing bytes, no whole-file allocation. */
    private static String readStrict(File target) throws IOException {
        if (!target.isFile() || !target.getCanonicalFile().equals(target.getAbsoluteFile())) return null;
        byte[] raw = new byte[UUID_LEN];
        try (FileInputStream in = new FileInputStream(target)) {
            int off = 0;
            while (off < raw.length) {
                int count = in.read(raw, off, raw.length - off);
                if (count < 1) return null;
                off += count;
            }
            if (in.read() != -1) return null;
        }
        String value = new String(raw, StandardCharsets.US_ASCII);
        return isValidUuidV4(value) ? value : null;
    }

    /**
     * One app process (manifest has no remote service process); synchronized create
     * and same-directory rename keep callers from observing competing/partial IDs.
     * The directory is application-private and supplied by getNoBackupFilesDir().
     * Uses java.io, not API-26-only java.nio.file, to preserve minSdkVersion=24.
     * A complete interrupted first-write stage is reusable; invalid saved/staged
     * bytes return Unknown and are never silently replaced or rotated.
     */
    static synchronized String loadOrCreate(File noBackupDir) {
        if (noBackupDir == null) return null;
        try {
            File dir = noBackupDir.getCanonicalFile();
            if (!dir.isDirectory()) return null;
            File target = new File(dir, FILE_NAME);
            if (!target.getCanonicalFile().equals(target.getAbsoluteFile())) return null;
            if (target.exists()) return readStrict(target);
            File staged = new File(dir, FILE_NAME + ".new");
            if (!staged.getCanonicalFile().equals(staged.getAbsoluteFile())) return null;
            if (!staged.exists()) {
                if (!staged.createNewFile()) return null;
                String generated = UUID.randomUUID().toString();
                if (!isValidUuidV4(generated)) return null;
                try (FileOutputStream out = new FileOutputStream(staged)) {
                    out.write(generated.getBytes(StandardCharsets.US_ASCII));
                    out.getFD().sync();
                }
            }
            if (readStrict(staged) == null) return null;
            if (target.exists()) return readStrict(target);
            if (!staged.renameTo(target)) return null;
            // Advertise only bytes observable at the final path, not staged/in-memory values.
            return readStrict(target);
        } catch (IOException | SecurityException unavailable) {
            return null;
        }
    }

    /** Local session consent, deliberately independent of the legacy lease loopback exception.
     * A permit is only an in-process snapshot; the opaque epoch changes on retarget, stop,
     * or revocation/re-enable. Never interprets an address as authentication. */
    static final class ShareGate {
        private InetAddress selected;
        private boolean enabled;
        private Object epoch = new Object();

        synchronized void select(InetAddress peer) {
            if (!Objects.equals(selected, peer)) {
                selected = peer;
                enabled = false;
                epoch = new Object();
            }
        }
        synchronized boolean setEnabled(boolean requested) {
            boolean next = requested && selected != null;
            if (next != enabled) {
                enabled = next;
                epoch = new Object();
            }
            return enabled;
        }
        synchronized boolean enabled() { return enabled; }
        synchronized Object permit(InetAddress source) {
            return enabled && source != null && source.equals(selected) ? epoch : null;
        }
        synchronized boolean current(Object permit, InetAddress source) {
            return permit != null && permit == permit(source);
        }
    }

    static String statusField(String value) {
        return isValidUuidV4(value) ? ";INSTALL_UUID_V1=" + value : "";
    }
}
