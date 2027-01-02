// Private loopback only; exercises the production Sock implementation without
// attaching GPU state or starting the actual consumer entry point.
#define wmain unused_consumer_wmain
#include "consumer.cpp"
#undef wmain

struct TestSocket {
 SOCKET value=socket(AF_INET,SOCK_STREAM,IPPROTO_TCP);
 ~TestSocket(){if(value!=INVALID_SOCKET)closesocket(value);}
};
static void require(bool ok,const char* msg){if(!ok)throw std::runtime_error(msg);}
static unsigned BindPrivate(TestSocket& socket){
 require(socket.value!=INVALID_SOCKET,"fixture socket");
 BOOL exclusive=TRUE;require(setsockopt(socket.value,SOL_SOCKET,SO_EXCLUSIVEADDRUSE,reinterpret_cast<const char*>(&exclusive),sizeof(exclusive))==0,"fixture exclusive bind");
 sockaddr_in address{};address.sin_family=AF_INET;address.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
 require(bind(socket.value,reinterpret_cast<sockaddr*>(&address),sizeof(address))==0,"fixture ephemeral bind");
 int length=sizeof(address);require(getsockname(socket.value,reinterpret_cast<sockaddr*>(&address),&length)==0,"fixture assigned port");
 return ntohs(address.sin_port);
}
// A real local TCP backpressure test, intentionally manual because scheduling
// and receive-window timing depend on the machine. No shared GPU mapping,
// producer, encoder, phone, firewall or global network setting is involved.
static void Backpressure(bool resume,bool epochBreak=false) {
 TestSocket listener;const int buffer=4096;
 require(setsockopt(listener.value,SOL_SOCKET,SO_RCVBUF,reinterpret_cast<const char*>(&buffer),sizeof(buffer))==0,"fixture receive buffer");
 Args a;a.host=L"127.0.0.1";a.port=static_cast<int>(BindPrivate(listener));
 require(listen(listener.value,1)==0,"fixture stall listen");
 Consumer c(a);
 State state{};state.generation=1;state.producerPid=GetCurrentProcessId();
 Store32(&state.status,kActive);Store64(&state.epoch,2);
 c.st=&state;c.gen=1;c.producer=state.producerPid;
 // Consumer owns mapped views in production, not this private stack fixture.
 struct Detach { Consumer& c; ~Detach(){c.st=nullptr;} } detach{c};
 c.tcp.connectTo(a);
 require(setsockopt(c.tcp.s,SOL_SOCKET,SO_SNDBUF,reinterpret_cast<const char*>(&buffer),sizeof(buffer))==0,"fixture send buffer");
 TestSocket peer;closesocket(peer.value);peer.value=accept(listener.value,nullptr,nullptr);
 require(peer.value!=INVALID_SOCKET,"fixture accepted stall connection");
 const DWORD timeout=2500;
 require(setsockopt(peer.value,SOL_SOCKET,SO_RCVTIMEO,reinterpret_cast<const char*>(&timeout),sizeof(timeout))==0,"fixture receive timeout");
 std::vector<char> payload(resume?256u*1024u:2u*1024u*1024u);
 for(size_t i=0;i<payload.size();++i)payload[i]=static_cast<char>((i*31u+i/257u)&127u);
 size_t received=0;bool valid=true;
 std::thread reader;
 if(resume)reader=std::thread([&]{
    std::this_thread::sleep_for(std::chrono::milliseconds(300));
    if(epochBreak)Store64(&state.epoch,4);
    std::array<char,8192> chunk{};
    while(received<payload.size()){
       const int n=recv(peer.value,chunk.data(),static_cast<int>(std::min(chunk.size(),payload.size()-received)),0);
       if(n<=0){if(!epochBreak)valid=false;break;}
       const auto count=static_cast<size_t>(n);
       if(std::memcmp(chunk.data(),payload.data()+received,count)!=0){valid=false;break;}
       received+=count;
    }
 });
 Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
 const auto start=Clock::now();bool complete=false;std::string failure;
 try{complete=c.send(payload.data(),payload.size(),2,ticks());}catch(const std::exception& e){failure=e.what();}
 const double elapsed=ms(Clock::now()-start);
 if(!complete)shutdown(c.tcp.s,SD_BOTH);
 if(reader.joinable())reader.join();
 std::cout<<"TCP_STALL resume="<<resume<<" epoch_break="<<epochBreak<<" elapsed_ms="<<elapsed<<" bytes="<<received<<" complete="<<complete<<" error="<<failure<<"\n";
 if(epochBreak){
   require(!complete&&failure=="epoch changed mid-TCP access unit; restart transport","mid-AU epoch change must abort transport");
   require(valid&&received>0&&received<payload.size(),"partial prefix only, never report a completed AU");
 }else if(resume){
   require(complete&&failure.empty()&&valid&&received==payload.size(),"300ms stall must deliver every byte");
   require(elapsed>=200&&elapsed<1500,"expected real bounded backpressure");
   require(c.tcp.sendTimeoutMs<kNativeAuSendBudgetMs,"first AU used reduced timeout");
   // A successive AU gets its own fresh whole budget, not the previous
   // call's remaining socket timeout. Reproduce another 300ms peer stall.
   received=0;valid=true;
   std::thread again([&]{
       std::this_thread::sleep_for(std::chrono::milliseconds(300));
       std::array<char,8192> chunk{};
       while(received<payload.size()){
           const int n=recv(peer.value,chunk.data(),static_cast<int>(std::min(chunk.size(),payload.size()-received)),0);
           if(n<=0){valid=false;break;}
           const auto count=static_cast<size_t>(n);
           if(std::memcmp(chunk.data(),payload.data()+received,count)!=0){valid=false;break;}
           received+=count;
       }
   });
   Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
   const auto secondStart=Clock::now();bool second=false;std::string secondError;
   try{second=c.send(payload.data(),payload.size(),2,ticks());}catch(const std::exception& e){secondError=e.what();}
   const double secondElapsed=ms(Clock::now()-secondStart);
   if(!second)shutdown(c.tcp.s,SD_BOTH);
   again.join();
   std::cout<<"TCP_STALL_NEXT_AU elapsed_ms="<<secondElapsed<<" bytes="<<received<<" complete="<<second<<" error="<<secondError<<"\n";
   require(second&&secondError.empty()&&valid&&received==payload.size()&&secondElapsed>=200&&secondElapsed<850,
           "next AU must get a fresh absolute timeout budget");
 }else{
   require(!complete&&failure.rfind("TCP send failed/timeout stage=send WSA=",0)==0,"stalled peer must trigger transport failure");
   require(elapsed>=200&&elapsed<1500,"expected bounded native socket send timeout");
 }
}
// Partial progress below the per-call timeout must not renew an entire AU.
static void Trickle() {
 TestSocket listener;const int buffer=4096;
 require(setsockopt(listener.value,SOL_SOCKET,SO_RCVBUF,reinterpret_cast<const char*>(&buffer),sizeof(buffer))==0,"trickle receive buffer");
 Args a;a.host=L"127.0.0.1";a.port=static_cast<int>(BindPrivate(listener));
 require(listen(listener.value,1)==0,"trickle listen");
 Consumer c(a);State state{};state.generation=1;state.producerPid=GetCurrentProcessId();
 Store32(&state.status,kActive);Store64(&state.epoch,2);c.st=&state;c.gen=1;c.producer=state.producerPid;
 struct Detach { Consumer& c; ~Detach(){c.st=nullptr;} } detach{c};
 c.tcp.connectTo(a);require(setsockopt(c.tcp.s,SOL_SOCKET,SO_SNDBUF,reinterpret_cast<const char*>(&buffer),sizeof(buffer))==0,"trickle send buffer");
 TestSocket peer;closesocket(peer.value);peer.value=accept(listener.value,nullptr,nullptr);require(peer.value!=INVALID_SOCKET,"trickle accept");
 const DWORD timeout=1000;require(setsockopt(peer.value,SOL_SOCKET,SO_RCVTIMEO,reinterpret_cast<const char*>(&timeout),sizeof(timeout))==0,"trickle timeout");
 std::vector<char> payload(512u*1024u);for(size_t i=0;i<payload.size();++i)payload[i]=static_cast<char>((i*31u+i/257u)&127u);
 size_t received=0;bool valid=true;
 std::thread reader([&]{
    std::array<char,8192> chunk{};
    while(received<payload.size()){
       std::this_thread::sleep_for(std::chrono::milliseconds(100));
       Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
       const size_t stop=std::min(received+32768u,payload.size());
       while(received<stop){
           const int n=recv(peer.value,chunk.data(),static_cast<int>(std::min(chunk.size(),stop-received)),0);
           if(n<=0)return;
           const auto count=static_cast<size_t>(n);
           if(std::memcmp(chunk.data(),payload.data()+received,count)!=0){valid=false;return;}
           received+=count;
       }
    }
 });
 Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
 const auto start=Clock::now();bool complete=false;std::string failure;
 try{complete=c.send(payload.data(),payload.size(),2,ticks());}catch(const std::exception& e){failure=e.what();}
 const double elapsed=ms(Clock::now()-start);
 if(!complete)shutdown(c.tcp.s,SD_BOTH);
 reader.join();
 std::cout<<"TCP_TRICKLE elapsed_ms="<<elapsed<<" bytes="<<received<<" complete="<<complete<<" error="<<failure<<"\n";
 require(!complete&&failure.rfind("TCP send failed/timeout stage=send WSA=",0)==0,"whole AU deadline must fail transport");
 require(elapsed>=300&&elapsed<850&&valid&&received>0&&received<payload.size(),"bounded partial prefix at whole AU deadline");
}
// Production send() must discard a stale encoded frame before emitting any
// bytes, but a fresh later AU on the same connection remains usable.
static void PreFirstByteFreshness(){
 TestSocket listener;Args a;a.host=L"127.0.0.1";a.port=static_cast<int>(BindPrivate(listener));
 require(listen(listener.value,1)==0,"freshness listen");
 Consumer c(a);State state{};state.generation=1;state.producerPid=GetCurrentProcessId();
 Store32(&state.status,kActive);Store64(&state.epoch,2);c.st=&state;c.gen=1;c.producer=state.producerPid;c.ageDrops.SetEpoch(2);
 struct Detach { Consumer& c; ~Detach(){c.st=nullptr;} } detach{c};
 c.tcp.connectTo(a);TestSocket peer;closesocket(peer.value);peer.value=accept(listener.value,nullptr,nullptr);require(peer.value!=INVALID_SOCKET,"freshness accept");
 const DWORD timeout=1000;require(setsockopt(peer.value,SOL_SOCKET,SO_RCVTIMEO,reinterpret_cast<const char*>(&timeout),sizeof(timeout))==0,"freshness timeout");
 Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
 const char stale[]="stale",fresh[]="fresh";
 require(!c.send(stale,sizeof(stale),2,ticks()-c.qpf.QuadPart/5),"expired first byte must discard AU");
 require(c.ageDrops.beforeSend==1&&!c.ageDrops.beforeEncode,"count only expired pre-send");
 require(c.send(fresh,sizeof(fresh),2,ticks()),"fresh AU must still send");
 char received[sizeof(fresh)]{};size_t total=0;
 while(total<sizeof(fresh)){int n=recv(peer.value,received+total,static_cast<int>(sizeof(fresh)-total),0);require(n>0,"fresh receive");total+=static_cast<size_t>(n);}
 require(std::memcmp(received,fresh,sizeof(fresh))==0,"no stale prefix leaked");
 std::cout<<"Native pre-first-byte stale discard PASS\n";
}
// Drive the real TCP loop without sleeping or opening a socket. Only the
// injected write and the optional decoder acknowledgement advance the clock.
enum class Change { None, Source, Claim, Epoch, PartialEpoch, Peer, SlowAck, Split };
static void CheckCompletion(int elapsedMs,Change change,bool expectSuccess,const char* expectedError=""){
 using namespace vrfusion_native::downscale;
 Clock::time_point now{};
 int writes=0;
 Args a;
 DecoderAck ack{{7,41,Codec::H264Sdr,1440,720,90,true},2,L"fixture",6004};
 if(change==Change::Peer||change==Change::SlowAck){
  a.host=ack.host;a.port=ack.port;a.fps=90;a.codec=L"h264";
  a.downscale.request={true,41,Codec::H264Sdr,720,90};
  a.downscale.current=[&](){
   if(writes&&change==Change::SlowAck)now+=std::chrono::milliseconds(1);
   return ack;
  };
 }
 State state{};state.generation=7;state.producerPid=1;
 Store32(&state.status,kActive);Store64(&state.epoch,2);
 Consumer c(a);
 struct Detach { Consumer& c; ~Detach(){c.claimed=false;c.st=nullptr;} } detach{c};
 c.st=&state;c.gen=7;c.producer=1;c.claimed=c.active=true;
 Store32(&state.consumerPid,static_cast<LONG>(c.pid));
 c.configureScale();
 c.ageDrops.SetEpoch(2);
 c.ageDrops.Note(2,false);c.ageDrops.Note(2,true);c.ageDrops.Note(2,true);
 const char payload[]={'a','b'};
 auto writeBytes=[&](SOCKET,const char* data,int count,int){
  require(writes<2&&data==payload+writes&&count==2-writes,"unexpected TCP retry or offset");
  ++writes;
  if(change==Change::Split&&writes==1){
   // Consume part of the AU budget while leaving the rounded socket
   // timeout at 500 ms. A per-write deadline would now accept 500 ms.
   now+=std::chrono::microseconds(500);
   return 1;
  }
  now=Clock::time_point{}+std::chrono::milliseconds(elapsedMs);
  if(change==Change::Source)++state.generation;
  if(change==Change::Claim)Store32(&state.consumerPid,0);
  if(change==Change::Epoch||change==Change::PartialEpoch)Store64(&state.epoch,4);
  if(change==Change::Peer)ack.peer.exactCurrentAck=false;
  return change==Change::PartialEpoch?1:count;
 };
 Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
 bool complete=false;std::string failure;
 try{complete=c.sendTcp(payload,sizeof(payload),2,ticks(),[&]{return now;},writeBytes);}
 catch(const std::runtime_error& e){failure=e.what();}
 require(writes==(change==Change::Split?2:1),"unexpected write count");
 if(complete!=expectSuccess||failure!=expectedError){
  std::cerr<<"TCP completion elapsed_ms="<<elapsedMs<<" change="<<static_cast<int>(change)
           <<" complete="<<complete<<" error="<<failure<<"\n";
  throw std::runtime_error("unexpected TCP completion result");
 }
 require(c.ageDrops.epoch==2&&c.ageDrops.beforeEncode==1&&c.ageDrops.beforeSend==2,
         "completion must preserve both source age counters");
}
static void FinalWriteCompletion(){
 const char* timeout="TCP send failed/timeout stage=send WSA=10060";
 const char* retired="producer generation/epoch/status/heartbeat changed";
 CheckCompletion(499,Change::None,true);
 CheckCompletion(500,Change::None,false,timeout);
 CheckCompletion(501,Change::None,false,timeout);
 CheckCompletion(499,Change::Split,true);
 CheckCompletion(500,Change::Split,false,timeout);
 CheckCompletion(1,Change::Source,false,retired);
 CheckCompletion(1,Change::Claim,false,retired);
 CheckCompletion(1,Change::Epoch,false);
 CheckCompletion(1,Change::PartialEpoch,false,"epoch changed mid-TCP access unit; restart transport");
 CheckCompletion(1,Change::Peer,false,"downscale peer changed");
 CheckCompletion(499,Change::SlowAck,false,timeout);
 std::cout<<"Native TCP final write, deadline and ownership PASS\n";
}
static void CheckOptionRevalidation(int elapsedMs,Change change,bool partial,bool expectSuccess,const char* expectedError=""){
 using namespace vrfusion_native::downscale;
 Clock::time_point now{};
 int writes=0,bytes=0;
 std::vector<DWORD> timeoutValues;
 Args a;
 DecoderAck ack{{7,41,Codec::H264Sdr,1440,720,90,true},2,L"fixture",6004};
 if(change==Change::Peer){
  a.host=ack.host;a.port=ack.port;a.fps=90;a.codec=L"h264";
  a.downscale.request={true,41,Codec::H264Sdr,720,90};
  a.downscale.current=[&](){return ack;};
 }
 State state{};state.generation=7;state.producerPid=1;
 Store32(&state.status,kActive);Store64(&state.epoch,2);
 Consumer c(a);
 struct Detach { Consumer& c; ~Detach(){c.claimed=false;c.st=nullptr;} } detach{c};
 c.st=&state;c.gen=7;c.producer=1;c.claimed=c.active=true;
 Store32(&state.consumerPid,static_cast<LONG>(c.pid));c.configureScale();
 c.ageDrops.SetEpoch(2);c.ageDrops.Note(2,false);c.ageDrops.Note(2,true);
 c.tcp.sendTimeoutMs=partial?500:1;
 const char payload[]={'a','b'};
 auto writeBytes=[&](SOCKET,const char* data,int count,int){
  require(writes<2&&data==payload+bytes&&count==2-bytes,"unexpected option-test write or retry");
  ++writes;
  if(partial&&writes==1){now+=std::chrono::milliseconds(2);++bytes;return 1;}
  bytes+=count;return count;
 };
 auto setOption=[&](SOCKET,int level,int name,const char* value,int length){
  require(level==SOL_SOCKET&&name==SO_SNDTIMEO&&length==static_cast<int>(sizeof(DWORD)),"expected only send timeout");
  DWORD timeoutValue=0;std::memcpy(&timeoutValue,value,sizeof(timeoutValue));
  timeoutValues.push_back(timeoutValue);
  if(timeoutValues.size()==1){
   now=Clock::time_point{}+std::chrono::milliseconds(elapsedMs);
   if(change==Change::Source)++state.generation;
   if(change==Change::Claim)Store32(&state.consumerPid,0);
   if(change==Change::Epoch)Store64(&state.epoch,4);
   if(change==Change::Peer)ack.peer.exactCurrentAck=false;
  }
  return 0;
 };
 Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
 bool complete=false;std::string failure;
 try{complete=c.sendTcp(payload,sizeof(payload),2,ticks(),[&]{return now;},writeBytes,setOption);}
 catch(const std::runtime_error& e){failure=e.what();}
 if(complete!=expectSuccess||failure!=expectedError){
  std::cerr<<"TCP option elapsed_ms="<<elapsedMs<<" change="<<static_cast<int>(change)
           <<" partial="<<partial<<" bytes="<<bytes<<" error="<<failure<<"\n";
  throw std::runtime_error("unexpected TCP option revalidation result");
 }
 require(bytes==(expectSuccess?2:partial?1:0),"no permission to emit extra bytes after option setter");
 require(writes==(expectSuccess?(partial?2:1):(partial?1:0)),"no unauthorized write/retry");
 require(!timeoutValues.empty()&&timeoutValues.front()==(partial?498u:500u),"initial timeout is remaining original budget");
 if(expectSuccess){
  require(timeoutValues.size()==2&&timeoutValues.back()==1,"reconfigure to one remaining millisecond, never renew the budget");
 }else require(timeoutValues.size()==1,"no retry after deadline/ownership failure");
 require(c.ageDrops.epoch==2&&c.ageDrops.beforeEncode==1&&c.ageDrops.beforeSend==1,"option work must not alter age-drop counters");
}
static void SocketOptionRevalidation(){
 const char* timeout="TCP send failed/timeout stage=send WSA=10060";
 const char* retired="producer generation/epoch/status/heartbeat changed";
 for(bool partial:{false,true}){
  CheckOptionRevalidation(499,Change::None,partial,true);
  CheckOptionRevalidation(500,Change::None,partial,false,timeout);
  CheckOptionRevalidation(501,Change::None,partial,false,timeout);
  CheckOptionRevalidation(4,Change::Source,partial,false,retired);
  CheckOptionRevalidation(4,Change::Claim,partial,false,retired);
  CheckOptionRevalidation(4,Change::Epoch,partial,false,partial?"epoch changed mid-TCP access unit; restart transport":"");
  CheckOptionRevalidation(4,Change::Peer,partial,false,"downscale peer changed");
 }
 std::cout<<"Native TCP socket-option deadline and ownership PASS\n";
}
// Exercise the real connect decision before WSAStartup, with a synthetic
// descriptor, socket operations and monotonic clock. Times in microseconds.
static void ConnectDeadlines(){
 enum Mode { Direct, Pending, Refused, SelectError, NoReady, OptionError, PeerError, ExceptionSet, SetupError };
 const char* deadline="connect timed out/failed stage=deadline WSA=10060";
 unsigned failures=0;
 const auto check=[&](Mode mode,int beginUs,int readyUs,int verifiedUs,int finishUs,
                      int expectedWaitUs,const char* expectedError){
  int us=0,error=0,waitUs=-1,attempts=0;
  std::string failure;
  try{
   ConnectTcp(SOCKET{42},[&]{return Clock::time_point{}+std::chrono::microseconds(us);},
    [&]{
     us=beginUs;
     if(mode==Direct||mode==SetupError)return 0;
     error=mode==Refused?WSAECONNREFUSED:WSAEWOULDBLOCK;return SOCKET_ERROR;
    },
    [&](fd_set* wr,fd_set* er,timeval* tv){
     ++attempts;us=readyUs;
     waitUs=static_cast<int>(tv->tv_sec*1000000+tv->tv_usec);
     if(mode==SelectError){error=WSAENOTSOCK;return SOCKET_ERROR;}
     if(mode==NoReady)return 0;
     if(mode==ExceptionSet)FD_ZERO(wr);else FD_ZERO(er);
     return 1;
    },
    [&](int& value){
     us=verifiedUs;
     if(mode==OptionError){error=WSAEINVAL;return SOCKET_ERROR;}
     value=mode==PeerError?WSAECONNREFUSED:0;return 0;
    },
    [&]{us=finishUs;if(mode==SetupError)throw std::runtime_error("blocking socket");},
    [&]{return error;});
  }catch(const std::runtime_error& e){failure=e.what();}
  if(failure!=expectedError||waitUs!=expectedWaitUs||attempts!=(expectedWaitUs<0?0:1)){
   ++failures;std::cerr<<"connect mode="<<mode<<" times="<<beginUs<<"/"<<readyUs<<"/"<<verifiedUs<<"/"<<finishUs
    <<" wait="<<waitUs<<" error="<<failure<<"\n";
  }
 };
 for(int end:{1999000,2000000,2001000}){
  const char* expected=end<2000000?"":deadline;
  check(Direct,end,0,0,end,-1,expected);
  check(Pending,1500000,end,end,end,500000,expected);
  check(Pending,0,1800000,end,end,2000000,expected);
  check(Pending,1,1900000,1998000,end,1999999,expected);
 }
 check(Pending,2000000,2000000,2000000,2000000,-1,deadline);
 check(Pending,2001000,2001000,2001000,2001000,-1,deadline);
 check(Pending,1999999,1999999,1999999,1999999,1,"");
 check(Pending,-1,0,0,0,-1,deadline);
 check(Pending,900,899,1000,1000,1999100,deadline);
 check(Pending,0,900,899,1000,2000000,deadline);
 check(Direct,900,0,0,899,-1,deadline);
 check(Refused,2001000,0,0,0,-1,"connect timed out/failed stage=connect WSA=10061");
 check(SelectError,0,2001000,0,0,2000000,"connect timed out/failed stage=select WSA=10038");
 check(NoReady,0,1,0,0,2000000,deadline);
 check(OptionError,0,1,2001000,0,2000000,"connect timed out/failed stage=getsockopt WSA=10022");
 check(PeerError,0,1,2001000,0,2000000,"connect timed out/failed stage=SO_ERROR WSA=10061");
 check(ExceptionSet,0,1,1,0,2000000,"connect timed out/failed stage=SO_ERROR WSA=0");
 check(SetupError,0,0,0,2001000,-1,"blocking socket");
 require(!failures,"native TCP connect deadline or error changed");
 std::cout<<"Native TCP connect absolute deadline and Winsock errors PASS\n";
}
int main(int argc,char** argv){try{
 ConnectDeadlines();
 FinalWriteCompletion();
 SocketOptionRevalidation();
 if(argc==2&&std::string(argv[1])=="--deadline-only")return 0;
 WSADATA w{};require(WSAStartup(MAKEWORD(2,2),&w)==0,"fixture Winsock");
 struct Runtime{~Runtime(){WSACleanup();}} runtime;
 PreFirstByteFreshness();
 TestSocket refused;Args a;a.host=L"127.0.0.1";a.port=static_cast<int>(BindPrivate(refused));
 bool failed=false;try{Sock client;client.connectTo(a);}catch(const std::runtime_error& e){const std::string msg=e.what();failed=msg.rfind("connect timed out/failed stage=",0)==0&&msg.find(" WSA=")!=std::string::npos;}
 require(failed,"unlistened local port must produce canonical transport diagnosis");
 TestSocket listener;a.port=static_cast<int>(BindPrivate(listener));require(listen(listener.value,1)==0,"fixture listen");
 {Sock client;client.connectTo(a);SOCKET peer=accept(listener.value,nullptr,nullptr);require(peer!=INVALID_SOCKET,"fixture accepted normal connection");closesocket(peer);}
 a.host=L"not-numeric";failed=false;try{Sock client;client.connectTo(a);}catch(const std::runtime_error& e){failed=std::string(e.what())=="host must be numeric IPv4";}
 require(failed,"invalid host remains configuration error");
 require(std::string(TransportFailure("connect timed out/failed","SO_ERROR",WSAECONNREFUSED).what())=="connect timed out/failed stage=SO_ERROR WSA=10061","socket error preserved");
 require(std::string(TransportFailure("TCP send failed/timeout","send",WSAETIMEDOUT).what())=="TCP send failed/timeout stage=send WSA=10060","send timeout preserved");
 if(argc==2&&std::string(argv[1])=="--stall"){Backpressure(true);Backpressure(false);Backpressure(true,true);}
 else if(argc==2&&std::string(argv[1])=="--trickle"){Trickle();}
 else require(argc==1,"usage: test_consumer_network [--stall|--trickle|--deadline-only]");
 std::cout<<"Native consumer loopback refusal, success, config rejection and diagnostics PASS\n";return 0;
 }catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 1;}}
