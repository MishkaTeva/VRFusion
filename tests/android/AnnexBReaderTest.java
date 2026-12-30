package com.vrfusion.tracker;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

public final class AnnexBReaderTest {
    private static byte[] bytes(int... values) {
        byte[] result = new byte[values.length];
        for (int i = 0; i < values.length; i++) result[i] = (byte) values[i];
        return result;
    }

    private static void expect(List<byte[]> actual, byte[]... expected) {
        if (actual.size() != expected.length) {
            throw new AssertionError("Expected " + expected.length + " units; got " + actual.size());
        }
        for (int i = 0; i < expected.length; i++) {
            if (!Arrays.equals(actual.get(i), expected[i])) {
                throw new AssertionError("NAL " + i + " differed: " + Arrays.toString(actual.get(i)));
            }
        }
        actual.clear();
    }

    private static void expectCodec(AnnexBReader.CodecMarker expected, int... values) {
        byte[] nal = bytes(values);
        int header = AnnexBReader.headerOffset(nal, 0, nal.length);
        if (header < 0 || AnnexBReader.codecMarker(nal, header, nal.length) != expected) {
            throw new AssertionError("Unexpected codec marker in " + Arrays.toString(nal));
        }
    }

    private static void awaitDelimiter(byte[] picture, byte[] delimiter) {
        List<byte[]> units = new ArrayList<>();
        AnnexBReader live = new AnnexBReader(64,
                (data, offset, length) -> units.add(Arrays.copyOfRange(data, offset, offset + length)));
        for (int split = 0; split <= delimiter.length; split++) {
            live.append(picture, picture.length);
            expect(units); // TCP read boundaries cannot tell the parser that a NAL is complete.
            live.append(delimiter, split);
            byte[] rest = Arrays.copyOfRange(delimiter, split, delimiter.length);
            live.append(rest, rest.length);
            expect(units, picture); // No next picture or EOF needed.
            live.reset();
        }
    }

    private static int referenceScan(byte[] chunk, int maxNalSize, List<byte[]> out) {
        byte[] pending = new byte[maxNalSize + 3];
        int size = 0, prefixSize = 0, zeroRun = 0, drops = 0;
        for (byte value : chunk) {
            if (value == 1 && zeroRun >= 2) {
                int nextPrefixSize = zeroRun + 1;
                if (prefixSize != 0 && size - zeroRun > maxNalSize) drops++;
                else if (prefixSize != 0 && size - zeroRun > prefixSize)
                    out.add(Arrays.copyOf(pending, size - zeroRun));
                prefixSize = nextPrefixSize;
                size = nextPrefixSize;
                for (int j = 0; j < nextPrefixSize - 1; j++) pending[j] = 0;
                pending[nextPrefixSize - 1] = 1;
            } else if (prefixSize != 0) {
                if (size < pending.length) pending[size++] = value;
                else { drops++; prefixSize = 0; size = 0; }
            }
            zeroRun = value == 0 ? Math.min(zeroRun + 1, 3) : 0;
        }
        if (prefixSize != 0 && size > maxNalSize) drops++;
        else if (prefixSize != 0 && size > prefixSize) out.add(Arrays.copyOf(pending, size));
        return drops;
    }

