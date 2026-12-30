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
 try{complete=c.send(payload.data(),payload.size(),2);}catch(const std::exception& e){failure=e.what();}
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
 }else{
   require(!complete&&failure.rfind("TCP send failed/timeout stage=send WSA=",0)==0,"stalled peer must trigger transport failure");
   require(elapsed>=200&&elapsed<1500,"expected bounded native socket send timeout");
 }
}
int main(int argc,char** argv){try{
 WSADATA w{};require(WSAStartup(MAKEWORD(2,2),&w)==0,"fixture Winsock");
 struct Runtime{~Runtime(){WSACleanup();}} runtime;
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
 else require(argc==1,"usage: test_consumer_network [--stall]");
 std::cout<<"Native consumer loopback refusal, success, config rejection and diagnostics PASS\n";return 0;
 }catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 1;}}
