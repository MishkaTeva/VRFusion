#include "audio_clock_evidence.h"
#include <cstdio>
#include <cstdlib>
#include <locale>
#include <sstream>

using namespace vraudio::clock_evidence;
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr,"line %d: %s\n",__LINE__,#x); std::abort(); } } while(false)

static CapturePacket packet(uint64_t frame, uint64_t time) {
    return {{1,2},S_OK,32,0,frame,{time},44100};
}
static RenderPoint render(uint64_t pos, uint64_t time) {
    return {{1,2},S_OK,S_OK,pos,{time},192000};
}
static void capture_checks() {
    Observer o;
    CHECK(!o.observe(packet(0,100)));
    auto silent = packet(32,7300);
    silent.flags = AUDCLNT_BUFFERFLAGS_SILENT;
    const auto d = o.observe(silent);
    CHECK(d && d->advanced == 32 && d->elapsed_100ns == 7200);
    CHECK(d->direction == Direction::LoopbackCapture && d->unit == Unit::StreamFrames);
    CHECK(d->units_per_second == 44100 && d->owner.stream == 1 && d->owner.route == 2);
    const auto rejects = [](CapturePacket bad) {
        Observer obs;
        CHECK(!obs.observe(packet(0,100)));
        CHECK(!obs.observe(bad));
        CHECK(!obs.observe(packet(64,300)));
        CHECK(obs.observe(packet(96,400)));
    };
    auto p = packet(32,200);
    p.flags = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY; rejects(p);
    p.flags = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR | AUDCLNT_BUFFERFLAGS_SILENT; rejects(p);
    p.flags = 0; p.buffer_status = AUDCLNT_S_BUFFER_EMPTY; rejects(p);
    p.buffer_status = E_FAIL; rejects(p);
    p.buffer_status = S_OK; p.packet_frames = 0; rejects(p);
    p = packet(32,200); p.stream_frames_per_second = 0; rejects(p);
    p = packet(32,200); p.owner.stream = 0; rejects(p);
    p = packet(32,200); p.owner.route = 0; rejects(p);
}
static void render_checks() {
    Observer o;
    CHECK(!o.observe(render(0,100)));
    CHECK(!o.observe(render(0,100)));
    CHECK(!o.observe(render(0,200)));
    const auto d = o.observe(render(8,310));
    CHECK(d && d->advanced == 8 && d->elapsed_100ns == 110);
    CHECK(d->direction == Direction::MicRender && d->unit == Unit::AudioClockUnits);
    CHECK(d->units_per_second == 192000);
    const auto rejects = [](RenderPoint bad) {
        Observer obs;
        CHECK(!obs.observe(render(8,100)));
        CHECK(!obs.observe(bad));
        CHECK(!obs.observe(render(24,300)));
        CHECK(obs.observe(render(32,400)));
    };
    auto p = render(16,200);
    p.position_status = S_FALSE; rejects(p);
    p.position_status = E_FAIL; rejects(p);
    p.position_status = S_OK; p.frequency_status = S_FALSE; rejects(p);
    p.frequency_status = E_FAIL; rejects(p);
    p = render(16,200); p.units_per_second = 0; rejects(p);
    rejects(render(7,200)); rejects(render(16,99)); rejects(render(16,100));
    rejects(render(0,0));
    o.reset();
    CHECK(!o.observe(render(9,320)));
    const auto large = o.observe(render(UINT64_MAX,UINT64_MAX));
    CHECK(large && large->advanced == UINT64_MAX-9 && large->elapsed_100ns == UINT64_MAX-320);
    CHECK(!o.observe(render(0,0)));
}
static void domain_checks() {
    Observer tx,rx;
    CHECK(!tx.observe(packet(0,100)));
    CHECK(!rx.observe(render(0,100)));
    auto p = packet(32,200);
    p.owner.route = 3; CHECK(!tx.observe(p));
    CHECK(rx.observe(render(8,200)));
    p.first_frame += 32; p.time.value += 100; CHECK(tx.observe(p));
    p.owner.stream = 2;
    p.first_frame += 32; p.time.value += 100; CHECK(!tx.observe(p));
    p.stream_frames_per_second = 192000;
    p.first_frame += 32; p.time.value += 100; CHECK(!tx.observe(p));
    auto r = render(256,600);
    r.owner = p.owner;
    CHECK(!tx.observe(r)); // same frequency and tokens, different source and unit
    r.position += 8; r.time.value += 100; CHECK(tx.observe(r));
    r.units_per_second = 96000;
    r.position += 8; r.time.value += 100; CHECK(!tx.observe(r));
}
static void aggregate_checks() {
    CaptureAggregate a,b;
    auto p=packet(0,100);p.packet_frames=1000; // original packet, not split chunks
    a.observe(p);CHECK(a.counts().packets==1&&a.counts().no_delta==1);
    a.observe(packet(1000,200));CHECK(a.counts().pairs==1);
    a.observe(packet(1000,200));CHECK(a.counts().no_delta==2);
    a.observe(packet(999,201));CHECK(a.counts().no_delta==3); // rollback, no rate claim
    p=packet(1100,300);p.flags=AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR;a.observe(p);
    p.flags=AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY;a.observe(p);
    p.flags=0;p.buffer_status=E_FAIL;a.observe(p);
    CHECK(a.counts().unusable==3);
    p=packet(1200,400);p.packet_frames=0;a.observe(p);
    CHECK(a.counts().packets==7); // empty does not count
    a.observe(packet(1232,500));CHECK(a.counts().no_delta==4);
    p=packet(1264,600);p.flags=AUDCLNT_BUFFERFLAGS_SILENT;a.observe(p);
    const auto& c=a.counts();
    CHECK(c.packets==9&&c.pairs==2&&c.unusable==3&&c.no_delta==4&&c.exact);
    b.observe(packet(1232,500));CHECK(b.counts().packets==1&&b.counts().pairs==0);
    CaptureCounts saturated{UINT64_MAX-1,UINT64_MAX-1,0,0,true};
    saturated.add(CaptureCounts::Kind::NoDelta);
    CHECK(saturated.packets==UINT64_MAX&&saturated.no_delta==1&&saturated.exact);
    saturated.add(CaptureCounts::Kind::Unusable);
    CHECK(!saturated.exact&&saturated.unusable==0&&saturated.packets==UINT64_MAX);
}
static void report_checks() {
    std::ostringstream out;
    // Even an oddly configured stream must carry canonical ASCII decimals.
    struct Grouped final : std::numpunct<char> {
        char do_thousands_sep() const override { return '.'; }
        std::string do_grouping() const override { return "\3"; }
    };
    out.imbue(std::locale(std::locale::classic(),new Grouped));
    out << std::hex << std::showbase << std::boolalpha;
    out.fill('*'); out.width(9);
    const auto flags=out.flags();
    const auto locale=out.getloc();
    write_timed_capture_report(out,0,CaptureCounts{});
    write_timed_capture_report(out,1234567,CaptureCounts{10,6,1,3,true});
    write_timed_capture_report(out,UINT64_MAX,CaptureCounts{UINT64_MAX,UINT64_MAX-2,1,1,false});
    CHECK(out.str()=="VRAUDIO_CAPTURE_CLOCK_TIMED_V1 0 0 0 0 0 1\n"
        "VRAUDIO_CAPTURE_CLOCK_TIMED_V1 1234567 10 6 1 3 1\n"
        "VRAUDIO_CAPTURE_CLOCK_TIMED_V1 18446744073709551615 18446744073709551615 18446744073709551613 1 1 0\n");
    CHECK(out.flags()==flags&&out.getloc()==locale&&out.fill()=='*'&&out.width()==9);
    out.str("");out.clear();
    // Age reports share the already-sampled source tick, not time at
    // formatter/pipe completion. Canonical decimal framing survives a
    // stream with hex, grouping, showbase, boolalpha and nonzero width.
    const uint64_t sampled=1234567;
    write_timed_age_report(out,sampled,0,0,true);
    write_timed_age_report(out,sampled+1,12,34,true);
    write_timed_age_report(out,UINT64_MAX,UINT64_MAX,UINT64_MAX,false);
    CHECK(out.str()=="VRAUDIO_AGE_V1 1234567 0 0 1 END_AGE\n"
        "VRAUDIO_AGE_V1 1234568 12 34 1 END_AGE\n"
        "VRAUDIO_AGE_V1 18446744073709551615 18446744073709551615 18446744073709551615 0 END_AGE\n");
    CHECK(out.flags()==flags&&out.getloc()==locale&&out.fill()=='*'&&out.width()==9);
}
static void render_aggregate_checks() {
    RenderAggregate a,b;
    a.observe(render(0,100));a.observe(render(8,200));
    a.observe(render(8,250));
    auto failure=render(16,300);failure.position_status=S_FALSE;a.observe(failure);
    a.observe(render(24,400));a.observe(render(32,500));
    auto changed=render(40,600);changed.units_per_second=96000;a.observe(changed);
    CHECK(a.counts().packets==7&&a.counts().pairs==2&&a.counts().unusable==1&&a.counts().no_delta==4);
    b.observe(render(32,500));CHECK(b.counts().pairs==0);
    std::ostringstream out;
    out<<std::hex<<std::showbase<<std::boolalpha;
    write_render_report(out,a.counts());
    a.reset();a.observe(render(48,700));
    CHECK(a.counts().packets==1&&a.counts().pairs==0&&a.counts().no_delta==1);
    write_render_report(out,a.counts());
    write_render_report(out,CaptureCounts{UINT64_MAX,UINT64_MAX-2,1,1,false});
    CHECK(out.str()=="VRAUDIO_RENDER_CLOCK_V1 7 2 1 4 1\n"
        "VRAUDIO_RENDER_CLOCK_V1 1 0 0 1 1\n"
        "VRAUDIO_RENDER_CLOCK_V1 18446744073709551615 18446744073709551613 1 1 0\n");
}
int main() {
    aggregate_checks();
    report_checks();
    capture_checks();
    render_checks();
    domain_checks();
    render_aggregate_checks();
    std::puts("native audio clock evidence PASS");
}
