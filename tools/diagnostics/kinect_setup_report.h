#pragma once
// Read-only advice from the same complete, stable Kinect metadata snapshots.
// Do not infer physical identity, capture ability, bandwidth or permission
// from these ordinal diagnostics. No opaque IDs enter the output.
#include "kinect_metadata_match.h"
#include <locale>
#include <sstream>

namespace vrfusion::kinect_setup_report {
namespace meta=kinect_metadata;

enum class Reason {
    MetadataOnly, SdkCameraUnmatched, CameraSdkUnmatched, PnpStatusUnknown,
    PnpProblem, PnpNotStarted, UsbBranchUnknown, SdkNotReady
};
inline const char* Label(Reason r){
    switch(r){
        case Reason::MetadataOnly:return "METADATA_READY_ONLY";
        case Reason::SdkCameraUnmatched:return "SDK_CAMERA_UNMATCHED";
        case Reason::CameraSdkUnmatched:return "CAMERA_SDK_UNMATCHED";
        case Reason::PnpStatusUnknown:return "PNP_STATUS_UNKNOWN";
        case Reason::PnpProblem:return "PNP_PROBLEM";
        case Reason::PnpNotStarted:return "PNP_NOT_STARTED";
        case Reason::UsbBranchUnknown:return "USB_BRANCH_UNKNOWN";
        case Reason::SdkNotReady:return "SDK_NOT_READY";
    }
    return "UNKNOWN";
}
inline const char* Advice(Reason r){
    switch(r){
        case Reason::MetadataOnly:return "PHYSICAL_TEST_STILL_REQUIRED";
        case Reason::SdkCameraUnmatched:return "CHECK_EXACT_CAMERA_MAPPING";
        case Reason::CameraSdkUnmatched:return "CHECK_SDK_DEVICE_ENUMERATION";
        case Reason::PnpStatusUnknown:return "CHECK_WINDOWS_DEVICE_STATUS";
        case Reason::PnpProblem:return "INSPECT_WINDOWS_PROBLEM_CODE";
        case Reason::PnpNotStarted:return "CHECK_WINDOWS_DEVICE_DRIVER";
        case Reason::UsbBranchUnknown:return "CHECK_USB_BRANCH_METADATA";
        case Reason::SdkNotReady:return "CHECK_SDK_AND_DEVICE_AVAILABILITY";
    }
    return "RECHECK_METADATA";
}
// Prefer explicitly observed PnP failure over a less specific SDK symptom.
// For an unmatched SDK row, do not attach a different camera's problem.
inline Reason SdkReason(const meta::Report& r){
    if(!r.exactCamera)return Reason::SdkCameraUnmatched;
    if(!r.statusKnown)return Reason::PnpStatusUnknown;
    if(r.problem)return Reason::PnpProblem;
    if(!r.started)return Reason::PnpNotStarted;
    if(!r.branchKnown)return Reason::UsbBranchUnknown;
    if(!r.sdkReady)return Reason::SdkNotReady;
    return Reason::MetadataOnly;
}
inline Reason CameraReason(const meta::Camera& c,const meta::Report* matched){
    if(!c.statusKnown)return Reason::PnpStatusUnknown;
    if(c.hasProblem)return Reason::PnpProblem;
    if(!c.started)return Reason::PnpNotStarted;
    if(!meta::ValidBranch(c.alias,c.branch))return Reason::UsbBranchUnknown;
    if(!matched)return Reason::CameraSdkUnmatched;
    return SdkReason(*matched);
}

struct Topology {
    std::size_t hubCameras=0,controllerCameras=0; // verified lower bounds; includes this camera
    bool branchKnown=false,complete=false;
    const char* label()const{
        if(!branchKnown)return "UNKNOWN";
        if(hubCameras>1)return "SHARED_NEAREST_HUB";
        if(controllerCameras>1)return "SHARED_CONTROLLER";
        if(!complete)return "PARTIAL";
        return "NO_SHARED_OBSERVED_CONTROLLER";
    }
};
inline Topology TopologyFor(const meta::Camera& c,const std::vector<meta::Camera>& cameras){
    Topology t;
    t.branchKnown=meta::ValidBranch(c.alias,c.branch);
    if(!t.branchKnown)return t;
    t.complete=true;
    for(const auto& other:cameras){
        if(!meta::ValidBranch(other.alias,other.branch)){t.complete=false;continue;}
        if(c.branch.front().alias==other.branch.front().alias)++t.hubCameras;
        if(c.branch.back().alias==other.branch.back().alias)++t.controllerCameras;
    }
    return t;
}

// Keep this formatter independent of Windows, and fail closed across the
// exact same snapshot comparison as the default metadata report. Ordinals
// are valid only within this report, never a physical identifier.
inline std::optional<std::string> Format(const meta::Snapshot& a,const meta::Snapshot& b){
    const auto reports=meta::Compare(a,b);
    if(!reports)return std::nullopt;
    const auto ready=static_cast<std::size_t>(std::count_if(reports->begin(),reports->end(),meta::MetadataReady));
    const auto matched=static_cast<std::size_t>(std::count_if(reports->begin(),reports->end(),[](const auto& r){return r.exactCamera;}));
    const char* state="REVIEW_ROWS";
    const char* next="READ_ROW_REASONS";
    if(a.sdk.empty()&&a.pnp.empty()){state="NO_SDK_OR_CAMERA_OBSERVED";next="CHECK_USB_POWER_AND_CONNECTION";}
    else if(a.sdk.empty()){state="PNP_WITHOUT_SDK";next="READ_CAMERA_REASONS";}
    else if(a.pnp.empty()){state="SDK_WITHOUT_CAMERA";next="CHECK_EXACT_CAMERA_MAPPING";}
    else if(ready==a.sdk.size()&&ready==a.pnp.size()){state="ALL_METADATA_READY_ONLY";next="PHYSICAL_TEST_STILL_REQUIRED";}
    std::ostringstream out;out.imbue(std::locale::classic());
    out<<"KINECT_SETUP_V1 STABLE=1 SDK_COUNT="<<a.sdk.size()<<" PNP_CAMERAS="<<a.pnp.size()
       <<" EXACT_MATCHES="<<matched<<" READY_METADATA="<<ready
       <<" UNMATCHED_SDK="<<(a.sdk.size()-matched)<<" UNMATCHED_CAMERAS="<<(a.pnp.size()-matched)
       <<" STATE="<<state<<" NEXT="<<next<<'\n';
    for(const auto& r:*reports){
        const auto reason=SdkReason(r);
        out<<"SETUP_SDK_INDEX="<<r.sdkIndex<<" UI_ALIAS="<<r.uiAlias<<" SDK_READY="<<r.sdkReady
           <<" EXACT_CAMERA="<<r.exactCamera<<" METADATA_READY="<<meta::MetadataReady(r)
           <<" REASON="<<Label(reason)<<" NEXT="<<Advice(reason)<<'\n';
    }
    // PnP camera inventory includes devnodes the SDK never enumerated. Do
    // not infer their identity from the SDK ordinal, readiness or topology.
    for(std::size_t i=0;i<a.pnp.size();++i){
        const auto& c=a.pnp[i];
        const meta::Report* report=nullptr;
        for(std::size_t j=0;j<a.sdk.size();++j){if(a.sdk[j].cameraAlias==c.alias)report=&(*reports)[j];}
        const auto reason=CameraReason(c,report);
        const auto topology=TopologyFor(c,a.pnp);
        out<<"SETUP_CAMERA_ORDINAL="<<(i+1)<<" SDK_INDEX="<<(report?report->sdkIndex:0)
           <<" UI_ALIAS="<<(report?report->uiAlias:0)<<" STATUS_KNOWN="<<c.statusKnown
           <<" STARTED="<<(c.statusKnown&&c.started)<<" PROBLEM="<<(c.statusKnown&&c.hasProblem)
           <<" PROBLEM_CODE="<<(c.statusKnown&&c.hasProblem?c.problem:0u)
           <<" USB_BRANCH="<<topology.branchKnown<<" TOPOLOGY_COMPLETE="<<topology.complete
           <<" KNOWN_NEAREST_HUB_CAMERAS="<<topology.hubCameras<<" KNOWN_CONTROLLER_CAMERAS="<<topology.controllerCameras
           <<" TOPOLOGY="<<topology.label()<<" METADATA_READY="<<(report&&meta::MetadataReady(*report))
           <<" REASON="<<Label(reason)<<" NEXT="<<Advice(reason)<<'\n';
    }
    out<<"BANDWIDTH_VERIFIED=0 PHYSICAL_HEALTH=UNKNOWN ACTIVATION_AUTHORIZED=0\n";
    return out.str();
}
} // namespace vrfusion::kinect_setup_report
