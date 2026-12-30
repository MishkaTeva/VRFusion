#pragma once

// H2 isolated GPU implementation, not registered with NVENC/launcher. One
// private surface per instance; dedicated immediate context only. The caller
// must establish real current peer/owner/key evidence; this cannot obtain it.
// No readback, staging, CPU pixel upload, network or HDR/DV conversion here.
#include "stereo_downscale_plan.h"
#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <stdexcept>
#pragma comment(lib,"d3d11.lib")
#pragma comment(lib,"d3dcompiler.lib")

namespace vrfusion_native::downscale {
using Microsoft::WRL::ComPtr;
inline constexpr char kAreaShader[] = R"(
Texture2D<float4> Source : register(t0);
RWTexture2D<float4> Dest : register(u0);
cbuffer Params : register(b0) { uint N; uint3 Reserved; };
float ToLinear(float v) { return v<=.04045 ? v/12.92 : pow((v+.055)/1.055,2.4); }
float ToSrgb(float v) { return v<=.0031308 ? v*12.92 : 1.055*pow(v,1./2.4)-.055; }
[numthreads(8,8,1)]
void main(uint3 id : SV_DispatchThreadID) {
    if(id.x>=2*N || id.y>=N)return;
    const uint S=1080;
    uint which=id.x/N;
    uint x=id.x%N;
    uint xb=x*S,xe=(x+1)*S,yb=id.y*S,ye=(id.y+1)*S;
    uint fx=xb/N,lx=(xe-1)/N,fy=yb/N,ly=(ye-1)/N;
    float4 sum=0;
    [loop] for(uint j=fy;j<=ly;++j){
        uint wy=min(ye,(j+1)*N)-max(yb,j*N);
        [loop] for(uint i=fx;i<=lx;++i){
            uint wx=min(xe,(i+1)*N)-max(xb,i*N);
            float w=float(wx*wy)/1166400.0;
            float4 a=Source.Load(int3(which*S+i,j,0));
            sum+=float4(ToLinear(a.r),ToLinear(a.g),ToLinear(a.b),a.a)*w;
        }
    }
    Dest[id.xy]=saturate(float4(ToSrgb(sum.r),ToSrgb(sum.g),ToSrgb(sum.b),sum.a));
}
)";
class GpuAreaScaler {
public:
    GpuAreaScaler(ID3D11Device* device,const Plan& plan,const Source& declared,ID3D11Texture2D* source)
        : device_(device),plan_(plan),source_(source) {
        if(!device||!source||!plan.MatchesSource(declared))throw std::invalid_argument("invalid SDR scale plan/source");
        ComPtr<ID3D11Device> actual;source->GetDevice(&actual);
        D3D11_TEXTURE2D_DESC in{};source->GetDesc(&in);
        if(actual.Get()!=device||in.Width!=kSourceWidth||in.Height!=kSourceHeight||in.Format!=DXGI_FORMAT_R8G8B8A8_UNORM||
           in.MipLevels!=1||in.ArraySize!=1||in.SampleDesc.Count!=1||in.SampleDesc.Quality!=0||
           in.Usage!=D3D11_USAGE_DEFAULT||in.CPUAccessFlags!=0||!(in.BindFlags&D3D11_BIND_SHADER_RESOURCE))
            throw std::invalid_argument("unsupported SDR source descriptor");
        UINT support=0;Check(device->CheckFormatSupport(DXGI_FORMAT_R8G8B8A8_UNORM,&support),"format support");
        const UINT needed=D3D11_FORMAT_SUPPORT_TEXTURE2D|D3D11_FORMAT_SUPPORT_SHADER_LOAD|D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW;
        if((support&needed)!=needed)throw std::runtime_error("RGBA8 typed UAV/load unsupported");
        ComPtr<ID3DBlob> code,errors;
        Check(D3DCompile(kAreaShader,sizeof(kAreaShader)-1,nullptr,nullptr,nullptr,"main","cs_5_0",D3DCOMPILE_ENABLE_STRICTNESS|D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&errors),"compile area shader");
        Check(device->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader_),"create area shader");
        Check(device->CreateShaderResourceView(source,nullptr,&srv_),"create source SRV");
        D3D11_TEXTURE2D_DESC out{};out.Width=plan.Width();out.Height=plan.Height();out.MipLevels=1;out.ArraySize=1;out.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
        out.SampleDesc.Count=1;out.Usage=D3D11_USAGE_DEFAULT;out.BindFlags=D3D11_BIND_UNORDERED_ACCESS|D3D11_BIND_SHADER_RESOURCE;
        Check(device->CreateTexture2D(&out,nullptr,&output_),"create private SDR surface");
        Check(device->CreateUnorderedAccessView(output_.Get(),nullptr,&uav_),"create private UAV");
        const std::array<uint32_t,4> params{plan.eye,0,0,0};D3D11_BUFFER_DESC cb{};
        cb.ByteWidth=static_cast<UINT>(sizeof(params));cb.Usage=D3D11_USAGE_IMMUTABLE;cb.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        D3D11_SUBRESOURCE_DATA data{};data.pSysMem=params.data();Check(device->CreateBuffer(&cb,&data,&params_),"create scale params");
    }
    GpuAreaScaler(const GpuAreaScaler&)=delete;
    GpuAreaScaler& operator=(const GpuAreaScaler&)=delete;
    ID3D11Texture2D* Output()const noexcept{return output_.Get();}
    bool Dispatch(ID3D11DeviceContext* ctx,const Source& declared,const FrameEvidence& evidence)noexcept {
        if(!ctx||ctx->GetType()!=D3D11_DEVICE_CONTEXT_IMMEDIATE||!MatchesFrame(plan_,declared,evidence))return false;
        ComPtr<ID3D11Device> actual;ctx->GetDevice(&actual);if(actual.Get()!=device_.Get())return false;
        // Dedicated context; do not use on a shared application's state.
        ID3D11ShaderResourceView* srv=srv_.Get();ID3D11UnorderedAccessView* uav=uav_.Get();ID3D11Buffer* cb=params_.Get();
        ctx->CSSetShader(shader_.Get(),nullptr,0);ctx->CSSetShaderResources(0,1,&srv);ctx->CSSetUnorderedAccessViews(0,1,&uav,nullptr);ctx->CSSetConstantBuffers(0,1,&cb);
        ctx->Dispatch((plan_.Width()+7)/8,(plan_.Height()+7)/8,1);
        srv=nullptr;uav=nullptr;cb=nullptr;ctx->CSSetShaderResources(0,1,&srv);ctx->CSSetUnorderedAccessViews(0,1,&uav,nullptr);ctx->CSSetConstantBuffers(0,1,&cb);ctx->CSSetShader(nullptr,nullptr,0);
        return true; // enqueued only; caller owns synchronization/lifetime
    }
private:
    static void Check(HRESULT hr,const char* context){if(FAILED(hr))throw std::runtime_error(context);}
    ComPtr<ID3D11Device> device_;Plan plan_;ComPtr<ID3D11Texture2D> source_,output_;
    ComPtr<ID3D11ComputeShader> shader_;ComPtr<ID3D11ShaderResourceView> srv_;ComPtr<ID3D11UnorderedAccessView> uav_;ComPtr<ID3D11Buffer> params_;
};
} // namespace vrfusion_native::downscale
