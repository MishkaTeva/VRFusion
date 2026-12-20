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
        expectCodec(AnnexBReader.CodecMarker.NONE, 0, 0, 1, 0x65, 2);

        awaitDelimiter(bytes(0, 0, 1, 0x65, 2), bytes(0, 0, 0, 1, 0x09, 0xf0));
        awaitDelimiter(bytes(0, 0, 1, 0x26, 1, 2), bytes(0, 0, 0, 1, 0x46, 1, 0x50));

        System.out.println("AnnexBReader regression fixtures passed");
    }
}
