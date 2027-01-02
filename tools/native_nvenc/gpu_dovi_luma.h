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
// Sampled luminance proxy, not source HDR mastering metadata. All inputs are
// actual SDR-derived linear BT.2020 pixels of the same keyed scene texture.
class GpuDoviLuma {
 Microsoft::WRL::ComPtr<ID3D11ComputeShader> shader;
 Microsoft::WRL::ComPtr<ID3D11Buffer> params,gpu,staging;
 Microsoft::WRL::ComPtr<ID3D11UnorderedAccessView> stats;
 unsigned width,height;
 static constexpr unsigned stride=12, scale=64, peak=2030*scale, words=5;
 static constexpr char source[]=R"(
Texture2D<float4> src:register(t0);
RWStructuredBuffer<uint> stats:register(u0);
cbuffer Params:register(b0){uint Width,Height,OffsetX,OffsetY;}
groupshared uint minInv,maxLum,sumLum,countv;
float Lin(float v){return v<=0.04045?v/12.92:pow((v+0.055)/1.055,2.4);}
[numthreads(16,16,1)]void Main(uint3 id:SV_DispatchThreadID,uint tid:SV_GroupIndex){
 if(tid==0){minInv=0;maxLum=0;sumLum=0;countv=0;}
 GroupMemoryBarrierWithGroupSync();
 uint2 pos=id.xy*12+uint2(OffsetX,OffsetY);
 if(pos.x<Width&&pos.y<Height){
   float3 v=src.Load(int3(pos,0)).rgb;
   v=float3(Lin(v.r),Lin(v.g),Lin(v.b));
   v=float3(dot(v,float3(0.627404,0.329283,0.0433136)),dot(v,float3(0.069097,0.919540,0.0113612)),dot(v,float3(0.0163916,0.0880132,0.895595)));
   uint q=(uint)round(clamp(dot(v,float3(0.2627,0.6780,0.0593))*129920,0,129920));
   InterlockedMax(minInv,129920-q);InterlockedMax(maxLum,q);InterlockedAdd(sumLum,q);InterlockedAdd(countv,1);
 }
 GroupMemoryBarrierWithGroupSync();
 if(tid==0&&countv){
   InterlockedMax(stats[0],minInv);
   InterlockedMax(stats[1],maxLum);
   uint prev=0;
   InterlockedAdd(stats[2],sumLum,prev);
   if(0xffffffffu-prev<sumLum)InterlockedAdd(stats[3],1u);
   InterlockedAdd(stats[4],countv);
 }
})";
 static void Check(HRESULT hr,const char* op){if(FAILED(hr))throw std::runtime_error(std::string(op)+" HRESULT="+std::to_string((unsigned)hr));}
