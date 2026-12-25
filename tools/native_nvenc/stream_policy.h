#pragma once
#include <cstddef>
#include <cstdint>
namespace vrfusion_native {
// No encoder state may reference a discarded encoded picture at the next send.
struct EpochPolicy {
    uint64_t committedEpoch=0;
    bool forceNext=true;
    bool NeedsIdr(uint64_t epoch) const {return forceNext||committedEpoch!=epoch;}
    void DiscardEncoded(){forceNext=true;}
    void Commit(uint64_t epoch){committedEpoch=epoch;forceNext=false;}
};
// Annex B HEVC access unit. Force-IDR boundary must include VPS/SPS/PPS + IDR.
inline bool ValidAu(const uint8_t* p,size_t n,bool requireIdr) {
    if(!p||n<5)return false;
    bool vps=false,sps=false,pps=false,idr=false,first=false,anyVcl=false;
    size_t i=0;
    auto start=[&](size_t k)->size_t {
        if(k+3<=n&&p[k]==0&&p[k+1]==0&&p[k+2]==1)return 3;
        if(k+4<=n&&p[k]==0&&p[k+1]==0&&p[k+2]==0&&p[k+3]==1)return 4;
        return 0;
    };
    if(!start(0))return false;
    while(i<n){const size_t sc=start(i);if(!sc){++i;continue;}const size_t h=i+sc;if(h+2>=n)return false;
        if((p[h]&0x80)||(((p[h]&1)<<5)|(p[h+1]>>3))||!(p[h+1]&7))return false;
        const unsigned type=(p[h]>>1)&63;
        if(type==32)vps=true;else if(type==33)sps=true;else if(type==34)pps=true;
        if(type<=31){const bool isFirst=(p[h+2]&0x80)!=0;
            if(!anyVcl&&(!isFirst||(requireIdr&&!(vps&&sps&&pps))))return false;
            if(isFirst&&first)return false;
            if(isFirst)first=true;
            anyVcl=true;
            if(type==19||type==20)idr=true;else if(requireIdr)return false;
        }
        i=h+2;
    }
    return first&&(!requireIdr||(vps&&sps&&pps&&idr));
}
// H264/AVC Annex B single-picture access unit. NVENC uses ordinary type 1/5
// slices (no data partitioning). first_mb_in_slice==0 is Exp-Golomb code '1',
// so its first RBSP bit identifies the first slice without a full decoder.
inline bool ValidH264Au(const uint8_t* p,size_t n,bool requireIdr) {
    if(!p||n<5)return false;
    bool sps=false,pps=false,idr=false,first=false,anyVcl=false;
    size_t i=0;
    auto start=[&](size_t k)->size_t {
        if(k+3<=n&&p[k]==0&&p[k+1]==0&&p[k+2]==1)return 3;
        if(k+4<=n&&p[k]==0&&p[k+1]==0&&p[k+2]==0&&p[k+3]==1)return 4;
        return 0;
    };
    if(!start(0))return false;
    while(i<n){const size_t sc=start(i);if(!sc){++i;continue;}const size_t h=i+sc;if(h+1>=n)return false;
        if(p[h]&0x80)return false;
        const unsigned type=p[h]&31;
        if(type==0||type>12||type==2||type==3||type==4)return false; // no reserved/partitioned/multilayer NALs
        if(type==7)sps=true;else if(type==8)pps=true;
        if(type==1||type==5){const bool isFirst=(p[h+1]&0x80)!=0;
            if(!anyVcl&&(!isFirst||(requireIdr&&!(sps&&pps))))return false;
            if(isFirst&&first)return false;
            if(isFirst)first=true;
            anyVcl=true;
            if(type==5)idr=true;else if(requireIdr)return false;
        }
        i=h+1;
    }
    return first&&(!requireIdr||(sps&&pps&&idr));
}

}
