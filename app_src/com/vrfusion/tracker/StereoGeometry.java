package com.vrfusion.tracker;

/** Encoded stereo geometry is independent of the physical phone panel. */
final class StereoGeometry {
    static final int EYE_SIZE = 1080;
    static final int STREAM_WIDTH = 2 * EYE_SIZE;
    static final int STREAM_HEIGHT = EYE_SIZE;

    static final class Size {
        final int width, height;
        Size(int width, int height) { this.width = width; this.height = height; }
    }

    private StereoGeometry() {}

    /** MediaCodec crop edges are inclusive; never expose codec alignment padding. */
    static Size visibleSize(int codedWidth, int codedHeight,
                            int cropLeft, int cropTop, int cropRight, int cropBottom) {
        if (codedWidth <= 0 || codedHeight <= 0) return new Size(STREAM_WIDTH, STREAM_HEIGHT);
        if (cropLeft >= 0 && cropTop >= 0 && cropRight >= cropLeft && cropBottom >= cropTop &&
                cropRight < codedWidth && cropBottom < codedHeight) {
            return new Size(cropRight - cropLeft + 1, cropBottom - cropTop + 1);
        }
        return new Size(codedWidth, codedHeight);
    }

    /** Largest centered integer-pixel fit, keeping two exact square eyes for a 2:1 frame. */
    static Size fit(int panelWidth, int panelHeight, int sourceWidth, int sourceHeight) {
        if (panelWidth <= 0 || panelHeight <= 0) return new Size(0, 0);
        if (sourceWidth <= 0 || sourceHeight <= 0) {
            sourceWidth = STREAM_WIDTH;
            sourceHeight = STREAM_HEIGHT;
        }
        if ((long) sourceWidth == 2L * sourceHeight && panelWidth >= 2) {
            int side = Math.min(panelWidth / 2, panelHeight);
            return new Size(2 * side, side);
        }
        if ((long) panelWidth * sourceHeight <= (long) panelHeight * sourceWidth) {
            return new Size(panelWidth, Math.max(1, (int) ((long) panelWidth * sourceHeight / sourceWidth)));
        }
        return new Size(Math.max(1, (int) ((long) panelHeight * sourceWidth / sourceHeight)), panelHeight);
    }

    static float sourceOffsetToPanel(int sourceOffset, int sourceWidth, int fittedWidth, float scale) {
        return sourceWidth > 0 ? (float) sourceOffset * fittedWidth / sourceWidth * scale : 0.0f;
    }

    static float eyeCenterX(int panelWidth, int fittedWidth, float scale, boolean left) {
        return panelWidth * 0.5f + (left ? -1 : 1) * fittedWidth * 0.25f * scale;
    }

    // Keep preference, remote command and preview limits identical.
    // NaN and infinity are rejected instead of poisoning View transforms.
    static float clampPictureScale(float value) {
        return Float.isNaN(value) || Float.isInfinite(value) ? 1f
                : Math.max(0.5f, Math.min(1.5f, value));
    }

    static float clampHudScale(float value) {
        return Float.isNaN(value) || Float.isInfinite(value) ? 1f
                : Math.max(0.5f, Math.min(1.6f, value));
    }

    static int clampVerticalOffset(int value) { return Math.max(-400, Math.min(400, value)); }
    static int clampDivider(int value) { return Math.max(0, Math.min(200, value)); }
    static int clampEyeShift(int value) { return Math.max(-100, Math.min(100, value)); }

    /** Continuous rectangle in viewport pixels (not density-independent UI units). */
    static final class Rect {
        final float left, top, right, bottom;

        Rect(float left, float top, float right, float bottom) {
            this.left = left;
            this.top = top;
            this.right = Math.max(left, right);
            this.bottom = Math.max(top, bottom);
        }

        float width() { return right - left; }
        float height() { return bottom - top; }

        Rect intersect(Rect bounds) {
            float l = clamp(left, bounds.left, bounds.right);
            float r = clamp(right, bounds.left, bounds.right);
            float t = clamp(top, bounds.top, bounds.bottom);
            float b = clamp(bottom, bounds.top, bounds.bottom);
            return new Rect(l, t, r, b);
        }

