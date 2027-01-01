#pragma once
#include "kinect_metadata_match.h"
#include "audio_format_metadata.h"

// Local, identifier-free report boundary for C4. Inputs are ephemeral PnP/SDK
// snapshots; a match is metadata association, not microphone ownership/health.
namespace vrfusion::kinect_audio_metadata {
using namespace kinect_metadata;
inline constexpr size_t MaxCaptureEndpoints=64;
struct CameraContainer {
    uint32_t camera=0; std::wstring container;
    bool operator==(const CameraContainer& b)const{return camera==b.camera&&container==b.container;}
};
struct AudioRoot {
    uint32_t node=0,hub=0; std::wstring id,container; bool ready=false;
    bool operator==(const AudioRoot& b)const{return node==b.node&&hub==b.hub&&id==b.id&&container==b.container&&ready==b.ready;}
};
struct CaptureEndpoint {
    std::wstring id,container; uint32_t root=0; std::optional<uint32_t> propertyRoot; std::optional<audio_format_metadata::Format> format;
    bool operator==(const CaptureEndpoint& b)const{return id==b.id&&container==b.container&&root==b.root&&propertyRoot==b.propertyRoot&&format==b.format;}
};
struct AudioSnapshot {
    bool complete=false; std::vector<CameraContainer> cameras;
    std::vector<AudioRoot> roots; std::vector<CaptureEndpoint> capture;
    bool operator==(const AudioSnapshot& b)const{return complete==b.complete&&cameras==b.cameras&&roots==b.roots&&capture==b.capture;}
};
enum class Association { Unknown,Unavailable,Ambiguous,TopologyOnly,Matched };
enum class Reason { None,CameraNotReady,CameraBranchUnknown,SharedCameraHub,AudioRootMissing,AudioRootAmbiguous,RootContainerMismatch,RootNotStarted,CaptureMissing,CaptureAmbiguous,CaptureContainerMismatch,CaptureContainerUnknown,SharedContainer };
struct AudioReport {size_t sdkIndex=0,uiAlias=0;Association association=Association::Unknown;Reason reason=Reason::None;std::optional<audio_format_metadata::Format> format;};
inline bool ValidAudio(const Snapshot& s,const AudioSnapshot& a){
    if(!a.complete||a.cameras.size()!=s.pnp.size()||a.roots.size()>MaxSensors||a.capture.size()>MaxCaptureEndpoints)return false;
    for(size_t i=0;i<a.cameras.size();++i){const auto& c=a.cameras[i];if(c.camera!=s.pnp[i].alias||!ValidId(c.container))return false;}
    for(size_t i=0;i<a.roots.size();++i){const auto& r=a.roots[i];if(!r.node||!r.hub||r.node==r.hub||!ValidId(r.id)||!ValidId(r.container))return false;
        for(size_t j=0;j<i;++j)if(a.roots[j].node==r.node||a.roots[j].id==r.id||a.roots[j].node==r.hub||a.roots[j].hub==r.node)return false;
        for(const auto& camera:s.pnp)if(camera.alias==r.node||camera.alias==r.hub)return false;
    }
    for(size_t i=0;i<a.capture.size();++i){const auto& e=a.capture[i];if(!ValidId(e.id)||(!e.container.empty()&&!ValidId(e.container)))return false;
        for(size_t j=0;j<i;++j)if(a.capture[j].id==e.id)return false;
        if(e.root&&std::none_of(a.roots.begin(),a.roots.end(),[&](const AudioRoot& r){return r.node==e.root;}))return false;
        // If the implementing PnP instance property is available, a different
        // ancestry is contradictory even on an otherwise unrelated endpoint.
        if(e.propertyRoot&&*e.propertyRoot!=e.root)return false;
        if(e.format&&(!e.root||!audio_format_metadata::Valid(*e.format)))return false;
    }
    return true;
}
inline std::optional<std::vector<AudioReport>> CompareAudio(const Snapshot& a,const AudioSnapshot& aa,const Snapshot& b,const AudioSnapshot& ab){
    const auto reports=Compare(a,b);if(!reports||!ValidAudio(a,aa)||!ValidAudio(b,ab)||!(aa==ab))return {};
    std::vector<AudioReport> out;
    for(const auto& r:*reports){
        AudioReport ar{r.sdkIndex,r.uiAlias,Association::Unknown,Reason::None,std::nullopt};
        if(!MetadataReady(r)){ar.reason=Reason::CameraNotReady;out.push_back(ar);continue;}
        const auto mapped=a.sdk[r.sdkIndex-1].cameraAlias;
        const auto camera=std::find_if(a.pnp.begin(),a.pnp.end(),[&](const Camera& c){return c.alias==mapped;});
        if(camera==a.pnp.end()||std::any_of(a.pnp.begin(),a.pnp.end(),[](const Camera& c){return !ValidBranch(c.alias,c.branch);})){ar.reason=Reason::CameraBranchUnknown;out.push_back(ar);continue;}
        const auto hub=camera->branch.front().alias;
        if(std::count_if(a.pnp.begin(),a.pnp.end(),[&](const Camera& c){return c.branch.front().alias==hub;})!=1){ar.association=Association::Ambiguous;ar.reason=Reason::SharedCameraHub;out.push_back(ar);continue;}
        const auto container=aa.cameras[static_cast<size_t>(camera-a.pnp.begin())].container;
        const auto n=std::count_if(aa.roots.begin(),aa.roots.end(),[&](const AudioRoot& root){return root.hub==hub;});
        if(n!=1){ar.association=n==0?Association::Unavailable:Association::Ambiguous;ar.reason=n==0?Reason::AudioRootMissing:Reason::AudioRootAmbiguous;out.push_back(ar);continue;}
        const auto root=std::find_if(aa.roots.begin(),aa.roots.end(),[&](const AudioRoot& x){return x.hub==hub;});
        if(root->container!=container||!root->ready){ar.reason=root->container!=container?Reason::RootContainerMismatch:Reason::RootNotStarted;out.push_back(ar);continue;}
        const auto count=std::count_if(aa.capture.begin(),aa.capture.end(),[&](const CaptureEndpoint& e){return e.root==root->node;});
        if(count!=1){ar.association=count==0?Association::Unavailable:Association::Ambiguous;ar.reason=count==0?Reason::CaptureMissing:Reason::CaptureAmbiguous;out.push_back(ar);continue;}
        const auto ep=std::find_if(aa.capture.begin(),aa.capture.end(),[&](const CaptureEndpoint& e){return e.root==root->node;});
        if(ep->container==container&&std::count_if(aa.cameras.begin(),aa.cameras.end(),[&](const CameraContainer& c){return c.container==container;})==1)ar.association=Association::Matched;
        else{
            // Exact unique topology is a useful diagnostic even when Windows
            // reports a different, missing, or non-unique container. Never
            // treat it as an eligible route or device/stream handover.
            ar.association=Association::TopologyOnly;
            ar.reason=ep->container.empty()?Reason::CaptureContainerUnknown:
                ep->container!=container?Reason::CaptureContainerMismatch:Reason::SharedContainer;
        }
        ar.format=ep->format;
        out.push_back(ar);
    }
    return out;
}
} // namespace vrfusion::kinect_audio_metadata
