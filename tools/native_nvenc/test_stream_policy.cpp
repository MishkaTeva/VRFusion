#include "stream_policy.h"
#include <cassert>
#include <initializer_list>
#include <fstream>
#include <iterator>
#include <string>
#include <vector>
using namespace vrfusion_native;
static void nal(std::vector<uint8_t>& v,unsigned t,bool first=false){v.insert(v.end(),{0,0,0,1,static_cast<uint8_t>(t<<1),1,static_cast<uint8_t>(first?0x80:0x42),0x55});}
static bool valid(const std::vector<uint8_t>& v,bool idr){return ValidAu(v.data(),v.size(),idr);}
static void avcNal(std::vector<uint8_t>& v,unsigned t,bool first=false){v.insert(v.end(),{0,0,0,1,static_cast<uint8_t>((t==5?0x60:0x20)|t),static_cast<uint8_t>(first?0x80:0x42),0x55});}
static bool avcValid(const std::vector<uint8_t>& v,bool idr){return ValidH264Au(v.data(),v.size(),idr);}
int main(int argc,char**argv){
 EpochPolicy p;assert(p.NeedsIdr(2));p.Commit(2);assert(!p.NeedsIdr(2));assert(p.NeedsIdr(3));p.DiscardEncoded();assert(p.NeedsIdr(2));p.Commit(3);assert(!p.NeedsIdr(3));assert(p.NeedsIdr(4));
 std::vector<uint8_t> v;nal(v,35);nal(v,32);nal(v,33);nal(v,34);nal(v,19,true);assert(valid(v,true));assert(valid(v,false));
 auto extra=v;nal(extra,19,false);assert(valid(extra,true));nal(extra,19,true);assert(!valid(extra,true));
 std::vector<uint8_t> pframe;nal(pframe,1,true);assert(valid(pframe,false));assert(!valid(pframe,true));
 std::vector<uint8_t> missing;nal(missing,32);nal(missing,33);nal(missing,19,true);assert(!valid(missing,true));
 std::vector<uint8_t> late;nal(late,19,true);nal(late,32);nal(late,33);nal(late,34);assert(!valid(late,true));
 std::vector<uint8_t> broken;nal(broken,1,false);assert(!valid(broken,false));
 auto forbidden=v;forbidden[4]|=0x80;assert(!valid(forbidden,true));
 auto layer=v;layer[5]|=8;assert(!valid(layer,true));
 assert(!ValidAu(nullptr,0,false));
 std::vector<uint8_t> incomplete={0,0,1,0x26,1};assert(!valid(incomplete,true));
 std::vector<uint8_t> avc;avcNal(avc,9);avcNal(avc,7);avcNal(avc,8);avcNal(avc,5,true);assert(avcValid(avc,true));assert(avcValid(avc,false));
 auto avcExtra=avc;avcNal(avcExtra,5,false);assert(avcValid(avcExtra,true));avcNal(avcExtra,5,true);assert(!avcValid(avcExtra,true));
 std::vector<uint8_t> avcP;avcNal(avcP,1,true);assert(avcValid(avcP,false));assert(!avcValid(avcP,true));
 std::vector<uint8_t> avcMissing;avcNal(avcMissing,7);avcNal(avcMissing,5,true);assert(!avcValid(avcMissing,true));
 std::vector<uint8_t> avcLate;avcNal(avcLate,5,true);avcNal(avcLate,7);avcNal(avcLate,8);assert(!avcValid(avcLate,true));
 std::vector<uint8_t> avcBroken;avcNal(avcBroken,1,false);assert(!avcValid(avcBroken,false));
 auto avcForbidden=avc;avcForbidden[4]|=0x80;assert(!avcValid(avcForbidden,true));
 std::vector<uint8_t> avcPartition;avcNal(avcPartition,2,true);assert(!avcValid(avcPartition,false));
 if(argc==3||argc==4){const bool h264=argc==4&&std::string(argv[3])=="h264";std::ifstream f(argv[1],std::ios::binary);assert(f);std::vector<uint8_t> file((std::istreambuf_iterator<char>(f)),{});assert(!file.empty());
  std::vector<size_t> aud;std::vector<unsigned> types;std::vector<size_t> offsets;
  for(size_t i=0;i+5<file.size();++i){size_t sc=0;if(!file[i]&&!file[i+1]){if(file[i+2]==1)sc=3;else if(!file[i+2]&&file[i+3]==1)sc=4;}if(!sc)continue;const unsigned t=h264?(file[i+sc]&31):((file[i+sc]>>1)&63);offsets.push_back(i);types.push_back(t);if(t==(h264?9u:35u))aud.push_back(i);i+=sc-1;}
  assert(!aud.empty()&&aud[0]==0);assert(aud.size()==static_cast<size_t>(std::stoul(argv[2])));
  for(size_t i=0;i<aud.size();++i){const auto end=i+1<aud.size()?aud[i+1]:file.size();bool idr=false;for(size_t j=0;j<offsets.size();++j)if(offsets[j]>=aud[i]&&offsets[j]<end&&(h264?types[j]==5:(types[j]==19||types[j]==20)))idr=true;assert(h264?ValidH264Au(file.data()+aud[i],end-aud[i],idr):ValidAu(file.data()+aud[i],end-aud[i],idr));if(i==0)assert(idr);}
 }
 return 0;
}
