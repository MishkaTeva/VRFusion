#include "h264_qp_preview.h"
#include <cassert>
#include <algorithm>
#include <iostream>
using namespace vrfusion_native::qp_preview;
int main(){
    Map map{};
    const FrameKey frame{2,7};
    Evidence e{frame,{1080,1080},{1080,1080},0,true};
    unsigned checked=0;
    const auto check=[&](const Evidence& geometry,bool symmetric=false){
        const int shift=geometry.shift;
        map.fill(-99);
        assert(Build(true,true,2160,1080,frame,geometry,map));
        unsigned low=0,high=0,neutral=0;
        for(int row=0;row<68;++row)for(int col=0;col<135;++col){
            // Independent pixel-domain oracle: classify each of a block's
            // horizontal pixels against the eye and shifted source bounds.
            int first=col*16,last=first+15;
            int eye=first/1080,delta=eye?shift:-shift;
            bool available=last/1080==eye;
            for(int x=first;x<=last;++x){
                int sx=x-eye*1080-delta;
                if(sx<0||sx>=1080)available=false;
            }
            const auto centre=eye?geometry.right:geometry.left;
            const double x=first+8.0-eye*1080-delta-centre.x2*.5;
            const double y=(row*16+std::min(row*16+16,1080))*.5-centre.y2*.5;
            const double squared=x*x+y*y;
            const int expected=available?(squared<=270.0*270.0?-3:squared>=486.0*486.0?2:0):0;
            const int got=map[static_cast<std::size_t>(row*135+col)];
            assert(got==expected);
            if(got<0)++low;else if(got>0)++high;else ++neutral;
            ++checked;
        }
        assert(low&&high&&neutral);
        if(symmetric)assert(low>1000&&high>1000&&neutral>1000);
    };
    for(int shift=-120;shift<=120;++shift){
        e.shift=shift;
        check(e,true);
        check({frame,{919,1231},{1217,853},shift,true});
    }
    // Last row is only eight pixels tall. Hit both inclusive radii exactly.
    check({frame,{556,2152},{1004,2152},0,true});
    assert(map[67*135]==-3&&map[67*135+68]==2);
    check({frame,{557,2152},{1003,2152},0,true});
    assert(map[67*135]==0&&map[67*135+68]==0);
    const auto flat=[&]{return std::all_of(map.begin(),map.end(),[](auto n){return n==0;});};
    const auto reject=[&](bool on,bool path,int w,int h,FrameKey key,Evidence value){
        map.fill(-99);
        assert(!Build(on,path,w,h,key,value,map)&&flat());
    };
    e.shift=0;
    reject(false,true,2160,1080,frame,e);
    reject(true,false,2160,1080,frame,e);
    reject(true,true,1440,720,frame,e);
    reject(true,true,2160,1079,frame,e);
    reject(true,true,2160,1080,{3,7},e);
    reject(true,true,2160,1080,{4,7},e);
    reject(true,true,2160,1080,{2,8},e);
    e.verified=false;reject(true,true,2160,1080,frame,e);e.verified=true;
    e.shift=121;reject(true,true,2160,1080,frame,e);
    e.shift=-121;reject(true,true,2160,1080,frame,e);
    e.shift=120;e.left.x2=1;reject(true,true,2160,1080,frame,e);
    e.shift=0;e.left={1000,1200};e.right={1160,960};
    assert(Build(true,true,2160,1080,frame,e,map));
    assert(map[37*135+31]==-3&&map[30*135+104]==-3);
    std::cout<<"H264_QP_PREVIEW_PASS blocks="<<checked<<" invalid=11\n";
}
