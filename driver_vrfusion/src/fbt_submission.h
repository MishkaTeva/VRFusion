#pragma once
#include <array>
#include <cstdint>
#include <optional>
#include <string>

namespace vrfusion {
// This records completed host submission calls, not physical measurements,
// reception by a game, or simultaneous eight-role sensor data.
struct FbtOutputFlags {bool frozen=false,held=false;};
inline char FbtSubmissionCode(bool connected,bool valid,bool runningOk,FbtOutputFlags flags){
    if(!connected)return 'D';
    if(!valid)return 'I';
    if(flags.frozen)return 'F';
    if(flags.held)return 'H';
    return runningOk?'V':'L';
}
struct FbtSubmissionReport {uint64_t ageMs=0,spanMs=0;std::array<char,8> states{};};
class FbtSubmissionWindow {
    uint64_t start_=0,finish_=0;std::array<char,8> states_{};
    bool present_=false;
    static bool validCode(char c){return c=='-'||c=='D'||c=='I'||c=='F'||c=='H'||c=='V'||c=='L';}
public:
    static constexpr uint64_t MaxSpanMs=100,MaxAgeMs=250;
    void Reset(){start_=finish_=0;states_={};present_=false;}
    bool Commit(uint64_t start,uint64_t finish,const std::array<char,8>& states){
        if(!start||finish<start||finish-start>=MaxSpanMs||(start_&&start<start_)){Reset();return false;}
        for(char c:states)if(!validCode(c)){Reset();return false;}
        start_=start;finish_=finish;states_=states;present_=true;return true;
    }
    std::optional<FbtSubmissionReport> Read(uint64_t now)const{
        if(!present_||now<finish_||now-start_>=MaxAgeMs)return {};
        return FbtSubmissionReport{now-start_,finish_-start_,states_};
    }
};
inline std::string FormatFbtSubmission(const FbtSubmissionReport& r){
    return "1,"+std::to_string(r.ageMs)+","+std::to_string(r.spanMs)+","+std::string(r.states.begin(),r.states.end());
}
}
