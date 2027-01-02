#pragma once

// Pure, GPU-independent HDR10+ AppVersion 1 metadata construction for the
// SDR-derived 203-nit PQ pipeline. No fabricated tone mapping, display peak,
// spatial peak grid, or FractionBrightPixels measurement. See SMPTE
// ST 2094-40:2020 sections 8.3-8.6, 9.4 and 10.4.
#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>
#include <stdexcept>
#include <vector>
#include "stream_policy.h"

namespace vrfusion_native::hdr10plus {
inline constexpr std::uint32_t kNominalNits = 203;
// 100000 units = 10000 nits; one integer unit is 0.1 nit.
inline constexpr std::uint32_t kPeakUnits = kNominalNits * 10;
inline constexpr std::uint32_t kAverageScale = 64;
inline constexpr std::uint32_t kMaxGroupPixels = 64 * 64;
inline constexpr std::array<std::uint8_t, 9> kLabels{1, 5, 10, 25, 50, 75, 90, 95, 99};
inline constexpr std::array<std::uint8_t, 6> kT35Header{0xb5, 0x00, 0x3c, 0x00, 0x01, 0x04};
inline constexpr std::size_t kPayloadBytes = 49;
using Histogram = std::array<std::uint32_t, kPeakUnits + 1>;
using Payload = std::array<std::uint8_t, kPayloadBytes>;

// Intended readback ABI for one 64x64 GPU tile, at most 4096 pixels.
// A shader may accumulate maximum channel values and maxRGB histogram in
// rounded 0.1-nit units; the fixed-point Q6 sum keeps the mean accurate to
// better than one hundredth of a metadata unit. Per-tile sum fits uint32.
// Aggregate sums across all tiles must use uint64 (the full frame can overflow
// uint32 even without Q6). This is statistics readback, not pixel readback.
struct GroupSummary {
    std::uint32_t maxR, maxG, maxB;
    std::uint32_t sumMaxQ6;
    std::uint32_t pixelCount;
};
static_assert(sizeof(GroupSummary) == 20);
static_assert(std::uint64_t(kMaxGroupPixels) * kPeakUnits * kAverageScale < 0xffffffffu);

struct Statistics {
    std::array<std::uint32_t, 3> maxScl{};
    std::uint32_t averageMaxRgb = 0;
    // Positions 1 (label 5) and 2 (label 10) are reserved v1 constants, not
    // statistics. Position 8 (label 99) is the true 99.98th percentile.
    std::array<std::uint32_t, 9> distribution{};
};

inline std::uint32_t RoundRatioEven(std::uint64_t n, std::uint64_t d) {
    if (!d) throw std::invalid_argument("HDR10+ zero denominator");
    const auto q = n / d, r = n % d;
    const auto rounded = q + ((r > d - r) || ((r == d - r) && (q & 1u)) ? 1u : 0u);
    if (rounded > 0xffffffffu) throw std::invalid_argument("HDR10+ rounded value overflow");
    return static_cast<std::uint32_t>(rounded);
}

inline void Validate(const Statistics& s) {
    const auto peak = (std::max)({s.maxScl[0], s.maxScl[1], s.maxScl[2]});
    if (peak > kPeakUnits || s.averageMaxRgb > peak || s.distribution[1] != 0 || s.distribution[2] != 255)
        throw std::invalid_argument("HDR10+ invalid luminance/reserved slots");
    std::uint32_t previous = 0;
    for (std::size_t i = 0; i < s.distribution.size(); ++i) {
        if (i == 1 || i == 2) continue;
        if (s.distribution[i] > peak || s.distribution[i] < previous)
            throw std::invalid_argument("HDR10+ inconsistent measured distribution");
        previous = s.distribution[i];
    }
}

// Reduce a completed GPU histogram and sufficient statistics for exactly one
// picture. Reject incomplete/inconsistent readback rather than manufacturing
// metadata. In a real consumer, the caller must additionally bind the
// reduction to the same ring slot epoch/seq as the encoded picture.
inline Statistics ReduceHistogram(const Histogram& histogram,
                                  const std::array<std::uint32_t, 3>& maxScl,
                                  std::uint64_t sumQ6, std::uint64_t pixels,
                                  std::uint32_t expectedPixels) {
    if (!pixels || pixels != expectedPixels ||
        (std::max)({maxScl[0], maxScl[1], maxScl[2]}) > kPeakUnits ||
        sumQ6 > pixels * kPeakUnits * kAverageScale)
        throw std::invalid_argument("HDR10+ invalid reduction totals");
    Statistics s;
    s.maxScl = maxScl;
    std::uint64_t histogramPixels = 0, histogramSum = 0;
    std::uint32_t histogramPeak = 0;
    for (std::size_t i = 0; i < histogram.size(); ++i) {
        histogramPixels += histogram[i];
        histogramSum += std::uint64_t(histogram[i]) * i;
        if (histogram[i]) histogramPeak = static_cast<std::uint32_t>(i);
    }
    if (histogramPixels != expectedPixels || histogramPeak != (std::max)({s.maxScl[0], s.maxScl[1], s.maxScl[2]}))
        throw std::invalid_argument("HDR10+ incomplete/mismatched GPU stats");
    // The histogram stores 0.1-nit rounded bins; the Q6 sum is finer. Their
    // difference cannot exceed half-bin rounding + one Q6 unit per pixel.
    const auto binSumQ6 = histogramSum * kAverageScale;
    const auto difference = sumQ6 > binSumQ6 ? sumQ6 - binSumQ6 : binSumQ6 - sumQ6;
    if (difference > pixels * (kAverageScale / 2 + 1))
        throw std::invalid_argument("HDR10+ inconsistent histogram and average");
    s.averageMaxRgb = RoundRatioEven(sumQ6, pixels * kAverageScale);
    // AppVersion 1 section 8.5.4: J=[1,5,10,25,50,75,90,95,99], but
    // V1=0 and V2=0.00255 are reserved and J8=99 means 99.98% rank.
    constexpr std::array<std::uint32_t, 9> numerators{1, 0, 0, 25, 50, 75, 90, 95, 4999};
    constexpr std::array<std::uint32_t, 9> denominators{100, 1, 1, 100, 100, 100, 100, 100, 5000};
    s.distribution[1] = 0;
    s.distribution[2] = 255;
    std::uint64_t cumulative = 0;
    std::size_t bin = 0;
    for (std::size_t j = 0; j < s.distribution.size(); ++j) {
        if (j == 1 || j == 2) continue;
        const auto rank = (pixels * numerators[j] + denominators[j] - 1) / denominators[j];
        while (bin < histogram.size() && cumulative < rank) cumulative += histogram[bin++];
        if (cumulative < rank || !bin) throw std::invalid_argument("HDR10+ missing histogram rank");
        s.distribution[j] = static_cast<std::uint32_t>(bin - 1);
    }
    Validate(s);
    return s;
}

// A real sampled grid can use a single histogram/max/sum/count, provided the
// caller supplies the exact expected sample count. This is an estimate of
// whole-picture statistics, not a claim of exhaustive mastering analysis.
inline Statistics ReduceSampled(const Histogram& histogram,
                                const std::array<std::uint32_t,3>& maxScl,
                                std::uint64_t sumMaxQ6, std::uint32_t sampleCount,
                                std::uint32_t expectedSamples) {
    return ReduceHistogram(histogram, maxScl, sumMaxQ6, sampleCount, expectedSamples);
}

// Full-frame path can aggregate bounded tile summaries to avoid 32-bit sum
// overflow. Kept separate so a sampled path cannot pretend it measured all
// source pixels by passing fabricated tile counts.
inline Statistics Reduce(const Histogram& histogram, const GroupSummary* groups,
                         std::size_t groupCount, std::uint32_t expectedPixels) {
    if (!groups || !groupCount || !expectedPixels) throw std::invalid_argument("HDR10+ empty reduction");
    std::array<std::uint32_t,3> maxScl{};
    std::uint64_t pixels = 0, sumQ6 = 0;
    for (std::size_t i = 0; i < groupCount; ++i) {
        const auto& g = groups[i];
        const auto peak = (std::max)({g.maxR, g.maxG, g.maxB});
        if (!g.pixelCount || g.pixelCount > kMaxGroupPixels || peak > kPeakUnits ||
            g.sumMaxQ6 > std::uint64_t(g.pixelCount) * kPeakUnits * kAverageScale)
            throw std::invalid_argument("HDR10+ invalid GPU tile summary");
        pixels += g.pixelCount;
        sumQ6 += g.sumMaxQ6;
        maxScl[0] = (std::max)(maxScl[0], g.maxR);
        maxScl[1] = (std::max)(maxScl[1], g.maxG);
        maxScl[2] = (std::max)(maxScl[2], g.maxB);
    }
    return ReduceHistogram(histogram, maxScl, sumQ6, pixels, expectedPixels);
}

// Byte-aligned ITU-T T.35 registered payload for NV_ENC_SEI_PAYLOAD type 4.
// NVENC inserts the outer HEVC SEI; do not include Annex B start codes, SEI
// type/length, or RBSP emulation-prevention bytes in the API payload.
inline Payload SerializeT35(const Statistics& s) {
    Validate(s);
    Payload out{};
    std::copy(kT35Header.begin(), kT35Header.end(), out.begin());
    std::size_t bit = kT35Header.size() * 8;
    const auto put = [&](std::uint32_t value, unsigned count) {
        if (count > 32 || (count < 32 && value >= (std::uint32_t(1) << count)) || bit + count > out.size() * 8)
            throw std::invalid_argument("HDR10+ field overflow");
        for (unsigned i = count; i; --i, ++bit)
            out[bit / 8] |= static_cast<std::uint8_t>(((value >> (i - 1)) & 1u) << (7 - bit % 8));
    };
    put(1, 8);  // application_version 1
    put(1, 2);  // one processing window, full frame
    put(0, 27); // no targeted-display tone curve; no invented display peak
    put(0, 1);  // no targeted actual-peak grid (v1 constraint)
    for (auto v : s.maxScl) put(v, 17);
    put(s.averageMaxRgb, 17);
    put(static_cast<std::uint32_t>(kLabels.size()), 4);
    for (std::size_t i = 0; i < kLabels.size(); ++i) {
        put(kLabels[i], 7);
        put(s.distribution[i], 17);
    }
    put(0, 10); // FractionBrightPixels not calculated: section 8.6 allows 0.
    put(0, 1);  // no mastering actual-peak grid (v1 constraint)
    put(0, 1);  // no invented Bezier tone-mapping function
    put(0, 1);  // no color saturation weight (v1 constraint)
    if (bit != 387) throw std::logic_error("HDR10+ payload bit count changed");
    return out; // remaining five pad bits are zero
}

// Optional CPU fixture/post-encode fallback: an isolated prefix SEI NAL.
// Production NVENC should prefer per-picture type-4 payload injection and
// validate the encoded AU carries exactly its own matching T.35 bytes.
inline std::vector<std::uint8_t> PrefixSei(const Payload& payload) {
    std::vector<std::uint8_t> nal{0, 0, 0, 1, 0x4e, 0x01};
    unsigned zeros = 0;
    const auto append = [&](std::uint8_t v) {
        if (zeros >= 2 && v <= 3) { nal.push_back(3); zeros = 0; }
        nal.push_back(v);
        zeros = v == 0 ? zeros + 1 : 0;
    };
    append(4); // payload_type user_data_registered_itu_t_t35
    append(static_cast<std::uint8_t>(payload.size()));
    for (auto v : payload) append(v);
    append(0x80); // rbsp_trailing_bits
    return nal;
}
namespace detail {
// Borrow a single bounded SEI EBSP. Decode only the bytes the parser needs;
// copying this cursor for trailing-bit lookahead does not own/copy payload.
// The producer AU size is already bounded by the native consumer.
class SeiReader {
    const std::uint8_t* data_;
    std::size_t pos_,end_;
    unsigned zeros_=0;
public:
    enum class Result { Byte, End, Invalid };
    SeiReader(const std::uint8_t* data,std::size_t start,std::size_t end) noexcept
        :data_(data),pos_(start),end_(end){}
    std::size_t RemainingEbsp()const noexcept{return end_-pos_;}
    Result Read(std::uint8_t& value) noexcept {
        if(pos_==end_)return Result::End;
        value=data_[pos_++];
        if(zeros_>=2){
            if(value<=2)return Result::Invalid;
            if(value==3){
                // In the old full-RBSP decoder this escape resets the zero
                // counter, and only the following decoded byte is retained.
                if(pos_==end_||data_[pos_]>3)return Result::Invalid;
                zeros_=0;value=data_[pos_++];
            }
        }
        zeros_=value==0?zeros_+1:0;
        return Result::Byte;
    }
    bool Number(std::uint8_t first,std::size_t& out) noexcept {
        out=first;
        while(first==255){
            if(Read(first)!=Result::Byte||out>(std::numeric_limits<std::size_t>::max)()-first)return false;
            out+=first;
        }
        return true;
    }
    bool Skip(std::size_t count) noexcept {
        if(count>RemainingEbsp())return false; // decoded bytes cannot outnumber EBSP bytes
        while(count){
            const auto limit=(std::min)(count,RemainingEbsp());
            // Unrelated large SEI may be mostly nonzero. A nonzero run from
            // a clean escape state is valid byte-for-byte, so skip in bulk.
            // A zero or pending escape always returns to the exact decoder.
            if(zeros_==0&&limit>=16&&data_[pos_]&&data_[pos_+1]&&data_[pos_+2]){
                const auto* begin=data_+pos_;
                const auto* zero=static_cast<const std::uint8_t*>(std::memchr(begin+3,0,limit-3));
                const auto run=zero?static_cast<std::size_t>(zero-begin):limit;
                pos_+=run;count-=run;continue;
            }
            std::uint8_t ignored=0;
            if(Read(ignored)!=Result::Byte)return false;
            --count;
        }
        return true;
    }
};

inline bool VerifySei(const std::uint8_t* data,std::size_t start,std::size_t end,
                      unsigned nalType,bool picture,const Payload& expected,unsigned& matches) noexcept {
    using Result=SeiReader::Result;
    SeiReader reader(data,start,end);
    for(;;){
        std::uint8_t first=0;
        if(reader.Read(first)!=Result::Byte)return false; // trailing bits required
        if(first==0x80){
            // 0x80 is trailing bits only when every remaining decoded byte
            // is zero. Otherwise it can be an unrelated SEI payload type.
            auto tail=reader;
            std::uint8_t v=0;
            for(;;){
                const auto r=tail.Read(v);
                if(r==Result::End)return true;
                if(r==Result::Invalid)return false;
                if(v!=0)break;
            }
        }
        std::size_t payloadType=0,length=0;
        if(!reader.Number(first,payloadType)||reader.Read(first)!=Result::Byte||
           !reader.Number(first,length)||length>reader.RemainingEbsp())return false;
        if(payloadType!=4||length<kT35Header.size()){
            if(!reader.Skip(length))return false;
            continue;
        }
        bool header=true;
        for(const auto wanted:kT35Header){
            std::uint8_t v=0;
            if(reader.Read(v)!=Result::Byte)return false;
            if(v!=wanted)header=false;
        }
        if(!header){
            if(!reader.Skip(length-kT35Header.size()))return false;
            continue;
        }
        if(nalType!=39||picture||length!=expected.size()||matches!=0||
           !std::equal(kT35Header.begin(),kT35Header.end(),expected.begin()))return false;
        for(std::size_t i=kT35Header.size();i<length;++i){
            std::uint8_t v=0;
            if(reader.Read(v)!=Result::Byte||v!=expected[i])return false;
        }
        ++matches;
    }
}
} // namespace detail

// Verify actual encoded HEVC AU: exactly one matching, pre-picture prefix
// HDR10+ registered T.35 payload, no duplicate/different HDR10+ message.
// This complements the consumer's frame sequence/epoch and AU validators;
// do not claim dynamic HDR support merely because NVENC accepted the input.
inline bool HasExactT35(const std::uint8_t* data, std::size_t size, const Payload& expected) noexcept {
    try {
        if (!data || size < 6) return false;
        std::size_t start = 0;
        if(!AnnexBStartCodeSize(data,size,start))return false;
        unsigned matches = 0, terminal = 0;
        bool picture = false;
        while(start<size) {
            const auto code=AnnexBStartCodeSize(data,size,start);
            if(!code)return false;
            const auto payload=start+code;
            const auto next=AnnexBNextStart(data,size,payload);
            const auto end=AnnexBPayloadEnd(data,payload,next);
            if(end-payload<2||(data[payload]&0x80u)||
                ((data[payload]&1u)<<5)||(data[payload+1]>>3)||!(data[payload+1]&7u))return false;
            const auto type=(data[payload]>>1)&63u;
            // Match the ordinary AU validator's empty, terminal EOS/EOB rules.
            if(terminal==37||(terminal==36&&type!=37))return false;
            if(type==36||type==37){
                if(!picture||end-payload!=2||(data[payload+1]&7u)!=1)return false;
                terminal=type;start=next;continue;
            }
            if(end-payload<3)return false;
            if (type <= 31) picture = true;
            if ((type == 39 || type == 40)&&
                !detail::VerifySei(data,payload+2,end,type,picture,expected,matches))return false;
            start=next;
        }
        return picture && matches == 1;
    } catch (...) { return false; }
}
} // namespace vrfusion_native::hdr10plus
