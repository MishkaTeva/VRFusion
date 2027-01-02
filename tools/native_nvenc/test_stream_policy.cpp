#include "stream_policy.h"
#include "scene_rate.h"
#include "adapter_affinity.h"
#include "native_device_loss.h"
#include "native_power_fence.h"
#include <array>
#include <cassert>
#include <initializer_list>
#include <chrono>
#include <cstdlib>
#include <iostream>
#include <iomanip>
#include <limits>
#include <fstream>
#include <iterator>
#include <string>
#include <vector>
using namespace vrfusion_native;

// Independent pre-optimization byte-at-a-time oracle. It deliberately
// doesn't call AnnexBStartCodeSize or the optimized search implementation.
#if defined(_MSC_VER)
#define TEST_NOINLINE __declspec(noinline)
#elif defined(__GNUC__)
#define TEST_NOINLINE __attribute__((noinline))
#else
#define TEST_NOINLINE
#endif
static TEST_NOINLINE size_t scalarAnnexBNext(const uint8_t* p,size_t n,size_t from){
 for(size_t at=from;at<n;++at){
  if(n-at<3||p[at]!=0||p[at+1]!=0)continue;
  if(p[at+2]==1||(n-at>=4&&p[at+2]==0&&p[at+3]==1))return at;
 }
 return n;
}
static TEST_NOINLINE size_t bulkAnnexBNext(const uint8_t* p,size_t n,size_t from){return AnnexBNextStart(p,n,from);}
static uint32_t scannerRandom(uint32_t& s){s^=s<<13;s^=s>>17;s^=s<<5;return s;}
static void checkStart(const uint8_t* p,size_t n,size_t from,uint64_t& comparisons){
 const auto expected=scalarAnnexBNext(p,n,from);
 const auto actual=bulkAnnexBNext(p,n,from);
 if(actual!=expected){std::cerr<<"AnnexB search mismatch size="<<n<<" from="<<from<<" expected="<<expected<<" actual="<<actual<<"\n";std::abort();}
 ++comparisons;
}
static void testAnnexBScannerDifferential(){
 uint64_t comparisons=0;
 constexpr uint8_t alphabet[]{0,1,2,3,255};
 // Exhaust all byte words up to length 8, including overlapping 3/4-byte
 // boundaries and every possible starting offset. The visible span is
 // surrounded by bytes that could complete a start code outside the span.
 std::array<uint8_t,16> small{};
 small[0]=1;small[15]=1;
 size_t words=1;
 for(size_t n=0;n<=8;++n){
  for(size_t code=0;code<words;++code){
   auto q=code;
   for(size_t i=0;i<n;++i){small[i+1]=alphabet[q%5];q/=5;}
   small[n+1]=1;small[n+2]=0;
   for(size_t from=0;from<=n+2;++from)checkStart(small.data()+1,n,from,comparisons);
  }
  words*=5;
 }
 // Vary alignment, small tails, entropy and zero density. Insert real
 // boundary and escaped-looking 00 00 03 sequences among random bytes.
 uint32_t seed=0x9e3779b9u;
 std::array<uint8_t,2064> random{};
 for(unsigned sample=0;sample<8192;++sample){
  const size_t n=scannerRandom(seed)%2049,offset=scannerRandom(seed)%16;
  const unsigned mode=sample%4;
  for(size_t i=0;i<n;++i){
   const auto r=scannerRandom(seed);
   random[offset+i]=static_cast<uint8_t>(mode==0?r:mode==1?r%4:mode==2?(r%8?0:3):(r%2?0:255));
  }
  if(n>=8){const size_t at=offset+scannerRandom(seed)%(n-7);random[at]=0;random[at+1]=0;random[at+2]=3;random[at+3]=1;
   random[at+4]=0;random[at+5]=0;random[at+6]=0;random[at+7]=1;}
  for(unsigned i=0;i<16;++i)checkStart(random.data()+offset,n,scannerRandom(seed)%(n+3),comparisons);
 }
 // Long AV payload-like nonzero runs, boundary starts around alignment and
 // page-size cliffs, trailing zeros, and a long run ending exactly at 1.
 std::vector<uint8_t> longRun(1024*1024+64,0x55);
 for(size_t at:{size_t{31},size_t{64},size_t{4094},size_t{65533},size_t{1048573}}){
  longRun[at]=0;longRun[at+1]=0;longRun[at+2]=0;longRun[at+3]=1;
  for(size_t from=at-2;from<=at+5;++from)for(size_t extra=0;extra<=5;++extra)checkStart(longRun.data(),at+extra,from,comparisons);
 }
 checkStart(longRun.data(),longRun.size(),0,comparisons);
 std::fill(longRun.begin(),longRun.end(),uint8_t{0});
 checkStart(longRun.data(),longRun.size(),0,comparisons);
 longRun.back()=1;
 for(size_t from:{size_t{0},size_t{1},longRun.size()-4,longRun.size()-3,longRun.size()-2,longRun.size()})
  checkStart(longRun.data(),longRun.size(),from,comparisons);
 checkStart(longRun.data(),longRun.size(),(std::numeric_limits<size_t>::max)(),comparisons);
 assert(AnnexBNextStart(nullptr,0,0)==0&&AnnexBNextStart(nullptr,5,0)==5);
 std::cout<<"AnnexB boundary differential: "<<comparisons<<" comparisons PASS\n";
}

