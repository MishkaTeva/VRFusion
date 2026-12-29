#pragma once
#include "floor_geometry.h" // Existing conservative DepthInRadarRange predicate.
#include <array>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <optional>

namespace vrfusion {
// F7 synthetic selected-player mask only. No capture, tracking-ID association,
// persistent identity, transport, world geometry, or calibration write.
inline constexpr std::size_t kSilhouetteSourceWidth=320,kSilhouetteSourceHeight=240;
inline constexpr std::size_t kSilhouetteTile=8,kSilhouetteWidth=40,kSilhouetteHeight=30;
inline constexpr std::size_t kSilhouetteBits=kSilhouetteWidth*kSilhouetteHeight;
inline constexpr std::size_t kSilhouetteBytes=kSilhouetteBits/8;
inline constexpr std::uint64_t kSilhouetteMaxAgeMs=100;
static_assert(kSilhouetteSourceWidth==kSilhouetteWidth*kSilhouetteTile &&
              kSilhouetteSourceHeight==kSilhouetteHeight*kSilhouetteTile && kSilhouetteBytes==150);

struct SilhouetteReceipt {
    std::uint64_t generation=0,sequence=0;
    bool Valid() const {return generation!=0&&sequence!=0;}
    bool operator==(const SilhouetteReceipt& other) const {
        return generation==other.generation&&sequence==other.sequence;
    }
};
// Future caller MUST establish unique selected player-index binding to this
// exact frame/selector lifetime independently. A Kinect player index alone
// is not a tracking ID, durable identity or permission to choose a body.
struct SilhouetteSelection {
    SilhouetteReceipt receipt{};
    unsigned player=0;
    bool uniqueBinding=false;
};
enum class SilhouetteFormat { Unknown,KinectDepthPlayerIndexLe16 };
struct SilhouetteFrame {
    const std::uint8_t* bytes=nullptr; // caller owns a buffer of at least sizeBytes
    std::size_t width=0,height=0,pitchBytes=0,sizeBytes=0;
    SilhouetteFormat format=SilhouetteFormat::Unknown; // must be known by caller
    SilhouetteReceipt receipt{};
    std::uint64_t capturedAtMs=0;
};
struct CalibrationSilhouette {
    // Row-major 40x30: tile index=y*40+x; bit 0 is lowest x of each byte.
    std::array<std::uint8_t,kSilhouetteBytes> mask{};
    // Exact valid selected source pixel touches frame edge, not proof of
    // physical clipping. Independent of whether its coarse tile is suppressed.
    enum Edge : std::uint8_t { Left=1,Right=2,Top=4,Bottom=8 };
    std::uint8_t touchedEdges=0;
    std::size_t validSelectedPixels=0,mixedTilesSuppressed=0,occupiedTiles=0;
};

inline bool SilhouetteFrameLayout(const SilhouetteFrame& frame) {
    constexpr std::size_t rowBytes=kSilhouetteSourceWidth*2;
    constexpr std::size_t lastRow=kSilhouetteSourceHeight-1;
    // Require only the final visible byte, not final-row padding. Bound all
    // offset arithmetic to ptrdiff_t-representable object size as well.
    constexpr auto maxObject=static_cast<std::size_t>((std::numeric_limits<std::ptrdiff_t>::max)());
    if(!frame.bytes||frame.width!=kSilhouetteSourceWidth||frame.height!=kSilhouetteSourceHeight||
       frame.format!=SilhouetteFormat::KinectDepthPlayerIndexLe16||
       frame.pitchBytes<rowBytes||frame.sizeBytes>maxObject||
       frame.pitchBytes>(maxObject-rowBytes)/lastRow)return false;
    return frame.sizeBytes>=lastRow*frame.pitchBytes+rowBytes;
}

inline std::optional<CalibrationSilhouette> BuildCalibrationSilhouette(
        const SilhouetteFrame& frame,const SilhouetteSelection& selection,
        const SilhouetteReceipt& current,std::uint64_t nowMs) {
    if(!current.Valid()||!(frame.receipt==current)||!(selection.receipt==current)||
       !selection.uniqueBinding||selection.player<1||selection.player>6||
       frame.capturedAtMs==0||nowMs<frame.capturedAtMs||
       nowMs-frame.capturedAtMs>=kSilhouetteMaxAgeMs||!SilhouetteFrameLayout(frame))return std::nullopt;
    CalibrationSilhouette result;
    for(std::size_t ty=0;ty<kSilhouetteHeight;++ty)for(std::size_t tx=0;tx<kSilhouetteWidth;++tx) {
        bool selected=false,foreign=false;
        for(std::size_t dy=0;dy<kSilhouetteTile;++dy) {
            const std::size_t y=ty*kSilhouetteTile+dy;
            const auto* row=frame.bytes+y*frame.pitchBytes;
            for(std::size_t dx=0;dx<kSilhouetteTile;++dx) {
                const std::size_t x=tx*kSilhouetteTile+dx;
                const auto* px=row+x*2;
                // Kinect depth-and-player-index: low three bits player,
                // remaining bits millimetres. Explicit LE, even for host tests.
                const unsigned raw=unsigned(px[0])|(unsigned(px[1])<<8);
                const unsigned label=raw&7u;
                if(label!=selection.player) {
                    // Any nonzero other/reserved label suppresses a mixed tile,
                    // even if its depth is absent. Never infer identity from depth.
                    foreign|=label!=0;continue;
                }
                // Reuse existing conservative 450..3800 inclusive evidence range;
                // this is not physical accuracy or an SDK operating-range claim.
                if(!DepthInRadarRange(static_cast<int>(raw>>3)))continue;
                selected=true;++result.validSelectedPixels;
                if(x==0)result.touchedEdges|=CalibrationSilhouette::Left;
                if(x+1==kSilhouetteSourceWidth)result.touchedEdges|=CalibrationSilhouette::Right;
                if(y==0)result.touchedEdges|=CalibrationSilhouette::Top;
                if(y+1==kSilhouetteSourceHeight)result.touchedEdges|=CalibrationSilhouette::Bottom;
            }
        }
        if(!selected)continue;
        if(foreign){++result.mixedTilesSuppressed;continue;}
        const std::size_t index=ty*kSilhouetteWidth+tx;
        result.mask[index/8]|=static_cast<std::uint8_t>(1u<<(index%8));
        ++result.occupiedTiles;
    }
    // Empty/unusable observations are unknown, not affirmative empty geometry.
    if(!result.occupiedTiles)return std::nullopt;
    return result;
}
} // namespace vrfusion
