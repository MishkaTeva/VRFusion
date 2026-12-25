#pragma once
#include "audio_endpoint_policy.h"
#include <windows.h>
#include <cfgmgr32.h>
#include <cfg.h>
#include <mmdeviceapi.h>
#include <functiondiscoverykeys_devpkey.h>
#include <wrl/client.h>
#include <cwchar>
#include <utility>
#pragma comment(lib,"ole32.lib")
#pragma comment(lib,"uuid.lib")
#pragma comment(lib,"cfgmgr32.lib")

namespace vrfusion {
namespace audio_detail {

struct ComApartment {
    const HRESULT result=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
    ~ComApartment(){if(SUCCEEDED(result))CoUninitialize();}
    bool Usable() const {return SUCCEEDED(result)||result==RPC_E_CHANGED_MODE;}
};
struct PropValue {
    PROPVARIANT value{};
    ~PropValue(){PropVariantClear(&value);}
};
struct ComString {
    LPWSTR value=nullptr;
    ~ComString(){CoTaskMemFree(value);}
};

inline bool HasDedicatedHardwareId(DEVINST node) {
    ULONG type=0,bytes=0;
    const auto sizeResult=CM_Get_DevNode_Registry_PropertyW(node,CM_DRP_HARDWAREID,&type,nullptr,&bytes,0);
    if(sizeResult!=CR_BUFFER_SMALL||bytes<2*sizeof(wchar_t)||bytes>32768||bytes%sizeof(wchar_t))return false;
    std::vector<wchar_t> ids(bytes/sizeof(wchar_t));
    if(CM_Get_DevNode_Registry_PropertyW(node,CM_DRP_HARDWAREID,&type,ids.data(),&bytes,0)!=CR_SUCCESS||
        type!=REG_MULTI_SZ||bytes/sizeof(wchar_t)>ids.size()||bytes%sizeof(wchar_t))return false;
    const auto count=bytes/sizeof(wchar_t);
    bool match=false,terminated=false;
    for(std::size_t p=0;p<count;) {
        std::size_t end=p;
        while(end<count&&ids[end]!=L'\0')++end;
        if(end==count)return false;
        if(end==p){terminated=true;break;}
        if(IsVirtualAudioHardwareId(std::wstring_view(ids.data()+p,end-p)))match=true;
        p=end+1;
    }
    return terminated&&match;
}

inline std::wstring FindDedicatedAdapterNode(DEVINST node) {
    for(unsigned depth=0;depth<16;++depth) {
        if(HasDedicatedHardwareId(node)) {
            ULONG status=0,problem=0,idLength=0;
            if(CM_Get_DevNode_Status(&status,&problem,node,0)!=CR_SUCCESS || !(status&DN_STARTED) ||
                (status&DN_HAS_PROBLEM)||CM_Get_Device_ID_Size(&idLength,node,0)!=CR_SUCCESS||idLength==0||idLength>=4096)return {};
            std::vector<wchar_t> id(std::size_t(idLength)+1,L'\0');
            if(CM_Get_Device_IDW(node,id.data(),idLength+1,0)!=CR_SUCCESS)return {};
            return std::wstring(id.data());
        }
        DEVINST parent=0;
        if(CM_Get_Parent(&parent,node,0)!=CR_SUCCESS||parent==node)break;
        node=parent;
    }
    return {};
}

inline std::wstring FindDedicatedAdapter(const wchar_t* endpointInstance) {
    if(!endpointInstance||!*endpointInstance)return {};
    DEVINST node=0;
    // CM_Locate_DevNodeW takes a legacy non-const input pointer. Give it a
    // private mutable copy rather than assuming it cannot alter the property.
    std::wstring instance(endpointInstance);
    if(CM_Locate_DevNodeW(&node,instance.data(),CM_LOCATE_DEVNODE_NORMAL)!=CR_SUCCESS)return {};
    return FindDedicatedAdapterNode(node);
}

// Current Windows audio endpoint devnodes are enumerated by SWD\MMDEVAPI
// (also shown in Microsoft's SysVAD debug lab). The MMDevice property store
// may not expose Device_InstanceId. Look up this exact *whole opaque ID*, then
// require PnP to return the same canonical device instance. Do not parse the
// undocumented IMMDevice ID shape, take a GUID suffix, or compare names.
// If the OS changes this association, exact lookup fails closed.
inline bool EndpointDevnodeByWholeId(const wchar_t* endpointId,DEVINST& node) {
    if(!endpointId||!*endpointId||std::wcslen(endpointId)>=4096)return false;
    std::wstring candidate=L"SWD\\MMDEVAPI\\";candidate+=endpointId;
    DEVINST found=0;
    if(CM_Locate_DevNodeW(&found,candidate.data(),CM_LOCATE_DEVNODE_NORMAL)!=CR_SUCCESS)return false;
    ULONG length=0;
    if(CM_Get_Device_ID_Size(&length,found,0)!=CR_SUCCESS||length!=candidate.size())return false;
    std::vector<wchar_t> confirmed(std::size_t(length)+1,L'\0');
    if(CM_Get_Device_IDW(found,confirmed.data(),length+1,0)!=CR_SUCCESS||
        CompareStringOrdinal(candidate.c_str(),-1,confirmed.data(),-1,TRUE)!=CSTR_EQUAL)return false;
    node=found;return true;
}

inline bool Collect(IMMDeviceEnumerator* enumerator,EDataFlow expected,
                    std::vector<AudioEndpointCandidate>& candidates) {
    using Microsoft::WRL::ComPtr;
    ComPtr<IMMDeviceCollection> devices;
    if(FAILED(enumerator->EnumAudioEndpoints(expected,DEVICE_STATE_ACTIVE,&devices))||!devices)return false;
    UINT count=0;if(FAILED(devices->GetCount(&count)))return false;
    for(UINT i=0;i<count;++i) {
        ComPtr<IMMDevice> device;ComPtr<IMMEndpoint> endpoint;ComPtr<IPropertyStore> properties;
        DWORD state=0;EDataFlow flow=eAll;
        if(FAILED(devices->Item(i,&device))||!device||FAILED(device->GetState(&state))||state!=DEVICE_STATE_ACTIVE||
            FAILED(device.As(&endpoint))||!endpoint||FAILED(endpoint->GetDataFlow(&flow))||flow!=expected||
            FAILED(device->OpenPropertyStore(STGM_READ,&properties))||!properties)continue;
        ComString endpointId;
        if(FAILED(device->GetId(&endpointId.value))||!endpointId.value||!*endpointId.value)continue;
        PropValue property;std::wstring adapter;
        if(SUCCEEDED(properties->GetValue(PKEY_Device_InstanceId,&property.value))&&
            property.value.vt==VT_LPWSTR&&property.value.pwszVal)
            adapter=FindDedicatedAdapter(property.value.pwszVal);
        if(adapter.empty()) {
            DEVINST endpointNode=0;
            if(EndpointDevnodeByWholeId(endpointId.value,endpointNode))adapter=FindDedicatedAdapterNode(endpointNode);
        }
        if(adapter.empty())continue;
        if(FAILED(device->GetState(&state))||state!=DEVICE_STATE_ACTIVE)continue;
        candidates.push_back({expected==eRender?AudioEndpointFlow::Playback:AudioEndpointFlow::Recording,
            endpointId.value,std::move(adapter),true,true});
    }
    return true;
}

} // namespace audio_detail

// Metadata only: do not activate any audio client, open a stream, enumerate
// default roles, read friendly names, set system audio defaults or install.
inline AudioEndpointPair DiscoverDedicatedAudioEndpoints() {
    audio_detail::ComApartment com;
    if(!com.Usable())return {};
    Microsoft::WRL::ComPtr<IMMDeviceEnumerator> enumerator;
    if(FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&enumerator)))||!enumerator)return {};
    std::vector<AudioEndpointCandidate> candidates;
    if(!audio_detail::Collect(enumerator.Get(),eRender,candidates)||
        !audio_detail::Collect(enumerator.Get(),eCapture,candidates))return {};
    return SelectDedicatedAudioPair(candidates);
}

inline std::string AudioEndpointUtf8(const std::wstring& endpoint) {
    if(endpoint.empty()||endpoint.size()>16384)return {};
    const int size=static_cast<int>(endpoint.size());
    const int bytes=WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,endpoint.data(),size,nullptr,0,nullptr,nullptr);
    if(bytes<=0||bytes>=32768)return {};
    std::string result(static_cast<std::size_t>(bytes),'\0');
    if(WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,endpoint.data(),size,result.data(),bytes,nullptr,nullptr)!=bytes)return {};
    return result;
}

} // namespace vrfusion
