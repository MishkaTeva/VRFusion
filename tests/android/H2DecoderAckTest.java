package com.vrfusion.tracker;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

public final class H2DecoderAckTest {
    private static final class FakeBinding implements H2DecoderAck.VerifiedBinding {
        boolean live = true;
        public boolean current(H2DecoderAck.Scope scope, long decoder) {
            return live && (decoder == 0 || decoder == 5);
        }
    }

    private static int i(String value) { return Integer.parseInt(value); }
    private static long n(String value) { return Long.parseLong(value); }

    public static void main(String[] args) throws Exception {
        String path = args.length == 1 ? args[0] : "tests/fixtures/h2_decoder_ack.tsv";
        List<String> rows = Files.readAllLines(Paths.get(path), StandardCharsets.UTF_8);
        if (!rows.get(0).startsWith("scenario\tevent\tms\t")) throw new AssertionError("header");
        Set<String> cases = new HashSet<>();
        H2DecoderAck machine = null;
        FakeBinding a = null, b = null;
        String previous = null;
        for (int line = 1; line < rows.size(); line++) {
            String[] f = rows.get(line).split("\t", -1);
            if (f.length != 24) throw new AssertionError("columns at " + (line + 1));
            if (!f[0].equals(previous)) {
                if (!cases.add(f[0])) throw new AssertionError("duplicate " + f[0]);
                previous = f[0];
                machine = new H2DecoderAck();
                a = new FakeBinding();
                b = new FakeBinding();
            }
            a.live = !f[3].equals("LOST");
            FakeBinding owner;
            switch (f[3]) {
                case "A": case "LOST": owner = a; break;
                case "B": owner = b; break;
                case "NONE": owner = null; break;
                default: throw new AssertionError("binding");
            }
            H2DecoderAck.Scope s = new H2DecoderAck.Scope(n(f[4]), n(f[5]), n(f[6]), n(f[7]),
                    i(f[8]), i(f[9]), i(f[10]), i(f[11]));
            H2DecoderAck.Output out = new H2DecoderAck.Output(i(f[15]), i(f[16]), i(f[17]),
                    i(f[18]), i(f[19]), i(f[20]), i(f[21]));
            boolean ok = f[1].equals("ARM") ? machine.arm(s, owner, n(f[2])) :
                    machine.accept(H2DecoderAck.Event.valueOf(f[1]), owner, s, n(f[2]),
                            n(f[12]), n(f[13]), i(f[14]) == 1, out);
            if ((ok ? 1 : 0) != i(f[22]) || !machine.state().name().equals(f[23])) {
                throw new AssertionError(f[0] + " " + f[1] + " at line " + (line + 1));
            }
        }
        if (cases.size() != 61 || rows.size() != 357) throw new AssertionError("incomplete vectors");
        System.out.println("H2 Java PASS " + cases.size() + " cases, " + (rows.size() - 1) + " transitions");
    }
}