    public static void main(String[] args) {
        List<byte[]> units = new ArrayList<>();
        AnnexBReader reader = new AnnexBReader(8,
                (data, offset, length) -> units.add(Arrays.copyOfRange(data, offset, offset + length)));

        // AVC SPS followed by HEVC VPS. Both prefix widths split at every possible byte.
        byte[] sequence = bytes(9, 0, 0, 1, 0x67, 2, 0, 0, 0, 1, 0x40, 1, 7);
        for (int split = 0; split <= sequence.length; split++) {
            reader.append(Arrays.copyOfRange(sequence, 0, split), split);
            reader.append(Arrays.copyOfRange(sequence, split, sequence.length), sequence.length - split);
            reader.finish();
            expect(units, bytes(0, 0, 1, 0x67, 2), bytes(0, 0, 0, 1, 0x40, 1, 7));
        }

        // At the size limit (including prefix), lookahead must not discard the valid NAL.
        byte[] atLimit = bytes(0, 0, 1, 4, 5, 6, 7, 8, 0, 0, 0, 1);
        for (byte value : atLimit) reader.append(new byte[] {value}, 1);
        reader.finish();
        expect(units, bytes(0, 0, 1, 4, 5, 6, 7, 8));

        // Ignore an oversized unit and recover the next unit; never grow the buffer.
        byte[] oversized = bytes(0, 0, 1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0, 0, 1, 0x67, 2);
        reader.append(oversized, oversized.length);
        reader.finish();
        expect(units, bytes(0, 0, 1, 0x67, 2));

        // A reset between connections discards any incomplete data from the old sender.
        reader.append(bytes(0, 0), 2);
        reader.reset();
        reader.append(bytes(1, 0x40, 1), 3);
        reader.finish();
        expect(units);

        expectCodec(AnnexBReader.CodecMarker.AVC, 0, 0, 1, 0x67, 2);
        expectCodec(AnnexBReader.CodecMarker.HEVC, 0, 0, 0, 1, 0x40, 1, 7);
        expectCodec(AnnexBReader.CodecMarker.AVC, 0, 0, 0, 1, 0x47, 2);
        expectCodec(AnnexBReader.CodecMarker.NONE, 0, 0, 1, 0x40);
        expectCodec(AnnexBReader.CodecMarker.NONE, 0, 0, 0, 1, 0x40, 0, 7);
        expectCodec(AnnexBReader.CodecMarker.NONE, 0, 0, 0, 1, 0x40, 0x09, 7); // nonzero nuh_layer_id
        expectCodec(AnnexBReader.CodecMarker.NONE, 0, 0, 1, 0x67); // truncated AVC SPS missing profile_idc
        expectCodec(AnnexBReader.CodecMarker.NONE, 0, 0, 1, 0x65, 2);

        // Single-chunk at-limit boundary and overflow-right-at-zero-run recovery.
        reader.append(atLimit, atLimit.length);
        reader.finish();
        expect(units, bytes(0, 0, 1, 4, 5, 6, 7, 8));

        // Differential check against the original scalar state machine across chunk sizes.
        byte[] corpus = bytes(
                0x55, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x40, 1, 7, 0, 0, 0, 0, 1, 0x26, 1, 2, 3,
                0, 0, 1, 4, 5, 6, 7, 8, 0, 0, 0, 1, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 0, 0, 1, 0x68, 1,
                0, 0, 1, 1, 2, 3, 4, 5, 0, 0, 0, 0, 9, 0, 0, 1, 0x65, 0x88, 0, 0, 1, 0x41);
        List<byte[]> refUnits = new ArrayList<>();
        int refDrops = referenceScan(corpus, 8, refUnits);
        for (int step : new int[] {1, 2, 3, 4, 5, 7, 13, corpus.length}) {
            List<byte[]> gotUnits = new ArrayList<>();
            int[] gotDrops = {0};
            AnnexBReader diff = new AnnexBReader(8,
                    (data, offset, length) -> gotUnits.add(Arrays.copyOfRange(data, offset, offset + length)),
                    () -> gotDrops[0]++);
            for (int off = 0; off < corpus.length; off += step) {
                int len = Math.min(step, corpus.length - off);
                diff.append(Arrays.copyOfRange(corpus, off, off + len), len);
            }
            diff.finish();
            if (gotDrops[0] != refDrops || gotUnits.size() != refUnits.size()) {
                throw new AssertionError("Diff mismatch step=" + step + " drops=" + gotDrops[0] + "/" + refDrops
                        + " units=" + gotUnits.size() + "/" + refUnits.size());
            }
            for (int k = 0; k < refUnits.size(); k++) {
                if (!Arrays.equals(gotUnits.get(k), refUnits.get(k))) {
                    throw new AssertionError("Diff unit " + k + " step=" + step);
                }
            }
        }

        awaitDelimiter(bytes(0, 0, 1, 0x65, 2), bytes(0, 0, 0, 1, 0x09, 0xf0));
        awaitDelimiter(bytes(0, 0, 1, 0x26, 1, 2), bytes(0, 0, 0, 1, 0x46, 1, 0x50));

        // Every primary_pic_type and each possible byte pair, no false skip of
        // SPS/PPS, SEI, IDR, malformed delimiter or a valid HEVC header.
        for (int first=0; first<256; first++) for (int second=0; second<256; second++) {
            byte[] nal=bytes(0,0,1,first,second);
            boolean expected=first==9 && (second%32)==16;
            if (AnnexBReader.isAvcAccessUnitDelimiter(nal,3,nal.length)!=expected)
                throw new AssertionError("AUD classification mismatch");
        }
        if (AnnexBReader.isAvcAccessUnitDelimiter(bytes(0,0,1,9,0x10,0x11),3,6)
                || AnnexBReader.isAvcAccessUnitDelimiter(bytes(0,0,1,9),3,4)
                || AnnexBReader.isAvcAccessUnitDelimiter(bytes(9,0x10),-1,2)
                || AnnexBReader.isAvcAccessUnitDelimiter(bytes(9,0x10),0,3)
                || AnnexBReader.isAvcAccessUnitDelimiter(bytes(9,0x10),Integer.MAX_VALUE,Integer.MIN_VALUE+1))
            throw new AssertionError("Invalid AUD accepted");
        System.out.println("AnnexBReader regression fixtures passed");
    }
}
