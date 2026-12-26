#pragma once
#include <d3d11_3.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <stdexcept>
#include <string>
#pragma comment(lib,"d3dcompiler.lib")
namespace vrfusion_native {
enum class HdrTransfer { PQ, HLG, SDR10 };
class GpuHdrP010 {
 using Texture=Microsoft::WRL::ComPtr<ID3D11Texture2D>;
 Microsoft::WRL::ComPtr<ID3D11Device3> d3;
 Microsoft::WRL::ComPtr<ID3D11ComputeShader> shader;
 Microsoft::WRL::ComPtr<ID3D11Buffer> params;
 unsigned width=0,height=0;
 static constexpr char shaderSrc[]=R"(
Texture2D<float4> src:register(t0);
RWTexture2D<uint> yPlane:register(u0);
RWTexture2D<uint2> uvPlane:register(u1);
cbuffer Params:register(b0){uint Width,Height,HLG,Unused;}
float Lin(float v){return v<=0.04045?v/12.92:pow((v+0.055)/1.055,2.4);}
float PQ(float v){
 float c=max(v,0.0);
 if(c==0.0)return 0.0;
 float x=pow(c*0.0203,0.1593017578125);
 return pow((0.8359375+18.8515625*x)/(1.0+18.6875*x),78.84375);
}
float HlgOetf(float v){return v<=1.0/12.0?sqrt(3.0*max(v,0.0)):0.17883277*log(12.0*v-0.28466892)+0.55991073;}
float3 Convert(uint2 p){
 float3 v=saturate(src.Load(int3(p,0)).rgb);
 if(HLG==2){float y=dot(v,float3(0.2126,0.7152,0.0722));return float3(y,(v.b-y)/1.8556,(v.r-y)/1.5748);}
 v=float3(Lin(v.r),Lin(v.g),Lin(v.b));
 v=float3(dot(v,float3(0.627404,0.329283,0.0433136)),dot(v,float3(0.069097,0.919540,0.0113612)),dot(v,float3(0.0163916,0.0880132,0.895595)));
 if(HLG!=0){
   // Inverse nominal 1000-nit HLG display OOTF (gamma 1.2), SDR white=203 nits.
   v*=0.203;
   float lum=dot(v,float3(0.2627,0.6780,0.0593));
   v*=lum>0.0?pow(lum,-1.0/6.0):0.0;
   v=float3(HlgOetf(v.r),HlgOetf(v.g),HlgOetf(v.b));
 }else{v=float3(PQ(v.r),PQ(v.g),PQ(v.b));}
 float y=dot(v,float3(0.2627,0.6780,0.0593));
 return float3(y,(v.b-y)/1.8814,(v.r-y)/1.4746);
}
[numthreads(16,16,1)]void Main(uint3 id:SV_DispatchThreadID){
 uint2 p=id.xy*2;
 if(p.x>=Width||p.y>=Height)return;
 float3 c00=Convert(p);
 float3 c10=Convert(p+uint2(1,0));
 float3 c01=Convert(p+uint2(0,1));
 float3 c11=Convert(p+uint2(1,1));
 yPlane[p]=((uint)round(clamp(64.0+876.0*c00.x,64.0,940.0)))<<6;
 yPlane[p+uint2(1,0)]=((uint)round(clamp(64.0+876.0*c10.x,64.0,940.0)))<<6;
 yPlane[p+uint2(0,1)]=((uint)round(clamp(64.0+876.0*c01.x,64.0,940.0)))<<6;
 yPlane[p+uint2(1,1)]=((uint)round(clamp(64.0+876.0*c11.x,64.0,940.0)))<<6;
 float2 c=(c00.yz+c01.yz)*0.5;
 uvPlane[id.xy]=((uint2)round(clamp(512.0+896.0*c,64.0,960.0)))<<6;
})";
 static void Check(HRESULT hr,const char* op){if(FAILED(hr))throw std::runtime_error(std::string(op)+" HRESULT="+std::to_string((unsigned)hr));}
 void Compile(const char*entry,ID3D11ComputeShader** out){
   Microsoft::WRL::ComPtr<ID3DBlob> code,err;HRESULT h=D3DCompile(shaderSrc,sizeof(shaderSrc)-1,nullptr,nullptr,nullptr,entry,"cs_5_0",D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&err);
   if(FAILED(h)&&err)throw std::runtime_error(std::string((const char*)err->GetBufferPointer(),err->GetBufferSize()));
   Check(h,"compile HDR shader");Check(d3->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,out),"create HDR compute shader");
 }
public:
 struct Surface {Texture texture;Microsoft::WRL::ComPtr<ID3D11UnorderedAccessView1> y,uv;};
 GpuHdrP010(ID3D11Device*dev,unsigned w,unsigned h):width(w),height(h){
   if(!w||!h||w%2||h%2)throw std::invalid_argument("P010 dimensions");
   Check(dev->QueryInterface(IID_PPV_ARGS(&d3)),"D3D11.3 planar UAV support");
   Compile("Main",&shader);
   D3D11_BUFFER_DESC b{};b.ByteWidth=16;b.Usage=D3D11_USAGE_DEFAULT;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
   Check(d3->CreateBuffer(&b,nullptr,&params),"HDR constant buffer");
 }
 Surface CreateSurface(){
   Surface out;D3D11_TEXTURE2D_DESC d{};d.Width=width;d.Height=height;d.Format=DXGI_FORMAT_P010;d.MipLevels=1;d.ArraySize=1;d.SampleDesc.Count=1;d.Usage=D3D11_USAGE_DEFAULT;d.BindFlags=D3D11_BIND_UNORDERED_ACCESS;
   Check(d3->CreateTexture2D(&d,nullptr,&out.texture),"P010 GPU surface");
   D3D11_UNORDERED_ACCESS_VIEW_DESC1 v{};v.ViewDimension=D3D11_UAV_DIMENSION_TEXTURE2D;v.Format=DXGI_FORMAT_R16_UINT;v.Texture2D.PlaneSlice=0;
   Check(d3->CreateUnorderedAccessView1(out.texture.Get(),&v,&out.y),"P010 luma UAV");
   v.Format=DXGI_FORMAT_R16G16_UINT;v.Texture2D.PlaneSlice=1;
   Check(d3->CreateUnorderedAccessView1(out.texture.Get(),&v,&out.uv),"P010 chroma UAV");return out;
 }
 void Convert(ID3D11DeviceContext*ctx,ID3D11ShaderResourceView*src,const Surface&out,HdrTransfer mode){
   struct {unsigned w,h,hlg,pad;} p{width,height,mode==HdrTransfer::SDR10?2u:(mode==HdrTransfer::HLG?1u:0u),0};
   ctx->UpdateSubresource(params.Get(),0,nullptr,&p,0,0);
   auto* cb=params.Get();ctx->CSSetConstantBuffers(0,1,&cb);ctx->CSSetShaderResources(0,1,&src);
   ID3D11UnorderedAccessView* uavs[2]={out.y.Get(),out.uv.Get()};
   ID3D11UnorderedAccessView* empty[2]={nullptr,nullptr};
   ctx->CSSetShader(shader.Get(),nullptr,0);ctx->CSSetUnorderedAccessViews(0,2,uavs,nullptr);
   ctx->Dispatch((width/2+15)/16,(height/2+15)/16,1);
   ctx->CSSetUnorderedAccessViews(0,2,empty,nullptr);ID3D11ShaderResourceView* emptySrv=nullptr;ctx->CSSetShaderResources(0,1,&emptySrv);ctx->CSSetShader(nullptr,nullptr,0);
 }
};
}
