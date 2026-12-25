#ifdef _WIN32
#include "../driver_vrfusion/src/audio_endpoints_win.h"
#include <cassert>
#include <cstdio>

using namespace vrfusion;
int main(){
    audio_detail::ComApartment com;
    if(!com.Usable())return 2;
    Microsoft::WRL::ComPtr<IMMDeviceEnumerator> enumerator;
    if(FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&enumerator))))return 2;
    for(auto flow:{eRender,eCapture}) {
        Microsoft::WRL::ComPtr<IMMDeviceCollection> devices;
        if(FAILED(enumerator->EnumAudioEndpoints(flow,DEVICE_STATE_ACTIVE,&devices)))return 2;
        UINT size=0,instanceAvailable=0,exactDevnodeAvailable=0,parentAvailable=0;
        if(FAILED(devices->GetCount(&size)))return 2;
        // Verify read-only property availability on this machine; never print
        // IDs or names and never activate any audio client or endpoint stream.
        for(UINT n=0;n<size;++n) {
            Microsoft::WRL::ComPtr<IMMDevice> device;Microsoft::WRL::ComPtr<IPropertyStore> store;
            if(SUCCEEDED(devices->Item(n,&device))&&SUCCEEDED(device->OpenPropertyStore(STGM_READ,&store))) {
                audio_detail::PropValue p;
                if(SUCCEEDED(store->GetValue(PKEY_Device_InstanceId,&p.value))&&p.value.vt==VT_LPWSTR&&p.value.pwszVal&&*p.value.pwszVal)
                    ++instanceAvailable;
                audio_detail::ComString id;DEVINST node=0,parent=0;
                if(SUCCEEDED(device->GetId(&id.value))&&audio_detail::EndpointDevnodeByWholeId(id.value,node)) {
                    ++exactDevnodeAvailable;
                    if(CM_Get_Parent(&parent,node,0)==CR_SUCCESS)++parentAvailable;
                }
            }
        }
        std::printf("active %s endpoints=%u PnP instance=%u exact devnode=%u parent=%u\n",flow==eRender?"render":"capture",size,instanceAvailable,exactDevnodeAvailable,parentAvailable);
    }
    const auto pair=DiscoverDedicatedAudioEndpoints();
    std::printf("verified dedicated pair available=%d\n",pair.Valid()?1:0);
    assert(AudioEndpointUtf8(L"opaque-endpoint")=="opaque-endpoint");
    assert(AudioEndpointUtf8(L"").empty());
    std::puts("metadata-only endpoint check complete; no audio streams opened");
}
#endif
