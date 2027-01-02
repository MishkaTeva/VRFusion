#include "hdr10plus_metadata.h"
#include <iostream>
#include <numeric>
#include <iomanip>
#include <iterator>
#include <string>
#include <chrono>
#include <cstdlib>
#include <new>

// Measure ordinary allocations only during the exact production verifier or
// its test-only historical oracle. No source/fixture construction counted.
#if defined(_MSC_VER)
#define TEST_NOINLINE __declspec(noinline)
#elif defined(__GNUC__)
#define TEST_NOINLINE __attribute__((noinline))
#else
#define TEST_NOINLINE
#endif
namespace allocation_probe {
thread_local bool enabled=false;
thread_local std::size_t count=0,bytes=0;
}
TEST_NOINLINE void* operator new(std::size_t n){
 if(allocation_probe::enabled){++allocation_probe::count;allocation_probe::bytes+=n;}
 if(auto* p=std::malloc(n?n:1))return p;
 throw std::bad_alloc();
}
TEST_NOINLINE void* operator new[](std::size_t n){return ::operator new(n);}
TEST_NOINLINE void operator delete(void* p) noexcept{std::free(p);}
TEST_NOINLINE void operator delete[](void* p) noexcept{::operator delete(p);}
TEST_NOINLINE void operator delete(void* p,std::size_t) noexcept{::operator delete(p);}
TEST_NOINLINE void operator delete[](void* p,std::size_t) noexcept{::operator delete[](p);}

namespace h = vrfusion_native::hdr10plus;
// Exact pre-optimization verifier, kept test-only as the differential oracle.
// This retains the full RBSP vector intentionally, making allocation counts
// and parser behavior directly comparable against the production cursor.
namespace legacy {
using namespace vrfusion_native;
using namespace vrfusion_native::hdr10plus;
static TEST_NOINLINE bool Verify(const std::uint8_t* data, std::size_t size, const Payload& expected) noexcept {
    try {
        if (!data || size < 6) return false;
        std::size_t start = 0;
        if(!AnnexBStartCodeSize(data,size,start))return false;
        unsigned matches = 0, terminal = 0;
        bool picture = false;
        while(start<size) {
            const auto code=AnnexBStartCodeSize(data,size,start);
            if(!code)return false;
            const auto payload=start+code;
            const auto next=AnnexBNextStart(data,size,payload);
            const auto end=AnnexBPayloadEnd(data,payload,next);
            if(end-payload<2||(data[payload]&0x80u)||
                ((data[payload]&1u)<<5)||(data[payload+1]>>3)||!(data[payload+1]&7u))return false;
            const auto type=(data[payload]>>1)&63u;
            // Match the ordinary AU validator's empty, terminal EOS/EOB rules.
            if(terminal==37||(terminal==36&&type!=37))return false;
            if(type==36||type==37){
                if(!picture||end-payload!=2||(data[payload+1]&7u)!=1)return false;
                terminal=type;start=next;continue;
            }
            if(end-payload<3)return false;
            if (type <= 31) picture = true;
            if (type == 39 || type == 40) {
                std::vector<std::uint8_t> rbsp;
                rbsp.reserve(end - payload - 2);
                unsigned zeros = 0;
                for (std::size_t i = payload + 2; i < end; ++i) {
                    const auto v = data[i];
                    if (zeros >= 2) {
                        // HEVC EBSP must escape 00 00 {00,01,02,03}.
                        // Reconstructing the expected payload is insufficient
                        // if the bytes sent to the decoder violate that syntax.
                        if (v <= 2) return false;
                        if (v == 3) {
                            if (i + 1 == end || data[i+1] > 3) return false;
                            zeros = 0;
                            continue;
                        }
                    }
                    rbsp.push_back(v);
                    zeros = v == 0 ? zeros + 1 : 0;
                }
                std::size_t i = 0;
                bool trailing = false;
                const auto number = [&](std::size_t& out)->bool {
                    out = 0;
                    while (i < rbsp.size()) {
                        const auto v = rbsp[i++];
                        if (out > (std::numeric_limits<std::size_t>::max)() - v) return false;
                        out += v;
                        if (v != 255) return true;
                    }
                    return false;
                };
                while (i < rbsp.size()) {
                    if (rbsp[i] == 0x80 && std::all_of(rbsp.begin()+i+1,rbsp.end(),[](auto v){return v == 0;})) {
                        trailing = true;
                        break;
                    }
                    std::size_t payloadType = 0, length = 0;
                    if (!number(payloadType) || !number(length) || length > rbsp.size() - i) return false;
                    if (payloadType == 4 && length >= kT35Header.size() &&
                        std::equal(kT35Header.begin(), kT35Header.end(), rbsp.begin()+i)) {
                        if (type != 39 || picture || length != expected.size() ||
                            !std::equal(expected.begin(), expected.end(), rbsp.begin()+i) || ++matches != 1) return false;
                    }
                    i += length;
                }
                if (!trailing) return false;
            }
            start=next;
        }
        return picture && matches == 1;
    } catch (...) { return false; }
}

} // namespace legacy

