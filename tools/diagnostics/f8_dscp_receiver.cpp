// F8 opt-in diagnostic: observe DS field on synthetic UDP only; no QoS writes.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <winsock2.h>
#include <ws2tcpip.h>
#include <mswsock.h>
#include <windows.h>
#include <array>
#include <chrono>
#include <cstring>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#pragma comment(lib,"ws2_32.lib")
static void req(bool v,const char* s){if(!v)throw std::runtime_error(s);}
static bool PrivateIPv4(const in_addr& address){
    const auto host=ntohl(address.s_addr);
    return (host&0xff000000u)==0x0a000000u||
           (host&0xfff00000u)==0xac100000u||
           (host&0xffff0000u)==0xc0a80000u;
}
int main(int argc,char**argv){try{
    req(argc==5,"usage: receiver bindIPv4 phoneIPv4 nonce16 readyPath");
    const std::string nonce=argv[3];req(nonce.size()==16,"nonce size");
    WSADATA w{};req(WSAStartup(MAKEWORD(2,2),&w)==0,"Winsock");
    struct Cleanup{~Cleanup(){WSACleanup();}} cleanup;
    sockaddr_in local{},expected{};local.sin_family=AF_INET;expected.sin_family=AF_INET;
    req(InetPtonA(AF_INET,argv[1],&local.sin_addr)==1&&InetPtonA(AF_INET,argv[2],&expected.sin_addr)==1,"IPv4");
    req(PrivateIPv4(local.sin_addr)&&PrivateIPv4(expected.sin_addr),"two specific private LAN IPv4 addresses required");
    SOCKET s=socket(AF_INET,SOCK_DGRAM,IPPROTO_UDP);req(s!=INVALID_SOCKET,"socket");
    struct Close{SOCKET s;~Close(){closesocket(s);}} close{s};
    const BOOL yes=TRUE;const DWORD timeout=300;
    req(setsockopt(s,SOL_SOCKET,SO_EXCLUSIVEADDRUSE,reinterpret_cast<const char*>(&yes),sizeof(yes))==0,"exclusive socket");
    req(setsockopt(s,SOL_SOCKET,SO_RCVTIMEO,reinterpret_cast<const char*>(&timeout),sizeof(timeout))==0,"timeout");
    if(setsockopt(s,IPPROTO_IP,IP_RECVTOS,reinterpret_cast<const char*>(&yes),sizeof(yes))!=0){
        std::cout<<"F8_RECVTOS_UNAVAILABLE WSA="<<WSAGetLastError()<<"\n";return 2;
    }
    GUID guid=WSAID_WSARECVMSG;LPFN_WSARECVMSG recvMsg=nullptr;DWORD bytes=0;
    req(WSAIoctl(s,SIO_GET_EXTENSION_FUNCTION_POINTER,&guid,sizeof(guid),&recvMsg,sizeof(recvMsg),&bytes,nullptr,nullptr)==0&&recvMsg,"WSARecvMsg");
    req(bind(s,reinterpret_cast<sockaddr*>(&local),sizeof(local))==0,"bind");
    int n=sizeof(local);req(getsockname(s,reinterpret_cast<sockaddr*>(&local),&n)==0,"getsockname");
    {std::ofstream out(argv[4]);out<<ntohs(local.sin_port)<<"\n";req(bool(out),"ready marker");}
    std::array<bool,400> seen{};std::array<std::array<unsigned,257>,2> counts{};
    unsigned received=0,duplicate=0;const auto end=std::chrono::steady_clock::now()+std::chrono::seconds(12);
    while(received<400&&std::chrono::steady_clock::now()<end){
        char payload[64]{};alignas(WSACMSGHDR) char control[128]{};sockaddr_in from{};
        WSABUF b{sizeof(payload),payload};WSAMSG msg{};msg.name=reinterpret_cast<sockaddr*>(&from);
        msg.namelen=sizeof(from);msg.lpBuffers=&b;msg.dwBufferCount=1;msg.Control={sizeof(control),control};
        DWORD got=0;const int result=recvMsg(s,&msg,&got,nullptr,nullptr);
        if(result==SOCKET_ERROR){const int e=WSAGetLastError();if(e==WSAETIMEDOUT||e==WSAEMSGSIZE)continue;throw std::runtime_error("receive WSA="+std::to_string(e));}
        if(got!=sizeof(payload)||from.sin_addr.s_addr!=expected.sin_addr.s_addr||
           std::memcmp(payload,"F8P1",4)||std::memcmp(payload+4,nonce.data(),16))continue;
        const auto* p=reinterpret_cast<const unsigned char*>(payload);
        const unsigned seq=(unsigned(p[20])<<8)|unsigned(p[21]);
        if(seq>=seen.size())continue;
        const unsigned group=(seq>=100&&seq<300)?1u:0u;
        if(p[22]!=(group?184u:0u))continue;
        if(seen[seq]){++duplicate;continue;}seen[seq]=true;++received;
        unsigned tos=256;
        if(!(msg.dwFlags&MSG_CTRUNC)){
            for(auto* h=WSA_CMSG_FIRSTHDR(&msg);h;h=WSA_CMSG_NXTHDR(&msg,h)){
                if(h->cmsg_level==IPPROTO_IP&&(h->cmsg_type==IP_TOS||h->cmsg_type==IP_RECVTOS)&&h->cmsg_len>=WSA_CMSG_LEN(1)){
                    // TOS is a one-byte field; Windows may pad cmsg data.
                    tos=*reinterpret_cast<const unsigned char*>(WSA_CMSG_DATA(h));break;
                }
            }
        }
        ++counts[group][tos];
    }
    std::cout<<"F8_UDP received="<<received<<" duplicate="<<duplicate<<"\n";
    for(unsigned group=0;group<2;++group){std::cout<<"requested="<<(group?184:0);
        for(unsigned v=0;v<=256;++v)if(counts[group][v])std::cout<<" "<<(v==256?"missing":std::to_string(v))<<":"<<counts[group][v];
        std::cout<<"\n";}
    return received==400?0:3;
}catch(const std::exception&e){std::cerr<<"F8_RECEIVER_FAILED "<<e.what()<<"\n";return 1;}}
