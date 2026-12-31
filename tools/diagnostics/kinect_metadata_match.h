#pragma once
#include <algorithm>
#include <cstdint>
#include <cstddef>
#include <optional>
#include <string>
#include <vector>

namespace vrfusion::kinect_metadata {
inline constexpr std::size_t MaxSensors=8,MaxNodes=32,MaxId=512;
enum class Role { Hub,Controller };
enum class MatchKind { None,DirectCamera,ExactNearestHub };
struct Node {
    uint32_t alias=0;
    Role role=Role::Hub;
    bool operator==(const Node& n)const{return alias==n.alias&&role==n.role;}
};
struct Camera {
    uint32_t alias=0;
    std::wstring id; // local ephemeral exact metadata, never serialized
    bool statusKnown=false,started=false,hasProblem=false;
    uint32_t problem=0;
    std::vector<Node> branch;
    bool operator==(const Camera& c)const{
        return alias==c.alias&&id==c.id&&statusKnown==c.statusKnown&&started==c.started&&
            hasProblem==c.hasProblem&&problem==c.problem&&branch==c.branch;
    }
};
struct Sensor {
    std::wstring id; // borrowed SDK connection ID copied locally, never serialized
    bool sdkReady=false;
    uint32_t cameraAlias=0; // zero means no exact verified metadata match
    MatchKind match=MatchKind::None;
    uint32_t sdkHub=0; // exact SDK PnP hub devnode, ephemeral only
    bool operator==(const Sensor& s)const{return id==s.id&&sdkReady==s.sdkReady&&cameraAlias==s.cameraAlias&&match==s.match&&sdkHub==s.sdkHub;}
};
struct Snapshot {
    bool complete=false;
    std::vector<Sensor> sdk;
    std::vector<Camera> pnp;
    bool operator==(const Snapshot& s)const{return complete==s.complete&&sdk==s.sdk&&pnp==s.pnp;}
};
inline bool ValidId(const std::wstring& id){return !id.empty()&&id.size()<=MaxId&&id.find(L'\0')==std::wstring::npos;}
inline bool ValidBranch(uint32_t endpoint,const std::vector<Node>& branch){
    if(branch.size()<2||branch.size()>=MaxNodes||branch.back().role!=Role::Controller)return false;
    for(std::size_t i=0;i<branch.size();++i){
        if(!branch[i].alias||branch[i].alias==endpoint||(i+1<branch.size()&&branch[i].role!=Role::Hub))return false;
        for(std::size_t j=0;j<i;++j)if(branch[i].alias==branch[j].alias)return false;
    }
    return true;
}
inline bool Valid(const Snapshot& s){
    if(!s.complete||s.sdk.size()>MaxSensors||s.pnp.size()>MaxSensors)return false;
    for(std::size_t i=0;i<s.pnp.size();++i){
        const auto& c=s.pnp[i];
        if(!c.alias||!ValidId(c.id)||(!c.branch.empty()&&!ValidBranch(c.alias,c.branch))||
           (c.statusKnown&&(c.hasProblem!=(c.problem!=0)))||
           (!c.statusKnown&&(c.started||c.hasProblem||c.problem)))return false;
        for(std::size_t j=0;j<i;++j){
            const auto& other=s.pnp[j];
            if(c.alias==other.alias||c.id==other.id)return false;
            for(const auto& node:other.branch)if(node.alias==c.alias)return false;
            for(std::size_t x=0;x<c.branch.size();++x){
                if(c.branch[x].alias==other.alias)return false;
                for(std::size_t y=0;y<other.branch.size();++y){
                    if(c.branch[x].alias==other.branch[y].alias){
                        if(c.branch[x].role!=other.branch[y].role)return false;
                        const auto left=x+1<c.branch.size()?c.branch[x+1].alias:0u;
                        const auto right=y+1<other.branch.size()?other.branch[y+1].alias:0u;
                        if(left!=right)return false;
                    }
                }
            }
        }
    }
    for(std::size_t i=0;i<s.sdk.size();++i){
        const auto& entry=s.sdk[i];if(!ValidId(entry.id))return false;
        for(std::size_t j=0;j<i;++j)if(entry.id==s.sdk[j].id||
            (entry.cameraAlias&&entry.cameraAlias==s.sdk[j].cameraAlias))return false;
        if(!entry.cameraAlias){if(entry.match!=MatchKind::None||entry.sdkHub)return false;continue;}
        const auto mapped=std::find_if(s.pnp.begin(),s.pnp.end(),[&](const Camera& c){return c.alias==entry.cameraAlias;});
        if(mapped==s.pnp.end()||(entry.match!=MatchKind::DirectCamera&&entry.match!=MatchKind::ExactNearestHub))return false;
        if(entry.match==MatchKind::DirectCamera&&entry.sdkHub)return false;
        if(entry.match==MatchKind::ExactNearestHub&&(!entry.sdkHub||!ValidBranch(mapped->alias,mapped->branch)||
            mapped->branch.front().alias!=entry.sdkHub))return false;
        if(entry.match==MatchKind::ExactNearestHub){
            if(std::any_of(s.pnp.begin(),s.pnp.end(),[](const Camera& c){return !ValidBranch(c.alias,c.branch);}))return false;
            if(std::count_if(s.pnp.begin(),s.pnp.end(),[&](const Camera& c){return c.branch.front().alias==entry.sdkHub;})!=1)return false;
        }
    }
    return true;
}
struct Report {
    std::size_t sdkIndex=0,uiAlias=0;
    bool sdkReady=false,exactCamera=false,statusKnown=false,started=false,problem=false,branchKnown=false;
    uint32_t problemCode=0;
    MatchKind match=MatchKind::None;
};
inline std::optional<std::vector<Report>> Compare(const Snapshot& a,const Snapshot& b){
    if(!Valid(a)||!Valid(b)||!(a==b))return std::nullopt;
    std::vector<Report> out;
    for(std::size_t i=0;i<a.sdk.size();++i){
        const auto& sensor=a.sdk[i];
        Report r{i+1,1,sensor.sdkReady,false,false,false,false,false,0};
        for(const auto& other:a.sdk)if(other.id<sensor.id)++r.uiAlias; // same ordinal as driver's inventory sort
        for(const auto& c:a.pnp)if(sensor.cameraAlias&&sensor.cameraAlias==c.alias){
            r.exactCamera=true;r.match=sensor.match;r.statusKnown=c.statusKnown;r.started=c.statusKnown&&c.started;
            r.problem=c.statusKnown&&c.hasProblem;r.problemCode=r.problem?c.problem:0;
            r.branchKnown=ValidBranch(c.alias,c.branch);
        }
        out.push_back(r);
    }
    return out;
}
inline bool MetadataReady(const Report& r){
    // Readiness evidence only, not a sensor health/activation authorization.
    return r.sdkReady&&r.exactCamera&&r.statusKnown&&r.started&&!r.problem&&r.branchKnown;
}
} // namespace vrfusion::kinect_metadata
