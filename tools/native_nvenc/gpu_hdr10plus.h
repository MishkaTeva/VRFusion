#pragma once
#include <d3d11.h>
#include "gpu_readback_wait.h"
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <array>
#include <cstdint>
#include <cstring>
#include <stdexcept>
#include <string>
#include <thread>
#include <utility>
#pragma comment(lib,"d3dcompiler.lib")
namespace vrfusion_native {
// Statistics only: one deterministic sample per 12x12 source region. Units are
// tenths of a nit (203-nit SDR reference white), after linear BT.2020 conversion.
struct GpuHdr10PlusStats {
 static constexpr unsigned bins=2031;
 std::array<uint32_t,bins> histogram{};
 std::array<uint32_t,3> maxScl{};
 uint64_t sumMaxQ6=0;
 uint32_t count=0;
};
class GpuHdr10PlusAnalysis {
 Microsoft::WRL::ComPtr<ID3D11ComputeShader> shader;
 Microsoft::WRL::ComPtr<ID3D11Buffer> params,gpu,staging;
 Microsoft::WRL::ComPtr<ID3D11UnorderedAccessView> stats;
 unsigned width,height;
 static constexpr unsigned stride=12, bins=GpuHdr10PlusStats::bins, words=bins+6;
 static constexpr char source[]=R"(
Texture2D<float4> src:register(t0);
RWStructuredBuffer<uint> stats:register(u0);
cbuffer Params:register(b0){uint Width,Height,OffsetX,OffsetY;}
groupshared uint hist[2031];
groupshared uint maxr,maxg,maxb,sumv,countv;
float Lin(float v){return v<=0.04045?v/12.92:pow((v+0.055)/1.055,2.4);}
[numthreads(16,16,1)]void Main(uint3 id:SV_DispatchThreadID,uint tid:SV_GroupIndex){
 for(uint i=tid;i<2031;i+=256)hist[i]=0;
 if(tid==0){maxr=0;maxg=0;maxb=0;sumv=0;countv=0;}
 GroupMemoryBarrierWithGroupSync();
 uint2 pos=id.xy*12+uint2(OffsetX,OffsetY);
 if(pos.x<Width&&pos.y<Height){
   float3 v=src.Load(int3(pos,0)).rgb;
   v=float3(Lin(v.r),Lin(v.g),Lin(v.b));
   v=float3(dot(v,float3(0.627404,0.329283,0.0433136)),dot(v,float3(0.069097,0.919540,0.0113612)),dot(v,float3(0.0163916,0.0880132,0.895595)));
   uint3 q=(uint3)round(clamp(v*2030,0,2030));
   uint mx=max(q.r,max(q.g,q.b));
   uint mq6=(uint)round(clamp(max(v.r,max(v.g,v.b))*2030*64,0,2030*64));
   InterlockedAdd(hist[mx],1);InterlockedMax(maxr,q.r);InterlockedMax(maxg,q.g);InterlockedMax(maxb,q.b);InterlockedAdd(sumv,mq6);InterlockedAdd(countv,1);
 }
 GroupMemoryBarrierWithGroupSync();
 for(uint j=tid;j<2031;j+=256){if(hist[j])InterlockedAdd(stats[j],hist[j]);}
 if(tid==0){
   InterlockedMax(stats[2031],maxr);InterlockedMax(stats[2032],maxg);InterlockedMax(stats[2033],maxb);
   uint prev=0;
   InterlockedAdd(stats[2034],sumv,prev);
   if(0xffffffffu-prev<sumv)InterlockedAdd(stats[2035],1u);
   InterlockedAdd(stats[2036],countv);
 }
})";
 static void Check(HRESULT hr,const char* op){if(FAILED(hr))throw std::runtime_error(std::string(op)+" HRESULT="+std::to_string((unsigned)hr));}
public:
 GpuHdr10PlusAnalysis(ID3D11Device*dev,unsigned w,unsigned h):width(w),height(h){
   if(!w||!h||w%stride||h%stride||uint64_t(w/stride)*(h/stride)>UINT32_MAX)throw std::invalid_argument("HDR10+ sample geometry");
   Microsoft::WRL::ComPtr<ID3DBlob> code,err;HRESULT r=D3DCompile(source,sizeof(source)-1,nullptr,nullptr,nullptr,"Main","cs_5_0",D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&err);
   if(FAILED(r)&&err)throw std::runtime_error(std::string((const char*)err->GetBufferPointer(),err->GetBufferSize()));
   Check(r,"compile HDR10+ analysis");Check(dev->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader),"create HDR10+ analysis shader");
   D3D11_BUFFER_DESC b{};b.ByteWidth=16;b.Usage=D3D11_USAGE_DEFAULT;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
   Check(dev->CreateBuffer(&b,nullptr,&params),"HDR10+ params");
   b={};b.ByteWidth=words*4;b.Usage=D3D11_USAGE_DEFAULT;b.BindFlags=D3D11_BIND_UNORDERED_ACCESS;b.MiscFlags=D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;b.StructureByteStride=4;
   Check(dev->CreateBuffer(&b,nullptr,&gpu),"HDR10+ GPU small stats");
   D3D11_UNORDERED_ACCESS_VIEW_DESC view{};view.Format=DXGI_FORMAT_UNKNOWN;view.ViewDimension=D3D11_UAV_DIMENSION_BUFFER;view.Buffer.NumElements=words;
   Check(dev->CreateUnorderedAccessView(gpu.Get(),&view,&stats),"HDR10+ stats UAV");
   b.Usage=D3D11_USAGE_STAGING;b.BindFlags=0;b.CPUAccessFlags=D3D11_CPU_ACCESS_READ;b.MiscFlags=0;b.StructureByteStride=0;
   Check(dev->CreateBuffer(&b,nullptr,&staging),"HDR10+ compact stats readback");
 }
 void Dispatch(ID3D11DeviceContext*ctx,ID3D11ShaderResourceView*src,uint64_t seq){
   // Deterministic phase variation over all 144 positions, no intended bias.
   const unsigned phase=static_cast<unsigned>(seq%144);
   struct {unsigned w,h,x,y;} p{width,height,phase%12,phase/12};
   const UINT zeros[4]={0,0,0,0};ctx->ClearUnorderedAccessViewUint(stats.Get(),zeros);
   ctx->UpdateSubresource(params.Get(),0,nullptr,&p,0,0);
   auto* cb=params.Get();ctx->CSSetConstantBuffers(0,1,&cb);ctx->CSSetShaderResources(0,1,&src);
   ID3D11UnorderedAccessView* u=stats.Get(),*empty=nullptr;
   ctx->CSSetShader(shader.Get(),nullptr,0);ctx->CSSetUnorderedAccessViews(0,1,&u,nullptr);
   ctx->Dispatch((width/stride+15)/16,(height/stride+15)/16,1);
   ctx->CSSetUnorderedAccessViews(0,1,&empty,nullptr);ID3D11ShaderResourceView* noSrc=nullptr;
   ctx->CSSetShaderResources(0,1,&noSrc);ctx->CSSetShader(nullptr,nullptr,0);
   ctx->CopyResource(staging.Get(),gpu.Get());
 }
 template<class Current,class Wait>
 GpuHdr10PlusStats Readback(ID3D11DeviceContext*ctx,Current&& current,Wait&& wait){
   const auto out=metadata_readback::CopyStaging(ctx,staging.Get(),"HDR10+ compact stats Map",
     std::forward<Current>(current),[](const void* data){
       GpuHdr10PlusStats value;const auto* v=static_cast<const uint32_t*>(data);
       std::memcpy(value.histogram.data(),v,bins*4);std::memcpy(value.maxScl.data(),v+bins,3*4);
       value.sumMaxQ6=uint64_t(v[bins+3])|(uint64_t(v[bins+4])<<32);value.count=v[bins+5];
       return value;
     },std::forward<Wait>(wait),metadata_readback::Clock::now);
   uint64_t count=0,sum=0;for(unsigned i=0;i<bins;++i){count+=out.histogram[i];sum+=uint64_t(out.histogram[i])*i;}
   if(out.count!=uint64_t(width/stride)*(height/stride)||count!=out.count||
      out.sumMaxQ6>count*2030*64 || out.sumMaxQ6+count*32<sum*64 || out.sumMaxQ6>sum*64+count*32 ||
      out.maxScl[0]>2030||out.maxScl[1]>2030||out.maxScl[2]>2030)
       throw std::runtime_error("HDR10+ invalid GPU stats (no metadata emitted)");
   return out;
 }
 // Standalone statistics fixture has no producer lease. Submit its copy
 // explicitly before nonblocking Map; the live consumer already Flushes
 // the same immediate context with its conversion work.
 GpuHdr10PlusStats Analyze(ID3D11DeviceContext*ctx,ID3D11ShaderResourceView*src,uint64_t seq){
   Dispatch(ctx,src,seq);ctx->Flush();
   return Readback(ctx,[]{},[]{std::this_thread::sleep_for(std::chrono::milliseconds(1));});
 }
};
}
