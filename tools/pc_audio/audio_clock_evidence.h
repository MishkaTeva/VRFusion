#pragma once
#include <windows.h>
#include <audioclient.h>
#include <charconv>
#include <cstdint>
#include <cstring>
#include <optional>
#include <ostream>

namespace vraudio::clock_evidence {
// Caller supplies current, nonzero generation tokens. Keep one Observer per
// owner/direction. Never combine points across clients, routes or restarts.
struct Epoch {
    uint64_t stream;
    uint64_t route;
};
struct Qpc100ns { uint64_t value; }; // Both native calls already convert QPC.
enum class Direction { LoopbackCapture, MicRender };
enum class Unit { StreamFrames, AudioClockUnits };

struct CapturePacket {
    Epoch owner;
    HRESULT buffer_status;
    uint32_t packet_frames;
    DWORD flags;
    uint64_t first_frame;
    Qpc100ns time;
    uint32_t stream_frames_per_second;
};
struct RenderPoint {
    Epoch owner;
    HRESULT position_status;
    HRESULT frequency_status;
    uint64_t position;
    Qpc100ns time;
    uint64_t units_per_second;
};
struct Delta {
    Epoch owner;
    Direction direction;
    Unit unit;
    uint64_t units_per_second;
    uint64_t advanced;
    uint64_t elapsed_100ns;
};

class Observer {
    struct Point {
        Epoch owner;
        Direction direction;
        Unit unit;
        uint64_t frequency;
        uint64_t position;
        Qpc100ns time;
    };
    std::optional<Point> previous_;

    std::optional<Delta> invalidate() noexcept {
        previous_.reset();
        return std::nullopt;
    }
    std::optional<Delta> accept(Point p) noexcept {
        if (!p.owner.stream || !p.owner.route || !p.frequency) return invalidate();
        const auto old = previous_;
        previous_ = p;
        if (!old || old->owner.stream != p.owner.stream || old->owner.route != p.owner.route ||
            old->direction != p.direction || old->unit != p.unit || old->frequency != p.frequency)
            return std::nullopt; // first observation of this domain
        if (p.position < old->position || p.time.value < old->time.value)
            return invalidate();
        if (p.position == old->position) return std::nullopt; // idle or duplicate
        if (p.time.value == old->time.value) return invalidate();
        return Delta{p.owner,p.direction,p.unit,p.frequency,
                     p.position - old->position,p.time.value - old->time.value};
    }
public:
    void reset() noexcept { previous_.reset(); }

    // IAudioCaptureClient::GetBuffer supplies one timestamp for the first
    // frame of the original packet, before any application-side splitting.
    std::optional<Delta> observe(const CapturePacket& p) noexcept {
        if (p.buffer_status != S_OK || !p.packet_frames ||
            (p.flags & ~static_cast<DWORD>(AUDCLNT_BUFFERFLAGS_SILENT)) != 0)
            return invalidate(); // includes discontinuity and timestamp error
        return accept({p.owner,Direction::LoopbackCapture,Unit::StreamFrames,
                       p.stream_frames_per_second,p.first_frame,p.time});
    }

