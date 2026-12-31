// Host-only loopback transport for the actual native lease command seam.
// This process does not load SteamVR, Kinect, or a driver DLL.
#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
using Socket=SOCKET;
using SocketLen=int;
constexpr Socket InvalidSocket=INVALID_SOCKET;
static void CloseSocket(Socket s){closesocket(s);}
struct Network { bool ok=false; Network(){WSADATA data{};ok=WSAStartup(MAKEWORD(2,2),&data)==0;} ~Network(){if(ok)WSACleanup();} };
#else
#include <arpa/inet.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>
using Socket=int;
using SocketLen=socklen_t;
constexpr Socket InvalidSocket=-1;
static void CloseSocket(Socket s){close(s);}
struct Network { bool ok=true; };
#endif
#include "../driver_vrfusion/src/imu_session_control.h"
#include <iostream>
#include <string>
#include <string_view>

struct OwnedSocket {Socket value=InvalidSocket; ~OwnedSocket(){if(value!=InvalidSocket)CloseSocket(value);} };
int main(int argc,char** argv){
    using namespace vrfusion;
    if(argc!=2)return 2;
    const std::string_view scenario(argv[1]);
    if(scenario!="owned"&&scenario!="expired"&&scenario!="exclusive")return 2;
    const bool expired=scenario=="expired",exclusive=scenario=="exclusive";
    const std::string epoch(32,'1');
    ImuSession negative;
    const auto denied=HandleImuSessionControl(negative,"GET_IMU_SESSION",false,1000);
    if(denied.reply!="ERROR:local-only"||denied.reset||negative.cmdRejected!=1||negative.Bound())return 3;
    const auto invalid=HandleImuSessionControl(negative,"BIND_IMU_SESSION 192.0.2.6 invalid",true,1000);
    if(invalid.reply!="ERROR:invalid-imu-session"||invalid.reset||negative.Bound())return 3;
    Network network;if(!network.ok)return 4;
    OwnedSocket sock{socket(AF_INET,SOCK_DGRAM,IPPROTO_UDP)};
    if(sock.value==InvalidSocket)return 4;
#ifdef _WIN32
    DWORD timeout=10000;
#else
    timeval timeout{10,0};
#endif
    if(setsockopt(sock.value,SOL_SOCKET,SO_RCVTIMEO,reinterpret_cast<const char*>(&timeout),sizeof(timeout))!=0)return 4;
    sockaddr_in local{};local.sin_family=AF_INET;local.sin_addr.s_addr=htonl(INADDR_LOOPBACK);local.sin_port=0;
    if(bind(sock.value,reinterpret_cast<const sockaddr*>(&local),sizeof(local))!=0)return 4;
    SocketLen localSize=sizeof(local);
    if(getsockname(sock.value,reinterpret_cast<sockaddr*>(&local),&localSize)!=0)return 4;
    std::cout<<"PORT "<<ntohs(local.sin_port)<<std::endl;
    ImuSession session;uint64_t now=1000;int resets=0,binds=0,renewals=0,stops=0;
    for(int count=0;count<12&&!stops;++count){
        char buffer[256]{};sockaddr_in source{};SocketLen sourceSize=sizeof(source);
        const auto n=recvfrom(sock.value,buffer,sizeof(buffer),0,reinterpret_cast<sockaddr*>(&source),&sourceSize);
        if(n<=0||static_cast<size_t>(n)>=sizeof(buffer))return 5;
        const std::string_view command(buffer,static_cast<size_t>(n));
        const auto dispatch=ParseDriverCommand(command);
        if(dispatch.Is(DriverCommandKind::BIND_IMU_SESSION)||dispatch.Is(DriverCommandKind::BIND_IMU_SESSION_EXCLUSIVE))++binds;
        if(dispatch.Is(DriverCommandKind::RENEW_IMU_SESSION)){
            ++renewals;if(expired)now=1000+ImuSession::kTtlMs;
        }
        if(dispatch.Is(DriverCommandKind::UNBIND_IMU_SESSION))++stops;
        if(session.Expire(now))++resets;
        const auto result=HandleImuSessionControl(session,command,ntohl(source.sin_addr.s_addr)==INADDR_LOOPBACK,now,epoch);
        if(result.reset)++resets;
        if(exclusive&&dispatch.Is(DriverCommandKind::BIND_IMU_SESSION)&&
           (result.reset||result.reply!="ERROR:imu-session-mismatch"||!session.Exclusive()))return 7;
        if(sendto(sock.value,result.reply.data(),static_cast<int>(result.reply.size()),0,
            reinterpret_cast<const sockaddr*>(&source),sourceSize)!=static_cast<int>(result.reply.size()))return 5;
        now+=100;
    }
    if(session.Bound()||binds!=(exclusive?2:1)||renewals!=(expired?1:2)||stops!=1||resets!=2)return 6;
    std::cout<<"RESULT bind="<<binds<<" renew="<<renewals<<" stop=1 resets=2 bound=false"<<std::endl;
}
