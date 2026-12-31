#pragma once
#include "l4_atlas_contract.h"
#include "eye_shift_regions.h"
#include <d3d11.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <stdexcept>
#include <string>

namespace vrfusion::l4 {
using Microsoft::WRL::ComPtr;
inline void Check(HRESULT hr,const char* operation){
    if(FAILED(hr))throw std::runtime_error(std::string(operation)+" HRESULT="+std::to_string(static_cast<unsigned>(hr)));
}
inline bool ExactDimensions(const D3D11_TEXTURE2D_DESC& d,uint32_t height){
    return d.Width==Width&&d.Height==height&&d.Format==static_cast<DXGI_FORMAT>(Format)&&
        d.ArraySize==1&&d.MipLevels==1&&d.SampleDesc.Count==1&&d.SampleDesc.Quality==0;
}
inline bool ExactAtlas(const D3D11_TEXTURE2D_DESC& d){
    return ExactDimensions(d,AtlasHeight)&&d.Usage==D3D11_USAGE_DEFAULT&&d.CPUAccessFlags==0&&
        d.BindFlags==(D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE)&&
        d.MiscFlags==(D3D11_RESOURCE_MISC_SHARED_NTHANDLE|D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX);
}
inline bool SameDevice(ID3D11DeviceChild* child,ID3D11Device* device){
    if(!child||!device)return false;
    ComPtr<ID3D11Device> owner;child->GetDevice(&owner);return owner.Get()==device;
}
class Atlas {
    ComPtr<ID3D11Texture2D> texture;
    ComPtr<ID3D11RenderTargetView> clearView;
    ComPtr<IDXGIKeyedMutex> key;
    friend Atlas CreateAtlas(ID3D11Device*);
    friend bool WriteHeldAtlas(ID3D11DeviceContext*,const Atlas&,ID3D11Texture2D*,const uint8_t*,size_t,bool,int);
public:
    Atlas()=default;
    Atlas(Atlas&&)=default;Atlas& operator=(Atlas&&)=default;
    Atlas(const Atlas&)=delete;Atlas& operator=(const Atlas&)=delete;
    // The returned resource and key are an inseparable pair built by CreateAtlas.
    ID3D11Texture2D* Texture()const{return texture.Get();}
    IDXGIKeyedMutex* Key()const{return key.Get();}
};
inline Atlas CreateAtlas(ID3D11Device* d){
    if(!d)throw std::invalid_argument("L4 device");
    Atlas a;D3D11_TEXTURE2D_DESC p{};
    p.Width=Width;p.Height=AtlasHeight;p.Format=DXGI_FORMAT_R8G8B8A8_UNORM;p.MipLevels=1;p.ArraySize=1;
    p.SampleDesc.Count=1;p.Usage=D3D11_USAGE_DEFAULT;p.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
    p.MiscFlags=D3D11_RESOURCE_MISC_SHARED_NTHANDLE|D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
    Check(d->CreateTexture2D(&p,nullptr,&a.texture),"L4 atlas");
    Check(d->CreateRenderTargetView(a.texture.Get(),nullptr,&a.clearView),"L4 atlas clear view");
    Check(a.texture.As(&a.key),"L4 atlas key");
    return a;
}
// Caller must hold the exact atlas key and, where required, source key.
// This function performs no key/handle publication, no camera acquisition,
// and no device-loss retry; invalid descriptors refuse before GPU submission.
inline bool WriteHeldAtlas(ID3D11DeviceContext* ctx,const Atlas& a,ID3D11Texture2D* source,
    const uint8_t* camera,size_t cameraBytes,bool standby,int viewportShift){
    if(!ctx||!a.texture||!a.clearView||!a.key)return false;
    ComPtr<ID3D11Device> d;ctx->GetDevice(&d);
    if(!SameDevice(a.texture.Get(),d.Get())||!SameDevice(a.clearView.Get(),d.Get()))return false;
    D3D11_TEXTURE2D_DESC desc{};a.texture->GetDesc(&desc);
    if(!ExactAtlas(desc))return false;
    ComPtr<ID3D11Resource> viewed;a.clearView->GetResource(&viewed);
    if(viewed.Get()!=a.texture.Get())return false;
    if(standby){if(source||camera||cameraBytes)return false;}
    else{
        if(!source||source==a.texture.Get()||!camera||cameraBytes!=CameraBytes||!SameDevice(source,d.Get()))return false;
        source->GetDesc(&desc);if(!ExactDimensions(desc,SceneHeight))return false;
    }
    const float black[4]={0,0,0,0};ctx->ClearRenderTargetView(a.clearView.Get(),black);
    if(!standby){
        viewportShift=vrfusion::ClampViewportShift(viewportShift);
        for(int eye=0;eye<2;++eye){
            const auto r=vrfusion::ExactEyeShift(eye,EyeWidth,viewportShift);
            if(r.width<=0)continue;
            const D3D11_BOX box{static_cast<UINT>(r.sourceX),0,0,static_cast<UINT>(r.sourceX+r.width),SceneHeight,1};
            ctx->CopySubresourceRegion(a.texture.Get(),0,static_cast<UINT>(r.destinationX),0,0,source,0,&box);
        }
        const D3D11_BOX box{0,SceneHeight,0,CameraWidth,AtlasHeight,1};
        ctx->UpdateSubresource(a.texture.Get(),0,&box,camera,CameraWidth*4,0);
    }
    ctx->Flush();
    return SUCCEEDED(d->GetDeviceRemovedReason());
}
inline ComPtr<ID3D11ShaderResourceView> ReadHeldAtlasView(ID3D11Device* d,ID3D11Texture2D* texture){
    if(!SameDevice(texture,d))return {};
    D3D11_TEXTURE2D_DESC desc{};texture->GetDesc(&desc);
    if(!ExactAtlas(desc))return {};
    ComPtr<ID3D11ShaderResourceView> view;
    if(FAILED(d->CreateShaderResourceView(texture,nullptr,&view)))return {};
    return view;
}
} // namespace vrfusion::l4
