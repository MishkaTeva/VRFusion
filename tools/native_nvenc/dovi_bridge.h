#pragma once
#include <windows.h>
#include "../dolby_vision/dovi_live.h"
#include "stream_policy.h"
#include <array>
#include <cmath>
#include <cstdint>
#include <iomanip>
#include <sstream>
#include <stdexcept>
#include <string>
#include <vector>
namespace vrfusion_native {
struct DoviConfig {
 unsigned level=0;
 std::array<uint8_t,24> record{};
};
// Public Dolby Vision level table (Dec 2024), minimum high-tier capability
// for configured CBR plus conservative 1 Mbps RPU/overhead allowance.
// https://ott.dolby.com/OnDelKits/Dolby_Vision_Online_Delivery_Kit/v1/Documentation/Specs/Visio_Profiles/help_files/topics/c_dovi_levels.html
inline DoviConfig DoviP81Config(double fps,int bitrate) {
 if(!std::isfinite(fps)||fps<1||fps>120||bitrate<5||bitrate>150)throw std::invalid_argument("DOVI requires 1..120 FPS and bounded CBR 5..150 Mbps");
 struct Limit{uint64_t pps;unsigned width,highMbps;};
 constexpr Limit table[]={{22118400,1280,50},{27648000,1280,50},{49766400,1920,70},{62208000,2560,70},{124416000,3840,70},{199065600,3840,130},{248832000,3840,130},{398131200,3840,130},{497664000,3840,130},{995328000,3840,240},{995328000,7680,240},{1990656000,7680,480},{3981312000,7680,800}};
 const uint64_t fpsMilli=static_cast<uint64_t>(std::llround(fps*1000));
 const uint64_t pixelRateTimes1000=uint64_t(2160)*1080*fpsMilli;
 DoviConfig cfg;
 for(unsigned i=0;i<sizeof(table)/sizeof(table[0]);i++){
  if(table[i].width>=2160&&pixelRateTimes1000<=table[i].pps*1000&&unsigned(bitrate+1)<=table[i].highMbps){cfg.level=i+1;break;}
 }
 if(!cfg.level)throw std::invalid_argument("DOVI rate exceeds supported level");
 const unsigned fields=(8u<<9)|(cfg.level<<3)|5u; // profile8, RPU=1 EL=0 BL=1
 cfg.record[0]=1;cfg.record[1]=0;cfg.record[2]=uint8_t(fields>>8);cfg.record[3]=uint8_t(fields);cfg.record[4]=0x10; // HDR10-compatible P8.1
 return cfg;
}
inline std::string DoviRecordHex(const DoviConfig& cfg) {
 std::ostringstream s;s<<std::hex<<std::setfill('0');for(auto v:cfg.record)s<<std::setw(2)<<unsigned(v);return s.str();
}
class DoviRpu {
 HMODULE dll=nullptr;
 using Abi=decltype(&vrfusion_dovi_abi_version);
 using Make=decltype(&vrfusion_dovi_make_rpu);
 Make make=nullptr;
 static bool HasSingleRpu(const uint8_t*p,size_t n){
  if(n<8||n>VRFUSION_DOVI_MAX_NAL_BYTES||p[0]||p[1]||p[2]||p[3]!=1||p[4]!=0x7c||p[5]!=1)return false;
  for(size_t i=6;i+2<n;++i)if(p[i]==0&&p[i+1]==0&&p[i+2]==1)return false;
  return true;
 }
public:
 struct Result{std::array<uint8_t,VRFUSION_DOVI_MAX_NAL_BYTES> bytes{};uint32_t count=0;VrfusionDoviStats stats{};};
 DoviRpu(){
  wchar_t path[32768]{};DWORD n=GetModuleFileNameW(nullptr,path,32768);
  if(!n||n>=32768)throw std::runtime_error("DOVI helper path unavailable");
  std::wstring sibling(path,n);auto slash=sibling.find_last_of(L"\\/");
  if(slash==std::wstring::npos)throw std::runtime_error("DOVI helper path unavailable");
  sibling.resize(slash+1);sibling+=L"vrfusion_dovi_live.dll";
  dll=LoadLibraryExW(sibling.c_str(),nullptr,LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR|LOAD_LIBRARY_SEARCH_SYSTEM32);
  if(!dll)throw std::runtime_error("DOVI serializer DLL missing or incomplete");
  try{
   auto abi=reinterpret_cast<Abi>(GetProcAddress(dll,"vrfusion_dovi_abi_version"));
   make=reinterpret_cast<Make>(GetProcAddress(dll,"vrfusion_dovi_make_rpu"));
   if(!abi||!make||abi()!=VRFUSION_DOVI_ABI_VERSION)throw std::runtime_error("DOVI serializer ABI mismatch");
   const auto black=Generate(0,0,0);
   if(black.stats.measured_min||black.stats.measured_max||black.stats.measured_avg||
      black.stats.encoded_min!=0||black.stats.encoded_max!=2081||black.stats.encoded_avg!=819||!black.stats.normalized)
       throw std::runtime_error("DOVI serializer black self-test failed");
   const auto white=Generate(203,203,203);
   if(!white.stats.measured_max||white.stats.measured_max!=white.stats.measured_avg||
      white.stats.measured_min!=white.stats.measured_max)throw std::runtime_error("DOVI serializer white self-test failed");
  }catch(...){FreeLibrary(dll);dll=nullptr;throw;}
 }
 ~DoviRpu(){if(dll)FreeLibrary(dll);}
 DoviRpu(const DoviRpu&)=delete;DoviRpu&operator=(const DoviRpu&)=delete;
 Result Generate(float min,float max,float mean){
  Result out;
  if(make(VRFUSION_DOVI_SCENE_REFRESH,min,max,mean,out.bytes.data(),uint32_t(out.bytes.size()),&out.count,&out.stats)!=0||
     !HasSingleRpu(out.bytes.data(),out.count)||out.stats.reserved||
     out.stats.measured_min>out.stats.measured_avg||out.stats.measured_avg>out.stats.measured_max||
     out.stats.encoded_min>out.stats.encoded_avg||out.stats.encoded_avg>=out.stats.encoded_max)
      throw std::runtime_error("DOVI serializer rejected measured frame");
  return out;
 }
 // Validate actual base-layer AU and one AUD before adding RPU. No metadata
 // is transmitted if picture association, first slice, IDR or RPU fails.
 static void Append(std::vector<char>& packet,const Result& rpu,bool requireIdr){
  const auto*p=reinterpret_cast<const uint8_t*>(packet.data());const size_t n=packet.size();
  if(!ValidAu(p,n,requireIdr)||!HasSingleRpu(rpu.bytes.data(),rpu.count))throw std::runtime_error("DOVI invalid base AU/RPU");
  unsigned aud=0;bool vcl=false;
  for(size_t i=0;i+3<n;){
   size_t start=0;if(!p[i]&&!p[i+1]&&p[i+2]==1)start=3;
   else if(i+4<n&&!p[i]&&!p[i+1]&&!p[i+2]&&p[i+3]==1)start=4;
   if(!start){++i;continue;}
   size_t h=i+start;if(h+2>=n)throw std::runtime_error("DOVI truncated NAL");
   unsigned type=(p[h]>>1)&63;
   if(type==35){if(vcl||i!=0)throw std::runtime_error("DOVI misplaced AUD");++aud;}
   if(type<=31)vcl=true;
   if(type==36||type==37)throw std::runtime_error("DOVI unexpected terminal EOS/EOB");
   if(type==62||type==63)throw std::runtime_error("DOVI unexpected existing RPU/EL");
   i=h+2;
  }
  if(aud!=1||!vcl)throw std::runtime_error("DOVI one-AUD one-picture requirement");
  const auto*bytes=reinterpret_cast<const char*>(rpu.bytes.data());packet.insert(packet.end(),bytes,bytes+rpu.count);
 }
};
}
