#include "dovi_bridge.h"

#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
void require(bool cond, const char* msg) {
    if (!cond) {
        std::cerr << "FAIL: " << msg << "\n";
        std::abort();
    }
}

template <class Fn>
void require_throws(Fn&& fn, const char* msg) {
    bool threw = false;
    try {
        fn();
    } catch (const std::exception&) {
        threw = true;
    }
    require(threw, msg);
}

void append_nal(std::vector<char>& out, unsigned type, const std::vector<uint8_t>& rbsp,
                bool longStart = true, unsigned temporalIdPlus1 = 1) {
    out.push_back(0);
    out.push_back(0);
    if (longStart) out.push_back(0);
    out.push_back(1);
    out.push_back(static_cast<char>((type & 63u) << 1));
    out.push_back(static_cast<char>(temporalIdPlus1 & 7u));
    for (uint8_t b : rbsp) out.push_back(static_cast<char>(b));
}

vrfusion_native::DoviRpu::Result make_valid_rpu() {
    vrfusion_native::DoviRpu::Result rpu{};
    const uint8_t bytes[] = {0x00, 0x00, 0x00, 0x01, 0x7c, 0x01, 0x19, 0x80, 0x42};
    static_assert(sizeof(bytes) <= sizeof(rpu.bytes));
    for (size_t i = 0; i < sizeof(bytes); ++i) rpu.bytes[i] = bytes[i];
    rpu.count = static_cast<uint32_t>(sizeof(bytes));
    return rpu;
}

std::vector<char> make_idr_au() {
    std::vector<char> au;
    append_nal(au, 35, {0x10});       // AUD
    append_nal(au, 32, {0x01});       // VPS
    append_nal(au, 33, {0x01});       // SPS
    append_nal(au, 34, {0x01});       // PPS
    append_nal(au, 19, {0x80, 0x01}); // IDR_W_RADL, first_slice_segment_in_pic_flag=1
    return au;
}

std::vector<char> make_p_au() {
    std::vector<char> au;
    append_nal(au, 35, {0x50});       // AUD
    append_nal(au, 1, {0x80, 0x01});  // TRAIL_R, first_slice_segment_in_pic_flag=1
    return au;
}

void test_config_and_hex() {
    using namespace vrfusion_native;

    // Invalid FPS / bitrate / non-finite boundaries.
    const double nan = std::numeric_limits<double>::quiet_NaN();
    const double inf = std::numeric_limits<double>::infinity();
    require_throws([&]() { (void)DoviP81Config(0.99, 20); }, "fps < 1 rejected");
    require_throws([&]() { (void)DoviP81Config(120.01, 20); }, "fps > 120 rejected");
    require_throws([&]() { (void)DoviP81Config(nan, 20); }, "NaN fps rejected");
    require_throws([&]() { (void)DoviP81Config(inf, 20); }, "Inf fps rejected");
    require_throws([&]() { (void)DoviP81Config(60.0, 4); }, "bitrate < 5 rejected");
    require_throws([&]() { (void)DoviP81Config(60.0, 151); }, "bitrate > 150 rejected");

    // 2160x1080 @ 60 fps = 139,968,000 pps -> first table entry >= 2160 wide & >= pps is index 5 (level 6, 130 Mbps high tier).
    const auto cfg60 = DoviP81Config(60.0, 69);
    require(cfg60.level == 6, "2160x1080@60fps 69Mbps -> level 6");
    require(cfg60.record[0] == 1 && cfg60.record[1] == 0, "record version 1.0");
    require(cfg60.record[2] == 0x10 && cfg60.record[3] == 0x35, "profile=8 level=6 rpu=1 el=0 bl=1");
    require(cfg60.record[4] == 0x10, "HDR10-compatible P8.1 signal compat");
    for (size_t i = 5; i < cfg60.record.size(); ++i) {
        require(cfg60.record[i] == 0, "reserved record bytes zero");
    }
    const std::string hex = DoviRecordHex(cfg60);
    require(hex.size() == 48, "24-byte hex length");
    require(hex.substr(0, 10) == "0100103510", "hex prefix exact");

    // 130 Mbps high tier allows CBR 129 (+1 overhead = 130), promotes 130 (+1 = 131) to level 10 (240 Mbps).
    require(DoviP81Config(60.0, 129).level == 6, "129+1 fits level 6 high tier");
    require(DoviP81Config(60.0, 130).level == 10, "130+1 escalates to level 10");

    // 2160x1080 @ 120 fps = 279,936,000 pps -> index 7 (level 8, 130 Mbps high tier).
    require(DoviP81Config(120.0, 50).level == 8, "2160x1080@120fps 50Mbps -> level 8");
    require(DoviP81Config(120.0, 150).level == 10, "2160x1080@120fps 150Mbps -> level 10");
}

