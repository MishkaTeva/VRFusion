#include "../driver_vrfusion/src/focus_zoom_preview.h"
#include "../driver_vrfusion/src/stereo_layout.h"
#include <cstdlib>
#include <iostream>
#include <type_traits>
#include <limits>

using namespace vrfusion::focus_zoom_preview;
#define CHECK(x) do {if(!(x)){std::cerr<<"failed: "<<#x<<" at "<<__LINE__<<'\n';std::exit(1);}}while(false)
static_assert(vrfusion::kStereoWidth==2*vrfusion::kEyeWidth);
static_assert(!std::is_convertible_v<Point<Eye::Left>,Point<Eye::Right>>);
static_assert(!std::is_convertible_v<Rect<Eye::Right>,Rect<Eye::Left>>);
static constexpr Scope scope{0x100000001ULL,0x100000002ULL,0x100000003ULL};
static constexpr Geometry actual{vrfusion::kEyeWidth,vrfusion::kEyeHeight,
    {539.25,543.75},{541.5,536.25}};

static Input Sample(Geometry g,uint64_t seq,uint64_t at,bool held,uint64_t ticket=0){
    return {scope,seq,at,ticket,2*g.eyeWidth,g.eyeHeight,true,true,true,true,
            held,Color::Sdr,0.0};
}
static void Off(const Decision& d,Geometry g){
    CHECK(!d.active&&d.zoom==1.0&&d.geometryKnown);
    CHECK(d.left.x0==0&&d.left.y0==0&&d.left.x1==g.eyeWidth&&d.left.y1==g.eyeHeight);
    CHECK(d.right.x0==0&&d.right.y0==0&&d.right.x1==g.eyeWidth&&d.right.y1==g.eyeHeight);
}
template<Eye E> static void EyeOracle(Rect<E> r,Point<E> c,Geometry g,double z,double sbsOrigin){
    const double w=g.eyeWidth,h=g.eyeHeight;
    CHECK(r.x0>=0&&r.y0>=0&&r.x1<=w&&r.y1<=h);
    CHECK(std::abs((r.x1-r.x0)*z-w)<1e-8);
    CHECK(std::abs((r.y1-r.y0)*z-h)<1e-8);
    const auto near=[](double a,double b){CHECK(std::abs(a-b)<1e-8);};
    // Independent oracle: derive source coordinate by affine interpolation of
    // ROI endpoints, compare against inverse zoom around each optical center.
    for(double x:{0.5,w*0.25,c.x,w*0.75,w-0.5}){
        for(double y:{0.5,h*0.25,c.y,h*0.75,h-0.5}){
            const double mappedX=r.x0+(r.x1-r.x0)*x/w;
            const double mappedY=r.y0+(r.y1-r.y0)*y/h;
            near(mappedX,c.x+(x-c.x)/z);
            near(mappedY,c.y+(y-c.y)/z);
            // Bilinear footprint at output texel centers remains entirely
            // inside logical source eye, even on adjacent SBS seam sides.
            if(x>=0.5&&x<=w-0.5&&y>=0.5&&y<=h-0.5){
                CHECK(mappedX>=0.5-1e-9&&mappedX<=w-0.5+1e-9);
                CHECK(mappedY>=0.5-1e-9&&mappedY<=h-0.5+1e-9);
                CHECK(mappedX+sbsOrigin>=sbsOrigin+0.5-1e-9);
                CHECK(mappedX+sbsOrigin<=sbsOrigin+w-0.5+1e-9);
            }
        }
    }
    near(r.x0+(r.x1-r.x0)*c.x/w,c.x);
    near(r.y0+(r.y1-r.y0)*c.y/h,c.y);
}
static void GeometryOracle(){
    unsigned count=0;
    for(uint32_t w:{2u,17u,539u,1080u,1081u,8192u}){
        for(uint32_t h:{2u,31u,721u,1080u,1081u,8192u}){
            for(double z:{1.3,1.37,1.5,1.8}){
                for(int centerCase=0;centerCase<3;++centerCase){
                    Geometry g{w,h,{0.5,h-0.5},{w-0.5,0.5}};
                    if(centerCase==1){
                        g.left={w*0.3,h*0.62};g.right={w*0.7,h*0.38};
                    }else if(centerCase==2){
                        g.left={w*0.5,h*0.5};g.right={w*0.5,h*0.5};
                    }
                    Preview p(true,scope,g,z);
                    Off(p.Update(Sample(g,1,100,false),100),g);
                    const auto d=p.Update(Sample(g,2,101,true,11),101);
                    CHECK(d.active&&d.zoom==z);
                    EyeOracle(d.left,g.left,g,z,0);
                    EyeOracle(d.right,g.right,g,z,static_cast<double>(w));
                    CHECK(d.left.x1<=w&&d.right.x0>=0);
                    Off(p.Update(Sample(g,3,102,false),102),g);
                    Off(p.Poll(103),g);
                    ++count;
                }
            }
        }
    }
    std::cout<<"stereo geometry cases "<<count<<'\n';
}
static void TicketAndTimeout(){
    Preview p(true,scope,actual,1.5);
    // Startup held does not arm; same ticket after release stays retired.
    Off(p.Update(Sample(actual,1,100,true,7),100),actual);
    Off(p.Update(Sample(actual,2,101,false),101),actual);
    Off(p.Update(Sample(actual,3,102,true,7),102),actual);
    Off(p.Update(Sample(actual,4,103,false),103),actual);
    CHECK(p.Update(Sample(actual,5,104,true,8),104).active);
    CHECK(p.Poll(353).active);
    Off(p.Poll(354),actual); // exact TTL
    Off(p.Update(Sample(actual,6,355,true,8),355),actual);
    Off(p.Update(Sample(actual,7,356,false),356),actual);
    CHECK(p.Update(Sample(actual,8,357,true,9),357).active);
    // New ticket while still held is not a new local release/press.
    Off(p.Update(Sample(actual,9,358,true,10),358),actual);
    Off(p.Update(Sample(actual,10,359,false),359),actual);
    Off(p.Update(Sample(actual,11,360,true,10),360),actual);
    Off(p.Update(Sample(actual,12,361,false),361),actual);
    CHECK(p.Update(Sample(actual,13,362,true,11),362).active);
    uint64_t seq=13;
    for(uint64_t at=462;at<10362;at+=100)
        CHECK(p.Update(Sample(actual,++seq,at,true,11),at).active);
    CHECK(p.Poll(10361).active);
    Off(p.Poll(10362),actual); // exact 10s deadline
    Off(p.Update(Sample(actual,++seq,10363,true,11),10363),actual);
    Off(p.Update(Sample(actual,++seq,10364,false),10364),actual);
    Off(p.Update(Sample(actual,++seq,10614,true,12),10614),actual); // stale arm
    Off(p.Update(Sample(actual,++seq,10615,false),10615),actual);
    CHECK(p.Update(Sample(actual,++seq,10616,true,13),10616).active);
    // Delayed fresh sample after missing interval cannot keep hold alive.
    Off(p.Update(Sample(actual,++seq,10866,true,13),10866),actual);
}
static void Faults(){
    for(int f=0;f<18;++f){
        Preview p(true,scope,actual,1.5);
        Off(p.Update(Sample(actual,1,100,false),100),actual);
        CHECK(p.Update(Sample(actual,2,101,true,2),101).active);
        auto s=Sample(actual,3,102,true,2);
        uint64_t now=102;
        switch(f){
        case 0:s.color=Color::Hdr10;break;
        case 1:s.color=Color::Hlg;break;
        case 2:s.color=Color::Hdr10Plus;break;
        case 3:s.color=Color::DolbyVision;break;
        case 4:s.color=Color::Unknown;break;
        case 5:s.connected=false;break;
        case 6:s.trackingValid=false;break;
        case 7:s.localOptIn=false;break;
        case 8:s.stillPreview=false;break;
        case 9:s.headAngularSpeedRadS=1.200001;break;
        case 10:s.headAngularSpeedRadS=std::numeric_limits<double>::quiet_NaN();break;
        case 11:s.headAngularSpeedRadS=-0.001;break;
        case 12:s.scope.generation=3;break; // same low32, distinct high32
        case 13:s.scope.route=2;break;
        case 14:s.scope.session=1;break;
        case 15:s.sequence=2;break;
        case 16:s.sbsWidth=2159;break;
        case 17:now=352;break; // exact sample TTL
        }
        Off(p.Update(s,now),actual);
        // Foreign/synthetic button-up is not release.
        auto release=Sample(actual,4,now+1,false);
        release.connected=false;Off(p.Update(release,now+1),actual);
        Off(p.Update(Sample(actual,5,now+2,true,3),now+2),actual);
        Off(p.Update(Sample(actual,6,now+3,false),now+3),actual);
        CHECK(p.Update(Sample(actual,7,now+4,true,4),now+4).active);
    }
    Preview a(true,scope,actual,1.5);
    Off(a.Update(Sample(actual,1,100,false),100),actual);
    CHECK(a.Update(Sample(actual,2,101,true,1),101).active);
    Off(a.Update(Sample(actual,4,103,true,1),103),actual); // skipped seq
    Off(a.Update(Sample(actual,5,104,false),104),actual);
    CHECK(a.Update(Sample(actual,6,105,true,2),105).active);
    Off(a.Poll(104),actual); // rollback sticky
    Off(a.Update(Sample(actual,7,106,false),106),actual);
    Off(a.Update(Sample(actual,8,107,true,3),107),actual);
    Preview b(true,scope,actual,1.5);
    Off(b.Update(Sample(actual,1,100,false),100),actual);
    CHECK(b.Update(Sample(actual,2,101,true,1),101).active);
    Off(b.Update(Sample(actual,3,100,true,1),102),actual); // sample rollback
    Off(b.Update(Sample(actual,4,103,false),103),actual);
    Off(b.Update(Sample(actual,5,104,true,2),104),actual);
}
static void InvalidAndOff(){
    Preview off(false,scope,actual,1.5);
    Off(off.Update(Sample(actual,1,100,false),100),actual);
    Off(off.Update(Sample(actual,2,101,true,1),101),actual);
    for(double z:{1.0,1.299,1.801,-1.0,std::numeric_limits<double>::infinity(),
                   std::numeric_limits<double>::quiet_NaN()}){
        Preview invalid(true,scope,actual,z);
        Off(invalid.Update(Sample(actual,1,100,false),100),actual);
        Off(invalid.Update(Sample(actual,2,101,true,1),101),actual);
    }
    for(double x:{-0.1,0.49,1080.0,std::numeric_limits<double>::infinity()}){
        Geometry g=actual;g.left.x=x;
        Preview invalid(true,scope,g,1.5);
        Off(invalid.Update(Sample(g,1,100,false),100),g);
        Off(invalid.Update(Sample(g,2,101,true,1),101),g);
    }
    Geometry bad=actual;bad.eyeWidth=UINT32_MAX;
    Preview invalid(true,scope,bad,1.5);
    CHECK(!invalid.Poll(100).geometryKnown);
    Preview nearWrap(true,scope,actual,1.5);
    Off(nearWrap.Update(Sample(actual,UINT64_MAX-1,UINT64_MAX-2,false),UINT64_MAX-2),actual);
    CHECK(nearWrap.Update(Sample(actual,UINT64_MAX,UINT64_MAX-1,true,UINT64_MAX),UINT64_MAX-1).active);
    CHECK(nearWrap.Poll(UINT64_MAX).active);
    Off(nearWrap.Update(Sample(actual,0,UINT64_MAX,false),UINT64_MAX),actual);
}
int main(){
    GeometryOracle();TicketAndTimeout();Faults();InvalidAndOff();
    std::cout<<"R4 focus zoom preview PASS\n";
}
