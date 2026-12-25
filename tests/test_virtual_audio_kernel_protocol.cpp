#include "../tools/pc_audio/virtual_audio_kernel_protocol.h"
#include <cassert>
#include <array>
#include <cstdio>

using namespace vraudio_virtual;

int main(){
    static_assert(kIoctlQuery==0x00226000u && kIoctlWriteMic==0x0022A004u && kIoctlFlushMic==0x0022A008u);
    std::array<std::uint8_t,kMaxPacketBytes> bytes{};
    std::array<std::int16_t,kMaxFrames> pcm{},read{};
    pcm.front()=-32768;pcm[1]=32767;pcm.back()=-1;
    const auto size=EncodeMicBlock(bytes.data(),bytes.size(),0,pcm.data(),kMaxFrames);
    assert(size==kMaxPacketBytes);
    MicBlock block;
    assert(ParseMicBlock(bytes.data(),size,block)&&block.sequence==0&&block.frames==kMaxFrames);
    assert(!ParseMicBlock(bytes.data(),size-1,block));
    assert(!ParseMicBlock(bytes.data(),size+1,block));
    bytes[14]=2;assert(!ParseMicBlock(bytes.data(),size,block));bytes[14]=1;
    bytes[15]=1;assert(!ParseMicBlock(bytes.data(),size,block));bytes[15]=0;
    bytes[4]=2;assert(!ParseMicBlock(bytes.data(),size,block));bytes[4]=1;
    assert(ParseMicBlock(bytes.data(),size,block));
    MicRing ring;
    assert(ring.Push(block));
    assert(!ring.Push(block)); // replay/out-of-order sequence
    assert(ring.Read(read.data(),kMaxFrames)==kMaxFrames&&read==pcm);
    read.fill(-123);assert(ring.Read(read.data(),kMaxFrames)==0);
    for(auto sample:read)assert(sample==0);
    assert(ring.UnderrunFrames()==kMaxFrames);
    for(std::uint32_t seq=1;seq<=6;++seq){
        pcm.fill(static_cast<std::int16_t>(seq));
        assert(EncodeMicBlock(bytes.data(),bytes.size(),seq,pcm.data(),kMaxFrames)==size);
        assert(ParseMicBlock(bytes.data(),size,block)&&ring.Push(block));
    }
    assert(ring.Used()==kRingFrames&&ring.DroppedFrames()==2u*kMaxFrames);
    for(std::int16_t expected=3;expected<=6;++expected) {
        assert(ring.Read(read.data(),kMaxFrames)==kMaxFrames);
        for(auto sample:read)assert(sample==expected);
    }
    ring.Reset();assert(ring.Used()==0&&ring.DroppedFrames()==0&&ring.UnderrunFrames()==0);
    pcm.fill(-777);assert(EncodeMicBlock(bytes.data(),bytes.size(),0,pcm.data(),5)==kPacketHeaderBytes+10);
    assert(ParseMicBlock(bytes.data(),kPacketHeaderBytes+10,block)&&ring.Push(block));
    assert(ring.Read(read.data(),8)==5);
    for(std::size_t i=0;i<8;++i)assert(read[i]==(i<5?-777:0));
    assert(!EncodeMicBlock(bytes.data(),bytes.size(),0,pcm.data(),0));
    std::puts("future virtual mic ABI: exact bounded blocks, signed PCM, replay rejection, overflow/underrun and reset pass");
}
