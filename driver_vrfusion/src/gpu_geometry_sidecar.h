#pragma once

// A5 optional read-only geometry sidecar. VGS2 is byte-for-byte unchanged.
// Metadata is published under the SAME keyed texture ownership as the base
// slot, then the base seq is released. Reader must own that exact key and
// compare all fields with its current generation/slot receipt. No pixel,
// input, physical lens calibration or network data is present.
#include "gpu_stream_protocol.h"
#include "eye_shift_regions.h"
#include "virtual_projection.h"

namespace vrfusion_gpu_stream::geometry {
constexpr uint32_t kGeometryMagic=0x314d4756; // VGM1
constexpr uint32_t kGeometryVersion=1;
struct alignas(8) Frame {
    LONG64 seq,epoch,frameQpc;
    int32_t shift,leftX2,leftY2,rightX2,rightY2;
    uint32_t scene;
};
struct alignas(8) Table {
    uint32_t magic,version,bytes,slotCount;
    uint32_t width,height,format,producerPid;
    uint64_t generation;
    Frame slots[kSlots];
};
static_assert(sizeof(Frame)==48&&offsetof(Table,slots)==40&&sizeof(Table)==232);
inline void Name(wchar_t (&name)[128],uint32_t pid,uint64_t generation) noexcept {
    swprintf_s(name,L"Local\\VRFusionGpuGeometry_%u_%016llx",pid,static_cast<unsigned long long>(generation));
}
inline bool HeaderMatches(const Table& t,uint32_t pid,uint64_t generation) noexcept {
    return pid!=0&&generation!=0&&t.magic==kGeometryMagic&&t.version==kGeometryVersion&&
        t.bytes==sizeof(Table)&&t.slotCount==kSlots&&t.width==kWidth&&t.height==kHeight&&
        t.format==kFormat&&t.producerPid==pid&&t.generation==generation;
}
inline void Initialize(Table& t,uint32_t pid,uint64_t generation) noexcept {
    t={};t.magic=kGeometryMagic;t.version=kGeometryVersion;t.bytes=sizeof(Table);
    t.slotCount=kSlots;t.width=kWidth;t.height=kHeight;t.format=kFormat;t.producerPid=pid;t.generation=generation;
}
inline Frame MakeFrame(LONG64 seq,LONG64 epoch,LONG64 qpc,int appliedShift) noexcept {
    constexpr auto center=vrfusion::VirtualProjectionCenter2(vrfusion::kRawProjection,kWidth/2,kHeight);
    static_assert(center.x2!=0&&center.y2!=0);
    if(seq<=0||epoch<=0||qpc<=0||(epoch&1)!=0||
       appliedShift!=vrfusion::ClampViewportShift(appliedShift))return {seq,epoch,qpc,0,0,0,0,0,0};
    return {seq,epoch,qpc,appliedShift,center.x2,center.y2,center.x2,center.y2,1};
}
inline bool MatchFrame(const Frame& f,LONG64 seq,LONG64 epoch,LONG64 qpc) noexcept {
    constexpr auto c=vrfusion::VirtualProjectionCenter2(vrfusion::kRawProjection,kWidth/2,kHeight);
    return seq>0&&epoch>0&&(epoch&1)==0&&qpc>0&&f.seq==seq&&f.epoch==epoch&&f.frameQpc==qpc&&
        f.scene==1&&f.shift==vrfusion::ClampViewportShift(f.shift)&&
        f.leftX2==c.x2&&f.leftY2==c.y2&&f.rightX2==c.x2&&f.rightY2==c.y2;
}
// The caller's exact keyed acquisition and current base generation authorize
// this copy, not the sidecar itself. FILE_MAP_READ never uses interlocked
// compare/exchange (which requires a writable page).
class Reader {
    HANDLE mapping_=nullptr;
    const Table* table_=nullptr;
public:
    Reader()=default;
    Reader(const Reader&)=delete;
    Reader& operator=(const Reader&)=delete;
    ~Reader(){Close();}
    void Close()noexcept{if(table_){UnmapViewOfFile(table_);table_=nullptr;}if(mapping_){CloseHandle(mapping_);mapping_=nullptr;}}
    bool Open(uint32_t pid,uint64_t generation)noexcept{
        Close();if(!pid||!generation)return false;
        wchar_t name[128];Name(name,pid,generation);
        mapping_=OpenFileMappingW(FILE_MAP_READ,FALSE,name);if(!mapping_)return false;
        table_=static_cast<const Table*>(MapViewOfFile(mapping_,FILE_MAP_READ,0,0,sizeof(Table)));
        if(!table_||!HeaderMatches(*table_,pid,generation)){Close();return false;}
        return true;
    }
    bool ReadHeld(uint32_t pid,uint64_t generation,uint32_t index,LONG64 seq,LONG64 epoch,LONG64 qpc,bool ownsHeld,Frame& out)const noexcept{
        out={};
        if(!ownsHeld||index>=kSlots||!table_||!HeaderMatches(*table_,pid,generation))return false;
        MemoryBarrier();
        const Frame f=table_->slots[index];
        MemoryBarrier();
        if(!MatchFrame(f,seq,epoch,qpc)||!HeaderMatches(*table_,pid,generation))return false;
        out=f;return true;
    }
};
} // namespace vrfusion_gpu_stream::geometry
