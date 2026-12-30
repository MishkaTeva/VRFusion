#undef NDEBUG
#include "stereo_layout.h"
#include <algorithm>
#include <cassert>
#include <chrono>
#include <cstdio>
#include <random>
#include <vector>
#include <limits>
#include <utility>
using namespace vrfusion;
namespace {
constexpr size_t kGuard=19;
struct Layout{int w,h,shift;size_t pitch;};
std::vector<uint8_t> Src(const Layout& l){
    std::vector<uint8_t> v(kGuard+l.pitch*size_t(l.h)+kGuard,0xCE);
    std::mt19937 rng(61230);
    for(int y=0;y<l.h;++y)for(int x=0;x<l.w;++x){
        const size_t p=kGuard+size_t(y)*l.pitch+size_t(x)*4;
        v[p]=uint8_t(rng()%256);v[p+1]=uint8_t(rng()%256);v[p+2]=uint8_t(rng()%256);v[p+3]=uint8_t(rng()%256);
    }
    return v;
}
void TwoPass(uint8_t* d,const uint8_t* s,const Layout& a){
    CopyStereoRgba(d,s,a.w,a.h,a.pitch,a.shift);
    for(size_t p=0;p<kStereoFrameBytes;p+=4)std::swap(d[p],d[p+2]);
}
void Fused(uint8_t* d,const uint8_t* s,const Layout& a){
    CopyStereoBgraAsRgba(d,s,a.w,a.h,a.pitch,a.shift);
}
void Check(const Layout& a){
    auto src=Src(a);const auto untouched=src;const auto* s=src.data()+kGuard;
    std::vector<uint8_t> old(kGuard+kStereoFrameBytes+kGuard,0xA7),now=old,rgba=old;
    auto* out=now.data()+kGuard;auto* prev=old.data()+kGuard;
    TwoPass(prev,s,a);Fused(out,s,a);
    assert(old==now&&src==untouched);
    CopyStereoRgba(rgba.data()+kGuard,s,a.w,a.h,a.pitch,a.shift);
    const int shift=ClampViewportShift(a.shift);
    for(int y=0;y<kStereoHeight;++y)for(int x=0;x<kStereoWidth;++x){
        const int eye=x/kEyeWidth;
        const int sy=y-(kEyeHeight-a.h)/2;
        const int sx=x%kEyeWidth-(kEyeWidth-a.w/2)/2-(eye==0?-shift:shift);
        const auto i=size_t(y)*kStereoPitch+size_t(x)*4;
        const bool valid=sy>=0&&sy<a.h&&sx>=0&&sx<a.w/2;
        const auto pos=valid?size_t(sy)*a.pitch+size_t(eye*(a.w/2)+sx)*4:0;
        for(size_t c=0;c<4;++c){const size_t b=c==0?2:c==2?0:c;assert(out[i+c]==(valid?s[pos+b]:0));assert(rgba[kGuard+i+c]==(valid?s[pos+c]:0));}
    }
    for(size_t i=0;i<kGuard;++i){assert(now[i]==0xA7&&now[kGuard+kStereoFrameBytes+i]==0xA7);}
    std::vector<uint8_t> cam(kCameraRgbaBytes);for(size_t i=0;i<cam.size();i+=4){cam[i]=31;cam[i+1]=199;cam[i+2]=73;cam[i+3]=14;}
    DrawStereoCamera(out,cam.data(),true);DrawStereoCamera(prev,cam.data(),true);assert(old==now);
    const size_t mid=size_t(kCameraPipY+12)*kStereoPitch+size_t(kCameraPipX+12)*4;
    assert(out[mid]==31&&out[mid+1]==199&&out[mid+2]==73&&out[mid+3]==14);
}
volatile uint64_t sink=0;
using Clock=std::chrono::steady_clock;
using Copy=void(*)(uint8_t*,const uint8_t*,const Layout&);
#if defined(_MSC_VER)
__declspec(noinline)
#elif defined(__GNUC__)
__attribute__((noinline))
#endif
double Measure(Copy fn,uint8_t* d,const uint8_t* s,const Layout& a,unsigned i){
    const auto t=Clock::now();fn(d,s,a);const auto elapsed=Clock::now()-t;
    const auto p=(size_t(i)*7919u)%kStereoFrameBytes;sink=sink+d[p];
    return std::chrono::duration<double,std::micro>(elapsed).count();
}
double Quantile(std::vector<double> d,double q){std::sort(d.begin(),d.end());return d[size_t(double(d.size()-1)*q)];}
void Bench(Layout a,const char* name){
    auto src=Src(a);std::vector<uint8_t> dst(kStereoFrameBytes+kGuard);auto* d=dst.data()+kGuard;const auto* s=src.data()+kGuard;
    for(unsigned i=0;i<16;++i){Measure(TwoPass,d,s,a,i);Measure(Fused,d,s,a,i);}
    std::vector<double> old,now;
    for(unsigned i=0;i<120;++i){
        if(i&1){now.push_back(Measure(Fused,d,s,a,i));old.push_back(Measure(TwoPass,d,s,a,i));}
        else {old.push_back(Measure(TwoPass,d,s,a,i));now.push_back(Measure(Fused,d,s,a,i));}
    }
    std::printf("%s old_median_us=%.2f old_p95_us=%.2f fused_median_us=%.2f fused_p95_us=%.2f\n",name,Quantile(old,.5),Quantile(old,.95),Quantile(now,.5),Quantile(now,.95));
}
}
int main(int argc,char** argv){
    unsigned cases=0;
    for(const auto& dims:{std::pair<int,int>{2160,1080},{1920,999},{2400,1201},{2,1},{4,3},{14,17},{2180,1081}}){
        for(int shift:{-999,-120,-1,0,1,120,999}){Check({dims.first,dims.second,shift,size_t(dims.first)*4+((shift&1)?3u:32u)});++cases;}
    }
    Check({2160,1080,0,8640});++cases;
    std::vector<uint8_t> d(kStereoFrameBytes,0xAB);const uint8_t x[4]={1,2,3,4};
    const Layout invalid[]={{0,1,0,4},{3,1,0,12},{2,0,0,8},{2,1,0,7},{-2,1,0,8}};
    for(auto a:invalid){std::fill(d.begin(),d.end(),uint8_t{0xAB});Fused(d.data(),x,a);assert(std::all_of(d.begin(),d.end(),[](uint8_t b){return b==0;}));}
    std::fill(d.begin(),d.end(),uint8_t{0xAB});Fused(d.data(),nullptr,{2160,1080,0,8640});assert(std::all_of(d.begin(),d.end(),[](uint8_t b){return b==0;}));
    std::printf("I5_BGRA_BYTE_PARITY_PASS valid=%u invalid=6\n",cases);
    if(argc==2&&std::strcmp(argv[1],"--benchmark")==0){
        Bench({2160,1080,0,8640},"native");
        Bench({2160,1080,0,8704},"padded");
        Bench({2160,1080,120,8704},"shifted");
        Bench({1920,999,-120,7712},"narrow");
        Bench({2400,1201,120,9632},"cropped");
        std::printf("checksum=%llu\n",static_cast<unsigned long long>(sink));
    }
}
