#undef NDEBUG
#include "kinect_metadata_match.h"
#include <cassert>
#include <cstdio>
using namespace vrfusion::kinect_metadata;
int main(){
    Snapshot s{true,
        {{L"fixture-z",false,10,MatchKind::ExactNearestHub,11},{L"fixture-a",true,20,MatchKind::ExactNearestHub,21}},
        {{10,L"camera-one",true,false,true,10,{{11,Role::Hub},{99,Role::Controller}}},
         {20,L"camera-two",true,true,false,0,{{21,Role::Hub},{99,Role::Controller}}}}};
    const auto report=Compare(s,s);assert(report&&report->size()==2);
    assert((*report)[0].sdkIndex==1&&(*report)[0].uiAlias==2&&(*report)[0].exactCamera&&(*report)[0].problemCode==10&&!MetadataReady((*report)[0]));
    assert((*report)[1].sdkIndex==2&&(*report)[1].uiAlias==1&&MetadataReady((*report)[1]));
    auto changed=s;changed.sdk[1].sdkReady=false;assert(!Compare(s,changed));
    changed=s;std::swap(changed.sdk[0],changed.sdk[1]);assert(!Compare(s,changed));
    changed=s;changed.pnp[1].branch[0].alias=22;assert(!Compare(s,changed));
    changed=s;changed.sdk[1].cameraAlias=10;changed.sdk[1].sdkHub=11;assert(!Valid(changed));
    changed=s;changed.sdk[1].match=static_cast<MatchKind>(3);assert(!Valid(changed));
    changed=s;changed.sdk[1].match=MatchKind::DirectCamera;assert(!Valid(changed));
    changed=s;changed.sdk[1].sdkHub=99;assert(!Valid(changed)); // upstream controller not nearest hub
    changed=s;changed.sdk[1].sdkHub=11;changed.pnp[1].branch[0].alias=11;changed.sdk[0].cameraAlias=0;changed.sdk[0].sdkHub=0;changed.sdk[0].match=MatchKind::None;assert(!Valid(changed)); // shared nearest hub ambiguous
    changed=s;changed.pnp[1].branch[1].alias=20;assert(!Valid(changed)); // endpoint cycle
    changed=s;changed.pnp[1].branch[0].alias=10;changed.sdk[1].sdkHub=10;assert(!Valid(changed)); // contradictory endpoint/hub
    changed=s;changed.pnp[0].branch.clear();changed.sdk[0].cameraAlias=0;changed.sdk[0].sdkHub=0;changed.sdk[0].match=MatchKind::None;assert(!Valid(changed)); // unknown other branch cannot prove hub uniqueness
    changed=s;changed.pnp[1].statusKnown=false;assert(!Valid(changed)); // unknown not allowed to assert started
    changed=s;changed.pnp[1].statusKnown=false;changed.pnp[1].started=false;const auto unknown=Compare(changed,changed);assert(unknown&&!MetadataReady((*unknown)[1]));
    changed=s;changed.sdk[1].cameraAlias=0;changed.sdk[1].sdkHub=0;changed.sdk[1].match=MatchKind::None;
    const auto unresolved=Compare(changed,changed);assert(unresolved&&!(*unresolved)[1].exactCamera&&!MetadataReady((*unresolved)[1]));
    changed=s;changed.sdk[1].match=MatchKind::DirectCamera;changed.sdk[1].sdkHub=0;const auto direct=Compare(changed,changed);assert(direct&&MetadataReady((*direct)[1]));
    std::puts("KINECT_METADATA_MATCH_PASS");
}
