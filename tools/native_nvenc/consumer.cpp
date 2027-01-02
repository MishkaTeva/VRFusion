// Native SDR direct consumer for VRFusion shared GPU textures (D3D11 only).
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <d3d11_1.h>
#include <dxgi1_2.h>
#include <dxgi1_4.h>
#include <wrl/client.h>
#include <nvEncodeAPI.h>
#include <cwchar>
#include "gpu_stream_protocol.h"
#include "../../driver_vrfusion/src/frame_telemetry.h"
#include "stream_policy.h"
#include "pressure_bitrate_nvenc.h"
#include "gop_recovery.h"
#include "scene_rate.h"
#include "adapter_affinity.h"
#include "native_device_loss.h"
#include "native_power_fence.h"
#include "mapping_wait.h"
#include "gpu_hdr.h"
#include "l4_native_source.h"
#include "gpu_hdr10plus.h"
#include "hdr10plus_metadata.h"
#include "gpu_dovi_luma.h"
#include "dovi_bridge.h"
#include "vram_budget_guard.h"
#if defined(VRFUSION_TEST_RECONFIGURE) && defined(VRFUSION_TEST_DOWNSCALE)
#error Use one isolated fixture at a time
#endif
#include "stereo_downscale_session.h"
#include "stereo_downscale_gpu.h"
#include "sdr_contrast_runtime.h"
#include "center_qp_runtime.h"
#ifdef VRFUSION_H2_SELECTED_ADB
#include "h2_selected_transport.h"
#include "h2_preview_pipe.h"
#include <bcrypt.h>
#endif
#include <memory>
#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstring>
#include <iomanip>
#include <iostream>
#include <numeric>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>
using Microsoft::WRL::ComPtr;
using namespace vrfusion_gpu_stream;
using Clock=std::chrono::steady_clock;
static_assert(kWidth==vrfusion_native::sdr_luma_contrast::kPreviewWidth&&
              kHeight==vrfusion_native::sdr_luma_contrast::kPreviewHeight&&
              kFormat==vrfusion_native::sdr_luma_contrast::kExpectedRgba8Format,"P5 applies only to the exact native RGBA8 stereo geometry");

struct Stop:std::exception{};
// Windows can round Sleep(1) to 15.6ms when no other process raises timer
// resolution. A high-resolution waitable timer is private to this process;
// it avoids global timer changes and keeps native capture polling responsive.
class NativePollWait {
 HANDLE timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_MODIFY_STATE|SYNCHRONIZE);
public:
 ~NativePollWait(){if(timer)CloseHandle(timer);}
 void OneMs(){
  LARGE_INTEGER due{};due.QuadPart=-10000;
  if(timer&&SetWaitableTimer(timer,&due,0,nullptr,nullptr,FALSE)&&WaitForSingleObject(timer,100)==WAIT_OBJECT_0)return;
  std::this_thread::sleep_for(std::chrono::milliseconds(1));
 }
};
static void req(bool v,const char* s){if(!v)throw std::runtime_error(s);}
static void hrFailure(HRESULT r,const char* s){
 if(vrfusion_native::NativeDeviceLossCode(static_cast<uint32_t>(r),0)==vrfusion::DiagnosticCode::DEVICE_REMOVED)throw vrfusion_native::NativeDeviceLossError();
 throw std::runtime_error(std::string(s)+" HRESULT="+std::to_string(static_cast<unsigned>(r)));
}
static void hr(HRESULT r,const char* s){if(FAILED(r))hrFailure(r,s);}
static double ms(Clock::duration d){return std::chrono::duration<double,std::milli>(d).count();}
static LONG64 ticks(){LARGE_INTEGER t{};QueryPerformanceCounter(&t);return t.QuadPart;}
struct Args{std::wstring host,stopFile,codec=L"hevc",hdr=L"off";int port=6004,bitrate=50,seconds=0;double fps=120;
 bool centerQp=false;
 unsigned pressureBitrate=0;
 vrfusion_native::gop::Mode gopMode=vrfusion_native::gop::Mode::Off;
 vrfusion::l4::session::Process l4Producer{}; // explicit independently identified local vrserver
 unsigned contrastPercent=0; // one explicit experimental session only
 // Trusted in-process selection only. No CLI flag may manufacture a peer ACK.
 vrfusion_native::downscale::Selection downscale{};
#ifdef VRFUSION_H2_SELECTED_ADB
 // Only the in-process explicit selected-route coordinator may transfer an
 // authenticated test transport; parse() cannot construct it from CLI flags.
 std::unique_ptr<vrfusion_native::h2::SelectedSenderTransport> selectedH2;
 unsigned h2PreviewEye=0;
#endif
#ifdef VRFUSION_TEST_RECONFIGURE
 int testBitrate=0;
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
 unsigned testDownscaleEye=0;
#endif
};
static bool L4Conflicts(const Args& a){
    bool conflict=a.centerQp||a.contrastPercent||a.pressureBitrate||a.downscale.request.explicitOptIn||static_cast<bool>(a.downscale.current);
#ifdef VRFUSION_H2_SELECTED_ADB
    conflict=conflict||a.h2PreviewEye||static_cast<bool>(a.selectedH2);
#endif
#ifdef VRFUSION_TEST_RECONFIGURE
    conflict=conflict||a.testBitrate;
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
    conflict=conflict||a.testDownscaleEye;
#endif
    return conflict;
}
static bool L4Allowed(const Args& a){
    return vrfusion_native::l4::Allowed(a.l4Producer,a.codec==L"hevc",a.hdr==L"hdr10",!a.stopFile.empty(),L4Conflicts(a));
}
static bool PlainSdrTcp(const Args& a){
    if(a.l4Producer.pid||a.centerQp||a.contrastPercent||a.downscale.request.explicitOptIn||a.downscale.current)return false;
#ifdef VRFUSION_H2_SELECTED_ADB
    if(a.h2PreviewEye||a.selectedH2)return false;
#endif
#ifdef VRFUSION_TEST_RECONFIGURE
    if(a.testBitrate)return false;
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
    if(a.testDownscaleEye)return false;
#endif
    return !a.stopFile.empty()&&a.hdr==L"off"&&(a.codec==L"h264"||a.codec==L"hevc");
}
static bool PressureAllowed(const Args& a){
    return PlainSdrTcp(a)&&a.gopMode==vrfusion_native::gop::Mode::Off&&
           vrfusion_native::pressure::Allowed(a.bitrate,a.pressureBitrate,a.fps);
}
static bool GopAllowed(const Args& a){
    return PlainSdrTcp(a)&&!a.pressureBitrate&&vrfusion_native::gop::Allowed(a.gopMode,a.bitrate,a.fps);
}
static Args parse(int argc,wchar_t**argv){Args a;for(int i=1;i<argc;i+=2){if(i+1==argc)throw std::invalid_argument("missing value");std::wstring k=argv[i],v=argv[i+1];size_t pos=0;
    if(k==L"--experimental-gop-recovery"){
      if(a.gopMode!=vrfusion_native::gop::Mode::Off)throw std::invalid_argument("duplicate GOP recovery mode");
      a.gopMode=vrfusion_native::gop::Parse(v);
      continue;
    }
    if(k==L"--experimental-pressure-bitrate"){
      if(a.pressureBitrate)throw std::invalid_argument("duplicate pressure bitrate");
      a.pressureBitrate=vrfusion_native::pressure::ParseTarget(v);
      if(!a.pressureBitrate)throw std::invalid_argument("invalid pressure bitrate target");
      continue;
    }
    if(k==L"--experimental-l4-producer"){
      if(a.l4Producer.pid)throw std::invalid_argument("duplicate L4 producer");
      a.l4Producer=vrfusion_native::l4::ParseProducer(v);
      if(!vrfusion::l4::session::Valid(a.l4Producer))throw std::invalid_argument("L4 requires exact producer PID:creation FILETIME");
      continue;
    }
    if(k==L"--experimental-center-qp"){if(a.centerQp||v!=L"1")throw std::invalid_argument("invalid center QP opt-in");a.centerQp=true;continue;}
    if(k==L"--experimental-sdr-contrast-percent"){
      if(a.contrastPercent)throw std::invalid_argument("duplicate SDR contrast");
      a.contrastPercent=vrfusion_native::sdr_luma_contrast::ParsePreviewPercent(v);
      if(!a.contrastPercent)throw std::invalid_argument("SDR contrast strength 1..40");
      continue;
    }
#ifdef VRFUSION_H2_SELECTED_ADB
    if(k==L"--h2-selected-preview-eye"){if(a.h2PreviewEye)throw std::invalid_argument("duplicate H2 preview");const auto eye=std::stoul(v,&pos);if(pos!=v.size()||eye<540||eye>=1080||(eye&1))throw std::invalid_argument("H2 preview eye");a.h2PreviewEye=static_cast<unsigned>(eye);continue;}
#endif
#ifdef VRFUSION_TEST_RECONFIGURE
    if(k==L"--test-reconfigure-bitrate"){if(a.testBitrate)throw std::invalid_argument("duplicate test bitrate");a.testBitrate=std::stoi(v,&pos);if(pos!=v.size()||a.testBitrate<5||a.testBitrate>150)throw std::invalid_argument("test bitrate");continue;}
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
    if(k==L"--test-downscale-eye"){if(a.testDownscaleEye||v!=L"720")throw std::invalid_argument("test downscale eye must be 720");a.testDownscaleEye=720;continue;}
#endif
    if(k==L"--host")a.host=v;else if(k==L"--codec")a.codec=v;else if(k==L"--hdr")a.hdr=v;else if(k==L"--stop-file")a.stopFile=v;else if(k==L"--port"){a.port=std::stoi(v,&pos);if(pos!=v.size())throw std::invalid_argument("port");}else if(k==L"--bitrate"){a.bitrate=std::stoi(v,&pos);if(pos!=v.size())throw std::invalid_argument("bitrate");}else if(k==L"--seconds"){a.seconds=std::stoi(v,&pos);if(pos!=v.size())throw std::invalid_argument("seconds");}else if(k==L"--fps"){a.fps=std::stod(v,&pos);if(pos!=v.size())throw std::invalid_argument("fps");}else throw std::invalid_argument("unknown argument");}
    bool ownedStop=!a.stopFile.empty();
#ifdef VRFUSION_H2_SELECTED_ADB
    ownedStop=ownedStop||a.h2PreviewEye!=0; // the owned inherited pipe is an explicit stop fence
#endif
    if((a.codec!=L"hevc"&&a.codec!=L"h264")||(a.hdr!=L"off"&&a.hdr!=L"sdr10"&&a.hdr!=L"hdr10"&&a.hdr!=L"hlg"&&a.hdr!=L"hdr10plus"&&a.hdr!=L"dovi_p81")||(a.hdr!=L"off"&&a.codec!=L"hevc")||a.host.empty()||!ownedStop||a.port!=6004||a.seconds<0||a.seconds>120||(a.seconds>0&&a.seconds<5)||!std::isfinite(a.fps)||a.fps<1||a.fps>120||(a.bitrate!=0&&(a.bitrate<5||a.bitrate>150)))throw std::invalid_argument("invalid codec/host/stop-file/port/rate/duration");if(a.hdr==L"dovi_p81")vrfusion_native::DoviP81Config(a.fps,a.bitrate);
#ifdef VRFUSION_TEST_RECONFIGURE
    if(a.testBitrate&&(a.host!=L"127.0.0.1"||a.hdr!=L"off"||a.bitrate==0||a.bitrate==a.testBitrate||a.seconds!=5||a.fps!=60.))throw std::invalid_argument("reconfigure fixture requires local SDR CBR, 60fps, 5s, distinct bitrate");
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
    if(a.testDownscaleEye&&(a.host!=L"127.0.0.1"||a.hdr!=L"off"||a.bitrate==0||a.seconds!=5||(a.fps!=60.&&a.fps!=90.&&a.fps!=120.)))throw std::invalid_argument("downscale fixture requires local SDR CBR, 60/90/120fps, 5s");
#endif
#ifdef VRFUSION_H2_SELECTED_ADB
    if(a.h2PreviewEye&&(a.host!=L"127.0.0.1"||a.hdr!=L"off"||a.bitrate==0||a.seconds<5||a.seconds>25))throw std::invalid_argument("H2 explicit preview requires local SDR CBR and 5–25s");
#endif
    if(a.contrastPercent){
      bool incompatible=a.hdr!=L"off"||a.bitrate==0||a.downscale.request.explicitOptIn||static_cast<bool>(a.downscale.current);
#ifdef VRFUSION_H2_SELECTED_ADB
      incompatible=incompatible||a.h2PreviewEye!=0||static_cast<bool>(a.selectedH2);
#endif
#ifdef VRFUSION_TEST_RECONFIGURE
      incompatible=incompatible||a.testBitrate!=0;
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
      incompatible=incompatible||a.testDownscaleEye!=0;
#endif
      using namespace vrfusion_native::sdr_luma_contrast;
      if(!PreviewAllowed(a.contrastPercent,a.codec==L"h264"?Mode::SdrH264:Mode::SdrHevc,a.fps,incompatible))
        throw std::invalid_argument("experimental SDR contrast requires native SDR CBR at up to 60 FPS without other previews");
    }
    if(a.centerQp){
      bool conflict=a.contrastPercent!=0||a.downscale.request.explicitOptIn||static_cast<bool>(a.downscale.current);
#ifdef VRFUSION_H2_SELECTED_ADB
      conflict=conflict||a.h2PreviewEye!=0||static_cast<bool>(a.selectedH2);
#endif
#ifdef VRFUSION_TEST_RECONFIGURE
      conflict=conflict||a.testBitrate!=0;
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
      conflict=conflict||a.testDownscaleEye!=0;
#endif
      if(!vrfusion_native::qp_preview::SessionAllowed(a.codec==L"h264",a.hdr==L"off",a.bitrate,a.fps,conflict))
        throw std::invalid_argument("center QP requires native H264 SDR CBR <=60 FPS, no other preview");
    }
    if(a.l4Producer.pid&&!L4Allowed(a))throw std::invalid_argument("L4 requires explicit owned HEVC base HDR10 without other previews");
    if(a.gopMode!=vrfusion_native::gop::Mode::Off&&!GopAllowed(a))
        throw std::invalid_argument("GOP recovery requires plain TCP H264/HEVC SDR CBR 30..120 FPS without other previews");
    if(a.pressureBitrate&&!PressureAllowed(a))
        throw std::invalid_argument("pressure bitrate requires plain TCP SDR CBR 30..120 FPS and a lower target >=5 Mbps");
    return a;}
