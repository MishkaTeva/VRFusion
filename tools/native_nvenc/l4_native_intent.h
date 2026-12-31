#pragma once
#include "../../driver_vrfusion/src/l4_session_contract.h"
#include <string_view>

namespace vrfusion_native::l4 {
using vrfusion::l4::session::Process;
inline bool Decimal(std::wstring_view s,uint64_t max,uint64_t& value){
    value=0;if(s.empty()||s.front()==L'0')return false;
    for(const auto ch:s){
        if(ch<L'0'||ch>L'9')return false;
        const auto digit=static_cast<uint64_t>(ch-L'0');
        if(digit>max||value>(max-digit)/10)return false;
        value=value*10+digit;
    }
    return value!=0;
}
inline Process ParseProducer(std::wstring_view value){
    const auto separator=value.find(L':');
    if(separator==std::wstring_view::npos)return {};
    uint64_t pid=0,created=0;
    if(!Decimal(value.substr(0,separator),UINT32_MAX,pid)||
       !Decimal(value.substr(separator+1),UINT64_MAX,created))return {};
    return {static_cast<uint32_t>(pid),0,created};
}
inline bool Allowed(Process owner,bool hevc,bool baseHdr10,bool ownedStop,bool conflictingPreview){
    return vrfusion::l4::session::Valid(owner)&&hevc&&baseHdr10&&ownedStop&&!conflictingPreview;
}
} // namespace vrfusion_native::l4
