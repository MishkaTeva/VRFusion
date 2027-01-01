#undef NDEBUG
#include "kinect_metadata_match.h"
#include "kinect_audio_metadata_match.h"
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
    using namespace vrfusion::kinect_audio_metadata;
    AudioSnapshot audio{true,{{10,L"container1"},{20,L"container2"}},
        {{31,11,L"audio1",L"container1",true},{32,21,L"audio2",L"container2",true}},
        {{L"capture1",L"container1",31,31,std::nullopt},{L"capture2",L"container2",32,std::nullopt,std::nullopt},{L"other",L"",0,0,std::nullopt}}};
    const auto linked=CompareAudio(s,audio,s,audio);assert(linked&&linked->size()==2);
    assert((*linked)[0].association==Association::Unknown&&(*linked)[1].association==Association::Matched);
    auto different=audio;different.capture[1].id=L"replacement";assert(!CompareAudio(s,audio,s,different));
    different=audio;different.roots[1].container=L"container1";assert((*CompareAudio(s,different,s,different))[1].association==Association::Unknown);
    different=audio;different.roots[1].hub=11;assert((*CompareAudio(s,different,s,different))[1].association==Association::Unavailable);
    different=audio;different.capture[1].container=L"container1";assert((*CompareAudio(s,different,s,different))[1].association==Association::TopologyOnly);assert((*CompareAudio(s,different,s,different))[1].reason==Reason::CaptureContainerMismatch);
    different=audio;different.capture[1].root=0;assert((*CompareAudio(s,different,s,different))[1].association==Association::Unavailable);
    different=audio;different.capture.push_back({L"capture3",L"container2",32,std::nullopt,std::nullopt});assert((*CompareAudio(s,different,s,different))[1].association==Association::Ambiguous);
    different=audio;different.roots.push_back({33,21,L"audio3",L"container2",true});assert((*CompareAudio(s,different,s,different))[1].association==Association::Ambiguous);
    different=audio;different.roots[1].ready=false;assert((*CompareAudio(s,different,s,different))[1].association==Association::Unknown);
    different=audio;different.capture[1].propertyRoot=31;assert(!CompareAudio(s,different,s,different));
    different=audio;different.capture[2].propertyRoot=32;assert(!CompareAudio(s,different,s,different));
    different=audio;different.capture[1].propertyRoot=32;assert((*CompareAudio(s,different,s,different))[1].association==Association::Matched);
    different=audio;different.capture[1].root=999;assert(!CompareAudio(s,different,s,different));
    different=audio;different.capture[1].id=different.capture[0].id;assert(!CompareAudio(s,different,s,different));
    different=audio;different.complete=false;assert(!CompareAudio(s,different,s,different));
    different=audio;different.cameras[1].container.clear();assert(!CompareAudio(s,different,s,different));
    auto both=s;both.sdk[0].sdkReady=true;both.pnp[0].started=true;both.pnp[0].hasProblem=false;both.pnp[0].problem=0;
    auto dual=CompareAudio(both,audio,both,audio);assert(dual&&(*dual)[0].association==Association::Matched&&(*dual)[1].association==Association::Matched);
    // Two cameras with direct exact matches but one nearest hub must not
    // inherit the same recording endpoint, even if containers differ.
    both.sdk[0].match=MatchKind::DirectCamera;both.sdk[0].sdkHub=0;both.sdk[1].match=MatchKind::DirectCamera;both.sdk[1].sdkHub=0;both.pnp[1].branch[0].alias=11;
    dual=CompareAudio(both,audio,both,audio);assert(dual&&(*dual)[0].reason==Reason::SharedCameraHub&&(*dual)[1].reason==Reason::SharedCameraHub);
    different=audio;different.roots[1].node=different.roots[0].hub;assert(!CompareAudio(s,different,s,different));
    different=audio;different.capture[1].container.clear();assert((*CompareAudio(s,different,s,different))[1].association==Association::TopologyOnly);assert((*CompareAudio(s,different,s,different))[1].reason==Reason::CaptureContainerUnknown);
    different=audio;different.cameras[0].container=L"container2";assert((*CompareAudio(s,different,s,different))[1].association==Association::TopologyOnly);assert((*CompareAudio(s,different,s,different))[1].reason==Reason::SharedContainer);
    using namespace vrfusion::audio_format_metadata;
    // Canonical 48 kHz/2-channel/16b PCM, then exact extensible 4ch/32b float.
    std::vector<uint8_t> pcm={1,0,2,0,0x80,0xbb,0,0,0,0xee,2,0,4,0,16,0,0,0};
    const auto fmt=Parse(pcm.data(),pcm.size());assert(fmt&&fmt->rate==48000&&fmt->channels==2&&fmt->bits==16&&fmt->encoding==Encoding::Pcm);
    std::vector<uint8_t> ext={0xfe,0xff,4,0,0x80,0xbb,0,0,0,0xb8,0x0b,0,16,0,32,0,22,0,32,0,0x33,0,0,0,3,0,0,0,0,0,0x10,0,0x80,0,0,0xaa,0,0x38,0x9b,0x71};
    const auto f4=Parse(ext.data(),ext.size());assert(f4&&f4->rate==48000&&f4->channels==4&&f4->bits==32&&f4->encoding==Encoding::Float);
    for(size_t n=0;n<ext.size();++n)assert(!Parse(ext.data(),n));
    auto bad=ext;bad[12]=4;assert(!Parse(bad.data(),bad.size()));bad=ext;bad[18]=33;assert(!Parse(bad.data(),bad.size()));bad=ext;bad[39]^=1;assert(!Parse(bad.data(),bad.size()));bad=ext;bad[20]=1;assert(!Parse(bad.data(),bad.size()));bad=ext;bad[24]=2;assert(!Parse(bad.data(),bad.size()));
    different=audio;different.capture[1].format=f4;assert(!CompareAudio(s,audio,s,different));const auto withFormat=CompareAudio(s,different,s,different);assert(withFormat&&(*withFormat)[1].format==f4);
    different.capture[1].container=L"different";const auto partial=CompareAudio(s,different,s,different);assert(partial&&(*partial)[1].association==Association::TopologyOnly&&(*partial)[1].format==f4);
    different.capture[2].format=fmt;assert(!CompareAudio(s,different,s,different));
    different=audio;different.capture[1].format=Format{0,4,32,32,Encoding::Pcm};assert(!CompareAudio(s,different,s,different));
    std::puts("KINECT_AUDIO_METADATA_MATCH_PASS");
    std::puts("KINECT_METADATA_MATCH_PASS");
}
