#define NOMINMAX
#undef NDEBUG
#include "gpu_l4_atlas.h"
#include "sdr_pip_color_preview.h"
#include "../../driver_vrfusion/src/stereo_layout.h"
#include <cassert>
#include <cstdio>
#include <cstring>
#include <random>
#include <vector>
#pragma comment(lib,"d3d11.lib")
using namespace vrfusion::l4;
using vrfusion_native::GpuL4AtlasP010;
using vrfusion_native::GpuHdrP010;
using namespace vrfusion_native::sdr_pip_color;
struct Device{
    ComPtr<ID3D11Device> d;ComPtr<ID3D11DeviceContext> c;
    explicit Device(IDXGIAdapter* adapter=nullptr){
        D3D_FEATURE_LEVEL level=D3D_FEATURE_LEVEL_11_0;
        Check(D3D11CreateDevice(adapter,adapter?D3D_DRIVER_TYPE_UNKNOWN:D3D_DRIVER_TYPE_HARDWARE,
            nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&c),"fixture D3D11 device");
    }
};
struct SharedHandle{
    HANDLE value=nullptr;~SharedHandle(){if(value)CloseHandle(value);}
};
static std::vector<uint8_t> Pattern(uint32_t w,uint32_t h,unsigned seed){
    std::vector<uint8_t> v(size_t(w)*h*4);std::mt19937 r(seed);
    for(size_t i=0;i<v.size();i+=4){for(size_t c=0;c<3;++c)v[i+c]=uint8_t(r()%256);v[i+3]=255;}
    return v;
}
static ComPtr<ID3D11Texture2D> Upload(Device& g,const std::vector<uint8_t>& v){
    assert(v.size()==size_t(Width)*SceneHeight*4);
    D3D11_TEXTURE2D_DESC d{};d.Width=Width;d.Height=SceneHeight;d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    d.ArraySize=1;d.MipLevels=1;d.SampleDesc.Count=1;d.Usage=D3D11_USAGE_DEFAULT;d.BindFlags=D3D11_BIND_SHADER_RESOURCE;
    D3D11_SUBRESOURCE_DATA data{};data.pSysMem=v.data();data.SysMemPitch=Width*4;
    ComPtr<ID3D11Texture2D> source;Check(g.d->CreateTexture2D(&d,&data,&source),"fixture scene");return source;
}
static ComPtr<ID3D11Texture2D> Stage(Device& g,ID3D11Texture2D* tex){
    D3D11_TEXTURE2D_DESC desc{};tex->GetDesc(&desc);desc.Usage=D3D11_USAGE_STAGING;desc.BindFlags=0;
    desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;desc.MiscFlags=0;
    ComPtr<ID3D11Texture2D> read;Check(g.d->CreateTexture2D(&desc,nullptr,&read),"fixture staging");
    g.c->CopyResource(read.Get(),tex);return read;
}
static void CheckAtlas(Device& g,ID3D11Texture2D* tex,const std::vector<uint8_t>& scene,const std::vector<uint8_t>& cam,bool standby){
    auto stage=Stage(g,tex);D3D11_MAPPED_SUBRESOURCE map{};Check(g.c->Map(stage.Get(),0,D3D11_MAP_READ,0,&map),"fixture atlas map");
    assert(map.RowPitch>=Width*4);
    const auto* bytes=static_cast<const uint8_t*>(map.pData);
    for(uint32_t y=0;y<AtlasHeight;++y){
        const auto* row=bytes+size_t(y)*map.RowPitch;
        if(y<SceneHeight&&!standby)assert(std::memcmp(row,scene.data()+size_t(y)*Width*4,Width*4)==0);
        else if(y>=SceneHeight&&!standby){
            assert(std::memcmp(row,cam.data()+size_t(y-SceneHeight)*CameraWidth*4,CameraWidth*4)==0);
            for(uint32_t x=CameraWidth*4;x<Width*4;++x)assert(row[x]==0);
        }else for(uint32_t x=0;x<Width*4;++x)assert(row[x]==0);
    }
    g.c->Unmap(stage.Get(),0);
}
static uint64_t checked=0,different=0;static unsigned maxError=0;
static void CompareP010(Device& g,const GpuHdrP010::Surface& out,const PreviewResult& oracle){
    assert(oracle.valid);auto stage=Stage(g,out.texture.Get());D3D11_MAPPED_SUBRESOURCE m{};
    Check(g.c->Map(stage.Get(),0,D3D11_MAP_READ,0,&m),"fixture P010 readback");assert(m.RowPitch>=Width*2);
    auto compare=[](uint16_t observed,uint16_t expected,unsigned high){
        assert((observed&63u)==0&&(observed>>6)>=64&&static_cast<unsigned>(observed>>6)<=high);
        const auto err=unsigned(std::abs(int(observed>>6)-int(expected>>6)));++checked;if(err)++different;maxError=(std::max)(maxError,err);
        if(err>1){std::fprintf(stderr,"L4 P010 mismatch obs=%u ref=%u err=%u\n",unsigned(observed>>6),unsigned(expected>>6),err);std::abort();}
    };
    const auto* p=static_cast<const uint8_t*>(m.pData);
    for(uint32_t y=0;y<SceneHeight;++y){
        const auto* row=reinterpret_cast<const uint16_t*>(p+size_t(y)*m.RowPitch);
        for(uint32_t x=0;x<Width;++x)compare(row[x],oracle.frame.yPlane[size_t(y)*Width+x],940);
    }
    for(uint32_t y=0;y<SceneHeight/2;++y){
        const auto* row=reinterpret_cast<const uint16_t*>(p+size_t(SceneHeight+y)*m.RowPitch);
        for(uint32_t x=0;x<Width;++x)compare(row[x],oracle.frame.uvPlane[size_t(y)*Width+x],960);
    }
    g.c->Unmap(stage.Get(),0);
}
int main(){
    Device producer;
    ComPtr<IDXGIDevice> dxgi;Check(producer.d.As(&dxgi),"fixture dxgi device");
    ComPtr<IDXGIAdapter> adapter;Check(dxgi->GetAdapter(&adapter),"fixture adapter");
    Device consumer(adapter.Get());
    auto atlas=CreateAtlas(producer.d.Get());ComPtr<IDXGIResource1> resource;
    Check(atlas.Texture()->QueryInterface(IID_PPV_ARGS(&resource)),"fixture resource");
    SharedHandle handle;Check(resource->CreateSharedHandle(nullptr,DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,nullptr,&handle.value),"fixture unnamed handle");
    ComPtr<ID3D11Device1> dev1;Check(consumer.d.As(&dev1),"fixture consumer D3D11.1");
    ComPtr<ID3D11Texture2D> received;Check(dev1->OpenSharedResource1(handle.value,IID_PPV_ARGS(&received)),"fixture open same adapter");
    ComPtr<IDXGIKeyedMutex> key;Check(received.As(&key),"fixture consumer key");
    auto scene=Pattern(Width,SceneHeight,11),camera=Pattern(CameraWidth,CameraHeight,22);
    auto source=Upload(producer,scene);auto wrongDevice=Upload(consumer,scene);
    GpuHdrP010 surfaceFactory(consumer.d.Get(),Width,SceneHeight);auto out=surfaceFactory.CreateSurface();
    GpuL4AtlasP010 convert(consumer.d.Get());
    assert(atlas.Key()->AcquireSync(0,1000)==S_OK);
    assert(!WriteHeldAtlas(producer.c.Get(),atlas,wrongDevice.Get(),camera.data(),camera.size(),false,0));
    assert(!WriteHeldAtlas(producer.c.Get(),atlas,source.Get(),camera.data(),camera.size()-1,false,0));
    assert(WriteHeldAtlas(producer.c.Get(),atlas,source.Get(),camera.data(),camera.size(),false,35));
    assert(atlas.Key()->ReleaseSync(1)==S_OK);
    assert(key->AcquireSync(1,1000)==S_OK);
    std::vector<uint8_t> expected(scene.size());
    vrfusion::CopyStereoRgba(expected.data(),scene.data(),Width,SceneHeight,Width*4,35);
    CheckAtlas(consumer,received.Get(),expected,camera,false);
    Receipt receipt{7,1,2,123,12,40,950,1000,Interpretation::SyntheticSrgbFull709,true};
    Expected scope{7,1,2,123,12,receipt.interpretation,true};
    assert(!convert.ConvertHeld(consumer.c.Get(),received.Get(),receipt,scope,1250,out));
    auto noCamera=receipt;noCamera.cameraPresent=false;
    assert(!convert.ConvertHeld(consumer.c.Get(),received.Get(),noCamera,scope,1001,out));
    assert(!convert.ConvertHeld(consumer.c.Get(),wrongDevice.Get(),receipt,scope,1001,out)); // ordinary source is not atlas
    auto alternate=surfaceFactory.CreateSurface();auto wrongPlane=out;wrongPlane.uv=alternate.uv;
    assert(!convert.ConvertHeld(consumer.c.Get(),received.Get(),receipt,scope,1001,wrongPlane));
    wrongPlane=out;wrongPlane.y=out.uv;
    assert(!convert.ConvertHeld(consumer.c.Get(),received.Get(),receipt,scope,1001,wrongPlane));
    assert(convert.ConvertHeld(consumer.c.Get(),received.Get(),receipt,scope,1001,out));
    vrfusion::DrawStereoCamera(expected.data(),camera.data(),true);
    Config cfg{};cfg.outputMode=OutputMode::Hdr10Pq;cfg.width=Width;cfg.height=SceneHeight;
    cfg.sceneColor={Transfer::Srgb,Range::Full,Primaries::Bt709,Provenance::Synthetic};
    auto oracle=CompositePreview(cfg,expected.data(),expected.size(),nullptr,0);
    CompareP010(consumer,out,oracle);
    // Standby owns the same key but cannot leak the previous camera region.
    assert(key->ReleaseSync(0)==S_OK);assert(atlas.Key()->AcquireSync(0,1000)==S_OK);
    assert(!WriteHeldAtlas(producer.c.Get(),atlas,nullptr,camera.data(),camera.size(),true,0));
    assert(WriteHeldAtlas(producer.c.Get(),atlas,nullptr,nullptr,0,true,0));assert(atlas.Key()->ReleaseSync(1)==S_OK);
    assert(key->AcquireSync(1,1000)==S_OK);CheckAtlas(consumer,received.Get(),expected,camera,true);
    receipt.sequence=2;scope.sequence=2;receipt.epoch=3;scope.epoch=3;receipt.qpc=124;scope.qpc=124;
    receipt.cameraPresent=false;receipt.cameraAtMs=receipt.cameraSequence=0;receipt.publishedAtMs=1100;
    assert(convert.ConvertHeld(consumer.c.Get(),received.Get(),receipt,scope,1101,out));
    // Exact neutral black P010 under the same held slot; no old PiP.
    std::fill(expected.begin(),expected.end(),uint8_t{0});
    CompareP010(consumer,out,CompositePreview(cfg,expected.data(),expected.size(),nullptr,0));
    assert(key->ReleaseSync(0)==S_OK);
    std::printf("L4_ATLAS_SHARED_P010_PASS codes=%llu differing_by_1=%llu max=%u\n",
        static_cast<unsigned long long>(checked),static_cast<unsigned long long>(different),maxError);
}
