package com.vrfusion.tracker;

public final class StereoGeometryTest {
    private static void size(StereoGeometry.Size actual, int width, int height) {
        if (actual.width != width || actual.height != height)
            throw new AssertionError("Expected " + width + "x" + height + ", got "
                    + actual.width + "x" + actual.height);
    }

    private static void near(float actual, float expected) {
        if (Float.isNaN(actual) || Float.isInfinite(actual) || Math.abs(actual - expected) > 0.001f)
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }


    private static void rect(StereoGeometry.Rect actual, float left, float top,
                             float right, float bottom) {
        near(actual.left, left);
        near(actual.top, top);
        near(actual.right, right);
        near(actual.bottom, bottom);
    }

    private static void contained(StereoGeometry.Rect rect, int width, int height) {
        if (rect.left < 0 || rect.top < 0 || rect.right > width || rect.bottom > height ||
                rect.width() < 0 || rect.height() < 0) {
            throw new AssertionError("Preview geometry escaped physical viewport");
        }
    }

    private static java.util.List<StereoGeometry.Line> marks(StereoGeometry.Placement p, boolean left,
                                                            StereoGeometry.Mark mark) {
        java.util.List<StereoGeometry.Line> result = new java.util.ArrayList<>();
        for (StereoGeometry.Line line : StereoGeometry.alignmentLines(p, left)) {
            StereoGeometry.Rect eye = left ? p.leftEye : p.rightEye;
            if (!(line.x1 >= eye.left && line.x2 <= eye.right && line.y1 >= eye.top && line.y2 <= eye.bottom &&
                    ((line.x1 == line.x2 && line.y1 < line.y2) || (line.y1 == line.y2 && line.x1 < line.x2))))
                throw new AssertionError("Schematic line escaped its own visible eye or was degenerate");
            if (line.mark == mark) result.add(line);
        }
        return result;
    }

    private static void checkAlignment() {
        StereoGeometry.Placement p = StereoGeometry.layout(2400, 1080, 2160, 1080, 1, 0, 0, 0);
        java.util.List<StereoGeometry.Line> left = marks(p, true, StereoGeometry.Mark.GRID);
        java.util.List<StereoGeometry.Line> right = marks(p, false, StereoGeometry.Mark.GRID);
        if (left.size() != 12 || right.size() != 12) throw new AssertionError("Incomplete paired grid");
        for (int i = 0; i < left.size(); ++i) {
            StereoGeometry.Line a = left.get(i), b = right.get(i);
            near(a.x1 - p.leftCenterX, b.x1 - p.rightCenterX);
            near(a.x2 - p.leftCenterX, b.x2 - p.rightCenterX);
            near(a.y1, b.y1); near(a.y2, b.y2);
        }
        java.util.List<StereoGeometry.Line> lt = marks(p, true, StereoGeometry.Mark.VERNIER);
        java.util.List<StereoGeometry.Line> rt = marks(p, false, StereoGeometry.Mark.VERNIER);
        if (lt.size() != 8 || rt.size() != 6) throw new AssertionError("Missing complementary ticks");
        near(lt.get(0).x1 - p.leftCenterX, -324);
        near(rt.get(0).x1 - p.rightCenterX, -216);
        near(lt.get(1).y1 - p.centerY, -324);
        near(rt.get(1).y1 - p.centerY, -216);
        // Actual requested shift and zoom are already included in the layout.
        for (int shift : new int[]{-60, 60}) {
            StereoGeometry.Placement moved = StereoGeometry.layout(2400, 1080, 2160, 1080, .8f, 60, 100, shift);
            for (boolean l : new boolean[]{true, false}) {
                java.util.List<StereoGeometry.Line> reticle = marks(moved, l, StereoGeometry.Mark.RETICLE);
                if (reticle.size() != 2) throw new AssertionError("Missing interior reticle");
                float x = l ? moved.leftCenterX : moved.rightCenterX;
                near((reticle.get(0).x1 + reticle.get(0).x2) / 2f, x);
                near(reticle.get(0).y1, moved.centerY);
                near(reticle.get(1).x1, x);
                near((reticle.get(1).y1 + reticle.get(1).y2) / 2f, moved.centerY);
            }
        }
        StereoGeometry.Placement clipped = StereoGeometry.layout(100, 50, 2160, 1080, 1.5f, 0, 90, 100);
        for (boolean l : new boolean[]{true, false}) {
            if (marks(clipped, l, StereoGeometry.Mark.GRID).isEmpty() ||
                    !marks(clipped, l, StereoGeometry.Mark.RETICLE).isEmpty())
                throw new AssertionError("Clipped center was moved or grid discarded");
        }
        StereoGeometry.Placement empty = StereoGeometry.layout(0, 1080, 2160, 1080, 1, 0, 0, 0);
        StereoGeometry.Placement masked = StereoGeometry.layout(37, 21, 2160, 1080, 1, 0, 200, 0);
        for (boolean l : new boolean[]{true, false}) {
            if (!StereoGeometry.alignmentLines(empty, l).isEmpty() || !StereoGeometry.alignmentLines(masked, l).isEmpty())
                throw new AssertionError("Empty or fully masked eye drew marks");
        }
    }

