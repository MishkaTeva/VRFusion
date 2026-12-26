#define NOMINMAX
#include <d3d11_1.h>
#include "gpu_hdr10plus.h"
#include <iostream>
#include <cassert>
#include <chrono>
using Microsoft::WRL::ComPtr;using namespace vrfusion_native;
int main(){try{
 ComPtr<ID3D11Device>d;ComPtr<ID3D11DeviceContext>c;assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,nullptr,0,D3D11_SDK_VERSION,&d,nullptr,&c)));
 D3D11_TEXTURE2D_DESC desc{};desc.Width=2160;desc.Height=1080;desc.Format=DXGI_FORMAT_R8G8B8A8_UNORM;desc.MipLevels=1;desc.ArraySize=1;desc.SampleDesc.Count=1;desc.Usage=D3D11_USAGE_DEFAULT;desc.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
 ComPtr<ID3D11Texture2D>t;ComPtr<ID3D11RenderTargetView>rtv;ComPtr<ID3D11ShaderResourceView>srv;assert(SUCCEEDED(d->CreateTexture2D(&desc,nullptr,&t)));assert(SUCCEEDED(d->CreateRenderTargetView(t.Get(),nullptr,&rtv)));assert(SUCCEEDED(d->CreateShaderResourceView(t.Get(),nullptr,&srv)));
 GpuHdr10PlusAnalysis analysis(d.Get(),2160,1080);ComPtr<ID3D11DeviceContext1>c1;assert(SUCCEEDED(c.As(&c1)));
 const float green[]={0,1,0,1}, blue[]={0,0,1,1}, black[]={0,0,0,1};double elapsed=0;
 for(unsigned i=0;i<144;i++){
  c->ClearRenderTargetView(rtv.Get(),black);D3D11_RECT left{0,0,1080,1080},right{1080,0,2160,1080};c1->ClearView(rtv.Get(),green,&left,1);if(i&1)c1->ClearView(rtv.Get(),blue,&right,1);
  auto start=std::chrono::steady_clock::now();auto s=analysis.Analyze(c.Get(),srv.Get(),i);elapsed+=std::chrono::duration<double,std::milli>(std::chrono::steady_clock::now()-start).count();
  assert(s.count==16200);assert(s.maxScl[0]==668u&&s.maxScl[1]==1867u&&s.maxScl[2]==((i&1)?1818u:179u));
  assert(s.histogram[1867]==8100);assert((i&1)?s.histogram[1818]==8100:s.histogram[0]==8100);
 }
 std::cout<<"GPU actual statistics pass 144 phases, analysis avg ms="<<elapsed/144<<"\n";
}catch(const std::exception&e){std::cerr<<e.what()<<"\n";return 1;}}
