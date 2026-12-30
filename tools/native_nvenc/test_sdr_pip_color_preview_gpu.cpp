#define NOMINMAX
#undef NDEBUG
#include <d3d11.h>
#include "sdr_pip_color_preview_gpu.h"
#include <cassert>
#include <cstdio>
#include <cstring>
#include <vector>
#include <random>
#include <limits>
#pragma comment(lib,"d3d11.lib")
using namespace vrfusion_native::sdr_pip_color;
using Microsoft::WRL::ComPtr;
namespace {
struct alignas(16) Params {
    uint32_t width=0,height=0,mode=0,pipEnabled=0;
    uint32_t x=0,y=0,w=0,h=0;
    float nits=203,alpha=0;
    uint32_t sceneSrgb=0,pipSrgb=0,sceneLimited=0,pipLimited=0,scene2020=0,pip2020=0;
};
static_assert(sizeof(Params)==64,"HLSL constant layout");
bool Pack(const Config& cfg,Params& out) {
    out={};
    if(Validate(cfg)!=RejectReason::None||cfg.outputMode==OutputMode::Hdr10Plus)return false;
    out.width=cfg.width;out.height=cfg.height;out.mode=static_cast<uint32_t>(cfg.outputMode);
    out.nits=static_cast<float>(cfg.paperWhiteNits);
    out.sceneSrgb=cfg.sceneColor.transfer==Transfer::Srgb;
    out.sceneLimited=cfg.sceneColor.range==Range::Limited;
    out.scene2020=cfg.sceneColor.primaries==Primaries::Bt2020;
    if(cfg.pipEnabled&&cfg.pipPlacement==PipPlacement::EncodedComposite&&cfg.pipAlpha>0){
        out.pipEnabled=1;out.x=cfg.pipRect.x;out.y=cfg.pipRect.y;out.w=cfg.pipRect.width;out.h=cfg.pipRect.height;
        out.alpha=cfg.pipAlpha;out.pipSrgb=cfg.pipColor.transfer==Transfer::Srgb;
        out.pipLimited=cfg.pipColor.range==Range::Limited;out.pip2020=cfg.pipColor.primaries==Primaries::Bt2020;
    }
    return true;
}
struct Device {
    ComPtr<ID3D11Device> d;ComPtr<ID3D11DeviceContext> c;ComPtr<ID3D11ComputeShader> shader;
    Device(){
        D3D_FEATURE_LEVEL level=D3D_FEATURE_LEVEL_11_0;
        assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&c)));
        for(auto fmt:{DXGI_FORMAT_R32_UINT,DXGI_FORMAT_R32G32_UINT}){
            UINT f=0;assert(SUCCEEDED(d->CheckFormatSupport(fmt,&f))&&(f&D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW));
        }
        ComPtr<ID3DBlob> code;std::string error;
        if(!CompilePipHlslBytecode(code,error)){std::fprintf(stderr,"%s\n",error.c_str());std::exit(1);}
        assert(SUCCEEDED(d->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader)));
    }
};
D3D11_TEXTURE2D_DESC Desc(UINT w,UINT h,DXGI_FORMAT format,UINT flags){
    D3D11_TEXTURE2D_DESC p{};p.Width=w;p.Height=h;p.Format=format;p.MipLevels=1;p.ArraySize=1;p.SampleDesc.Count=1;p.Usage=D3D11_USAGE_DEFAULT;p.BindFlags=flags;return p;
}
ComPtr<ID3D11Texture2D> Upload(Device& g,UINT w,UINT h,const std::vector<uint8_t>& v){
    assert(v.size()==static_cast<size_t>(w)*h*4);
    auto desc=Desc(w,h,DXGI_FORMAT_R8G8B8A8_UNORM,D3D11_BIND_SHADER_RESOURCE);
    D3D11_SUBRESOURCE_DATA data{};data.pSysMem=v.data();data.SysMemPitch=w*4;
    ComPtr<ID3D11Texture2D> texture;assert(SUCCEEDED(g.d->CreateTexture2D(&desc,&data,&texture)));return texture;
}
std::vector<uint32_t> Read(Device& g,ID3D11Texture2D* tex,UINT elementsPerPixel) {
    D3D11_TEXTURE2D_DESC d{};tex->GetDesc(&d);d.Usage=D3D11_USAGE_STAGING;d.BindFlags=0;d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    ComPtr<ID3D11Texture2D> stage;assert(SUCCEEDED(g.d->CreateTexture2D(&d,nullptr,&stage)));g.c->CopyResource(stage.Get(),tex);
    D3D11_MAPPED_SUBRESOURCE map{};assert(SUCCEEDED(g.c->Map(stage.Get(),0,D3D11_MAP_READ,0,&map)));
    const UINT row=d.Width*elementsPerPixel;assert(map.RowPitch>=row*4);std::vector<uint32_t> out(static_cast<size_t>(row)*d.Height);
    for(UINT y=0;y<d.Height;++y)std::memcpy(out.data()+static_cast<size_t>(y)*row,static_cast<const uint8_t*>(map.pData)+static_cast<size_t>(y)*map.RowPitch,row*4);
    g.c->Unmap(stage.Get(),0);return out;
}
constexpr UINT kSentinel=0xdeadbeef;
struct Planes{std::vector<uint32_t> y,uv;};
Planes Dispatch(Device& g,UINT w,UINT h,const std::vector<uint8_t>& scene,UINT pw,UINT ph,const std::vector<uint8_t>& pip,const Params& p){
    auto src=Upload(g,w,h,scene);auto inset=Upload(g,pw,ph,pip);
    ComPtr<ID3D11ShaderResourceView> s,t;assert(SUCCEEDED(g.d->CreateShaderResourceView(src.Get(),nullptr,&s)));assert(SUCCEEDED(g.d->CreateShaderResourceView(inset.Get(),nullptr,&t)));
    auto yd=Desc(w,h,DXGI_FORMAT_R32_UINT,D3D11_BIND_UNORDERED_ACCESS),ud=Desc(w/2,h/2,DXGI_FORMAT_R32G32_UINT,D3D11_BIND_UNORDERED_ACCESS);
    ComPtr<ID3D11Texture2D> y,u;assert(SUCCEEDED(g.d->CreateTexture2D(&yd,nullptr,&y)));assert(SUCCEEDED(g.d->CreateTexture2D(&ud,nullptr,&u)));
    ComPtr<ID3D11UnorderedAccessView> yu,uu;assert(SUCCEEDED(g.d->CreateUnorderedAccessView(y.Get(),nullptr,&yu)));assert(SUCCEEDED(g.d->CreateUnorderedAccessView(u.Get(),nullptr,&uu)));
    const UINT clear[4]={kSentinel,kSentinel,kSentinel,kSentinel};g.c->ClearUnorderedAccessViewUint(yu.Get(),clear);g.c->ClearUnorderedAccessViewUint(uu.Get(),clear);
    D3D11_BUFFER_DESC b{};b.ByteWidth=sizeof(p);b.Usage=D3D11_USAGE_IMMUTABLE;b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
    D3D11_SUBRESOURCE_DATA pd{};pd.pSysMem=&p;ComPtr<ID3D11Buffer> cb;assert(SUCCEEDED(g.d->CreateBuffer(&b,&pd,&cb)));
    ID3D11ShaderResourceView* srvs[]={s.Get(),t.Get()};ID3D11UnorderedAccessView* uavs[]={yu.Get(),uu.Get()};auto* cp=cb.Get();
    g.c->CSSetShader(g.shader.Get(),nullptr,0);g.c->CSSetShaderResources(0,2,srvs);g.c->CSSetUnorderedAccessViews(0,2,uavs,nullptr);g.c->CSSetConstantBuffers(0,1,&cp);
    g.c->Dispatch((w+31)/32,(h+31)/32,1);
    srvs[0]=srvs[1]=nullptr;uavs[0]=uavs[1]=nullptr;cp=nullptr;g.c->CSSetShaderResources(0,2,srvs);g.c->CSSetUnorderedAccessViews(0,2,uavs,nullptr);g.c->CSSetConstantBuffers(0,1,&cp);g.c->CSSetShader(nullptr,nullptr,0);
    return {Read(g,y.Get(),1),Read(g,u.Get(),2)};
}
std::vector<uint8_t> Pattern(UINT w,UINT h,unsigned seed){
    std::vector<uint8_t> v(static_cast<size_t>(w)*h*4);std::mt19937 r(seed);
    for(size_t i=0;i<v.size();i+=4){for(size_t c=0;c<3;++c)v[i+c]=uint8_t(r()%256);v[i+3]=uint8_t((i/4)%256);}
    return v;
}
ColorDesc Color(unsigned i){
    return {i&1?Transfer::Bt709:Transfer::Srgb,i&2?Range::Limited:Range::Full,i&4?Primaries::Bt2020:Primaries::Bt709,Provenance::Synthetic};
}
Config Base(OutputMode m,UINT w,UINT h){
    Config c{};c.outputMode=m;c.width=w;c.height=h;c.sceneColor=Color(0);c.pipColor=Color(0);c.pipRect={2,2,16,12};c.pipAlpha=.65f;c.pipEnabled=true;c.pipPlacement=PipPlacement::EncodedComposite;return c;
}
uint64_t total=0,different=0;unsigned worst=0;
void Compare(const std::vector<uint32_t>& gpu,const std::vector<uint16_t>& cpu,UINT maxCode){
    assert(gpu.size()==cpu.size());
    for(size_t i=0;i<gpu.size();++i){
        assert((gpu[i]&63)==0&&gpu[i]>>6u>=64&&gpu[i]>>6u<=maxCode);
        const auto err=unsigned(std::abs(int(gpu[i]>>6)-int(cpu[i]>>6)));
        ++total;if(err)++different;worst=std::max(worst,err);
        if(err>1){std::fprintf(stderr,"parity mismatch index=%zu GPU=%u CPU=%u error=%u\n",i,gpu[i]>>6,unsigned(cpu[i]>>6),err);std::exit(1);}
    }
}
void Case(Device& g,const Config& cfg){
    auto scene=Pattern(cfg.width,cfg.height,123);auto pip=Pattern(cfg.pipRect.width,cfg.pipRect.height,456);
    Params p{};assert(Pack(cfg,p));
    const auto ref=CompositePreview(cfg,scene.data(),scene.size(),pip.data(),pip.size());assert(ref.valid&&!ref.liveEnabled&&!ref.physicalColorProof);
    auto result=Dispatch(g,cfg.width,cfg.height,scene,cfg.pipRect.width,cfg.pipRect.height,pip,p);
    Compare(result.y,ref.frame.yPlane,940);Compare(result.uv,ref.frame.uvPlane,960);
    auto base=cfg;base.pipEnabled=false;assert(Pack(base,p));
    auto noPip=Dispatch(g,cfg.width,cfg.height,scene,cfg.pipRect.width,cfg.pipRect.height,pip,p);
    const auto& r=cfg.pipRect;uint64_t changes=0;
    for(UINT y=0;y<cfg.height;++y)for(UINT x=0;x<cfg.width;++x){
        const size_t i=static_cast<size_t>(y)*cfg.width+x;
        const bool inside=ref.composed&&x>=r.x&&x<r.x+r.width&&y>=r.y&&y<r.y+r.height;
        if(!inside)assert(result.y[i]==noPip.y[i]);else if(result.y[i]!=noPip.y[i])++changes;
    }
    for(UINT y=0;y<cfg.height/2;++y)for(UINT x=0;x<cfg.width/2;++x){
        const size_t i=(static_cast<size_t>(y)*(cfg.width/2)+x)*2;
        const bool inside=ref.composed&&2*x>=r.x&&2*x<r.x+r.width&&2*y>=r.y&&2*y<r.y+r.height;
        if(!inside)assert(result.uv[i]==noPip.uv[i]&&result.uv[i+1]==noPip.uv[i+1]);
    }
    if(ref.composed)assert(changes>0);else assert(result.y==noPip.y&&result.uv==noPip.uv);
}
void Gates(Device& g){
    auto base=Base(OutputMode::Hdr10Pq,132,70);Params p{};
    for(auto mode:{OutputMode::DoviP81,OutputMode::Hdr10Plus,OutputMode::Unknown}){
        auto bad=base;bad.outputMode=mode;assert(!Pack(bad,p));bad.pipEnabled=false;assert(!Pack(bad,p));
    }
    auto bad=base;bad.pipRect.x=60;assert(!Pack(bad,p));bad=base;bad.pipRect.x=3;assert(!Pack(bad,p));
    bad=base;bad.pipRect.width=0;assert(!Pack(bad,p));bad=base;bad.pipRect.x=UINT32_MAX;assert(!Pack(bad,p));
    bad=base;bad.sceneColor.provenance=Provenance::Unknown;assert(!Pack(bad,p));bad=base;bad.pipColor.transfer=Transfer::Unknown;assert(!Pack(bad,p));
    bad=base;bad.pipAlpha=std::numeric_limits<float>::quiet_NaN();assert(!Pack(bad,p));bad=base;bad.paperWhiteNits=401;assert(!Pack(bad,p));
    bad=base;bad.width=130;assert(!Pack(bad,p));bad=base;bad.height=71;assert(!Pack(bad,p));
    auto scene=Pattern(base.width,base.height,10),pip=Pattern(16,12,11);
    assert(Pack(base,p));
    const auto original=p;
    for(unsigned gate=0;gate<4;++gate){
        p=original;if(gate<2)p.mode=3+gate;else if(gate==2)p.width=130;else p.height=71;
        const auto v=Dispatch(g,base.width,base.height,scene,16,12,pip,p);
        for(auto t:v.y)assert(t==kSentinel);for(auto t:v.uv)assert(t==kSentinel);
    }
    p=original;p.pipEnabled=0;const auto bypass=Dispatch(g,base.width,base.height,scene,16,12,pip,p);
    for(unsigned gate=0;gate<4;++gate){
        p=original;if(gate==0)p.x=60;else if(gate==1)p.x=3;else if(gate==2)p.w=0;else p.x=UINT32_MAX;
        const auto v=Dispatch(g,base.width,base.height,scene,16,12,pip,p);assert(v.y==bypass.y&&v.uv==bypass.uv);
    }
    std::puts("invalid metadata rejected pre-dispatch; 4 shader no-write and 4 exact PiP bypass cases passed");
}
}
int main(){
    Device g;
    for(auto m:{OutputMode::Sdr10,OutputMode::Hdr10Pq,OutputMode::Hlg}){
        for(unsigned i=0;i<8;++i){auto c=Base(m,132,70);c.sceneColor=Color(i);c.pipColor=Color(7-i);c.pipRect.x=i&1?66:2;c.paperWhiteNits=i&1?80:400;c.pipAlpha=i&1?1.0f:.65f;Case(g,c);}
        auto c=Base(m,132,70);c.pipAlpha=0;Case(g,c);c.pipAlpha=1;c.pipPlacement=PipPlacement::ExternalOverlay;Case(g,c);
    }
    auto full=Base(OutputMode::Hdr10Pq,2160,1080);full.pipRect={952,120,128,96};Case(g,full);
    Gates(g);
    std::printf("L4_GPU_REFERENCE_PASS codes=%llu differing_by_1=%llu max_10bit_error=%u\n",static_cast<unsigned long long>(total),static_cast<unsigned long long>(different),worst);
}
