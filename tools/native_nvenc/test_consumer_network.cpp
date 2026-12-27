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
int main(){try{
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
 std::cout<<"Native consumer loopback refusal, success, config rejection and diagnostics PASS\n";return 0;
 }catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 1;}}
