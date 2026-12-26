#define NOMINMAX
#include <d3d11_1.h>
#include "gpu_dovi_luma.h"
#include <iostream>
#include <cassert>
#include <cmath>
#include <chrono>
using Microsoft::WRL::ComPtr;using namespace vrfusion_native;
int main(){try{
 ComPtr<ID3D11Device>d;ComPtr<ID3D11DeviceContext>c;assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,nullptr,0,D3D11_SDK_VERSION,&d,nullptr,&c)));
 D3D11_TEXTURE2D_DESC desc{};desc.Width=2160;desc.Height=1080;desc.Format=DXGI_FORMAT_R8G8B8A8_UNORM;desc.MipLevels=1;desc.ArraySize=1;desc.SampleDesc.Count=1;desc.Usage=D3D11_USAGE_DEFAULT;desc.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
 ComPtr<ID3D11Texture2D>t;ComPtr<ID3D11RenderTargetView>rtv;ComPtr<ID3D11ShaderResourceView>srv;assert(SUCCEEDED(d->CreateTexture2D(&desc,nullptr,&t)));assert(SUCCEEDED(d->CreateRenderTargetView(t.Get(),nullptr,&rtv)));assert(SUCCEEDED(d->CreateShaderResourceView(t.Get(),nullptr,&srv)));
 GpuDoviLuma analysis(d.Get(),2160,1080);ComPtr<ID3D11DeviceContext1>c1;assert(SUCCEEDED(c.As(&c1)));
 const float green[]={0,1,0,1}, blue[]={0,0,1,1}, black[]={0,0,0,1};double elapsed=0;
 const double g=203*(.2627*.329283+.678*.919540+.0593*.0880132);
 const double b=203*(.2627*.0433136+.678*.0113612+.0593*.895595);
 for(unsigned i=0;i<144;i++){
  c->ClearRenderTargetView(rtv.Get(),black);D3D11_RECT left{0,0,1080,1080},right{1080,0,2160,1080};
  if(i%3!=0)c1->ClearView(rtv.Get(),green,&left,1);if(i%3==2)c1->ClearView(rtv.Get(),blue,&right,1);
  auto start=std::chrono::steady_clock::now();auto s=analysis.Analyze(c.Get(),srv.Get(),i);elapsed+=std::chrono::duration<double,std::milli>(std::chrono::steady_clock::now()-start).count();
  assert(s.samples==16200);
  const double min=i%3==2?b:0,max=i%3==0?0:g,mean=i%3==0?0:(g+min)/2;
  assert(s.minNits<=s.meanNits&&s.meanNits<=s.maxNits);
  assert(std::abs(s.minNits-min)<.002&&std::abs(s.maxNits-max)<.002&&std::abs(s.meanNits-mean)<.002);
 }
 std::cout<<"GPU actual DOVI luma pass 144 phases, analysis avg ms="<<elapsed/144<<"\n";
 // Uniform non-zero gray frame: min == max, verify rounding never pushes mean outside [min, max].
 const float gray[]={0.5f,0.5f,0.5f,1.0f};
 c->ClearRenderTargetView(rtv.Get(),gray);
 auto gs=analysis.Analyze(c.Get(),srv.Get(),0);
 assert(gs.minNits<=gs.meanNits&&gs.meanNits<=gs.maxNits&&gs.minNits==gs.maxNits);
}catch(const std::exception&e){std::cerr<<e.what()<<"\n";return 1;}}
