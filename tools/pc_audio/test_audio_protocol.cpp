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
    CHECK(s.overflow==overflow&&s.cleared==cleared&&s.depth==depth);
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
int main(){
    test_frame_ledger();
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
    for(unsigned i=0;i<7;++i)pending.push(Bytes(max_payload,static_cast<uint8_t>(i)));
    CHECK(pending.dropped==1&&pending.pending_frames()==queue_frames);
    uint16_t sending_frames=0;
    auto first=take_playback_packet(pending,outgoing,sending_frames);
    CHECK(sending_frames==max_frames&&first.size()==header_bytes+max_payload);
    pending.clear(); // the already-serialized partial send remains authoritative
    const auto emptyPacket=take_playback_packet(pending,outgoing,sending_frames);CHECK(emptyPacket.empty()&&sending_frames==0);
    pending.push(Bytes(24*4,0xab));pending.push(Bytes(48*4,0xcd));
    auto second=take_playback_packet(pending,outgoing,sending_frames);
    CHECK(sending_frames==24);
    auto third=take_playback_packet(pending,outgoing,sending_frames);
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