        private static float clamp(float value, float lo, float hi) {
            return Math.max(lo, Math.min(hi, value));
        }
    }

    static final class Placement {
        final Size fitted;
        /** Unclipped video bounds: may exceed the viewport when deliberately zoomed. */
        final Rect frame;
        final Rect visibleFrame;
        /** Independent black physical-pixel strip, anchored to the viewport center. */
        final Rect divider;
        /** Visible image content in each half, excluding source padding/divider/crop. */
        final Rect leftEye, rightEye;
        /** Optical content centers, including the driver's source-pixel shift. */
        final float leftCenterX, rightCenterX, centerY;
        final int dividerWidth;
        final float pictureScale;

        Placement(Size fitted, Rect frame, Rect visibleFrame, Rect divider,
                  Rect leftEye, Rect rightEye, float leftCenterX, float rightCenterX,
                  float centerY, int dividerWidth, float pictureScale) {
            this.fitted = fitted;
            this.frame = frame;
            this.visibleFrame = visibleFrame;
            this.divider = divider;
            this.leftEye = leftEye;
            this.rightEye = rightEye;
            this.leftCenterX = leftCenterX;
            this.rightCenterX = rightCenterX;
            this.centerY = centerY;
            this.dividerWidth = dividerWidth;
            this.pictureScale = pictureScale;
        }
    }

    /** Local schematic only: viewport-coordinate, independently clipped line segments. */
    enum Mark { GRID, RETICLE, VERNIER }
    static final class Line {
        final Mark mark;
        final float x1, y1, x2, y2;
        Line(Mark mark, float x1, float y1, float x2, float y2) {
            this.mark = mark; this.x1 = x1; this.y1 = y1; this.x2 = x2; this.y2 = y2;
        }
    }

    private static void clippedLine(java.util.ArrayList<Line> lines, Rect eye, Mark mark,
                                    float x1, float y1, float x2, float y2) {
        // Every caller supplies an increasing horizontal or vertical segment.
        if (x1 == x2 && x1 >= eye.left && x1 < eye.right) {
            y1 = Math.max(y1, eye.top); y2 = Math.min(y2, eye.bottom);
            if (y2 > y1) lines.add(new Line(mark, x1, y1, x2, y2));
        } else if (y1 == y2 && y1 >= eye.top && y1 < eye.bottom) {
            x1 = Math.max(x1, eye.left); x2 = Math.min(x2, eye.right);
            if (x2 > x1) lines.add(new Line(mark, x1, y1, x2, y2));
        }
    }

    /** Fixed paired grid and complementary horizontal/vertical index ticks. The
     * scale comes from the same uncut frame for both eyes; centers are never moved
     * to compensate for clipping. No physical or biometric calibration units. */
    static java.util.List<Line> alignmentLines(Placement p, boolean left) {
        java.util.ArrayList<Line> lines = new java.util.ArrayList<>();
        Rect eye = left ? p.leftEye : p.rightEye;
        float x = left ? p.leftCenterX : p.rightCenterX, y = p.centerY;
        float unit = Math.min(p.frame.width() * .5f, p.frame.height()) / 10f;
        if (eye.width() <= 0 || eye.height() <= 0 || !Float.isFinite(unit) || unit <= 0
                || !Float.isFinite(x) || !Float.isFinite(y)) return lines;
        for (int i = -3; i <= 3; i++) {
            if (i == 0) continue;
            clippedLine(lines, eye, Mark.GRID, x + i * unit, y - 3 * unit, x + i * unit, y + 3 * unit);
            clippedLine(lines, eye, Mark.GRID, x - 3 * unit, y + i * unit, x + 3 * unit, y + i * unit);
        }
        if (x >= eye.left && x < eye.right && y >= eye.top && y < eye.bottom) {
            clippedLine(lines, eye, Mark.RETICLE, x - unit, y, x + unit, y);
            clippedLine(lines, eye, Mark.RETICLE, x, y - unit, x, y + unit);
        }
        // Complementary ticks are a visual index, not a subpixel Vernier scale.
        for (int i = -3; i <= 3; i++) {
            if (((i + 3) & 1) != (left ? 0 : 1)) continue;
            clippedLine(lines, eye, Mark.VERNIER, x + i * unit, y + 3.25f * unit,
                    x + i * unit, y + 4f * unit);
            clippedLine(lines, eye, Mark.VERNIER, x + 3.25f * unit, y + i * unit,
                    x + 4f * unit, y + i * unit);
        }
        return lines;
    }

