#pragma once

// Uses only the consumer device/immediate context and a private output surface
// per shared source slot. Caller owns key acquisition, current epoch, and
// NVENC completion fence. No CPU readback or mutation of shared source pixels.
#include "sdr_contrast_session.h"
#include "sdr_luma_contrast_gpu.h"
#include <d3d11.h>
#include <stdexcept>
#include <wrl/client.h>
#pragma comment(lib,"d3d11.lib")

namespace vrfusion_native::sdr_luma_contrast {
using Microsoft::WRL::ComPtr;
class GpuContrast {
public:
    class Surface {
        friend class GpuContrast;
        ComPtr<ID3D11Texture2D> source_,output_;
        ComPtr<ID3D11ShaderResourceView> sourceView_;
        ComPtr<ID3D11UnorderedAccessView> outputView_;
        const GpuContrast* owner_=nullptr;
    public:
        Surface()=default;
        Surface(const Surface&)=delete;
        Surface& operator=(const Surface&)=delete;
        Surface(Surface&&)=default;
        Surface& operator=(Surface&&)=default;
        ID3D11Texture2D* Output()const noexcept{return output_.Get();}
    };

    GpuContrast(ID3D11Device* device,unsigned percent,Mode mode,uint64_t generation)
        :device_(device),mode_(mode) {
        if(!device||!PreviewAllowed(percent,mode,60,false)||!generation)throw std::invalid_argument("invalid SDR contrast configuration");
        config_.enabled=true;config_.strength=static_cast<float>(percent)/100.0f;config_.generation=generation;
        UINT flags=0;Check(device->CheckFormatSupport(DXGI_FORMAT_R8G8B8A8_UNORM,&flags),"contrast format support");
        if(!(flags&D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW))throw std::runtime_error("contrast typed UAV unavailable");
        ComPtr<ID3DBlob> code;std::string error;
        if(!CompileHlslBytecode(code,error))throw std::runtime_error("contrast shader compile failed: "+error);
        Check(device->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&shader_),"create contrast shader");
        D3D11_BUFFER_DESC cb{};cb.ByteWidth=sizeof(GpuParams);cb.Usage=D3D11_USAGE_DEFAULT;cb.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        Check(device->CreateBuffer(&cb,nullptr,&params_),"create contrast parameters");
    }
    GpuContrast(const GpuContrast&)=delete;
    GpuContrast& operator=(const GpuContrast&)=delete;
    Surface CreateSurface(ID3D11Texture2D* source) {
        if(!SourceMatches(source))throw std::runtime_error("contrast source descriptor mismatch");
        Surface s;s.source_=source;s.owner_=this;
        D3D11_TEXTURE2D_DESC out{};out.Width=kPreviewWidth;out.Height=kPreviewHeight;
        out.MipLevels=1;out.ArraySize=1;out.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
        out.SampleDesc.Count=1;out.Usage=D3D11_USAGE_DEFAULT;
        out.BindFlags=D3D11_BIND_UNORDERED_ACCESS|D3D11_BIND_SHADER_RESOURCE;
        Check(device_->CreateTexture2D(&out,nullptr,&s.output_),"create contrast private texture");
        Check(device_->CreateShaderResourceView(source,nullptr,&s.sourceView_),"create contrast source SRV");
        Check(device_->CreateUnorderedAccessView(s.output_.Get(),nullptr,&s.outputView_),"create contrast private UAV");
        return s;
    }
    bool Dispatch(ID3D11DeviceContext* ctx,Surface& s,const FrameEvidence& e) noexcept {
        if(!ctx||ctx->GetType()!=D3D11_DEVICE_CONTEXT_IMMEDIATE||
           !CurrentFrame(config_.generation,e,Stage::Dispatch)||s.owner_!=this||
           !SourceMatches(s.source_.Get())||!s.output_||!s.sourceView_||!s.outputView_||
           s.source_.Get()==s.output_.Get())return false;
        ComPtr<ID3D11Device> actual;ctx->GetDevice(&actual);if(actual.Get()!=device_.Get())return false;
        GpuParams params{};const auto reason=PackGpuParams(config_,MakeMeta(mode_,e),params);
        if(reason==RejectReason::BlackStandby){
            // Exact copy, no contrast math on standby frames. Same dimensions,
            // format, mip/sample layout and device were established above.
            ctx->CopyResource(s.output_.Get(),s.source_.Get());return true;
        }
        if(reason!=RejectReason::None||params.enabled!=1)return false;
        ctx->UpdateSubresource(params_.Get(),0,nullptr,&params,0,0);
        auto* srv=s.sourceView_.Get();auto* uav=s.outputView_.Get();auto* cb=params_.Get();
        ctx->CSSetShader(shader_.Get(),nullptr,0);ctx->CSSetShaderResources(0,1,&srv);
        ctx->CSSetUnorderedAccessViews(0,1,&uav,nullptr);ctx->CSSetConstantBuffers(0,1,&cb);
        ctx->Dispatch((kPreviewWidth+15)/16,(kPreviewHeight+15)/16,1);
        srv=nullptr;uav=nullptr;cb=nullptr;
        ctx->CSSetShaderResources(0,1,&srv);ctx->CSSetUnorderedAccessViews(0,1,&uav,nullptr);
        ctx->CSSetConstantBuffers(0,1,&cb);ctx->CSSetShader(nullptr,nullptr,0);
        return true;
    }
    bool Current(const FrameEvidence& e,Stage stage)const noexcept {
        return CurrentFrame(config_.generation,e,stage);
    }
private:
    bool SourceMatches(ID3D11Texture2D* texture)const noexcept {
        if(!texture)return false;
        ComPtr<ID3D11Device> actual;texture->GetDevice(&actual);if(actual.Get()!=device_.Get())return false;
        D3D11_TEXTURE2D_DESC d{};texture->GetDesc(&d);
        return d.Width==kPreviewWidth&&d.Height==kPreviewHeight&&d.Format==DXGI_FORMAT_R8G8B8A8_UNORM&&
            d.ArraySize==1&&d.MipLevels==1&&d.SampleDesc.Count==1&&d.SampleDesc.Quality==0&&
            d.Usage==D3D11_USAGE_DEFAULT&&d.CPUAccessFlags==0&&(d.BindFlags&D3D11_BIND_SHADER_RESOURCE)!=0;
    }
    static void Check(HRESULT hr,const char* context){if(FAILED(hr))throw std::runtime_error(context);}
    ComPtr<ID3D11Device> device_;
    const Mode mode_;
    Config config_{};
    ComPtr<ID3D11ComputeShader> shader_;
    ComPtr<ID3D11Buffer> params_;
};
} // namespace vrfusion_native::sdr_luma_contrast
