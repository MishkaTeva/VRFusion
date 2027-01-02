#undef NDEBUG
#include "kinect_setup_report.h"
#include <cassert>
#include <cstdio>
#include <string_view>
using namespace vrfusion::kinect_metadata;
namespace setup=vrfusion::kinect_setup_report;

static constexpr std::string_view footer="BANDWIDTH_VERIFIED=0 PHYSICAL_HEALTH=UNKNOWN ACTIVATION_AUTHORIZED=0\n";
static void has(const std::string& out,std::string_view needle){assert(out.find(needle)!=std::string::npos);}
static void lacks(const std::string& out,std::string_view needle){assert(out.find(needle)==std::string::npos);}
static std::string report(const Snapshot& s){
    const auto out=setup::Format(s,s);assert(out);
    assert(out->size()<8192);has(*out,footer);lacks(*out,"private-id");lacks(*out,"412345");return *out;
}
static std::string row(const std::string& out,std::string_view prefix){
    const auto start=out.find(prefix);assert(start!=std::string::npos);
    return out.substr(start,out.find('\n',start)-start);
}
int main(){
    Snapshot empty{true,{},{}};
    assert(report(empty)=="KINECT_SETUP_V1 STABLE=1 SDK_COUNT=0 PNP_CAMERAS=0 EXACT_MATCHES=0 READY_METADATA=0 UNMATCHED_SDK=0 UNMATCHED_CAMERAS=0 STATE=NO_SDK_OR_CAMERA_OBSERVED NEXT=CHECK_USB_POWER_AND_CONNECTION\n"+std::string(footer));
    const Camera good{412345,L"private-id-camera-1\nINJECT",true,true,false,0,{{412346,Role::Hub},{412347,Role::Controller}}};
    auto failed=good;failed.started=false;failed.hasProblem=true;failed.problem=10;
    const Snapshot cameraOnly{true,{}, {failed}};
    const auto pnpOnly=report(cameraOnly);
    has(pnpOnly,"STATE=PNP_WITHOUT_SDK NEXT=READ_CAMERA_REASONS");
    has(row(pnpOnly,"SETUP_CAMERA_ORDINAL=1 "),"SDK_INDEX=0 UI_ALIAS=0 STATUS_KNOWN=1 STARTED=0 PROBLEM=1 PROBLEM_CODE=10");
    has(pnpOnly,"METADATA_READY=0 REASON=PNP_PROBLEM NEXT=INSPECT_WINDOWS_PROBLEM_CODE");
    lacks(pnpOnly,"SETUP_SDK_INDEX=");lacks(pnpOnly,"INJECT");
    const Snapshot sdkOnly{true,{{L"private-id-sdk",true,0,MatchKind::None,0}}, {}};
    const auto sdkOut=report(sdkOnly);has(sdkOut,"STATE=SDK_WITHOUT_CAMERA NEXT=CHECK_EXACT_CAMERA_MAPPING");
    has(sdkOut,"SDK_READY=1 EXACT_CAMERA=0 METADATA_READY=0 REASON=SDK_CAMERA_UNMATCHED");lacks(sdkOut,"SETUP_CAMERA_ORDINAL=");
    Snapshot unlinked{true,sdkOnly.sdk,{good}};
    const auto unresolved=report(unlinked);has(unresolved,"EXACT_MATCHES=0 READY_METADATA=0 UNMATCHED_SDK=1 UNMATCHED_CAMERAS=1");
    has(unresolved,"REASON=CAMERA_SDK_UNMATCHED NEXT=CHECK_SDK_DEVICE_ENUMERATION");
    // Exact match by alias must not confuse SDK ordering vs sorted UI aliases.
    Camera good2{20,L"private-id-camera-2",true,true,false,0,{{21,Role::Hub},{412347,Role::Controller}}};
    Snapshot two{true,{{L"private-id-z",false,failed.alias,MatchKind::DirectCamera,0},{L"private-id-a",true,good2.alias,MatchKind::DirectCamera,0}}, {failed,good2}};
    const auto both=report(two);has(both,"EXACT_MATCHES=2 READY_METADATA=1 UNMATCHED_SDK=0 UNMATCHED_CAMERAS=0 STATE=REVIEW_ROWS");
    has(row(both,"SETUP_SDK_INDEX=1 "),"UI_ALIAS=2 SDK_READY=0 EXACT_CAMERA=1 METADATA_READY=0 REASON=PNP_PROBLEM");
    has(row(both,"SETUP_SDK_INDEX=2 "),"UI_ALIAS=1 SDK_READY=1 EXACT_CAMERA=1 METADATA_READY=1 REASON=METADATA_READY_ONLY");
    has(row(both,"SETUP_CAMERA_ORDINAL=1 "),"SDK_INDEX=1 UI_ALIAS=2");
    has(row(both,"SETUP_CAMERA_ORDINAL=2 "),"SDK_INDEX=2 UI_ALIAS=1");
    has(both,"TOPOLOGY_COMPLETE=1 KNOWN_NEAREST_HUB_CAMERAS=1 KNOWN_CONTROLLER_CAMERAS=2 TOPOLOGY=SHARED_CONTROLLER");
    // Shared nearest hubs are valid topology for direct mappings, but never
    // evidence of bandwidth, separate physical devices or SDK activation.
    auto shared=two;shared.pnp[1].branch[0].alias=failed.branch[0].alias;
    has(report(shared),"TOPOLOGY_COMPLETE=1 KNOWN_NEAREST_HUB_CAMERAS=2 KNOWN_CONTROLLER_CAMERAS=2 TOPOLOGY=SHARED_NEAREST_HUB");
    shared.pnp[1].branch.clear();const auto partial=report(shared);
    has(row(partial,"SETUP_CAMERA_ORDINAL=1 "),"TOPOLOGY_COMPLETE=0 KNOWN_NEAREST_HUB_CAMERAS=1 KNOWN_CONTROLLER_CAMERAS=1 TOPOLOGY=PARTIAL");
    has(row(partial,"SETUP_CAMERA_ORDINAL=2 "),"USB_BRANCH=0 TOPOLOGY_COMPLETE=0 KNOWN_NEAREST_HUB_CAMERAS=0 KNOWN_CONTROLLER_CAMERAS=0 TOPOLOGY=UNKNOWN METADATA_READY=0 REASON=USB_BRANCH_UNKNOWN");
    // A verified share among two branches remains true as a lower bound
    // with an unrelated third camera of unknown topology.
    auto partialThree=two;partialThree.pnp.push_back({30,L"private-id-third",false,false,false,0,{}});
    has(row(report(partialThree),"SETUP_CAMERA_ORDINAL=1 "),"TOPOLOGY_COMPLETE=0 KNOWN_NEAREST_HUB_CAMERAS=1 KNOWN_CONTROLLER_CAMERAS=2 TOPOLOGY=SHARED_CONTROLLER");
    auto distinct=two;distinct.pnp[1].branch.back().alias=22;
    has(report(distinct),"TOPOLOGY_COMPLETE=1 KNOWN_NEAREST_HUB_CAMERAS=1 KNOWN_CONTROLLER_CAMERAS=1 TOPOLOGY=NO_SHARED_OBSERVED_CONTROLLER");
    // Reasons and readiness must agree in every directly mapped state.
    Snapshot one{true,{{L"private-id-sdk",true,good.alias,MatchKind::DirectCamera,0}}, {good}};
    auto out=report(one);has(out,"STATE=ALL_METADATA_READY_ONLY NEXT=PHYSICAL_TEST_STILL_REQUIRED");
    auto changed=one;changed.sdk[0].sdkReady=false;has(report(changed),"REASON=SDK_NOT_READY NEXT=CHECK_SDK_AND_DEVICE_AVAILABILITY");
    changed=one;changed.pnp[0].started=false;has(report(changed),"REASON=PNP_NOT_STARTED NEXT=CHECK_WINDOWS_DEVICE_DRIVER");
    changed.pnp[0].statusKnown=false;has(report(changed),"REASON=PNP_STATUS_UNKNOWN NEXT=CHECK_WINDOWS_DEVICE_STATUS");
    changed=one;changed.pnp[0].branch.clear();has(report(changed),"REASON=USB_BRANCH_UNKNOWN NEXT=CHECK_USB_BRANCH_METADATA");
    // Invalid/stale snapshots produce no positive or partial setup report.
    assert(!setup::Format(one,changed));assert(!setup::Format(two,shared));
    changed=one;changed.pnp[0].statusKnown=false;assert(!setup::Format(changed,changed));
    changed=one;changed.complete=false;assert(!setup::Format(changed,changed));
    changed=two;changed.sdk[0].cameraAlias=good2.alias;assert(!setup::Format(changed,changed));
    changed=two;changed.pnp[0].branch[0].alias=good2.alias;assert(!setup::Format(changed,changed));
    changed=one;changed.sdk[0].cameraAlias=0;changed.sdk[0].match=MatchKind::None;assert(!setup::Format(one,changed));
    // Bound the report by the existing snapshot limits.
    Snapshot max{true,{},{}};
    for(std::size_t i=0;i<MaxSensors;++i){
        const auto alias=static_cast<uint32_t>(i+1);
        const auto id=L"private-id-"+std::to_wstring(i);
        max.sdk.push_back({id,true,alias,MatchKind::DirectCamera,0});
        max.pnp.push_back({alias,id,true,true,false,0,{{alias+100,Role::Hub},{alias+200,Role::Controller}}});
    }
    has(report(max),"SDK_COUNT=8 PNP_CAMERAS=8 EXACT_MATCHES=8 READY_METADATA=8");
    max.pnp.push_back(good);assert(!setup::Format(max,max));
    std::puts("KINECT_SETUP_REPORT_PASS");
}
