#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <winsock2.h>
#include <ws2tcpip.h>
#include <mstcpip.h>
#include <windows.h>
#include <timeapi.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <functiondiscoverykeys_devpkey.h>
#include <propvarutil.h>
#include <wrl/client.h>
#include <algorithm>
#include <chrono>
#include <cwctype>
#include <deque>
#include <iostream>
#include <limits>
#include <memory>
#include <string>
#include <vector>
#include "audio_protocol.h"
#include "audio_clock_evidence.h"
using Microsoft::WRL::ComPtr;
using namespace vraudio;
using Clock=std::chrono::steady_clock;
using Ms=std::chrono::milliseconds;

namespace {
void require(HRESULT hr,const char* context){
    if(FAILED(hr))throw std::runtime_error(std::string(context)+" HRESULT="+std::to_string(static_cast<uint32_t>(hr)));
}
struct Com {Com(){require(CoInitializeEx(nullptr,COINIT_MULTITHREADED),"COM init");}~Com(){CoUninitialize();}};
struct Net {Net(){WSADATA w{};if(WSAStartup(MAKEWORD(2,2),&w))throw std::runtime_error("Winsock init failed");}~Net(){WSACleanup();}};
struct Socket{
    SOCKET value=INVALID_SOCKET;
    Socket(){value=socket(AF_INET,SOCK_STREAM,IPPROTO_TCP);if(value==INVALID_SOCKET)throw std::runtime_error("audio socket failed");}
    ~Socket(){if(value!=INVALID_SOCKET){shutdown(value,SD_BOTH);closesocket(value);}}
};
std::string utf8(const std::wstring& s){
    if(s.empty())return {};
    int n=WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,s.data(),static_cast<int>(s.size()),nullptr,0,nullptr,nullptr);
    if(n<=0)throw std::runtime_error("invalid endpoint metadata");
    std::string r(static_cast<size_t>(n),'\0');
    if(WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,s.data(),static_cast<int>(s.size()),r.data(),n,nullptr,nullptr)!=n)throw std::runtime_error("endpoint metadata conversion failed");
    return r;
}
ComPtr<IMMDeviceEnumerator> enumerator(){
    ComPtr<IMMDeviceEnumerator> e;
    require(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&e)),"MMDevice enumeration");
    return e;
}
std::wstring device_name(IMMDevice* d){
    ComPtr<IPropertyStore> p;require(d->OpenPropertyStore(STGM_READ,&p),"endpoint properties");
    PROPVARIANT v;PropVariantInit(&v);
    HRESULT hr=p->GetValue(PKEY_Device_FriendlyName,&v);
    std::wstring name;
    if(SUCCEEDED(hr)&&v.vt==VT_LPWSTR&&v.pwszVal)name=v.pwszVal;
    PropVariantClear(&v);require(hr,"endpoint friendly name");return name;
}
bool excluded(std::wstring name){
    std::transform(name.begin(),name.end(),name.begin(),[](wchar_t c){return static_cast<wchar_t>(std::towlower(c));});
    return name.find(L"voicemeeter")!=std::wstring::npos;
}
ComPtr<IMMDevice> get_render(const std::wstring& id){
    if(id.empty()||id.size()>512)throw std::runtime_error("explicit render endpoint required");
    auto e=enumerator();ComPtr<IMMDevice> d;require(e->GetDevice(id.c_str(),&d),"selected endpoint unavailable");
    DWORD state=0;require(d->GetState(&state),"endpoint state");
    ComPtr<IMMEndpoint> endpoint;require(d.As(&endpoint),"endpoint direction");
    EDataFlow flow=eAll;require(endpoint->GetDataFlow(&flow),"endpoint flow");
    if(state!=DEVICE_STATE_ACTIVE||flow!=eRender||excluded(device_name(d.Get())))throw std::runtime_error("selected render endpoint inactive, incompatible, or excluded");
    return d;
}
int list_endpoints(){
    Com com;auto e=enumerator();ComPtr<IMMDeviceCollection> collection;
    require(e->EnumAudioEndpoints(eRender,DEVICE_STATE_ACTIVE,&collection),"active render endpoints");
    UINT count=0;require(collection->GetCount(&count),"endpoint count");
    size_t emittedBytes=0;
    std::vector<std::string> ids;
    for(UINT i=0;i<count&&i<endpoint_scan_limit&&ids.size()<endpoint_limit;++i){
        try {
            ComPtr<IMMDevice> d;require(collection->Item(i,&d),"endpoint entry");
            if(!d)continue;
            auto name=device_name(d.Get());if(excluded(name))continue;
            sanitize_endpoint_name(name);
            if(!nonblank_endpoint_name(name))continue;
            LPWSTR raw=nullptr;const HRESULT result=d->GetId(&raw);
            const auto free_id=[](wchar_t* p){CoTaskMemFree(p);};
            std::unique_ptr<wchar_t,decltype(free_id)> owned(raw,free_id);
            require(result,"endpoint ID");
            const auto id=raw?utf8(raw):std::string{};
            const auto friendly=utf8(name);
            if(!valid_endpoint_id(id)||friendly.size()>1024||
                std::find(ids.begin(),ids.end(),id)!=ids.end())continue;
            const auto row="VRAUDIO_ENDPOINT\t"+id+"\t"+friendly;
            // Windows stdout translates LF to CRLF. Keep the whole reply within UI's bound.
            if(row.size()+2>endpoint_list_bytes-emittedBytes)continue;
            ids.push_back(id);emittedBytes+=row.size()+2;
            std::cout<<row<<std::endl;
        }catch(const std::runtime_error&){continue;} // one unavailable/malformed endpoint
    }
    return 0;
}
WAVEFORMATEX format(){
    WAVEFORMATEX f{};f.wFormatTag=WAVE_FORMAT_PCM;f.nChannels=2;f.nSamplesPerSec=sample_rate;
    f.wBitsPerSample=16;f.nBlockAlign=4;f.nAvgBytesPerSec=sample_rate*4;return f;
}
class AudioClient{
protected:
    ComPtr<IAudioClient> client_;bool started_=false;
    void init(const std::wstring& id,DWORD flags){
        auto d=get_render(id);require(d->Activate(__uuidof(IAudioClient),CLSCTX_INPROC_SERVER,nullptr,reinterpret_cast<void**>(client_.GetAddressOf())),"WASAPI endpoint activation");
        auto f=format();
        require(client_->Initialize(AUDCLNT_SHAREMODE_SHARED,
            flags|AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM|AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            400000,0,&f,nullptr),"WASAPI shared PCM16 48k stereo initialization");
    }
    void start(){require(client_->Start(),"WASAPI stream start");started_=true;}
public:
    ~AudioClient(){if(started_)client_->Stop();}
};
class Capture:public AudioClient{
    ComPtr<IAudioCaptureClient> capture_;
    bool clock_enabled_;
    clock_evidence::CaptureAggregate clock_;
public:
    explicit Capture(const std::wstring& id,bool clock_enabled):clock_enabled_(clock_enabled){
        init(id,AUDCLNT_STREAMFLAGS_LOOPBACK);
        require(client_->GetService(IID_PPV_ARGS(&capture_)),"WASAPI loopback service");start();
    }
    const clock_evidence::CaptureCounts& clock_counts() const noexcept {return clock_.counts();}
    void pump(Queue& q){
        for(unsigned i=0;i<8;++i){
            UINT32 frames=0;require(capture_->GetNextPacketSize(&frames),"WASAPI capture packet");if(!frames)break;
            BYTE* data=nullptr;DWORD flags=0;UINT64 firstFrame=0,qpc100ns=0;
            const HRESULT status=capture_->GetBuffer(&data,&frames,&flags,
                clock_enabled_?&firstFrame:nullptr,clock_enabled_?&qpc100ns:nullptr);
            require(status,"WASAPI capture buffer");
            const auto queued=Clock::now(); // shared local receipt for all chunks of this buffer
            try{
                if(frames>sample_rate)throw std::runtime_error("unexpectedly large WASAPI packet");
                for(UINT32 at=0;at<frames;){
                    const UINT32 take=std::min<UINT32>(frames-at,max_frames);
                    Bytes out(size_t(take)*4,0);
                    if(!(flags&AUDCLNT_BUFFERFLAGS_SILENT)){
                        if(!data)throw std::runtime_error("null WASAPI capture buffer");
                        std::memcpy(out.data(),data+size_t(at)*4,out.size());
                    }
                    q.push(std::move(out),queued);at+=take;
                }
            }catch(...){capture_->ReleaseBuffer(frames);throw;}
            require(capture_->ReleaseBuffer(frames),"WASAPI capture release");
            // This instance and its explicit endpoint live for one bridge only.
            // Observe the original released packet once, not its queue chunks.
            if(clock_enabled_)clock_.observe({{1,1},status,frames,flags,firstFrame,{qpc100ns},sample_rate});
        }
    }
};
class Render:public AudioClient{
    ComPtr<IAudioRenderClient> render_;UINT32 capacity_=0;
    ComPtr<IAudioClock> endpoint_clock_;
    clock_evidence::RenderAggregate clock_;
public:
    explicit Render(const std::wstring& id,bool clock_enabled){
        init(id,0);require(client_->GetService(IID_PPV_ARGS(&render_)),"WASAPI render service");
        require(client_->GetBufferSize(&capacity_),"WASAPI render buffer size");
        // Optional observation of the existing render client only. Failure
        // to acquire its clock must not prevent ordinary audio rendering.
        if(clock_enabled&&client_->GetService(IID_PPV_ARGS(&endpoint_clock_))!=S_OK)endpoint_clock_.Reset();
        if(!capacity_||capacity_>sample_rate)throw std::runtime_error("unexpected WASAPI render capacity");start();
    }
    void reset_clock() noexcept {clock_.reset();}
    void sample_clock() noexcept {
        UINT64 position=0,qpc100ns=0,frequency=0;
        HRESULT ps=E_NOINTERFACE,fs=E_NOINTERFACE;
        if(endpoint_clock_){fs=endpoint_clock_->GetFrequency(&frequency);ps=endpoint_clock_->GetPosition(&position,&qpc100ns);}
        clock_.observe({{1,1},ps,fs,position,{qpc100ns},frequency});
    }
    const clock_evidence::CaptureCounts& clock_counts() const noexcept{return clock_.counts();}
    template<class CurrentClock>
    bool pump(Queue& q,const CurrentClock& current_clock){
        if(!current_clock()){q.clear();return false;}
        UINT32 padded=0;require(client_->GetCurrentPadding(&padded),"WASAPI render padding");
        if(padded>capacity_)throw std::runtime_error("invalid WASAPI render padding");
        // Keep only ~20 ms scheduled, rather than filling a potentially large endpoint buffer.
        const UINT32 target=std::min<UINT32>(capacity_,960);
        if(padded>=target)return true;
        const UINT32 frames=target-padded;
        return render_current_buffer(q,frames,current_clock,[&](){
            BYTE* out=nullptr;
            require(render_->GetBuffer(frames,&out),"WASAPI render buffer");
            return out;
        },[&](bool silent){
            require(render_->ReleaseBuffer(frames,silent?AUDCLNT_BUFFERFLAGS_SILENT:0),"WASAPI render release");
        });
    }
};
struct Args{
    std::wstring host, playback, mic_render, stop, heartbeat, lease_pipe;unsigned port=6005,seconds=0,parent=0;
    uint64_t parent_time=0;bool mic=false,synthetic=false,synth_playback=false,capture_clock=false,render_clock=false;
};
uint64_t number(const std::wstring& s,uint64_t max){
    if(s.empty())throw std::runtime_error("invalid numeric argument");uint64_t v=0;
    for(wchar_t c:s){if(c<L'0'||c>L'9'||v>(max-static_cast<unsigned>(c-L'0'))/10)throw std::runtime_error("invalid numeric argument");v=v*10+static_cast<unsigned>(c-L'0');}
    if(v>max)throw std::runtime_error("numeric argument out of range");return v;
}
Args parse(int argc,wchar_t** argv){
    Args a;
    for(int i=1;i<argc;++i){
        std::wstring k=argv[i];
        if(k==L"--mic"){a.mic=true;continue;}
        if(k==L"--capture-clock-evidence"){if(a.capture_clock)throw std::runtime_error("duplicate capture clock diagnostic");a.capture_clock=true;continue;}
        if(k==L"--render-clock-evidence"){if(a.render_clock)throw std::runtime_error("duplicate render clock diagnostic");a.render_clock=true;continue;}
        if(k==L"--synthetic-test"){a.synthetic=true;continue;}
        if(k==L"--synthetic-playback"){a.synth_playback=true;continue;}
        if(i+1==argc)throw std::runtime_error("missing audio argument");std::wstring v=argv[++i];
        if(k==L"--host")a.host=v;else if(k==L"--port")a.port=static_cast<unsigned>(number(v,65535));
        else if(k==L"--playback-endpoint")a.playback=v;else if(k==L"--mic-render-endpoint")a.mic_render=v;
        else if(k==L"--lease-pipe"){if(!a.lease_pipe.empty())throw std::runtime_error("duplicate audio lease pipe");a.lease_pipe=v;}
        else if(k==L"--stop-file")a.stop=v;else if(k==L"--heartbeat-event")a.heartbeat=v;else if(k==L"--parent-pid")a.parent=static_cast<unsigned>(number(v,UINT32_MAX));
        else if(k==L"--parent-filetime")a.parent_time=number(v,UINT64_MAX);else if(k==L"--seconds")a.seconds=static_cast<unsigned>(number(v,16));
        else throw std::runtime_error("unknown audio argument");
    }
    if(a.host.empty()||!a.port||a.stop.empty()||(!a.mic&&!a.synth_playback&&a.playback.empty())||(!a.mic&& !a.mic_render.empty())||
        (!a.mic_render.empty()&&_wcsicmp(a.mic_render.c_str(),a.playback.c_str())==0))throw std::runtime_error("invalid audio directions/endpoints");
    if(a.capture_clock&&(a.playback.empty()||a.mic||!a.mic_render.empty()||a.synthetic||a.synth_playback))
        throw std::runtime_error("capture clock diagnostic requires explicit playback only");
    if(a.render_clock&&(!a.mic||a.mic_render.empty()||!a.playback.empty()||a.capture_clock||a.synthetic||a.synth_playback))
        throw std::runtime_error("render clock diagnostic requires explicit mic render only");
    if(a.synthetic){
        if(a.host!=L"127.0.0.1"||!a.seconds||!a.playback.empty()||!a.mic_render.empty())throw std::runtime_error("synthetic mode is bounded loopback-only, never opens audio endpoints");
    }else if(a.synth_playback||a.seconds||a.port!=6005||!a.parent||!a.parent_time||a.heartbeat.empty())throw std::runtime_error("production audio requires parent ownership and port6005");
    if(!a.lease_pipe.empty()){
        const std::wstring prefix=L"VRFusion-AudioLease-";
        if(!a.parent||!a.parent_time||a.lease_pipe.size()!=prefix.size()+32||a.lease_pipe.compare(0,prefix.size(),prefix)!=0||
            !std::all_of(a.lease_pipe.begin()+prefix.size(),a.lease_pipe.end(),[](wchar_t c){return (c>=L'0'&&c<=L'9')||(c>=L'a'&&c<=L'f');}))
            throw std::runtime_error("invalid audio lease pipe");
    }
    if(!a.heartbeat.empty()){
        const std::wstring prefix=L"Local\\VRFusion-Audio-";
        if(a.heartbeat.size()!=prefix.size()+32||a.heartbeat.compare(0,prefix.size(),prefix)!=0)throw std::runtime_error("invalid audio heartbeat event");
        for(size_t i=prefix.size();i<a.heartbeat.size();++i){wchar_t c=a.heartbeat[i];if(!((c>=L'0'&&c<=L'9')||(c>=L'a'&&c<=L'f')))throw std::runtime_error("invalid audio heartbeat event");}
    }
    return a;
}
class Lifetime{
    HANDLE parent_=nullptr,heartbeat_=nullptr;const Args& a_;Clock::time_point start_=Clock::now();mutable Clock::time_point last_beat_=start_;
public:
    explicit Lifetime(const Args& a):a_(a){
        if(a.parent){
            parent_=OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,FALSE,a.parent);
            FILETIME c{},e{},k{},u{};ULARGE_INTEGER value{};
            if(!parent_||!GetProcessTimes(parent_,&c,&e,&k,&u)){if(parent_)CloseHandle(parent_);parent_=nullptr;throw std::runtime_error("audio parent unavailable");}
            value.LowPart=c.dwLowDateTime;value.HighPart=c.dwHighDateTime;
            if(value.QuadPart!=a.parent_time){CloseHandle(parent_);parent_=nullptr;throw std::runtime_error("audio parent identity changed");}
        }
        if(!a.heartbeat.empty()){
            heartbeat_=OpenEventW(SYNCHRONIZE,FALSE,a.heartbeat.c_str());
            if(!heartbeat_){if(parent_)CloseHandle(parent_);parent_=nullptr;throw std::runtime_error("audio owner heartbeat unavailable");}
        }
    }
    ~Lifetime(){if(heartbeat_)CloseHandle(heartbeat_);if(parent_)CloseHandle(parent_);}
    bool stopped()const{
        if(heartbeat_){
            DWORD result=WaitForSingleObject(heartbeat_,0);
            if(result==WAIT_OBJECT_0)last_beat_=Clock::now();
            else if(result!=WAIT_TIMEOUT)return true;
            if(Clock::now()-last_beat_>=Ms(heartbeat_timeout_ms))return true;
        }
        return GetFileAttributesW(a_.stop.c_str())!=INVALID_FILE_ATTRIBUTES ||
            (parent_&&WaitForSingleObject(parent_,0)!=WAIT_TIMEOUT) ||
            (a_.seconds&&Clock::now()-start_>=std::chrono::seconds(a_.seconds));
    }
};
struct TimerResolution{
    bool active=false;
    TimerResolution(){active=(timeBeginPeriod(1)==TIMERR_NOERROR);}
    ~TimerResolution(){if(active)timeEndPeriod(1);}
};
struct TokenScrubber{
    std::string& value;
    explicit TokenScrubber(std::string& s):value(s){}
    ~TokenScrubber(){if(!value.empty())SecureZeroMemory(value.data(),value.size());}
};
// The launcher and synthetic test harness pass the lease through redirected
// stdin. Neither an unclosed pipe nor a partial line may outlive cancellation.
bool read_lease_token(std::string& token,const Lifetime& life,const Args& args){
    struct PipeOwner { HANDLE handle=INVALID_HANDLE_VALUE; ~PipeOwner(){if(handle!=INVALID_HANDLE_VALUE)CloseHandle(handle);} } owned;
    HANDLE input=GetStdHandle(STD_INPUT_HANDLE);
    if(!args.lease_pipe.empty()){
        const std::wstring path=L"\\\\.\\pipe\\"+args.lease_pipe;
        owned.handle=CreateFileW(path.c_str(),FILE_GENERIC_READ|FILE_WRITE_DATA,0,nullptr,OPEN_EXISTING,SECURITY_SQOS_PRESENT|SECURITY_IDENTIFICATION,nullptr);
        ULONG server=0;
        if(owned.handle==INVALID_HANDLE_VALUE||!GetNamedPipeServerProcessId(owned.handle,&server)||server!=args.parent||life.stopped())
            throw std::runtime_error("audio lease pipe server identity mismatch");
        input=owned.handle;
    }
    if(!input||input==INVALID_HANDLE_VALUE||GetFileType(input)!=FILE_TYPE_PIPE)
        throw std::runtime_error("audio lease token requires redirected stdin");
    const auto deadline=Clock::now()+Ms(2000);
    for(size_t i=0;i<34;){
        if(life.stopped())return false;
        if(Clock::now()>=deadline)throw std::runtime_error("audio lease token timeout");
        DWORD available=0;
        if(!PeekNamedPipe(input,nullptr,0,nullptr,&available,nullptr)){
            if(life.stopped())return false;
            throw std::runtime_error("audio lease token missing");
        }
        if(!available){Sleep(10);continue;}
        // This process is the only reader; read no more than is already available.
        char c=0;DWORD got=0;
        if(!ReadFile(input,&c,1,&got,nullptr)||got!=1){
            if(life.stopped())return false;
            throw std::runtime_error("audio lease token missing");
        }
        ++i;
        if(c=='\n'){
            if(!token.empty()&&token.back()=='\r')token.pop_back();
            if(!valid_token(token))throw std::runtime_error("invalid audio lease token");
            if(owned.handle!=INVALID_HANDLE_VALUE){const char ok=1;DWORD written=0;
                if(!WriteFile(input,&ok,1,&written,nullptr)||written!=1)throw std::runtime_error("audio lease pipe acknowledgement failed");}
            return true;
        }
        token.push_back(c);
    }
    throw std::runtime_error("invalid audio lease token");
}
void nonblocking(Socket& s){
    u_long one=1;
    if(ioctlsocket(s.value,FIONBIO,&one))throw std::runtime_error("audio nonblocking failed");
    int yes=1;
    if(setsockopt(s.value,IPPROTO_TCP,TCP_NODELAY,reinterpret_cast<char*>(&yes),sizeof(yes))==SOCKET_ERROR){
        std::cerr<<"VRAUDIO_WARN: TCP_NODELAY failed WSA="<<WSAGetLastError()<<std::endl;
    }
}
bool ready(Socket& s,bool write,int wait_ms=20){
    fd_set fd;FD_ZERO(&fd);FD_SET(s.value,&fd);timeval tv{wait_ms/1000,(wait_ms%1000)*1000};
    int r=select(0,write?nullptr:&fd,write?&fd:nullptr,nullptr,&tv);
    if(r==SOCKET_ERROR)throw std::runtime_error("audio select failed");return r>0;
}
int wait_connect(Socket& s,int wait_ms=20){
    fd_set wfds,efds;FD_ZERO(&wfds);FD_SET(s.value,&wfds);FD_ZERO(&efds);FD_SET(s.value,&efds);
    timeval tv{wait_ms/1000,(wait_ms%1000)*1000};
    int r=select(0,nullptr,&wfds,&efds,&tv);
    if(r==SOCKET_ERROR)throw std::runtime_error("audio select failed");
    if(r==0)return 0;
    // On Windows Winsock, a failed nonblocking connect() signals exceptfds, not writefds.
    if(FD_ISSET(s.value,&efds))return -1;
    return FD_ISSET(s.value,&wfds)?1:0;
}
void connect_phone(Socket& s,const Args& a,const Lifetime& life){
    sockaddr_in peer{};peer.sin_family=AF_INET;peer.sin_port=htons(static_cast<uint16_t>(a.port));
    if(InetPtonW(AF_INET,a.host.c_str(),&peer.sin_addr)!=1)throw std::runtime_error("numeric selected phone IPv4 required");
    nonblocking(s);
    if(peer.sin_addr.s_addr==htonl(INADDR_LOOPBACK)){
        // Windows retries refused loopback SYNs for ~2.05 s by default; shorten only for loopback.
        TCP_INITIAL_RTO_PARAMETERS rto{250,1};
        DWORD bytes=0;
        (void)WSAIoctl(s.value,SIO_TCP_INITIAL_RTO,&rto,sizeof(rto),nullptr,0,&bytes,nullptr,nullptr);
    }
    if(connect(s.value,reinterpret_cast<sockaddr*>(&peer),sizeof(peer))==SOCKET_ERROR){
        int e=WSAGetLastError();if(e!=WSAEWOULDBLOCK&&e!=WSAEINPROGRESS)throw std::runtime_error("audio TCP connect failed");
        auto deadline=Clock::now()+Ms(2500);
        while(Clock::now()<deadline&&!life.stopped()){
            int state=wait_connect(s);
            if(state==0)continue;
            int error=0,len=sizeof(error);
            if(getsockopt(s.value,SOL_SOCKET,SO_ERROR,reinterpret_cast<char*>(&error),&len)||error||state<0)throw std::runtime_error("audio TCP connection rejected");
            return;
        }
        if(!life.stopped())throw std::runtime_error("audio TCP connect timeout");
    }
}
void handshake(Socket& s,const std::string& token,const Lifetime& life){
    std::string request;TokenScrubber request_guard(request);request.reserve(38);
    request.append("VRA1 ");request.append(token);request.push_back('\n');
    size_t at=0;auto end=Clock::now()+Ms(2000);
    while(at<request.size()&&Clock::now()<end&&!life.stopped()){
        if(!ready(s,true))continue;
        int n=send(s.value,request.data()+at,static_cast<int>(request.size()-at),0);
        if(n>0)at+=static_cast<size_t>(n);else if(n==0||WSAGetLastError()!=WSAEWOULDBLOCK)throw std::runtime_error("audio handshake send failed");
    }
    if(!request.empty())SecureZeroMemory(request.data(),request.size());
    if(life.stopped())return;
    if(at!=request.size())throw std::runtime_error("audio handshake send timeout");
    std::string reply;
    while(reply.size()<16&&Clock::now()<end&&!life.stopped()){
        if(!ready(s,false))continue;char c=0;int n=recv(s.value,&c,1,0);
        if(n==1){reply.push_back(c);if(c=='\n')break;}
        else if(n==0||WSAGetLastError()!=WSAEWOULDBLOCK)throw std::runtime_error("phone audio handshake closed");
    }
    if(!life.stopped()&&reply!="VRA1 OK\n")throw std::runtime_error("phone rejected audio tracking lease or audio protocol");
}
Bytes stereo(const Header& h,const uint8_t* p){
    Bytes b(size_t(h.frames)*4);
    if(h.channels==2)std::memcpy(b.data(),p,b.size());
    else for(size_t i=0;i<h.frames;++i){b[4*i]=p[2*i];b[4*i+1]=p[2*i+1];b[4*i+2]=p[2*i];b[4*i+3]=p[2*i+1];}
    return b;
}
int bridge(const Args& a,std::string token,const Lifetime& life){
    TokenScrubber token_guard(token);
    if(life.stopped())return 0;
    TimerResolution timer_res;Net net;Socket s;connect_phone(s,a,life);if(life.stopped())return 0;
    handshake(s,token,life);if(!token.empty())SecureZeroMemory(token.data(),token.size());if(life.stopped())return 0;
    // No endpoint is activated until the selected phone accepted this lease.
    std::unique_ptr<Com> com;std::unique_ptr<Capture> capture;std::unique_ptr<Render> render;
    if(!a.synthetic&&(!a.playback.empty()||!a.mic_render.empty()))com=std::make_unique<Com>();
    if(!a.playback.empty())capture=std::make_unique<Capture>(a.playback,a.capture_clock);
    if(!a.mic_render.empty())render=std::make_unique<Render>(a.mic_render,a.render_clock);
    const uint32_t desired=(!a.playback.empty()||a.synth_playback?1u:0u)|(a.mic?2u:0u);
    std::cout<<"VRAUDIO_CONNECTED desired_playback="<<(desired&1u?1:0)<<" desired_mic="<<(desired&2u?1:0)<<" mic_route="<<(render?"explicit-render":"none")<<std::endl;
    Queue tx,rx;Decoder decoder;Sequence txseq,rxseq;Bytes sending;size_t sent=0;uint16_t sending_frames=0;
    uint64_t tx_frames=0,rx_frames=0;uint32_t actual=0;unsigned mic_channels=0;
    auto now=Clock::now(),last_status=now,last_control=now-Ms(1000),last_report=now,last_clock_report=now,sending_since=now,next_synth=now;
    auto last_render_sample=now,last_render_report=now;
    // Every first-byte admission takes an exact current-owner/status
    // observation, after any prior optional native/report work.
    const auto current_wire_clock=[&]() -> std::optional<Clock::time_point>{
        if(life.stopped())return std::nullopt;
        const auto at=Clock::now();
        if(!status_fresh(last_status,at))throw std::runtime_error("phone audio status timeout");
        return at;
    };
    const auto send_wire=[&](const uint8_t* data,size_t bytes)->size_t{
        const int n=send(s.value,reinterpret_cast<const char*>(data),static_cast<int>(bytes),0);
        if(n>0)return static_cast<size_t>(n);
        if(n==0||WSAGetLastError()!=WSAEWOULDBLOCK)throw std::runtime_error("audio send failed");
        return 0;
    };
    while(!life.stopped()){
        now=Clock::now();
        if(!status_fresh(last_status,now))throw std::runtime_error("phone audio status timeout");
        if(now-last_report>=Ms(1000)){
            // Snapshot the source time and cumulative counters before
            // potentially blocking stdout. A delayed pipe must not make
            // an old observation appear current when it finally drains.
            const auto emitted=GetTickCount64();
            if(life.stopped())break;
            now=Clock::now();
            if(!status_fresh(last_status,now))throw std::runtime_error("phone audio status timeout");
            const auto sentLedger=tx.frame_ledger(),renderLedger=rx.frame_ledger();
            std::cout<<"VRAUDIO_STATUS playback_actual="<<(actual&1u?1:0)<<" mic_actual="<<(actual&2u?1:0)
                <<" mic_channels="<<mic_channels<<" tx_frames="<<tx_frames<<" rx_frames="<<rx_frames
                <<" dropped="<<tx.dropped+rx.dropped<<" mic_route="<<(render?"explicit-render":"none")<<std::endl;
            clock_evidence::write_timed_age_report(std::cout,emitted,sentLedger.expired,renderLedger.expired,
                                                    sentLedger.exact&&renderLedger.exact);
            last_report=now;
            if(a.capture_clock&&capture&&now-last_clock_report>=Ms(5000)){
                const auto& c=capture->clock_counts();
                std::cout<<"VRAUDIO_CAPTURE_CLOCK_V1 packets="<<c.packets<<" pairs="<<c.pairs
                    <<" unusable="<<c.unusable<<" no_delta="<<c.no_delta<<" exact="<<(c.exact?1:0)<<std::endl;
                clock_evidence::write_timed_capture_report(std::cout,emitted,c);
                last_clock_report=now;
            }
            // Logging or pipe writes can consume the whole owner/status budget.
            // Do not start a new native capture after that boundary.
            if(life.stopped())break;
            now=Clock::now();
            if(!status_fresh(last_status,now))throw std::runtime_error("phone audio status timeout");
        }
        if(capture)capture->pump(tx);
        if(a.synth_playback&&now>=next_synth){
            Bytes b(max_payload);for(size_t i=0;i<b.size();++i)b[i]=static_cast<uint8_t>((i+tx_frames)%251);
            tx.push(std::move(b),now);next_synth=now+Ms(10);
        }
        for(unsigned i=0;i<8;++i){
            std::array<uint8_t,8192> input{};int n=recv(s.value,reinterpret_cast<char*>(input.data()),static_cast<int>(input.size()),0);
            if(n==0)throw std::runtime_error("phone audio disconnected");
            if(n<0){if(WSAGetLastError()==WSAEWOULDBLOCK)break;throw std::runtime_error("audio receive failed");}
            decoder.feed(input.data(),static_cast<size_t>(n),[&](Header h,const uint8_t* p,size_t){
                const auto received=Clock::now();
                if(!status_fresh(last_status,received))throw std::runtime_error("phone audio status timeout");
                if(h.kind==Kind::Status){
                    if(h.seq&~desired)throw std::runtime_error("phone reported unrequested audio direction");
                    actual=h.seq;mic_channels=h.channels;last_status=received;
                    if(!(actual&2u)){rx.clear();if(a.render_clock&&render){render->reset_clock();last_render_sample=received;last_render_report=received;}}
                }else if(h.kind==Kind::Mic){
                    if(!(desired&2u))throw std::runtime_error("unrequested phone microphone frame");
                    rxseq.accept(h.seq);rx_frames+=h.frames;
                    if(render&&(actual&2u))rx.push(stereo(h,p),received);
                }else throw std::runtime_error("invalid phone audio frame direction");
            });
        }
        if(!status_fresh(last_status,Clock::now()))throw std::runtime_error("phone audio status timeout");
        if(render&&!render->pump(rx,current_wire_clock))break;
        now=Clock::now();
        if(!status_fresh(last_status,now))throw std::runtime_error("phone audio status timeout");
        if(a.render_clock&&render&&(actual&2u)&&now-last_render_sample>=Ms(250)){
            render->sample_clock();last_render_sample=now;
            if(now-last_render_report>=Ms(5000)){
                clock_evidence::write_render_report(std::cout,render->clock_counts());last_render_report=now;
            }
        }
        // An optional render-clock sample/report could have delayed this
        // iteration. Recheck ownership and the actual CONTROL deadline.
        const auto wire_now=current_wire_clock();
        if(!wire_now)break;
        now=*wire_now;
        if(sending.empty()){
            if(now-last_control>=Ms(800)){
                sending=packet({Kind::Desired,0,0,desired});sending_frames=0;last_control=now;
                sent=0;sending_since=now;
            }else if(!tx.empty()){
                // Only a positive first write commits a PLAYBACK sequence.
                // A zero-progress reservation stays in the queue, where
                // expiry/overflow is counted; CONTROL may then preempt it.
                auto first=write_first_playback(tx,txseq,current_wire_clock,
                    [&](Clock::time_point at){return at-last_control>=Ms(800);},send_wire);
                if(first.state==FirstPlaybackWrite::State::Retired)break;
                if(first.state==FirstPlaybackWrite::State::Complete)tx_frames+=first.frames;
                else if(first.state==FirstPlaybackWrite::State::Partial){
                    sending=std::move(first.wire);sent=first.sent;sending_frames=first.frames;sending_since=first.admitted;
                }
                // At most one TCP write per iteration, including a partial
                // first write. The exact suffix owns later iterations.
                Sleep(2);continue;
            }
        }
        if(!sending.empty()){
            const auto admitted=current_wire_clock();
            if(!admitted)break;
            if(!pending_wire_fresh(sending_since,*admitted))throw std::runtime_error("audio network backpressure timeout");
            const size_t accepted=send_wire(sending.data()+sent,sending.size()-sent);
            if(accepted>sending.size()-sent)throw std::runtime_error("invalid audio write progress");
            sent+=accepted;
            if(sent==sending.size()){tx_frames+=sending_frames;sending.clear();}
        }
        Sleep(2);
    }
    std::cout<<"VRAUDIO_STOPPED tx_frames="<<tx_frames<<" rx_frames="<<rx_frames<<std::endl;
    return 0;
}
}
int wmain(int argc,wchar_t** argv){
    try{
        if(argc==2&&std::wstring(argv[1])==L"--list-endpoints")return list_endpoints();
        auto a=parse(argc,argv);Lifetime life(a);
        if(life.stopped())return 0;
        // Never put tracking token in process arguments, logs or files.
        std::string token;TokenScrubber token_guard(token);token.reserve(34);
        if(!read_lease_token(token,life,a)||life.stopped())return 0;
        return bridge(a,std::move(token),life);
    }catch(const std::exception& e){std::cerr<<"VRAUDIO_FAILED: "<<e.what()<<std::endl;return 1;}
}
