#include "hdr10plus_metadata.h"
#include <iostream>
#include <numeric>
#include <iomanip>
#include <string>

namespace h = vrfusion_native::hdr10plus;
void req(bool b,const char* why){if(!b)throw std::runtime_error(why);}
template<class F> void reject(F f){bool rejected=false;try{f();}catch(const std::invalid_argument&){rejected=true;}req(rejected,"invalid GPU stats accepted");}
std::string Hex(const h::Payload& p){static constexpr char digits[]="0123456789abcdef";std::string result;for(auto v:p){result+=digits[v>>4];result+=digits[v&15];}return result;}
int main(){try{
 h::Histogram hist{};
 constexpr std::array<std::uint32_t,10> vals{0,1,2,100,200,300,400,500,1000,2030};
 for(auto v:vals)++hist[v];
 h::GroupSummary g{2030,1000,500, std::accumulate(vals.begin(),vals.end(),0u)*h::kAverageScale,10};
 const auto stats=h::Reduce(hist,&g,1,10);
 req(stats.maxScl==std::array<std::uint32_t,3>{2030,1000,500},"MaxSCL");
 req(stats.averageMaxRgb==453,"average maxRGB");
 req(stats.distribution==std::array<std::uint32_t,9>{0,0,255,2,200,500,1000,2030,2030},"measured+reserved distribution");
 const auto sampled=h::ReduceSampled(hist,stats.maxScl,g.sumMaxQ6,10,10);
 req(sampled.distribution==stats.distribution&&sampled.averageMaxRgb==stats.averageMaxRgb,"sampled reduction");
 reject([&]{h::ReduceSampled(hist,stats.maxScl,g.sumMaxQ6,10,9);});
 const auto payload=h::SerializeT35(stats);std::cout<<"FIXTURE_T35="<<Hex(payload)<<"\n";
 req(std::equal(h::kT35Header.begin(),h::kT35Header.end(),payload.begin()),"T35 header");
 req(payload[6]==1,"AppVersion1");
 // The brightest 0.5% are high: a 99th label interpreted as literal 99
 // would be wrong; App1 requires the 99.98th rank.
 hist={};hist[10]=9950;hist[2030]=50;
 std::array<h::GroupSummary,3> groups{{{10,10,10,4000*10*h::kAverageScale,4000},{10,10,10,4000*10*h::kAverageScale,4000},{2030,20,10,(1950*10+50*2030)*h::kAverageScale,2000}}};
 const auto high=h::Reduce(hist,groups.data(),groups.size(),10000);
 req(high.distribution[7]==10&&high.distribution[8]==2030,"99.98 rank");
 // Uniform full-resolution white: global sum intentionally exceeds 32 bits.
 hist={};constexpr std::uint32_t pixels=2160*1080;hist[2030]=pixels;
 std::vector<h::GroupSummary> tiles;
 for(std::uint32_t remaining=pixels;remaining;){auto n=(std::min)(remaining,h::kMaxGroupPixels);tiles.push_back({2030,2030,2030,n*2030*h::kAverageScale,n});remaining-=n;}
 auto white=h::Reduce(hist,tiles.data(),tiles.size(),pixels);
 req(white.averageMaxRgb==2030&&white.distribution[8]==2030,"full-frame sum overflow");
 req(white.distribution[1]==0&&white.distribution[2]==255,"white reserved fields");
 hist={};hist[0]=1;h::GroupSummary blackGroup{0,0,0,0,1};
 auto black=h::Reduce(hist,&blackGroup,1,1);
 req(black.averageMaxRgb==0&&black.distribution[8]==0&&black.distribution[2]==255,"black reserved fields may exceed peak");
 reject([&]{h::Reduce(hist,&blackGroup,1,2);});
 reject([&]{auto g2=blackGroup;g2.maxR=1;h::Reduce(hist,&g2,1,1);});
 reject([&]{auto g2=blackGroup;g2.sumMaxQ6=1000;h::Reduce(hist,&g2,1,1);});
 reject([&]{auto invalid=stats;invalid.distribution[2]=1;h::SerializeT35(invalid);});
 reject([&]{auto invalid=stats;invalid.distribution[8]=2031;h::SerializeT35(invalid);});
 reject([&]{auto invalid=stats;invalid.averageMaxRgb=2031;h::SerializeT35(invalid);});
 // Verify the alternate NAL wrapper by decoding its emulation prevention.
 const auto sei=h::PrefixSei(payload);req(sei.size()>payload.size(),"SEI wrapper");
 std::vector<std::uint8_t> rbsp;unsigned zeros=0;
 for(std::size_t i=6;i<sei.size();++i){auto v=sei[i];if(zeros>=2&&v==3){zeros=0;continue;}rbsp.push_back(v);zeros=v==0?zeros+1:0;}
 req(rbsp.size()==payload.size()+3&&rbsp[0]==4&&rbsp[1]==49&&rbsp.back()==0x80,"SEI type/length");
 req(std::equal(payload.begin(),payload.end(),rbsp.begin()+2),"SEI payload bytes");
 std::vector<std::uint8_t> picture{0,0,0,1,0x26,0x01,0x80,0x11};
 auto au=sei;au.insert(au.end(),picture.begin(),picture.end());
 req(h::HasExactT35(au.data(),au.size(),payload),"exact AU payload");
 // EBSP must actually escape the forbidden byte triplets. Comparing the
 // reconstructed payload alone cannot validate missing prevention bytes.
 const auto withPicture=[&](std::vector<std::uint8_t> in){
    in.insert(in.end(),picture.begin(),picture.end());return in;
 };
 for(std::uint8_t value=0;value<=3;++value){
    auto variant=payload;
    variant[20]=0;variant[21]=0;variant[22]=value;variant[23]=0x44;variant[24]=0x55;
    const auto wrapped=h::PrefixSei(variant);
    const auto exact=withPicture(wrapped);
    req(h::HasExactT35(exact.data(),exact.size(),variant),"legal emulation prevention rejected");
    const std::array<std::uint8_t,6> marker{0,0,3,value,0x44,0x55};
    auto malformed=wrapped;
    auto found=std::search(malformed.begin()+6,malformed.end(),marker.begin(),marker.end());
    req(found!=malformed.end(),"required prevention byte fixture missing");
    malformed.erase(found+2);
    malformed=withPicture(std::move(malformed));
    req(!h::HasExactT35(malformed.data(),malformed.size(),variant),"missing prevention byte accepted");
 }
 // Other legitimate SEI messages are not forbidden; nevertheless their
 // encoded byte syntax must be valid alongside the exact HDR10+ receipt.
 std::vector<std::uint8_t> unrelated{0,0,0,1,0x4e,1,5,4,0,0,3,2,0x66,0x80};
 const auto prependExact=[&](std::vector<std::uint8_t> in){
    in.insert(in.end(),au.begin(),au.end());return in;
 };
 const auto validOther=prependExact(unrelated);
 req(h::HasExactT35(validOther.data(),validOther.size(),payload),"legal unrelated SEI rejected");
 auto missingOther=unrelated;missingOther.erase(missingOther.begin()+10);missingOther=prependExact(std::move(missingOther));
 req(!h::HasExactT35(missingOther.data(),missingOther.size(),payload),"missing unrelated prevention accepted");
 auto wrongEscape=unrelated;wrongEscape[11]=4;wrongEscape=prependExact(std::move(wrongEscape));
 req(!h::HasExactT35(wrongEscape.data(),wrongEscape.size(),payload),"invalid escape lookahead accepted");
 auto dup=sei;dup.insert(dup.end(),au.begin(),au.end());
 req(!h::HasExactT35(dup.data(),dup.size(),payload),"duplicate T35 accepted");
 auto wrong=payload;wrong[15]^=1;req(!h::HasExactT35(au.data(),au.size(),wrong),"different T35 accepted");
 auto suffix=au;suffix[4]=0x50;req(!h::HasExactT35(suffix.data(),suffix.size(),payload),"suffix T35 accepted");
 auto after=picture;after.insert(after.end(),sei.begin(),sei.end());req(!h::HasExactT35(after.data(),after.size(),payload),"post-picture T35 accepted");
 req(!h::HasExactT35(picture.data(),picture.size(),payload),"missing T35 accepted");
 req(!h::HasExactT35(sei.data(),sei.size(),payload),"missing VCL accepted");
 auto terminal=[&](std::vector<std::uint8_t> in,unsigned kind,unsigned temporal=1){
    in.insert(in.end(),{0,0,0,1,static_cast<std::uint8_t>(kind<<1),static_cast<std::uint8_t>(temporal)});return in;
 };
 const auto eos=terminal(au,36),eob=terminal(au,37),both=terminal(eos,37);
 for(const auto& item:{eos,eob,both}){
    req(vrfusion_native::ValidAu(item.data(),item.size(),false),"ordinary AU terminal");
    req(h::HasExactT35(item.data(),item.size(),payload),"exact T35 terminal");
 }
 auto post=terminal(eob,36),wrongTid=terminal(au,36,2),shortOther=terminal(au,35);
 auto nonempty=eos;nonempty.push_back(0x80);
 auto before=terminal(sei,36);before.insert(before.end(),picture.begin(),picture.end());
 for(const auto& item:{post,wrongTid,shortOther,nonempty,before}){
    req(!vrfusion_native::ValidAu(item.data(),item.size(),false),"invalid ordinary terminal");
    req(!h::HasExactT35(item.data(),item.size(),payload),"invalid T35 terminal");
 }
 std::cout<<"HDR10+ pure reduction/serialization PASS\n";return 0;
 }catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 1;}}