    private static void checkLayouts() {
        StereoGeometry.Placement ordinary = StereoGeometry.layout(2400, 1080, 2160, 1080, 1, 0, 0, 0);
        size(ordinary.fitted, 2160, 1080);
        rect(ordinary.frame, 120, 0, 2280, 1080);
        rect(ordinary.leftEye, 120, 0, 1200, 1080);
        rect(ordinary.rightEye, 1200, 0, 2280, 1080);
        near(ordinary.leftCenterX, 660);
        near(ordinary.rightCenterX, 1740);
        near(ordinary.centerY, 540);

        StereoGeometry.Placement positive = StereoGeometry.layout(2400, 1080, 2160, 1080, 1, 0, 100, 60);
        rect(positive.divider, 1150, 0, 1250, 1080);
        rect(positive.leftEye, 120, 0, 1140, 1080);
        rect(positive.rightEye, 1260, 0, 2280, 1080);
        near(positive.leftCenterX, 600);
        near(positive.rightCenterX, 1800);
        near(positive.dividerWidth, 100);

        StereoGeometry.Placement negative = StereoGeometry.layout(2400, 1080, 2160, 1080, 1, 0, 100, -60);
        rect(negative.leftEye, 180, 0, 1150, 1080);
        rect(negative.rightEye, 1250, 0, 2220, 1080);
        near(negative.leftCenterX, 720);
        near(negative.rightCenterX, 1680);

        StereoGeometry.Placement reduced = StereoGeometry.layout(2400, 1080, 2160, 1080, .5f, 100, 200, 27);
        rect(reduced.frame, 660, 370, 1740, 910);
        rect(reduced.divider, 1100, 0, 1300, 1080);
        rect(reduced.leftEye, 660, 370, 1100, 910);
        rect(reduced.rightEye, 1300, 370, 1740, 910);
        near(reduced.leftCenterX, 916.5f);
        near(reduced.rightCenterX, 1483.5f);
        near(reduced.centerY, 640);

        StereoGeometry.Placement cropped = StereoGeometry.layout(1919, 1080, 2160, 1080, 1.5f, 400, 17, 0);
        size(cropped.fitted, 1918, 959);
        rect(cropped.frame, -479.5f, 220.25f, 2397.5f, 1658.75f);
        rect(cropped.visibleFrame, 0, 220.25f, 1919, 1080);
        rect(cropped.divider, 951, 0, 968, 1080);

        StereoGeometry.Placement empty = StereoGeometry.layout(0, 100, 2160, 1080, 1, 0, 100, 0);
        rect(empty.visibleFrame, 0, 0, 0, 0);
        rect(empty.divider, 0, 0, 0, 0);
        StereoGeometry.Placement tiny = StereoGeometry.layout(37, 21, 2160, 1080, 1.5f, 400, 200, 100);
        near(tiny.dividerWidth, 37);
        near(tiny.leftEye.width(), 0);
        near(tiny.rightEye.width(), 0);

        near(StereoGeometry.clampPictureScale(Float.NaN), 1);
        near(StereoGeometry.clampPictureScale(Float.POSITIVE_INFINITY), 1);
        near(StereoGeometry.clampPictureScale(-1), .5f);
        near(StereoGeometry.clampPictureScale(3), 1.5f);
        near(StereoGeometry.clampHudScale(Float.NEGATIVE_INFINITY), 1);
        near(StereoGeometry.clampHudScale(0), .5f);
        near(StereoGeometry.clampHudScale(2), 1.6f);
        near(StereoGeometry.clampDivider(Integer.MAX_VALUE), 200);
        near(StereoGeometry.clampVerticalOffset(Integer.MIN_VALUE), -400);
        near(StereoGeometry.clampEyeShift(Integer.MIN_VALUE), -100);

        // A broad deterministic matrix verifies all clipped shapes stay inside the
        // physical viewport and divider never stretches with video or preview size.
        java.util.Random random = new java.util.Random(20261225L);
        for (int i = 0; i < 10000; i++) {
            int w = 1 + random.nextInt(3200);
            int h = 1 + random.nextInt(1800);
            int divider = random.nextInt(251);
            float scale = .2f + random.nextFloat() * 1.8f;
            int y = random.nextInt(1001) - 500;
            int shift = random.nextInt(281) - 140;
            StereoGeometry.Placement p = StereoGeometry.layout(w, h, 2160, 1080, scale, y, divider, shift);
            contained(p.visibleFrame, w, h);
            contained(p.leftEye, w, h);
            contained(p.rightEye, w, h);
            contained(p.divider, w, h);
            // Validate clipping of all line kinds, including odd/narrow viewports.
            marks(p, true, StereoGeometry.Mark.GRID);
            marks(p, false, StereoGeometry.Mark.GRID);
            near(p.divider.width(), Math.min(w, StereoGeometry.clampDivider(divider)));
            if (p.leftEye.width() > 0 && p.rightEye.width() > 0 &&
                    p.leftEye.right > p.rightEye.left) {
                throw new AssertionError("Visible eyes overlap");
            }
            if (p.dividerWidth > 0 && (p.leftEye.right > p.divider.left ||
                    p.rightEye.left < p.divider.right)) {
                throw new AssertionError("Image overlaps physical divider");
            }
            near(p.frame.width(), p.fitted.width * p.pictureScale);
            near(p.frame.height(), p.fitted.height * p.pictureScale);
            near(p.rightCenterX - p.leftCenterX,
                    p.fitted.width * p.pictureScale * .5f +
                    2 * StereoGeometry.sourceOffsetToPanel(StereoGeometry.clampEyeShift(shift),
                            2160, p.fitted.width, p.pictureScale));
        }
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
        checkLayouts();
        checkAlignment();
        System.out.println("Stereo geometry: square SBS, crop, actual-pixel divider, source shift, zoom, alignment schematic and 10000 preview bounds passed");
    }
}
