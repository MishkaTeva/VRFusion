package com.vrfusion.tracker;

public final class StereoGeometryTest {
    private static void size(StereoGeometry.Size actual, int width, int height) {
        if (actual.width != width || actual.height != height)
            throw new AssertionError("Expected " + width + "x" + height + ", got "
                    + actual.width + "x" + actual.height);
    }

    private static void near(float actual, float expected) {
        if (Math.abs(actual - expected) > 0.001f)
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    public static void main(String[] args) {
        final int width = StereoGeometry.STREAM_WIDTH, height = StereoGeometry.STREAM_HEIGHT;
        if (width != 2160 || height != 1080) throw new AssertionError("Square SBS contract");
        size(StereoGeometry.visibleSize(2176, 1088, 0, 0, 2159, 1079), width, height);
        size(StereoGeometry.visibleSize(2176, 1088, 8, 4, 2167, 1083), width, height);
        size(StereoGeometry.visibleSize(1920, 1088, 0, 0, 1919, 1079), 1920, 1080);
        size(StereoGeometry.visibleSize(1920, 1080, 5, 0, 2000, 1079), 1920, 1080);
        size(StereoGeometry.fit(2400, 1080, width, height), 2160, 1080);
        size(StereoGeometry.fit(2340, 1080, width, height), 2160, 1080);
        size(StereoGeometry.fit(1920, 1080, width, height), 1920, 960);
        size(StereoGeometry.fit(1919, 1080, width, height), 1918, 959);
        size(StereoGeometry.fit(2160, 1080, width, height), 2160, 1080);
        size(StereoGeometry.fit(2400, 1080, 1920, 1080), 1920, 1080);
        size(StereoGeometry.fit(0, 0, width, height), 0, 0);
        near(StereoGeometry.eyeCenterX(2400, 2160, 1, true), 660);
        near(StereoGeometry.eyeCenterX(2400, 2160, 1, false), 1740);
        near(StereoGeometry.eyeCenterX(2400, 2160, 0.5f, true), 930);
        near(StereoGeometry.eyeCenterX(2400, 2160, 0.5f, false), 1470);
        near(StereoGeometry.sourceOffsetToPanel(27, 2160, 1920, 1), 24);
        near(StereoGeometry.sourceOffsetToPanel(-27, 2160, 1920, 0.5f), -12);
        near(StereoGeometry.sourceOffsetToPanel(18, 1920, 1920, 1.5f), 27);
        near(StereoGeometry.sourceOffsetToPanel(6, 0, 1920, 1), 0);
        System.out.println("Stereo geometry: exact square SBS, codec crop, aspect fit, HUD centers and IPD passed");
    }
}