// Keep the launcher recovery category stable while reporting the actual Winsock
// stage and error. Configuration and socket setup errors remain hard failures.
static std::runtime_error TransportFailure(const char* category,const char* stage,int error){
 return std::runtime_error(std::string(category)+" stage="+stage+" WSA="+std::to_string(error));
}
constexpr DWORD kNativeAuSendBudgetMs=500;
template<class Now,class Begin,class Wait,class GetError,class Finish,class LastError>
static void ConnectTcp(SOCKET s,Now clockNow,Begin begin,Wait wait,GetError getError,Finish finish,LastError lastError){
 // A ready descriptor is not a new budget. Account for connect itself,
 // SO_ERROR verification and socket setup before allowing the claim.
 auto last=clockNow();
 const auto deadline=last+std::chrono::seconds(2);
 const auto checkTime=[&](Clock::time_point at){
  if(at<last||at>=deadline)throw TransportFailure("connect timed out/failed","deadline",WSAETIMEDOUT);
  last=at;
 };
 if(begin()!=0){
  const int initial=lastError();if(initial!=WSAEWOULDBLOCK)throw TransportFailure("connect timed out/failed","connect",initial);
  fd_set wr{},er{};FD_SET(s,&wr);FD_SET(s,&er);
  checkTime(clockNow());
  const auto us=std::chrono::duration_cast<std::chrono::microseconds>(deadline-last).count();
  timeval tv{static_cast<long>(us/1000000),static_cast<long>(us%1000000)};
  const int selected=wait(&wr,&er,&tv);
  if(selected==SOCKET_ERROR)throw TransportFailure("connect timed out/failed","select",lastError());
  if(selected==0)throw TransportFailure("connect timed out/failed","deadline",WSAETIMEDOUT);
  // Keep the actual Winsock error when readiness reports a failed connect.
  const auto readyAt=clockNow();
  int err=0;if(getError(err)!=0)throw TransportFailure("connect timed out/failed","getsockopt",lastError());
  if(err||!FD_ISSET(s,&wr)||FD_ISSET(s,&er))throw TransportFailure("connect timed out/failed","SO_ERROR",err);
  checkTime(readyAt);
 }
 checkTime(clockNow());
 finish();
 checkTime(clockNow());
}
struct Sock {SOCKET s=INVALID_SOCKET;bool started=false;DWORD sendTimeoutMs=kNativeAuSendBudgetMs;~Sock(){if(s!=INVALID_SOCKET){shutdown(s,SD_BOTH);closesocket(s);}if(started)WSACleanup();}
 void connectTo(const Args& a){WSADATA w{};req(WSAStartup(MAKEWORD(2,2),&w)==0,"Winsock startup");started=true;SOCKADDR_IN addr{};addr.sin_family=AF_INET;addr.sin_port=htons(static_cast<u_short>(a.port));req(InetPtonW(AF_INET,a.host.c_str(),&addr.sin_addr)==1,"host must be numeric IPv4");
  s=socket(AF_INET,SOCK_STREAM,IPPROTO_TCP);req(s!=INVALID_SOCKET,"create socket");u_long nonblock=1;req(ioctlsocket(s,FIONBIO,&nonblock)==0,"nonblocking socket");
  ConnectTcp(s,Clock::now,
   [&]{return connect(s,reinterpret_cast<SOCKADDR*>(&addr),sizeof(addr));},
   [](fd_set* wr,fd_set* er,timeval* tv){return select(0,nullptr,wr,er,tv);},
   [&](int& err){int len=sizeof(err);return getsockopt(s,SOL_SOCKET,SO_ERROR,reinterpret_cast<char*>(&err),&len);},
   [&]{
    nonblock=0;req(ioctlsocket(s,FIONBIO,&nonblock)==0,"blocking socket");
    BOOL noDelay=TRUE;
    req(setsockopt(s,SOL_SOCKET,SO_SNDTIMEO,reinterpret_cast<const char*>(&sendTimeoutMs),sizeof(sendTimeoutMs))==0,"TCP send timeout");
    req(setsockopt(s,IPPROTO_TCP,TCP_NODELAY,reinterpret_cast<const char*>(&noDelay),sizeof(noDelay))==0,"TCP_NODELAY");
   },WSAGetLastError);
 }
};
struct SlotIn{ComPtr<ID3D11Texture2D> texture;ComPtr<IDXGIKeyedMutex> key;ComPtr<ID3D11ShaderResourceView> sourceView;vrfusion_native::GpuHdrP010::Surface converted;NV_ENC_REGISTERED_PTR reg=nullptr;NV_ENC_INPUT_PTR mapped=nullptr;bool held=false,inFlight=false;LONG64 seq=0,epoch=0,qpc=0;
 std::unique_ptr<vrfusion_native::downscale::GpuAreaScaler> scaled;
 vrfusion_native::sdr_luma_contrast::GpuContrast::Surface contrastSurface;
 vrfusion_native::qp_preview::Map centerMap{};
};
struct Consumer{
 Args a;HANDLE mapping=nullptr;State* st=nullptr;uint64_t gen=0,vramSeq=0;uint32_t pid=0,producer=0;LONG64 epoch=0;bool claimed=false,active=false;bool contrastReported=false,centerQpReported=false;
 vrfusion_gpu_stream::geometry::Reader centerGeometry;
 vrfusion_native::AdapterKey producerAdapter{};
 vrfusion_native::NativePowerFence powerFence;
 std::unique_ptr<vrfusion_native::pressure::Transition> pressure;
 std::unique_ptr<vrfusion_native::gop::Recovery> gop;
 Clock::time_point pressureStarted{};
 std::unique_ptr<vrfusion_native::l4::Source> l4Source;
 std::unique_ptr<vrfusion_native::GpuL4AtlasP010> l4Converter;
 ComPtr<ID3D11Device> device;ComPtr<ID3D11DeviceContext> ctx;ComPtr<ID3D11Device1> dev1;ComPtr<IDXGIAdapter3> adapter3;vrfusion_native::VramBudgetGuard vramGuard;std::array<SlotIn,kSlots> slots;std::unique_ptr<vrfusion_native::GpuHdrP010> converter;std::unique_ptr<vrfusion_native::GpuHdr10PlusAnalysis> dynamicAnalysis;std::unique_ptr<vrfusion_native::GpuDoviLuma> doviAnalysis;std::unique_ptr<vrfusion_native::DoviRpu> doviRpu;uint64_t doviNormalized=0,doviLoggedEpoch=0;NV_ENC_BUFFER_FORMAT inputFormat=NV_ENC_BUFFER_FORMAT_ABGR;
 HMODULE dll=nullptr;NV_ENCODE_API_FUNCTION_LIST api{};void* enc=nullptr;NV_ENC_OUTPUT_PTR bitstream=nullptr;HANDLE event=nullptr,eos=nullptr;bool eventRegistered=false,eosRegistered=false,locked=false,abandoned=false;
 Sock tcp;NativePollWait pollWait;std::vector<char> packet;Clock::time_point deadline{},started{};LONG64 lastSeq=0;uint64_t sent=0,skipped=0,bytes=0;
 struct Stats {
  // Session-wide mean, but GPU_NATIVE_RESULT reports p95 over the last 600 frames.
  std::array<double,600> recent{};
  double total=0;
  uint64_t n=0;

