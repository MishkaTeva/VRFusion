#define NOMINMAX
#undef NDEBUG
#include <d3d11.h>
#include "sdr_luma_contrast_gpu.h"
#include <cassert>
#include <cstdio>
#include <vector>
#include <random>
#include <algorithm>
#pragma comment(lib,"d3d11.lib")
using namespace vrfusion_native::sdr_luma_contrast;
using Microsoft::WRL::ComPtr;
namespace {
struct Device {
    ComPtr<ID3D11Device> d;
    ComPtr<ID3D11DeviceContext> c;
    ComPtr<ID3D11ComputeShader> shader;
    Device() {
        D3D_FEATURE_LEVEL level=D3D_FEATURE_LEVEL_11_0;
        assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&c)));
        UINT support=0;
        assert(SUCCEEDED(d->CheckFormatSupport(DXGI_FORMAT_R8G8B8A8_UNORM,&support)));
        assert((support&D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW)!=0);
        ComPtr<ID3DBlob> code;std::string error;
        if(!CompileHlslBytecode(code,error)){std::fprintf(stderr,"%s\n",error.c_str());std::exit(1);}
        assert(SUCCEEDED(d->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader)));
    }
};
D3D11_TEXTURE2D_DESC Desc(UINT w,UINT h,UINT bind) {
    D3D11_TEXTURE2D_DESC d{}; d.Width=w;d.Height=h;d.MipLevels=1;d.ArraySize=1;d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;d.SampleDesc.Count=1;d.Usage=D3D11_USAGE_DEFAULT;d.BindFlags=bind;return d;
}
std::vector<uint8_t> Dispatch(Device& g,UINT w,UINT h,const std::vector<uint8_t>& in,const GpuParams& p) {
    assert(p.width==w&&p.height==h&&in.size()==static_cast<size_t>(w)*h*4);
    auto sd=Desc(w,h,D3D11_BIND_SHADER_RESOURCE);
    D3D11_SUBRESOURCE_DATA init{};init.pSysMem=in.data();init.SysMemPitch=w*4;
    ComPtr<ID3D11Texture2D> source,dest,stage;
    assert(SUCCEEDED(g.d->CreateTexture2D(&sd,&init,&source)));
    auto dd=Desc(w,h,D3D11_BIND_UNORDERED_ACCESS);assert(SUCCEEDED(g.d->CreateTexture2D(&dd,nullptr,&dest)));
    ComPtr<ID3D11ShaderResourceView> srv;ComPtr<ID3D11UnorderedAccessView> uav;
    assert(SUCCEEDED(g.d->CreateShaderResourceView(source.Get(),nullptr,&srv)));
    assert(SUCCEEDED(g.d->CreateUnorderedAccessView(dest.Get(),nullptr,&uav)));
    D3D11_BUFFER_DESC b{};b.ByteWidth=static_cast<UINT>(sizeof(p));b.Usage=D3D11_USAGE_IMMUTABLE;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
    D3D11_SUBRESOURCE_DATA constants{};constants.pSysMem=&p;ComPtr<ID3D11Buffer> cb;
    assert(SUCCEEDED(g.d->CreateBuffer(&b,&constants,&cb)));
    auto* s=srv.Get();auto* u=uav.Get();auto* buffer=cb.Get();
    g.c->CSSetShader(g.shader.Get(),nullptr,0);g.c->CSSetShaderResources(0,1,&s);g.c->CSSetUnorderedAccessViews(0,1,&u,nullptr);g.c->CSSetConstantBuffers(0,1,&buffer);
    g.c->Dispatch((w+15)/16,(h+15)/16,1);
    s=nullptr;u=nullptr;buffer=nullptr;
    g.c->CSSetShaderResources(0,1,&s);g.c->CSSetUnorderedAccessViews(0,1,&u,nullptr);g.c->CSSetConstantBuffers(0,1,&buffer);g.c->CSSetShader(nullptr,nullptr,0);
    dd.BindFlags=0;dd.Usage=D3D11_USAGE_STAGING;dd.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    assert(SUCCEEDED(g.d->CreateTexture2D(&dd,nullptr,&stage)));g.c->CopyResource(stage.Get(),dest.Get());
    D3D11_MAPPED_SUBRESOURCE map{};assert(SUCCEEDED(g.c->Map(stage.Get(),0,D3D11_MAP_READ,0,&map)));assert(map.RowPitch>=w*4);
    std::vector<uint8_t> out(in.size());for(UINT y=0;y<h;++y)std::memcpy(out.data()+static_cast<size_t>(y)*w*4,static_cast<const uint8_t*>(map.pData)+static_cast<size_t>(y)*map.RowPitch,w*4);
    g.c->Unmap(stage.Get(),0);return out;
}
std::vector<uint8_t> Pattern(UINT w,UINT h,bool flat) {
    std::vector<uint8_t> in(static_cast<size_t>(w)*h*4);
    std::mt19937 rng(61230);
    for(UINT y=0;y<h;++y)for(UINT x=0;x<w;++x){
        const auto o=(static_cast<size_t>(y)*w+x)*4;
        // A colored random/glyph-like narrow edge field; disjoint eye palettes.
        if(flat){in[o]=uint8_t(x<w/2?230:19);in[o+1]=uint8_t(x<w/2?15:191);in[o+2]=uint8_t(x<w/2?44:225);}
        else{
            unsigned local=x%(w/2);
            const unsigned v=unsigned(rng()%160)+48;
            const unsigned band=(local/3+y/5)%5;
            in[o]=uint8_t((v+(x<w/2?band*7:31))%256);
            in[o+1]=uint8_t((v+band*13)%256);
            in[o+2]=uint8_t((v+(x<w/2?41:band*17))%256);
        }
        in[o+3]=uint8_t((x+3*y)%256);
    }
    return in;
}
uint64_t total=0;
void Check(Device& g,UINT w,UINT h,Mode mode,Config cfg,const char* label,bool flat=false) {
    FrameMeta meta{mode,w,h,w*4,kExpectedRgba8Format,cfg.generation,1,false,false};
    const auto in=Pattern(w,h,flat);
    std::vector<uint8_t> ref(in.size());const auto result=ApplyCpuOracle(cfg,meta,in.data(),ref.data(),ref.size());assert(result.applied);
    GpuParams p{};assert(PackGpuParams(cfg,meta,p)==RejectReason::None&&p.enabled==1);
    const auto out=Dispatch(g,w,h,in,p);
    uint64_t changed=0,exact=0;int maxError=0;
    for(UINT y=0;y<h;++y)for(UINT x=0;x<w;++x){
        const auto offset=[&](UINT xx,UINT yy){return (static_cast<size_t>(yy)*w+xx)*4;};
        const auto o=offset(x,y);
        const auto luma=[&](size_t k){return 2126*int(in[k])+7152*int(in[k+1])+722*int(in[k+2]);};
        const int center=luma(o);const UINT lo=x<w/2?0:w/2,hi=x<w/2?w/2-1:w-1;
        const int neighbors[]={center,luma(offset(x>lo?x-1:lo,y)),luma(offset(x<hi?x+1:hi,y)),luma(offset(x,y>0?y-1:0)),luma(offset(x,y+1<h?y+1:h-1))};
        const int delta=int(out[o])-int(in[o]);if(delta!=0)++changed;
        assert(int(out[o+1])-int(in[o+1])==delta&&int(out[o+2])-int(in[o+2])==delta);
        assert(std::abs(delta)<=MaxDeltaIntLimit(cfg.maxDelta)&&out[o+3]==in[o+3]);
        assert(center+10000*delta>=*std::min_element(std::begin(neighbors),std::end(neighbors)));
        assert(center+10000*delta<=*std::max_element(std::begin(neighbors),std::end(neighbors)));
        const int error=std::abs(int(out[o])-int(ref[o]));maxError=std::max(error,maxError);if(error==0)++exact;
        assert(error<=1);
    }
    if(flat)assert(in==out&&changed==0);else assert(changed>0);
    const uint64_t count=static_cast<uint64_t>(w)*h;total+=count;
    std::printf("%s %ux%u pixels=%llu modified=%llu exact=%llu max_error=%d\n",label,w,h,static_cast<unsigned long long>(count),static_cast<unsigned long long>(changed),static_cast<unsigned long long>(exact),maxError);
}
void Bypasses(Device& g,Config cfg) {
    const UINT w=130,h=67;
    FrameMeta m{Mode::SdrH264,w,h,w*4,kExpectedRgba8Format,cfg.generation,1,false,false};
    const auto in=Pattern(w,h,false);GpuParams p{};
    auto off=cfg;off.enabled=false;assert(PackGpuParams(off,m,p)==RejectReason::Disabled&&p.enabled==0);assert(Dispatch(g,w,h,in,p)==in);
    auto stale=m;stale.stale=true;assert(PackGpuParams(cfg,stale,p)==RejectReason::StaleFrame&&p.enabled==0);assert(Dispatch(g,w,h,in,p)==in);
    auto hdr=m;hdr.mode=Mode::Hdr10;assert(PackGpuParams(cfg,hdr,p)==RejectReason::UnsupportedMode&&p.enabled==0);assert(Dispatch(g,w,h,in,p)==in);
    auto standby=m;standby.isStandbyBlack=true;assert(PackGpuParams(cfg,standby,p)==RejectReason::BlackStandby&&p.enabled==0);assert(Dispatch(g,w,h,in,p)==in);
    assert(PackGpuParams(cfg,m,p)==RejectReason::None&&p.enabled==1);p.expectedGenHi^=1;assert(Dispatch(g,w,h,in,p)==in);
    p.expectedGenHi=p.generationHi;p.expectedGenLo^=1;assert(Dispatch(g,w,h,in,p)==in);
    std::vector<uint8_t> black(in.size(),0);for(size_t o=3;o<black.size();o+=4)black[o]=in[o];assert(PackGpuParams(cfg,m,p)==RejectReason::None);assert(Dispatch(g,w,h,black,p)==black);
    total+=uint64_t(w)*h*7;std::puts("7 exact bypasses: disabled/stale/HDR/standby/high-low generation mismatch/black");
}
}
int main(){
    Device g;Config cfg{};cfg.enabled=true;cfg.strength=.4f;cfg.generation=0x100000007ull;
    Check(g,2160,1080,Mode::SdrH264,cfg,"full");
    cfg.maskInnerRadius=.2f;cfg.maskOuterRadius=.85f;Check(g,1440,720,Mode::SdrHevc,cfg,"masked");
    cfg.maxDelta=.01f;Check(g,130,67,Mode::SdrH264,cfg,"odd_workgroups");
    cfg.maxDelta=.12f;Check(g,130,67,Mode::SdrHevc,cfg,"flat_seam",true);
    Bypasses(g,cfg);
    std::printf("P5_GPU_REFERENCE_PASS pixels=%llu\n",static_cast<unsigned long long>(total));
}
