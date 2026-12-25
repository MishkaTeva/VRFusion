#pragma once
#include <string>
#include <string_view>
#include <vector>

namespace vrfusion {

// Dedicated future PortCls/SysVAD-based VRFusion audio adapter hardware ID.
// Friendly/display names are mutable and are NOT used as identity.
inline constexpr std::wstring_view kVirtualAudioHardwareId=L"ROOT\\VRFUSIONAUDIO";

constexpr wchar_t AsciiUpper(wchar_t c) {
    return c>=L'a' && c<=L'z' ? wchar_t(c-L'a'+L'A') : c;
}
inline bool IsVirtualAudioHardwareId(std::wstring_view id) {
    if(id.size()!=kVirtualAudioHardwareId.size())return false;
    for(std::size_t i=0;i<id.size();++i)
        if(AsciiUpper(id[i])!=kVirtualAudioHardwareId[i])return false;
    return true;
}

enum class AudioEndpointFlow { Playback, Recording };
struct AudioEndpointCandidate {
    AudioEndpointFlow flow;
    std::wstring endpointId;  // opaque IMMDevice::GetId value
    std::wstring adapterId;   // canonical active PnP ancestor instance ID
    bool active=false;
    bool dedicated=false;     // verified exact hardware ID, not user-provided name
};
struct AudioEndpointPair {
    std::wstring playbackId,recordingId;
    bool Valid() const { return !playbackId.empty()&&!recordingId.empty()&&playbackId!=recordingId; }
};

// Fail closed for a missing role, duplicated role, or unrelated adapters.
// A half-present/misnamed/disabled device is not a verified HMD pair.
inline AudioEndpointPair SelectDedicatedAudioPair(const std::vector<AudioEndpointCandidate>& candidates) {
    const AudioEndpointCandidate* playback=nullptr;
    const AudioEndpointCandidate* recording=nullptr;
    for(const auto& item:candidates) {
        if(!item.active||!item.dedicated||item.endpointId.empty()||item.adapterId.empty())continue;
        if(item.flow==AudioEndpointFlow::Playback) {
            if(playback)return {};
            playback=&item;
        } else {
            if(recording)return {};
            recording=&item;
        }
    }
    if(!playback||!recording||playback->adapterId!=recording->adapterId||
        playback->endpointId==recording->endpointId)return {};
    return {playback->endpointId,recording->endpointId};
}

} // namespace vrfusion
