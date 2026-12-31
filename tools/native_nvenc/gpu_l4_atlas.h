#pragma once
#include "../../driver_vrfusion/src/l4_atlas_d3d11.h"
#include "gpu_hdr.h"

namespace vrfusion_native {
// Base HDR10/PQ at the existing SDR-reference white (203 nits).
// Not physical HDR input, HDR10+, DV, H2 or an enabled production route.
static_assert(vrfusion::l4::Width==2160&&vrfusion::l4::SceneHeight==1080&&vrfusion::l4::EyeWidth==1080&&
    vrfusion::l4::CameraWidth==640&&vrfusion::l4::CameraHeight==480&&vrfusion::l4::PipWidth==320&&
    vrfusion::l4::PipHeight==240&&vrfusion::l4::PipX==380&&vrfusion::l4::PipY==780,"L4 fixed shader geometry");
class GpuL4AtlasP010 {
    Microsoft::WRL::ComPtr<ID3D11Device> device_;
    Microsoft::WRL::ComPtr<ID3D11ComputeShader> shader_;
    Microsoft::WRL::ComPtr<ID3D11Buffer> params_;
    static constexpr char shaderSrc[]=R"(
Texture2D<float4> atlas:register(t0);
RWTexture2D<uint> yPlane:register(u0);
RWTexture2D<uint2> uvPlane:register(u1);
cbuffer Params:register(b0){uint CameraPresent,Standby,Reserved0,Reserved1;}
float Lin(float v){return v<=0.04045?v/12.92:pow((v+0.055)/1.055,2.4);}
float PQ(float v){
 float c=max(v,0.0);
 if(c==0.0)return 0.0;
 float x=pow(c*0.0203,0.1593017578125);
 return pow((0.8359375+18.8515625*x)/(1.0+18.6875*x),78.84375);
}
float3 Convert(uint2 p){
 float3 v=Standby!=0u?float3(0,0,0):saturate(atlas.Load(int3(p,0)).rgb);
 uint localX=p.x%1080;
 if(CameraPresent!=0u&&Standby==0u&&localX>=380&&localX<700&&p.y>=780&&p.y<1020){
   uint x=localX-380,y=p.y-780;
   if(x<2||x>=318||y<2||y>=238)v=float3(0.0,242.0/255.0,254.0/255.0);
   else v=saturate(atlas.Load(int3(x*2,1080+y*2,0)).rgb);
 }
 v=float3(Lin(v.r),Lin(v.g),Lin(v.b));
 v=float3(dot(v,float3(0.627404,0.329283,0.0433136)),dot(v,float3(0.069097,0.919540,0.0113612)),dot(v,float3(0.0163916,0.0880132,0.895595)));
 v=float3(PQ(v.r),PQ(v.g),PQ(v.b));
 float y=dot(v,float3(0.2627,0.6780,0.0593));
 return float3(y,(v.b-y)/1.8814,(v.r-y)/1.4746);
}
[numthreads(16,16,1)]void Main(uint3 id:SV_DispatchThreadID){
 uint2 p=id.xy*2;if(p.x>=2160||p.y>=1080)return;
 float3 c00=Convert(p),c10=Convert(p+uint2(1,0)),c01=Convert(p+uint2(0,1)),c11=Convert(p+uint2(1,1));
 yPlane[p]=((uint)round(clamp(64.0+876.0*c00.x,64.0,940.0)))<<6;
 yPlane[p+uint2(1,0)]=((uint)round(clamp(64.0+876.0*c10.x,64.0,940.0)))<<6;
 yPlane[p+uint2(0,1)]=((uint)round(clamp(64.0+876.0*c01.x,64.0,940.0)))<<6;
 yPlane[p+uint2(1,1)]=((uint)round(clamp(64.0+876.0*c11.x,64.0,940.0)))<<6;
 float2 c=(c00.yz+c01.yz)*0.5;
 uvPlane[id.xy]=((uint2)round(clamp(512.0+896.0*c,64.0,960.0)))<<6;
})";
public:
    explicit GpuL4AtlasP010(ID3D11Device* d):device_(d){
        if(!d)throw std::invalid_argument("L4 conversion device");
        Microsoft::WRL::ComPtr<ID3DBlob> code,errors;
        const auto hr=D3DCompile(shaderSrc,sizeof(shaderSrc)-1,nullptr,nullptr,nullptr,"Main","cs_5_0",
            D3DCOMPILE_OPTIMIZATION_LEVEL3|D3DCOMPILE_WARNINGS_ARE_ERRORS,0,&code,&errors);
        if(FAILED(hr)&&errors)throw std::runtime_error(std::string((const char*)errors->GetBufferPointer(),errors->GetBufferSize()));
        vrfusion::l4::Check(hr,"L4 compile");
        vrfusion::l4::Check(d->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader_),"L4 shader");
        D3D11_BUFFER_DESC b{};b.ByteWidth=16;b.Usage=D3D11_USAGE_DEFAULT;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        vrfusion::l4::Check(d->CreateBuffer(&b,nullptr,&params_),"L4 params");
    }
    bool ConvertHeld(ID3D11DeviceContext* ctx,ID3D11Texture2D* atlas,
        const vrfusion::l4::Receipt& receipt,const vrfusion::l4::Expected& expected,uint64_t nowMs,
        const GpuHdrP010::Surface& out){
        using namespace vrfusion::l4;
        if(!ctx||!ValidateHeld(receipt,expected,nowMs)||!out.texture||!out.y||!out.uv)return false;
        ComPtr<ID3D11Device> owner;ctx->GetDevice(&owner);
        if(owner.Get()!=device_.Get()||!SameDevice(out.texture.Get(),device_.Get())||
            !SameDevice(out.y.Get(),device_.Get())||!SameDevice(out.uv.Get(),device_.Get()))return false;
        D3D11_TEXTURE2D_DESC d{};out.texture->GetDesc(&d);
        if(d.Width!=Width||d.Height!=SceneHeight||d.Format!=DXGI_FORMAT_P010||d.ArraySize!=1||d.MipLevels!=1||
            d.SampleDesc.Count!=1||d.SampleDesc.Quality!=0||d.Usage!=D3D11_USAGE_DEFAULT||d.CPUAccessFlags!=0||
            d.BindFlags!=D3D11_BIND_UNORDERED_ACCESS||d.MiscFlags!=0)return false;
        ComPtr<ID3D11Resource> yOwner,uvOwner;out.y->GetResource(&yOwner);out.uv->GetResource(&uvOwner);
        if(yOwner.Get()!=out.texture.Get()||uvOwner.Get()!=out.texture.Get())return false;
        D3D11_UNORDERED_ACCESS_VIEW_DESC1 y{},uv{};out.y->GetDesc1(&y);out.uv->GetDesc1(&uv);
        if(y.ViewDimension!=D3D11_UAV_DIMENSION_TEXTURE2D||uv.ViewDimension!=D3D11_UAV_DIMENSION_TEXTURE2D||
            y.Format!=DXGI_FORMAT_R16_UINT||uv.Format!=DXGI_FORMAT_R16G16_UINT||y.Texture2D.PlaneSlice!=0||
            uv.Texture2D.PlaneSlice!=1||y.Texture2D.MipSlice!=0||uv.Texture2D.MipSlice!=0)return false;
        auto src=ReadHeldAtlasView(device_.Get(),atlas);if(!src)return false;
        const uint32_t p[4]={receipt.cameraPresent?1u:0u,(receipt.epoch&1)?1u:0u,0,0};
        ctx->UpdateSubresource(params_.Get(),0,nullptr,p,0,0);
        auto* cb=params_.Get();auto* v=src.Get();ID3D11UnorderedAccessView* uavs[2]={out.y.Get(),out.uv.Get()};
        ctx->CSSetConstantBuffers(0,1,&cb);ctx->CSSetShaderResources(0,1,&v);ctx->CSSetUnorderedAccessViews(0,2,uavs,nullptr);
        ctx->CSSetShader(shader_.Get(),nullptr,0);ctx->Dispatch((Width/2+15)/16,(SceneHeight/2+15)/16,1);
        v=nullptr;cb=nullptr;uavs[0]=uavs[1]=nullptr;ctx->CSSetShaderResources(0,1,&v);
        ctx->CSSetUnorderedAccessViews(0,2,uavs,nullptr);ctx->CSSetConstantBuffers(0,1,&cb);ctx->CSSetShader(nullptr,nullptr,0);
        ctx->Flush();return SUCCEEDED(device_->GetDeviceRemovedReason());
    }
};
} // namespace vrfusion_native