    /**
     * Single authority for the live surface, reticles and settings schematic.
     * The uniform zoom is relative to aspect-fit; positive vertical offset moves down
     * in viewport pixels. A positive source-pixel shift moves the left content left
     * and right content right, cropping/padding each source eye separately as the
     * driver does. It does NOT represent biometric IPD in millimeters.
     * The divider masks the exact requested viewport-pixel width independent of zoom.
     * Preview should use the actual viewport dimensions here, then scale this whole
     * placement to its own canvas, rather than reinterpreting offsets as canvas pixels.
     */
    static Placement layout(int panelWidth, int panelHeight, int sourceWidth, int sourceHeight,
                            float pictureScale, int offsetY, int dividerPx, int sourceEyeShiftPx) {
        final float scale = clampPictureScale(pictureScale);
        if (panelWidth <= 0 || panelHeight <= 0) {
            Rect empty = new Rect(0, 0, 0, 0);
            return new Placement(new Size(0, 0), empty, empty, empty, empty, empty,
                    0, 0, 0, 0, scale);
        }
        if (sourceWidth <= 0 || sourceHeight <= 0) {
            sourceWidth = STREAM_WIDTH;
            sourceHeight = STREAM_HEIGHT;
        }
        Size fitted = fit(panelWidth, panelHeight, sourceWidth, sourceHeight);
        // Match FrameLayout CENTER gravity and the view center pivot, including odd dimensions.
        float cx = (panelWidth - fitted.width) / 2 + fitted.width * 0.5f;
        float cy = (panelHeight - fitted.height) / 2 + fitted.height * 0.5f + clampVerticalOffset(offsetY);
        float halfWidth = fitted.width * scale * 0.5f;
        float halfHeight = fitted.height * scale * 0.5f;
        Rect panel = new Rect(0, 0, panelWidth, panelHeight);
        Rect frame = new Rect(cx - halfWidth, cy - halfHeight, cx + halfWidth, cy + halfHeight);
        Rect visibleFrame = frame.intersect(panel);

        int dw = Math.min(panelWidth, clampDivider(dividerPx));
        // Match gravity=CENTER_HORIZONTAL integer layout for odd pixel widths.
        int dl = (panelWidth - dw) / 2;
        Rect divider = new Rect(dl, 0, dl + dw, panelHeight);
        Rect leftPanel = new Rect(0, 0, dl, panelHeight);
        Rect rightPanel = new Rect(dl + dw, 0, panelWidth, panelHeight);
        // With no divider, the eye seam stays exactly at the frame center, even on odd widths.
        if (dw == 0) {
            leftPanel = new Rect(0, 0, cx, panelHeight);
            rightPanel = new Rect(cx, 0, panelWidth, panelHeight);
        }

        float shift = sourceOffsetToPanel(clampEyeShift(sourceEyeShiftPx), sourceWidth, fitted.width, scale);
        Rect leftSource = new Rect(frame.left, frame.top, cx, frame.bottom);
        Rect rightSource = new Rect(cx, frame.top, frame.right, frame.bottom);
        Rect leftContent = new Rect(leftSource.left - shift, frame.top, leftSource.right - shift, frame.bottom)
                .intersect(leftSource).intersect(leftPanel);
        Rect rightContent = new Rect(rightSource.left + shift, frame.top, rightSource.right + shift, frame.bottom)
                .intersect(rightSource).intersect(rightPanel);
        float leftCenter = cx - halfWidth * 0.5f - shift;
        float rightCenter = cx + halfWidth * 0.5f + shift;
        return new Placement(fitted, frame, visibleFrame, divider, leftContent, rightContent,
                leftCenter, rightCenter, cy, dw, scale);
    }
}
