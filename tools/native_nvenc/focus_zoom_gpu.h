#pragma once
#include "../../driver_vrfusion/src/focus_zoom_preview.h"
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <cstdint>
#include <string>

#pragma comment(lib,"d3dcompiler.lib")
namespace vrfusion_native::focus_zoom_gpu {
namespace preview=vrfusion::focus_zoom_preview;

// Isolated SDR preview only. No live compositor wiring, optics or comfort claim.
struct Frame {
    preview::Scope scope{};
    std::uint64_t epoch=0,sequence=0;
    std::uint32_t width=0,height=0;
    bool rgba8=false,sdr=false;
};
struct alignas(16) Params {
    std::uint32_t width=0,height=0,enabled=0,generationLo=0;
    std::uint32_t generationHi=0,expectedLo=0,expectedHi=0,padding=0;
    float left[4]{},right[4]{};
};
static_assert(sizeof(Params)==64,"HLSL constant buffer layout");

inline Params Pack(preview::Preview& policy,preview::Input input,std::uint64_t now,const Frame& frame) noexcept {
    Params out{};
    out.width=frame.width;out.height=frame.height;
    out.generationLo=static_cast<std::uint32_t>(frame.scope.generation);
    out.generationHi=static_cast<std::uint32_t>(frame.scope.generation>>32);
    out.expectedLo=static_cast<std::uint32_t>(input.scope.generation);
    out.expectedHi=static_cast<std::uint32_t>(input.scope.generation>>32);
    const bool match=frame.scope.Valid()&&frame.scope==input.scope&&
        frame.epoch!=0&&(frame.epoch&1u)==0&&frame.sequence!=0&&frame.sequence==input.sequence&&frame.rgba8&&frame.sdr&&
        frame.width==input.sbsWidth&&frame.height==input.height&&frame.width!=0&&frame.height!=0;
    if(!match)input.localOptIn=false; // cancel/rearm, never transfer a valid hold onto foreign geometry
    const auto decision=policy.Update(input,now);
    if(!match||!decision.geometryKnown||!decision.active)return out;
    out.enabled=1;
    const auto l=decision.left; const auto r=decision.right;
    out.left[0]=static_cast<float>(l.x0);out.left[1]=static_cast<float>(l.y0);
    out.left[2]=static_cast<float>(l.x1);out.left[3]=static_cast<float>(l.y1);
    out.right[0]=static_cast<float>(r.x0);out.right[1]=static_cast<float>(r.y0);
    out.right[2]=static_cast<float>(r.x1);out.right[3]=static_cast<float>(r.y1);
    return out;
}

inline constexpr char ShaderSource[]=R"(
Texture2D<float4> src:register(t0);
RWTexture2D<unorm float4> dst:register(u0);
cbuffer Params:register(b0){
 uint Width,Height,Enabled,GenerationLo;
 uint GenerationHi,ExpectedLo,ExpectedHi,Padding;
 float4 Left,Right;
};
bool ValidCrop(float4 c,float2 bound) {
 return all(c.xy>=0.0)&&all(c.zw<=bound)&&all(c.zw>c.xy);
}
[numthreads(16,16,1)]
void main(uint3 id:SV_DispatchThreadID){
 uint sw,sh,dw,dh;src.GetDimensions(sw,sh);dst.GetDimensions(dw,dh);
 if(sw!=Width||sh!=Height||dw!=Width||dh!=Height||id.x>=Width||id.y>=Height)return;
 if(Width==0||Height==0||(Width&1)!=0||Enabled!=1||GenerationLo!=ExpectedLo||GenerationHi!=ExpectedHi||((GenerationLo|GenerationHi)==0)){
  dst[id.xy]=src.Load(int3(id.xy,0));return;
 }
 uint ew=Width/2,eye=id.x>=ew?1:0,origin=eye*ew;
 float2 bound=float2(ew,Height);
 if(!ValidCrop(Left,bound)||!ValidCrop(Right,bound)){
  dst[id.xy]=src.Load(int3(id.xy,0));return;
 }
 float4 crop=eye==0?Left:Right;
 float2 uv=(float2(id.x-origin,id.y)+0.5)/bound;
 float2 p=clamp(lerp(crop.xy,crop.zw,uv)-0.5,0.0,bound-1.0);
 int2 a=(int2)floor(p),b=min(a+1,int2(ew-1,Height-1));
 float2 t=frac(p);
 int ox=(int)origin;
 float4 v00=src.Load(int3(a.x+ox,a.y,0));
 float4 v10=src.Load(int3(b.x+ox,a.y,0));
 float4 v01=src.Load(int3(a.x+ox,b.y,0));
 float4 v11=src.Load(int3(b.x+ox,b.y,0));
 dst[id.xy]=lerp(lerp(v00,v10,t.x),lerp(v01,v11,t.x),t.y);
}
)";
inline bool Compile(Microsoft::WRL::ComPtr<ID3DBlob>& code,std::string& error){
    Microsoft::WRL::ComPtr<ID3DBlob> diagnostics;
    const HRESULT hr=D3DCompile(ShaderSource,sizeof(ShaderSource)-1,nullptr,nullptr,nullptr,"main","cs_5_0",
        D3DCOMPILE_ENABLE_STRICTNESS|D3DCOMPILE_WARNINGS_ARE_ERRORS,0,&code,&diagnostics);
    if(FAILED(hr)){
        if(diagnostics)error.assign(static_cast<const char*>(diagnostics->GetBufferPointer()),diagnostics->GetBufferSize());
        else error="Focus zoom shader compile failed";
        return false;
    }
    return true;
}
} // namespace vrfusion_native::focus_zoom_gpu