  void push(double value) noexcept {
   recent[n % recent.size()]=value;
   total+=value;
   ++n;
  }
  double mean() const noexcept {return n ? total/n : 0;}
  double p95() const {
   if(!n)return 0;
   const auto count=static_cast<size_t>(std::min<uint64_t>(n,recent.size()));
   auto values=recent;
   // Preserve the original zero-based rank, which differs from StageWindow.
   const auto rank=count*95/100;
   std::nth_element(values.begin(),values.begin()+rank,values.begin()+count);
   return values[rank];
  }
 } lag,age;
 vrfusion_native::EpochPolicy epochs;vrfusion_telemetry::FrameCorrelator frameTelemetry;vrfusion_telemetry::SceneStageWindow sceneStages;vrfusion_native::SceneAgeDrops ageDrops;uint64_t ageDropSeq=0;vrfusion_native::SceneRateWindow sceneRate;uint64_t rateSeq=0;LARGE_INTEGER qpf{};
#ifdef VRFUSION_TEST_RECONFIGURE
 // Test-only state: never included in the shipped consumer or launcher path.
 NV_ENC_CONFIG testCfg{};NV_ENC_INITIALIZE_PARAMS testInit{};LONG64 testEpoch=0;
 bool testIssued=false,testPending=false;uint64_t testBefore=0;
#endif
 std::optional<vrfusion_native::downscale::ScaleSession> scale;
 std::unique_ptr<vrfusion_native::sdr_luma_contrast::GpuContrast> contrast;
#ifdef VRFUSION_H2_SELECTED_ADB
 std::unique_ptr<vrfusion_native::h2::SenderSession> selectedSender;
 bool selectedVisibleReported=false;
 struct PreviewOwner{
  Consumer* consumer;std::shared_ptr<vrfusion_native::h2::PreviewPipe> pipe;vrfusion_native::h2::Scope scope;uint64_t selection,transport;
  bool Live(const H2SelectedScope* expected=nullptr)const noexcept{
   try{if(!pipe->Live()||consumer->cancelled()||!consumer->alive(consumer->active)||consumer->st->generation!=static_cast<uint64_t>(scope.generation)||Load64(&consumer->st->epoch)!=scope.epoch)return false;
    if(!expected)return true;const auto s=vrfusion_native::h2::NativeScope(scope);return expected->attempt==s.attempt&&expected->revision==s.revision&&expected->generation==s.generation&&expected->epoch==s.epoch&&expected->codec==s.codec&&expected->width==s.width&&expected->height==s.height&&expected->fps_milli==s.fps_milli;
   }catch(...){return false;}
  }
  static int32_t Current(void* raw,uint64_t epoch,uint64_t id,const H2SelectedScope* scope){const auto& owner=*static_cast<PreviewOwner*>(raw);return owner.selection==epoch&&owner.transport==id&&owner.Live(scope)?1:0;}
  static void Close(void* raw){delete static_cast<PreviewOwner*>(raw);}
 };
 void prepareSelectedPreview(){
  if(!a.h2PreviewEye)return;
  using namespace vrfusion_native::h2;
  auto pipe=std::make_shared<PreviewPipe>();req(pipe->Live(),"H2 preview requires owned parent pipe");
  const auto line=pipe->Line(std::chrono::seconds(5),[this]{return !cancelled()&&alive(false);});req(line.has_value(),"H2 preview route unavailable");
  const auto route=ParsePreviewRoute(*line);req(route.has_value(),"H2 preview route invalid");
  int64_t attempt=0;req(BCryptGenRandom(nullptr,reinterpret_cast<PUCHAR>(&attempt),sizeof(attempt),BCRYPT_USE_SYSTEM_PREFERRED_RNG)==0,"H2 scope unavailable");attempt=static_cast<int64_t>(static_cast<uint64_t>(attempt)&static_cast<uint64_t>((std::numeric_limits<int64_t>::max)()));req(attempt>0,"H2 scope unavailable");
  Scope s{attempt,static_cast<int64_t>(route->selection),0,Load64(&st->epoch),a.codec==L"h264"?1:2,static_cast<int>(2*a.h2PreviewEye),static_cast<int>(a.h2PreviewEye),static_cast<int>(std::lround(a.fps*1000))};std::memcpy(&s.generation,&gen,sizeof(gen));req(s.Valid(),"H2 scope invalid");
  auto* owner=new PreviewOwner{this,pipe,s,route->selection,route->transport};
  a.selectedH2=SelectedSenderTransport::Begin(route->adb,route->Native(),{owner,PreviewOwner::Current,PreviewOwner::Close});req(a.selectedH2!=nullptr,"H2 selected route refused");
  std::array<uint8_t,32> pin{};req(a.selectedH2->PublicPin(pin),"H2 public pin unavailable");
  static constexpr char hex[]="0123456789abcdef";std::string value;for(auto b:pin){value+=hex[b>>4];value+=hex[b&15];}
  std::cout<<"GPU_H2_PUBLIC_PIN "<<value<<"\n"<<std::flush;
  const auto pair=pipe->Line(std::chrono::seconds(40),[owner]{return owner->Live();});req(pair&&*pair=="H2_PAIR","H2 pairing cancelled");
  req(a.selectedH2->Prepare(),"H2 public pairing refused");std::cout<<"GPU_H2_PAIRED\n"<<std::flush;
  const auto open=pipe->Line(std::chrono::seconds(10),[owner]{return owner->Live();});req(open&&*open=="H2_OPEN","H2 video gesture cancelled");
  req(a.selectedH2->Open(s),"H2 selected TLS stream refused");std::cout<<"GPU_H2_AUTHENTICATED\n"<<std::flush;
 }
 void configureSelectedH2(){
  if(!a.selectedH2)return;
  using namespace vrfusion_native;
  const auto intent=a.selectedH2->Intent();req(intent&&intent->Valid()&&!a.downscale.current&&!a.downscale.request.explicitOptIn,"H2 selected intent missing or conflicting");
  const auto s=*intent;const auto codec=a.codec==L"h264"?downscale::Codec::H264Sdr:downscale::Codec::HevcSdr;
  req(a.host==L"127.0.0.1"&&a.port==6004&&a.hdr==L"off"&&a.bitrate>0&&a.seconds<=30&&
      s.codec==(a.codec==L"h264"?1:2)&&a.fps==s.fpsMilli/1000.&&static_cast<uint64_t>(s.generation)==gen&&s.epoch==Load64(&st->epoch),"H2 selected source mismatch");
  req(a.selectedH2->BindSourceFence([this,s]{return !cancelled()&&alive(active)&&st->generation==static_cast<uint64_t>(s.generation)&&Load64(&st->epoch)==s.epoch;}),"H2 source fence refused");
  selectedSender=std::make_unique<h2::SenderSession>(*a.selectedH2,s,a.selectedH2->Challenge(),[]{return static_cast<int64_t>(GetTickCount64());},[this]{pollWait.OneMs();});
  req(selectedSender->Start(),"H2 selected decoder configure refused");
  a.downscale.request={true,static_cast<uint64_t>(s.revision),codec,static_cast<unsigned>(s.height),a.fps};
  a.downscale.current=[this,s,codec](){
   if(!selectedSender||!selectedSender->CheckReady()||Load64(&st->epoch)!=s.epoch)return downscale::DecoderAck{};
   return downscale::DecoderAck{{static_cast<uint64_t>(s.generation),static_cast<uint64_t>(s.revision),codec,static_cast<unsigned>(s.width),static_cast<unsigned>(s.height),s.fpsMilli/1000.,true},static_cast<uint64_t>(s.epoch),a.host,a.port};
  };
 }
#endif
 unsigned EncodeWidth()const noexcept{return scale?scale->Geometry().Width():kWidth;}
 unsigned EncodeHeight()const noexcept{return scale?scale->Geometry().Height():kHeight;}
 void configureScale(){
  using namespace vrfusion_native::downscale;
#ifdef VRFUSION_TEST_DOWNSCALE
  if(a.testDownscaleEye){
   req(!a.downscale.request.explicitOptIn&&!a.downscale.current,"conflicting scale fixture");
   // Only the isolated localhost build injects synthetic evidence.
   const auto codec=a.codec==L"h264"?Codec::H264Sdr:Codec::HevcSdr;
   a.downscale.request={true,1,codec,a.testDownscaleEye,a.fps};
   a.downscale.current=[this,codec](){
    return DecoderAck{{gen,1,codec,2*a.testDownscaleEye,a.testDownscaleEye,a.fps,true},
                      static_cast<uint64_t>(Load64(&st->epoch)),a.host,a.port};
   };
  }
#endif
  if(!a.downscale.request.explicitOptIn)return;
  req(!scale&&a.hdr==L"off"&&(a.codec==L"h264"||a.codec==L"hevc"),"downscale requires SDR");
  // attach() has verified the descriptors of every shared slot.
  const Source source{gen,kWidth,kHeight,kFormat,1,1,1};
  scale.emplace(std::move(a.downscale),source,a.codec==L"h264"?Codec::H264Sdr:Codec::HevcSdr,
                a.fps,a.host,a.port,static_cast<uint64_t>(Load64(&st->epoch)));
  req(scale->Valid(),"downscale decoder acknowledgement missing or mismatched");
 }
 void checkScaleOwner(LONG64 expectedEpoch){
  // The coordinator read can race a producer retirement or standby change.
  guard(active);
  req(Load64(&st->epoch)==expectedEpoch,"downscale epoch changed during acknowledgement");
 }
 void checkScalePeer(LONG64 currentEpoch){
  if(!scale)return;
  req(scale->Current(st->generation,static_cast<uint64_t>(currentEpoch)),"downscale peer changed");
  checkScaleOwner(currentEpoch);
 }
 vrfusion_native::downscale::FrameEvidence checkScaleFrame(const SlotIn& sl,vrfusion_native::downscale::ScaleStage stage){
  guard(true);
  const vrfusion_native::downscale::FrameEvidence evidence{
   scale->Geometry().sessionRevision,static_cast<uint64_t>(sl.epoch),static_cast<uint64_t>(Load64(&st->epoch)),
   static_cast<uint64_t>(sl.seq),static_cast<uint64_t>(lastSeq),claimed&&active&&alive(true),sl.held};
  req(scale->CheckFrame(st->generation,evidence,stage,sl.mapped!=nullptr,sl.inFlight),"downscale frame ownership lost");
  checkScaleOwner(sl.epoch);
  const auto now=ticks();
  req(sl.qpc>0&&sl.qpc<=now&&qpf.QuadPart>0&&(now-sl.qpc)*1000.0/qpf.QuadPart<=100,"downscale frame expired");
  return evidence;
 }
 explicit Consumer(Args args):a(std::move(args)),pid(GetCurrentProcessId()){QueryPerformanceFrequency(&qpf);}
 void check(NVENCSTATUS status,const char* op){if(status!=NV_ENC_SUCCESS){const char* detail=enc&&api.nvEncGetLastErrorString?api.nvEncGetLastErrorString(enc):nullptr;throw std::runtime_error(std::string(op)+" NVENC="+std::to_string(status)+(detail?std::string(" ")+detail:""));}}
 bool cancelled(){
#ifdef VRFUSION_H2_SELECTED_ADB
  if(a.h2PreviewEye&&!vrfusion_native::h2::PreviewPipe{}.Live())return true;
#endif
  return !a.stopFile.empty()&&GetFileAttributesW(a.stopFile.c_str())!=INVALID_FILE_ATTRIBUTES;
 }
 vrfusion_native::AdapterKey adapterKey()const noexcept{return {static_cast<int32_t>(st->adapterLuid.HighPart),static_cast<uint32_t>(st->adapterLuid.LowPart)};}
 LONG64 currentEpoch()const{return l4Source?static_cast<LONG64>(l4Source->Epoch()):(st?Load64(&st->epoch):0);}
 uint64_t ringDrops()const{return l4Source?l4Source->Drops():(st?static_cast<uint64_t>(Load64(&st->ringDrops)):0);}
 bool alive(bool requireActive){if(l4Source)return l4Source->Alive(requireActive);if(!st||st->generation!=gen||st->producerPid!=producer||!(adapterKey()==producerAdapter))return false;const LONG status=Load32(&st->status);const LONG64 hb=Load64(&st->producerHeartbeatMs);const auto now=GetTickCount64();if(hb<=0||now<static_cast<ULONGLONG>(hb)||now-static_cast<ULONGLONG>(hb)>kHeartbeatTimeoutMs)return false;
  if(claimed&&Load32(&st->consumerPid)!=static_cast<LONG>(pid))return false;
  if(requireActive)return status==kActive;
  if(!claimed)return status==kReady&&Load32(&st->consumerPid)==0;
  return status==kReady||status==kActive;}
 void heartbeat(){if(l4Source){req(l4Source->Heartbeat(),"L4 local producer lease retired");return;}if(claimed&&st&&st->generation==gen&&st->producerPid==producer&&adapterKey()==producerAdapter&&Load32(&st->consumerPid)==static_cast<LONG>(pid))Store64(&st->consumerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));}
 void checkPowerFence(){
  const auto observation=vrfusion_native::CheckNativePowerFence(powerFence);
  if(observation!=vrfusion_native::NativePowerObservation::Stable){
   abandoned=true;throw vrfusion_native::NativePowerFenceError(observation);
  }
 }
 bool observeOwnedDeviceLoss() noexcept {
  if(device&&vrfusion_native::NativeDeviceLossCode(0,static_cast<uint32_t>(device->GetDeviceRemovedReason()))==vrfusion::DiagnosticCode::DEVICE_REMOVED){
   abandoned=true;return true;
  }
  return false;
 }
 void guard(bool requireActive){if(cancelled()||(active&&a.seconds&&Clock::now()>=deadline))throw Stop();checkPowerFence();if(!alive(requireActive))throw std::runtime_error("producer generation/epoch/status/heartbeat changed");heartbeat();}
 void attach(){
  checkPowerFence();
  if(a.l4Producer.pid){
   req(L4Allowed(a),"L4 incompatible explicit session");
   l4Source=std::make_unique<vrfusion_native::l4::Source>();
   req(l4Source->Open(a.l4Producer),"L4 local capture offer unavailable");
   gen=l4Source->Generation();producer=l4Source->Producer().pid;const auto luid=l4Source->Adapter();
   producerAdapter={static_cast<int32_t>(luid.HighPart),static_cast<uint32_t>(luid.LowPart)};guard(false);
  }else{
   vrfusion_native::MappingView ready;vrfusion_native::WaitReadyMapping(ready,kMapName,std::chrono::seconds(5),
     [&]{if(cancelled())throw Stop();checkPowerFence();},[&](const std::string& reason){std::cout<<"GPU_NATIVE_WAIT_READY reason="<<reason<<"\n"<<std::flush;});
   ready.Transfer(mapping,st);gen=st->generation;producer=st->producerPid;producerAdapter=adapterKey();guard(false);
   if(a.centerQp)req(centerGeometry.Open(producer,gen),"center QP geometry sidecar unavailable");
  }
  ComPtr<IDXGIFactory1> factory;hr(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"factory");ComPtr<IDXGIAdapter1> adapter;
  vrfusion_native::AdapterAffinity affinity(producerAdapter);bool enumerationComplete=false;
  for(UINT i=0;;++i){ComPtr<IDXGIAdapter1> ad;auto r=factory->EnumAdapters1(i,&ad);if(r==DXGI_ERROR_NOT_FOUND){enumerationComplete=true;break;}hr(r,"enumerate adapters");DXGI_ADAPTER_DESC1 d{};hr(ad->GetDesc1(&d),"adapter desc");if(affinity.Observe(d.VendorId,{static_cast<int32_t>(d.AdapterLuid.HighPart),static_cast<uint32_t>(d.AdapterLuid.LowPart)})){adapter=ad;break;}}
  guard(false); // A retired producer cannot establish adapter availability.
  if(!adapter)throw vrfusion_native::AdapterAffinityError(affinity.FailureCode(enumerationComplete&&alive(false)));
  (void)adapter.As(&adapter3);const D3D_FEATURE_LEVEL levels[]={D3D_FEATURE_LEVEL_11_1,D3D_FEATURE_LEVEL_11_0};D3D_FEATURE_LEVEL actual{};hr(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,levels,2,D3D11_SDK_VERSION,&device,&actual,&ctx),"create encoder device");hr(device.As(&dev1),"D3D11.1 encoder device");
  // Check the device actually created, not just the enumerated candidate.
  ComPtr<IDXGIDevice> actualDxgi;ComPtr<IDXGIAdapter> actualAdapter;DXGI_ADAPTER_DESC actualDesc{};
  hr(device.As(&actualDxgi),"query actual encoder adapter");hr(actualDxgi->GetAdapter(&actualAdapter),"get actual encoder adapter");
  hr(actualAdapter->GetDesc(&actualDesc),"actual encoder adapter desc");
  req(affinity.MatchesDevice(actualDesc.VendorId,{static_cast<int32_t>(actualDesc.AdapterLuid.HighPart),static_cast<uint32_t>(actualDesc.AdapterLuid.LowPart)}),"encoder adapter identity changed");
  guard(false);
  if(l4Source){req(l4Source->Claim(device.Get()),"L4 exact atlas claim failed");claimed=true;guard(false);return;}
  for(uint32_t i=0;i<kSlots;++i){guard(false);wchar_t name[128];TextureName(name,producer,gen,i);auto& sl=slots[i];hr(dev1->OpenSharedResourceByName(name,DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,IID_PPV_ARGS(&sl.texture)),"open named texture");D3D11_TEXTURE2D_DESC d{};sl.texture->GetDesc(&d);req(d.Width==kWidth&&d.Height==kHeight&&d.Format==static_cast<DXGI_FORMAT>(kFormat)&&d.ArraySize==1&&d.MipLevels==1&&d.SampleDesc.Count==1,"shared texture descriptor mismatch");hr(sl.texture.As(&sl.key),"keyed mutex");}
 }
 void initEncoder(){dll=LoadLibraryExW(L"nvEncodeAPI64.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);req(dll!=nullptr,"NVENC DLL unavailable");auto maxVersion=reinterpret_cast<NVENCSTATUS(NVENCAPI*)(uint32_t*)>(GetProcAddress(dll,"NvEncodeAPIGetMaxSupportedVersion"));auto create=reinterpret_cast<NVENCSTATUS(NVENCAPI*)(NV_ENCODE_API_FUNCTION_LIST*)>(GetProcAddress(dll,"NvEncodeAPICreateInstance"));req(maxVersion&&create,"NVENC exports");uint32_t v=0;check(maxVersion(&v),"max API");req(v>=((NVENCAPI_MAJOR_VERSION<<4)|NVENCAPI_MINOR_VERSION),"driver API too old");api.version=NV_ENCODE_API_FUNCTION_LIST_VER;check(create(&api),"create API");
  NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS open{};open.version=NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;open.device=device.Get();open.deviceType=NV_ENC_DEVICE_TYPE_DIRECTX;open.apiVersion=NVENCAPI_VERSION;check(api.nvEncOpenEncodeSessionEx(&open,&enc),"open NVENC");
  const bool h264=a.codec==L"h264",main10=a.hdr!=L"off";const GUID codec=h264?NV_ENC_CODEC_H264_GUID:NV_ENC_CODEC_HEVC_GUID;
  NV_ENC_PRESET_CONFIG p{};p.version=NV_ENC_PRESET_CONFIG_VER;p.presetCfg.version=NV_ENC_CONFIG_VER;check(api.nvEncGetEncodePresetConfigEx(enc,codec,NV_ENC_PRESET_P1_GUID,NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,&p),"preset");NV_ENC_CONFIG cfg=p.presetCfg;cfg.version=NV_ENC_CONFIG_VER;cfg.profileGUID=h264?NV_ENC_H264_PROFILE_HIGH_GUID:(main10?NV_ENC_HEVC_PROFILE_MAIN10_GUID:NV_ENC_HEVC_PROFILE_MAIN_GUID);configureGop(cfg);
  if(a.centerQp){
    req(!scale&&!converter&&!a.contrastPercent&&a.codec==L"h264"&&a.hdr==L"off"&&a.bitrate>0&&a.fps<=60,
        "center QP incompatible runtime geometry");
    cfg.rcParams.qpMapMode=NV_ENC_QP_MAP_DELTA;
  }
  cfg.rcParams.enableLookahead=0;cfg.rcParams.lookaheadDepth=0;cfg.rcParams.zeroReorderDelay=1;cfg.rcParams.enableAQ=0;cfg.rcParams.enableTemporalAQ=0;cfg.rcParams.multiPass=NV_ENC_MULTI_PASS_DISABLED;
  if(a.bitrate==0){cfg.rcParams.rateControlMode=NV_ENC_PARAMS_RC_CONSTQP;cfg.rcParams.constQP={18,18,18};}else{cfg.rcParams.rateControlMode=NV_ENC_PARAMS_RC_CBR;cfg.rcParams.averageBitRate=static_cast<uint32_t>(a.bitrate)*1000000;cfg.rcParams.maxBitRate=cfg.rcParams.averageBitRate;const uint32_t vbvBits=vrfusion_native::VbvBits(cfg.rcParams.averageBitRate,a.fps);cfg.rcParams.vbvBufferSize=vbvBits;cfg.rcParams.vbvInitialDelay=vbvBits;}
  // Same SDR range/primaries/transfer for both codec-specific VUI structures.
  auto configureVui=[](auto& vui){vui.videoSignalTypePresentFlag=1;vui.videoFormat=NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;vui.videoFullRangeFlag=0;vui.colourDescriptionPresentFlag=1;vui.colourPrimaries=NV_ENC_VUI_COLOR_PRIMARIES_BT709;vui.transferCharacteristics=NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;vui.colourMatrix=NV_ENC_VUI_MATRIX_COEFFS_BT709;};
  if(h264){auto& h=cfg.encodeCodecConfig.h264Config;h.chromaFormatIDC=1;h.repeatSPSPPS=1;h.outputAUD=1;h.inputBitDepth=NV_ENC_BIT_DEPTH_8;h.outputBitDepth=NV_ENC_BIT_DEPTH_8;configureVui(h.h264VUIParameters);}
  else{auto& h=cfg.encodeCodecConfig.hevcConfig;h.chromaFormatIDC=1;h.repeatSPSPPS=1;h.outputAUD=1;h.inputBitDepth=main10?NV_ENC_BIT_DEPTH_10:NV_ENC_BIT_DEPTH_8;h.outputBitDepth=h.inputBitDepth;configureVui(h.hevcVUIParameters);
   if(a.hdr==L"hdr10"||a.hdr==L"hdr10plus"||a.hdr==L"hlg"||a.hdr==L"dovi_p81"){auto& hdrVui=h.hevcVUIParameters;hdrVui.colourPrimaries=NV_ENC_VUI_COLOR_PRIMARIES_BT2020;hdrVui.colourMatrix=NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL;hdrVui.transferCharacteristics=a.hdr==L"hlg"?NV_ENC_VUI_TRANSFER_CHARACTERISTIC_ARIB_STD_B67:NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SMPTE2084;}
   if(a.hdr==L"hdr10"||a.hdr==L"hdr10plus"||a.hdr==L"dovi_p81"){h.outputMasteringDisplay=1;h.outputMaxCll=1;}
   if(a.hdr==L"dovi_p81")h.tier=NV_ENC_TIER_HEVC_HIGH;
  }

  if(main10){converter=std::make_unique<vrfusion_native::GpuHdrP010>(device.Get(),kWidth,kHeight);inputFormat=NV_ENC_BUFFER_FORMAT_YUV420_10BIT;}
  if(l4Source){guard(false);l4Converter=std::make_unique<vrfusion_native::GpuL4AtlasP010>(device.Get());guard(false);}
  if(a.hdr==L"hdr10plus")dynamicAnalysis=std::make_unique<vrfusion_native::GpuHdr10PlusAnalysis>(device.Get(),kWidth,kHeight);
  if(a.hdr==L"dovi_p81"){doviRpu=std::make_unique<vrfusion_native::DoviRpu>();doviAnalysis=std::make_unique<vrfusion_native::GpuDoviLuma>(device.Get(),kWidth,kHeight);}

  if(scale)checkScalePeer(Load64(&st->epoch));
  NV_ENC_INITIALIZE_PARAMS init{};init.version=NV_ENC_INITIALIZE_PARAMS_VER;init.encodeGUID=codec;init.presetGUID=NV_ENC_PRESET_P1_GUID;init.tuningInfo=NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;init.encodeWidth=EncodeWidth();init.encodeHeight=EncodeHeight();init.darWidth=EncodeWidth();init.darHeight=EncodeHeight();init.frameRateNum=static_cast<uint32_t>(std::lround(a.fps*1000));init.frameRateDen=1000;init.enableEncodeAsync=1;init.enablePTD=1;init.encodeConfig=&cfg;init.maxEncodeWidth=EncodeWidth();init.maxEncodeHeight=EncodeHeight();check(api.nvEncInitializeEncoder(enc,&init),h264?"initialize H264 High SDR":(main10?"initialize HEVC Main10":"initialize HEVC Main SDR"));
  preparePressure(init);
#ifdef VRFUSION_TEST_RECONFIGURE
  if(a.testBitrate){
   req(api.nvEncGetEncodeCaps&&api.nvEncReconfigureEncoder,"test reconfigure API missing");
   NV_ENC_CAPS_PARAM caps{};caps.version=NV_ENC_CAPS_PARAM_VER;caps.capsToQuery=NV_ENC_CAPS_SUPPORT_DYN_BITRATE_CHANGE;int support=0;
   check(api.nvEncGetEncodeCaps(enc,codec,&caps,&support),"test dynamic bitrate capability query");req(support>0,"test dynamic bitrate unavailable");
   testCfg=cfg;testInit=init;testInit.encodeConfig=&testCfg;
  }
#endif
  if(a.contrastPercent){
   using namespace vrfusion_native::sdr_luma_contrast;
   req(!converter&&!scale&&a.hdr==L"off"&&a.bitrate>0&&inputFormat==NV_ENC_BUFFER_FORMAT_ABGR&&
       PreviewAllowed(a.contrastPercent,a.codec==L"h264"?Mode::SdrH264:Mode::SdrHevc,a.fps,false),
       "SDR contrast source/codec conflict");
   contrast=std::make_unique<GpuContrast>(device.Get(),a.contrastPercent,a.codec==L"h264"?Mode::SdrH264:Mode::SdrHevc,gen);
  }
  for(auto& sl:slots){
   if(l4Source && &sl!=&slots[0])break; // one private P010 input, no atlas registered with NVENC
   if(converter){if(!l4Source)hr(device->CreateShaderResourceView(sl.texture.Get(),nullptr,&sl.sourceView),"HDR source SRV");sl.converted=converter->CreateSurface();}
   if(l4Source)guard(false);
   ID3D11Texture2D* encodeTexture=converter?sl.converted.texture.Get():sl.texture.Get();
   if(scale){sl.scaled=std::make_unique<vrfusion_native::downscale::GpuAreaScaler>(device.Get(),scale->Geometry(),scale->Input(),sl.texture.Get());encodeTexture=sl.scaled->Output();}
   if(contrast){sl.contrastSurface=contrast->CreateSurface(sl.texture.Get());encodeTexture=sl.contrastSurface.Output();}
   NV_ENC_REGISTER_RESOURCE reg{};reg.version=NV_ENC_REGISTER_RESOURCE_VER;reg.resourceType=NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;reg.width=EncodeWidth();reg.height=EncodeHeight();reg.resourceToRegister=encodeTexture;reg.bufferFormat=inputFormat;reg.bufferUsage=NV_ENC_INPUT_IMAGE;check(api.nvEncRegisterResource(enc,&reg),"register GPU input");sl.reg=reg.registeredResource;}
  NV_ENC_CREATE_BITSTREAM_BUFFER bs{};bs.version=NV_ENC_CREATE_BITSTREAM_BUFFER_VER;check(api.nvEncCreateBitstreamBuffer(enc,&bs),"output bitstream");bitstream=bs.bitstreamBuffer;
  event=CreateEventW(nullptr,FALSE,FALSE,nullptr);eos=CreateEventW(nullptr,FALSE,FALSE,nullptr);req(event&&eos,"create NVENC event");NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=event;check(api.nvEncRegisterAsyncEvent(enc,&ev),"register output event");eventRegistered=true;ev.completionEvent=eos;check(api.nvEncRegisterAsyncEvent(enc,&ev),"register EOS event");eosRegistered=true;
 }
 void claim(){guard(false);
  if(l4Source)req(claimed,"L4 atlas not claimed");
  else{req(Load32(&st->status)==kReady,"producer no longer READY");req(InterlockedCompareExchange(&st->consumerPid,static_cast<LONG>(pid),0)==0,"reader claim failed");claimed=true;}
  heartbeat();
  const auto until=Clock::now()+std::chrono::seconds(3);while(Clock::now()<until){guard(false);if(l4Source?l4Source->Alive(true):Load32(&st->status)==kActive){epoch=currentEpoch();req(epoch!=0,"invalid active epoch");active=true;frameTelemetry.BindGeneration(gen);sceneStages.Bind(gen,static_cast<uint64_t>(epoch));ageDrops.SetEpoch(static_cast<uint64_t>(epoch));sceneRate.SetEpoch(static_cast<uint64_t>(epoch),GetTickCount64());started=Clock::now();if(a.seconds)deadline=started+std::chrono::seconds(a.seconds);std::cout<<"GPU_NATIVE_ACTIVE generation="<<std::hex<<gen<<std::dec<<" producer="<<producer<<" epoch="<<epoch<<" codec="<<(a.codec==L"h264"?"h264":"hevc")<<"\n"<<std::flush;return;}std::this_thread::sleep_for(std::chrono::milliseconds(2));}throw std::runtime_error("producer didn't activate");}
 void release(SlotIn& sl){if(sl.held){
  checkPowerFence();
  // A successful wait/encode is not permission to return a removed device's key.
  if(observeOwnedDeviceLoss())throw vrfusion_native::NativeDeviceLossError();
  if(!vrfusion_native::MayReturnNativeSlot(abandoned,sl.held,sl.mapped!=nullptr,sl.inFlight)){abandoned=true;throw std::runtime_error("unsafe texture release");}
  const HRESULT r=sl.key->ReleaseSync(0);if(r!=S_OK){abandoned=true;hrFailure(r,"release producer key");}sl.held=false;
 }}
 int latestL4(bool discard){
  namespace wire=vrfusion::l4::session;
  auto& slot=slots[0];req(l4Converter&&!slot.held&&!slot.inFlight&&!slot.mapped,"L4 private surface unavailable");
  bool converted=false;const auto before=l4Source->Discarded();
  const auto result=l4Source->Read(static_cast<uint64_t>(epoch),[&](ID3D11Texture2D* atlas,
      const vrfusion::l4::Receipt& receipt,const vrfusion::l4::Expected& expected){
    checkPowerFence();
    const auto now=ticks();
    if(discard||receipt.sequence<=static_cast<uint64_t>(lastSeq)){++skipped;return true;}
    if(now<=0||receipt.qpc>static_cast<uint64_t>(now)||vrfusion_native::ClassifySourceAge(static_cast<LONG64>(receipt.qpc),now,qpf.QuadPart)!=vrfusion_native::FrameAge::Fresh){
       ageDrops.Note(receipt.epoch,false);++skipped;return true;}
    if(!l4Converter->ConvertHeld(ctx.Get(),atlas,receipt,expected,GetTickCount64(),slot.converted))return false;
    slot.seq=static_cast<LONG64>(receipt.sequence);slot.epoch=static_cast<LONG64>(receipt.epoch);
    slot.qpc=static_cast<LONG64>(receipt.qpc);converted=true;return true;
  });
  const auto after=l4Source->Discarded();if(after>=before)skipped+=(after-before);
  req(result!=wire::Result::Retired,"L4 source retired while holding atlas");
  if(result!=wire::Result::Frame||!converted)return -1;
  guard(true);req(currentEpoch()==slot.epoch,"L4 converted frame retired");return 0;
 }
 int latest(bool discard=false){guard(true);if(l4Source)return latestL4(discard);int best=-1;for(uint32_t i=0;i<kSlots;i++){auto& sl=slots[i];req(!sl.held&&!sl.inFlight,"unexpected held slot");HRESULT r=sl.key->AcquireSync(1,0);if(r==WAIT_TIMEOUT)continue;if(r!=S_OK){abandoned=true;hrFailure(r,"keyed consumer acquire failed");}sl.held=true;checkPowerFence();auto& m=st->slots[i];sl.seq=Load64(&m.seq);sl.epoch=Load64(&m.epoch);sl.qpc=Load64(&m.frameQpc);
   if(sl.epoch!=epoch||sl.seq<=lastSeq||sl.qpc<=0){release(sl);++skipped;continue;}if(best>=0){if(sl.seq<=slots[best].seq){release(sl);++skipped;continue;}release(slots[best]);++skipped;}best=static_cast<int>(i);}
  return best;}
 bool send(const char* p,size_t n,LONG64 auEpoch,LONG64 frameQpc,vrfusion_native::pressure::WriteSample* sample=nullptr){
#ifdef VRFUSION_H2_SELECTED_ADB
  if(selectedSender){guard(true);req(Load64(&st->epoch)==auEpoch,"H2 source epoch retired");
    bool ageRejected=false;
    const auto sourceAge=[&](){const auto observed=vrfusion_native::ClassifySourceAge(frameQpc,ticks(),qpf.QuadPart);
     ageRejected|=observed!=vrfusion_native::FrameAge::Fresh;return observed;};
    const auto initial=sourceAge();
    if(initial!=vrfusion_native::FrameAge::Fresh){ageDrops.Note(static_cast<uint64_t>(auEpoch),true);
     if(initial==vrfusion_native::FrameAge::Invalid)selectedSender->Stop();return false;}
    const bool delivered=selectedSender->SendAu(reinterpret_cast<const uint8_t*>(p),n,sourceAge);
    if(ageRejected)ageDrops.Note(static_cast<uint64_t>(auEpoch),true);
    return delivered;}
#endif
  return sendTcp(p,n,auEpoch,frameQpc,Clock::now,::send,::setsockopt,sample);
 }
 template<class Now,class Write,class SetOption=decltype(&::setsockopt)>
 bool sendTcp(const char* p,size_t n,LONG64 auEpoch,LONG64 frameQpc,Now clockNow,Write writeBytes,SetOption setOption=::setsockopt,
              vrfusion_native::pressure::WriteSample* sample=nullptr){
  // One absolute budget for the entire AU, not a fresh 500 ms per chunk.
  // A partial AU is never resumed on the same connection after a timeout.
  const auto start=clockNow();
  const auto sendDeadline=start+std::chrono::milliseconds(kNativeAuSendBudgetMs);
  Clock::duration writing{};
  bool began=false;
  for(;;){
   guard(true);
   if(currentEpoch()!=auEpoch){
    if(began&&n)throw std::runtime_error("epoch changed mid-TCP access unit; restart transport");
    return false;
   }
   checkScalePeer(auEpoch);
   const auto now=clockNow();
   if(now>=sendDeadline)throw TransportFailure("TCP send failed/timeout","send",WSAETIMEDOUT);
   // The final write can block too. Only commit a still-current AU after
   // these checks. Bytes already accepted by TCP cannot be retracted.
   if(!n){
    if(sample){
     using namespace std::chrono;
     *sample={duration_cast<microseconds>(start.time_since_epoch()).count(),
              duration_cast<microseconds>(now.time_since_epoch()).count(),duration_cast<microseconds>(writing).count()};
    }
    return true;
   }
   const DWORD remaining=static_cast<DWORD>(std::chrono::ceil<std::chrono::milliseconds>(sendDeadline-now).count());
   if(remaining!=tcp.sendTimeoutMs){
    if(setOption(tcp.s,SOL_SOCKET,SO_SNDTIMEO,reinterpret_cast<const char*>(&remaining),sizeof(remaining))!=0)
     throw TransportFailure("TCP send failed/timeout","send",WSAGetLastError());
    tcp.sendTimeoutMs=remaining;
    // Setting an option can consume time or outlive the source/peer.
    // Revalidate the original deadline and ownership before any write.
    continue;
   }
   // Do not start a stale AU after guard or socket-option work consumed its
   // budget. After any byte enters TCP, finish or fail the original transport.
   if(!began&&vrfusion_native::ClassifySourceAge(frameQpc,ticks(),qpf.QuadPart)!=vrfusion_native::FrameAge::Fresh){ageDrops.Note(static_cast<uint64_t>(auEpoch),true);return false;}
   const auto beforeWrite=sample?clockNow():Clock::time_point{};
   if(sample&&beforeWrite>=sendDeadline)throw TransportFailure("TCP send failed/timeout","send",WSAETIMEDOUT);
   const int got=writeBytes(tcp.s,p,static_cast<int>(std::min(n,size_t(65536))),0);
   if(got<=0)throw TransportFailure("TCP send failed/timeout",got==0?"closed":"send",got==0?0:WSAGetLastError());
   if(sample)writing+=clockNow()-beforeWrite;
   began=true;p+=got;n-=static_cast<size_t>(got);
  }
 }
 vrfusion_native::sdr_luma_contrast::FrameEvidence checkContrastFrame(const SlotIn& sl,vrfusion_native::sdr_luma_contrast::Stage stage){
  using namespace vrfusion_native::sdr_luma_contrast;
  guard(true);const auto now=ticks();
  FrameEvidence e{st->generation,static_cast<uint64_t>(sl.epoch),static_cast<uint64_t>(Load64(&st->epoch)),
   static_cast<uint64_t>(sl.seq),static_cast<uint64_t>(lastSeq),claimed&&active&&alive(true),
   sl.held,sl.mapped!=nullptr,sl.inFlight,sl.qpc>0&&sl.qpc<=now&&qpf.QuadPart>0&&(now-sl.qpc)*1000.0/qpf.QuadPart<=100};
  req(contrast&&sl.epoch>0&&sl.seq>0&&lastSeq>=0&&contrast->Current(e,stage),"SDR contrast frame ownership lost");
  guard(true);req(Load64(&st->epoch)==sl.epoch,"SDR contrast epoch changed");
  return e;
 }
 vrfusion_native::StreamProfile pressureProfile() const {
  req(PressureAllowed(a)&&!scale&&!l4Source&&!converter&&!contrast&&inputFormat==NV_ENC_BUFFER_FORMAT_ABGR,
      "pressure bitrate mode changed");
#ifdef VRFUSION_H2_SELECTED_ADB
  req(!selectedSender,"pressure bitrate requires plain TCP");
#endif
  const auto luid=(static_cast<uint64_t>(static_cast<uint32_t>(producerAdapter.high))<<32)|producerAdapter.low;
  return {a.codec==L"h264"?vrfusion_native::VideoCodecKind::H264:vrfusion_native::VideoCodecKind::Hevc,
          vrfusion_native::HdrModeKind::Off,EncodeWidth(),EncodeHeight(),a.fps,static_cast<uint32_t>(a.bitrate),
          luid,gen,static_cast<uint64_t>(epoch)};
 }
 void configureGop(NV_ENC_CONFIG& cfg){
  if(a.gopMode!=vrfusion_native::gop::Mode::Off){
   req(GopAllowed(a)&&!scale&&!l4Source&&EncodeWidth()==kWidth&&EncodeHeight()==kHeight,
       "GOP recovery incompatible encoder");
#ifdef VRFUSION_H2_SELECTED_ADB
   req(!selectedSender,"GOP recovery requires plain TCP");
#endif
   gop=std::make_unique<vrfusion_native::gop::Recovery>(gen);
  }
  cfg.gopLength=vrfusion_native::gop::Frames(a.gopMode,a.fps);
  cfg.frameIntervalP=1;
  if(a.codec==L"h264")cfg.encodeCodecConfig.h264Config.idrPeriod=cfg.gopLength;
  else cfg.encodeCodecConfig.hevcConfig.idrPeriod=cfg.gopLength;
 }
 void reportGop(){
  if(!gop||!claimed||!active||epoch<=0||(epoch&1)||!alive(true)||currentEpoch()!=epoch)return;
  const auto report=gop->Take(gen,static_cast<uint64_t>(epoch));
  if(!report||!alive(true)||currentEpoch()!=epoch)return;
  std::cout<<"GPU_NATIVE_GOP_V1 mode="<<(a.gopMode==vrfusion_native::gop::Mode::Long?"long":"baseline")
           <<" gop_frames="<<vrfusion_native::gop::Frames(a.gopMode,a.fps)
           <<" epoch="<<epoch<<" last_seq="<<report->lastSeq<<" n="<<report->count
           <<" nvenc_idr="<<report->encoderIdrs<<" idle_idr="<<report->idleIdrs
           <<" au_p95_bytes="<<report->p95Bytes<<" au_p99_bytes="<<report->p99Bytes
           <<" local_age_n="<<report->ages<<" local_age_p95_us="<<report->p95AgeUs
           <<" local_age_p99_us="<<report->p99AgeUs<<" END_GOP\n"<<std::flush;
 }
 void preparePressure(const NV_ENC_INITIALIZE_PARAMS& init){
  if(!a.pressureBitrate)return;
  const auto profile=pressureProfile();
  if(!vrfusion_native::pressure::Supported(api,enc,init.encodeGUID)){
   std::cout<<"GPU_NATIVE_PRESSURE_V1 status=unsupported bitrate="<<a.bitrate<<"\n"<<std::flush;
   return;
  }
  pressure=std::make_unique<vrfusion_native::pressure::Transition>(init,profile,a.pressureBitrate,enc,producer,pid);
  std::cout<<"GPU_NATIVE_PRESSURE_V1 status=armed bitrate="<<a.bitrate<<" target="<<pressure->Target()<<"\n"<<std::flush;
 }
 void checkPressurePending(LONG64 observedEpoch) const {
  if(!pressure||!pressure->Pending())return;
  const auto now=Clock::now();
  req(observedEpoch>0&&static_cast<uint64_t>(observedEpoch)==pressure->Epoch(),
      "pressure bitrate pending IDR lost epoch; restart consumer");
  // Includes the synchronous driver call. We cannot interrupt NVENC, but
  // neither a late return nor a late TCP completion can confirm a change.
  req(now>=pressureStarted&&now-pressureStarted<std::chrono::seconds(1),
      "pressure bitrate IDR deadline exceeded; restart consumer");
 }
 void checkPressureOwner(LONG64 auEpoch){
  guard(true);
  checkPressurePending(auEpoch);
  req(claimed&&active&&st&&st->width==kWidth&&st->height==kHeight&&st->format==kFormat&&
      epoch==auEpoch&&currentEpoch()==auEpoch&&pressure->Target()==a.pressureBitrate&&
      pressure->Matches(pressureProfile(),enc,producer,pid),
      "pressure bitrate ownership changed; restart consumer");
  req(!locked&&!abandoned,"pressure bitrate outstanding bitstream");
  for(const auto& sl:slots)req(!sl.held&&!sl.inFlight&&!sl.mapped,"pressure bitrate outstanding surface");
 }
 // Only a fully validated AU whose last TCP write passed the original
 // deadline and ownership checks reaches this boundary. No slot is held.
 void commitSent(LONG64 auEpoch,bool forceIdr,const vrfusion_native::pressure::WriteSample& sample){
  const auto scene=static_cast<uint64_t>(auEpoch);
  const auto seq=static_cast<uint64_t>(lastSeq);
  if(pressure&&pressure->Pending()){
   checkPressureOwner(auEpoch);
   pressure->Confirm(scene,seq,forceIdr);
   epochs.Commit(scene);
   a.bitrate=static_cast<int>(pressure->Target());
   pressure.reset();
   std::cout<<"GPU_NATIVE_PRESSURE_V1 status=local_idr_sent epoch="<<scene<<" bitrate="<<a.bitrate<<"\n"<<std::flush;
   return;
  }
  epochs.Commit(scene);
  if(!pressure||currentEpoch()!=auEpoch||!pressure->Trigger(scene,seq,sample))return;
  checkPressureOwner(auEpoch);
  pressureStarted=Clock::now();
  pressure->Apply(api.nvEncReconfigureEncoder);
  checkPressureOwner(auEpoch);
  epochs.DiscardEncoded(); // every stale or unsent candidate still owes a fresh IDR
  sceneRate.SetEpoch(scene,GetTickCount64()); // do not mix the two targets in a rate receipt
  std::cout<<"GPU_NATIVE_PRESSURE_V1 status=pending_idr epoch="<<scene<<" target="<<pressure->Target()<<"\n"<<std::flush;
 }
 // Compact GPU metadata readback owns the same current source/consumer
 // as encode. While a staging Map is busy, keep the claim heartbeat alive
 // and observe cancellation/power instead of blocking inside Map. An epoch
 // change alone still follows the existing finish-and-discard path.
 template<class Analysis>
 auto readCurrentMetadata(Analysis& analysis){
  try{return analysis.Readback(ctx.Get(),[this]{guard(true);},[this]{pollWait.OneMs();});}
  catch(...){
   // The GPU may still read our keyed producer texture, or NVENC may have
   // accepted it already (DOVI). Never recycle this generation after an
   // uncertain readback, including Stop which bypasses the generic catch.
   abandoned=true;throw;
  }
 }
 bool encode(SlotIn& sl){
  return encodeAndSend(sl,[this](const char* data,size_t n,LONG64 e,LONG64 qpc,vrfusion_native::pressure::WriteSample* sample){
   return send(data,n,e,qpc,sample);
  });
 }
 template<class Deliver,class Now=decltype(&Clock::now)>
 bool encodeAndSend(SlotIn& sl,Deliver deliver,Now clockNow=Clock::now){
  guard(true);const LONG64 auEpoch=sl.epoch;
  if(currentEpoch()!=auEpoch){lastSeq=sl.seq;release(sl);++skipped;return false;}
  const auto capture=clockNow();const auto tickNow=ticks();const auto sourceState=vrfusion_native::ClassifySourceAge(sl.qpc,tickNow,qpf.QuadPart);req(sourceState!=vrfusion_native::FrameAge::Invalid,"invalid source timestamp");const double sourceAge=(tickNow-sl.qpc)*1000.0/qpf.QuadPart;
  if(sourceState==vrfusion_native::FrameAge::Expired){ageDrops.Note(static_cast<uint64_t>(auEpoch),false);release(sl);++skipped;lastSeq=sl.seq;return false;}
  if(gop)req(claimed&&active&&epoch==auEpoch&&sl.seq>lastSeq&&gop->Bind(gen,static_cast<uint64_t>(auEpoch)),
             "GOP recovery source changed");
  const bool idleIdr=gop&&gop->Idle(capture);
  const bool forceIdr=idleIdr||epochs.NeedsIdr(static_cast<uint64_t>(auEpoch));
  vrfusion_native::hdr10plus::Payload dynamicPayload{};
  if(dynamicAnalysis)dynamicAnalysis->Dispatch(ctx.Get(),sl.sourceView.Get(),static_cast<uint64_t>(sl.seq));
  if(doviAnalysis)doviAnalysis->Dispatch(ctx.Get(),sl.sourceView.Get(),static_cast<uint64_t>(sl.seq));
  if(converter&&!l4Source){const auto mode=(a.hdr==L"hdr10"||a.hdr==L"hdr10plus"||a.hdr==L"dovi_p81")?vrfusion_native::HdrTransfer::PQ:(a.hdr==L"hlg"?vrfusion_native::HdrTransfer::HLG:vrfusion_native::HdrTransfer::SDR10);converter->Convert(ctx.Get(),sl.sourceView.Get(),sl.converted,mode);ctx->Flush();}
  if(dynamicAnalysis){const auto measured=readCurrentMetadata(*dynamicAnalysis);const auto stats=vrfusion_native::hdr10plus::ReduceSampled(measured.histogram,measured.maxScl,measured.sumMaxQ6,measured.count,(kWidth/12)*(kHeight/12));dynamicPayload=vrfusion_native::hdr10plus::SerializeT35(stats);}
  if(sl.scaled){
   const auto evidence=checkScaleFrame(sl,vrfusion_native::downscale::ScaleStage::Dispatch);
   req(sl.scaled->Dispatch(ctx.Get(),scale->Input(),evidence),"downscale dispatch rejected");
   // Until encode completion, any failing map/submit must abandon the generation
   // rather than return the keyed source while compute may still read it.
   abandoned=true;ctx->Flush();
  }
  if(contrast){
   const auto evidence=checkContrastFrame(sl,vrfusion_native::sdr_luma_contrast::Stage::Dispatch);
   // A dispatch or copy may still read the keyed texture if map or submit
   // fails. Only real encoder completion permits returning the key again.
   abandoned=true;
   req(contrast->Dispatch(ctx.Get(),sl.contrastSurface,evidence),"SDR contrast dispatch rejected");
   ctx->Flush();
  }
  vrfusion_native::DoviRpu::Result rpu{};
  NV_ENC_MAP_INPUT_RESOURCE map{};map.version=NV_ENC_MAP_INPUT_RESOURCE_VER;map.registeredResource=sl.reg;check(api.nvEncMapInputResource(enc,&map),"map frame");sl.mapped=map.mappedResource;req(map.mappedBufferFmt==inputFormat,"mapped format mismatch");
  NV_ENC_PIC_PARAMS p{};p.version=NV_ENC_PIC_PARAMS_VER;p.inputBuffer=sl.mapped;p.bufferFmt=inputFormat;p.inputWidth=EncodeWidth();p.inputHeight=EncodeHeight();p.outputBitstream=bitstream;p.completionEvent=event;p.pictureStruct=NV_ENC_PIC_STRUCT_FRAME;p.inputTimeStamp=static_cast<uint64_t>(sl.seq);p.inputDuration=1;p.frameIdx=static_cast<uint32_t>(sl.seq);
  // SDR-derived PQ, nominal 203-nit mastering envelope. Static values
  // are conservative transform bounds, not measurements of hardware/source HDR.
  MASTERING_DISPLAY_INFO mastering{{8500,39850},{6550,2300},{35400,14600},{15635,16450},2030000,1};
  CONTENT_LIGHT_LEVEL light{203,203};
  if(a.hdr==L"dovi_p81"){mastering.maxLuma=10000000;light={0,0};}
  if(a.hdr==L"hdr10"||a.hdr==L"hdr10plus"||a.hdr==L"dovi_p81"){p.codecPicParams.hevcPicParams.pMasteringDisplay=&mastering;p.codecPicParams.hevcPicParams.pMaxCll=&light;}
  NV_ENC_SEI_PAYLOAD dynamicSei{};
  if(dynamicAnalysis){dynamicSei.payloadType=4;dynamicSei.payloadSize=static_cast<uint32_t>(dynamicPayload.size());dynamicSei.payload=dynamicPayload.data();p.codecPicParams.hevcPicParams.seiPayloadArrayCnt=1;p.codecPicParams.hevcPicParams.seiPayloadArray=&dynamicSei;}
  if(forceIdr)p.encodePicFlags=NV_ENC_PIC_FLAG_FORCEIDR|NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
  if(sl.scaled)checkScaleFrame(sl,vrfusion_native::downscale::ScaleStage::Submit);
  if(contrast)checkContrastFrame(sl,vrfusion_native::sdr_luma_contrast::Stage::Submit);
  if(a.centerQp){
   guard(true);
   const auto now=ticks();
   const bool ownsHeld=claimed&&active&&alive(true)&&sl.held&&sl.mapped&&!sl.inFlight&&
      sl.epoch>0&&sl.seq>lastSeq&&sl.qpc>0&&sl.qpc<=now&&qpf.QuadPart>0&&
      (now-sl.qpc)*1000.0/qpf.QuadPart<=100&&Load64(&st->epoch)==sl.epoch;
   req(vrfusion_native::qp_preview::BuildHeld(centerGeometry,producer,gen,static_cast<uint32_t>(&sl-slots.data()),
       sl.seq,sl.epoch,sl.qpc,ownsHeld,sl.centerMap),"center QP current frame evidence refused");
   guard(true);req(Load64(&st->epoch)==sl.epoch,"center QP epoch changed");
   p.qpDeltaMap=sl.centerMap.data();p.qpDeltaMapSize=static_cast<uint32_t>(sl.centerMap.size());
  }
  if(l4Source){guard(true);req(currentEpoch()==auEpoch,"L4 frame retired before encode");}
  const auto code=api.nvEncEncodePicture(enc,&p);if(code!=NV_ENC_SUCCESS){check(code,"encode picture");}sl.inFlight=true;
  if(doviAnalysis){try{const auto luma=readCurrentMetadata(*doviAnalysis);rpu=doviRpu->Generate(luma.minNits,luma.maxNits,luma.meanNits);if(rpu.stats.normalized)++doviNormalized;if(doviLoggedEpoch!=static_cast<uint64_t>(auEpoch)){doviLoggedEpoch=static_cast<uint64_t>(auEpoch);const auto& stt=rpu.stats;std::cout<<"GPU_NATIVE_DOVI_L1 epoch="<<auEpoch<<" measured="<<stt.measured_min<<","<<stt.measured_max<<","<<stt.measured_avg<<" encoded="<<stt.encoded_min<<","<<stt.encoded_max<<","<<stt.encoded_avg<<" normalized="<<stt.normalized<<" samples="<<luma.samples<<"\n"<<std::flush;}}catch(...){if(!abandoned){if(WaitForSingleObject(event,1000)==WAIT_OBJECT_0)sl.inFlight=false;else abandoned=true;}throw;}}
  const auto until=Clock::now()+std::chrono::seconds(1);bool stale=false;
  for(;;){checkPowerFence();DWORD r=WaitForSingleObject(event,5);checkPowerFence();if(r==WAIT_OBJECT_0)break;if(r!=WAIT_TIMEOUT||Clock::now()>=until){abandoned=true;throw std::runtime_error("NVENC completion timeout; abandon generation");}
   if(!alive(true)||currentEpoch()!=auEpoch||cancelled()||(a.seconds&&Clock::now()>=deadline))stale=true;
   if(alive(true))heartbeat();}
  sl.inFlight=false;
  if(sl.scaled||contrast)abandoned=false; // encoder completion owns the private surface fence
  NV_ENC_LOCK_BITSTREAM lock{};lock.version=NV_ENC_LOCK_BITSTREAM_VER;lock.outputBitstream=bitstream;lock.doNotWait=1;check(api.nvEncLockBitstream(enc,&lock),"lock bitstream");locked=true;const auto encodeDoneQpc=ticks();
  req(lock.outputTimeStamp==static_cast<uint64_t>(sl.seq)&&lock.pictureType!=NV_ENC_PIC_TYPE_B&&lock.bitstreamBufferPtr&&lock.bitstreamSizeInBytes>=5&&lock.bitstreamSizeInBytes<=8*1024*1024,"bad encoded frame identity");
  req(a.codec==L"h264"?vrfusion_native::ValidH264Au(static_cast<const uint8_t*>(lock.bitstreamBufferPtr),lock.bitstreamSizeInBytes,forceIdr):vrfusion_native::ValidAu(static_cast<const uint8_t*>(lock.bitstreamBufferPtr),lock.bitstreamSizeInBytes,forceIdr),"invalid codec AU or missing epoch parameter sets/IDR");
  if(dynamicAnalysis)req(vrfusion_native::hdr10plus::HasExactT35(static_cast<const uint8_t*>(lock.bitstreamBufferPtr),lock.bitstreamSizeInBytes,dynamicPayload),"HDR10+ NVENC missing/mismatched per-picture T.35");
  // Only compressed pixels and compact per-frame statistics enter CPU RAM. Free producer surface before TCP send.
  packet.assign(static_cast<const char*>(lock.bitstreamBufferPtr),static_cast<const char*>(lock.bitstreamBufferPtr)+lock.bitstreamSizeInBytes);
  if(doviRpu)vrfusion_native::DoviRpu::Append(packet,rpu,forceIdr);
  checkPowerFence();
  check(api.nvEncUnlockBitstream(enc,bitstream),"unlock output");locked=false;check(api.nvEncUnmapInputResource(enc,sl.mapped),"unmap frame");sl.mapped=nullptr;release(sl);lastSeq=sl.seq;
  guard(true);if(stale||currentEpoch()!=auEpoch){epochs.DiscardEncoded();++skipped;return false;}
  if(vrfusion_native::ClassifySourceAge(sl.qpc,ticks(),qpf.QuadPart)!=vrfusion_native::FrameAge::Fresh){ageDrops.Note(static_cast<uint64_t>(auEpoch),true);epochs.DiscardEncoded();++skipped;return false;}
  if(pressure&&pressure->Pending()){
   checkPressureOwner(auEpoch);
   req(forceIdr,"pressure bitrate requires IDR before send");
  }
  vrfusion_native::pressure::WriteSample sample{};
  if(!deliver(packet.data(),packet.size(),auEpoch,sl.qpc,pressure&&pressure->Observing()?&sample:nullptr)){epochs.DiscardEncoded();++skipped;return false;}
  if(gop&&!(auEpoch&1)){
   const auto done=clockNow();
   const auto ageUs=vrfusion_telemetry::QpcDeltaUs(sl.qpc,ticks(),qpf.QuadPart);
   guard(true);
   if(currentEpoch()!=auEpoch){epochs.DiscardEncoded();++skipped;return false;}
   req(claimed&&active&&gop->Complete(gen,static_cast<uint64_t>(auEpoch),static_cast<uint64_t>(sl.seq),
       done,packet.size(),ageUs,lock.pictureType==NV_ENC_PIC_TYPE_IDR,idleIdr),"GOP recovery completion invalid");
  }
  if(currentEpoch()==auEpoch)sceneRate.Completed(static_cast<uint64_t>(auEpoch),packet.size());
#ifdef VRFUSION_TEST_RECONFIGURE
  if(testPending){req(forceIdr&&auEpoch==testEpoch&&Load64(&st->epoch)==testEpoch,"test reconfigure first AU not current IDR");testPending=false;
   std::cout<<"GPU_NATIVE_TEST_RECONFIGURED epoch="<<auEpoch<<" before="<<testBefore<<" bitrate="<<a.bitrate<<" idr=1\n"<<std::flush;}
#endif
#ifdef VRFUSION_TEST_DOWNSCALE
  if(a.testDownscaleEye&&forceIdr)std::cout<<"GPU_NATIVE_TEST_DOWNSCALE epoch="<<auEpoch<<" width="<<EncodeWidth()<<" height="<<EncodeHeight()<<" before="<<sent<<" idr=1\n"<<std::flush;
#endif
  if(contrast&&!contrastReported&&!(auEpoch&1)){
    contrastReported=true;std::cout<<"GPU_NATIVE_SDR_CONTRAST_ACTIVE percent="<<a.contrastPercent<<"\n"<<std::flush;
  }
  if(a.centerQp&&!centerQpReported&&!(auEpoch&1)){centerQpReported=true;std::cout<<"GPU_NATIVE_CENTER_QP_ACTIVE\n"<<std::flush;}
  const vrfusion_telemetry::FrameKey key{gen,static_cast<uint64_t>(auEpoch),static_cast<uint64_t>(sl.seq)};const vrfusion_telemetry::FrameTimings timings{qpf.QuadPart,sl.qpc,tickNow,encodeDoneQpc,ticks()};frameTelemetry.Observe(key,timings);sceneStages.Observe(key,timings);bytes+=packet.size();++sent;lag.push(ms(clockNow()-capture));age.push(sourceAge+ms(clockNow()-capture));
  commitSent(auEpoch,forceIdr,sample);
  return true;
 }
 static const char* VramPressureName(vrfusion_native::VramPressure p) noexcept {
  switch(p){
   case vrfusion_native::VramPressure::Normal:return "normal";
   case vrfusion_native::VramPressure::Elevated:return "elevated";
   case vrfusion_native::VramPressure::High:return "high";
   case vrfusion_native::VramPressure::OverBudget:return "over_budget";
   default:return "unknown";
  }
 }
 void reportVramAdvisory(){
  // Advisory-only DXGI 1.4 local VRAM budget telemetry (T3); never mutates codec, HDR, scale, or network.
  // Snapshot the actual native ownership and epoch before the observation;
  // never relabel an old pipe line with the launcher's later epoch.
  const LONG64 observedEpoch=epoch;
  if(observedEpoch<=0||vramSeq==UINT64_MAX||cancelled()||!alive(true)||currentEpoch()!=observedEpoch)return;
  vrfusion_native::VramSample sample{};sample.epoch=static_cast<uint64_t>(observedEpoch);sample.timestampMs=GetTickCount64();
  if(!sample.timestampMs)return;
  DXGI_QUERY_VIDEO_MEMORY_INFO info{};
  if(adapter3&&SUCCEEDED(adapter3->QueryVideoMemoryInfo(0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&info))){
   sample.budgetBytes=info.Budget;sample.currentUsageBytes=info.CurrentUsage;
   sample.status=info.Budget>0?vrfusion_native::VramQueryStatus::Ok:vrfusion_native::VramQueryStatus::Invalid;
  }else{sample.status=vrfusion_native::VramQueryStatus::Unavailable;}
  if(cancelled()||!alive(true)||currentEpoch()!=observedEpoch)return;
  auto candidate=vramGuard;
  const auto adv=candidate.Observe(sample);
  if(cancelled()||!alive(true)||currentEpoch()!=observedEpoch)return;
  vramGuard=candidate;
  std::cout<<"GPU_NATIVE_VRAM_V2 "<<std::hex<<gen<<std::dec<<" "<<observedEpoch<<" "<<++vramSeq<<" "<<sample.timestampMs<<" "<<VramPressureName(adv.pressure)<<" "<<adv.usagePermille<<" "<<adv.budgetShrinkPermille<<" "<<(adv.suggestLowerRenderScale?1:0)<<" "<<(adv.suppressAutoNetworkBlame?1:0)<<" END_VRAM\n"<<std::flush;
 }
#ifdef VRFUSION_TEST_RECONFIGURE
 void TestReconfigure(){
  if(!a.testBitrate||testIssued||sent<60)return;
  guard(true);req(testEpoch>0&&!(testEpoch&1)&&epoch==testEpoch&&Load64(&st->epoch)==testEpoch,"test reconfigure epoch changed");
  req(!locked&&!abandoned,"test reconfigure outstanding bitstream");for(const auto& sl:slots)req(!sl.held&&!sl.inFlight&&!sl.mapped,"test reconfigure outstanding surface");
  NV_ENC_CONFIG candidate=testCfg;
  candidate.rcParams.averageBitRate=static_cast<uint32_t>(a.testBitrate)*1000000;candidate.rcParams.maxBitRate=candidate.rcParams.averageBitRate;
  const uint32_t vbv=vrfusion_native::VbvBits(candidate.rcParams.averageBitRate,a.fps);candidate.rcParams.vbvBufferSize=vbv;candidate.rcParams.vbvInitialDelay=vbv;
  NV_ENC_RECONFIGURE_PARAMS change{};change.version=NV_ENC_RECONFIGURE_PARAMS_VER;change.reInitEncodeParams=testInit;change.reInitEncodeParams.encodeConfig=&candidate;change.resetEncoder=1;change.forceIDR=1;
  check(api.nvEncReconfigureEncoder(enc,&change),"test dynamic bitrate reconfigure");
  guard(true);req(Load64(&st->epoch)==testEpoch,"test reconfigure ownership changed");
  testCfg=candidate;testInit.encodeConfig=&testCfg;a.bitrate=a.testBitrate;testIssued=true;testPending=true;testBefore=sent;epochs.DiscardEncoded();
 }
#endif
 void runCore(){if(cancelled())throw Stop();
  if(a.gopMode!=vrfusion_native::gop::Mode::Off)req(GopAllowed(a),"GOP recovery incompatible explicit session");
  if(a.pressureBitrate)req(PressureAllowed(a),"pressure bitrate incompatible explicit session");
  if(a.l4Producer.pid)req(L4Allowed(a),"L4 incompatible explicit session");attach();guard(false);
#ifdef VRFUSION_H2_SELECTED_ADB
  prepareSelectedPreview();
  configureSelectedH2();
#endif
  configureScale();initEncoder();guard(false);
  if(scale)checkScalePeer(Load64(&st->epoch));
#ifdef VRFUSION_H2_SELECTED_ADB
  if(!selectedSender)tcp.connectTo(a);
#else
  tcp.connectTo(a);
#endif
  claim();
#ifdef VRFUSION_TEST_RECONFIGURE
  testEpoch=epoch;
#endif
  auto next=Clock::now();auto lastFresh=next;auto reportAt=next;const auto interval=std::chrono::nanoseconds(static_cast<int64_t>(std::llround(1e9/a.fps)));uint64_t sceneWindow=0;
  try{while(true){guard(true);auto now=Clock::now();const LONG64 e=currentEpoch();req(e>0,"invalid epoch");if(e!=epoch){epoch=e;sceneStages.SetEpoch(static_cast<uint64_t>(e));ageDrops.SetEpoch(static_cast<uint64_t>(e));sceneRate.SetEpoch(static_cast<uint64_t>(e),GetTickCount64());lastFresh=next=now;sceneWindow=0;reportAt=now;std::cout<<"GPU_NATIVE_EPOCH epoch="<<epoch<<" black="<<(epoch&1)<<"\n"<<std::flush;}
    checkPressurePending(epoch);
    // Odd epochs contain GPU black from the producer at 10 fps; do not artificially sleep before clearing the screen.
    if((epoch&1)==0&&a.fps<120.0&&now<next){
      // A low-rate reader must still return ready slots so the 120-Hz producer
      // cannot fill the four-slot ring and retain only ancient frames. Preserve
      // a short window before the next deadline, then select the freshest.
      if(next-now>std::chrono::milliseconds(20)){const int drop=latest(true);if(drop>=0){release(slots[drop]);++skipped;}}
      pollWait.OneMs();continue;}
#ifdef VRFUSION_TEST_RECONFIGURE
    if(a.testBitrate&&epoch!=testEpoch)throw std::runtime_error("test reconfigure fixture epoch changed");
    TestReconfigure();
#endif
#ifdef VRFUSION_H2_SELECTED_ADB
    // Wait for bounded startup VISIBLE before taking a keyed texture.
    if(selectedSender)req(selectedSender->AllowEncode(),"H2 selected video lease retired");
    if(selectedSender&&!selectedVisibleReported&&selectedSender->State()==vrfusion_native::h2::Phase::Visible){
      selectedVisibleReported=true;std::cout<<"GPU_H2_VISIBLE\n"<<std::flush;
    }
#endif
    int i=latest();if(i<0){if(now-lastFresh>std::chrono::milliseconds(1000))throw std::runtime_error("no fresh GPU frame for 1000 ms");pollWait.OneMs();}
    else{const bool scene=(slots[i].epoch&1)==0;const bool encoded=encode(slots[i]);if(encoded){lastFresh=now;if(scene&&currentEpoch()==epoch)++sceneWindow;}else if(now-lastFresh>std::chrono::milliseconds(1000))throw std::runtime_error("only stale GPU frames for 1000 ms");
      if(encoded&&(epoch&1)==0&&a.fps<120.0){next+=interval;if(next<=now)next=now+interval;}}
    const auto reportNow=Clock::now();if(reportNow-reportAt>=std::chrono::seconds(1)){double sceneFps=(epoch&1)?0.0:sceneWindow/std::chrono::duration<double>(reportNow-reportAt).count();std::cout<<"GPU_NATIVE_PROGRESS frames="<<sent<<" fps="<<sceneFps<<" skipped="<<skipped<<" ringDrops="<<ringDrops()<<" black="<<(epoch&1)<<"\n"<<std::flush;reportVramAdvisory();
     const auto rateTick=GetTickCount64();
     reportGop();
     if(currentEpoch()==epoch){
      const auto rate=sceneRate.Drain(static_cast<uint64_t>(epoch),rateTick);
      if(rate&&rateSeq!=UINT64_MAX&&currentEpoch()==epoch){std::cout<<"GPU_NATIVE_RATE_V1 "<<std::hex<<gen<<std::dec<<" "<<epoch<<" "<<++rateSeq<<" "<<rateTick<<" "<<rate->durationMs<<" "<<rate->count<<" "<<rate->bytes<<" END_RATE\n"<<std::flush;}
     }
     if(!(epoch&1)&&currentEpoch()==epoch&&ageDrops.epoch==static_cast<uint64_t>(epoch)){std::cout<<"GPU_NATIVE_AGE_DROPS_V1 "<<std::hex<<gen<<std::dec<<" "<<epoch<<" "<<++ageDropSeq<<" "<<GetTickCount64()<<" "<<ageDrops.beforeEncode<<" "<<ageDrops.beforeSend<<" END_DROPS\n"<<std::flush;}const auto stage=sceneStages.Drain();if(stage.count&&!(epoch&1)&&stage.epoch==static_cast<uint64_t>(epoch)&&currentEpoch()==epoch){std::cout<<"GPU_NATIVE_STAGE_V1 "<<std::hex<<stage.generation<<std::dec<<" "<<stage.epoch<<" "<<stage.seq<<" "<<stage.count<<" "<<GetTickCount64()<<" "<<stage.src<<" "<<stage.enc<<" "<<stage.snd<<" "<<stage.total<<"\n"<<std::flush;}reportAt=reportNow;sceneWindow=0;}
   }}catch(const Stop&){
    if(pressure&&pressure->Pending())std::cout<<"GPU_NATIVE_PRESSURE_V1 status=stopped_before_confirmation\n"<<std::flush;
   }
  const double elapsed=std::chrono::duration<double>(Clock::now()-started).count();
  reportGop();
  writeResult(std::cout,elapsed);
 }
 void writeResult(std::ostream& out,double elapsed) const {
  const double fps=elapsed>0.0?sent/elapsed:0.0;
  out<<std::fixed<<std::setprecision(3)<<"GPU_NATIVE_RESULT frames="<<sent<<" fps="<<fps<<" skipped="<<skipped<<" bytes="<<bytes<<" encode_send_avg_ms="<<lag.mean()<<" p95="<<lag.p95()<<" publication_to_send_avg_ms="<<age.mean()<<" p95="<<age.p95()<<" dovi_normalized="<<doviNormalized<<" src_p95_us="<<frameTelemetry.SourceAge().p95Us<<" enc_p95_us="<<frameTelemetry.Encode().p95Us<<" snd_p95_us="<<frameTelemetry.Send().p95Us<<" tot_p95_us="<<frameTelemetry.TotalPc().p95Us<<" corr_rej="<<frameTelemetry.Rejected()<<"\n"<<std::flush;
 }
 void run(){
  try{runCore();}
  catch(const Stop&){throw;}
  catch(const vrfusion_native::NativeDeviceLossError&){abandoned=true;throw;}
  catch(const vrfusion_native::NativePowerFenceError&){abandoned=true;throw;}
  catch(const vrfusion_native::AdapterAffinityError&){throw;}
  catch(const std::exception&){
   // Power-clock loss must stop the session, even if a different operation
   // failed before the next guard. A cancellation is handled separately.
   checkPowerFence();
   // A failed operation may have queued GPU work before returning an error.
   // Do not hand a potentially in-use source back to its producer.
   if(locked)abandoned=true;
   for(const auto& sl:slots)if(sl.held||sl.inFlight||sl.mapped)abandoned=true;
   if(observeOwnedDeviceLoss())throw vrfusion_native::NativeDeviceLossError();
   throw;
  }
 }
 ~Consumer(){
#ifdef VRFUSION_H2_SELECTED_ADB
  if(selectedSender){selectedSender->Stop();selectedSender.reset();}if(a.selectedH2){a.selectedH2->Close();a.selectedH2.reset();}
#endif
  // No slot may be returned before its encode completion. If hardware is stuck,
  // invalidate claim and leave the generation abandoned; producer stops on heartbeat/reader loss.
  if(l4Source){l4Source->Close();claimed=false;}
  else if(claimed){vrfusion_native::RetireOwnedClaim(st,gen,producer,static_cast<LONG>(pid));claimed=false;}
  if(enc){
   if(vrfusion_native::CheckNativePowerFence(powerFence)!=vrfusion_native::NativePowerObservation::Stable)abandoned=true;
   // Stop/cancellation can bypass the exception-based device loss observation.
   // Query the owned device before any per-resource cleanup, not just failures.
   (void)observeOwnedDeviceLoss();
   // If the generation is abandoned, destroy the encoder without any per-slot
   // return/unmap/unregister operations. Never clean up an in-flight surface.
   for(const auto& sl:slots)if(sl.inFlight)abandoned=true;
   if(!abandoned&&locked){if(api.nvEncUnlockBitstream(enc,bitstream)==NV_ENC_SUCCESS)locked=false;else abandoned=true;}
   if(!abandoned){for(auto& sl:slots){
    if(observeOwnedDeviceLoss())break;
    if(sl.mapped){if(api.nvEncUnmapInputResource(enc,sl.mapped)!=NV_ENC_SUCCESS){abandoned=true;break;}sl.mapped=nullptr;}
    if(sl.held){if(observeOwnedDeviceLoss()||!vrfusion_native::MayReturnNativeSlot(abandoned,sl.held,sl.mapped!=nullptr,sl.inFlight)){abandoned=true;break;}
     const HRESULT relHr=sl.key->ReleaseSync(0);if(relHr!=S_OK){std::cerr<<"GPU_NATIVE_CLEANUP_RELEASE_FAILED HRESULT="<<static_cast<unsigned>(relHr)<<"\n";abandoned=true;break;}sl.held=false;}
   }}
   // Removal can become visible during any successful NVENC teardown call.
   // Once observed, skip all remaining per-resource calls, even in this loop.
   const auto canClean=[&]{return !abandoned&&!observeOwnedDeviceLoss();};
   const auto unregisterEvent=[&](auto handle){
    NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=handle;
    api.nvEncUnregisterAsyncEvent(enc,&ev);
   };
   if(eventRegistered&&canClean())unregisterEvent(event);
   if(eosRegistered&&canClean())unregisterEvent(eos);
   if(bitstream&&canClean())api.nvEncDestroyBitstreamBuffer(enc,bitstream);
   for(auto& sl:slots)if(sl.reg){
    if(!canClean())break;
    api.nvEncUnregisterResource(enc,sl.reg);
   }
   api.nvEncDestroyEncoder(enc);}
  if(event)CloseHandle(event);if(eos)CloseHandle(eos);if(dll)FreeLibrary(dll);if(st)UnmapViewOfFile(st);if(mapping)CloseHandle(mapping);
 }
};
int wmain(int argc,wchar_t**argv){
 if(argc==2&&std::wstring(argv[1])==L"--native-center-qp-capabilities"){std::cout<<"GPU_NATIVE_CENTER_QP_CAPS:V1=1\n";return 0;}
 if(argc==2&&std::wstring(argv[1])==L"--native-sdr-contrast-capabilities"){
  std::cout<<"GPU_NATIVE_SDR_CONTRAST_CAPS:V1=1\n";return 0;
 }
 if(argc==2&&std::wstring(argv[1])==L"--native-h2-preview-capabilities"){
#ifdef VRFUSION_H2_SELECTED_ADB
  std::cout<<"GPU_NATIVE_H2_PREVIEW_CAPS:V1=1\n";return 0;
#else
  std::cout<<"GPU_NATIVE_H2_PREVIEW_CAPS:V1=0\n";return 0;
#endif
 }
 if((argc==2&&std::wstring(argv[1])==L"--native-dovi-capabilities")||(argc==4&&std::wstring(argv[1])==L"--dovi-config")){
  try{vrfusion_native::DoviRpu probe;if(argc==2){std::cout<<"GPU_NATIVE_DOVI_CAPS:P81=1\n";return 0;}
   size_t fEnd=0,bEnd=0;std::wstring f=argv[2],b=argv[3];const double fps=std::stod(f,&fEnd);const int bitrate=std::stoi(b,&bEnd);
   if(fEnd!=f.size()||bEnd!=b.size())throw std::invalid_argument("DOVI fps/bitrate");
   std::cout<<"GPU_NATIVE_DOVI_CONFIG:"<<vrfusion_native::DoviRecordHex(vrfusion_native::DoviP81Config(fps,bitrate))<<"\n";return 0;
  }catch(const std::exception&e){std::cerr<<"GPU_NATIVE_DOVI_UNAVAILABLE: "<<e.what()<<"\n";return 2;}
 }
if(argc==2&&std::wstring(argv[1])==L"--native-l4-capabilities"){std::cout<<"GPU_NATIVE_L4_CAPS:V1=1\n";return 0;}if(argc==2&&std::wstring(argv[1])==L"--native-hdr10plus-capabilities"){std::cout<<"GPU_NATIVE_HDR10PLUS_CAPS:HDR10PLUS=1\n";return 0;}if(argc==2&&std::wstring(argv[1])==L"--native10-capabilities"){std::cout<<"GPU_NATIVE_10BIT_CAPS:SDR10=1;HDR10=1;HLG=1\n";return 0;}if(argc==2&&std::wstring(argv[1])==L"--capabilities"){std::cout<<"GPU_NATIVE_CAPS:H264=1;HEVC=1\n";return 0;}try{Args a=parse(argc,argv);Consumer c(std::move(a));c.run();return 0;}catch(const Stop&){return 0;}catch(const std::invalid_argument& e){std::cerr<<"GPU_NATIVE_ARGS: "<<e.what()<<"\n";return 2;}catch(const vrfusion_native::AdapterAffinityError& e){
  if(const auto* marker=vrfusion_native::AdapterFailureMarker(e.code))std::cerr<<marker<<"\n";
  std::cerr<<"GPU_NATIVE_FAILED: "<<e.what()<<"\n";return 1;
 }catch(const vrfusion_native::NativeDeviceLossError& e){
  std::cerr<<vrfusion_native::kNativeDeviceLossMarker<<"\n";
  std::cerr<<"GPU_NATIVE_FAILED: "<<e.what()<<"\n";return 1;
 }catch(const vrfusion_native::NativePowerFenceError& e){
  std::cerr<<vrfusion_native::NativePowerMarker(e.observation)<<"\n";
  std::cerr<<"GPU_NATIVE_FAILED: "<<e.what()<<"\n";return 1;
 }catch(const std::exception& e){std::cerr<<"GPU_NATIVE_FAILED: "<<e.what()<<"\n";return 1;}}
