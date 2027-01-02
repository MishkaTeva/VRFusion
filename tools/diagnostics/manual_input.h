#pragma once

// Shared framing and finite numeric grammar for explicit offline diagnostics.
// This layer is independent of every fitter: no devices, paths, logging,
// persistence, provenance assertions or interpretation of measurement values.
#include <array>
#include <charconv>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <istream>
#include <limits>
#include <string>
#include <string_view>

namespace vrfusion_diag::manual_input {

enum class Read { Line, End, Invalid };

// A complete printable ASCII line is terminated by LF or CRLF. The content
// cap excludes both terminators, the total cap includes every observed byte.
// A partial final line or a lone/embedded CR is never a valid observation.
inline Read read_line(std::istream& input,std::string& line,std::size_t& total,
                      std::size_t maxContent,std::size_t maxTotal,bool allowEmpty=true){
    line.clear();
    bool carriageReturn=false;
    for(;;){
        const int c=input.get();
        if(c==std::char_traits<char>::eof())
            return input.eof()&&!input.bad()&&line.empty()&&!carriageReturn?Read::End:Read::Invalid;
        if(total>=maxTotal)return Read::Invalid;
        ++total;
        if(c=='\n')return allowEmpty||!line.empty()?Read::Line:Read::Invalid;
        if(carriageReturn)return Read::Invalid;
        if(c=='\r'){carriageReturn=true;continue;}
        if(line.size()>=maxContent||c<0x20||c>0x7e)return Read::Invalid;
        line.push_back(static_cast<char>(c));
    }
}

// Exactly N nonempty length-bounded tokens separated by one ASCII space.
template<std::size_t N>
bool split_exact(std::string_view line,std::array<std::string_view,N>& fields,std::size_t maxToken){
    static_assert(N>0);
    for(std::size_t i=0;i<N;++i){
        const auto sep=line.find(' ');
        if((i+1==N)!=(sep==std::string_view::npos))return false;
        const auto token=line.substr(0,sep);
        if(token.empty()||token.size()>maxToken)return false;
        fields[i]=token;
        if(sep!=std::string_view::npos)line.remove_prefix(sep+1);
    }
    return true;
}

inline bool digit(char c) noexcept{return c>='0'&&c<='9';}

// Canonical unsigned decimal; never accept signs, leading zeroes, implicit
// octal/hex, partially parsed tokens or uint64 overflow.
inline bool unsigned_integer(std::string_view token,uint64_t& value,bool positive=false) noexcept {
    if(token.empty()||token.size()>20||(token.size()>1&&token.front()=='0'))return false;
    for(char c:token)if(!digit(c))return false;
    uint64_t parsed=0;
    const auto r=std::from_chars(token.data(),token.data()+token.size(),parsed);
    if(r.ec!=std::errc{}||r.ptr!=token.data()+token.size()||(positive&&!parsed))return false;
    value=parsed;
    return true;
}
inline bool positive_integer(std::string_view token,uint64_t& value) noexcept {
    return unsigned_integer(token,value,true);
}

// Complete finite decimal/exponent grammar, including the existing optional
// leading plus and signed zero. Reject nonzero underflow to zero as well as
// overflow/NaN/Inf, hex, comma decimal, suffix and partial parsing.
// from_chars is locale-independent and needs no per-token string or stream.
inline bool finite_decimal(std::string_view token,double& value,std::size_t maxToken=48) noexcept {
    if(token.empty()||token.size()>maxToken)return false;
    std::size_t i=0,digits=0;
    bool nonzero=false;
    if(token[i]=='+'||token[i]=='-')++i;
    auto mantissaDigits=[&](){
        while(i<token.size()&&digit(token[i])){nonzero|=token[i]!='0';++digits;++i;}
    };
    mantissaDigits();
    if(i<token.size()&&token[i]=='.'){++i;mantissaDigits();}
    if(!digits)return false;
    if(i<token.size()&&(token[i]=='e'||token[i]=='E')){
        ++i;
        if(i<token.size()&&(token[i]=='+'||token[i]=='-'))++i;
        const auto start=i;
        while(i<token.size()&&digit(token[i]))++i;
        if(i==start)return false;
    }
    if(i!=token.size())return false;
    if(token.front()=='+')token.remove_prefix(1); // from_chars omits leading +
    double parsed=0.;
    const auto r=std::from_chars(token.data(),token.data()+token.size(),parsed,std::chars_format::general);
    if(r.ec!=std::errc{}||r.ptr!=token.data()+token.size()||!std::isfinite(parsed)||(nonzero&&parsed==0.))return false;
    value=parsed;
    return true;
}

// Multipose stores its measurements in native floats. A valid finite double
// is not sufficient if conversion overflows or rounds a nonzero sample to 0.
inline bool finite_float(std::string_view token,double maxAbs,float& value) noexcept {
    double parsed=0.;
    if(!std::isfinite(maxAbs)||maxAbs<0.||!finite_decimal(token,parsed)||
       std::abs(parsed)>maxAbs||std::abs(parsed)>std::numeric_limits<float>::max())return false;
    const auto converted=static_cast<float>(parsed);
    if(!std::isfinite(converted)||(parsed!=0.&&converted==0.f))return false;
    value=converted;
    return true;
}

} // namespace vrfusion_diag::manual_input
