#include "../driver_vrfusion/src/audio_endpoint_policy.h"
#include <cassert>
#include <cstdio>

using namespace vrfusion;

int main() {
    assert(IsVirtualAudioHardwareId(L"ROOT\\VRFUSIONAUDIO"));
    assert(IsVirtualAudioHardwareId(L"root\\vrfusionaudio"));
    assert(!IsVirtualAudioHardwareId(L"ROOT\\VRFUSIONAUDIO123"));
    assert(!IsVirtualAudioHardwareId(L"ROOT\\SYSVAD"));
    assert(!IsVirtualAudioHardwareId(L"VRFusion Headphones"));
    const AudioEndpointCandidate p{AudioEndpointFlow::Playback,L"opaque-render",L"adapter-a",true,true};
    const AudioEndpointCandidate r{AudioEndpointFlow::Recording,L"opaque-capture",L"adapter-a",true,true};
    const AudioEndpointCandidate outside{AudioEndpointFlow::Playback,L"physical-output",L"other",true,false};
    auto pair=SelectDedicatedAudioPair({outside,p,r});
    assert(pair.Valid()&&pair.playbackId==p.endpointId&&pair.recordingId==r.endpointId);
    assert(!SelectDedicatedAudioPair({}).Valid());
    assert(!SelectDedicatedAudioPair({outside,r}).Valid());
    assert(!SelectDedicatedAudioPair({p}).Valid());
    auto disabled=r;disabled.active=false;
    assert(!SelectDedicatedAudioPair({p,disabled}).Valid());
    auto unrelated=r;unrelated.adapterId=L"adapter-b";
    assert(!SelectDedicatedAudioPair({p,unrelated}).Valid());
    auto sameEndpoint=r;sameEndpoint.endpointId=p.endpointId;
    assert(!SelectDedicatedAudioPair({p,sameEndpoint}).Valid());
    assert(!SelectDedicatedAudioPair({p,p,r}).Valid());
    assert(!SelectDedicatedAudioPair({p,r,r}).Valid());
    auto invalid=p;invalid.endpointId.clear();
    assert(!SelectDedicatedAudioPair({invalid,r}).Valid());
    pair=SelectDedicatedAudioPair({p,r,disabled});assert(pair.Valid());
    std::puts("dedicated audio endpoint identity: independent flows, exact adapter, active pair and fail-closed ambiguity passed");
}
