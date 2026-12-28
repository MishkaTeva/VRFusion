package com.vrfusion.tracker;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;

public class InstallIdentityTest {
    public static void main(String[] args) throws Exception {
        // 1. Strict canonical lowercase UUIDv4 validation.
        if (!InstallIdentity.isValidUuidV4("123e4567-e89b-42d3-a456-426614174000"))
            throw new AssertionError("valid UUIDv4 rejected");
        String[] invalid = {
            null,
            "",
            "123E4567-E89B-42D3-A456-426614174000", // uppercase
            "123e4567-e89b-12d3-a456-426614174000", // version 1, not 4
            "123e4567-e89b-42d3-7456-426614174000", // variant 7, not 8/9/a/b
            "123e4567e89b42d3a456426614174000",     // missing hyphens
            "123e4567-e89b-42d3-a456-426614174000\n",
            "not-a-uuid",
        };
        for (String bad : invalid) {
            if (InstallIdentity.isValidUuidV4(bad))
                throw new AssertionError("invalid UUIDv4 accepted: " + bad);
        }

        // Local opt-in is ephemeral and exact-source; use literal synthetic addresses, no DNS.
        java.net.InetAddress lanA=java.net.InetAddress.getByAddress(new byte[]{(byte)192,0,2,1});
        java.net.InetAddress lanB=java.net.InetAddress.getByAddress(new byte[]{(byte)192,0,2,2});
        java.net.InetAddress loop=java.net.InetAddress.getByAddress(new byte[]{127,0,0,1});
        InstallIdentity.ShareGate gate=new InstallIdentity.ShareGate();
        if (gate.setEnabled(true) || gate.permit(lanA)!=null) throw new AssertionError("no peer opt-in");
        gate.select(lanA);
        if (gate.enabled() || gate.permit(lanA)!=null || !gate.setEnabled(true)) throw new AssertionError("default must be off");
        Object firstPermit=gate.permit(lanA);
        if (!gate.current(firstPermit,lanA) || gate.permit(loop)!=null || gate.permit(lanB)!=null)
            throw new AssertionError("not exact peer");
        gate.select(lanA);
        if (!gate.current(firstPermit,lanA)) throw new AssertionError("same selection revoked");
        gate.setEnabled(false);gate.setEnabled(true);
        if (gate.current(firstPermit,lanA)) throw new AssertionError("re-enabled old permit");
        gate.select(lanB);
        if (gate.enabled() || gate.permit(lanB)!=null) throw new AssertionError("retarget retained opt-in");
        gate.select(loop);gate.setEnabled(true);
        if (gate.permit(loop)==null || gate.permit(lanB)!=null) throw new AssertionError("explicit loopback pairing");
        Object loopPermit=gate.permit(loop);gate.select(null);gate.select(loop);gate.setEnabled(true);
        if (gate.current(loopPermit,loop)) throw new AssertionError("stop/restart resurrected permit");

        // 2. Bounded ASCII descriptor sanitization (strips delimiters/control chars).
        String desc = InstallIdentity.sanitizeDescriptor("  Phone;Model=1,2\n\tOK  ", 16);
        if (!"PhoneModel12OK".equals(desc))
            throw new AssertionError("unexpected descriptor: '" + desc + "'");
        if (!"".equals(InstallIdentity.sanitizeDescriptor(null, 16)))
            throw new AssertionError("null descriptor must be empty");

        // 3. Atomic create + idempotent reload in isolated temp directory.
        Path tmpDir = Files.createTempDirectory("vrfusion-install-id-");
        try {
            File dir = tmpDir.toFile();
            String first = InstallIdentity.loadOrCreate(dir);
            if (!InstallIdentity.isValidUuidV4(first))
                throw new AssertionError("created UUID invalid");
            String second = InstallIdentity.loadOrCreate(dir);
            if (!first.equals(second))
                throw new AssertionError("reload changed UUID without consent");

            // A non-canonical caller path is normalized before checking child paths.
            if (!first.equals(InstallIdentity.loadOrCreate(tmpDir.resolve(".").toFile())))
                throw new AssertionError("canonical parent alias failed");
            Path parentAlias = tmpDir.resolve("parent-alias");
            boolean aliasCreated = false;
            try {
                try {
                    Files.createSymbolicLink(parentAlias, tmpDir);
                    aliasCreated = true;
                } catch (java.io.IOException | UnsupportedOperationException | SecurityException unavailable) {
                    System.out.println("INSTALL_IDENTITY_PARENT_LINK_SKIPPED (symbolic link unavailable)");
                }
                if (aliasCreated && !first.equals(InstallIdentity.loadOrCreate(parentAlias.toFile())))
                    throw new AssertionError("linked canonical parent failed");
            } finally {
                if (aliasCreated) Files.delete(parentAlias);
            }

            // 4. Corrupt existing file -> returns null (unknown), MUST NOT rotate or overwrite!
            Path idFile = tmpDir.resolve(InstallIdentity.FILE_NAME);
            byte[] corruptBytes = "CORRUPT_DO_NOT_ROTATE".getBytes(StandardCharsets.US_ASCII);
            Files.write(idFile, corruptBytes);
            if (InstallIdentity.loadOrCreate(dir) != null)
                throw new AssertionError("corrupt file must return null (unknown)");
            byte[] after = Files.readAllBytes(idFile);
            if (!java.util.Arrays.equals(corruptBytes, after))
                throw new AssertionError("corrupt file was silently overwritten/rotated!");

            // 5. Oversized file -> returns null (unknown), MUST NOT overwrite!
            byte[] big = new byte[InstallIdentity.MAX_FILE_BYTES + 10];
            java.util.Arrays.fill(big, (byte) 'a');
            Files.write(idFile, big);
            if (InstallIdentity.loadOrCreate(dir) != null)
                throw new AssertionError("oversized file must return null");
            if (Files.size(idFile) != big.length)
                throw new AssertionError("oversized file was silently overwritten!");

            // 6. Exact bytes only; whitespace was previously trimmed.
            byte[] spaced = (" " + "123e4567-e89b-42d3-a456-426614174000").getBytes(StandardCharsets.US_ASCII);
            Files.write(idFile, spaced);
            if (InstallIdentity.loadOrCreate(dir) != null || !java.util.Arrays.equals(spaced, Files.readAllBytes(idFile)))
                throw new AssertionError("whitespace accepted or overwritten");
            Files.delete(idFile); // disposable synthetic fixture only
            Path stage = tmpDir.resolve(InstallIdentity.FILE_NAME + ".new");
            String known = "abcdef01-2345-4678-9abc-def012345678";
            Files.write(stage, known.getBytes(StandardCharsets.US_ASCII));
            if (!known.equals(InstallIdentity.loadOrCreate(dir)) || Files.exists(stage))
                throw new AssertionError("complete stage resume failed");
            Files.delete(idFile);
            Files.write(stage, "bad".getBytes(StandardCharsets.US_ASCII));
            if (InstallIdentity.loadOrCreate(dir) != null || Files.exists(idFile) || !Files.exists(stage))
                throw new AssertionError("invalid stage replaced");
            Files.delete(stage);
            java.util.concurrent.CountDownLatch begin = new java.util.concurrent.CountDownLatch(1);
            java.util.List<String> values = java.util.Collections.synchronizedList(new java.util.ArrayList<>());
            Thread[] threads = new Thread[4];
            for (int i=0; i<threads.length; i++) {
                threads[i] = new Thread(()->{try {begin.await();values.add(InstallIdentity.loadOrCreate(dir));}
                    catch(InterruptedException interrupted){Thread.currentThread().interrupt();}});
                threads[i].start();
            }
            begin.countDown();
            for (Thread t:threads) {t.join(2000); if (t.isAlive()) throw new AssertionError("create worker did not finish");}
            if (values.size()!=4 || !InstallIdentity.isValidUuidV4(values.get(0))) throw new AssertionError("concurrent create failed");
            for (String value:values) if (!values.get(0).equals(value)) throw new AssertionError("concurrent ID mismatch");
            if (!InstallIdentity.statusField(known).equals(";INSTALL_UUID_V1="+known)
                    || !InstallIdentity.statusField(null).isEmpty()) throw new AssertionError("wire field mismatch");

            // 7. Missing/null directory -> returns null safely.
            if (InstallIdentity.loadOrCreate(null) != null)
                throw new AssertionError("null dir accepted");
            if (InstallIdentity.loadOrCreate(tmpDir.resolve("does-not-exist").toFile()) != null)
                throw new AssertionError("missing dir accepted");
        } finally {
            Files.deleteIfExists(tmpDir.resolve(InstallIdentity.FILE_NAME));
            Files.deleteIfExists(tmpDir.resolve(InstallIdentity.FILE_NAME + ".new"));
            Files.deleteIfExists(tmpDir);
        }
        System.out.println("INSTALL_IDENTITY_PASS");
    }
}
