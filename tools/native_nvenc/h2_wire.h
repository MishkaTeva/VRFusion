#pragma once
#include "h2_decoder_ack.h"
#include <array>
#include <cstring>
#include <iomanip>
#include <limits>
#include <locale>
#include <optional>
#include <sstream>
#include <string>
#include <string_view>

// Candidate codec for an explicitly negotiated dedicated H2 control channel.
// Correlation challenge is not authentication. Never sniff a legacy stream.
namespace vrfusion_native::h2::wire {
constexpr std::size_t MaxLineBytes=256;
enum class Kind { Offer, Configured, Visible, Revoke };
struct Record {
    Kind kind=Kind::Offer;
    Scope scope{};
    int64_t decoder=0,ordinal=0;
    std::optional<Output> output;
};
inline bool Hex(std::string_view text,std::size_t length) noexcept{
    if(text.size()!=length)return false;
    bool nonzero=false;
    for(char c:text){if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return false;nonzero|=c!='0';}
    return nonzero;
}
inline bool Decimal(std::string_view text,int64_t& value) noexcept{
    if(text.empty()||(text.size()>1&&text.front()=='0'))return false;
    int64_t n=0;
    for(char c:text){if(c<'0'||c>'9')return false;const int d=c-'0';
        if(n>((std::numeric_limits<int64_t>::max)()-d)/10)return false;
        n=n*10+d;}
    value=n;return true;
}
inline bool Small(std::string_view text,int& value) noexcept{
    int64_t n=0;if(!Decimal(text,n)||n>(std::numeric_limits<int>::max)())return false;
    value=static_cast<int>(n);return true;
}
inline bool Valid(const Record& r) noexcept{
    if(!r.scope.Valid()||r.decoder<0||r.ordinal<0)return false;
    switch(r.kind){
        case Kind::Offer:return r.decoder==0&&r.ordinal==0&&!r.output;
        case Kind::Configured:return r.decoder>0&&r.ordinal==0&&!r.output;
        case Kind::Revoke:return r.ordinal==0&&!r.output;
        case Kind::Visible:return r.decoder>0&&r.ordinal>0&&r.output&&r.output->width>0&&r.output->height>0
            &&r.output->width<=4096&&r.output->height<=4096&&r.output->Matches(r.scope);
    }
    return false;
}
inline std::optional<Record> Parse(std::string_view line,std::string_view challenge,const Scope& expected) noexcept{
    if(!Hex(challenge,32)||!expected.Valid()||line.size()<2||line.size()>MaxLineBytes||line.back()!='\n')return {};
    line.remove_suffix(1);for(char c:line)if(c<' '||c>'~')return {};
    std::array<std::string_view,20> f{};std::size_t count=0;
    while(true){
        if(count==f.size())return {};
        const auto i=line.find(' ');f[count++]=line.substr(0,i);
        if(i==std::string_view::npos)break;
        line.remove_prefix(i+1);
    }
    if(count<11||f[0]!="H2V1"||f[2]!=challenge||!Hex(f[5],16))return {};
    Record r{};
    if(f[1]=="OFFER")r.kind=Kind::Offer;
    else if(f[1]=="CONFIGURED")r.kind=Kind::Configured;
    else if(f[1]=="VISIBLE")r.kind=Kind::Visible;
    else if(f[1]=="REVOKE")r.kind=Kind::Revoke;
    else return {};
    if(count!=(r.kind==Kind::Offer?11u:r.kind==Kind::Visible?20u:12u))return {};
    Scope& s=r.scope;
    uint64_t bits=0;for(char c:f[5])bits=(bits<<4)|static_cast<unsigned>(c<='9'?c-'0':c-'a'+10);
    static_assert(sizeof(bits)==sizeof(s.generation));std::memcpy(&s.generation,&bits,sizeof(bits));
    if(!Decimal(f[3],s.attempt)||!Decimal(f[4],s.revision)||!Decimal(f[6],s.epoch)||!Small(f[7],s.codec)
        ||!Small(f[8],s.width)||!Small(f[9],s.height)||!Small(f[10],s.fpsMilli)||!expected.Matches(s))return {};
    if(count>11&&!Decimal(f[11],r.decoder))return {};
    if(count==20){Output o{};
        if(!Decimal(f[12],r.ordinal)||!Small(f[13],o.width)||!Small(f[14],o.height)||!Small(f[15],o.cropMask)
            ||!Small(f[16],o.left)||!Small(f[17],o.top)||!Small(f[18],o.right)||!Small(f[19],o.bottom))return {};
        r.output=o;
    }
    return Valid(r)?std::optional<Record>{r}:std::nullopt;
}
inline std::string Encode(const Record& r,std::string_view challenge){
    if(!Hex(challenge,32)||!Valid(r))return {};
    const auto& s=r.scope;
    const char* kind=r.kind==Kind::Offer?"OFFER":r.kind==Kind::Configured?"CONFIGURED":r.kind==Kind::Visible?"VISIBLE":"REVOKE";
    std::ostringstream b;b.imbue(std::locale::classic());
    b<<"H2V1 "<<kind<<' '<<challenge<<' '<<s.attempt<<' '<<s.revision<<' '<<std::hex<<std::setw(16)<<std::setfill('0')
        <<static_cast<uint64_t>(s.generation)<<std::dec<<' '<<s.epoch<<' '<<s.codec<<' '<<s.width<<' '<<s.height<<' '<<s.fpsMilli;
    if(r.kind!=Kind::Offer)b<<' '<<r.decoder;
    if(r.kind==Kind::Visible){const auto& o=*r.output;b<<' '<<r.ordinal<<' '<<o.width<<' '<<o.height<<' '<<o.cropMask
        <<' '<<o.left<<' '<<o.top<<' '<<o.right<<' '<<o.bottom;}
    b<<'\n';auto line=b.str();return line.size()<=MaxLineBytes?line:std::string{};
}
} // namespace vrfusion_native::h2::wire
