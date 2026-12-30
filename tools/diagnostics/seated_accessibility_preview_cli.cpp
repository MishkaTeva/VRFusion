#include "../../driver_vrfusion/src/seated_accessibility_preview.h"
#include <charconv>
#include <iomanip>
#include <iostream>
#include <locale>
#include <string>
#include <string_view>
#include <vector>
#ifdef _WIN32
#include <cstdio>
#include <fcntl.h>
#include <io.h>
#endif

using namespace vrfusion;
namespace {
constexpr std::size_t kMaxBytes=16384,kMaxLines=128,kMaxLine=192;

bool Decimal(std::string_view text,uint64_t& value) {
    if(text.empty()||(text.size()>1&&text.front()=='0'))return false;
    for(char c:text)if(c<'0'||c>'9')return false;
    auto r=std::from_chars(text.data(),text.data()+text.size(),value);
    return r.ec==std::errc{}&&r.ptr==text.data()+text.size();
}
bool Flag(std::string_view text,bool& value) {
    if(text=="0"){value=false;return true;}
    if(text=="1"){value=true;return true;}
    return false;
}
bool Axis(std::string_view text,double& axis) {
    const bool neg=!text.empty()&&text.front()=='-';
    if(neg)text.remove_prefix(1);
    uint64_t n=0;
    if(!Decimal(text,n)||n>1000||(neg&&n==0))return false;
    axis=static_cast<double>(n)/1000.0*(neg?-1.:1.);
    return true;
}
bool Tokens(const std::string& line,std::vector<std::string_view>& tokens) {
    if(line.empty()||line.size()>kMaxLine||line.front()==' '||line.back()==' ')return false;
    std::size_t start=0;
    for(std::size_t i=0;i<line.size();++i) {
        const unsigned char c=static_cast<unsigned char>(line[i]);
        if(c<32||c>126)return false;
        if(c==' ') {
            if(i==start)return false;
            tokens.emplace_back(line.data()+start,i-start);start=i+1;
        }
    }
    tokens.emplace_back(line.data()+start,line.size()-start);
    return true;
}
const char* Name(SeatedPreviewState state) {
    switch(state) {
        case SeatedPreviewState::Rejected:return "rejected";
        case SeatedPreviewState::AwaitNeutral:return "await_neutral";
        case SeatedPreviewState::Preview:return "preview";
        case SeatedPreviewState::Revoked:return "revoked";
    }
    return "rejected";
}
bool Execute(SeatedAccessibilityPreview& gate,const std::string& line,SeatedPreviewResult& result) {
    std::vector<std::string_view> t;
    if(!Tokens(line,t)||t.size()<4)return false;
    SeatedPreviewScope scope;
    if(!Decimal(t[1],scope.ownerEpoch)||!Decimal(t[2],scope.routeEpoch)||!Decimal(t[3],scope.ticket))return false;
    uint64_t now=0;
    bool optIn=false,connected=false;
    if(t[0]=="BEGIN"&&t.size()==6&&Decimal(t[4],now)&&Flag(t[5],optIn)) {
        result=gate.Begin(scope,optIn,now);return true;
    }
    if(t[0]=="SAMPLE"&&t.size()==12) {
        SeatedPreviewSample sample;
        sample.scope=scope;
        if(!Decimal(t[4],sample.sequence)||!Decimal(t[5],sample.capturedAtMs)||
           !Decimal(t[6],sample.receivedAtMs)||!Flag(t[7],sample.connected)||
           !Flag(t[8],sample.optIn)||!Flag(t[9],sample.axesKnown)||
           !Axis(t[10],sample.heightAxis)||!Axis(t[11],sample.leanAxis))return false;
        result=gate.Sample(sample);return true;
    }
    if((t[0]=="POLL"||t[0]=="RESET")&&t.size()==7&&Decimal(t[4],now)&&Flag(t[5],connected)&&Flag(t[6],optIn)) {
        result=t[0]=="POLL"?gate.Poll(scope,now,connected,optIn):gate.ResetNeutral(scope,now,connected,optIn);
        return true;
    }
    if(t[0]=="REVOKE"&&t.size()==4) { result=gate.Revoke(scope);return true; }
    return false;
}
int Reject() {std::cerr<<"invalid seated preview script\n";return 2;}
}
int main(int argc,char** argv) {
    if(argc==2&&std::string_view(argv[1])=="--help") {
        std::cout<<"Explicit synthetic advisory preview only; no live input, pose, floor or settings writes.\n"
                 <<"Use --synthetic-preview and complete LF/CRLF stdin records: owner route ticket are nonzero opaque synthetic lifetimes.\n"
                 <<"BEGIN owner route ticket now_ms opt_in\n"
                 <<"SAMPLE owner route ticket seq capture_ms receipt_ms connected opt_in known height_permille lean_permille\n"
                 <<"POLL or RESET owner route ticket now_ms connected opt_in\n"
                 <<"REVOKE owner route ticket\n"
                 <<"Flags 0/1; axes -1000..1000; strictly fresh samples (<100ms), neutral re-arm, no automatic application.\n";
        return 0;
    }
    if(argc!=2||std::string_view(argv[1])!="--synthetic-preview")return Reject();
#ifdef _WIN32
    // Process-local stream mode only: do not let Ctrl-Z hide extra input or
    // platform newline translation change otherwise identical evidence.
    if(_setmode(_fileno(stdin),_O_BINARY)==-1||_setmode(_fileno(stdout),_O_BINARY)==-1)return Reject();
#endif
    // Bound stdin before processing; no file/endpoint or interactive device.
    std::string line;
    std::vector<std::string> lines;
    std::size_t bytes=0;
    char c=0;
    while(std::cin.get(c)) {
        if(++bytes>kMaxBytes)return Reject();
        if(c=='\n') {
            if(!line.empty()&&line.back()=='\r')line.pop_back();
            if(line.empty()||lines.size()>=kMaxLines)return Reject();
            lines.push_back(std::move(line));line.clear();
        } else {
            if(line.size()>=kMaxLine)return Reject();
            line.push_back(c);
        }
    }
    if(std::cin.bad()||!std::cin.eof()||!line.empty()||lines.empty())return Reject(); // exact complete LF/CRLF records
    SeatedAccessibilityPreview gate;
    std::vector<SeatedPreviewResult> results;
    for(const auto& record:lines) {
        SeatedPreviewResult result;
        if(!Execute(gate,record,result))return Reject();
        results.push_back(result);
    }
    // Output only after the entire script passed its syntax checks. No raw
    // scopes, tickets, input values, identities, or user-supplied strings.
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"schema\":\"seated_accessibility_preview_v1\",\"advisory_only\":true,\"provenance_verified\":false,\"applies_offsets\":false,\"events\":[";
    std::cout<<std::fixed<<std::setprecision(9);
    for(std::size_t i=0;i<results.size();++i) {
        if(i)std::cout<<',';
        const auto& r=results[i];
        std::cout<<"{\"state\":\""<<Name(r.state)<<"\",\"offset\":";
        if(r.offset)std::cout<<"{\"virtual_height_m\":"<<r.offset->virtualHeightMeters
            <<",\"virtual_lean_deg\":"<<r.offset->virtualLeanDeg
            <<",\"nonzero\":"<<(r.offset->active?"true":"false")<<'}';
        else std::cout<<"null";
        std::cout<<'}';
    }
    std::cout<<"]}\n";
    return 0;
}
