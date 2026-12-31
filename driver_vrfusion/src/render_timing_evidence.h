#pragma once
#include <array>
#include <cmath>
#include <cstdint>
#include <optional>
#include <string>

namespace vrfusion {
// A1 read-only diagnostic: ID/time coincidences are evidence only, not a
// contractual correlation between the app render and final composite texture.
namespace render_evidence {
constexpr uint64_t kMaxAgeUs=250000,kMaxQueryUs=100000,kRetryUs=500000;
constexpr size_t kPresentCapacity=32,kTimingCapacity=8;
struct Scope {
    uint64_t epoch=0,generation=0;
    bool valid()const noexcept{return epoch&&generation&&generation!=UINT64_MAX;}
    bool operator==(const Scope& r)const noexcept{return epoch==r.epoch&&generation==r.generation;}
};
struct Present {uint64_t id=0,at=0;double vsync=0;};
struct Timing {uint32_t id=0;double system=0;bool validPose=false,flagged=false,multiple=false;};
struct PresentBatch {std::array<Present,kPresentCapacity> entries{};size_t count=0;};
struct TimingBatch {std::array<Timing,kTimingCapacity> entries{};size_t count=0;};
struct Report {uint64_t presents=0,timings=0,poses=0,idMatches=0,nearTimeMatches=0,both=0,flagged=0,multiple=0;};
inline bool finiteTime(double t)noexcept{return std::isfinite(t)&&t>0&&t<1e12;}
inline bool properPose(const float (&m)[3][4],bool valid,bool connected,bool running)noexcept{
    if(!valid||!connected||!running)return false;
    for(const auto& row:m)for(float v:row)if(!std::isfinite(v))return false;
    for(size_t i=0;i<3;++i)for(size_t j=0;j<3;++j){
        double dot=0;for(size_t k=0;k<3;++k)dot+=double(m[i][k])*m[j][k];
        if(std::fabs(dot-(i==j?1.0:0.0))>0.015)return false;
    }
    const double d=double(m[0][0])*(double(m[1][1])*m[2][2]-double(m[1][2])*m[2][1])
        -double(m[0][1])*(double(m[1][0])*m[2][2]-double(m[1][2])*m[2][0])
        +double(m[0][2])*(double(m[1][0])*m[2][1]-double(m[1][1])*m[2][0]);
    return std::fabs(d-1.0)<=0.025;
}
class PresentRing {
    Scope scope_{};std::array<Present,kPresentCapacity> samples_{};size_t next_=0,count_=0;
public:
    void Clear()noexcept{scope_={};next_=count_=0;}
    void Observe(Scope s,uint64_t at,uint64_t id,double vsync,bool full)noexcept{
        if(!s.valid()||!at||!full||!id||!finiteTime(vsync)){Clear();return;}
        if(!(scope_==s)||(count_&&at<=samples_[(next_+kPresentCapacity-1)%kPresentCapacity].at)){Clear();scope_=s;}
        samples_[next_]={id,at,vsync};next_=(next_+1)%kPresentCapacity;if(count_<kPresentCapacity)++count_;
    }
    PresentBatch Read(Scope s,uint64_t at)const noexcept{
        PresentBatch b{};if(!(scope_==s)||!s.valid())return b;
        for(size_t i=0;i<count_;++i){auto row=samples_[(next_+kPresentCapacity-1-i)%kPresentCapacity];
            if(row.at>at){return {};}if(at-row.at>=kMaxAgeUs)break;b.entries[b.count++]=row;}
        return b;
    }
};
inline std::optional<Report> Compare(const PresentBatch& p,const TimingBatch& t)noexcept{
    if(!p.count||p.count>kPresentCapacity||!t.count||t.count>kTimingCapacity)return {};
    Report r{};r.presents=p.count;r.timings=t.count;
    for(size_t i=0;i<t.count;++i){
        auto a=t.entries[i];if(!finiteTime(a.system)||(i&&a.system<=t.entries[i-1].system))return {};
        r.poses+=a.validPose;r.flagged+=a.flagged;r.multiple+=a.multiple;
        if(!a.validPose)continue;
        size_t ids=0,times=0,idx=0,tidx=0,sourceIds=0,sourceTimes=0;
        for(size_t j=0;j<p.count;++j){
            if(!finiteTime(p.entries[j].vsync))return {};
            if(uint64_t(a.id)==p.entries[j].id){++ids;idx=j;}
            if(std::fabs(a.system-p.entries[j].vsync)<=0.001){++times;tidx=j;}
        }
        // Reject many-to-one coincidences, even if a duplicate row has invalid pose.
        if(ids==1)for(size_t k=0;k<t.count;++k)if(t.entries[k].id==p.entries[idx].id)++sourceIds;
        if(times==1)for(size_t k=0;k<t.count;++k)if(std::fabs(t.entries[k].system-p.entries[tidx].vsync)<=0.001)++sourceTimes;
        bool id=ids==1&&sourceIds==1,time=times==1&&sourceTimes==1;
        r.idMatches+=id;r.nearTimeMatches+=time;r.both+=id&&time&&idx==tidx;
    }
    return r;
}
inline std::string Format(const Report& r,uint64_t age){
    auto n=[](uint64_t v){return std::to_string(v);};
    return "RENDER_TIMING_V1:"+n(r.presents)+","+n(r.timings)+","+n(r.poses)+","+n(r.idMatches)+","+n(r.nearTimeMatches)+","+n(r.both)+","+n(r.flagged)+","+n(r.multiple)+","+n(age);
}
// External mutex serializes only state changes, never the runtime host query.
class QueryGate {
public:
    struct Ticket {Scope scope{};uint64_t sequence=0,requested=0;};
    std::string Request(Scope s,uint64_t now){
        Reconcile(s,now);
        if(!s.valid()||!now||!(scope_==s)||now<high_)return "RENDER_TIMING_V1:UNKNOWN";
        if(latest_&&now>=completed_&&now-completed_<kMaxAgeUs)return Format(*latest_,now-completed_);
        if(pending_||running_)return "RENDER_TIMING_V1:PENDING";
        if(lastRequest_&&now-lastRequest_<kRetryUs)return "RENDER_TIMING_V1:UNKNOWN";
        if(sequence_==UINT64_MAX)return "RENDER_TIMING_V1:UNKNOWN";
        ticket_={s,++sequence_,now};lastRequest_=now;pending_=true;
        return "RENDER_TIMING_V1:PENDING";
    }
    std::optional<Ticket> Take(Scope s,uint64_t now){
        Reconcile(s,now);if(!pending_)return {};
        pending_=false;running_=true;return ticket_;
    }
    void Complete(const Ticket& t,Scope s,uint64_t now,std::optional<Report> report){
        Reconcile(s,now);
        if(!running_||ticket_.sequence!=t.sequence||!(ticket_.scope==t.scope)||!(s==t.scope))return;
        running_=false;
        if(now<t.requested||now-t.requested>=kMaxQueryUs){latest_.reset();return;}
        latest_=report;completed_=now;
    }
private:
    Scope scope_{};Ticket ticket_{};uint64_t sequence_=0,high_=0,lastRequest_=0,completed_=0;
    bool pending_=false,running_=false;std::optional<Report> latest_;
    void Reconcile(Scope s,uint64_t now){
        if(!s.valid()||!now||now<high_||!(s==scope_)){
            scope_=s;ticket_={};pending_=running_=false;latest_.reset();lastRequest_=completed_=0;
        }
        if(now>high_)high_=now;
        if(now<high_){scope_={};return;}
        if((pending_||running_)&&(now<ticket_.requested||now-ticket_.requested>=kMaxQueryUs)){pending_=running_=false;latest_.reset();}
        if(latest_&&(now<completed_||now-completed_>=kMaxAgeUs))latest_.reset();
    }
};
}
}
