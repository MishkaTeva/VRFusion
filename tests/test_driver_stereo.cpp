#include "../driver_vrfusion/src/stereo_layout.h"
#include <cassert>
#include <cstdio>
#include <vector>

using namespace vrfusion;
static std::uint8_t pixel(const std::vector<std::uint8_t>& v, int x, int y) {
    return v[std::size_t(y)*kStereoPitch + x*4];
}
static void fillEyes(std::vector<std::uint8_t>& v, int width, int height, int pitch) {
    for (int y=0; y<height; ++y) {
        std::memset(v.data()+std::size_t(y)*pitch, 17, width/2*4);
        std::memset(v.data()+std::size_t(y)*pitch+width/2*4, 223, width/2*4);
    }
}
int main() {
    std::vector<std::uint8_t> dst(kStereoFrameBytes, 99);
    std::vector<std::uint8_t> src(kStereoFrameBytes);
    fillEyes(src,kStereoWidth,kStereoHeight,kStereoPitch);
    CopyStereoRgba(dst.data(),src.data(),kStereoWidth,kStereoHeight,kStereoPitch,0);
    assert(dst==src);
    for (int shift : {-120, 120}) {
        CopyStereoRgba(dst.data(),src.data(),kStereoWidth,kStereoHeight,kStereoPitch,shift);
        // Each eye has exactly the same colors on both sides of the seam.
        assert(pixel(dst,540,540)==17 && pixel(dst,1620,540)==223);
        assert(pixel(dst,1079,540)==(shift>0 ? 0 : 17));
        assert(pixel(dst,1080,540)==(shift>0 ? 0 : 223));
        assert(pixel(dst,0,540)==(shift>0 ? 17 : 0));
        assert(pixel(dst,2159,540)==(shift>0 ? 223 : 0));
    }
    for (int width : {1920, 2400}) {
        const int pitch=width*4+32, height=1000;
        std::vector<std::uint8_t> padded(std::size_t(pitch)*height, 99);
        fillEyes(padded,width,height,pitch);
        CopyStereoRgba(dst.data(),padded.data(),width,height,pitch,0);
        const auto narrow=width<kStereoWidth;
        assert(pixel(dst,540,540)==17 && pixel(dst,1620,540)==223);
        assert(pixel(dst,0,540)==(narrow ? 0 : 17));
        assert(pixel(dst,1079,540)==(narrow ? 0 : 17));
        assert(pixel(dst,1080,540)==(narrow ? 0 : 223));
        assert(pixel(dst,540,0)==0 && pixel(dst,540,1079)==0);
        CopyStereoRgba(dst.data(),padded.data(),width,height,pitch,120);
        for(int x=0;x<kStereoWidth;++x) {
            auto c=pixel(dst,x,540);
            assert(c==0 || c==(x<kEyeWidth ? 17 : 223));
        }
    }
    std::vector<std::uint8_t> camera(kCameraRgbaBytes, 50);
    DrawStereoCamera(dst.data(),camera.data(),false);
    assert(pixel(dst,540,134)==0 && pixel(dst,540,135)==50);
    assert(pixel(dst,1620,944)==50 && pixel(dst,1620,945)==0);
    assert(pixel(dst,1079,540)==50 && pixel(dst,1080,540)==50);
    CopyStereoRgba(dst.data(),src.data(),kStereoWidth,kStereoHeight,kStereoPitch,0);
    DrawStereoCamera(dst.data(),camera.data(),true);
    assert(pixel(dst,379,800)==17 && pixel(dst,380,800)==0);
    assert(pixel(dst,382,800)==50 && pixel(dst,1080+382,800)==50);
    assert(pixel(dst,700,800)==17 && pixel(dst,1080+700,800)==223);
    std::puts("square stereo: copy, pitch, padding, IPD and camera geometry pass");
}
