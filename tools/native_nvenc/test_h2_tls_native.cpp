// Host-only native C++ / static Rust TLS / JSSE loopback interoperability.
// Test public fixtures, not a production listener or device connection.
#include <winsock2.h>
#include <ws2tcpip.h>
#include <array>
#include <cassert>
#include <climits>
#include <iostream>
#include <sstream>
#include <string>
#include <vector>
#include "../h2_tls/h2_tls_abi.h"
#include "h2_wire.h"
#include "h2_au_frame.h"
using namespace vrfusion_native::h2;
namespace {
struct SocketOwner {SOCKET socket=INVALID_SOCKET;unsigned closes=0;bool live=true;};
struct Binding final:VerifiedBinding{
    SocketOwner* socket;Scope scope;
    Binding(SocketOwner* s,Scope intent):socket(s),scope(intent){}
    bool Current(const Scope& s,int64_t decoder)const noexcept override{return socket&&socket->live&&scope.Matches(s)&&(decoder==0||decoder==7);}
};
ptrdiff_t Read(void* raw,uint8_t* data,size_t n){auto& s=*static_cast<SocketOwner*>(raw);if(!s.live||s.socket==INVALID_SOCKET||n>INT_MAX)return -1;return recv(s.socket,reinterpret_cast<char*>(data),static_cast<int>(n),0);}
ptrdiff_t Write(void* raw,const uint8_t* data,size_t n){auto& s=*static_cast<SocketOwner*>(raw);if(!s.live||s.socket==INVALID_SOCKET||n>INT_MAX)return -1;return send(s.socket,reinterpret_cast<const char*>(data),static_cast<int>(n),0);}
int32_t Current(void* raw){const auto& s=*static_cast<SocketOwner*>(raw);return s.live&&s.socket!=INVALID_SOCKET?1:0;}
int32_t Flush(void* raw){return Current(raw);}
void Close(void* raw){auto& s=*static_cast<SocketOwner*>(raw);++s.closes;s.live=false;if(s.socket!=INVALID_SOCKET){closesocket(s.socket);s.socket=INVALID_SOCKET;}}
std::string Hex(const uint8_t* p,size_t n){static constexpr char digits[]="0123456789abcdef";std::string s;for(size_t i=0;i<n;++i){s+=digits[p[i]>>4];s+=digits[p[i]&15];}return s;}
std::vector<uint8_t> Unhex(const std::string& s){
    if(s.empty()||s.size()%2||s.size()>16384||s.find_first_not_of("0123456789abcdef")!=std::string::npos)return {};
    std::vector<uint8_t> out;for(size_t i=0;i<s.size();i+=2)out.push_back(static_cast<uint8_t>(std::stoul(s.substr(i,2),nullptr,16)));return out;
}
bool Send(H2TlsNativeClient* c,const uint8_t* data,size_t n){while(n){const auto k=h2_tls_client_write(c,data,n);if(k<=0||static_cast<size_t>(k)>n)return false;data+=k;n-=static_cast<size_t>(k);}return true;}
std::optional<wire::Record> ReadControl(H2TlsNativeClient* c,const Scope& scope,std::string_view challenge){std::string line;for(size_t i=0;i<wire::MaxLineBytes;++i){uint8_t b=0;if(h2_tls_client_read(c,&b,1)!=1)return {};line+=static_cast<char>(b);if(b=='\n')return wire::Parse(line,challenge,scope);}return {};}
}
int main(){
    WSADATA w{};if(WSAStartup(MAKEWORD(2,2),&w)!=0)return 2;
    H2TlsIdentity* id=h2_tls_identity_new();if(!id){WSACleanup();return 2;}
    std::array<uint8_t,32> pcPin{};if(!h2_tls_identity_pin(id,pcPin.data(),pcPin.size())){h2_tls_identity_free(id);WSACleanup();return 2;}
    std::cout<<"PCPIN "<<Hex(pcPin.data(),pcPin.size())<<std::endl;
    std::string label,derHex,pinHex;unsigned port=0;
    if(!(std::cin>>label>>port>>derHex>>pinHex)||label!="READY"||port==0||port>65535){h2_tls_identity_free(id);WSACleanup();return 2;}
    const auto der=Unhex(derHex),peerPin=Unhex(pinHex);if(der.empty()||peerPin.size()!=32){h2_tls_identity_free(id);WSACleanup();return 2;}
    SocketOwner owner{};owner.socket=socket(AF_INET,SOCK_STREAM,IPPROTO_TCP);if(owner.socket==INVALID_SOCKET){h2_tls_identity_free(id);WSACleanup();return 2;}
    DWORD timeout=3000;if(setsockopt(owner.socket,SOL_SOCKET,SO_RCVTIMEO,reinterpret_cast<const char*>(&timeout),sizeof(timeout))!=0||setsockopt(owner.socket,SOL_SOCKET,SO_SNDTIMEO,reinterpret_cast<const char*>(&timeout),sizeof(timeout))!=0){Close(&owner);h2_tls_identity_free(id);WSACleanup();return 2;}
    sockaddr_in a{};a.sin_family=AF_INET;a.sin_port=htons(static_cast<uint16_t>(port));a.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
    if(connect(owner.socket,reinterpret_cast<sockaddr*>(&a),sizeof(a))!=0){Close(&owner);h2_tls_identity_free(id);WSACleanup();return 2;}
    const H2TlsCallbacks callbacks{&owner,Read,Write,Flush,Current,Close};
    H2TlsNativeClient* client=h2_tls_client_open(id,der.data(),der.size(),peerPin.data(),peerPin.size(),callbacks);
    if(!client){assert(owner.closes==1);WSACleanup();return 3;}
    const Scope scope{1,2,-3,4,1,1440,720,90000};const std::string challenge="0123456789abcdef0123456789abcdef";
    auto binding=std::make_shared<Binding>(&owner,scope);DecoderAck gate;assert(gate.Arm(scope,binding,10)&&gate.Accept(Event::Offer,binding.get(),scope,11));
    const std::string offer=wire::Encode({wire::Kind::Offer,scope,0,0,{}},challenge);
    assert(!offer.empty()&&Send(client,reinterpret_cast<const uint8_t*>(offer.data()),offer.size())&&h2_tls_client_flush(client));
    const auto configured=ReadControl(client,scope,challenge);assert(configured&&configured->kind==wire::Kind::Configured&&configured->decoder==7&&gate.Accept(Event::Configured,binding.get(),scope,12,7));
    au::Sender sender(scope.codec);const std::array<uint8_t,19> key{0,0,0,1,0x67,0x42,0x55,0,0,1,0x68,0x42,0x55,0,0,1,0x65,0x80,0x55};const std::array<uint8_t,6> p{0,0,1,0x21,0x80,0x55};
    int64_t at=12;auto admit=[&](int64_t n,bool startup){return gate.Accept(Event::AccessUnit,binding.get(),scope,++at,7,n,startup);};auto write=[&](const uint8_t* d,size_t n){return h2_tls_client_write(client,d,n);};
    assert(sender.Send(key.data(),key.size(),admit,write)&&h2_tls_client_flush(client));
    const auto visible=ReadControl(client,scope,challenge);assert(visible&&visible->kind==wire::Kind::Visible&&visible->decoder==7&&visible->ordinal==1&&visible->output&&gate.Accept(Event::Visible,binding.get(),scope,++at,7,1,false,*visible->output)&&gate.Accept(Event::Check,binding.get(),scope,++at,7,1));
    assert(sender.Send(p.data(),p.size(),admit,write)&&h2_tls_client_flush(client));const auto revoke=ReadControl(client,scope,challenge);assert(revoke&&revoke->kind==wire::Kind::Revoke&&revoke->decoder==7&&!gate.Accept(Event::Revoke,binding.get(),scope,++at,7)&&gate.State()==Phase::Retired);
    h2_tls_client_free(client);assert(owner.closes==1&&owner.socket==INVALID_SOCKET);WSACleanup();std::cout<<"H2_NATIVE_JAVA_TLS_PASS\n";return 0;
}
