#define NOMINMAX
#undef NDEBUG
#include <d3d11.h>
#include "focus_zoom_gpu.h"
#include <algorithm>
#include <cassert>
#include <cmath>
#include <cstring>
#include <iostream>
#include <random>
#include <vector>
#pragma comment(lib,"d3d11.lib")
using namespace vrfusion_native::focus_zoom_gpu;
using Microsoft::WRL::ComPtr;
namespace {
struct Device {
    ComPtr<ID3D11Device>d;
    ComPtr<ID3D11DeviceContext>c;
    ComPtr<ID3D11ComputeShader>shader;
    Device(){
        const D3D_FEATURE_LEVEL level=D3D_FEATURE_LEVEL_11_0;
        assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&c)));
        UINT support=0;assert(SUCCEEDED(d->CheckFormatSupport(DXGI_FORMAT_R8G8B8A8_UNORM,&support)));
        assert((support&D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW)!=0);
        std::string err;ComPtr<ID3DBlob> code;
        if(!Compile(code,err)){std::cerr<<err;std::abort();}
        assert(SUCCEEDED(d->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader)));
    }
};
D3D11_TEXTURE2D_DESC Desc(UINT w,UINT h,UINT bind){
    D3D11_TEXTURE2D_DESC d{};d.Width=w;d.Height=h;d.MipLevels=1;d.ArraySize=1;d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    d.SampleDesc.Count=1;d.Usage=D3D11_USAGE_DEFAULT;d.BindFlags=bind;return d;
}
std::vector<uint8_t> Dispatch(Device& g,UINT w,UINT h,const std::vector<uint8_t>& in,const Params& p){
    auto sd=Desc(w,h,D3D11_BIND_SHADER_RESOURCE);D3D11_SUBRESOURCE_DATA init{};init.pSysMem=in.data();init.SysMemPitch=w*4;
    ComPtr<ID3D11Texture2D> source,dest,stage;assert(SUCCEEDED(g.d->CreateTexture2D(&sd,&init,&source)));
    auto dd=Desc(w,h,D3D11_BIND_UNORDERED_ACCESS);assert(SUCCEEDED(g.d->CreateTexture2D(&dd,nullptr,&dest)));
    ComPtr<ID3D11ShaderResourceView> srv;ComPtr<ID3D11UnorderedAccessView> uav;
    assert(SUCCEEDED(g.d->CreateShaderResourceView(source.Get(),nullptr,&srv)));
    assert(SUCCEEDED(g.d->CreateUnorderedAccessView(dest.Get(),nullptr,&uav)));
    D3D11_BUFFER_DESC b{};b.ByteWidth=sizeof(p);b.Usage=D3D11_USAGE_IMMUTABLE;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
    D3D11_SUBRESOURCE_DATA cbData{};cbData.pSysMem=&p;ComPtr<ID3D11Buffer> cb;assert(SUCCEEDED(g.d->CreateBuffer(&b,&cbData,&cb)));
    auto*s=srv.Get();auto*u=uav.Get();auto*buffer=cb.Get();
    g.c->CSSetShader(g.shader.Get(),nullptr,0);g.c->CSSetShaderResources(0,1,&s);g.c->CSSetUnorderedAccessViews(0,1,&u,nullptr);g.c->CSSetConstantBuffers(0,1,&buffer);
    g.c->Dispatch((w+15)/16,(h+15)/16,1);
    s=nullptr;u=nullptr;buffer=nullptr;g.c->CSSetShaderResources(0,1,&s);g.c->CSSetUnorderedAccessViews(0,1,&u,nullptr);g.c->CSSetConstantBuffers(0,1,&buffer);g.c->CSSetShader(nullptr,nullptr,0);
    dd.BindFlags=0;dd.Usage=D3D11_USAGE_STAGING;dd.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    assert(SUCCEEDED(g.d->CreateTexture2D(&dd,nullptr,&stage)));g.c->CopyResource(stage.Get(),dest.Get());
    D3D11_MAPPED_SUBRESOURCE m{};assert(SUCCEEDED(g.c->Map(stage.Get(),0,D3D11_MAP_READ,0,&m)));assert(m.RowPitch>=w*4);
    std::vector<uint8_t> out(in.size());for(UINT y=0;y<h;++y)std::memcpy(out.data()+static_cast<size_t>(y)*w*4,static_cast<const uint8_t*>(m.pData)+static_cast<size_t>(y)*m.RowPitch,w*4);
    g.c->Unmap(stage.Get(),0);return out;
}
constexpr preview::Scope scope{1,2,0x100000007ull};
preview::Input Input(unsigned ew,unsigned h,uint64_t seq,uint64_t now,bool held){
    preview::Input in{};in.scope=scope;in.sequence=seq;in.observedMs=now;in.holdTicket=held?1:0;in.sbsWidth=ew*2;in.height=h;
    in.localOptIn=true;in.stillPreview=true;in.connected=true;in.trackingValid=true;in.held=held;in.color=preview::Color::Sdr;return in;
}
Frame Meta(unsigned ew,unsigned h,uint64_t seq){return {scope,2,seq,ew*2,h,true,true};}
uint64_t total=0,bypass=0;unsigned maxError=0;
void Case(Device& gpu,unsigned ew,unsigned h,double z,double lx,double ly,double rx,double ry,bool extras){
    preview::Geometry geometry{ew,h,{lx,ly},{rx,ry}};
    preview::Preview policy(true,scope,geometry,z);
    const unsigned w=ew*2;std::vector<uint8_t> in(static_cast<size_t>(w)*h*4);
    std::mt19937 rng(12345);for(unsigned y=0;y<h;++y)for(unsigned x=0;x<w;++x){
        auto*p=in.data()+(static_cast<size_t>(y)*w+x)*4;
        p[0]=x<ew?19:231;p[1]=static_cast<uint8_t>(rng()%256);p[2]=static_cast<uint8_t>(rng()%256);p[3]=static_cast<uint8_t>(rng()%256);
    }
    const auto exact=[&](const Params& p){auto out=Dispatch(gpu,w,h,in,p);assert(out==in);bypass+=uint64_t(w)*h;};
    auto off=Pack(policy,Input(ew,h,1,100,false),100,Meta(ew,h,1));assert(!off.enabled);exact(off);
    auto active=Pack(policy,Input(ew,h,2,101,true),101,Meta(ew,h,2));assert(active.enabled);
    auto out=Dispatch(gpu,w,h,in,active);
    for(unsigned y=0;y<h;++y)for(unsigned x=0;x<w;++x){
        const unsigned eye=x>=ew?1:0,origin=eye*ew;
        const double cx=eye?rx:lx,cy=eye?ry:ly;
        const double sx=std::clamp(cx+(double(x-origin)+.5-cx)/z-.5,0.0,double(ew-1));
        const double sy=std::clamp(cy+(double(y)+.5-cy)/z-.5,0.0,double(h-1));
        const unsigned x0=static_cast<unsigned>(std::floor(sx)),y0=static_cast<unsigned>(std::floor(sy)),x1=std::min(x0+1,ew-1),y1=std::min(y0+1,h-1);
        const double tx=sx-x0,ty=sy-y0;
        for(unsigned c=0;c<4;++c){
            const auto v=[&](unsigned px,unsigned py){return double(in[(static_cast<size_t>(py)*w+origin+px)*4+c]);};
            const double a=v(x0,y0)*(1-tx)+v(x1,y0)*tx,b=v(x0,y1)*(1-tx)+v(x1,y1)*tx;
            const int expected=static_cast<int>(std::lround(a*(1-ty)+b*ty));
            const int got=out[(static_cast<size_t>(y)*w+x)*4+c];
            const unsigned err=static_cast<unsigned>(std::abs(got-expected));
            maxError=std::max(maxError,err);assert(err<=1);
            if(c==0)assert(got==(eye?231:19));
        }
        ++total;
    }
    auto stale=Pack(policy,Input(ew,h,3,101,true),351,Meta(ew,h,3));assert(!stale.enabled);exact(stale);
    if(extras){
        auto bad=active;bad.expectedHi+=1;exact(bad);
        bad=active;bad.right[2]=float(ew)+1;exact(bad);
        bad=active;bad.enabled=0;exact(bad);
        for(unsigned fault=0;fault<4;++fault){
            preview::Preview q(true,scope,geometry,z);
            (void)Pack(q,Input(ew,h,1,100,false),100,Meta(ew,h,1));
            auto i=Input(ew,h,2,101,true);auto f=Meta(ew,h,2);
            if(fault==0)f.sdr=false;if(fault==1)f.scope.generation+=uint64_t(1)<<32;
            if(fault==2)f.sequence=1;if(fault==3)f.epoch=3;
            auto p=Pack(q,i,101,f);assert(!p.enabled);exact(p);
        }
    }
}
}
int main(){Device gpu;Case(gpu,1080,1080,1.5,450.5,610.5,630.5,469.5,false);
    Case(gpu,720,720,1.3,360.5,360.5,359.5,359.5,false);
    Case(gpu,65,67,1.8,.5,66.5,64.5,.5,true);
    std::cout<<"R4_GPU_PASS active_pixels="<<total<<" bypass_pixels="<<bypass<<" max_error="<<maxError<<"\n";
}
