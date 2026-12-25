#pragma once

namespace vrfusion {

// Optical adjustment is in encoded pixels, not physical IPD millimetres.
constexpr int kMaxViewportShift = 120;
constexpr int ClampViewportShift(int shift) {
    return shift < -kMaxViewportShift ? -kMaxViewportShift :
        (shift > kMaxViewportShift ? kMaxViewportShift : shift);
}

struct EyeShiftRegion {
    int sourceX, destinationX, width;
};

// For an exact equal-size side-by-side source/destination only. The destination
// is cleared before each eye is copied. Positive shift moves the eyes outward;
// neither source nor destination ever crosses the central dividing line.
constexpr EyeShiftRegion ExactEyeShift(int eye, int eyeWidth, int shift) {
    shift = ClampViewportShift(shift);
    const int delta = eye == 0 ? -shift : shift;
    const int origin = eye * eyeWidth;
    const int magnitude = delta < 0 ? -delta : delta;
    if (eyeWidth <= 0 || magnitude >= eyeWidth) return {origin, origin, 0};
    return {origin + (delta < 0 ? -delta : 0),
        origin + (delta > 0 ? delta : 0), eyeWidth - magnitude};
}

} // namespace vrfusion
