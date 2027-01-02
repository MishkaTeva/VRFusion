#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <setupapi.h>
#include <cfgmgr32.h>
#include <oleauto.h>
#include <NuiApi.h>
#include "kinect_metadata_match.h"
#include "kinect_setup_report.h"
#include "kinect_audio_metadata_match.h"
#include <initguid.h>
#include "../../driver_vrfusion/src/audio_endpoints_win.h"
#include <devpkey.h>
#include <cstring>
#include <cstdio>
#include <cwchar>
#pragma comment(lib,"setupapi.lib")
#pragma comment(lib,"cfgmgr32.lib")
#pragma comment(lib,"oleaut32.lib")
#pragma comment(lib,"Kinect10.lib")
#pragma comment(lib,"ole32.lib")

using namespace vrfusion::kinect_metadata;
struct InfoSet {
    HDEVINFO h=INVALID_HANDLE_VALUE;
    explicit InfoSet(HDEVINFO value):h(value){}
    ~InfoSet(){if(h!=INVALID_HANDLE_VALUE)SetupDiDestroyDeviceInfoList(h);}
    InfoSet(const InfoSet&)=delete;InfoSet& operator=(const InfoSet&)=delete;
};
static bool Eq(const std::wstring& a,const wchar_t* b){return _wcsicmp(a.c_str(),b)==0;}
static bool CopyConnectionId(INuiSensor* sensor,wchar_t* out){
    __try{
        const BSTR id=sensor->NuiDeviceConnectionId();const UINT n=id?SysStringLen(id):0;
        if(!n||n>MaxId)return false;
        for(UINT i=0;i<n;++i){if(!id[i])return false;out[i]=id[i];}
        out[n]=0;return true;
    }__except(EXCEPTION_EXECUTE_HANDLER){return false;}
}
static std::optional<std::wstring> InstanceId(DEVINST node){
    ULONG len=0;if(!node||CM_Get_Device_ID_Size(&len,node,0)!=CR_SUCCESS||!len||len>MaxId)return {};
    wchar_t text[MaxId+1]{};
    if(CM_Get_Device_IDW(node,text,static_cast<ULONG>(len+1),0)!=CR_SUCCESS)return {};
    std::wstring result(text);
    return result.size()==len&&ValidId(result)?std::optional<std::wstring>(std::move(result)):std::nullopt;
}
static std::optional<std::wstring> PropertySz(DEVINST node,ULONG property){
    wchar_t text[256]{};ULONG bytes=sizeof(text),type=0;
    if(CM_Get_DevNode_Registry_PropertyW(node,property,&type,text,&bytes,0)!=CR_SUCCESS||
        type!=REG_SZ||bytes<sizeof(wchar_t)||bytes>sizeof(text)||bytes%sizeof(wchar_t))return {};
    const auto count=bytes/sizeof(wchar_t);if(text[count-1]!=L'\0')return {};
    std::wstring result(text,count-1);if(result.empty()||result.find(L'\0')!=std::wstring::npos)return {};
    return result;
}
static std::optional<Role> UsbRole(DEVINST node){
    const auto cls=PropertySz(node,CM_DRP_CLASSGUID),service=PropertySz(node,CM_DRP_SERVICE);
    if(!cls||!service||!Eq(*cls,L"{36FC9E60-C465-11CF-8056-444553540000}"))return {};
    if(Eq(*service,L"USBHUB")||Eq(*service,L"USBHUB3"))return Role::Hub;
    if(Eq(*service,L"USBXHCI")||Eq(*service,L"USBEHCI")||Eq(*service,L"USBOHCI")||Eq(*service,L"USBUHCI"))return Role::Controller;
    return {};
}
static std::vector<Node> Branch(DEVINST endpoint){
    DEVINST current=endpoint;std::vector<Node> result;
    for(size_t i=1;i<MaxNodes;++i){
        DEVINST parent=0;if(CM_Get_Parent(&parent,current,0)!=CR_SUCCESS)return {};
        auto role=UsbRole(parent);if(!role)return {};
        result.push_back({parent,*role});
        if(*role==Role::Controller)return ValidBranch(endpoint,result)?result:std::vector<Node>{};
        current=parent;
    }
    return {};
}
static std::optional<bool> UsbFunction(HDEVINFO set,SP_DEVINFO_DATA& dev,const wchar_t* first,const wchar_t* second){
    wchar_t ids[4096]{};DWORD bytes=0,type=0;
    if(!SetupDiGetDeviceRegistryPropertyW(set,&dev,SPDRP_HARDWAREID,&type,reinterpret_cast<PBYTE>(ids),sizeof(ids),&bytes)){
        if(GetLastError()==ERROR_INVALID_DATA)return false;
        return {};
    }
    if(type!=REG_MULTI_SZ||bytes<2*sizeof(wchar_t)||bytes>sizeof(ids)||bytes%sizeof(wchar_t))return {};
    const size_t count=bytes/sizeof(wchar_t);
    if(ids[count-1]||ids[count-2])return {};
    size_t pos=0;bool camera=false;
    while(pos+1<count&&ids[pos]){
        size_t end=pos;while(end<count&&ids[end])++end;
        if(end>=count)return {};
        const std::wstring id(ids+pos,end-pos);
        if(Eq(id,first)||Eq(id,second))camera=true;
        pos=end+1;
    }
    for(;pos<count;++pos)if(ids[pos])return {};
    return camera;
}
static bool Pnp(Snapshot& s){
    InfoSet set(SetupDiGetClassDevsW(nullptr,nullptr,nullptr,DIGCF_ALLCLASSES|DIGCF_PRESENT));
    if(set.h==INVALID_HANDLE_VALUE)return false;
    for(DWORD i=0;i<1024;++i){
        SP_DEVINFO_DATA dev{};dev.cbSize=sizeof(dev);
        if(!SetupDiEnumDeviceInfo(set.h,i,&dev)){
            if(GetLastError()!=ERROR_NO_MORE_ITEMS)return false;
            std::sort(s.pnp.begin(),s.pnp.end(),[](const Camera& a,const Camera& b){return a.id<b.id;});
            return true;
        }
        const auto camera=UsbFunction(set.h,dev,L"USB\\VID_045E&PID_02AE",L"USB\\VID_045E&PID_02BF");
        if(!camera)return false;
        if(!*camera)continue;
        if(s.pnp.size()>=MaxSensors)return false;
        auto id=InstanceId(dev.DevInst);if(!id)return false;
        Camera c{};c.alias=dev.DevInst;c.id=std::move(*id);
        ULONG status=0,problem=0;
        c.statusKnown=CM_Get_DevNode_Status(&status,&problem,dev.DevInst,0)==CR_SUCCESS;
        if(c.statusKnown){c.started=(status&DN_STARTED)!=0;c.hasProblem=(status&DN_HAS_PROBLEM)!=0;c.problem=problem;}
        c.branch=Branch(dev.DevInst);s.pnp.push_back(std::move(c));
    }
    return false;
}
struct ExactMatch {uint32_t camera=0;MatchKind kind=MatchKind::None;uint32_t hub=0;};
static ExactMatch ExactCamera(const std::wstring& connection,const std::vector<Camera>& cameras){
    // Open only the setup metadata interface record, never CreateFile/device I/O.
    InfoSet set(SetupDiCreateDeviceInfoList(nullptr,nullptr));
    DEVINST endpoint=0;
    if(set.h!=INVALID_HANDLE_VALUE){
        SP_DEVICE_INTERFACE_DATA iface{};iface.cbSize=sizeof(iface);
        if(SetupDiOpenDeviceInterfaceW(set.h,connection.c_str(),0,&iface)){
            DWORD bytes=0;SetupDiGetDeviceInterfaceDetailW(set.h,&iface,nullptr,0,&bytes,nullptr);
            if(GetLastError()==ERROR_INSUFFICIENT_BUFFER&&bytes>=sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W)&&bytes<=32768){
                std::vector<unsigned char> data(bytes);
                auto detail=reinterpret_cast<SP_DEVICE_INTERFACE_DETAIL_DATA_W*>(data.data());detail->cbSize=sizeof(*detail);
                SP_DEVINFO_DATA dev{};dev.cbSize=sizeof(dev);
                if(SetupDiGetDeviceInterfaceDetailW(set.h,&iface,detail,bytes,nullptr,&dev))endpoint=dev.DevInst;
            }
        }
    }
    // Some SDK editions report the literal PnP instance ID rather than an
    // interface path. Only an exact full-instance match can qualify; never
    // extract a VID/PID substring or infer from slot index.
    uint32_t result=0;
    for(const auto& c:cameras){
        if((endpoint&&c.alias==endpoint)||(!endpoint&&Eq(c.id,connection.c_str()))){
            if(result)return {};result=c.alias;
        }
    }
    if(result)return {result,MatchKind::DirectCamera,0};
    // Kinect v1 may report its internal USB hub instance rather than the
    // camera function. Reverse-verify the exact SDK literal with CM and
    // require that hub to be the independently verified *nearest* camera
    // hub, with exactly one camera child branch. Never match an arbitrary
    // upstream controller/hub or infer a sensor from VID/PID/name/slot.
    auto literal=connection;DEVINST hub=0;
    if(CM_Locate_DevNodeW(&hub,literal.data(),CM_LOCATE_DEVNODE_NORMAL)!=CR_SUCCESS)return {};
    const auto reverse=InstanceId(hub);const auto role=UsbRole(hub);
    if(!reverse||!Eq(*reverse,connection.c_str())||!role||*role!=Role::Hub)return {};
    // An untraced camera could also belong to this hub. Uniqueness is
    // unproven unless every present camera branch was resolved.
    if(std::any_of(cameras.begin(),cameras.end(),[](const Camera& c){return !ValidBranch(c.alias,c.branch);}))return {};
    for(const auto& camera:cameras){
        if(!ValidBranch(camera.alias,camera.branch)||camera.branch.front().alias!=hub)continue;
        if(result)return {};result=camera.alias;
    }
    return result?ExactMatch{result,MatchKind::ExactNearestHub,hub}:ExactMatch{};
}
static bool Sdk(Snapshot& s){
    int count=0;if(FAILED(NuiGetSensorCount(&count))||count<0||count>static_cast<int>(MaxSensors))return false;
    for(int i=0;i<count;++i){
        INuiSensor* sensor=nullptr;const auto hr=NuiCreateSensorByIndex(i,&sensor);
        if(FAILED(hr)||!sensor){if(sensor)sensor->Release();return false;}
        wchar_t id[MaxId+1]{};const bool valid=CopyConnectionId(sensor,id);
        const bool ready=valid&&sensor->NuiStatus()==S_OK;sensor->Release();
        if(!valid)return false;
        Sensor entry{id,ready,0};const auto match=ExactCamera(entry.id,s.pnp);
        entry.cameraAlias=match.camera;entry.match=match.kind;entry.sdkHub=match.hub;s.sdk.push_back(std::move(entry));
    }
    int finalCount=0;return SUCCEEDED(NuiGetSensorCount(&finalCount))&&finalCount==count;
}
static Snapshot Observe(){
    Snapshot s;
    if(!Pnp(s)||!Sdk(s))return {};
    s.complete=true;return s;
}
// C4: exact physical audio root and active capture endpoint metadata. No stream
// activation, waveform/format query, endpoint change or capture is performed.
namespace audio=vrfusion::kinect_audio_metadata;
static std::optional<std::wstring> ContainerText(const GUID& id){
    if(IsEqualGUID(id,GUID_NULL))return {};
    wchar_t text[40]{};if(StringFromGUID2(id,text,static_cast<int>(sizeof(text)/sizeof(text[0])))!=39)return {};
    return std::wstring(text);
}
static std::optional<std::wstring> Container(DEVINST node){
    GUID id{}; DEVPROPTYPE type=0; ULONG bytes=sizeof(id);
    if(CM_Get_DevNode_PropertyW(node,&DEVPKEY_Device_ContainerId,&type,reinterpret_cast<PBYTE>(&id),&bytes,0)!=CR_SUCCESS||
       type!=DEVPROP_TYPE_GUID||bytes!=sizeof(id))return {};
    return ContainerText(id);
}
// Microsoft Core Audio Device Properties: PKEY_Device_ContainerId is the
// container of the PnP device implementing the endpoint. The SWD facade's
// own DEVPKEY_Device_ContainerId need not identify the implementing device.
static std::optional<std::wstring> ImplementingContainer(IMMDevice* device){
    Microsoft::WRL::ComPtr<IPropertyStore> store;vrfusion::audio_detail::PropValue property;
    if(!device||FAILED(device->OpenPropertyStore(STGM_READ,&store))||!store||
       FAILED(store->GetValue(PKEY_Device_ContainerId,&property.value))||property.value.vt!=VT_CLSID||!property.value.puuid)return {};
    return ContainerText(*property.value.puuid);
}
static bool AudioRoots(audio::AudioSnapshot& out){
    InfoSet set(SetupDiGetClassDevsW(nullptr,nullptr,nullptr,DIGCF_ALLCLASSES|DIGCF_PRESENT));
    if(set.h==INVALID_HANDLE_VALUE)return false;
    for(DWORD i=0;i<1024;++i){
        SP_DEVINFO_DATA dev{};dev.cbSize=sizeof(dev);
        if(!SetupDiEnumDeviceInfo(set.h,i,&dev)){
            if(GetLastError()!=ERROR_NO_MORE_ITEMS)return false;
            std::sort(out.roots.begin(),out.roots.end(),[](const auto& a,const auto& b){return a.id<b.id;});return true;
        }
        // Exact full base hardware IDs, not composite MI child or friendly name.
        const auto audioRoot=UsbFunction(set.h,dev,L"USB\\VID_045E&PID_02AD",L"USB\\VID_045E&PID_02BB");
        if(!audioRoot)return false;
        if(!*audioRoot)continue;
        if(out.roots.size()>=MaxSensors)return false;
        const auto id=InstanceId(dev.DevInst),container=Container(dev.DevInst);const auto branch=Branch(dev.DevInst);
        if(!id||!container||!ValidBranch(dev.DevInst,branch))return false;
        ULONG status=0,problem=0;const bool known=CM_Get_DevNode_Status(&status,&problem,dev.DevInst,0)==CR_SUCCESS;
        if(!known)return false;
        out.roots.push_back({dev.DevInst,branch.front().alias,*id,*container,(status&DN_STARTED)!=0&&(status&DN_HAS_PROBLEM)==0&&problem==0});
    }
    return false;
}
static std::optional<uint32_t> CaptureRoot(DEVINST endpoint,const std::vector<audio::AudioRoot>& roots){
    std::vector<DEVINST> seen;uint32_t found=0;DEVINST node=endpoint;
    for(size_t i=0;i<MaxNodes;++i){
        if(!node||std::find(seen.begin(),seen.end(),node)!=seen.end())return {};
        seen.push_back(node);
        for(const auto& r:roots)if(r.node==node){if(found)return {};found=r.node;}
        DEVINST parent=0;const auto result=CM_Get_Parent(&parent,node,0);
        if(result==CR_NO_SUCH_DEVNODE)return found;
        if(result!=CR_SUCCESS||parent==node)return {};
        node=parent;
    }
    return {};
}
// Optional documented implementing PnP instance property, independently
// reverse-verified. A property which is present but not exactly resolvable
// fails closed; absence alone is not a contradiction.
static bool PropertyRoot(IMMDevice* device,const std::vector<audio::AudioRoot>& roots,std::optional<uint32_t>& out){
    Microsoft::WRL::ComPtr<IPropertyStore> store;vrfusion::audio_detail::PropValue property;
    if(!device||FAILED(device->OpenPropertyStore(STGM_READ,&store))||!store)return false;
    if(FAILED(store->GetValue(PKEY_Device_InstanceId,&property.value)))return false;
    if(property.value.vt==VT_EMPTY)return true;
    if(property.value.vt!=VT_LPWSTR||!property.value.pwszVal||!ValidId(property.value.pwszVal))return false;
    std::wstring id(property.value.pwszVal);DEVINST node=0;
    if(CM_Locate_DevNodeW(&node,id.data(),CM_LOCATE_DEVNODE_NORMAL)!=CR_SUCCESS)return false;
    const auto exact=InstanceId(node);if(!exact||!Eq(*exact,id.c_str()))return false;
    out=CaptureRoot(node,roots);return out.has_value();
}
static std::optional<vrfusion::audio_format_metadata::Format> DeclaredFormat(IMMDevice* device){
    Microsoft::WRL::ComPtr<IPropertyStore> store;vrfusion::audio_detail::PropValue property;
    if(!device||FAILED(device->OpenPropertyStore(STGM_READ,&store))||!store||
       FAILED(store->GetValue(PKEY_AudioEngine_DeviceFormat,&property.value))||property.value.vt!=VT_BLOB)return {};
    return vrfusion::audio_format_metadata::Parse(property.value.blob.pBlobData,property.value.blob.cbSize);
}
static bool ActiveCapture(audio::AudioSnapshot& out){
    using Microsoft::WRL::ComPtr;
    ComPtr<IMMDeviceEnumerator> enumerator;ComPtr<IMMDeviceCollection> collection;
    if(FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&enumerator)))||!enumerator||
       FAILED(enumerator->EnumAudioEndpoints(eCapture,DEVICE_STATE_ACTIVE,&collection))||!collection)return false;
    UINT count=0;if(FAILED(collection->GetCount(&count))||count>audio::MaxCaptureEndpoints)return false;
    for(UINT i=0;i<count;++i){
        ComPtr<IMMDevice> device;ComPtr<IMMEndpoint> endpoint;DWORD state=0;EDataFlow flow=eAll;
        if(FAILED(collection->Item(i,&device))||!device||FAILED(device->GetState(&state))||state!=DEVICE_STATE_ACTIVE||
           FAILED(device.As(&endpoint))||!endpoint||FAILED(endpoint->GetDataFlow(&flow))||flow!=eCapture)return false;
        vrfusion::audio_detail::ComString id;DEVINST node=0;
        if(FAILED(device->GetId(&id.value))||!id.value||!ValidId(id.value)||
           !vrfusion::audio_detail::EndpointDevnodeByWholeId(id.value,node))return false;
        const auto root=CaptureRoot(node,out.roots);if(!root)return false;
        const auto container=ImplementingContainer(device.Get());
        std::optional<uint32_t> propertyRoot;if(!PropertyRoot(device.Get(),out.roots,propertyRoot))return false;
        if(FAILED(device->GetState(&state))||state!=DEVICE_STATE_ACTIVE)return false;
        out.capture.push_back({id.value,container.value_or(L""),*root,propertyRoot,*root?DeclaredFormat(device.Get()):std::nullopt});
    }
    std::sort(out.capture.begin(),out.capture.end(),[](const auto& a,const auto& b){return a.id<b.id;});
    return true;
}
static audio::AudioSnapshot ObserveAudio(const Snapshot& s){
    audio::AudioSnapshot out;if(!Valid(s))return {};
    for(const auto& c:s.pnp){const auto container=Container(c.alias);if(!container)return {};out.cameras.push_back({c.alias,*container});}
    if(!AudioRoots(out)||!ActiveCapture(out))return {};
    out.complete=true;return out;
}
static const char* AssociationLabel(audio::Association a){
    switch(a){case audio::Association::Matched:return "MATCHED";case audio::Association::Unavailable:return "UNAVAILABLE";case audio::Association::Ambiguous:return "AMBIGUOUS";case audio::Association::TopologyOnly:return "TOPOLOGY_ONLY";default:return "UNKNOWN";}
}
static const char* ReasonLabel(audio::Reason r){
    switch(r){case audio::Reason::None:return "NONE";case audio::Reason::CameraNotReady:return "CAMERA_NOT_READY";
    case audio::Reason::CameraBranchUnknown:return "CAMERA_BRANCH_UNKNOWN";case audio::Reason::SharedCameraHub:return "SHARED_CAMERA_HUB";
    case audio::Reason::AudioRootMissing:return "AUDIO_ROOT_MISSING";case audio::Reason::AudioRootAmbiguous:return "AUDIO_ROOT_AMBIGUOUS";
    case audio::Reason::RootContainerMismatch:return "ROOT_CONTAINER_MISMATCH";case audio::Reason::RootNotStarted:return "ROOT_NOT_STARTED";
    case audio::Reason::CaptureMissing:return "CAPTURE_MISSING";case audio::Reason::CaptureAmbiguous:return "CAPTURE_AMBIGUOUS";
    case audio::Reason::CaptureContainerMismatch:return "CAPTURE_CONTAINER_MISMATCH";case audio::Reason::CaptureContainerUnknown:return "CAPTURE_CONTAINER_UNKNOWN";case audio::Reason::SharedContainer:return "SHARED_CONTAINER";default:return "UNKNOWN";}
}
int main(int argc,char** argv){
    const bool includeAudio=argc==2&&std::strcmp(argv[1],"--audio")==0;
    const bool includeSetup=argc==2&&std::strcmp(argv[1],"--setup-report")==0;
    if(argc!=1&&!includeAudio&&!includeSetup){std::puts("usage: kinect-metadata [--audio | --setup-report]");return 2;}
    const auto com=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
    if(FAILED(com))return 2;
    const auto a=Observe();const auto aa=includeAudio?ObserveAudio(a):audio::AudioSnapshot{};
    Sleep(100);const auto b=Observe();const auto ab=includeAudio?ObserveAudio(b):audio::AudioSnapshot{};
    const auto reports=Compare(a,b);const auto audioReports=includeAudio?audio::CompareAudio(a,aa,b,ab):std::nullopt;CoUninitialize();
    if(!reports){std::puts("KINECT_METADATA_V1 UNKNOWN");if(includeSetup)std::puts("KINECT_SETUP_V1 UNKNOWN");return 2;}
    size_t ready=0;
    std::printf("KINECT_METADATA_V1 SDK_COUNT=%zu PNP_CAMERAS=%zu STABLE=1\n",a.sdk.size(),a.pnp.size());
    for(const auto& r:*reports){
        ready+=MetadataReady(r)?1u:0u;
        std::printf("SDK_INDEX=%zu UI_ALIAS=%zu SDK_READY=%u EXACT_CAMERA=%u STATUS_KNOWN=%u STARTED=%u PROBLEM=%u PROBLEM_CODE=%u USB_BRANCH=%u METADATA_READY=%u MATCH_KIND=%u\n",
            r.sdkIndex,r.uiAlias,unsigned(r.sdkReady),unsigned(r.exactCamera),unsigned(r.statusKnown),unsigned(r.started),
            unsigned(r.problem),r.problemCode,unsigned(r.branchKnown),unsigned(MetadataReady(r)),unsigned(r.match));
    }
    std::printf("KINECT_METADATA_READY_COUNT=%zu PHYSICAL_HEALTH=UNKNOWN\n",ready);
    if(includeSetup){
        const auto setup=vrfusion::kinect_setup_report::Format(a,b);
        if(!setup){std::puts("KINECT_SETUP_V1 UNKNOWN");return 2;}
        std::fputs(setup->c_str(),stdout);
    }
    if(includeAudio){
        if(!audioReports){std::puts("KINECT_AUDIO_METADATA_V1 UNKNOWN");return 2;}
        const auto propertyCount=static_cast<size_t>(std::count_if(aa.capture.begin(),aa.capture.end(),[](const auto& e){return e.propertyRoot.has_value();}));
        std::printf("KINECT_AUDIO_METADATA_V1 USB_ROOTS=%zu ACTIVE_CAPTURE=%zu INSTANCE_PROPERTY=%zu STABLE=1\n",aa.roots.size(),aa.capture.size(),propertyCount);
        for(const auto& r:*audioReports){
            std::printf("SDK_INDEX=%zu UI_ALIAS=%zu CAPTURE_ASSOCIATION=%s REASON=%s",r.sdkIndex,r.uiAlias,AssociationLabel(r.association),ReasonLabel(r.reason));
            if(r.format)std::printf(" DECLARED_SHARED_RATE=%u DECLARED_SHARED_CHANNELS=%u DECLARED_CONTAINER_BITS=%u DECLARED_VALID_BITS=%u DECLARED_ENCODING=%s",
                r.format->rate,unsigned(r.format->channels),unsigned(r.format->bits),unsigned(r.format->validBits),
                r.format->encoding==vrfusion::audio_format_metadata::Encoding::Pcm?"PCM":"FLOAT");
            else std::printf(" DECLARED_SHARED_FORMAT=UNKNOWN");
            std::puts("");
        }
        std::puts("MIC_CAPTURE=NOT_ATTEMPTED BEAM=UNKNOWN AEC=UNKNOWN PHYSICAL_HEALTH=UNKNOWN");
    }
    return 0;
}
