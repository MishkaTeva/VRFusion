// CPU only: production CLI, encode/validate, bounded send loop, CBR and GOP recovery.
// No NVENC DLL, D3D device, shared producer, socket, sleep or remote receiver.
#define wmain unused_consumer_wmain
#include "consumer.cpp"
#undef wmain
#include <cassert>
#include <sstream>

namespace {
Args arguments(std::initializer_list<const wchar_t*> extra) {
    std::vector<std::wstring> values{L"consumer", L"--host", L"fixture.invalid",
                                      L"--stop-file", L"pressure-fixture-unused.stop"};
    for (const auto* v : extra) values.emplace_back(v);
    std::vector<wchar_t*> argv;
    for (auto& v : values) argv.push_back(v.data());
    return parse(static_cast<int>(argv.size()),argv.data());
}

void checkCli() {
    assert(!arguments({}).pressureBitrate);
    assert(arguments({L"--experimental-pressure-bitrate", L"5", L"--bitrate", L"6"}).pressureBitrate == 5);
    const auto reject = [](std::initializer_list<const wchar_t*> options) {
        try { (void)arguments(options); }
        catch (const std::invalid_argument&) { return; }
        assert(false && "unexpected pressure CLI acceptance");
    };
    const auto* key = L"--experimental-pressure-bitrate";
    reject({key,L"0"});
    reject({key,L"50"});
    reject({key,L"51"});
    reject({key,L"10",key,L"10"});
    reject({key,L"10",L"--bitrate",L"0"});
    reject({key,L"10",L"--fps",L"29"});
    reject({key,L"10",L"--hdr",L"hdr10"});
    reject({key,L"10",L"--hdr",L"sdr10"});
    reject({key,L"10",L"--hdr",L"dovi_p81"});
    reject({key,L"10",L"--fps",L"60",L"--experimental-sdr-contrast-percent",L"10"});
    reject({key,L"10",L"--fps",L"60",L"--codec",L"h264",L"--experimental-center-qp",L"1"});
    reject({key,L"10",L"--host",L"127.0.0.1",L"--seconds",L"5",L"--fps",L"60",L"--h2-selected-preview-eye",L"720"});
    reject({key,L"10",L"--host",L"127.0.0.1",L"--seconds",L"5",L"--fps",L"60",L"--test-reconfigure-bitrate",L"20"});
    reject({key,L"10",L"--host",L"127.0.0.1",L"--seconds",L"5",L"--fps",L"60",L"--test-downscale-eye",L"720"});
    auto a = arguments({key,L"10"});
    a.downscale.request.explicitOptIn = true;
    assert(!PressureAllowed(a));

    using vrfusion_native::gop::Mode;
    const auto* g = L"--experimental-gop-recovery";
    assert(arguments({}).gopMode == Mode::Off);
    assert(arguments({g,L"baseline"}).gopMode == Mode::Baseline);
    assert(arguments({g,L"long"}).gopMode == Mode::Long);
    reject({g,L"off"});
    reject({g,L"infinite"});
    reject({g,L"baseline",g,L"long"});
    reject({g,L"long",key,L"12"});
    reject({key,L"12",g,L"baseline"});
    reject({g,L"long",L"--bitrate",L"0"});
    reject({g,L"baseline",L"--fps",L"29.99"});
    for (auto hdr : {L"sdr10",L"hdr10",L"hdr10plus",L"hlg",L"dovi_p81"})
        reject({g,L"long",L"--hdr",hdr});
    reject({g,L"long",L"--fps",L"60",L"--experimental-sdr-contrast-percent",L"10"});
    reject({g,L"baseline",L"--fps",L"60",L"--codec",L"h264",L"--experimental-center-qp",L"1"});
    for (auto option : {L"--h2-selected-preview-eye",L"--test-reconfigure-bitrate",L"--test-downscale-eye"})
        reject({g,L"long",L"--host",L"127.0.0.1",L"--seconds",L"5",L"--fps",L"60",
                option,std::wstring_view(option)==L"--test-reconfigure-bitrate" ? L"20" : L"720"});
    auto b = arguments({g,L"long"});
    b.downscale.request.explicitOptIn = true;
    assert(!GopAllowed(b));
    b.downscale.request.explicitOptIn = false;
    b.l4Producer.pid = 1;
    assert(!GopAllowed(b));
}

struct FakeKey final : IDXGIKeyedMutex {
    unsigned returned = 0;
    HRESULT STDMETHODCALLTYPE ReleaseSync(UINT64 key) override { assert(key == 0); ++returned; return S_OK; }
    ULONG STDMETHODCALLTYPE AddRef() override { return 1; }
    ULONG STDMETHODCALLTYPE Release() override { return 1; }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID,void**) override { return E_NOINTERFACE; }
    HRESULT STDMETHODCALLTYPE SetPrivateData(REFGUID,UINT,const void*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetPrivateDataInterface(REFGUID,const IUnknown*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetPrivateData(REFGUID,UINT*,void*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetParent(REFIID,void**) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetDevice(REFIID,void**) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE AcquireSync(UINT64,DWORD) override { return E_NOTIMPL; }
};

enum class Fault { None, NoSupport, QueryFailed, MissingApi, ReconfigureFailed, LostClaim,
                   NewEpoch, Stale, NoIdr, NoHeaders, Partial, FinalTimeout, FinalEpoch, FinalOwner,
                   LateDriver, LateConfirmation, StaleSource, PostEpoch, PostOwner };
struct Fixture {
    FakeKey key;
    State state{};
    Consumer c;
    const bool avc;
    Fault fault;
    Clock::time_point now{};
    unsigned queries = 0, changes = 0, writes = 0, forced = 0;
    bool idr = false;
    uint64_t stamp = 0;
    std::vector<uint8_t> payload;
    std::ostringstream log;
    std::streambuf* previous = nullptr;

    explicit Fixture(bool h264 = false, Fault issue = Fault::None, bool enabled = true,
                     const wchar_t* gopMode = nullptr)
        : c(gopMode ? arguments({L"--fps",L"60",L"--codec",h264 ? L"h264" : L"hevc",
                                 L"--experimental-gop-recovery",gopMode})
                    : arguments({L"--fps",L"60",L"--codec",h264 ? L"h264" : L"hevc"})),
          avc(h264), fault(issue) {
        if (enabled) c.a.pressureBitrate = 12;
        state.width = kWidth; state.height = kHeight; state.format = kFormat;
        state.generation = c.gen = 7; state.producerPid = c.producer = 3;
        state.adapterLuid.LowPart = 9;
        c.st = &state; c.producerAdapter = c.adapterKey();
        Store32(&state.status,kActive);
        Store32(&state.consumerPid,static_cast<LONG>(c.pid));
        c.claimed = c.active = true; c.epoch = 2;
        Store64(&state.epoch,c.epoch);
        c.event = CreateEventW(nullptr,FALSE,FALSE,nullptr);
        assert(c.event);
        c.slots[0].key = &key;
        c.enc = this;
        c.api.nvEncGetEncodeCaps = caps;
        c.api.nvEncReconfigureEncoder = issue == Fault::MissingApi ? nullptr : reconfigure;
        c.api.nvEncMapInputResource = map;
        c.api.nvEncEncodePicture = submit;
        c.api.nvEncLockBitstream = lock;
        c.api.nvEncUnlockBitstream = unlock;
        c.api.nvEncUnmapInputResource = unmap;
        previous = std::cout.rdbuf(log.rdbuf());
    }
    ~Fixture() {
        std::cout.rdbuf(previous);
        c.enc = nullptr; c.claimed = false; c.st = nullptr;
    }
    void prepare() {
        NV_ENC_CONFIG cfg{};
        cfg.version = NV_ENC_CONFIG_VER;
        cfg.profileGUID = avc ? NV_ENC_H264_PROFILE_HIGH_GUID : NV_ENC_HEVC_PROFILE_MAIN_GUID;
        c.configureGop(cfg);
        const unsigned expected = c.a.gopMode == vrfusion_native::gop::Mode::Long ? 60u : 15u;
        assert(cfg.gopLength == expected && cfg.frameIntervalP == 1);
        assert((avc ? cfg.encodeCodecConfig.h264Config.idrPeriod :
                      cfg.encodeCodecConfig.hevcConfig.idrPeriod) == expected);
        cfg.rcParams.rateControlMode = NV_ENC_PARAMS_RC_CBR;
        cfg.rcParams.averageBitRate = cfg.rcParams.maxBitRate = 50000000;
        cfg.rcParams.vbvBufferSize = cfg.rcParams.vbvInitialDelay = 1666667;
        NV_ENC_INITIALIZE_PARAMS init{};
        init.version = NV_ENC_INITIALIZE_PARAMS_VER;
        init.encodeGUID = avc ? NV_ENC_CODEC_H264_GUID : NV_ENC_CODEC_HEVC_GUID;
        init.encodeWidth = kWidth; init.encodeHeight = kHeight;
        init.frameRateNum = 60000; init.frameRateDen = 1000;
        init.encodeConfig = &cfg;
        c.preparePressure(init);
    }
    static NVENCSTATUS NVENCAPI caps(void* ctx, GUID codec, NV_ENC_CAPS_PARAM* query, int* value) {
        auto& f = *static_cast<Fixture*>(ctx);
        ++f.queries;
        assert(codec == (f.avc ? NV_ENC_CODEC_H264_GUID : NV_ENC_CODEC_HEVC_GUID));
        assert(query->capsToQuery == NV_ENC_CAPS_SUPPORT_DYN_BITRATE_CHANGE);
        *value = f.fault == Fault::NoSupport ? 0 : 1;
        return f.fault == Fault::QueryFailed ? NV_ENC_ERR_GENERIC : NV_ENC_SUCCESS;
    }
    static NVENCSTATUS NVENCAPI reconfigure(void* ctx, NV_ENC_RECONFIGURE_PARAMS* params) {
        auto& f = *static_cast<Fixture*>(ctx);
        ++f.changes;
        assert(f.changes == 1 && !f.c.locked && !f.c.abandoned);
        for (const auto& sl : f.c.slots) assert(!sl.held && !sl.inFlight && !sl.mapped);
        assert(params->version == NV_ENC_RECONFIGURE_PARAMS_VER && params->forceIDR && params->resetEncoder);
        const auto& init = params->reInitEncodeParams;
        assert(init.encodeGUID == (f.avc ? NV_ENC_CODEC_H264_GUID : NV_ENC_CODEC_HEVC_GUID));
        assert(init.encodeWidth == kWidth && init.encodeHeight == kHeight);
        assert(init.frameRateNum == 60000 && init.frameRateDen == 1000);
        const auto& cfg = *init.encodeConfig;
        assert(cfg.profileGUID == (f.avc ? NV_ENC_H264_PROFILE_HIGH_GUID : NV_ENC_HEVC_PROFILE_MAIN_GUID));
        assert(cfg.gopLength == 15 && cfg.frameIntervalP == 1);
        const auto& rc = cfg.rcParams;
        assert(rc.rateControlMode == NV_ENC_PARAMS_RC_CBR && rc.averageBitRate == 12000000);
        assert(rc.maxBitRate == rc.averageBitRate && rc.vbvBufferSize == 400000 && rc.vbvInitialDelay == 400000);
        if (f.fault == Fault::LostClaim) Store32(&f.state.consumerPid,0);
        if (f.fault == Fault::NewEpoch) Store64(&f.state.epoch,4);
        if (f.fault == Fault::LateDriver) f.c.pressureStarted -= std::chrono::seconds(1);
        return f.fault == Fault::ReconfigureFailed ? NV_ENC_ERR_GENERIC : NV_ENC_SUCCESS;
    }
    static NVENCSTATUS NVENCAPI map(void* ctx, NV_ENC_MAP_INPUT_RESOURCE* input) {
        input->mappedResource = ctx;
        input->mappedBufferFmt = NV_ENC_BUFFER_FORMAT_ABGR;
        return NV_ENC_SUCCESS;
    }
    static NVENCSTATUS NVENCAPI submit(void* ctx, NV_ENC_PIC_PARAMS* pic) {
        auto& f = *static_cast<Fixture*>(ctx);
        f.stamp = pic->inputTimeStamp;
        f.idr = (pic->encodePicFlags & NV_ENC_PIC_FLAG_FORCEIDR) != 0;
        if (f.idr) {
            ++f.forced;
            assert(pic->encodePicFlags & NV_ENC_PIC_FLAG_OUTPUT_SPSPPS);
        }
        return SetEvent(pic->completionEvent) ? NV_ENC_SUCCESS : NV_ENC_ERR_GENERIC;
    }
    static NVENCSTATUS NVENCAPI lock(void* ctx, NV_ENC_LOCK_BITSTREAM* output) {
        auto& f = *static_cast<Fixture*>(ctx);
        auto& bytes = f.payload;
        bytes.clear();
        const auto nal = [&](uint8_t header) {
            bytes.insert(bytes.end(), {0,0,1,header});
            if (!f.avc) bytes.push_back(1);
            bytes.push_back(0x80);
        };
        const bool sendIdr = f.idr && f.fault != Fault::NoIdr;
        if (sendIdr && f.fault != Fault::NoHeaders) {
            if (!f.avc) nal(64);
            nal(f.avc ? 0x67 : 66); nal(f.avc ? 0x68 : 68);
        }
        nal(f.avc ? (sendIdr ? 0x65 : 0x41) : (sendIdr ? 38 : 2));
        output->outputTimeStamp = f.stamp;
        output->pictureType = sendIdr ? NV_ENC_PIC_TYPE_IDR : NV_ENC_PIC_TYPE_P;
        output->bitstreamBufferPtr = bytes.data();
        output->bitstreamSizeInBytes = static_cast<uint32_t>(bytes.size());
        return NV_ENC_SUCCESS;
    }
    static NVENCSTATUS NVENCAPI unlock(void* ctx, NV_ENC_OUTPUT_PTR) {
        auto& f = *static_cast<Fixture*>(ctx);
        if (f.fault == Fault::Stale) f.c.slots[0].qpc -= f.c.qpf.QuadPart/2;
        return NV_ENC_SUCCESS;
    }
    static NVENCSTATUS NVENCAPI unmap(void*, NV_ENC_INPUT_PTR) { return NV_ENC_SUCCESS; }

    bool frame(int writeMs = 30) {
        Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
        auto& sl = c.slots[0];
        sl.seq = c.lastSeq + 1; sl.epoch = c.epoch; sl.held = true; sl.qpc = ticks();
        if (fault == Fault::StaleSource) sl.qpc -= c.qpf.QuadPart/2;
        const auto start = now;
        const bool result = c.encodeAndSend(sl,[&](const char* data,size_t n,LONG64 epoch,LONG64 qpc,
                                                   vrfusion_native::pressure::WriteSample* sample) {
            assert(!sl.held && !sl.mapped && !sl.inFlight && !c.locked);
            int calls = 0;
            const auto write = [&](SOCKET,const char*,int count,int) {
                ++writes; ++calls;
                if (fault == Fault::Partial) return calls == 1 ? 1 : 0;
                if (calls == 2 && fault == Fault::FinalEpoch) Store64(&state.epoch,4);
                if (calls == 2 && fault == Fault::FinalOwner) Store32(&state.consumerPid,0);
                if (calls == 2 && fault == Fault::LateConfirmation) c.pressureStarted -= std::chrono::seconds(1);
                now += std::chrono::milliseconds(fault == Fault::FinalTimeout ? 250 : writeMs/2);
                return calls == 1 ? 1 : count;
            };
            const auto option = [](SOCKET,int,int,const char*,int) { return 0; };
            const bool sent = c.sendTcp(data,n,epoch,qpc,[&] { return now; },write,option,sample);
            if (fault == Fault::PostEpoch) Store64(&state.epoch,4);
            if (fault == Fault::PostOwner) Store32(&state.consumerPid,0);
            return sent;
        },[&] { return now; });
        now = start + std::chrono::milliseconds(40);
        return result;
    }
    void frames(unsigned n, int writeMs = 30) {
        for (unsigned i = 0; i < n; ++i) assert(frame(writeMs));
    }
    bool confirmed() const { return log.str().find("status=local_idr_sent") != std::string::npos; }
};
template<class F> void mustFail(F run, const char* text) {
    try { run(); }
    catch (const std::runtime_error& ex) {
        assert(std::string(ex.what()).find(text) != std::string::npos);
        return;
    }
    assert(false && "unexpected transition success");
}

void checkModes() {
    Fixture off(false,Fault::None,false);
    off.prepare();
    off.frames(110);
    assert(!off.queries && !off.changes && off.forced == 1 && off.log.str().empty());
    for (auto fault : {Fault::NoSupport, Fault::QueryFailed, Fault::MissingApi}) {
        Fixture unsupported(false,fault);
        unsupported.prepare();
        unsupported.frames(110);
        assert(!unsupported.changes && !unsupported.c.pressure && unsupported.c.a.bitrate == 50);
        assert(unsupported.log.str().find("status=unsupported") != std::string::npos);
    }
    Fixture fast;
    fast.prepare();
    fast.frames(120,2);
    assert(!fast.changes && fast.queries == 1 && fast.c.a.bitrate == 50);
    Fixture switched;
    switched.prepare();
    switched.frames(50);
    Store64(&switched.state.epoch,3); switched.c.epoch = 3;
    switched.frames(80);
    Store64(&switched.state.epoch,4); switched.c.epoch = 4;
    switched.frames(50);
    assert(!switched.changes);
    switched.frames(1);
    assert(switched.changes == 1 && switched.c.pressure->Epoch() == 4);
}

void checkIdr(bool avc) {
    Fixture f(avc);
    f.prepare();
    f.frames(50);
    assert(!f.changes && f.forced == 1 && !f.confirmed());
    f.frames(1);
    assert(f.c.pressure->Pending() && f.changes == 1 && f.c.a.bitrate == 50 && !f.confirmed());
    assert(f.c.epochs.NeedsIdr(2) && f.key.returned == 51);
    f.fault = Fault::Stale;
    assert(!f.frame() && f.c.epochs.NeedsIdr(2) && f.writes == 102 && f.forced == 2);
    assert(!f.confirmed() && f.c.a.bitrate == 50);
    f.fault = Fault::None;
    f.frames(1);
    assert(f.confirmed() && f.c.a.bitrate == 12 && !f.c.pressure && f.forced == 3);
    assert(!f.c.epochs.NeedsIdr(2));
    f.frames(160);
    assert(f.changes == 1 && f.forced == 3 && f.key.returned == 213);
    assert(f.log.str() ==
        "GPU_NATIVE_PRESSURE_V1 status=armed bitrate=50 target=12\n"
        "GPU_NATIVE_PRESSURE_V1 status=pending_idr epoch=2 target=12\n"
        "GPU_NATIVE_PRESSURE_V1 status=local_idr_sent epoch=2 bitrate=12\n");
}

void checkRefusals() {
    for (auto fault : {Fault::LostClaim, Fault::NewEpoch, Fault::ReconfigureFailed}) {
        Fixture f(false,fault);
        f.prepare();
        f.frames(50);
        mustFail([&] { f.frame(); }, fault == Fault::ReconfigureFailed ? "state uncertain" :
                 (fault == Fault::LostClaim ? "producer generation" : "ownership changed"));
        assert(f.changes == 1 && f.c.a.bitrate == 50 && !f.confirmed());
        mustFail([&] { f.c.pressure->Apply(f.c.api.nvEncReconfigureEncoder); }, "not armed");
        assert(f.changes == 1);
    }
    for (int i = 0; i < 8; ++i) {
        Fixture f;
        f.prepare(); f.frames(50);
        switch (i) {
        case 0: f.c.slots[1].inFlight = true; break;
        case 1: f.c.slots[1].held = true; break;
        case 2: f.c.slots[1].mapped = &f; break;
        case 3: f.c.a.fps = 59.94; break;
        case 4: ++f.state.width; break;
        case 5: ++f.c.a.pressureBitrate; break;
        case 6: ++f.state.generation; break;
        case 7: ++f.state.adapterLuid.LowPart; break;
        }
        mustFail([&] { f.frame(); },i < 3 ? "outstanding surface" : (i < 6 ? "ownership changed" : "producer generation"));
        assert(!f.changes && !f.confirmed());
    }
    for (auto fault : {Fault::LateDriver,Fault::LateConfirmation}) {
        Fixture f;
        f.prepare(); f.frames(fault == Fault::LateDriver ? 50 : 51);
        f.fault = fault;
        mustFail([&] { f.frame(); },"IDR deadline exceeded");
        assert(!f.confirmed() && f.c.a.bitrate == 50 && f.changes == 1);
    }
    for (auto fault : {Fault::NoIdr, Fault::NoHeaders, Fault::Partial, Fault::FinalTimeout,
                       Fault::FinalOwner, Fault::FinalEpoch}) {
        Fixture f;
        f.prepare(); f.frames(51);
        f.fault = fault;
        if (fault == Fault::FinalEpoch) {
            assert(!f.frame() && f.c.epochs.NeedsIdr(2));
            mustFail([&] { f.c.checkPressurePending(4); },"lost epoch");
        } else if (fault == Fault::NoIdr || fault == Fault::NoHeaders) {
            mustFail([&] { f.frame(); },"missing epoch parameter sets/IDR");
            assert(f.writes == 102);
        } else {
            mustFail([&] { f.frame(); },fault == Fault::FinalOwner ? "producer generation" : "TCP send failed/timeout");
        }
        assert(f.changes == 1 && !f.confirmed() && f.c.a.bitrate == 50);
    }
}
void checkGapBoundary() {
    unsigned mismatches = 0;
    for (bool avc : {true,false}) {
        for (auto mode : {L"baseline",L"long",L""}) {
            for (int gap : {499,500,501}) {
                Fixture f(avc,Fault::None,false,*mode ? mode : nullptr);
                f.prepare();
                assert(f.frame(40) && f.idr);
                f.now += std::chrono::milliseconds(gap);
                assert(f.frame(40));
                const bool expected = *mode && gap >= 500;
                if (f.idr != expected) {
                    ++mismatches;
                    std::cerr << "gap_ms=" << gap << " expected_forced=" << expected
                              << " actual=" << f.idr << '\n';
                }
                assert(f.frame(40) && !f.idr);
                f.c.reportGop();
                const auto logged = f.log.str();
                if (*mode) {
                    assert(logged.find("GPU_NATIVE_GOP_V1 mode=") == 0);
                    assert(logged.find(expected ? " n=3 nvenc_idr=2 idle_idr=1 " :
                                                  " n=3 nvenc_idr=1 idle_idr=0 ") != std::string::npos);
                    assert(logged.find(" local_age_n=3 ") != std::string::npos);
                    assert(logged.find(" END_GOP\n") != std::string::npos);
                    f.c.reportGop();
                    assert(f.log.str() == logged);
                } else assert(logged.empty() && !f.c.gop);
            }
        }
    }
    if (mismatches) throw std::runtime_error(std::to_string(mismatches) + " GOP boundary mismatches");
}

void checkGopRecovery(bool avc) {
    Fixture f(avc,Fault::None,false,L"long");
    f.prepare();
    assert(f.frame(40) && f.idr);
    f.now += std::chrono::milliseconds(500);
    f.fault = Fault::StaleSource;
    assert(!f.frame() && f.forced == 1 && f.writes == 2);
    f.fault = Fault::Stale;
    assert(!f.frame() && f.forced == 2 && f.writes == 2 && f.c.epochs.NeedsIdr(2));
    f.fault = Fault::None;
    assert(f.frame(40) && f.idr);
    assert(f.frame(40) && !f.idr);
    f.now += std::chrono::milliseconds(501);
    assert(f.frame(40) && f.idr);
    auto window = f.c.gop->Take(7,2);
    assert(window && window->count == 4 && window->idleIdrs == 2 && window->encoderIdrs == 3);
    assert(!f.queries && !f.changes);

    f.c.epoch = 3; Store64(&f.state.epoch,3);
    assert(f.frame(40) && f.idr); // first black still needs ordinary epoch IDR
    f.now += std::chrono::milliseconds(501);
    assert(f.frame(40) && !f.idr);
    f.c.reportGop();
    assert(f.log.str().empty() && !f.c.gop->Take(7,3));
    f.c.epoch = 4; Store64(&f.state.epoch,4);
    assert(f.frame(40) && f.idr);
    window = f.c.gop->Take(7,4);
    assert(window && window->count == 1 && !window->idleIdrs && window->encoderIdrs == 1);
    // A discarded reference in the same scene still forces resync below 500 ms.
    f.fault = Fault::Stale;
    assert(!f.frame() && !f.idr);
    f.fault = Fault::None;
    assert(f.frame(40) && f.idr);
    window = f.c.gop->Take(7,4);
    assert(window && window->count == 2 && !window->idleIdrs);
}

void checkGopFaults(bool avc) {
    for (auto fault : {Fault::NoIdr, Fault::NoHeaders, Fault::Partial, Fault::FinalTimeout,
                       Fault::FinalEpoch, Fault::FinalOwner, Fault::PostEpoch, Fault::PostOwner}) {
        Fixture f(avc,Fault::None,false,L"baseline");
        f.prepare();
        assert(f.frame(40) && f.c.gop->Take(7,2));
        f.now += std::chrono::milliseconds(500);
        f.fault = fault;
        if (fault == Fault::NoIdr || fault == Fault::NoHeaders) {
            mustFail([&] { f.frame(); },"missing epoch parameter sets/IDR");
            assert(f.writes == 2);
        } else if (fault == Fault::FinalEpoch || fault == Fault::PostEpoch) {
            assert(!f.frame() && f.c.epochs.NeedsIdr(2));
        } else if (fault == Fault::FinalOwner || fault == Fault::PostOwner) {
            mustFail([&] { f.frame(); },"producer generation");
        } else {
            mustFail([&] { f.frame(); },"TCP send failed/timeout");
            assert(f.writes == 4); // no retry of the failed partial AU
        }
        assert(f.forced == 2 && f.c.sent == 1 && !f.c.gop->Take(7,2));
    }
}
} // namespace

int main() try {
    checkCli();
    checkModes();
    checkIdr(false);
    checkIdr(true);
    checkRefusals();
    checkGapBoundary();
    for (bool avc : {true,false}) {
        checkGopRecovery(avc);
        checkGopFaults(avc);
    }
    std::cout << "Pressure bitrate native CLI, H264/HEVC, one-shot IDR, ownership and failure paths PASS\n"
              << "GOP 499/500/501 ms, headers, stale recovery, epochs and partial writes PASS\n";
} catch (const std::exception& e) {
    std::cerr << "Pressure fixture failed: " << e.what() << '\n';
    return 1;
}
