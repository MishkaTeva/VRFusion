#pragma once

// C4 offline route/beam readiness preview. No WASAPI open, SDK acquisition,
// capture or playback, endpoint/default-device mutation, AEC, beam control,
// PCM or real head tracking proof. All evidence is supplied by the caller.
#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion::kinect_capture_route_preview {
enum class Provenance { Unknown, Synthetic, DeclaredLocalReceipt };
enum class State { Unknown, No, Yes };
enum class EndpointKind { Unknown, Other, KinectArray };
struct Scope {
    uint64_t session=0, owner=0, routeEpoch=0, sensor=0, endpointGeneration=0;
    Provenance provenance=Provenance::Unknown;
    bool Valid() const noexcept {
        return session!=0&&owner!=0&&routeEpoch!=0&&sensor!=0&&endpointGeneration!=0&&
            (provenance==Provenance::Synthetic||provenance==Provenance::DeclaredLocalReceipt);
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&owner==b.owner&&routeEpoch==b.routeEpoch&&sensor==b.sensor&&
            endpointGeneration==b.endpointGeneration&&provenance==b.provenance;
    }
};
struct Receipt {Scope scope{};uint64_t sequence=0,atMs=0;};
struct Endpoint {
    Receipt receipt{};
    EndpointKind kind=EndpointKind::Unknown;
    State present=State::Unknown,capture=State::Unknown,beamCapability=State::Unknown;
};
struct PhoneRelease {Receipt receipt{};State micStopped=State::Unknown;};
struct Head {
    Receipt receipt{};
    bool selectedMeasuredBody=false;
    // Kinect-local metres: +X right, +Z in front of camera.
    double x=0,z=0;
};
struct Request {
    bool explicitKinectMicOptIn=false, connected=false;
    Scope selected{};
    Endpoint endpoint{};
    PhoneRelease phone{};
    std::optional<Head> head;
    uint64_t nowMs=0;
};
enum class Status { Off,Unknown,ReadyNoBeam,BeamHint };
struct Preview {
    Status status=Status::Unknown;
    std::optional<double> azimuthRad;
    bool captureStarted=false, runtimeBeamApplied=false, aecVerified=false;
};
inline constexpr uint64_t kMaxEndpointAgeMs=1000,kMaxReleaseAgeMs=250,kMaxHeadAgeMs=150;
inline constexpr double kMinZ=.45,kMaxZ=3.8,kMaxRange=4.0;
inline constexpr double kMaxBeamRad=1.047197551196597746; // conservative ±60° reference domain
inline bool Fresh(const Receipt& r,const Scope& selected,uint64_t now,uint64_t maxAge) noexcept {
    return selected.Valid()&&r.scope==selected&&r.sequence!=0&&r.atMs<=now&&now-r.atMs<maxAge;
}
// Pure decision; no grant/lease can be reused as actual input ownership.
inline Preview Evaluate(const Request& r) noexcept {
    if(!r.explicitKinectMicOptIn||!r.connected)return {Status::Off,std::nullopt,false,false,false};
    if(!Fresh(r.endpoint.receipt,r.selected,r.nowMs,kMaxEndpointAgeMs)||
       !Fresh(r.phone.receipt,r.selected,r.nowMs,kMaxReleaseAgeMs)||
       r.endpoint.kind!=EndpointKind::KinectArray||r.endpoint.present!=State::Yes||
       r.endpoint.capture!=State::Yes||r.phone.micStopped!=State::Yes)return {};
    // Readiness only: default capture remains untouched. Unknown SDK support
    // must not be interpreted as permission to steer or an active beam.
    if(r.endpoint.beamCapability!=State::Yes||!r.head)return {Status::ReadyNoBeam,std::nullopt,false,false,false};
    const auto& h=*r.head;
    if(!Fresh(h.receipt,r.selected,r.nowMs,kMaxHeadAgeMs)||!h.selectedMeasuredBody||
       !std::isfinite(h.x)||!std::isfinite(h.z)||h.z<kMinZ||h.z>kMaxZ||
       std::hypot(h.x,h.z)>kMaxRange)return {Status::ReadyNoBeam,std::nullopt,false,false,false};
    const double theta=std::atan2(h.x,h.z);
    if(!std::isfinite(theta)||std::abs(theta)>kMaxBeamRad)return {Status::ReadyNoBeam,std::nullopt,false,false,false};
    return {Status::BeamHint,theta,false,false,false};
}
} // namespace vrfusion::kinect_capture_route_preview
