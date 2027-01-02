#pragma once
#include <algorithm>
#include <array>
#include <chrono>
#include <type_traits>
#include <optional>
#include <utility>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <stdexcept>
#include <string>
#include <vector>

namespace vraudio {
constexpr unsigned sample_rate=48000, max_frames=480, header_bytes=12, max_payload=max_frames*2*2;
// Keep at most 60 ms of unsent stereo PCM, independent of packet partitioning.
constexpr size_t queue_frames=sample_rate*60/1000, stereo_frame_bytes=4;
constexpr size_t endpoint_limit=128, endpoint_scan_limit=256, endpoint_list_bytes=64*1024;
constexpr unsigned heartbeat_timeout_ms=12000;
// Phone STATUS freshness is separate from the process lifetime heartbeat.
inline bool status_fresh(std::chrono::steady_clock::time_point last,std::chrono::steady_clock::time_point now)noexcept {
    using Duration=std::chrono::steady_clock::duration;
    using Unsigned=std::make_unsigned_t<Duration::rep>;
    if(now<last)return false;
    // Compare ordered ticks in unsigned arithmetic, including synthetic min/max.
    const auto age=static_cast<Unsigned>(now.time_since_epoch().count())-
                   static_cast<Unsigned>(last.time_since_epoch().count());
    const auto limit=static_cast<Unsigned>(std::chrono::duration_cast<Duration>(std::chrono::milliseconds(2500)).count());
    return age<limit;
}
// Strict local queue age, not physical capture or network transit time.
inline bool local_audio_fresh(std::chrono::steady_clock::time_point queued,std::chrono::steady_clock::time_point now)noexcept {
    using Duration=std::chrono::steady_clock::duration;
    using Unsigned=std::make_unsigned_t<Duration::rep>;
    if(now<queued)return false;
    const auto age=static_cast<Unsigned>(now.time_since_epoch().count())-
                   static_cast<Unsigned>(queued.time_since_epoch().count());
    const auto limit=static_cast<Unsigned>(std::chrono::duration_cast<Duration>(std::chrono::milliseconds(80)).count());
    return age<limit;
}
inline bool valid_endpoint_id(const std::string& id) {
    if(id.empty()||id.size()>512||id.front()=='-')return false;
    for(unsigned char c:id)if(c<0x20||c>0x7e)return false;
    return true;
}
inline void sanitize_endpoint_name(std::wstring& name) {
    for(auto& c:name)if(c<0x20||(c>=0x7f&&c<=0x9f))c=L' ';
}
inline bool nonblank_endpoint_name(const std::wstring& name) {
    for(wchar_t c:name)if(c!=L' '&&c!=0xa0&&c!=0x1680&&!(c>=0x2000&&c<=0x200a)&&
        c!=0x2028&&c!=0x2029&&c!=0x202f&&c!=0x205f&&c!=0x3000)return true;
    return false;
}
using Bytes=std::vector<uint8_t>;
// Caller uses the same synchronization as Queue. Consumption ends at pop/read
// or a committed native render admission, not physical playback.
// While exact, accepted == consumed + overflow + expired + cleared + depth (stereo frames).
struct FrameLedger {
    uint64_t accepted=0,consumed=0,overflow=0,expired=0,cleared=0;
    size_t depth=0;
    bool exact=true;
};
namespace detail {
inline void add_frames(uint64_t& total,uint64_t frames,bool& exact) noexcept {
    if(frames>UINT64_MAX-total){total=UINT64_MAX;exact=false;}
    else total+=frames;
}
}
class Queue {
    static constexpr size_t limit=queue_frames*stereo_frame_bytes;
    static_assert(max_payload<=limit && max_payload<=UINT16_MAX);
    using Time=std::chrono::steady_clock::time_point;
    // One descriptor per minimum-size entry; capacity still depends on
    // frames, not packets. A wrapped write also copies its prefix to the
    // start of the ring. At most one live entry crosses the boundary, so
    // its original bytes remain contiguous in the extension until read.
    struct Entry {Time queued;uint16_t bytes;};
    std::array<uint8_t,limit+max_payload> pcm_{};
    std::array<Entry,queue_frames> entries_{};
    size_t read_=0,entry_=0,count_=0,bytes_=0;
    FrameLedger totals_;
    void advance(size_t bytes) noexcept {
        read_=(read_+bytes)%limit;
        bytes_-=bytes;
        auto& e=entries_[entry_];
        e.bytes=static_cast<uint16_t>(e.bytes-bytes);
        if(!e.bytes){entry_=(entry_+1)%queue_frames;--count_;}
    }
    void drop_front(uint64_t& reason) noexcept {
        const auto n=entries_[entry_].bytes;
        detail::add_frames(reason,n/stereo_frame_bytes,totals_.exact);
        advance(n);
        detail::add_frames(dropped,1,totals_.exact); // entries, not frames
    }
    template<class Fill>
    void push_frames(size_t frames,Time queued,Fill&& fill){
        if(!frames||frames>max_frames)throw std::runtime_error("invalid bounded stereo queue sample");
        const auto n=frames*stereo_frame_bytes;
        while(bytes_+n>limit)drop_front(totals_.overflow);
        const auto at=(read_+bytes_)%limit;
        fill(pcm_.data()+at);
        if(at+n>limit)std::memcpy(pcm_.data(),pcm_.data()+limit,at+n-limit);
        entries_[(entry_+count_)%queue_frames]={queued,static_cast<uint16_t>(n)};
        ++count_;bytes_+=n;
        detail::add_frames(totals_.accepted,frames,totals_.exact);
    }
    // Render owns one short synchronous reservation. No queue mutations
    // (including from clock/native callbacks) are allowed between copy and commit.
    // Copy directly from the ring in at most two spans, without consuming
    // frames or claiming native playback while the final clock is unknown.
    struct RenderPrefix {size_t bytes=0;Time oldest{};};
    RenderPrefix copy_render_prefix(uint8_t* out,size_t n,Time now)const{
        RenderPrefix prefix{};
        Time previous{};
        for(size_t i=0;i<count_&&prefix.bytes<n;++i){
            const auto& e=entries_[(entry_+i)%queue_frames];
            // Live receive timestamps are monotonic. A regressed entry must
            // never hide a stale interior packet behind a fresh front.
            if(i&&e.queued<previous)throw std::runtime_error("audio render queue clock regressed");
            if(!local_audio_fresh(e.queued,now))break;
            if(!i)prefix.oldest=e.queued;
            previous=e.queued;
            prefix.bytes+=(std::min)(n-prefix.bytes,static_cast<size_t>(e.bytes));
        }
        if(prefix.bytes){
            const size_t contiguous=(std::min)(prefix.bytes,limit-read_);
            std::memcpy(out,pcm_.data()+read_,contiguous);
            if(prefix.bytes>contiguous)std::memcpy(out+contiguous,pcm_.data(),prefix.bytes-contiguous);
        }
        return prefix;
    }
    void commit_render_prefix(RenderPrefix prefix)noexcept{
        auto bytes=prefix.bytes;
        while(bytes){
            const size_t n=(std::min)(bytes,static_cast<size_t>(entries_[entry_].bytes));
            advance(n);bytes-=n;
        }
        detail::add_frames(totals_.consumed,prefix.bytes/stereo_frame_bytes,totals_.exact);
    }
    template<class CurrentClock,class Acquire,class Release>
    friend bool render_current_buffer(Queue&,size_t,CurrentClock&&,Acquire&&,Release&&);
public:
    uint64_t dropped=0;
    FrameLedger frame_ledger()const noexcept {
        auto result=totals_;result.depth=pending_frames();return result;
    }
    // The source is not owned by the queue and must not alias queue storage.
    // WASAPI/decoded PCM can enter directly, with no intermediate vector.
    void push_stereo(const uint8_t* source,size_t frames,Time queued){
        if(!source)throw std::runtime_error("missing stereo queue sample");
        push_frames(frames,queued,[&](uint8_t* out){std::memcpy(out,source,frames*stereo_frame_bytes);});
    }
    void push_mono(const uint8_t* source,size_t frames,Time queued){
        if(!source)throw std::runtime_error("missing mono queue sample");
        push_frames(frames,queued,[&](uint8_t* out){
            // VRA1 PCM16LE. Preserve both bytes; no alignment assumption.
            for(size_t i=0;i<frames;++i){out[4*i]=source[2*i];out[4*i+1]=source[2*i+1];
                out[4*i+2]=source[2*i];out[4*i+3]=source[2*i+1];}
        });
    }
    void push_silence(size_t frames,Time queued){
        push_frames(frames,queued,[&](uint8_t* out){std::memset(out,0,frames*stereo_frame_bytes);});
    }
    void push(const Bytes& b,Time queued=std::chrono::steady_clock::now()) {
        if(b.empty()||b.size()>max_payload||b.size()%stereo_frame_bytes)
            throw std::runtime_error("invalid bounded stereo queue sample");
        push_stereo(b.data(),b.size()/stereo_frame_bytes,queued);
    }
    // Only the remaining portion of a partially rendered entry expires.
    // Do not touch the sequence or already serialized/in-flight TCP packet.
    size_t discard_expired(Time now) noexcept {
        size_t expired=0;
        while(!empty()&&!local_audio_fresh(entries_[entry_].queued,now)){
            expired+=entries_[entry_].bytes/stereo_frame_bytes;
            drop_front(totals_.expired);
        }
        return expired;
    }
    bool empty()const noexcept{return count_==0;}
    size_t pending_frames()const noexcept{return bytes_/stereo_frame_bytes;}
    // A non-owning front reservation, valid until the caller mutates this
    // single-threaded queue. Preparing wire bytes does not consume PCM.
    struct Front {const uint8_t* data;size_t bytes;Time queued;};
    std::optional<Front> front()const noexcept{
        if(empty())return std::nullopt;
        const auto& e=entries_[entry_];
        return Front{pcm_.data()+read_,e.bytes,e.queued};
    }
    void clear() noexcept {
        detail::add_frames(totals_.cleared,pending_frames(),totals_.exact);
        read_=entry_=count_=bytes_=0;
    }
    // Wire commit has no allocation or redundant copy of the consumed entry.
    void consume_front() noexcept {
        if(empty())return;
        const auto n=entries_[entry_].bytes;
        detail::add_frames(totals_.consumed,n/stereo_frame_bytes,totals_.exact);
        advance(n);
    }
    Bytes pop(){
        const auto f=front();
        if(!f)return {};
        Bytes b(f->data,f->data+f->bytes);consume_front();return b;
    }
    size_t read(uint8_t* out,size_t n){
        if(n%stereo_frame_bytes)throw std::runtime_error("unaligned stereo queue read");
        size_t used=0;
        while(used<n&&!empty()){
            const size_t k=(std::min)(n-used,static_cast<size_t>(entries_[entry_].bytes));
            std::memcpy(out+used,pcm_.data()+read_,k);used+=k;advance(k);
        }
        detail::add_frames(totals_.consumed,used/stereo_frame_bytes,totals_.exact);
        return used;
    }
};
// A native capture reservation is valid only until its matching release.
// This helper is independent of audio APIs so the actual loopback path can
// exercise cancellation, discontinuity and slow native returns offline.
struct NativeCapturePacket {
    const uint8_t* samples=nullptr;
    size_t frames=0;
    bool silent=false,discontinuous=false;
};
constexpr unsigned capture_packet_budget=8;
// One bounded native pump. CurrentClock returns nullopt on retirement and
// may throw for expired STATUS. The pre-acquire tick conservatively charges
// the time spent inside GetBuffer against the existing local queue-age limit;
// it is NOT a capture/device timestamp. No data are published until the caller
// returns from this single-threaded pump, including successful ReleaseBuffer.
// A reported discontinuity invalidates unsent queued PCM only, never the
// separately owned committed TCP bytes or sequence. Released observes metadata
// only (no native buffer pointer) and must not run after owner retirement.
template<class CurrentClock,class Next,class Acquire,class Release,class Released>
bool capture_current_packets(Queue& queue,CurrentClock&& current_clock,Next&& next,
                             Acquire&& acquire,Release&& release,Released&& released){
    using Time=std::chrono::steady_clock::time_point;
    std::optional<Time> previous;
    const auto current=[&]()->std::optional<Time>{
        const auto at=current_clock();
        if(at&&previous&&*at<*previous)throw std::runtime_error("audio capture clock regressed");
        if(at)previous=at;
        return at;
    };
    const auto retire=[&](){queue.clear();return false;};
    try{
        for(unsigned i=0;i<capture_packet_budget;++i){
            if(!current())return retire();
            const auto available=next();
            const auto admitted=current();
            if(!admitted)return retire();
            if(!available)return true;
            const auto packet=acquire(); // throws only if native acquisition did not succeed
            bool owned=false;
            try{
                const auto received=current();
                owned=received.has_value();
                if(owned){
                    if(packet.frames>sample_rate)throw std::runtime_error("unexpectedly large WASAPI packet");
                    if(packet.frames&&!packet.silent&&!packet.samples)throw std::runtime_error("null WASAPI capture buffer");
                    if(packet.discontinuous)queue.clear();
                    queue.discard_expired(*received);
                    // A too-late native return never enters the queue ledger.
                    // Only admitted PCM counts there, not all captured frames.
                    if(local_audio_fresh(*admitted,*received)){
                        for(size_t at=0;at<packet.frames;){
                            const size_t take=(std::min)(packet.frames-at,static_cast<size_t>(max_frames));
                            if(packet.silent)queue.push_silence(take,*admitted);
                            else queue.push_stereo(packet.samples+at*stereo_frame_bytes,take,*admitted);
                            at+=take;
                        }
                    }
                }
            }catch(...){
                release(packet.frames);
                throw;
            }
            // Exactly once, including if native ReleaseBuffer itself reports
            // failure. Do not retry an already entered native release call.
            release(packet.frames);
            if(!owned)return retire();
            const auto complete=current();
            if(!complete)return retire();
            queue.discard_expired(*complete);
            released(packet.frames);
        }
        return true;
    }catch(...){queue.clear();throw;}
}
// Render into one acquired native buffer. CurrentClock returns nullopt on
// retirement and may reject an expired STATUS; it does not mutate Queue.
// The acquired buffer must be released exactly once, even if a later owner
// observation fails or throws. Queue consumption is not native playback proof.
// Only the final fresh, current reservation consumes PCM; if its oldest
// sample expires while copying, emit silence and retain still-fresh PCM for
// the next pump rather than handing known-late samples to the endpoint.
template<class CurrentClock,class Acquire,class Release>
bool render_current_buffer(Queue& queue,size_t frames,CurrentClock&& current_clock,
                           Acquire&& acquire,Release&& release){
    if(!frames||frames>sample_rate)throw std::runtime_error("invalid render buffer size");
    const auto before=current_clock();
    if(!before){queue.clear();return false;}
    auto* out=acquire(); // throws if native acquisition did not succeed
    const auto bytes=frames*stereo_frame_bytes;
    Queue::RenderPrefix committed{};
    bool current=false;
    try{
        const auto acquired=current_clock();
        if(acquired&&*acquired>=*before){
            if(!out)throw std::runtime_error("null native render buffer");
            queue.discard_expired(*acquired);
            const auto prefix=queue.copy_render_prefix(out,bytes,*acquired);
            if(prefix.bytes<bytes)std::memset(out+prefix.bytes,0,bytes-prefix.bytes);
            const auto admitted=current_clock();
            current=admitted&&*admitted>=*acquired;
            if(current){
                // Every copied entry was fresh at acquisition and ordered.
                // The oldest timestamp therefore proves the whole prefix is
                // still fresh at this last local pre-ReleaseBuffer admission.
                if(!prefix.bytes||local_audio_fresh(prefix.oldest,*admitted)){
                    committed=prefix;
                }else{
                    queue.discard_expired(*admitted);
                    std::memset(out,0,bytes);
                }
            }
        }
    }catch(...){
        if(out)std::memset(out,0,bytes);
        queue.clear();
        release(true);
        throw;
    }
    if(!current){
        if(out)std::memset(out,0,bytes);
        queue.clear();
    }
    // A native call already entered cannot be recalled. Do not retry or
    // release twice, even if ReleaseBuffer itself reports a native error.
    // Leave only the release decision after the last positive clock check.
    // Defer bounded queue bookkeeping until the native call returns. An
    // entered release (even a failed/uncertain one) owns the reservation;
    // do not replay it. Consumption still only means local admission.
    try{release(!current||!committed.bytes);}
    catch(...){queue.commit_render_prefix(committed);throw;}
    queue.commit_render_prefix(committed);
    return current;
}
enum class Kind:uint8_t { Playback=1, Mic=2, Desired=3, Status=4 };
struct Header { Kind kind; uint8_t channels; uint16_t frames; uint32_t seq; };
inline bool valid(const Header& h){
    if(h.kind==Kind::Playback) return h.channels==2 && h.frames>0 && h.frames<=max_frames;
    if(h.kind==Kind::Mic) return (h.channels==1||h.channels==2) && h.frames>0 && h.frames<=max_frames;
    if(h.kind==Kind::Desired) return h.channels==0 && h.frames==0 && h.seq<=3;
    if(h.kind==Kind::Status) return h.channels<=2 && h.frames==0 && h.seq<=3 &&
        (((h.seq&2u)!=0)==(h.channels!=0));
    return false;
}
inline size_t payload_size(const Header& h){return size_t(h.frames)*h.channels*2;}
inline std::array<uint8_t,header_bytes> encode(const Header& h){
    if(!valid(h)) throw std::runtime_error("invalid outbound VRA1 header");
    return {'V','R','A','1',static_cast<uint8_t>(h.kind),h.channels,
        static_cast<uint8_t>(h.frames),static_cast<uint8_t>(h.frames>>8),
        static_cast<uint8_t>(h.seq),static_cast<uint8_t>(h.seq>>8),
        static_cast<uint8_t>(h.seq>>16),static_cast<uint8_t>(h.seq>>24)};
}
inline Header decode(const uint8_t* b){
    if(std::memcmp(b,"VRA1",4)!=0) throw std::runtime_error("invalid inbound VRA1 magic");
    Header h{static_cast<Kind>(b[4]),b[5],static_cast<uint16_t>(uint16_t(b[6])|(uint16_t(b[7])<<8)),
        uint32_t(b[8])|(uint32_t(b[9])<<8)|(uint32_t(b[10])<<16)|(uint32_t(b[11])<<24)};
    if(!valid(h)) throw std::runtime_error("invalid inbound VRA1 header");
    return h;
}
// A CONTROL or maximum PCM packet needs exactly one bounded wire buffer.
// Keep the same bytes across a partial first write without heap allocation.
class WirePacket {
    std::array<uint8_t,header_bytes+max_payload> bytes_{};
    size_t used_=0;
public:
    void assign(const Header& h,const uint8_t* samples=nullptr){
        const auto head=encode(h);
        const size_t n=payload_size(h);
        if(n&&!samples)throw std::runtime_error("missing PCM");
        std::memcpy(bytes_.data(),head.data(),head.size());
        if(n)std::memcpy(bytes_.data()+header_bytes,samples,n);
        used_=header_bytes+n;
    }
    const uint8_t* data() const noexcept {return bytes_.data();}
    const uint8_t* begin() const noexcept {return data();}
    const uint8_t* end() const noexcept {return data()+used_;}
    size_t size() const noexcept {return used_;}
    bool empty() const noexcept {return !used_;}
    void clear() noexcept {used_=0;}
};
inline Bytes packet(const Header& h,const uint8_t* samples=nullptr){
    WirePacket wire;wire.assign(h,samples);return Bytes(wire.begin(),wire.end());
}
inline bool valid_token(const std::string& token){
    if(token.size()!=32)return false;
    for(char c:token)if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return false;
    return true;
}
class Decoder{
    std::array<uint8_t,header_bytes+max_payload> b_{};
    size_t used_=0, need_=header_bytes;
    Header h_{};
public:
    template<class Callback> void feed(const uint8_t* p,size_t n,Callback&& cb){
        while(n){
            const auto take=(n<need_-used_)?n:need_-used_;
            std::memcpy(b_.data()+used_,p,take); used_+=take;p+=take;n-=take;
            if(used_!=need_)continue;
            if(need_==header_bytes){
                h_=decode(b_.data());
                need_+=payload_size(h_);
                if(used_!=need_)continue;
            }
            cb(h_,b_.data()+header_bytes,payload_size(h_));
            used_=0;need_=header_bytes;
        }
    }
    bool incomplete()const{return used_!=0;}
};
class Sequence{
    uint32_t next_=0;
public:
    void accept(uint32_t value){if(value!=next_)throw std::runtime_error("non-contiguous PCM sequence");++next_;}
    uint32_t take(){return next_++;}
    uint32_t next()const noexcept{return next_;}
};

// Existing 500ms continuation budget applies only to a committed wire
// packet (or CONTROL). It must never be extended by a retry or clock reset.
inline bool pending_wire_fresh(std::chrono::steady_clock::time_point started,
                               std::chrono::steady_clock::time_point now)noexcept{
    using Duration=std::chrono::steady_clock::duration;
    using Unsigned=std::make_unsigned_t<Duration::rep>;
    if(now<started)return false;
    const auto age=static_cast<Unsigned>(now.time_since_epoch().count())-
                   static_cast<Unsigned>(started.time_since_epoch().count());
    const auto limit=static_cast<Unsigned>(std::chrono::duration_cast<Duration>(std::chrono::milliseconds(500)).count());
    return age<=limit;
}
// Check after the writer, including the final byte. Accepted bytes cannot
// be recalled, but a late return must not publish success or allow a retry.
inline bool wire_write_current(std::chrono::steady_clock::time_point started,
                               std::chrono::steady_clock::time_point before,
                               std::optional<std::chrono::steady_clock::time_point> after){
    if(!after)return false;
    if(*after<before)throw std::runtime_error("audio write clock regressed");
    if(!pending_wire_fresh(started,*after))throw std::runtime_error("audio network backpressure timeout");
    return true;
}
// One attempt on CONTROL or a previously committed PLAYBACK suffix.
// False retires the bridge. Only a true result with sent==wire.size()
// allows the caller to publish a completed packet.
template<class Wire,class CurrentClock,class Writer>
bool write_pending_wire(const Wire& wire,size_t& sent,std::chrono::steady_clock::time_point started,
                        CurrentClock&& current_clock,Writer&& writer){
    if(sent>=wire.size())throw std::runtime_error("invalid audio write offset");
    const auto admitted=current_clock();
    if(!admitted)return false;
    if(!pending_wire_fresh(started,*admitted))throw std::runtime_error("audio network backpressure timeout");
    const size_t accepted=writer(wire.data()+sent,wire.size()-sent);
    if(accepted>wire.size()-sent)throw std::runtime_error("invalid audio write progress");
    sent+=accepted;
    return wire_write_current(started,*admitted,current_clock());
}
struct FirstPlaybackWrite {
    enum class State { Empty, WouldBlock, ControlDue, Complete, Partial, Retired };
    State state=State::Empty;
    // Only Partial carries already-serialized bytes which must be continued
    // exactly, never re-created or skipped. sent is actual accepted bytes.
    WirePacket wire{};
    size_t sent=0;
    uint16_t frames=0;
    std::chrono::steady_clock::time_point admitted{};
};

// Called only when there is no committed pending wire packet. Clock
// returns nullopt on owner retirement, otherwise the admission time.
// The CONTROL predicate is checked again after serialization. Writer accepts
// a prefix or returns zero for WouldBlock; it must not mutate the queue or
// sequence. On zero progress
// the head remains an ordinary queue entry (age/overflow accounting intact),
// so a later CONTROL or a fresher PCM packet can preempt this reservation.
template<class CurrentClock,class ControlDue,class Writer>
FirstPlaybackWrite write_first_playback(Queue& queue,Sequence& outgoing,CurrentClock&& current_clock,ControlDue&& control_due,Writer&& writer){
    const auto now=current_clock();
    if(!now)return {FirstPlaybackWrite::State::Retired};
    queue.discard_expired(*now);
    if(control_due(*now))return {FirstPlaybackWrite::State::ControlDue};
    const auto front=queue.front();
    if(!front)return {};
    const auto frames=static_cast<uint16_t>(front->bytes/stereo_frame_bytes);
    const auto number=outgoing.next();
    WirePacket wire;wire.assign({Kind::Playback,2,frames,number},front->data);
    // Serialization and a clock/owner check can consume the local age
    // budget. Until the first accepted TCP byte it is safe to discard.
    const auto admitted=current_clock();
    if(!admitted)return {FirstPlaybackWrite::State::Retired};
    if(*admitted<*now)throw std::runtime_error("audio admission clock regressed");
    if(!local_audio_fresh(front->queued,*admitted)){
        queue.discard_expired(*admitted);
        return {};
    }
    if(control_due(*admitted))return {FirstPlaybackWrite::State::ControlDue};
    const size_t sent=writer(wire.data(),wire.size());
    if(!sent){
        // Even a zero-progress vendor call can resume late. Remove only
        // actually expired queued PCM, without consuming its wire sequence.
        const auto after=current_clock();
        if(!after)return {FirstPlaybackWrite::State::Retired};
        if(*after<*admitted)throw std::runtime_error("audio admission clock regressed");
        queue.discard_expired(*after);
        return {FirstPlaybackWrite::State::WouldBlock};
    }
    if(sent>wire.size())throw std::runtime_error("invalid PCM write progress");
    // Sequence/ledger commit only after TCP accepted at least one byte.
    // Already-entered bytes cannot be recalled, even if a later deadline
    // expires. The bridge owns this exact serialized suffix from here on.
    queue.consume_front();outgoing.accept(number);
    if(!wire_write_current(*admitted,*admitted,current_clock()))return {FirstPlaybackWrite::State::Retired};
    if(sent==wire.size())return {FirstPlaybackWrite::State::Complete,{},sent,frames,*admitted};
    return {FirstPlaybackWrite::State::Partial,std::move(wire),sent,frames,*admitted};
}
}
