#pragma once
#include <cstddef>
#include <cstdint>

namespace vrfusion::l4 {
// New experimental layout, NOT VGS2. Scene and camera live in disjoint
// regions of ONE keyed allocation. No camera plane can be observed through
// an ordinary 2160x1080 native stream.
inline constexpr uint32_t Width=2160,SceneHeight=1080,CameraWidth=640,CameraHeight=480;
inline constexpr uint32_t AtlasHeight=SceneHeight+CameraHeight,Format=28; // RGBA8 UNORM
inline constexpr uint32_t EyeWidth=1080,PipWidth=320,PipHeight=240,PipX=380,PipY=780;
inline constexpr size_t CameraBytes=size_t(CameraWidth)*CameraHeight*4;
inline constexpr size_t AtlasBytes=size_t(Width)*AtlasHeight*4;
static_assert(PipX+PipWidth<=EyeWidth&&PipY+PipHeight<=SceneHeight);
static_assert(!(PipX&1)&&!(PipY&1)&&!(PipWidth&1)&&!(PipHeight&1));
enum class Interpretation:uint32_t {
    Unknown=0,SyntheticSrgbFull709=1,ExplicitLegacySrgbFull709Assumption=2
};
// Scope values are correlation, not authentication. A later real caller
// must establish its independent owned session and exact acquired key first.
struct Receipt {
    uint64_t generation=0,sequence=0,epoch=0,qpc=0;
    uint64_t cameraSelection=0,cameraSequence=0,cameraAtMs=0,publishedAtMs=0;
    Interpretation interpretation=Interpretation::Unknown;
    bool cameraPresent=false;
};
struct Expected {
    uint64_t generation=0,sequence=0,epoch=0,qpc=0,cameraSelection=0;
    Interpretation interpretation=Interpretation::Unknown;
    bool explicitOwnedSession=false;
};
inline bool Known(Interpretation i){
    return i==Interpretation::SyntheticSrgbFull709||i==Interpretation::ExplicitLegacySrgbFull709Assumption;
}
inline bool ValidateHeld(const Receipt& r,const Expected& expected,uint64_t nowMs){
    if(!expected.explicitOwnedSession||!r.generation||!r.sequence||!r.qpc||
       r.generation!=expected.generation||r.sequence!=expected.sequence||r.epoch!=expected.epoch||
       r.qpc!=expected.qpc||r.cameraSelection!=expected.cameraSelection||
       (r.cameraSelection&7u)!=4u||!Known(r.interpretation)||r.interpretation!=expected.interpretation||
       !r.publishedAtMs||nowMs<r.publishedAtMs||nowMs-r.publishedAtMs>=250)return false;
    // Standby is a wholly black atlas, with no dangling camera metadata.
    if(r.epoch&1)return !r.cameraPresent&&!r.cameraSequence&&!r.cameraAtMs;
    // This is an explicit PiP route. Never silently accept scene-only output.
    return r.cameraPresent&&r.cameraSequence&&r.cameraAtMs&&r.cameraAtMs<=r.publishedAtMs&&
           nowMs>=r.cameraAtMs&&nowMs-r.cameraAtMs<500;
}
} // namespace vrfusion::l4
