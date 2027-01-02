#include "audio_protocol.h"
#include <algorithm>
#include <cstdlib>
#include <deque>
#include <new>
#define CHECK(x) do { if(!(x)){std::cerr<<"CHECK failed at line "<<__LINE__<<": " #x "\n";std::abort();} } while(false)
#include <iostream>
// Allocation counter for the synthetic hot path only. Ordinary test model
// allocations are excluded, and both throwing and sized delete forms match.
namespace allocation_probe {
thread_local bool enabled=false;
thread_local size_t calls=0;
}
void* operator new(size_t n){
    if(allocation_probe::enabled)++allocation_probe::calls;
    if(void* p=std::malloc(n?n:1))return p;
    throw std::bad_alloc();
}
void* operator new[](size_t n){return ::operator new(n);}
void operator delete(void* p) noexcept {std::free(p);}
void operator delete[](void* p) noexcept {::operator delete(p);}
void operator delete(void* p,size_t) noexcept {::operator delete(p);}
void operator delete[](void* p,size_t) noexcept {::operator delete[](p);}
using namespace vraudio;
static void check_ledger(const Queue& q,uint64_t accepted,uint64_t consumed,
                         uint64_t overflow,uint64_t cleared,size_t depth){
    const auto s=q.frame_ledger();
    CHECK(s.exact&&s.accepted==accepted&&s.consumed==consumed);
    CHECK(s.overflow==overflow&&s.expired==0&&s.cleared==cleared&&s.depth==depth);
    CHECK(s.depth==q.pending_frames()&&s.accepted==s.consumed+s.overflow+s.cleared+s.depth);
}
static void test_frame_ledger(){
    Queue tx,rx;
    std::array<uint8_t,max_payload+stereo_frame_bytes> buf{};
    check_ledger(tx,0,0,0,0,0);
    for(unsigned i=0;i<6;++i)tx.push(Bytes(max_payload,1));
    CHECK(tx.read(buf.data(),137*4)==137*4);
    const auto before=tx.frame_ledger();
    tx.push(Bytes(138*4,2)); // only the unread 343 frames of entry one are lost
    CHECK(before.depth==2743&&before.overflow==0&&tx.dropped==1);
    check_ledger(tx,3018,137,343,0,5*480+138);
    rx.push(Bytes(3*4,3));rx.push(Bytes(5*4,4));
    CHECK(tx.read(buf.data(),buf.size())==481*4);
    CHECK(tx.pop().size()==479*4);
    check_ledger(tx,3018,1097,343,0,3*480+138);
    CHECK(tx.read(buf.data(),4)==4);
    tx.clear();tx.clear();
    CHECK(tx.pop().empty()&&tx.dropped==1);
    check_ledger(tx,3018,1098,343,3*480+138-1,0);
    check_ledger(rx,8,0,0,0,8);
    bool rejected=false;
    try{rx.push(Bytes(3));}catch(const std::runtime_error&){rejected=true;}
    CHECK(rejected);rejected=false;
    try{rx.read(buf.data(),1);}catch(const std::runtime_error&){rejected=true;}
    CHECK(rejected);
    check_ledger(rx,8,0,0,0,8);
    CHECK(rx.read(buf.data(),buf.size())==8*4);
    check_ledger(rx,8,8,0,0,0);
    uint64_t total=UINT64_MAX-2;bool exact=true;
    detail::add_frames(total,2,exact);CHECK(exact&&total==UINT64_MAX);
    detail::add_frames(total,1,exact);CHECK(!exact&&total==UINT64_MAX);
    detail::add_frames(total,0,exact);CHECK(!exact&&total==UINT64_MAX);
}
// Independent frame-level reference: remove actual frame objects instead of
// mirroring Queue's byte-offset and cached-depth implementation.
static void test_queue_model(){
    constexpr uint32_t seed=0x6a09e667u;
    uint32_t rng=seed;
    auto next=[&](){rng^=rng<<13;rng^=rng>>17;rng^=rng<<5;return rng;};
    size_t step=0;
    unsigned op=0;
    auto verify=[&](bool ok,const char* what){
        if(!ok){std::cerr<<"Queue model seed="<<seed<<" step="<<step<<" op="<<op<<": "<<what<<"\n";std::abort();}
    };
    using Frame=std::array<uint8_t,stereo_frame_bytes>;
    using Entry=std::deque<Frame>;
    std::deque<Entry> model;
    Queue actual;
    uint64_t accepted=0,consumed=0,overflow=0,cleared=0,dropped=0;
    unsigned evictions=0,multipleEvictions=0,partialEvictions=0,shortReads=0,emptyPops=0,zeroReads=0,nonemptyClears=0,rejectedPushes=0,rejectedReads=0;
    // Record original frame count separately so the model can prove it really
    // exercised eviction of an entry already consumed in part.
    std::deque<size_t> originalSizes;
    auto depth=[&](){size_t n=0;for(const auto& entry:model)n+=entry.size();return n;};
    auto appendFrame=[](Bytes& b,const Frame& f){b.insert(b.end(),f.begin(),f.end());};
    auto popModel=[&](){
        Bytes b;
        if(!model.empty()){
            for(const auto& f:model.front())appendFrame(b,f);
            consumed+=model.front().size();model.pop_front();originalSizes.pop_front();
        }
        return b;
    };
    auto compare=[&](){
        const auto n=depth();const auto a=actual.frame_ledger();
        verify(a.exact&&a.accepted==accepted&&a.consumed==consumed&&a.overflow==overflow&&a.expired==0&&a.cleared==cleared,"ledger fields");
        verify(a.depth==n&&actual.pending_frames()==n&&actual.empty()==model.empty(),"depth/empty");
        verify(actual.dropped==dropped,"dropped entries");
        verify(accepted==consumed+overflow+cleared+n&&n<=queue_frames,"conservation/capacity");
        verify(originalSizes.size()==model.size(),"reference entry metadata");
    };
    compare();
    for(;step<5000;++step){
        op=next()%100;
        if(op<60){
            // Deliberately include maximum and small entries, not just fixed packets.
            const size_t count=(op%3==0)?max_frames:1+next()%max_frames;
            Entry entry;Bytes bytes;bytes.reserve(count*stereo_frame_bytes);
            for(size_t i=0;i<count;++i){
                Frame f{};for(auto& byte:f)byte=static_cast<uint8_t>(next());
                entry.push_back(f);appendFrame(bytes,f);
            }
            unsigned removed=0;
            while(depth()+count>queue_frames){
                verify(!model.empty(),"reference capacity");
                if(model.front().size()<originalSizes.front())++partialEvictions;
                overflow+=model.front().size();model.pop_front();originalSizes.pop_front();
                ++dropped;++removed;++evictions;
            }
            if(removed>1)++multipleEvictions;
            model.push_back(std::move(entry));originalSizes.push_back(count);accepted+=count;
            actual.push(std::move(bytes));
        }else if(op<80){
            const size_t count=(op%7==0)?0:next()%(max_frames*2+1);
            Bytes expected;
            for(size_t i=0;i<count&&!model.empty();++i){
                appendFrame(expected,model.front().front());model.front().pop_front();++consumed;
                if(model.front().empty()){model.pop_front();originalSizes.pop_front();}
            }
            if(count==0)++zeroReads;
            if(expected.size()<count*stereo_frame_bytes)++shortReads;
            // Guard both the unused read region and bytes beyond the requested length.
            Bytes result(count*stereo_frame_bytes+stereo_frame_bytes,0xcd);
            const size_t n=actual.read(result.data(),count*stereo_frame_bytes);
            verify(n==expected.size(),"read length");
            verify(std::equal(expected.begin(),expected.end(),result.begin()),"read bytes/order");
            verify(std::all_of(result.begin()+static_cast<std::ptrdiff_t>(n),result.end(),[](uint8_t b){return b==0xcd;}),"read tail untouched");
        }else if(op<90){
            if(model.empty())++emptyPops;
            verify(actual.pop()==popModel(),"pop bytes/order");
        }else if(op<92){
            if(!model.empty())++nonemptyClears;
            cleared+=depth();model.clear();originalSizes.clear();actual.clear();
        }else if(op<96){
            const size_t invalidLengths[]={0,1,max_payload-1,max_payload+stereo_frame_bytes};
            bool rejected=false;try{actual.push(Bytes(invalidLengths[next()%4],0xa5));}catch(const std::runtime_error&){rejected=true;}
            verify(rejected,"invalid push rejected");++rejectedPushes;
        }else{
            const size_t invalidLength=1+stereo_frame_bytes*(next()%max_frames);
            Bytes result(invalidLength+stereo_frame_bytes,0xcd);bool rejected=false;
            try{(void)actual.read(result.data(),invalidLength);}catch(const std::runtime_error&){rejected=true;}
            verify(rejected,"unaligned read rejected");
            verify(std::all_of(result.begin(),result.end(),[](uint8_t b){return b==0xcd;}),"invalid read output unchanged");++rejectedReads;
        }
        compare();
    }
    while(!model.empty()){verify(actual.pop()==popModel(),"final drain bytes/order");compare();}
    verify(actual.pop().empty(),"empty final pop");compare();
    verify(evictions&&multipleEvictions&&partialEvictions&&shortReads&&emptyPops&&zeroReads&&nonemptyClears&&rejectedPushes&&rejectedReads,"required operation coverage");
}
static void test_fixed_queue_boundary(){
    using Clock=std::chrono::steady_clock;
    const auto now=Clock::time_point{};
    const auto later=now+std::chrono::milliseconds(1);
    // Force a write crossing the physical ring end, with old valid entries
    // both before and after the reader advances. Check unaligned mono input,
    // copied payload/receipt, wrap reservation, partial read and later push.
    Queue q;
    for(unsigned i=0;i<5;++i)q.push_silence(max_frames,now);
    q.push_silence(max_frames-10,now);
    q.consume_front();
    CHECK(q.pending_frames()==queue_frames-max_frames-10);
    std::array<uint8_t,25*2+1> mono{};
    std::array<uint8_t,25*4> expected{};
    for(size_t i=0;i<25;++i){
        mono[2*i+1]=static_cast<uint8_t>(i+7);mono[2*i+2]=static_cast<uint8_t>(255-i);
        expected[4*i]=expected[4*i+2]=mono[2*i+1];
        expected[4*i+1]=expected[4*i+3]=mono[2*i+2];
    }
    q.push_mono(mono.data()+1,25,later);
    mono.fill(0); // capture/decoder buffer may immediately be recycled
    for(unsigned i=0;i<5;++i)q.consume_front();
    auto f=q.front();CHECK(f&&f->queued==later&&f->bytes==expected.size());
    CHECK(std::equal(expected.begin(),expected.end(),f->data));
    // Read exactly the tail and then part of the wrapped prefix. A new
    // packet may enter before and after crossing without altering unread PCM.
    std::array<uint8_t,10*4> tail{};
    CHECK(q.read(tail.data(),tail.size())==tail.size());
    CHECK(std::equal(tail.begin(),tail.end(),expected.begin()));
    q.push_silence(30,later);
    f=q.front();CHECK(f&&f->queued==later&&f->bytes==15*4);
    CHECK(std::equal(expected.begin()+static_cast<std::ptrdiff_t>(tail.size()),expected.end(),f->data));
    std::array<uint8_t,50*4> out{};out.fill(0x5a);
    CHECK(q.read(out.data(),out.size())==45*4);
    CHECK(std::equal(expected.begin()+static_cast<std::ptrdiff_t>(tail.size()),expected.end(),out.begin()));
    CHECK(std::all_of(out.begin()+15*4,out.begin()+45*4,[](auto x){return x==0;}));
    CHECK(std::all_of(out.begin()+45*4,out.end(),[](auto x){return x==0x5a;}));
    check_ledger(q,queue_frames-10+25+30,queue_frames-10+25+30,0,0,0);
    // Saturate descriptor capacity with one-frame packets, exercise many
    // descriptor/ring wraps. Oldest entries (not arbitrary frames) evict.
    for(size_t i=0;i<queue_frames*3;++i){
        const std::array<uint8_t,4> sample{uint8_t(i&255),uint8_t((i>>8)&255),0x51,0x52};
        q.push_stereo(sample.data(),1,now);
    }
    CHECK(q.pending_frames()==queue_frames&&q.dropped==queue_frames*2);
    for(size_t i=queue_frames*2;i<queue_frames*3;++i){
        std::array<uint8_t,4> sample{};
        CHECK(q.read(sample.data(),sample.size())==sample.size());
        CHECK(sample[0]==uint8_t(i&255)&&sample[1]==uint8_t((i>>8)&255)&&sample[2]==0x51&&sample[3]==0x52);
    }
    CHECK(q.empty());
    const auto before=q.frame_ledger();
    for(const size_t bad:{size_t{0},size_t{max_frames+1},SIZE_MAX}){
        bool rejected=false;try{q.push_silence(bad,now);}catch(const std::runtime_error&){rejected=true;}CHECK(rejected);
        rejected=false;try{q.push_stereo(out.data(),bad,now);}catch(const std::runtime_error&){rejected=true;}CHECK(rejected);
        rejected=false;try{q.push_mono(out.data(),bad,now);}catch(const std::runtime_error&){rejected=true;}CHECK(rejected);
    }
    bool rejected=false;try{q.push_stereo(nullptr,1,now);}catch(const std::runtime_error&){rejected=true;}CHECK(rejected);
    rejected=false;try{q.push_mono(nullptr,1,now);}catch(const std::runtime_error&){rejected=true;}CHECK(rejected);
    const auto after=q.frame_ledger();
    CHECK(after.exact&&before.accepted==after.accepted&&before.consumed==after.consumed&&before.overflow==after.overflow&&after.depth==0&&before.expired==after.expired&&before.cleared==after.cleared);
}
static void test_allocation_free_pcm_and_wire(){
    using Clock=std::chrono::steady_clock;
    using State=FirstPlaybackWrite::State;
    const auto t=Clock::time_point{};
    const auto clock=[&]()->std::optional<Clock::time_point>{return t;};
    const auto not_due=[](Clock::time_point){return false;};
    Queue tx,rx;Sequence seq;
    std::array<uint8_t,max_payload> pcm{},read{};
    for(size_t i=0;i<pcm.size();++i)pcm[i]=static_cast<uint8_t>(i%251);
    const auto blocked=[](const uint8_t*,size_t)->size_t{return 0;};
    constexpr size_t iterations=3000;
    allocation_probe::calls=0;allocation_probe::enabled=true;
    for(size_t i=0;i<iterations;++i){
        const uint16_t frames=static_cast<uint16_t>(1+(i*137)%max_frames);
        const auto n=size_t(frames)*stereo_frame_bytes;
        tx.push_stereo(pcm.data(),frames,t);
        rx.push_mono(pcm.data(),frames,t);
        CHECK(rx.read(read.data(),n)==n);
        for(size_t x=0;x<frames;++x){CHECK(read[4*x]==pcm[2*x]&&read[4*x+1]==pcm[2*x+1]);CHECK(read[4*x+2]==pcm[2*x]&&read[4*x+3]==pcm[2*x+1]);}
        rx.push_silence(frames,t);CHECK(rx.read(read.data(),n)==n);
        CHECK(std::all_of(read.begin(),read.begin()+static_cast<std::ptrdiff_t>(n),[](auto x){return x==0;}));
        CHECK(write_first_playback(tx,seq,clock,not_due,blocked).state==State::WouldBlock);
        const auto write=[&](const uint8_t* data,size_t bytes)->size_t{
            CHECK(bytes==header_bytes+n&&decode(data).seq==i&&decode(data).frames==frames);
            CHECK(std::equal(pcm.data(),pcm.data()+n,data+header_bytes));
            // Some iterations commit a partial packet; the same buffer
            // remains owned after queue clear and exact suffix continuation.
            return i%2?bytes:size_t{3};
        };
        auto first=write_first_playback(tx,seq,clock,not_due,write);
        if(i%2)CHECK(first.state==State::Complete&&first.wire.empty());
        else{
            CHECK(first.state==State::Partial&&first.sent==3&&first.wire.size()==header_bytes+n);
            tx.clear();
            const auto finish=[&](const uint8_t* data,size_t bytes){
                CHECK(data==first.wire.data()+3&&bytes==first.wire.size()-3);return bytes;
            };
            CHECK(write_pending_wire(first.wire,first.sent,first.admitted,clock,finish));
            CHECK(first.sent==first.wire.size());
        }
        CHECK(seq.next()==i+1&&tx.empty()&&rx.empty());
        WirePacket control;control.assign({Kind::Desired,0,0,3});
        size_t sent=0;CHECK(write_pending_wire(control,sent,t,clock,[](const uint8_t* data,size_t bytes){
            CHECK(bytes==header_bytes&&decode(data).kind==Kind::Desired);return bytes;
        })&&sent==header_bytes);
    }
    allocation_probe::enabled=false;
    CHECK(allocation_probe::calls==0);
    std::cout<<"VRA1 fixed PCM/wire hot path: "<<iterations<<" cycles, allocations="<<allocation_probe::calls<<", queue_bytes="<<sizeof(Queue)<<" PASS\n";
}
static void test_status_freshness(){
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    auto t=Clock::time_point{}+Ms(5000);
    CHECK(status_fresh(t,t));CHECK(status_fresh(t,t+Ms(2499)));
    CHECK(!status_fresh(t,t+Ms(2500)));CHECK(!status_fresh(t,t+Ms(2501)));
    CHECK(!status_fresh(t,t-Ms(1)));
    CHECK(!status_fresh(Clock::time_point::min(),Clock::time_point::max()));
    CHECK(status_fresh(Clock::time_point::max()-Ms(2499),Clock::time_point::max()));
}