    // IAudioClock::GetPosition and GetFrequency must refer to the same client.
    // S_FALSE is not precise evidence. Clock units need not be PCM frames.
    std::optional<Delta> observe(const RenderPoint& p) noexcept {
        if (p.position_status != S_OK || p.frequency_status != S_OK) return invalidate();
        return accept({p.owner,Direction::MicRender,Unit::AudioClockUnits,
                       p.units_per_second,p.position,p.time});
    }
};
// Exact until saturation; the last representable partition stays coherent,
// with exact=false indicating that subsequent packets are not counted.
struct CaptureCounts {
    uint64_t packets=0, pairs=0, unusable=0, no_delta=0;
    bool exact=true;
    enum class Kind { Pair, Unusable, NoDelta };
    void add(Kind kind) noexcept {
        if(packets==UINT64_MAX) {exact=false;return;}
        ++packets;
        switch(kind) {
        case Kind::Pair:++pairs;break;
        case Kind::Unusable:++unusable;break;
        case Kind::NoDelta:++no_delta;break;
        }
    }
};

// One bounded, locale-independent line for the optional native capture-clock
// report. The caller supplies the same-boot PC emission tick, not a capture
// timestamp. No stream formatting/locale state is modified.
inline void write_timed_capture_report(std::ostream& out, uint64_t emitted, const CaptureCounts& counts) {
    constexpr char prefix[] = "VRAUDIO_CAPTURE_CLOCK_TIMED_V1 ";
    // Five uint64 decimal fields (at most 20 digits + space), then flag + LF.
    char line[sizeof(prefix)-1 + 5*21 + 2];
    std::memcpy(line, prefix, sizeof(prefix)-1);
    char* at = line + sizeof(prefix)-1;
    const uint64_t values[] = {emitted,counts.packets,counts.pairs,counts.unusable,counts.no_delta};
    for (uint64_t value : values) {
        const auto written = std::to_chars(at, line + sizeof(line), value);
        if (written.ec != std::errc{}) return;
        at = written.ptr;
        *at++ = ' ';
    }
    *at++ = counts.exact ? '1' : '0';
    *at++ = '\n';
    out.write(line, static_cast<std::streamsize>(at-line));
    out.flush();
}

// Exact same-boot source tick and count-only queue expiry, sampled by
// the bridge before any potentially blocking stdout records. Keep the
// existing VRAUDIO_AGE_V1 grammar even with non-default stream formatting.
inline void write_timed_age_report(std::ostream& out,uint64_t emitted,
                                  uint64_t tx_expired,uint64_t rx_expired,bool exact) {
    constexpr char prefix[]="VRAUDIO_AGE_V1 ", suffix[]=" END_AGE\n";
    char line[sizeof(prefix)-1+3*21+1+sizeof(suffix)-1];
    std::memcpy(line,prefix,sizeof(prefix)-1);
    char* at=line+sizeof(prefix)-1;
    const uint64_t values[]={emitted,tx_expired,rx_expired};
    for(uint64_t value:values){
        const auto written=std::to_chars(at,line+sizeof(line),value);
        if(written.ec!=std::errc{})return;
        at=written.ptr;*at++=' ';
    }
    *at++=exact?'1':'0';
    std::memcpy(at,suffix,sizeof(suffix)-1);at+=sizeof(suffix)-1;
    out.write(line,static_cast<std::streamsize>(at-line));out.flush();
}

// One instance per existing fixed capture stream. Counts positive deltas,
// not rate, loss, clock precision, independent-device drift or PCM quality.
class CaptureAggregate {
    Observer observer_;
    CaptureCounts counts_;
public:
    void observe(const CapturePacket& p) noexcept {
        if(!p.packet_frames) {observer_.reset();return;}
        const bool usable=p.buffer_status==S_OK&&p.owner.stream&&p.owner.route&&
            p.stream_frames_per_second&&
            (p.flags & ~static_cast<DWORD>(AUDCLNT_BUFFERFLAGS_SILENT))==0;
        const auto delta=observer_.observe(p);
        counts_.add(!usable?CaptureCounts::Kind::Unusable:
            delta?CaptureCounts::Kind::Pair:CaptureCounts::Kind::NoDelta);
    }
    const CaptureCounts& counts() const noexcept {return counts_;}
};

// Render samples are observations of the endpoint clock, not PCM packets.
// Keep this independent of CaptureAggregate and restart on an inactive route.
class RenderAggregate {
    Observer observer_;
    CaptureCounts counts_;
public:
    void reset() noexcept { observer_.reset(); counts_={}; }
    void observe(const RenderPoint& p) noexcept {
        const bool usable=p.position_status==S_OK&&p.frequency_status==S_OK&&
            p.owner.stream&&p.owner.route&&p.units_per_second;
        const auto delta=observer_.observe(p);
        counts_.add(!usable?CaptureCounts::Kind::Unusable:
            delta?CaptureCounts::Kind::Pair:CaptureCounts::Kind::NoDelta);
    }
    const CaptureCounts& counts() const noexcept {return counts_;}
};

// No position, frequency, QPC or PCM is disclosed. Locale-independent and
// bounded; this distinct protocol cannot be mistaken for capture evidence.
inline void write_render_report(std::ostream& out,const CaptureCounts& counts) {
    constexpr char prefix[]="VRAUDIO_RENDER_CLOCK_V1 ";
    char line[sizeof(prefix)-1+4*21+2];
    std::memcpy(line,prefix,sizeof(prefix)-1);
    char* at=line+sizeof(prefix)-1;
    const uint64_t values[]={counts.packets,counts.pairs,counts.unusable,counts.no_delta};
    for(uint64_t value:values) {
        const auto written=std::to_chars(at,line+sizeof(line),value);
        if(written.ec!=std::errc{})return;
        at=written.ptr;*at++=' ';
    }
    *at++=counts.exact?'1':'0';*at++='\n';
    out.write(line,static_cast<std::streamsize>(at-line));out.flush();
}
} // namespace vraudio::clock_evidence