void req(bool b,const char* why){if(!b)throw std::runtime_error(why);}
template<class F> void reject(F f){bool rejected=false;try{f();}catch(const std::invalid_argument&){rejected=true;}req(rejected,"invalid GPU stats accepted");}
std::string Hex(const h::Payload& p){static constexpr char digits[]="0123456789abcdef";std::string result;for(auto v:p){result+=digits[v>>4];result+=digits[v&15];}return result;}
using Bytes=std::vector<std::uint8_t>;
static uint32_t random32(uint32_t& s){s^=s<<13;s^=s>>17;s^=s<<5;return s;}
static void appendNumber(Bytes& out,size_t n){while(n>=255){out.push_back(255);n-=255;}out.push_back(static_cast<uint8_t>(n));}
static void appendMessage(Bytes& out,size_t type,const Bytes& body){
 appendNumber(out,type);appendNumber(out,body.size());out.insert(out.end(),body.begin(),body.end());
}
static Bytes wrapSei(const Bytes& rbsp,unsigned type=39){
 Bytes out{0,0,0,1,static_cast<uint8_t>(type<<1),1};unsigned zeros=0;
 for(const auto v:rbsp){if(zeros>=2&&v<=3){out.push_back(3);zeros=0;}out.push_back(v);zeros=v==0?zeros+1:0;}
 return out;
}
static void append(Bytes& target,const Bytes& other){target.insert(target.end(),other.begin(),other.end());}
static TEST_NOINLINE bool productionVerify(const uint8_t* p,size_t n,const h::Payload& expected)noexcept{
 return h::HasExactT35(p,n,expected);
}
static bool compare(const Bytes& data,const h::Payload& expected,uint64_t& checked){
 const bool before=legacy::Verify(data.data(),data.size(),expected),after=productionVerify(data.data(),data.size(),expected);
 if(before!=after){std::cerr<<"T35 legacy mismatch fixture="<<checked<<" bytes="<<data.size()<<"\n";std::abort();}
 ++checked;return after;
}
using Verifier=bool(*)(const uint8_t*,size_t,const h::Payload&)noexcept;
struct Measure {size_t calls,bytes,accepted;double milliseconds;};
static Measure measure(Verifier verify,const Bytes& data,const h::Payload& payload,size_t repetitions){
 allocation_probe::count=allocation_probe::bytes=0;
 volatile size_t accepted=0;const auto begin=std::chrono::steady_clock::now();allocation_probe::enabled=true;
 for(size_t i=0;i<repetitions;++i)accepted=accepted+static_cast<size_t>(verify(data.data(),data.size(),payload));
 allocation_probe::enabled=false;
 return {allocation_probe::count,allocation_probe::bytes,accepted,
         std::chrono::duration<double,std::milli>(std::chrono::steady_clock::now()-begin).count()};
}
static void benchmark(const char* label,const Bytes& data,const h::Payload& payload,size_t repetitions){
 double oldMs=1e9,newMs=1e9;
 Measure old{},now{};
 for(unsigned pass=0;pass<4;++pass){
  if(pass%2){now=measure(productionVerify,data,payload,repetitions);old=measure(legacy::Verify,data,payload,repetitions);}
  else{old=measure(legacy::Verify,data,payload,repetitions);now=measure(productionVerify,data,payload,repetitions);}
  req(old.accepted==repetitions&&now.accepted==old.accepted&&old.calls>0&&now.calls==0&&now.bytes==0,"benchmark parity/allocations");
  oldMs=(std::min)(oldMs,old.milliseconds);newMs=(std::min)(newMs,now.milliseconds);
 }
 std::cout<<label<<" calls="<<repetitions<<" old allocations="<<old.calls<<"/"<<old.bytes<<" bytes new="<<now.calls<<"/"<<now.bytes
          <<" bytes old="<<std::fixed<<std::setprecision(3)<<oldMs<<" ms new="<<newMs<<" ms ratio="<<oldMs/newMs<<"\n";
}
static void testStreamingVerification(const h::Payload& payload,const Bytes& base,bool runBenchmark){
 uint64_t checked=0;req(compare(base,payload,checked),"baseline exact metadata");
 // Multiple genuine-looking unrelated messages share the same prefix NAL;
 // payload type 128 must not be mistaken for rbsp trailing bits. Extension
 // coding crosses the 255 boundary in both type and size fields.
 Bytes rbsp;
 for(size_t n:{size_t{0},size_t{1},size_t{24},size_t{254},size_t{255},size_t{256},size_t{510}}){
  Bytes body(n,0x55);if(n>=4){body[0]=0;body[1]=0;body[2]=3;body[3]=0;}
  appendMessage(rbsp,n==0?128u:n==255?255u:n==510?510u:5u,body);
 }
 appendMessage(rbsp,4,Bytes{0xb5,0,0x3c,0,1,5,0x11}); // other T.35 application
 rbsp.push_back(0x80);auto normal=wrapSei(rbsp);append(normal,base);
 Bytes suffix;appendMessage(suffix,5,Bytes{0,0,1,0x77});suffix.push_back(0x80);append(normal,wrapSei(suffix,40));
 req(compare(normal,payload,checked),"extended/multi-message valid fixture");
 // Exhaust byte syntax at all short EBSP lengths, including escaped and
 // unescaped zero runs, arbitrary start codes, trailing ambiguity and 255.
 constexpr uint8_t alphabet[]{0,1,2,3,4,0x80,255};
 size_t words=1;
 for(size_t n=0;n<=6;++n){
  for(size_t code=0;code<words;++code){
   auto q=code;Bytes data{0,0,0,1,0x4e,1};
   for(size_t i=0;i<n;++i){data.push_back(alphabet[q%7]);q/=7;}
   append(data,base);compare(data,payload,checked);
  }
  words*=7;
 }
 // Reproducible mutations of complete synthetic messages plus random bodies
 // give malformed lengths, repeated matches, mismatches and invalid EPBs.
 uint32_t seed=0x9e3779b9u;
 for(unsigned i=0;i<24000;++i){
  Bytes data=i%2?normal:base;auto expected=payload;
  const auto r=random32(seed);const size_t at=r%data.size();
  switch(i%7){
   case 0:data[at]^=static_cast<uint8_t>(1u<<(r%8));break;
   case 1:data.resize(at);break;
   case 2:data.erase(data.begin()+static_cast<std::ptrdiff_t>(at));break;
   case 3:data.insert(data.begin()+static_cast<std::ptrdiff_t>(at),static_cast<uint8_t>(r));break;
   case 4:expected[r%expected.size()]^=1;break;
   case 5:{Bytes duplicate=h::PrefixSei(payload);append(duplicate,data);data.swap(duplicate);break;}
   default:{Bytes other,bytes(r%512);for(auto& byte:bytes)byte=static_cast<uint8_t>(random32(seed)%((r&1)?4:256));
    appendMessage(other,r%511,bytes);other.push_back(0x80);auto nal=wrapSei(other);append(nal,data);data.swap(nal);break;}
  }
  compare(data,expected,checked);
 }
 // Pathological zero-dense but valid unrelated messages, plus a long
 // nonterminated payload-size extension and escaped trailing-zero forms.
 for(size_t n:{size_t{0},size_t{1},size_t{2},size_t{3},size_t{255},size_t{256},size_t{100000}}){
  Bytes zeros;appendMessage(zeros,5,Bytes(n,0));zeros.push_back(0x80);
  auto data=wrapSei(zeros);append(data,base);req(compare(data,payload,checked),"escaped zero-dense SEI");
  zeros={0x80};zeros.resize(n+1,0);data=wrapSei(zeros);append(data,base);compare(data,payload,checked);
 }
 Bytes over{5};over.resize(65536,255);auto malformed=wrapSei(over);append(malformed,base);
 req(!compare(malformed,payload,checked),"nonterminated length rejected");
 // Near the consumer's existing 8MiB bound: one huge unrelated SEI need
 // not allocate one huge temporary RBSP. Also include real escaped bytes.
 Bytes body(8u*1024u*1024u-128u*1024u,0x55);
 for(size_t i=0;i+3<body.size();i+=4093){body[i]=0;body[i+1]=0;body[i+2]=1;}
 Bytes largeRbsp;appendMessage(largeRbsp,5,body);largeRbsp.push_back(0x80);
 auto giant=wrapSei(largeRbsp);append(giant,base);
 req(giant.size()<=8u*1024u*1024u&&compare(giant,payload,checked),"large unrelated SEI parity");
 // Mutate an escape near the end, not just the first bytes. The fast skip
 // must still validate that entire unrelated payload instead of trusting size.
 auto damaged=giant;
 const uint8_t marker[]={0,0,3,1,0x55};
 const auto unrelatedEnd=damaged.end()-static_cast<std::ptrdiff_t>(base.size());
 auto found=std::find_end(damaged.begin(),unrelatedEnd,std::begin(marker),std::end(marker));
 req(found!=unrelatedEnd&&static_cast<size_t>(found-damaged.begin())>giant.size()/2,"late escape fixture");
 found[3]=4;req(!compare(damaged,payload,checked),"late invalid unrelated escape");
 const auto oldSmall=measure(legacy::Verify,normal,payload,3000),newSmall=measure(productionVerify,normal,payload,3000);
 const auto oldLarge=measure(legacy::Verify,giant,payload,1),newLarge=measure(productionVerify,giant,payload,1);
 req(oldSmall.accepted==3000&&newSmall.accepted==3000&&oldSmall.calls>=3000&&newSmall.calls==0&&newSmall.bytes==0,
     "per-frame verification must not allocate");
 req(oldLarge.accepted==1&&newLarge.accepted==1&&oldLarge.bytes>=body.size()&&newLarge.calls==0&&newLarge.bytes==0,
     "large unrelated SEI must not materialize RBSP");
 std::cout<<"T35 streaming differential="<<checked<<" PASS; ordinary allocations "<<oldSmall.calls<<"/"<<oldSmall.bytes
          <<" bytes -> 0/0 (3000 AUs), near-8MiB "<<oldLarge.calls<<"/"<<oldLarge.bytes<<" bytes -> 0/0\n";
 if(runBenchmark){
  benchmark("one exact T35",base,payload,50000);
  benchmark("multi-SEI synthetic",normal,payload,30000);
  Bytes denseRbsp;appendMessage(denseRbsp,5,Bytes(100000,0));denseRbsp.push_back(0x80);
  auto dense=wrapSei(denseRbsp);append(dense,base);
  benchmark("zero-dense unrelated SEI",dense,payload,400);
  benchmark("near-8MiB unrelated SEI",giant,payload,8);
 }
}
#undef TEST_NOINLINE
int main(int argc,char** argv){try{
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
 testStreamingVerification(payload,au,argc==2&&std::string(argv[1])=="--benchmark-t35");
 std::cout<<"HDR10+ pure reduction/serialization PASS\n";return 0;
 }catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 1;}}
