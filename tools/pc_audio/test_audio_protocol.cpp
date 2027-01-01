#include "audio_protocol.h"
#include <algorithm>
#include <cstdlib>
#define CHECK(x) do { if(!(x)){std::cerr<<"CHECK failed at line "<<__LINE__<<": " #x "\n";std::abort();} } while(false)
#include <iostream>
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
    Queue tx;Sequence seq;uint16_t frames=99;
    tx.push(Bytes(48*4,5),t);CHECK(take_playback_packet(tx,seq,frames,t+Ms(80)).empty()&&frames==0);
    tx.push(Bytes(24*4,6),t+Ms(80));auto fresh=take_playback_packet(tx,seq,frames,t+Ms(81));
    Decoder wire;unsigned seen=0;wire.feed(fresh.data(),fresh.size(),[&](Header h,const uint8_t* payload,size_t n){
        CHECK(h.seq==0&&h.frames==24&&n==24*4&&payload[0]==6);++seen;
    });CHECK(seen==1&&seq.take()==1);
}
int main(){
    test_status_freshness();test_local_queue_age();
    test_frame_ledger();
    test_queue_model();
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
    // Exercise the same pending-packet factory as the real bridge. Pop seven
    // queued frames into a six-frame capacity, then clear before building the
    // next packet. Neither discard nor an empty poll consumes a sequence.
    Queue pending;Sequence outgoing, receiver;Decoder wire;
    const auto queueNow=std::chrono::steady_clock::time_point{};
    for(unsigned i=0;i<7;++i)pending.push(Bytes(max_payload,static_cast<uint8_t>(i)),queueNow);
    CHECK(pending.dropped==1&&pending.pending_frames()==queue_frames);
    uint16_t sending_frames=0;
    auto first=take_playback_packet(pending,outgoing,sending_frames,queueNow);
    CHECK(sending_frames==max_frames&&first.size()==header_bytes+max_payload);
    pending.clear(); // the already-serialized partial send remains authoritative
    const auto emptyPacket=take_playback_packet(pending,outgoing,sending_frames,queueNow);CHECK(emptyPacket.empty()&&sending_frames==0);
    pending.push(Bytes(24*4,0xab),queueNow);pending.push(Bytes(48*4,0xcd),queueNow);
    auto second=take_playback_packet(pending,outgoing,sending_frames,queueNow);
    CHECK(sending_frames==24);
    auto third=take_playback_packet(pending,outgoing,sending_frames,queueNow);
    CHECK(sending_frames==48&&pending.empty());
    first.insert(first.end(),second.begin(),second.end());
    first.insert(first.end(),third.begin(),third.end());
    unsigned decoded=0;
    for(auto byte:first)wire.feed(&byte,1,[&](Header h,const uint8_t* payload,size_t n){
        CHECK(decoded<3&&h.kind==Kind::Playback&&h.channels==2&&h.seq==decoded);
        receiver.accept(h.seq);
        const uint8_t expected[]={1,0xab,0xcd};const uint16_t frames[]={max_frames,24,48};
        CHECK(h.frames==frames[decoded]&&n==size_t(frames[decoded])*stereo_frame_bytes);
        CHECK(std::all_of(payload,payload+n,[&](uint8_t sample){return sample==expected[decoded];}));
        ++decoded;
    });
    const auto next=outgoing.take();CHECK(decoded==3&&!wire.incomplete()&&next==3);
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
