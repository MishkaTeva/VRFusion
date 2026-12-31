#pragma once
#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <iterator>
#include <string>

namespace vrfusion {
// Temporal diagnostics for actual published 3x3 depth coverage only.
// A short, fixed-size window; no image, player identity, acquisition requests,
// persistence, safety inference or automatic setting changes.
struct DepthStabilityReport {
    unsigned count=0;
    uint64_t spanMs=0,ageMs=0;
    std::array<unsigned,9> low{},high{};
};
class DepthStabilityWindow {
    struct Entry {uint64_t at=0;std::array<unsigned,9> values{};};
    std::array<Entry,64> entries_{};
    size_t next_=0,count_=0;
    uint64_t last_=0;
    std::optional<uint64_t> tilt_;
public:
    static constexpr uint64_t HorizonMs=2000, MaxGapMs=300, MinSpanMs=750;
    static constexpr unsigned MinCount=8;
    void Reset(){next_=count_=0;last_=0;tilt_.reset();}
    bool Observe(uint64_t at,uint64_t now,std::optional<uint64_t> tilt,const int (&cells)[9]){
        if(!tilt||!at||at>now||now-at>=MaxGapMs||std::any_of(std::begin(cells),std::end(cells),[](int v){return v<0||v>100;})){Reset();return false;}
        if(tilt_!=tilt||at<last_||(last_&&at-last_>=MaxGapMs))Reset();
        if(at==last_)return false; // repeated receipt is not a new depth sample
        tilt_=tilt;last_=at;auto& e=entries_[next_];e.at=at;
        for(size_t i=0;i<9;++i)e.values[i]=static_cast<unsigned>(cells[i]);
        next_=(next_+1)%entries_.size();if(count_<entries_.size())++count_;return true;
    }
    std::optional<DepthStabilityReport> Report(uint64_t now,std::optional<uint64_t> tilt)const{
        if(!tilt||tilt!=tilt_||!last_||now<last_||now-last_>=MaxGapMs)return {};
        DepthStabilityReport r;r.ageMs=now-last_;r.low.fill(100);
        uint64_t oldest=last_;
        for(size_t i=0;i<count_;++i){const auto& e=entries_[(next_+entries_.size()-1-i)%entries_.size()];
            if(e.at>now||now-e.at>=HorizonMs)break;
            ++r.count;oldest=e.at;
            for(size_t j=0;j<9;++j){r.low[j]=(std::min)(r.low[j],e.values[j]);r.high[j]=(std::max)(r.high[j],e.values[j]);}
        }
        r.spanMs=last_-oldest;
        if(r.count<MinCount||r.spanMs<MinSpanMs)return {};
        return r;
    }
};
inline std::string FormatDepthStability(const DepthStabilityReport& r){
    std::string s="1,"+std::to_string(r.count)+","+std::to_string(r.spanMs)+","+std::to_string(r.ageMs);
    for(size_t i=0;i<9;++i)s+=","+std::to_string(r.low[i])+","+std::to_string(r.high[i]);
    return s;
}
}