// Optional developer-only CPU microbenchmark. Fixed byte distributions are
// synthetic (not actual encoded pictures), alternating execution order and
// taking the fastest run to reduce scheduling noise. No timing threshold in CI.
using StartFinder=size_t(*)(const uint8_t*,size_t,size_t);
static TEST_NOINLINE uint64_t scanAll(StartFinder find,const std::vector<uint8_t>& data,size_t from){
 uint64_t check=0;
 while(from<data.size()){
  const auto start=find(data.data(),data.size(),from);
  if(start==data.size())break;
  const auto size=AnnexBStartCodeSize(data.data(),data.size(),start);
  if(!size)std::abort();
  check=check*257+start;from=start+size;
 }
 return check;
}
struct ScanMeasure {double milliseconds;uint64_t checksum;};
static ScanMeasure scanMeasure(StartFinder find,const std::vector<uint8_t>& data,size_t repeats){
 volatile uint64_t checksum=0;const auto begin=std::chrono::steady_clock::now();
 for(size_t i=0;i<repeats;++i)checksum=checksum+scanAll(find,data,i%8);
 const double elapsed=std::chrono::duration<double,std::milli>(std::chrono::steady_clock::now()-begin).count();
 return {elapsed,checksum};
}
static void benchmarkAnnexBScanner(){
 const char* names[]={"64KiB payload-like","256KiB payload-like","zero run","alternating zero/2","dense mixed bytes","90% zeros"};
 for(unsigned mode=0;mode<6;++mode){
  const size_t n=mode==0?65536:262144;
  std::vector<uint8_t> data(n);uint32_t seed=0x9e3779b9u;
  for(size_t i=0;i<n;++i){
   const auto r=scannerRandom(seed);
   data[i]=static_cast<uint8_t>(mode<=1?r:mode==2?0:mode==3?(i%2?2:0):mode==4?r%4:(r%10?0:3));
  }
  if(mode<=1)for(size_t i=0;i+8<n;i+=n/8){data[i]=0;data[i+1]=0;data[i+2]=0;data[i+3]=1;data[i+4]=0x42;}
  if(mode==2)data.back()=1;
  const size_t repeats=(64u*1024u*1024u)/n;
  double scalar=1e9,bulk=1e9;uint64_t checksum=0;
  for(unsigned pass=0;pass<4;++pass){
   const auto first=scanMeasure(pass%2?bulkAnnexBNext:scalarAnnexBNext,data,repeats);
   const auto second=scanMeasure(pass%2?scalarAnnexBNext:bulkAnnexBNext,data,repeats);
   if(first.checksum!=second.checksum)std::abort();
   checksum=first.checksum;
   scalar=(std::min)(scalar,pass%2?second.milliseconds:first.milliseconds);
   bulk=(std::min)(bulk,pass%2?first.milliseconds:second.milliseconds);
  }
  std::cout<<names[mode]<<": scalar="<<std::fixed<<std::setprecision(3)<<scalar<<" ms bulk="<<bulk
           <<" ms speedup="<<scalar/bulk<<" checksum="<<checksum<<"\n";
 }
}
#undef TEST_NOINLINE
static void nal(std::vector<uint8_t>& v,unsigned t,bool first=false){v.insert(v.end(),{0,0,0,1,static_cast<uint8_t>(t<<1),1,static_cast<uint8_t>(first?0x80:0x42),0x55});}
static bool valid(const std::vector<uint8_t>& v,bool idr){return ValidAu(v.data(),v.size(),idr);}
static void avcNal(std::vector<uint8_t>& v,unsigned t,bool first=false){v.insert(v.end(),{0,0,0,1,static_cast<uint8_t>((t==5?0x60:0x20)|t),static_cast<uint8_t>(first?0x80:0x42),0x55});}
static bool avcValid(const std::vector<uint8_t>& v,bool idr){return ValidH264Au(v.data(),v.size(),idr);}
static void testAccessUnitBoundaries(){
 // Allow parameter sets before the first AUD, but never combine headers
 // across two AUDs to claim a complete recovery picture.
 std::vector<uint8_t> hevc,avc;
 nal(hevc,32);nal(hevc,33);nal(hevc,34);nal(hevc,35);nal(hevc,39);
 avcNal(avc,7);avcNal(avc,8);avcNal(avc,9);avcNal(avc,6);
 auto twoHevc=hevc,twoAvc=avc;
 nal(twoHevc,35);nal(twoHevc,19,true);
 avcNal(twoAvc,9);avcNal(twoAvc,5,true);
 nal(hevc,19,true);avcNal(avc,5,true);
 auto suffix=hevc;nal(suffix,19,false);nal(suffix,40);
 auto filler=avc;avcNal(filler,5,false);avcNal(filler,12);
 // Even the first AUD is too late once an ordinary picture has begun.
 std::vector<uint8_t> hevcP,avcP;
 nal(hevcP,1,true);nal(hevcP,35);nal(hevcP,1,false);
 avcNal(avcP,1,true);avcNal(avcP,9);avcNal(avcP,1,false);
 assert(!valid(hevcP,false)&&!avcValid(avcP,false));
 for(bool forceIdr:{false,true}){
  assert(valid(suffix,forceIdr)&&avcValid(filler,forceIdr));
  assert(!valid(twoHevc,forceIdr)&&!avcValid(twoAvc,forceIdr));
  // A new prefix ends the picture even if a continuation slice follows.
  for(unsigned prefix:{32u,33u,34u,35u,39u}){
   auto split=hevc;nal(split,prefix);assert(!valid(split,forceIdr));
   nal(split,19,false);assert(!valid(split,forceIdr));
  }
  for(unsigned prefix:{6u,7u,8u,9u}){
   auto split=avc;avcNal(split,prefix);assert(!avcValid(split,forceIdr));
   avcNal(split,5,false);assert(!avcValid(split,forceIdr));
  }
 }
}
static void testAdapterAffinity(){
 using Code=vrfusion::DiagnosticCode;
 const AdapterKey producer{-7,0xdeadbeefu};
 AdapterAffinity empty(producer);
 assert(empty.FailureCode(false)==Code::UNKNOWN);
 assert(empty.FailureCode(true)==Code::NO_NVIDIA_ADAPTER);
 AdapterAffinity integrated(producer);
 assert(!integrated.Observe(0x8086,producer)); // exact producer LUID but not NVIDIA
 assert(!integrated.Observe(0x1002,{-7,1}));
 assert(integrated.FailureCode(true)==Code::NO_NVIDIA_ADAPTER);
 AdapterAffinity different(producer);
 assert(!different.Observe(0x8086,producer));
 assert(!different.Observe(0x10de,{-8,producer.low})); // high differs
 assert(!different.Observe(0x10de,{producer.high,producer.low+1})); // low differs
 assert(different.FailureCode(false)==Code::UNKNOWN);
 assert(different.FailureCode(true)==Code::ADAPTER_LUID_MISMATCH);
 assert(different.Observe(0x10de,producer));
 assert(different.FailureCode(false)==Code::UNKNOWN&&different.FailureCode(true)==Code::UNKNOWN);
 assert(AdapterFailureText(Code::NO_NVIDIA_ADAPTER)=="matching NVIDIA adapter unavailable [200:NO_NVIDIA_ADAPTER]");
 assert(AdapterFailureText(Code::ADAPTER_LUID_MISMATCH)=="matching NVIDIA adapter unavailable [201:ADAPTER_LUID_MISMATCH]");
 assert(AdapterFailureText(Code::UNKNOWN)=="matching NVIDIA adapter unavailable");
 assert(AdapterFailureText(Code::DEVICE_REMOVED)=="matching NVIDIA adapter unavailable");
 assert(different.SameProducer(producer)&&!different.SameProducer({-8,producer.low}));
 assert(different.MatchesDevice(0x10de,producer)&&!different.MatchesDevice(0x1002,producer));
 assert(!different.MatchesDevice(0x10de,{producer.high,producer.low+1}));
 assert(std::string(AdapterFailureMarker(Code::NO_NVIDIA_ADAPTER))=="GPU_NATIVE_ADAPTER_V1 200 END_ADAPTER");
 assert(std::string(AdapterFailureMarker(Code::ADAPTER_LUID_MISMATCH))=="GPU_NATIVE_ADAPTER_V1 201 END_ADAPTER");
 assert(AdapterFailureMarker(Code::UNKNOWN)==nullptr&&AdapterFailureMarker(Code::DEVICE_REMOVED)==nullptr);
 try {throw AdapterAffinityError(Code::ADAPTER_LUID_MISMATCH);}
 catch(const AdapterAffinityError& e){assert(e.code==Code::ADAPTER_LUID_MISMATCH&&std::string(e.what())==AdapterFailureText(e.code));}
}
static void testNativeDeviceLoss(){
 using Code=vrfusion::DiagnosticCode;
 for(uint32_t exact:{0x887A0005u,0x887A0006u,0x887A0007u}){
  assert(NativeDeviceLossCode(exact,0)==Code::DEVICE_REMOVED);
  assert(NativeDeviceLossCode(0x80004005u,exact)==Code::DEVICE_REMOVED);
 }
 for(uint32_t ordinary:{0u,0x102u,0x80u,0x80004005u,0x887A0001u,0x887A000Au,0x887A0020u}){
  assert(NativeDeviceLossCode(ordinary,0)==Code::UNKNOWN);
  assert(NativeDeviceLossCode(0x80004005u,ordinary)==Code::UNKNOWN);
 }
 for(unsigned bits=0;bits<16;++bits){
  assert(MayReturnNativeSlot((bits&1)!=0,(bits&2)!=0,(bits&4)!=0,(bits&8)!=0)==(bits==2));
 }
 try{throw NativeDeviceLossError();}catch(const NativeDeviceLossError& e){
  assert(std::string(e.what())=="GPU device removed or reset [202:DEVICE_REMOVED]");
  assert(std::string(kNativeDeviceLossMarker)=="GPU_NATIVE_DEVICE_LOSS_V1 202 END_DEVICE");
 }
}
static void testNativePowerFence(){
 using R=NativePowerObservation;
 NativePowerFence f;
 assert(f.Observe({1000,900,1002,true})==R::Stable);
 assert(f.Observe({2000,1900,2002,true})==R::Stable); // ordinary scheduling stall
 assert(f.Observe({3000,0,3200,true})==R::Unavailable); // invalid bracket does not reset
 assert(f.Observe({3001,2900,3002,false})==R::Unavailable);
 assert(f.Observe({3001,2900,3002,true})==R::Stable);
 // Sleep bias lower bound must exceed original high by strictly >250 ms.
 assert(f.Observe({4000,3648,4002,true})==R::Stable);
 assert(f.Observe({5000,4647,5002,true})==R::SleepBiasIncreased);
 assert(f.Observe({6000,5900,6002,true})==R::SleepBiasIncreased); // latched, never revive
 NativePowerFence regression;
 assert(regression.Observe({1000,990,1002,true})==R::Stable);
 assert(regression.Observe({1001,991,1002,true})==R::ClockRegressed);
 NativePowerFence unbiasedRegress;
 assert(unbiasedRegress.Observe({1000,990,1001,true})==R::Stable);
 assert(unbiasedRegress.Observe({1002,989,1003,true})==R::ClockRegressed);
 NativePowerFence invalid;
 assert(invalid.Observe({10,1000,11,true})==R::Unavailable);
 assert(invalid.Observe({2000,1800,2001,true})==R::Stable);
 assert(invalid.Observe({3000,2800,3001,true})==R::Stable);
 // Quantization around zero bias is valid, bounded and not sleep evidence.
 NativePowerFence zero;
 assert(zero.Observe({0,1,1,true})==R::Stable);
 assert(zero.Observe({2,3,3,true})==R::Stable);
 assert(std::string(NativePowerMarker(R::SleepBiasIncreased))=="GPU_NATIVE_POWER_FENCE_V1 SLEEP_BIAS END_POWER");
 assert(std::string(NativePowerMarker(R::ClockRegressed))=="GPU_NATIVE_POWER_FENCE_V1 CLOCK_UNKNOWN END_POWER");
 assert(std::string(NativePowerMarker(R::Unavailable))=="GPU_NATIVE_POWER_FENCE_V1 CLOCK_UNKNOWN END_POWER");
 try{throw NativePowerFenceError(R::SleepBiasIncreased);}catch(const NativePowerFenceError& e){
  assert(e.observation==R::SleepBiasIncreased&&std::string(e.what())=="native Windows sleep bias increased");
 }
 try{throw NativePowerFenceError(R::ClockRegressed);}catch(const NativePowerFenceError& e){
  assert(e.observation==R::ClockRegressed&&std::string(e.what())=="native Windows power-clock evidence unavailable or regressed");
 }
}
static void testSourceAgeAndDrops(){
 using A=FrameAge;
 assert(ClassifySourceAge(1000,1100,1000)==A::Fresh);
 assert(ClassifySourceAge(1000,1101,1000)==A::Expired);
 assert(ClassifySourceAge(1000,1100,1003)==A::Fresh);
 assert(ClassifySourceAge(1000,1101,1003)==A::Expired);
 assert(ClassifySourceAge(0,1100,1000)==A::Invalid);
 assert(ClassifySourceAge(1000,999,1000)==A::Invalid);
 assert(ClassifySourceAge(1000,1100,0)==A::Invalid);
 assert(ClassifySourceAge(1,std::numeric_limits<int64_t>::max(),1000)==A::Expired);
 SceneAgeDrops drops;drops.SetEpoch(2);drops.Note(2,false);drops.Note(2,true);drops.Note(4,true);
 assert(drops.beforeEncode==1&&drops.beforeSend==1);
 drops.SetEpoch(2);assert(drops.beforeEncode==1);drops.SetEpoch(3);drops.Note(3,true);assert(!drops.beforeSend&&!drops.beforeEncode);
 drops.SetEpoch(4);drops.Note(2,false);drops.Note(4,true);assert(drops.beforeSend==1&&!drops.beforeEncode);
 drops.beforeSend=UINT64_MAX;drops.Note(4,true);assert(drops.beforeSend==UINT64_MAX);
}
static void testSceneRate(){
 SceneRateWindow window;assert(!window.Drain(2,100));
 window.Completed(2,125000);window.Completed(2,125000);window.Completed(4,999999);
 auto r=window.Drain(2,1100);assert(r&&r->bytes==250000&&r->count==2&&r->durationMs==1000);
 assert(!window.Drain(2,2100)); // no completed AU is unknown, not zero rate
 window.Completed(2,125000);window.SetEpoch(3,2200);window.Completed(3,125000);assert(!window.Drain(3,3200));
 window.SetEpoch(4,3300);window.Completed(4,125000);assert(!window.Drain(4,3299)); // regression
 window.SetEpoch(4,4000);window.Completed(4,125000);assert(!window.Drain(4,4899));
 window.Completed(4,125000);r=window.Drain(4,5799);assert(r&&r->durationMs==900&&r->bytes==125000);
 window.Completed(4,125000);assert(!window.Drain(4,8300)); // stale window
 window.Completed(4,SceneRateWindow::kMaxAuBytes+1);window.Completed(4,125000);assert(!window.Drain(4,9300));
 for(uint64_t i=0;i<SceneRateWindow::kMaxCount;++i)window.Completed(4,SceneRateWindow::kMaxAuBytes);
 r=window.Drain(4,10300);assert(r&&r->count==SceneRateWindow::kMaxCount&&r->bytes==SceneRateWindow::kMaxAuBytes*SceneRateWindow::kMaxCount);
 window.Completed(4,125000);assert(!window.Drain(6,11300)); // new owner epoch cannot inherit data
}
int main(int argc,char**argv){
 if(argc==2&&std::string(argv[1])=="--benchmark-annexb"){benchmarkAnnexBScanner();return 0;}
 testAnnexBScannerDifferential();
 testSceneRate();
 testAccessUnitBoundaries();
 testSourceAgeAndDrops();
 testNativePowerFence();
 testNativeDeviceLoss();
 testAdapterAffinity();
 assert(VbvBits(5000000,120)==83333);assert(VbvBits(32000000,60)==1066667);
 assert(VbvBits(150000000,120)==2500000);assert(VbvBits(5000000,1)==2500000);
 for(double fps:{0.,121.,std::numeric_limits<double>::quiet_NaN()}){bool reject=false;try{(void)VbvBits(5000000,fps);}catch(const std::invalid_argument&){reject=true;}assert(reject);}
 EpochPolicy p;assert(p.NeedsIdr(2));p.Commit(2);assert(!p.NeedsIdr(2));assert(p.NeedsIdr(3));p.DiscardEncoded();assert(p.NeedsIdr(2));p.Commit(3);assert(!p.NeedsIdr(3));assert(p.NeedsIdr(4));
 std::vector<uint8_t> v;nal(v,35);nal(v,32);nal(v,33);nal(v,34);nal(v,19,true);assert(valid(v,true));assert(valid(v,false));
 auto extra=v;nal(extra,19,false);assert(valid(extra,true));nal(extra,19,true);assert(!valid(extra,true));
 std::vector<uint8_t> pframe;nal(pframe,1,true);assert(valid(pframe,false));assert(!valid(pframe,true));
 // Native HEVC output represents a single Annex-B picture. Even on
 // ordinary AUs, an IDR cannot contain non-IDR slices (or vice versa).
 auto mixedIdrThenP=v;nal(mixedIdrThenP,1,false);assert(!valid(mixedIdrThenP,false));assert(!valid(mixedIdrThenP,true));
 auto mixedPThenIdr=pframe;nal(mixedPThenIdr,19,false);assert(!valid(mixedPThenIdr,false));assert(!valid(mixedPThenIdr,true));
 // IDR_W_RADL and IDR_N_LP are distinct picture-level NAL types.
 auto mixedIdrTypes=v;nal(mixedIdrTypes,20,false);assert(!valid(mixedIdrTypes,false));assert(!valid(mixedIdrTypes,true));
 std::vector<uint8_t> idr20;nal(idr20,32);nal(idr20,33);nal(idr20,34);nal(idr20,20,true);nal(idr20,20,false);assert(valid(idr20,true));assert(valid(idr20,false));
 auto ordinaryMulti=pframe;nal(ordinaryMulti,1,false);assert(valid(ordinaryMulti,false));
 auto mixedOrdinaryTypes=pframe;nal(mixedOrdinaryTypes,0,false);assert(!valid(mixedOrdinaryTypes,false));
 // Structural oracle for defined VCL types, not full RBSP validation:
 // only matching VCL type is allowed; non-VCL NALs remain independent.
 const unsigned definedTypes[]={0,1,2,3,4,5,6,7,8,9,16,17,18,19,20,21};
 for(unsigned t:definedTypes)for(unsigned u:definedTypes){
  std::vector<uint8_t> pair;nal(pair,35);nal(pair,32);nal(pair,33);nal(pair,34);nal(pair,t,true);nal(pair,u,false);nal(pair,40);
  assert(valid(pair,false)==(t==u));
  assert(valid(pair,true)==(t==u&&(t==19||t==20)));
 }
 std::vector<uint8_t> missing;nal(missing,32);nal(missing,33);nal(missing,19,true);assert(!valid(missing,true));
 std::vector<uint8_t> late;nal(late,19,true);nal(late,32);nal(late,33);nal(late,34);assert(!valid(late,true));
 std::vector<uint8_t> broken;nal(broken,1,false);assert(!valid(broken,false));
 auto forbidden=v;forbidden[4]|=0x80;assert(!valid(forbidden,true));
 auto layer=v;layer[5]|=8;assert(!valid(layer,true));
 assert(!ValidAu(nullptr,0,false));
 std::vector<uint8_t> incomplete={0,0,1,0x26,1};assert(!valid(incomplete,true));
 // A subsequent start code is not RBSP data for the previous NAL.
 std::vector<uint8_t> emptyVps;nal(emptyVps,32);emptyVps.resize(emptyVps.size()-2);
 nal(emptyVps,33);nal(emptyVps,34);nal(emptyVps,19,true);assert(!valid(emptyVps,true));
 auto emptySlice=v;nal(emptySlice,19,false);emptySlice.resize(emptySlice.size()-2);
 nal(emptySlice,35);assert(!valid(emptySlice,true));
 auto paddedEmpty=emptyVps;paddedEmpty.insert(paddedEmpty.begin()+6,3,0);
 assert(!valid(paddedEmpty,true));
 auto eos=v;nal(eos,36);eos.resize(eos.size()-2);assert(valid(eos,true));
 auto eob=v;nal(eob,37);eob.resize(eob.size()-2);assert(valid(eob,true));
 auto both=eos;nal(both,37);both.resize(both.size()-2);assert(valid(both,true));
 auto wrongTemporal=eos;wrongTemporal.back()=2;assert(!valid(wrongTemporal,true));
 auto postEos=eos;nal(postEos,19,false);assert(!valid(postEos,true));
 auto postEob=both;nal(postEob,35);assert(!valid(postEob,true));
 auto nonemptyEos=v;nal(nonemptyEos,36);assert(!valid(nonemptyEos,true));
 std::vector<uint8_t> onlyEos;nal(onlyEos,36);onlyEos.resize(onlyEos.size()-2);assert(!valid(onlyEos,false));
 // Reserved VCL NAL types cannot establish a picture, even with valid
 // headers and correctly-shaped first/continuation slice flags.
 for(unsigned t=10;t<=31;++t){
  if(t>=16&&t<=21)continue;
  std::vector<uint8_t> rsv;nal(rsv,32);nal(rsv,33);nal(rsv,34);nal(rsv,t,true);
  assert(!valid(rsv,false));assert(!valid(rsv,true));
  nal(rsv,t,false);assert(!valid(rsv,false));assert(!valid(rsv,true));
 }
 std::vector<uint8_t> avc;avcNal(avc,9);avcNal(avc,7);avcNal(avc,8);avcNal(avc,5,true);assert(avcValid(avc,true));assert(avcValid(avc,false));
 auto avcExtra=avc;avcNal(avcExtra,5,false);assert(avcValid(avcExtra,true));avcNal(avcExtra,5,true);assert(!avcValid(avcExtra,true));
 std::vector<uint8_t> avcP;avcNal(avcP,1,true);assert(avcValid(avcP,false));assert(!avcValid(avcP,true));
 // The ordinary (non-forced) AU path must still describe one picture.
 auto avcIdrThenP=avc;avcNal(avcIdrThenP,1,false);assert(!avcValid(avcIdrThenP,false));assert(!avcValid(avcIdrThenP,true));
 auto avcPThenIdr=avcP;avcNal(avcPThenIdr,5,false);assert(!avcValid(avcPThenIdr,false));assert(!avcValid(avcPThenIdr,true));
 auto avcAllIdr=avc;avcNal(avcAllIdr,5,false);assert(avcValid(avcAllIdr,false));assert(avcValid(avcAllIdr,true));
 auto avcAllP=avcP;avcNal(avcAllP,1,false);assert(avcValid(avcAllP,false));assert(!avcValid(avcAllP,true));
 auto avcZeroRefFirst=avc;avcZeroRefFirst[avcZeroRefFirst.size()-3]=5;assert(!avcValid(avcZeroRefFirst,false));assert(!avcValid(avcZeroRefFirst,true));
 auto avcZeroRefLater=avcAllIdr;avcZeroRefLater[avcZeroRefLater.size()-3]=5;assert(!avcValid(avcZeroRefLater,false));assert(!avcValid(avcZeroRefLater,true));
 for(uint8_t refIdc=1;refIdc<=3;++refIdc){auto avcRef=avcAllIdr;avcRef[avcRef.size()-3]=static_cast<uint8_t>((refIdc<<5)|5);assert(avcValid(avcRef,false));assert(avcValid(avcRef,true));}
 // Ordinary AVC slices cannot cross a reference/non-reference picture
 // boundary, but nal_ref_idc priorities 1..3 may differ within a picture.
 for(uint8_t firstRef=0;firstRef<=3;++firstRef)for(uint8_t nextRef=0;nextRef<=3;++nextRef){
  auto pair=avcAllP;
  pair[4]=static_cast<uint8_t>((firstRef<<5)|1);
  pair[pair.size()-3]=static_cast<uint8_t>((nextRef<<5)|1);
  assert(avcValid(pair,false)==((firstRef==0)==(nextRef==0)));
  assert(!avcValid(pair,true));
 }
 for(uint8_t firstRef=1;firstRef<=3;++firstRef)for(uint8_t nextRef=1;nextRef<=3;++nextRef){
  auto pair=avcAllIdr;
  pair[avc.size()-3]=static_cast<uint8_t>((firstRef<<5)|5);
  pair[pair.size()-3]=static_cast<uint8_t>((nextRef<<5)|5);
  assert(avcValid(pair,true)&&avcValid(pair,false));
 }
 std::vector<uint8_t> avcMissing;avcNal(avcMissing,7);avcNal(avcMissing,5,true);assert(!avcValid(avcMissing,true));
 std::vector<uint8_t> avcLate;avcNal(avcLate,5,true);avcNal(avcLate,7);avcNal(avcLate,8);assert(!avcValid(avcLate,true));
 std::vector<uint8_t> avcBroken;avcNal(avcBroken,1,false);assert(!avcValid(avcBroken,false));
 auto avcForbidden=avc;avcForbidden[4]|=0x80;assert(!avcValid(avcForbidden,true));
 std::vector<uint8_t> avcPartition;avcNal(avcPartition,2,true);assert(!avcValid(avcPartition,false));
 std::vector<uint8_t> emptySps;avcNal(emptySps,7);emptySps.resize(emptySps.size()-2);
 avcNal(emptySps,8);avcNal(emptySps,5,true);assert(!avcValid(emptySps,true));
 auto emptyAvcSlice=avc;avcNal(emptyAvcSlice,5,false);emptyAvcSlice.resize(emptyAvcSlice.size()-2);
 avcNal(emptyAvcSlice,9);assert(!avcValid(emptyAvcSlice,true));
 auto avcEos=avc;avcEos.insert(avcEos.end(),{0,0,0,1,10});assert(avcValid(avcEos,true));
 auto avcEob=avc;avcEob.insert(avcEob.end(),{0,0,0,1,11});assert(avcValid(avcEob,true));
 auto avcEnds=avcEos;avcEnds.insert(avcEnds.end(),{0,0,0,1,11});assert(avcValid(avcEnds,true));
 auto avcFiller=avcEos;avcFiller.insert(avcFiller.end(),{0,0,0,1,12,0x80});assert(avcValid(avcFiller,true));
 auto badEosRef=avcEos;badEosRef.back()|=0x20;assert(!avcValid(badEosRef,true));
 auto avcAfterEos=avcEos;avcNal(avcAfterEos,5,false);assert(!avcValid(avcAfterEos,true));
 auto avcAfterEob=avcEnds;avcNal(avcAfterEob,9);assert(!avcValid(avcAfterEob,true));
 auto avcNonemptyEnd=avcEos;avcNonemptyEnd.push_back(0x80);assert(!avcValid(avcNonemptyEnd,true));
 std::vector<uint8_t> avcOnlyEnd{0,0,0,1,10};assert(!avcValid(avcOnlyEnd,false));
 if(argc==3||argc==4){const bool h264=argc==4&&std::string(argv[3])=="h264";std::ifstream f(argv[1],std::ios::binary);assert(f);std::vector<uint8_t> file((std::istreambuf_iterator<char>(f)),{});assert(!file.empty());
  std::vector<size_t> aud;std::vector<unsigned> types;std::vector<size_t> offsets;
  for(size_t i=0;i+5<file.size();++i){size_t sc=0;if(!file[i]&&!file[i+1]){if(file[i+2]==1)sc=3;else if(!file[i+2]&&file[i+3]==1)sc=4;}if(!sc)continue;const unsigned t=h264?(file[i+sc]&31):((file[i+sc]>>1)&63);offsets.push_back(i);types.push_back(t);if(t==(h264?9u:35u))aud.push_back(i);i+=sc-1;}
  assert(!aud.empty()&&aud[0]==0);assert(aud.size()==static_cast<size_t>(std::stoul(argv[2])));
  for(size_t i=0;i<aud.size();++i){const auto end=i+1<aud.size()?aud[i+1]:file.size();bool idr=false;for(size_t j=0;j<offsets.size();++j)if(offsets[j]>=aud[i]&&offsets[j]<end&&(h264?types[j]==5:(types[j]==19||types[j]==20)))idr=true;assert(h264?ValidH264Au(file.data()+aud[i],end-aud[i],idr):ValidAu(file.data()+aud[i],end-aud[i],idr));if(i==0)assert(idr);}
 }
 return 0;
}
