#undef NDEBUG
#include "fractional_playback_resampler.h"
#include <cassert>
#include <cstdio>
#include <vector>
using namespace vraudio::fractional_playback;
using vraudio::drift_advisor::Advice;
using vraudio::drift_advisor::Scope;
using vraudio::drift_advisor::Source;
namespace {
const Scope s{1,2,3,4,5,Source::Synthetic};
Advice ratio(double ppm){return {1.+ppm/1000000.,ppm,false,false};}
std::vector<int16_t> render(const std::vector<int16_t>& data,double ppm,size_t chunk,size_t cap){
 Resampler f;assert(f.Begin(true,s));std::vector<int16_t> queue,out;size_t offset=0;
 while(offset<data.size()||queue.size()>=2*Resampler::kTaps){
  const size_t take=std::min(chunk*2,data.size()-offset);queue.insert(queue.end(),data.begin()+static_cast<std::ptrdiff_t>(offset),data.begin()+static_cast<std::ptrdiff_t>(offset+take));offset+=take;
  std::vector<int16_t> scratch(cap*2);const auto r=f.Process(true,true,true,true,s,ratio(ppm),queue.data(),queue.size()/2,scratch.data(),cap);
  assert(r.accepted&&r.producedFrames<=cap&&r.consumedFrames<=queue.size()/2);
  out.insert(out.end(),scratch.begin(),scratch.begin()+static_cast<std::ptrdiff_t>(r.producedFrames*2));queue.erase(queue.begin(),queue.begin()+static_cast<std::ptrdiff_t>(r.consumedFrames*2));
  if(offset==data.size()&&r.producedFrames==0)break;
 }
 return out;
}
void signals(){
 constexpr double pi=3.14159265358979323846;std::vector<int16_t> signal;
 for(size_t i=0;i<8192;++i){const double n=static_cast<double>(i);signal.push_back(static_cast<int16_t>(std::lround(12000.*std::sin(2*pi*1000.*n/48000.))));signal.push_back(3456);}
 for(double ppm:{-1000.,-500.,0.,500.,1000.}){
  const auto whole=render(signal,ppm,8192,8192),chunked=render(signal,ppm,37,17);assert(whole==chunked&&!whole.empty());
  double maxError=0.;for(size_t i=0;i<whole.size()/2;++i){const double sourceIndex=15.+static_cast<double>(i)*(1.+ppm/1000000.);
   const double expected=12000.*std::sin(2*pi*1000.*sourceIndex/48000.);maxError=std::max(maxError,std::abs(static_cast<double>(whole[2*i])-expected));assert(whole[2*i+1]==3456);
  }assert(maxError<5.);std::printf("ratio %+g ppm, %zu frames, max 1kHz error %.3f counts; chunk parity\n",ppm,whole.size()/2,maxError);
 }
 std::vector<int16_t> rails(512*2);for(size_t i=0;i<512;++i){rails[2*i]=32767;rails[2*i+1]=-32768;}
 const auto out=render(rails,500,35,11);for(size_t i=0;i<out.size()/2;++i)assert(out[2*i]==32767&&out[2*i+1]==-32768);
}
void gates(){
 Resampler f;std::array<int16_t,64> in{},out{};assert(!f.Begin(false,s));assert(!f.Process(true,true,true,true,s,ratio(1),in.data(),32,out.data(),32).accepted);
 assert(f.Begin(true,s));auto r=f.Process(true,true,true,true,s,ratio(0),in.data(),31,out.data(),32);assert(r.accepted&&r.producedFrames==0&&r.consumedFrames==0);
 r=f.Process(true,true,true,true,s,ratio(0),in.data(),32,out.data(),32);assert(r.accepted&&r.producedFrames==1&&r.consumedFrames==1);
 assert(!f.Process(true,true,false,true,s,ratio(0),in.data(),32,out.data(),32).accepted);assert(!f.Process(true,true,true,true,s,ratio(0),in.data(),32,out.data(),32).accepted);
 assert(f.Begin(true,s));assert(!f.Process(true,true,true,true,s,ratio(1001.),in.data(),32,out.data(),32).accepted);
 assert(f.Begin(true,s));assert(!f.Process(true,true,true,true,s,std::nullopt,in.data(),32,out.data(),32).accepted);
 assert(f.Begin(true,s));auto changed=s;changed.route=8;assert(!f.Process(true,true,true,true,changed,ratio(0),in.data(),32,out.data(),32).accepted);
 assert(f.Begin(true,s));assert(!f.Process(true,true,true,false,s,ratio(0),in.data(),32,out.data(),32).accepted);
}
}
int main(){signals();gates();std::puts("FRACTIONAL_PLAYBACK_RESAMPLER_REFERENCE_PASS");}