static void test_local_queue_age(){
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    const auto t=Clock::time_point{}+Ms(1000);
    CHECK(local_audio_fresh(t,t)&&local_audio_fresh(t,t+Ms(79)));
    CHECK(!local_audio_fresh(t,t+Ms(80))&&!local_audio_fresh(t,t-Ms(1)));
    CHECK(!local_audio_fresh(Clock::time_point::min(),Clock::time_point::max()));
    CHECK(local_audio_fresh(Clock::time_point::max()-Ms(79),Clock::time_point::max()));
    Queue q;std::array<uint8_t,40> partial{};
    q.push(Bytes(40*4,1),t);q.push(Bytes(24*4,2),t+Ms(70));
    CHECK(q.read(partial.data(),partial.size())==partial.size());
    CHECK(q.discard_expired(t+Ms(79))==0);
    CHECK(q.discard_expired(t+Ms(80))==30&&q.pending_frames()==24&&q.dropped==1);
    auto s=q.frame_ledger();CHECK(s.exact&&s.accepted==64&&s.consumed==10&&s.expired==30&&s.overflow==0&&s.cleared==0&&s.depth==24);
    CHECK(q.pop()==Bytes(24*4,2));
    q.push(Bytes(16*4,3),t+Ms(90));CHECK(q.discard_expired(t+Ms(89))==16&&q.empty());
    q.push(Bytes(7*4,4),t+Ms(100));q.clear();s=q.frame_ledger();
    CHECK(s.exact&&s.accepted==87&&s.consumed==34&&s.expired==46&&s.overflow==0&&s.cleared==7&&s.depth==0);
    Queue tx;Sequence seq;
    auto now=t+Ms(80);const auto clock=[&]()->std::optional<Clock::time_point>{return now;};
    const auto not_due=[](Clock::time_point){return false;};
    Bytes fresh;unsigned writes=0;
    const auto write=[&](const uint8_t* data,size_t n){++writes;fresh.assign(data,data+n);return n;};
    tx.push(Bytes(48*4,5),t);
    CHECK(write_first_playback(tx,seq,clock,not_due,write).state==FirstPlaybackWrite::State::Empty&&writes==0&&seq.next()==0);
    tx.push(Bytes(24*4,6),t+Ms(80));now=t+Ms(81);
    CHECK(write_first_playback(tx,seq,clock,not_due,write).state==FirstPlaybackWrite::State::Complete&&writes==1);
    Decoder wire;unsigned seen=0;wire.feed(fresh.data(),fresh.size(),[&](Header h,const uint8_t* payload,size_t n){
        CHECK(h.seq==0&&h.frames==24&&n==24*4&&payload[0]==6);++seen;
    });CHECK(seen==1&&seq.take()==1);
}
static void test_playback_first_byte_admission(){
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    using State=FirstPlaybackWrite::State;
    const auto t=Clock::time_point{}+Ms(1000);
    auto now=t;const auto clock=[&]()->std::optional<Clock::time_point>{return now;};
    const auto not_due=[](Clock::time_point){return false;};
    unsigned writes=0;Bytes observed;
    const auto blocked=[&](const uint8_t* data,size_t n)->size_t{
        ++writes;observed.assign(data,data+n);return 0;
    };
    Queue q;Sequence seq;
    q.push(Bytes(48*4,5),t);
    now=t+Ms(79);
    CHECK(write_first_playback(q,seq,clock,not_due,blocked).state==State::WouldBlock);
    CHECK(writes==1&&decode(observed.data()).seq==0&&seq.next()==0);
    CHECK(q.pending_frames()==48&&q.frame_ledger().consumed==0&&q.frame_ledger().expired==0);
    now=t+Ms(80);
    CHECK(write_first_playback(q,seq,clock,not_due,blocked).state==State::Empty);
    CHECK(writes==1&&q.empty()&&seq.next()==0&&q.frame_ledger().expired==48&&q.dropped==1);
    now=t+Ms(81);q.push(Bytes(24*4,6),now);
    const auto full=[&](const uint8_t* data,size_t n){++writes;observed.assign(data,data+n);return n;};
    CHECK(write_first_playback(q,seq,clock,not_due,full).state==State::Complete);
    CHECK(writes==2&&decode(observed.data()).seq==0&&seq.next()==1&&q.empty());
    const auto ledger=q.frame_ledger();
    CHECK(ledger.exact&&ledger.accepted==72&&ledger.consumed==24&&ledger.expired==48&&ledger.depth==0);

    // Time consumed after reservation/serialization must be charged before
    // entering the writer, exactly at the local 80ms boundary.
    for(const auto end:{79,80,81}){
        Queue head;Sequence outgoing;head.push(Bytes(12*4,7),t);
        unsigned ticks=0,attempts=0;
        const auto advancing=[&]()->std::optional<Clock::time_point>{return t+Ms(ticks++?end:78);};
        const auto write=[&](const uint8_t*,size_t n){++attempts;return n;};
        const auto a=write_first_playback(head,outgoing,advancing,not_due,write);
        CHECK(ticks==(end==79?3u:2u)); // accepted writes also check completion
        CHECK((end==79&&a.state==State::Complete&&attempts==1&&outgoing.next()==1&&head.frame_ledger().consumed==12)
            ||(end>=80&&a.state==State::Empty&&attempts==0&&outgoing.next()==0&&head.frame_ledger().expired==12));
        CHECK(head.empty());
    }
    // A vendor returning zero only after the age fence consumes no sequence.
    Queue late;Sequence late_seq;late.push(Bytes(8*4,8),t);
    unsigned clocks=0;
    const auto late_clock=[&]()->std::optional<Clock::time_point>{return t+Ms(clocks++>=2?80:79);};
    CHECK(write_first_playback(late,late_seq,late_clock,not_due,blocked).state==State::WouldBlock);
    CHECK(clocks==3&&late.empty()&&late_seq.next()==0&&late.frame_ledger().expired==8);

    // CONTROL due before the first byte (including while serializing) wins
    // without popping PCM. The next fresh reservation keeps sequence zero.
    Queue ctrl;Sequence ctrl_seq;ctrl.push(Bytes(12*4,9),t);
    const auto due=[&](Clock::time_point at){return at>=t+Ms(70);};
    unsigned samples=0;const auto crossing=[&]()->std::optional<Clock::time_point>{return t+Ms(samples++?70:69);};
    const auto prior_writes=writes;
    CHECK(write_first_playback(ctrl,ctrl_seq,crossing,due,blocked).state==State::ControlDue);
    CHECK(samples==2&&writes==prior_writes&&ctrl.pending_frames()==12&&ctrl_seq.next()==0);
    now=t+Ms(71);CHECK(write_first_playback(ctrl,ctrl_seq,clock,due,blocked).state==State::ControlDue);
    CHECK(writes==prior_writes&&ctrl.pending_frames()==12);
    CHECK(write_first_playback(ctrl,ctrl_seq,clock,not_due,full).state==State::Complete&&decode(observed.data()).seq==0);

    // An observed owner retirement never enters the native writer.
    for(unsigned retire_at:{0u,1u}){
        Queue owned;Sequence owned_seq;owned.push(Bytes(10*4,1),t);
        unsigned observations=0;
        const auto retired=[&]()->std::optional<Clock::time_point>{
            if(observations++==retire_at)return std::nullopt;
            return t;
        };
        const auto before=writes;
        CHECK(write_first_playback(owned,owned_seq,retired,not_due,full).state==State::Retired);
        CHECK(writes==before&&owned_seq.next()==0&&owned.pending_frames()==10);
    }

    // A backwards admission clock or impossible native progress must
    // fail closed; neither can silently change the queue or wire sequence.
    Queue invalid;Sequence invalid_seq;invalid.push(Bytes(10*4,2),t);
    unsigned invalid_ticks=0;
    const auto rollback=[&]()->std::optional<Clock::time_point>{return t+Ms(invalid_ticks++?1:2);};
    bool rejected=false;const auto before_bad=writes;
    try{(void)write_first_playback(invalid,invalid_seq,rollback,not_due,full);}
    catch(const std::runtime_error&){rejected=true;}
    CHECK(rejected&&writes==before_bad&&invalid.pending_frames()==10&&invalid_seq.next()==0);
    rejected=false;now=t;
    const auto impossible=[](const uint8_t*,size_t n){return n+1;};
    try{(void)write_first_playback(invalid,invalid_seq,clock,not_due,impossible);}
    catch(const std::runtime_error&){rejected=true;}
    CHECK(rejected&&invalid.pending_frames()==10&&invalid_seq.next()==0);

    // Zero-progress never hides the front from the normal overflow ledger.
    Queue overflow;Sequence overflow_seq;now=t;
    for(unsigned i=0;i<6;++i)overflow.push(Bytes(max_payload,static_cast<uint8_t>(i)),t);
    CHECK(write_first_playback(overflow,overflow_seq,clock,not_due,blocked).state==State::WouldBlock);
    overflow.push(Bytes(max_payload,6),t);
    CHECK(overflow.frame_ledger().overflow==max_frames&&overflow.frame_ledger().consumed==0);
    CHECK(write_first_playback(overflow,overflow_seq,clock,not_due,full).state==State::Complete);
    CHECK(decode(observed.data()).seq==0&&observed[header_bytes]==1);
    const auto o=overflow.frame_ledger();
    CHECK(o.exact&&o.accepted==o.consumed+o.overflow+o.expired+o.cleared+o.depth);
}
static bool test_wire_completion(){
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    using State=FirstPlaybackWrite::State;
    const auto t=Clock::time_point{}+Ms(1000);
    enum Result { Current, Retired, Timeout, Regression, StatusExpired };
    bool ok=true;
    // Two accepted shapes: all PCM in one write or just a header prefix.
    // Either commits one sequence, even if the owner expires in the writer.
    for(bool full:{true,false})for(auto result:{Current,Timeout,Regression,Retired,StatusExpired}){
        Queue q;Sequence seq;q.push(Bytes(4,7),t);
        unsigned writes=0;
        const auto clock=[&]()->std::optional<Clock::time_point>{
            if(!writes)return t;
            if(result==Retired)return std::nullopt;
            if(result==StatusExpired)throw std::runtime_error("phone audio status timeout");
            return t+Ms(result==Timeout?501:result==Regression?-1:500);
        };
        const auto write=[&](const uint8_t*,size_t n){++writes;return full?n:size_t{3};};
        bool threw=false;State state=State::Empty;
        try{state=write_first_playback(q,seq,clock,[](Clock::time_point){return false;},write).state;}
        catch(const std::runtime_error&){threw=true;}
        CHECK(writes==1&&seq.next()==1&&q.empty());
        check_ledger(q,1,1,0,0,0);
        const auto expected=result==Retired?State::Retired:(full?State::Complete:State::Partial);
        const bool expectThrow=result!=Current&&result!=Retired;
        if(threw!=expectThrow||(!threw&&state!=expected)){
            std::cerr<<"first write wrongly admitted: full="<<full<<" result="<<result<<"\n";ok=false;
        }
    }
    // Enter at 499 ms, with CONTROL or an exact PLAYBACK suffix. Zero
    // progress must not buy another iteration after a terminal observation.
    const Bytes pcm(4,9);
    for(bool control:{false,true})for(int progress:{0,1,2})for(auto result:{Current,Timeout,Regression,Retired,StatusExpired}){
        const auto wire=control?packet({Kind::Desired,0,0,1}):packet({Kind::Playback,2,1,0},pcm.data());
        const size_t offset=control?0:3;
        size_t sent=offset;unsigned writes=0;
        const auto clock=[&]()->std::optional<Clock::time_point>{
            if(!writes)return t+Ms(499);
            if(result==Retired)return std::nullopt;
            if(result==StatusExpired)throw std::runtime_error("phone audio status timeout");
            return t+Ms(result==Timeout?501:result==Regression?498:500);
        };
        const auto write=[&](const uint8_t* data,size_t n){
            CHECK(data==wire.data()+offset&&n==wire.size()-offset);++writes;
            return progress==2?n:static_cast<size_t>(progress);
        };
        bool threw=false,live=false;
        try{live=write_pending_wire(wire,sent,t,clock,write);}
        catch(const std::runtime_error&){threw=true;}
        CHECK(writes==1&&sent==(progress==2?wire.size():offset+static_cast<size_t>(progress)));
        if(live!=(result==Current)||threw!=(result!=Current&&result!=Retired)){
            std::cerr<<"pending write wrongly admitted: control="<<control<<" progress="<<progress<<" result="<<result<<"\n";ok=false;
        }
    }
    // Consecutive attempts share the first admission and never replay a
    // committed prefix. A retired owner cannot enter the writer again.
    const auto packetBytes=packet({Kind::Playback,2,1,0},pcm.data());
    size_t sent=3;unsigned attempts=0;
    auto now=t+Ms(499);bool owned=true;
    const auto current=[&]()->std::optional<Clock::time_point>{
        if(!owned)return std::nullopt;
        return now;
    };
    const auto suffix=[&](const uint8_t* data,size_t n)->size_t{
        CHECK(data==packetBytes.data()+3+attempts&&n==packetBytes.size()-3-attempts);
        ++attempts;now=t+Ms(500);return 1;
    };
    CHECK(write_pending_wire(packetBytes,sent,t,current,suffix)&&sent==4);
    CHECK(write_pending_wire(packetBytes,sent,t,current,suffix)&&sent==5);
    now=t+Ms(501);bool timedOut=false;
    try{(void)write_pending_wire(packetBytes,sent,t,current,suffix);}
    catch(const std::runtime_error& e){timedOut=std::string(e.what())=="audio network backpressure timeout";}
    CHECK(timedOut&&attempts==2&&sent==5);
    owned=false;sent=0;
    CHECK(!write_pending_wire(packetBytes,sent,t,current,suffix)&&attempts==2&&sent==0);
    return ok;
}
static void test_render_owner_admission(){
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    const auto t=Clock::time_point{};
    // Each observation can retire independently; fake acquire/release are
    // the same callbacks that wrap native GetBuffer/ReleaseBuffer.
    for(unsigned stopAt=0;stopAt<=3;++stopAt){
        Queue q;q.push(Bytes(2*4,0xab),t);q.push(Bytes(3*4,0xcd),t);
        std::array<uint8_t,4*4> out{};out.fill(0x55);
        unsigned observed=0,acquired=0,released=0;bool silent=false;
        const auto clock=[&]()->std::optional<Clock::time_point>{
            if(observed++==stopAt)return std::nullopt;
            return t+Ms(1);
        };
        bool current=render_current_buffer(q,4,clock,[&](){++acquired;return out.data();},
            [&](bool s){++released;silent=s;});
        CHECK(current==(stopAt==3));
        if(stopAt==0){CHECK(acquired==0&&released==0&&q.empty());continue;}
        CHECK(acquired==1&&released==1&&silent==(stopAt!=3));
        if(stopAt!=3){
            CHECK(q.empty()&&std::all_of(out.begin(),out.end(),[](uint8_t b){return b==0;}));
            // Tentatively copied PCM was never committed at final admission.
            check_ledger(q,5,0,0,5,0);
        }else{
            CHECK(out[0]==0xab&&out[7]==0xab&&out[8]==0xcd&&out.back()==0xcd);
            check_ledger(q,5,4,0,0,1);
        }
    }
    // Current owner can maintain silence without inventing capture data.
    Queue partial;partial.push(Bytes(4,0x71),t);
    std::array<uint8_t,16> out{};out.fill(0x55);
    unsigned releases=0;bool silent=false;
    const auto now=[&]()->std::optional<Clock::time_point>{return t;};
    const auto acquire=[&](){return out.data();};
    const auto release=[&](bool value){++releases;silent=value;};
    CHECK(render_current_buffer(partial,4,now,acquire,release)&&!silent&&releases==1);
    CHECK(out[0]==0x71&&out[3]==0x71&&std::all_of(out.begin()+4,out.end(),[](uint8_t b){return b==0;}));
    CHECK(render_current_buffer(partial,4,now,acquire,release)&&silent&&releases==2);
    // Exact 80ms stale queued PCM is discarded after acquisition.
    partial.push(Bytes(4,0x71),t);
    const auto expired=[&]()->std::optional<Clock::time_point>{return t+Ms(80);};
    CHECK(render_current_buffer(partial,4,expired,acquire,release)&&silent&&releases==3);
    CHECK(partial.frame_ledger().expired==1&&partial.empty());
    // STATUS may expire during the native acquisition or after copying.
    for(unsigned expiredAt=1;expiredAt<=2;++expiredAt){
        Queue q;q.push(Bytes(4,0xcc),t+Ms(2499));
        unsigned observed=0;bool threw=false;const auto before=releases;
        const auto status=[&]()->std::optional<Clock::time_point>{
            const auto at=t+Ms(observed++>=expiredAt?2500:2499);
            if(!status_fresh(t,at))throw std::runtime_error("expired phone STATUS");
            return at;
        };
        try{(void)render_current_buffer(q,4,status,acquire,release);}
        catch(const std::runtime_error&){threw=true;}
        CHECK(threw&&silent&&releases==before+1&&q.empty());
        CHECK(std::all_of(out.begin(),out.end(),[](uint8_t b){return b==0;}));
    }
    // A native acquisition error did not acquire a buffer; a successful
    // acquisition followed by a clock regression must release silently once.
    {
        Queue q;q.push(Bytes(4,0xff),t);
        const auto before=releases;bool threw=false;
        try{(void)render_current_buffer(q,4,now,[]()->uint8_t*{throw std::runtime_error("native acquire failed");},release);}
        catch(const std::runtime_error&){threw=true;}
        CHECK(threw&&releases==before&&q.pending_frames()==1);
        unsigned observed=0;
        const auto rollback=[&]()->std::optional<Clock::time_point>{return t+Ms(observed++?0:1);};
        CHECK(!render_current_buffer(q,4,rollback,acquire,release)&&silent&&releases==before+1&&q.empty());
        check_ledger(q,1,0,0,1,0);
    }
    // Native release error must not trigger a retry or second release.
    Queue q;q.push(Bytes(4,0xff),t);
    const auto before=releases;bool threw=false;
    try{(void)render_current_buffer(q,4,now,acquire,[&](bool s){release(s);throw std::runtime_error("native release failed");});}
    catch(const std::runtime_error&){threw=true;}
    CHECK(threw&&releases==before+1&&!silent&&q.empty());
}
static void test_render_final_age_admission(){
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    const auto t=Clock::time_point{}+Ms(1000);
    const auto all=[](const uint8_t* from,const uint8_t* to,uint8_t value){
        return std::all_of(from,to,[&](uint8_t b){return b==value;});
    };
    unsigned scenarios=0;
    // Reproduce expiry between copy and ReleaseBuffer, including a partial
    // entry already consumed by a preceding native render. A stale copy
    // never consumes fresh following PCM or records it as rendered.
    for(bool partial:{false,true})for(unsigned finalMs:{79u,80u,81u}){
        Queue q;q.push(Bytes((partial?3u:2u)*4,0x71),t);q.push(Bytes(3*4,0x42),t+Ms(2));
        if(partial){std::array<uint8_t,4> old{};CHECK(q.read(old.data(),old.size())==old.size()&&old[0]==0x71);}
        std::array<uint8_t,20> out{};out.fill(0x55);
        unsigned observed=0,released=0;
        bool late=finalMs>=80;
        const auto now=[&]()->std::optional<Clock::time_point>{
            if(observed==2){const auto ledger=q.frame_ledger();CHECK(ledger.depth==5&&ledger.consumed==(partial?1u:0u));}
            return t+Ms(observed++<2?79:finalMs);
        };
        CHECK(render_current_buffer(q,4,now,[&](){return out.data();},[&](bool silent){
            ++released;CHECK(silent==late&&all(out.data()+16,out.data()+20,0x55));
            // No descriptor/ledger traversal between the last fresh owner
            // observation and entering the native ReleaseBuffer callback.
            if(!late)CHECK(q.pending_frames()==5&&q.frame_ledger().consumed==(partial?1u:0u));
            if(late)CHECK(all(out.data(),out.data()+16,0));
            else CHECK(all(out.data(),out.data()+8,0x71)&&all(out.data()+8,out.data()+16,0x42));
        }));
        CHECK(observed==3&&released==1);
        auto ledger=q.frame_ledger();
        CHECK(ledger.exact&&ledger.accepted==5u+(partial?1u:0u)&&ledger.expired==(late?2u:0u)&&
            ledger.consumed==(partial?1u:0u)+(late?0u:4u)&&ledger.depth==(late?3u:1u)&&q.dropped==(late?1u:0u));
        const auto again=[&]()->std::optional<Clock::time_point>{return t+Ms(finalMs);};
        CHECK(render_current_buffer(q,4,again,[&](){return out.data();},[&](bool silent){
            ++released;CHECK(!silent&&all(out.data(),out.data()+(late?12:4),0x42)&&
                all(out.data()+(late?12:4),out.data()+16,0)&&all(out.data()+16,out.data()+20,0x55));
        }));
        ledger=q.frame_ledger();CHECK(released==2&&q.empty()&&ledger.exact&&ledger.accepted==ledger.consumed+ledger.expired);
        ++scenarios;
    }
    // A copied interior entry with a regressed queued timestamp cannot hide
    // stale data behind a fresh front; fail closed and release exactly once.
    {
        Queue q;q.push(Bytes(4,1),t+Ms(10));q.push(Bytes(4,2),t);
        std::array<uint8_t,12> out{};out.fill(0x55);unsigned released=0;bool threw=false;
        try{(void)render_current_buffer(q,2,[&]()->std::optional<Clock::time_point>{return t+Ms(79);},
            [&](){return out.data();},[&](bool silent){++released;CHECK(silent&&all(out.data(),out.data()+8,0));});}
        catch(const std::runtime_error& e){threw=std::string(e.what())=="audio render queue clock regressed";}
        CHECK(threw&&released==1&&all(out.data()+8,out.data()+12,0x55)&&q.empty());
        check_ledger(q,2,0,0,2,0);++scenarios;
    }
    // Do not leak old copied data if ownership is retired/regresses at final
    // admission; the entire uncommitted reservation is cleared, not consumed.
    {
        Queue q;q.push(Bytes(8,3),t);std::array<uint8_t,8> out{};unsigned observed=0,released=0;
        CHECK(!render_current_buffer(q,2,[&]()->std::optional<Clock::time_point>{return t+Ms(observed++<2?79:78);},
            [&](){return out.data();},[&](bool silent){++released;CHECK(silent&&all(out.data(),out.data()+8,0));}));
        CHECK(released==1&&q.empty());check_ledger(q,2,0,0,2,0);++scenarios;
    }
    // One-frame descriptors exercise the full bounded capacity, followed by
    // variable-size writes/reads crossing both the PCM and descriptor rings.
    // Verify exact bytes, inactive tail guards, ledger and zero allocations.
    Queue q;std::array<uint8_t,stereo_frame_bytes*queue_frames+4> out{};
    std::array<uint8_t,max_payload> pcm{};
    unsigned released=0;
    const auto now=[&]()->std::optional<Clock::time_point>{return t+Ms(79);};
    allocation_probe::calls=0;allocation_probe::enabled=true;
    for(size_t i=0;i<queue_frames;++i){const std::array<uint8_t,4> frame{uint8_t(i&255),uint8_t(i>>8),0x42,0x71};q.push_stereo(frame.data(),1,t);}
    CHECK(q.pending_frames()==queue_frames);
    out.fill(0x55);
    CHECK(render_current_buffer(q,queue_frames,now,[&](){return out.data();},[&](bool silent){++released;CHECK(!silent); }));
    for(size_t i=0;i<queue_frames;++i)CHECK(out[4*i]==uint8_t(i&255)&&out[4*i+1]==uint8_t(i>>8)&&out[4*i+2]==0x42&&out[4*i+3]==0x71);
    CHECK(all(out.data()+queue_frames*4,out.data()+queue_frames*4+4,0x55)&&q.empty());
    constexpr size_t cycles=3000;
    size_t accepted=queue_frames;
    for(size_t i=0;i<cycles;++i){
        const size_t first=1+(i*137)%max_frames,second=1+(i*89)%max_frames;
        const auto firstBytes=first*stereo_frame_bytes,secondBytes=second*stereo_frame_bytes;
        for(size_t j=0;j<firstBytes;++j)pcm[j]=static_cast<uint8_t>((i*7+j)%251);
        q.push_stereo(pcm.data(),first,t);
        for(size_t j=0;j<secondBytes;++j)pcm[j]=static_cast<uint8_t>((i*11+j+3)%251);
        q.push_stereo(pcm.data(),second,t+Ms(1));accepted+=first+second;
        const size_t frames=first+second/2,bytes=frames*stereo_frame_bytes;
        out.fill(0x55);
        CHECK(render_current_buffer(q,frames,now,[&](){return out.data();},[&](bool silent){++released;CHECK(!silent);}));
        for(size_t j=0;j<firstBytes;++j)CHECK(out[j]==static_cast<uint8_t>((i*7+j)%251));
        CHECK(std::equal(pcm.data(),pcm.data()+bytes-firstBytes,out.data()+firstBytes)&&all(out.data()+bytes,out.data()+bytes+4,0x55));
        const size_t remain=second-second/2;out.fill(0x55);
        CHECK(render_current_buffer(q,remain+1,now,[&](){return out.data();},[&](bool silent){++released;CHECK(!silent);}));
        CHECK(std::equal(pcm.data()+secondBytes-remain*4,pcm.data()+secondBytes,out.data())&&
            all(out.data()+remain*4,out.data()+remain*4+4,0)&&all(out.data()+remain*4+4,out.data()+remain*4+8,0x55)&&q.empty());
    }
    allocation_probe::enabled=false;
    CHECK(allocation_probe::calls==0&&released==1+2*cycles);
    check_ledger(q,accepted,accepted,0,0,0);
    std::cout<<"VRA1 render final-age admission: "<<scenarios<<" expiry/owner cases, "<<cycles
        <<" ring cycles, full descriptor capacity, allocations="<<allocation_probe::calls<<" PASS\n";
}
static void test_capture_owner_admission(){
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    const auto t=Clock::time_point{};
    std::array<uint8_t,stereo_frame_bytes*(max_frames+2)> pcm{};
    pcm.fill(0x47);
    // All four observation boundaries can retire or expire independently.
    // Native acquire/release and the evidence callback are the production seam.
    for(bool expired:{false,true})for(unsigned stopAt=0;stopAt<4;++stopAt){
        Queue q;q.push(Bytes(2*4,0xab),t);
        unsigned polls=0,probes=0,acquired=0,released=0,observed=0;
        const auto current=[&]()->std::optional<Clock::time_point>{
            if(polls++>=stopAt){if(expired)throw std::runtime_error("phone audio status timeout");return std::nullopt;}
            return t+Ms(1);
        };
        bool done=true,threw=false;
        try{done=capture_current_packets(q,current,[&](){++probes;return 3u;},[&](){++acquired;return NativeCapturePacket{pcm.data(),3};},
            [&](size_t n){CHECK(n==3);++released;},[&](size_t){++observed;});}
        catch(const std::runtime_error&){threw=true;}
        CHECK(threw==expired&&(expired||!done)&&q.empty()&&observed==0);
        CHECK(probes==(stopAt>=1?1u:0u)&&acquired==(stopAt>=2?1u:0u)&&released==acquired);
        check_ledger(q,stopAt==3?5:2,0,0,stopAt==3?5:2,0);
    }
    // Regressing times at any post-probe boundary fail closed, and no new
    // acquisition follows a failed probe-time observation.
    for(unsigned badAt=1;badAt<4;++badAt){
        Queue q;q.push(Bytes(4,1),t);
        unsigned polls=0,got=0,released=0,observed=0;
        const auto current=[&]()->std::optional<Clock::time_point>{return t+Ms(polls++>=badAt?0:1);};
        bool threw=false;
        try{(void)capture_current_packets(q,current,[](){return 1u;},[&](){++got;return NativeCapturePacket{pcm.data(),1};},
            [&](size_t n){CHECK(n==1);++released;},[&](size_t){++observed;});}
        catch(const std::runtime_error& e){threw=std::string(e.what())=="audio capture clock regressed";}
        CHECK(threw&&q.empty()&&got==(badAt>=2?1u:0u)&&released==got&&!observed);
    }
    // A native call cannot reset the original local-age budget. Exact 80ms
    // across acquisition or release prohibits this packet from reaching TX.
    for(bool delayRelease:{false,true})for(unsigned ms:{79u,80u,81u}){
        Queue q;q.push(Bytes(1*4,0xab),t);
        auto now=t;unsigned probes=0,got=0,done=0,observed=0;
        const auto current=[&]()->std::optional<Clock::time_point>{return now;};
        CHECK(capture_current_packets(q,current,[&](){return probes++?0u:2u;},[&](){
            ++got;if(!delayRelease)now+=Ms(ms);return NativeCapturePacket{pcm.data(),2};
        },[&](size_t n){CHECK(n==2);++done;if(delayRelease)now+=Ms(ms);},[&](size_t n){CHECK(n==2);++observed;}));
        CHECK(got==1&&done==1&&observed==1&&probes==2);
        const auto ledger=q.frame_ledger();
        if(ms==79){CHECK(q.pending_frames()==3&&ledger.accepted==3&&ledger.expired==0);CHECK(q.front()->queued==t);}
        else{
            CHECK(q.empty()&&ledger.exact);
            // An unadmitted native return is never counted in accepted/expired;
            // a release-delayed admitted packet expires like ordinary backlog.
            CHECK(ledger.accepted==(delayRelease?3U:1U)&&ledger.expired==ledger.accepted);
        }
    }
    // Probe itself can take the owner past its exact STATUS deadline. It must
    // not borrow a buffer even when GetNextPacketSize reported available data.
    {
        Queue q;q.push(Bytes(4,1),t);auto now=t+Ms(2499);unsigned gets=0,releases=0;
        const auto current=[&]()->std::optional<Clock::time_point>{if(!status_fresh(t,now))throw std::runtime_error("phone STATUS expired");return now;};
        bool threw=false;
        try{(void)capture_current_packets(q,current,[&](){now+=Ms(1);return 1u;},[&](){++gets;return NativeCapturePacket{pcm.data(),1};},
            [&](size_t){++releases;},[](size_t){CHECK(false);});}catch(const std::runtime_error&){threw=true;}
        CHECK(threw&&!gets&&!releases&&q.empty());
    }
    // Native failures never retry release. Acquiring invalid data still owes
    // the original frame count to the release API exactly once.
    for(unsigned failure=0;failure<6;++failure){
        Queue q;q.push(Bytes(4,1),t);unsigned releases=0,observations=0,gets=0;
        const auto current=[&]()->std::optional<Clock::time_point>{return t;};
        bool threw=false;
        try{(void)capture_current_packets(q,current,[&](){if(failure==0)throw std::runtime_error("probe error");return 1u;},[&](){
            ++gets;if(failure==1)throw std::runtime_error("acquire error");
            if(failure==2)return NativeCapturePacket{nullptr,1};
            return NativeCapturePacket{pcm.data(),failure==3?sample_rate+1u:1u};
        },[&](size_t n){++releases;CHECK(n==(failure==3?sample_rate+1u:1u));if(failure==4)throw std::runtime_error("release error");},
        [&](size_t){++observations;throw std::runtime_error("observation error");});}
        catch(const std::runtime_error&){threw=true;}
        CHECK(threw&&q.empty()&&gets==(failure?1u:0u)&&releases==(failure>=2?1u:0u)&&observations==(failure==5?1u:0u));
    }
    // Bounded pump handles one original native packet split into multiple
    // queue entries, plus packet-limit and native SILENT flags. No new heap
    // allocation and no access through a null silent-data pointer.
    {
        Queue q;unsigned probes=0,got=0,released=0,observed=0;
        const auto current=[&]()->std::optional<Clock::time_point>{return t;};
        allocation_probe::calls=0;allocation_probe::enabled=true;
        const bool ok=capture_current_packets(q,current,[&](){++probes;return 481u;},[&](){++got;return NativeCapturePacket{nullptr,481,true};},
            [&](size_t n){CHECK(n==481);++released;},[&](size_t n){CHECK(n==481);++observed;});
        allocation_probe::enabled=false;
        CHECK(ok&&probes==capture_packet_budget&&got==probes&&released==got&&observed==got&&allocation_probe::calls==0);
        const auto ledger=q.frame_ledger();
        CHECK(ledger.accepted==capture_packet_budget*481&&ledger.exact&&ledger.overflow==ledger.accepted-ledger.depth&&ledger.depth<=queue_frames);
        const auto zero=q.pop();CHECK(!zero.empty()&&std::all_of(zero.begin(),zero.end(),[](uint8_t b){return b==0;}));
    }
    // The discontinuity drops only uncommitted queue data. A prior partial
    // TCP write owns its exact bytes and sequence, independent of the pump.
    {
        Queue q;q.push(Bytes(4,0xcc),t);q.push(Bytes(4,0xaa),t);Sequence seq;
        const auto current=[&]()->std::optional<Clock::time_point>{return t;};
        auto pending=write_first_playback(q,seq,current,[](Clock::time_point){return false;},[](const uint8_t*,size_t){return size_t{3};});
        CHECK(pending.state==FirstPlaybackWrite::State::Partial&&seq.next()==1);
        const Bytes wire(pending.wire.begin(),pending.wire.end());unsigned n=0;
        CHECK(capture_current_packets(q,current,[&](){return n++?0u:482u;},[&](){return NativeCapturePacket{pcm.data(),482,false,true};},
            [](size_t original){CHECK(original==482);},[](size_t original){CHECK(original==482);}));
        CHECK(q.pending_frames()==482&&q.frame_ledger().cleared==1&&seq.next()==1);
        CHECK(Bytes(pending.wire.begin(),pending.wire.end())==wire&&pending.sent==3&&wire.back()==0xcc);
        auto first=q.pop(),last=q.pop();CHECK(first.size()==480*4&&last.size()==2*4&&first.front()==0x47&&last.back()==0x47&&q.empty());
        check_ledger(q,484,483,0,1,0);
    }
}
int main(){
    if(!test_wire_completion())return 1;
    test_render_owner_admission();test_render_final_age_admission();test_capture_owner_admission();
    test_status_freshness();test_local_queue_age();test_playback_first_byte_admission();
    test_frame_ledger();
    test_queue_model();
    test_fixed_queue_boundary();
    test_allocation_free_pcm_and_wire();
    std::array<uint8_t,max_payload> pcm{};pcm[0]=0x5a;pcm.back()=0x9c;
    auto a=packet({Kind::Playback,2,480,0},pcm.data());
    auto b=packet({Kind::Status,1,0,3});
    CHECK(a.size()==1932&&b.size()==12);
    CHECK(a[0]=='V'&&a[4]==1&&a[5]==2&&a[6]==0xe0&&a[7]==1);
    a.insert(a.end(),b.begin(),b.end());
    Decoder d;int frames=0;
    for(auto byte:a)d.feed(&byte,1,[&](Header h,const uint8_t* payload,size_t n){
        if(frames++==0){CHECK(h.kind==Kind::Playback&&n==1920&&payload[0]==0x5a&&payload[n-1]==0x9c);}
        else {CHECK(h.kind==Kind::Status&&h.seq==3&&h.channels==1&&n==0);}
    });
    CHECK(frames==2&&!d.incomplete());
    for(auto h:{Header{Kind::Playback,1,480,0},Header{Kind::Mic,3,480,0},Header{Kind::Mic,1,481,0},
        Header{Kind::Status,0,0,2},Header{Kind::Status,1,0,1},Header{Kind::Desired,0,1,3},Header{Kind::Desired,0,0,4}}){
        bool rejected=false;try{(void)encode(h);}catch(const std::runtime_error&){rejected=true;}CHECK(rejected);
    }
    Sequence seq;seq.accept(0);seq.accept(1);bool bad=false;try{seq.accept(3);}catch(const std::runtime_error&){bad=true;}CHECK(bad);
    CHECK(valid_token("0123456789abcdef0123456789abcdef")&&!valid_token("ABC"));
    Queue q;
    for(unsigned i=0;i<100;++i)q.push(Bytes(24*4,static_cast<uint8_t>(i)));
    CHECK(q.pending_frames()==2400&&q.dropped==0);
    for(unsigned i=0;i<10;++i)q.push(Bytes(48*4,0xaa));
    CHECK(q.pending_frames()==queue_frames&&q.dropped==0);
    std::array<uint8_t,40> partial{};
    const auto readCount=q.read(partial.data(),partial.size());CHECK(readCount==partial.size()&&q.pending_frames()==2870);
    q.push(Bytes(24*4,0xbb)); // exactly 14 unconsumed frames removed
    CHECK(q.pending_frames()==queue_frames&&q.dropped==1);
    auto latest=q.pop();CHECK(latest.size()==96&&latest.front()==1);
    q.clear();CHECK(q.empty()&&q.pending_frames()==0);
    for(unsigned i=0;i<7;++i)q.push(Bytes(max_payload,static_cast<uint8_t>(i)));
    const auto droppedFront=q.pop();CHECK(!droppedFront.empty()&&droppedFront.front()==1&&q.pending_frames()==queue_frames-max_frames);
    // Exercise the same first-byte writer as the real bridge. A partial
    // header commits the exact serialized suffix; clearing the queue,
    // a due CONTROL and eventual PCM expiry cannot revoke prior TCP bytes.
    using Clock=std::chrono::steady_clock;using Ms=std::chrono::milliseconds;
    Queue pending;Sequence outgoing, receiver;Decoder wire;
    const auto queueNow=Clock::time_point{};
    const auto clock=[&]()->std::optional<Clock::time_point>{return queueNow;};
    const auto not_due=[](Clock::time_point){return false;};
    for(unsigned i=0;i<7;++i)pending.push(Bytes(max_payload,static_cast<uint8_t>(i)),queueNow);
    CHECK(pending.dropped==1&&pending.pending_frames()==queue_frames);
    Bytes serialized;
    const auto partial_send=[&](const uint8_t* data,size_t n)->size_t{
        CHECK(n==header_bytes+max_payload);
        serialized.assign(data,data+3);return 3;
    };
    auto first=write_first_playback(pending,outgoing,clock,not_due,partial_send);
    CHECK(first.state==FirstPlaybackWrite::State::Partial&&first.frames==max_frames&&first.sent==3&&outgoing.next()==1);
    CHECK(first.wire.size()==header_bytes+max_payload&&pending.frame_ledger().consumed==max_frames);
    CHECK(pending_wire_fresh(first.admitted,queueNow+Ms(499))&&pending_wire_fresh(first.admitted,queueNow+Ms(500)));
    CHECK(!pending_wire_fresh(first.admitted,queueNow+Ms(501))&&!pending_wire_fresh(first.admitted,queueNow-Ms(1)));
    CHECK(!pending_wire_fresh(Clock::time_point::min(),Clock::time_point::max()));
    CHECK(pending_wire_fresh(Clock::time_point::max()-Ms(500),Clock::time_point::max()));
    pending.clear(); // the committed wire suffix remains authoritative
    CHECK(pending.empty()&&outgoing.next()==1);
    serialized.insert(serialized.end(),first.wire.begin()+static_cast<std::ptrdiff_t>(first.sent),first.wire.end());
    // CONTROL can only begin after that exact suffix (separate sequence).
    const auto control=packet({Kind::Desired,0,0,3});
    serialized.insert(serialized.end(),control.begin(),control.end());
    const auto full_send=[&](const uint8_t* data,size_t n){serialized.insert(serialized.end(),data,data+n);return n;};
    CHECK(write_first_playback(pending,outgoing,clock,not_due,full_send).state==FirstPlaybackWrite::State::Empty);
    pending.push(Bytes(24*4,0xab),queueNow);pending.push(Bytes(48*4,0xcd),queueNow);
    auto second=write_first_playback(pending,outgoing,clock,not_due,full_send);
    CHECK(second.state==FirstPlaybackWrite::State::Complete&&second.frames==24);
    auto third=write_first_playback(pending,outgoing,clock,not_due,full_send);
    CHECK(third.state==FirstPlaybackWrite::State::Complete&&third.frames==48&&pending.empty());
    unsigned decoded=0,controls=0;
    for(auto byte:serialized)wire.feed(&byte,1,[&](Header h,const uint8_t* payload,size_t n){
        if(h.kind==Kind::Desired){CHECK(decoded==1&&controls==0&&h.seq==3&&n==0);++controls;return;}
        CHECK(decoded<3&&h.kind==Kind::Playback&&h.channels==2&&h.seq==decoded);
        receiver.accept(h.seq);
        const uint8_t expected[]={1,0xab,0xcd};const uint16_t frames[]={max_frames,24,48};
        CHECK(h.frames==frames[decoded]&&n==size_t(frames[decoded])*stereo_frame_bytes);
        CHECK(std::all_of(payload,payload+n,[&](uint8_t sample){return sample==expected[decoded];}));
        ++decoded;
    });
    const auto next=outgoing.take();CHECK(decoded==3&&controls==1&&!wire.incomplete()&&next==3);
    CHECK(valid_endpoint_id("{A}")&&!valid_endpoint_id("-A")&&!valid_endpoint_id("bad\tID")&&!valid_endpoint_id("bad\x7f"));
    std::wstring name=L"Head\x0001\x007f\x0085 phones";
    sanitize_endpoint_name(name);CHECK(name==L"Head    phones"&&nonblank_endpoint_name(name));
    std::wstring blank=L"\t\x0085\x3000";sanitize_endpoint_name(blank);CHECK(!nonblank_endpoint_name(blank));
    static_assert(heartbeat_timeout_ms==12000&&endpoint_limit==128&&endpoint_list_bytes==65536);
    Queue offset;offset.push(Bytes(24*4,7));std::array<uint8_t,8> prefix{};
    const auto consumed=offset.read(prefix.data(),prefix.size());CHECK(consumed==8);const auto rest=offset.pop();CHECK(rest.size()==88&&rest.front()==7&&offset.empty());
    CHECK(!valid_token("")&&!valid_token(std::string(31,'a'))&&!valid_token(std::string(33,'a'))&&!valid_token(std::string(32,'A'))&&!valid_token(std::string(32,'g')));
    CHECK(valid_token(std::string(32,'f')));
    for(auto header:{Header{Kind::Mic,1,1,0},Header{Kind::Mic,2,480,9},Header{Kind::Desired,0,0,3}}){
        const auto bytes=encode(header);const auto roundtrip=decode(bytes.data());CHECK(roundtrip.kind==header.kind&&roundtrip.frames==header.frames&&roundtrip.channels==header.channels&&roundtrip.seq==header.seq);
    }
    auto badMagic=encode({Kind::Desired,0,0,0});badMagic[0]='X';bool badDecode=false;
    try{(void)decode(badMagic.data());}catch(const std::runtime_error&){badDecode=true;}CHECK(badDecode);
    Decoder partialDecoder;const auto header=encode({Kind::Mic,1,1,0});unsigned callbacks=0;
    partialDecoder.feed(header.data(),header.size(),[&](Header,const uint8_t*,size_t){++callbacks;});CHECK(partialDecoder.incomplete()&&callbacks==0);
    const uint8_t samples[]={1,2};partialDecoder.feed(samples,sizeof(samples),[&](Header h,const uint8_t* payload,size_t n){CHECK(h.kind==Kind::Mic&&n==2&&payload[1]==2);++callbacks;});CHECK(callbacks==1&&!partialDecoder.incomplete());
    std::cout<<"VRA1 protocol split/combined/invalid/sequence PASS\n";
}
