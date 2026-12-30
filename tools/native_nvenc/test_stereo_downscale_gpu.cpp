#define NOMINMAX
#undef NDEBUG
#include "stereo_downscale_gpu.h"
#include <cassert>
#include <cstdio>
#include <vector>
#include <random>
#include <algorithm>
#include <initializer_list>
using namespace vrfusion_native::downscale;
namespace {
struct Device {ComPtr<ID3D11Device> d;ComPtr<ID3D11DeviceContext> c;
 Device(){D3D_FEATURE_LEVEL level=D3D_FEATURE_LEVEL_11_0;assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&c)));}
};
D3D11_TEXTURE2D_DESC desc(unsigned w,unsigned h,DXGI_FORMAT fmt=DXGI_FORMAT_R8G8B8A8_UNORM){D3D11_TEXTURE2D_DESC v{};v.Width=w;v.Height=h;v.Format=fmt;v.MipLevels=1;v.ArraySize=1;v.SampleDesc.Count=1;v.Usage=D3D11_USAGE_DEFAULT;v.BindFlags=D3D11_BIND_SHADER_RESOURCE;return v;}
Pixel pattern(unsigned x,unsigned y){const bool right=x>=kSourceEye;const auto local=x%kSourceEye;const uint8_t c=static_cast<uint8_t>((local*37+y*17)%256);const uint8_t a=static_cast<uint8_t>((x+y)%256);return right?Pixel{0,c,255,a}:Pixel{255,c,0,a};}
ComPtr<ID3D11Texture2D> make(Device& g,int mode){auto d=desc(kSourceWidth,kSourceHeight);std::vector<Pixel> pixels(static_cast<size_t>(kSourceWidth)*kSourceHeight);
 for(unsigned y=0;y<kSourceHeight;++y)for(unsigned x=0;x<kSourceWidth;++x){auto& p=pixels[static_cast<size_t>(y)*kSourceWidth+x];p=mode==0?pattern(x,y):mode==1?Pixel{0,0,0,255}:x<kSourceEye?Pixel{255,0,0,255}:Pixel{0,0,255,255};}
 D3D11_SUBRESOURCE_DATA data{};data.pSysMem=pixels.data();data.SysMemPitch=kSourceWidth*4;ComPtr<ID3D11Texture2D> t;assert(SUCCEEDED(g.d->CreateTexture2D(&d,&data,&t)));return t;}
Source source(){return {1,kSourceWidth,kSourceHeight,kSourceFormat,1,1,1};}
Plan plan(unsigned n){const auto s=source();return MakePlan({true,2,Codec::H264Sdr,n,60.},s,{1,2,Codec::H264Sdr,2*n,n,60.,true});}
FrameEvidence frame(){return {2,3,3,10,9,true,true};}
void run(Device& g,unsigned n,int mode){const auto p=plan(n);auto src=make(g,mode);GpuAreaScaler scaler(g.d.Get(),p,source(),src.Get());auto bad=frame();bad.currentEpoch=4;assert(!scaler.Dispatch(g.c.Get(),source(),bad));bad=frame();bad.keyHeld=false;assert(!scaler.Dispatch(g.c.Get(),source(),bad));
 assert(scaler.Dispatch(g.c.Get(),source(),frame()));auto d=desc(p.Width(),p.Height());d.BindFlags=0;d.Usage=D3D11_USAGE_STAGING;d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;ComPtr<ID3D11Texture2D> staging;assert(SUCCEEDED(g.d->CreateTexture2D(&d,nullptr,&staging)));g.c->CopyResource(staging.Get(),scaler.Output());D3D11_MAPPED_SUBRESOURCE map{};assert(SUCCEEDED(g.c->Map(staging.Get(),0,D3D11_MAP_READ,0,&map)));assert(map.RowPitch>=p.Width()*4);
 const auto read=[&](unsigned x,unsigned y){return mode==0?pattern(x,y):mode==1?Pixel{0,0,0,255}:x<kSourceEye?Pixel{255,0,0,255}:Pixel{0,0,255,255};};
 unsigned checked=0,maxErr=0;auto compare=[&](unsigned x,unsigned y){const auto ref=ReferencePixel(p,x,y,read);assert(ref);const auto* row=static_cast<const uint8_t*>(map.pData)+static_cast<size_t>(y)*map.RowPitch+4*x;for(size_t i=0;i<4;++i){const auto error=static_cast<unsigned>(std::abs(static_cast<int>(row[i])-static_cast<int>((*ref)[i])));maxErr=std::max(maxErr,error);assert(error<=1);}if(mode==2){assert(row[x<n?0:2]==255);assert(row[x<n?2:0]==0);}++checked;};
 if(mode!=0||n==540){for(unsigned y=0;y<n;++y)for(unsigned x=0;x<2*n;++x)compare(x,y);}else{for(unsigned y=0;y<n;++y)for(unsigned x:{0u,n-1,n,2*n-1})compare(x,y);std::mt19937 rng(12345);for(unsigned i=0;i<8000;++i)compare(static_cast<unsigned>(rng()%(2*n)),static_cast<unsigned>(rng()%n));}
 g.c->Unmap(staging.Get(),0);std::printf("H2 GPU %ux%u fixture=%d checked=%u max_UNORM_error=%u\n",2*n,n,mode,checked,maxErr);
}
}
int main(){Device g;for(unsigned n:{540u,720u,998u,1078u})run(g,n,0);run(g,720,1);run(g,720,2);
 auto t=make(g,0);bool rejected=false;try{GpuAreaScaler bad(g.d.Get(),plan(1080),source(),t.Get());}catch(const std::invalid_argument&){rejected=true;}assert(rejected);
 auto invalid=desc(1280,720);ComPtr<ID3D11Texture2D> wrong;assert(SUCCEEDED(g.d->CreateTexture2D(&invalid,nullptr,&wrong)));rejected=false;try{GpuAreaScaler bad(g.d.Get(),plan(720),source(),wrong.Get());}catch(const std::invalid_argument&){rejected=true;}assert(rejected);
 std::puts("H2_STEREO_DOWNSCALE_GPU_PASS");}
