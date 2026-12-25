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
}
