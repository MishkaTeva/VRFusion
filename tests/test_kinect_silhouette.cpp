#include "../driver_vrfusion/src/kinect_silhouette.h"
#include <algorithm>
#include <array>
#include <cassert>
#include <cstdio>
#include <vector>

namespace {
using namespace vrfusion;
constexpr SilhouetteReceipt receipt{11,47};
constexpr SilhouetteSelection choice{receipt,2,true};
constexpr std::size_t rowBytes=640;
struct SyntheticFrame {
    std::size_t pitch;
    std::vector<std::uint8_t> bytes;
    explicit SyntheticFrame(std::size_t p=rowBytes):pitch(p),bytes(p*(240-1)+rowBytes,0) {}
    void Set(std::size_t x,std::size_t y,unsigned depth,unsigned label) {
        assert(x<320&&y<240&&depth<=8191&&label<=7);
        const auto raw=(depth<<3)|label;
        bytes[y*pitch+x*2]=static_cast<std::uint8_t>(raw&255u);
        bytes[y*pitch+x*2+1]=static_cast<std::uint8_t>(raw>>8);
    }
    SilhouetteFrame View() const {return {bytes.data(),320,240,pitch,bytes.size(),SilhouetteFormat::KinectDepthPlayerIndexLe16,receipt,1000};}
};
bool Bit(const CalibrationSilhouette& s,std::size_t x,std::size_t y) {
    const auto index=y*40+x;
    return (s.mask[index/8]&(1u<<(index%8)))!=0;
}
void LayoutAndBinding() {
    SyntheticFrame f(653);f.Set(0,0,1000,2);f.Set(319,239,1000,2);
    auto frame=f.View();auto valid=BuildCalibrationSilhouette(frame,choice,receipt,1099);
    assert(valid&&valid->occupiedTiles==2&&valid->mask[0]==1&&valid->mask[149]==128);
    assert(valid->touchedEdges==(CalibrationSilhouette::Left|CalibrationSilhouette::Right|CalibrationSilhouette::Top|CalibrationSilhouette::Bottom));
    assert(!BuildCalibrationSilhouette(frame,choice,receipt,1100)); // exclusive 100ms
    assert(!BuildCalibrationSilhouette(frame,choice,receipt,999)); // future sample
    auto bad=frame;bad.capturedAtMs=0;assert(!BuildCalibrationSilhouette(bad,choice,receipt,0));
    for(const auto current:{SilhouetteReceipt{},SilhouetteReceipt{0,47},SilhouetteReceipt{11,0},SilhouetteReceipt{12,47},SilhouetteReceipt{11,48}})
        assert(!BuildCalibrationSilhouette(frame,choice,current,1000));
    for(const auto other:{SilhouetteSelection{receipt,0,true},SilhouetteSelection{receipt,7,true},
                         SilhouetteSelection{receipt,8,true},SilhouetteSelection{receipt,2,false},
                         SilhouetteSelection{{11,48},2,true},SilhouetteSelection{{12,47},2,true}})
        assert(!BuildCalibrationSilhouette(frame,other,receipt,1000));
    bad=frame;bad.receipt={12,47};assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.receipt={11,48};assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.bytes=nullptr;assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.width=640;assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.height=480;assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.format=SilhouetteFormat::Unknown;assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;--bad.sizeBytes;assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.pitchBytes=639;assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.pitchBytes=(std::numeric_limits<std::size_t>::max)();assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.sizeBytes=(std::numeric_limits<std::size_t>::max)();assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    bad=frame;bad.pitchBytes=100000;assert(!BuildCalibrationSilhouette(bad,choice,receipt,1000));
    // Final-row padding intentionally absent. Nonzero padding must never read as pixels.
    for(std::size_t y=0;y<239;++y)std::fill(f.bytes.begin()+static_cast<std::ptrdiff_t>(y*f.pitch+rowBytes),
        f.bytes.begin()+static_cast<std::ptrdiff_t>((y+1)*f.pitch),std::uint8_t{255});
    const auto padded=BuildCalibrationSilhouette(f.View(),choice,receipt,1000);
    assert(padded&&padded->mask==valid->mask&&padded->validSelectedPixels==2);
}
void TileSemantics() {
    SyntheticFrame f;f.Set(7,7,450,2);f.Set(8,7,3800,2);f.Set(7,8,1000,2);
    f.Set(319,223,1000,2);f.Set(318,223,1000,6); // mixed tile suppressed, edge remains observed
    f.Set(16,0,0,2);f.Set(17,0,449,2);f.Set(18,0,3801,2);f.Set(19,0,4095,2);f.Set(20,0,8191,2);
    f.Set(32,32,1000,1); // foreign only
    f.Set(40,40,1000,2);f.Set(41,40,0,7); // reserved label suppresses even absent depth
    f.Set(56,56,1000,0); // unlabeled background, never selected
    auto s=BuildCalibrationSilhouette(f.View(),choice,receipt,1000);
    assert(s&&s->occupiedTiles==3&&s->validSelectedPixels==5&&s->mixedTilesSuppressed==2);
    assert(s->mask[0]==3&&s->mask[5]==1&&Bit(*s,0,0)&&Bit(*s,1,0)&&Bit(*s,0,1));
    assert(!Bit(*s,39,27)&&!Bit(*s,2,0)&&!Bit(*s,4,4)&&!Bit(*s,5,5)&&!Bit(*s,7,7));
    assert(s->touchedEdges==CalibrationSilhouette::Right); // invalid top-edge samples ignored
    SyntheticFrame onlyMixed;onlyMixed.Set(0,0,1000,2);onlyMixed.Set(1,1,1000,3);
    assert(!BuildCalibrationSilhouette(onlyMixed.View(),choice,receipt,1000));
    SyntheticFrame noBody;noBody.Set(1,1,1000,3);noBody.Set(2,2,0,2);
    assert(!BuildCalibrationSilhouette(noBody.View(),choice,receipt,1000));
    for(unsigned player=1;player<=6;++player){SyntheticFrame one;one.Set(1,1,1000,player);
        auto only=BuildCalibrationSilhouette(one.View(),{receipt,player,true},receipt,1000);
        assert(only&&only->occupiedTiles==1&&only->mask[0]==1);}
}
void FullBitplaneAndOracle() {
    SyntheticFrame full;
    for(std::size_t y=0;y<240;y+=8)for(std::size_t x=0;x<320;x+=8)full.Set(x,y,1000,2);
    auto all=BuildCalibrationSilhouette(full.View(),choice,receipt,1000);
    assert(all&&all->occupiedTiles==1200&&all->validSelectedPixels==1200);
    for(auto byte:all->mask)assert(byte==255);
    // Independent pixel-order oracle on sparse deterministic pseudo-random data.
    // It does not derive expected bits from the implementation's tile traversal.
    SyntheticFrame random(672);std::array<bool,1200> selected{},foreign{};
    std::uint32_t rng=0x9e3779b9u;std::size_t count=0;std::uint8_t edges=0;
    auto next=[&](){rng^=rng<<13;rng^=rng>>17;rng^=rng<<5;return rng;};
    for(std::size_t y=0;y<240;++y)for(std::size_t x=0;x<320;++x){
        const auto r=next();const auto tile=(y/8)*40+x/8;
        const unsigned label=(r%23u)==0?2u:((r%71u)==0?((r%4u)+3u):0u);
        const unsigned depth=(r%13u)==0?0u:((r%17u)==0?8191u:1200u);
        random.Set(x,y,depth,label);
        if(label==2&&depth==1200){selected[tile]=true;++count;
            if(x==0)edges|=CalibrationSilhouette::Left;
            if(x==319)edges|=CalibrationSilhouette::Right;
            if(y==0)edges|=CalibrationSilhouette::Top;
            if(y==239)edges|=CalibrationSilhouette::Bottom;
        }else if(label!=0&&label!=2)foreign[tile]=true;
    }
    auto sample=BuildCalibrationSilhouette(random.View(),choice,receipt,1000);
    std::array<std::uint8_t,150> expected{};std::size_t occupied=0,mixed=0;
    for(std::size_t i=0;i<1200;++i){if(selected[i]&&foreign[i])++mixed;
        if(selected[i]&&!foreign[i]){expected[i/8]|=static_cast<std::uint8_t>(1u<<(i%8));++occupied;}}
    assert(sample&&sample->mask==expected&&sample->occupiedTiles==occupied&&sample->mixedTilesSuppressed==mixed);
    assert(sample->touchedEdges==edges&&sample->validSelectedPixels==count);
}
}
int main(){LayoutAndBinding();TileSemantics();FullBitplaneAndOracle();std::puts("KINECT_SILHOUETTE_SYNTHETIC_PASS");}