void test_append_validation() {
    using vrfusion_native::DoviRpu;
    const auto rpu = make_valid_rpu();

    // Valid IDR AU with requireIdr=true and valid P AU with requireIdr=false.
    {
        auto idr = make_idr_au();
        const size_t base = idr.size();
        DoviRpu::Append(idr, rpu, true);
        require(idr.size() == base + rpu.count, "IDR append exact size");
        for (uint32_t i = 0; i < rpu.count; ++i) {
            require(static_cast<uint8_t>(idr[base + i]) == rpu.bytes[i], "IDR appended byte exact");
        }
    }
    {
        auto p = make_p_au();
        const size_t base = p.size();
        DoviRpu::Append(p, rpu, false);
        require(p.size() == base + rpu.count, "P append exact size");
    }

    // Non-IDR rejected when requireIdr=true (packet unchanged).
    {
        auto p = make_p_au();
        const auto snapshot = p;
        require_throws([&]() { DoviRpu::Append(p, rpu, true); }, "P rejected on requireIdr");
        require(p == snapshot, "packet unchanged on requireIdr rejection");
    }

    // Missing AUD rejected.
    {
        std::vector<char> noAud;
        append_nal(noAud, 32, {0x01});
        append_nal(noAud, 33, {0x01});
        append_nal(noAud, 34, {0x01});
        append_nal(noAud, 19, {0x80, 0x01});
        require_throws([&]() { DoviRpu::Append(noAud, rpu, true); }, "missing AUD rejected");
    }

    // Duplicate AUD and misplaced AUD after VCL rejected.
    {
        auto dupAud = make_idr_au();
        std::vector<char> secondAud;
        append_nal(secondAud, 35, {0x10});
        dupAud.insert(dupAud.begin(), secondAud.begin(), secondAud.end());
        require_throws([&]() { DoviRpu::Append(dupAud, rpu, true); }, "duplicate AUD rejected");
    }
    {
        auto lateAud = make_p_au();
        append_nal(lateAud, 35, {0x50});
        require_throws([&]() { DoviRpu::Append(lateAud, rpu, false); }, "late AUD rejected");
    }

    // Existing RPU (62) or EL (63) rejected.
    for (unsigned forbidden : {62u, 63u}) {
        auto existing = make_p_au();
        append_nal(existing, forbidden, {0x01, 0x02});
        require_throws([&]() { DoviRpu::Append(existing, rpu, false); }, "existing RPU/EL rejected");
    }

    // EOS (36) / EOB (37), both bare 2-byte NAL and with Annex-B trailing zero byte, rejected.
    for (unsigned term : {36u, 37u}) {
        auto bare = make_idr_au();
        append_nal(bare, term, {});
        const auto bareSnap = bare;
        require_throws([&]() { DoviRpu::Append(bare, rpu, true); }, "bare EOS/EOB rejected");
        require(bare == bareSnap, "packet unchanged on bare EOS/EOB rejection");

        auto padded = make_idr_au();
        append_nal(padded, term, {0x00});
        const auto padSnap = padded;
        require_throws([&]() { DoviRpu::Append(padded, rpu, true); }, "zero-padded EOS/EOB rejected");
        require(padded == padSnap, "packet unchanged on zero-padded EOS/EOB rejection");
    }

    // Malformed RPU inputs rejected without mutating packet.
    {
        auto bad = make_valid_rpu();
        bad.bytes[4] = 0x7e; // type 63, not 62
        auto p = make_p_au();
        const auto snap = p;
        require_throws([&]() { DoviRpu::Append(p, bad, false); }, "wrong RPU NAL type rejected");
        require(p == snap, "packet unchanged on bad RPU type");
    }
    {
        auto embedded = make_valid_rpu();
        embedded.bytes[6] = 0x00;
        embedded.bytes[7] = 0x00;
        embedded.bytes[8] = 0x01;
        auto p = make_p_au();
        require_throws([&]() { DoviRpu::Append(p, embedded, false); }, "embedded start code in RPU rejected");
    }
    {
        auto tooShort = make_valid_rpu();
        tooShort.count = 7;
        auto p = make_p_au();
        require_throws([&]() { DoviRpu::Append(p, tooShort, false); }, "short RPU rejected");
    }
    {
        auto tooLong = make_valid_rpu();
        tooLong.count = VRFUSION_DOVI_MAX_NAL_BYTES + 1;
        auto p = make_p_au();
        require_throws([&]() { DoviRpu::Append(p, tooLong, false); }, "oversized RPU rejected");
    }
}
} // namespace

int main() {
    test_config_and_hex();
    test_append_validation();
    std::cout << "DOVI_BRIDGE_PASS\n";
    return 0;
}
