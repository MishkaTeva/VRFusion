#pragma once
#include "../h2_tls/h2_tls_abi.h"
#include <array>
#include <limits>
#include <optional>
#include <string>
#include <string_view>
#include <vector>
#ifdef _WIN32
#include <windows.h>
#include <chrono>
#include <functional>
#include <thread>
#endif

namespace vrfusion_native::h2 {
// Private inherited-pipe input, never log device identifiers or paths.
// All fields canonical and bounded; no path/ADB command is composed here.
struct PreviewRoute {
    std::wstring adb;std::string serial,usb;
    uint64_t transport=0,selection=0;
#ifdef _WIN32
    H2SelectedRoute Native()const noexcept{return {reinterpret_cast<const uint8_t*>(serial.data()),serial.size(),reinterpret_cast<const uint8_t*>(usb.data()),usb.size(),transport,selection};}
#endif
};
inline bool PreviewNumber(std::string_view s,uint64_t& n)noexcept{
    if(s.empty()||s.size()>19||(s.size()>1&&s.front()=='0'))return false;
    n=0;for(char c:s){if(c<'0'||c>'9')return false;const uint64_t d=static_cast<uint64_t>(c-'0');if(n>(static_cast<uint64_t>((std::numeric_limits<int64_t>::max)())-d)/10)return false;n=n*10+d;}return n!=0;
}
inline std::optional<PreviewRoute> ParsePreviewRoute(std::string_view raw){
    // UTF-16 code units encoded as four lower hex digits, bounded to avoid
    // arbitrary large input or shell quoting. ADB owner separately verifies path.
    if(raw.size()>8192)return {};
    std::array<std::string_view,6> f{};size_t n=0;
    for(;;){if(n==f.size())return {};const auto i=raw.find(' ');f[n++]=raw.substr(0,i);if(i==std::string_view::npos)break;raw.remove_prefix(i+1);}
    if(n!=f.size()||f[0]!="H2_ROUTE_V1")return {};
    PreviewRoute r;
    if(!PreviewNumber(f[1],r.selection)||!PreviewNumber(f[2],r.transport)||f[3].empty()||f[3].size()>128||f[4].size()>128||f[4].size()<5||f[4].substr(0,4)!="usb:")return {};
    const auto alpha=[](char c){return(c>='0'&&c<='9')||(c>='A'&&c<='Z')||(c>='a'&&c<='z');};
    if(!alpha(f[3].front()))return {};
    for(char c:f[3])if(!alpha(c)&&c!='-'&&c!='_'&&c!='.')return {};
    bool digit=false;for(char c:f[4].substr(4)){if(c>='0'&&c<='9')digit=true;else if((c=='-'||c=='.')&&digit)digit=false;else return {};}if(!digit)return {};
    if(f[5].empty()||f[5].size()%4||f[5].size()>4096)return {};
    for(size_t i=0;i<f[5].size();i+=4){unsigned v=0;for(size_t j=0;j<4;++j){const char c=f[5][i+j];if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return {};v=(v<<4)|static_cast<unsigned>(c<='9'?c-'0':c-'a'+10);}if(!v)return {};r.adb.push_back(static_cast<wchar_t>(v));}
    r.serial=std::string(f[3]);r.usb=std::string(f[4]);return r;
}
#ifdef _WIN32
// The parent alone owns the inherited pipe; this process never creates a
// listening IPC endpoint. Peek before reading so cancellation/deadline is
// observed even if the parent stops sending. Borrowed stdin handle.
class PreviewPipe {
    HANDLE input_=GetStdHandle(STD_INPUT_HANDLE);
public:
    bool Live()const noexcept{
        if(input_==nullptr||input_==INVALID_HANDLE_VALUE||GetFileType(input_)!=FILE_TYPE_PIPE)return false;
        DWORD available=0;return PeekNamedPipe(input_,nullptr,0,nullptr,&available,nullptr)!=FALSE;
    }
    template<class Clock=std::chrono::steady_clock>
    std::optional<std::string> Line(std::chrono::milliseconds budget,const std::function<bool()>& current){
        if(budget.count()<=0||!current)return {};
        const auto until=Clock::now()+budget;std::string line;
        const auto permitted=[&]{
            return Clock::now()<until&&current()&&Live()&&Clock::now()<until;
        };
        while(permitted()){
            DWORD available=0;if(!PeekNamedPipe(input_,nullptr,0,nullptr,&available,nullptr))return {};
            if(!available){std::this_thread::sleep_for(std::chrono::milliseconds(2));continue;}
            char c=0;DWORD got=0;if(!ReadFile(input_,&c,1,&got,nullptr)||got!=1)return {};
            if(c=='\n'){
                if(!line.empty()&&line.back()=='\r')line.pop_back();
                // Reading the terminator or checking the owner can cross the
                // command deadline. Never hand a late command to a fresh phase.
                if(!permitted())return {};
                return line;
            }
            if((!line.empty()&&line.back()=='\r')||(c!='\r'&&(c<' '||c>'~'))||line.size()>=8192)return {};
            line.push_back(c);
        }return {};
    }
};
#endif
} // namespace vrfusion_native::h2