public:
 struct Luma {float minNits,maxNits,meanNits;unsigned samples;};
 GpuDoviLuma(ID3D11Device*dev,unsigned w,unsigned h):width(w),height(h){
   if(!w||!h||w%stride||h%stride||uint64_t(w/stride)*(h/stride)>UINT32_MAX)throw std::invalid_argument("DOVI sample geometry");
   Microsoft::WRL::ComPtr<ID3DBlob> code,err;HRESULT r=D3DCompile(source,sizeof(source)-1,nullptr,nullptr,nullptr,"Main","cs_5_0",D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&err);
   if(FAILED(r)&&err)throw std::runtime_error(std::string((const char*)err->GetBufferPointer(),err->GetBufferSize()));
   Check(r,"compile DOVI luma analysis");Check(dev->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader),"create DOVI luma shader");
   D3D11_BUFFER_DESC b{};b.ByteWidth=16;b.Usage=D3D11_USAGE_DEFAULT;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
   Check(dev->CreateBuffer(&b,nullptr,&params),"DOVI luma params");
   b={};b.ByteWidth=words*4;b.Usage=D3D11_USAGE_DEFAULT;b.BindFlags=D3D11_BIND_UNORDERED_ACCESS;b.MiscFlags=D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;b.StructureByteStride=4;
   Check(dev->CreateBuffer(&b,nullptr,&gpu),"DOVI GPU statistics");
   D3D11_UNORDERED_ACCESS_VIEW_DESC view{};view.Format=DXGI_FORMAT_UNKNOWN;view.ViewDimension=D3D11_UAV_DIMENSION_BUFFER;view.Buffer.NumElements=words;
   Check(dev->CreateUnorderedAccessView(gpu.Get(),&view,&stats),"DOVI stats UAV");
   b.Usage=D3D11_USAGE_STAGING;b.BindFlags=0;b.CPUAccessFlags=D3D11_CPU_ACCESS_READ;b.MiscFlags=0;b.StructureByteStride=0;
   Check(dev->CreateBuffer(&b,nullptr,&staging),"DOVI compact stats readback");
 }
 void Dispatch(ID3D11DeviceContext*ctx,ID3D11ShaderResourceView*src,uint64_t seq){
   const unsigned phase=static_cast<unsigned>(seq%144);
   struct {unsigned w,h,x,y;} p{width,height,phase%12,phase/12};const UINT zeros[4]={0,0,0,0};
   ctx->ClearUnorderedAccessViewUint(stats.Get(),zeros);ctx->UpdateSubresource(params.Get(),0,nullptr,&p,0,0);
   auto* cb=params.Get();ctx->CSSetConstantBuffers(0,1,&cb);ctx->CSSetShaderResources(0,1,&src);
   ID3D11UnorderedAccessView* u=stats.Get(),*empty=nullptr;ctx->CSSetShader(shader.Get(),nullptr,0);ctx->CSSetUnorderedAccessViews(0,1,&u,nullptr);
   ctx->Dispatch((width/stride+15)/16,(height/stride+15)/16,1);
   ctx->CSSetUnorderedAccessViews(0,1,&empty,nullptr);ID3D11ShaderResourceView* noSrc=nullptr;
   ctx->CSSetShaderResources(0,1,&noSrc);ctx->CSSetShader(nullptr,nullptr,0);
   ctx->CopyResource(staging.Get(),gpu.Get());
 }
 template<class Current,class Wait>
 Luma Readback(ID3D11DeviceContext*ctx,Current&& current,Wait&& wait){
   const auto v=metadata_readback::CopyStaging(ctx,staging.Get(),"DOVI 20-byte stats Map",
     std::forward<Current>(current),[](const void* data){
       std::array<uint32_t,words> value{};std::memcpy(value.data(),data,words*4);return value;
     },std::forward<Wait>(wait),metadata_readback::Clock::now);
   const unsigned expected=(width/stride)*(height/stride);
   if(v[4]!=expected||v[0]>peak||v[1]>peak)throw std::runtime_error("DOVI invalid GPU stats");
   const unsigned min=peak-v[0],max=v[1];const uint64_t sum=uint64_t(v[2])|(uint64_t(v[3])<<32);
   if(min>max||sum<uint64_t(min)*expected||sum>uint64_t(max)*expected)throw std::runtime_error("DOVI inconsistent luma bounds");
   const float minNits=float(min)/640.0f,maxNits=float(max)/640.0f;
   float meanNits=static_cast<float>(double(sum)/(640.0*expected));
   if(meanNits<minNits)meanNits=minNits;
   if(meanNits>maxNits)meanNits=maxNits;
   return {minNits,maxNits,meanNits,expected};
 }
 // Standalone statistics fixture owns its context, not a producer lease.
 Luma Analyze(ID3D11DeviceContext*ctx,ID3D11ShaderResourceView*src,uint64_t seq){
   Dispatch(ctx,src,seq);ctx->Flush();
   return Readback(ctx,[]{},[]{std::this_thread::sleep_for(std::chrono::milliseconds(1));});
 }
};
}
