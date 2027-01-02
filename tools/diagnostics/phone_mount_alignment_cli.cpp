#include "../../driver_vrfusion/src/phone_mount_alignment.h"
#include "manual_input.h"

#include <array>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <iomanip>
#include <iostream>
#include <limits>
#include <locale>
#include <string>
#include <string_view>
#include <unordered_set>
#ifdef _WIN32
#include <cstdio>
#include <fcntl.h>
#include <io.h>
#endif

using namespace vrfusion::coordinates;
using namespace vrfusion::phone_mount;

namespace {

// Strict decimal (no leading zero except "0") or canonical lowercase 0x hex
// (1..16 hex digits, no whitespace, no sign, no implicit octal, no overflow).
bool ParseStrictU64(const char* s, uint64_t& out) {
    if (!s || !*s) return false;
    const size_t len = std::strlen(s);
    if (len > 20u) return false;

    uint64_t acc = 0u;
    if (len >= 2u && s[0] == '0' && s[1] == 'x') {
        if (len == 2u || len > 18u) return false;
        for (size_t i = 2u; i < len; ++i) {
            const char c = s[i];
            uint64_t d = 0u;
            if (c >= '0' && c <= '9') d = static_cast<uint64_t>(c - '0');
            else if (c >= 'a' && c <= 'f') d = static_cast<uint64_t>(10 + (c - 'a'));
            else if (c >= 'A' && c <= 'F') d = static_cast<uint64_t>(10 + (c - 'A'));
            else return false;
            if (acc > (std::numeric_limits<uint64_t>::max() >> 4u)) return false;
            acc = (acc << 4u) | d;
        }
        out = acc;
        return true;
    }

    if (len > 1u && s[0] == '0') return false; // Reject implicit octal / leading zeros.
    for (size_t i = 0u; i < len; ++i) {
        const char c = s[i];
        if (c < '0' || c > '9') return false;
        const uint64_t d = static_cast<uint64_t>(c - '0');
        if (acc > (std::numeric_limits<uint64_t>::max() - d) / 10u) return false;
        acc = acc * 10u + d;
    }
    out = acc;
    return true;
}

bool ParseStrictU32(const char* s, uint32_t& out) {
    uint64_t v = 0u;
    if (!ParseStrictU64(s, v) || v > 0xFFFFFFFFu) return false;
    out = static_cast<uint32_t>(v);
    return true;
}

// Strict bounded decimal float: optional leading '-' (no '+', no whitespace,
// no exponent, no hex float, no nan/inf, no leading/trailing dot, no leading
// zero on multi-digit integer part).
bool ParseStrictDouble(const char* s, double& out) {
    if (!s || !*s) return false;
    const size_t len = std::strlen(s);
    if (len > 24u) return false;

    size_t i = 0u;
    if (s[i] == '-') {
        ++i;
        if (i >= len) return false;
    }
    const size_t intStart = i;
    while (i < len && s[i] >= '0' && s[i] <= '9') ++i;
    const size_t intLen = i - intStart;
    if (intLen == 0u) return false;
    if (intLen > 1u && s[intStart] == '0') return false;

    if (i < len) {
        if (s[i] != '.') return false;
        ++i;
        const size_t fracStart = i;
        while (i < len && s[i] >= '0' && s[i] <= '9') ++i;
        if (i == fracStart || i != len) return false;
    }

    char* end = nullptr;
    const double v = std::strtod(s, &end);
    if (!end || *end != '\0' || !std::isfinite(v)) return false;
    out = v;
    return true;
}

std::optional<TaggedQuat<OpenVrWorld, PhoneMountLocal>>
BuildMountOrientation(double yawDeg, double imuPitchDeg, double imuRollDeg) {
    const auto qYaw = TaggedQuat<OpenVrWorld, OpenVrWorld>::FromAxisAngle(
        {0.0, 1.0, 0.0}, Radians{yawDeg * kDegToRad});
    const auto qPitch = TaggedQuat<OpenVrWorld, OpenVrWorld>::FromAxisAngle(
        {1.0, 0.0, 0.0}, Radians{imuPitchDeg * kDegToRad});
    const auto qRoll = TaggedQuat<OpenVrWorld, PhoneMountLocal>::FromAxisAngle(
        {0.0, 0.0, 1.0}, Radians{imuRollDeg * kDegToRad});
    if (!qYaw || !qPitch || !qRoll) return std::nullopt;
    const auto qYP = qYaw->Compose(*qPitch);
    if (!qYP) return std::nullopt;
    return qYP->Compose(*qRoll);
}

// Never prints phoneId, mountId, generation values, or untrusted argument strings.
void PrintResult(const char* label, const PreviewResult& r) {
    std::cout << std::fixed << std::setprecision(6)
              << "label=" << label
              << " valid=" << (r.valid ? 1 : 0)
              << " applied=" << (r.applied ? 1 : 0)
              << " reject=" << RejectReasonName(r.reason)
              << " preview_only=" << (r.previewOnly ? 1 : 0)
              << " provenance_verified=" << (r.provenanceVerified ? 1 : 0)
              << " runtime_applied=" << (r.mutatesRuntime ? 1 : 0)
              << " world_horizon_derived=" << (r.derivesWorldHorizon ? 1 : 0)
              << " physiological_claim=" << (r.physiologicalClaim ? 1 : 0)
              << " mount_pitch_deg=" << r.mountPitchDeg
              << " lr_disparity_px=" << r.lrVerticalDisparityPx
              << " base_eye_offset_y=" << r.baseEyeOffsetY
              << " left_delta_px=" << r.leftEye.deltaPx
              << " left_preview_y=" << r.leftEye.previewY
              << " right_delta_px=" << r.rightEye.deltaPx
              << " right_preview_y=" << r.rightEye.previewY;
    if (r.worldFromHead) {
        std::cout << " qw=" << r.worldFromHead->w()
                  << " qx=" << r.worldFromHead->x()
                  << " qy=" << r.worldFromHead->y()
                  << " qz=" << r.worldFromHead->z();
    }
    std::cout << "\n";
}

int RunSyntheticSuite() {
    Config cfg{};
    cfg.enabled = true;
    cfg.mountPitchDeg = 5.0;
    cfg.lrVerticalDisparityPx = 6.0;
    cfg.sourceWidth = 2160u;
    cfg.sourceHeight = 1080u;
    cfg.baseEyeOffsetY = 12.0;
    cfg.expectedGeneration = 0x100000001ULL;
    cfg.expectedPair = {101u, 202u};

    SampleHeader hdr{};
    hdr.expectedGeneration = cfg.expectedGeneration;
    hdr.sampleGeneration = cfg.expectedGeneration;
    hdr.sequence = 1u;
    hdr.provenance = Provenance::Synthetic;
    hdr.pair = cfg.expectedPair;

    for (double yaw : {0.0, 90.0, 180.0, 270.0}) {
        const auto q = BuildMountOrientation(yaw, 5.0, 0.0);
        if (!q) return 2;
        const auto res = EvaluatePreview(cfg, hdr, *q);
        if (!res.valid || !res.applied || res.provenanceVerified || res.mutatesRuntime) return 3;
        const std::string lbl = "synthetic_yaw_" + std::to_string(static_cast<int>(yaw));
        PrintResult(lbl.c_str(), res);
    }
    return 0;
}

// Explicit offline operator observation, without raw identifiers or implicit
// source dimensions. Scope below is a constant local mathematical run, not
// a verified phone pairing or physical measurement provenance.
constexpr std::string_view kObservationHeader="VRFUSION_PHONE_MOUNT_OBSERVATION_V1";
constexpr std::size_t kMaxObservationLine=256,kMaxObservationToken=48;
constexpr std::size_t kMaxObservationTotal=4*(kMaxObservationLine+2);
namespace parse=vrfusion_diag::manual_input;
using Read=parse::Read;
struct Observation{
    Config cfg{};
    double yaw=0.0,pitch=0.0,roll=0.0,leftRow=0.0,rightRow=0.0;
};
bool ReadObservation(std::istream& input,Observation& out){
    std::string line;line.reserve(kMaxObservationLine);std::size_t total=0;
    auto read=[&](){return parse::read_line(input,line,total,kMaxObservationLine,kMaxObservationTotal,false);};
    if(read()!=Read::Line||line!=kObservationHeader)return false;
    std::array<std::string_view,4> fields{};
    uint64_t width=0,height=0;
    if(read()!=Read::Line||!parse::split_exact(line,fields,kMaxObservationToken)||fields[0]!="SOURCE"||
       !parse::positive_integer(fields[1],width)||!parse::positive_integer(fields[2],height)||
       width>std::numeric_limits<uint32_t>::max()||height>std::numeric_limits<uint32_t>::max()||
       !parse::finite_decimal(fields[3],out.cfg.baseEyeOffsetY))return false;
    out.cfg.sourceWidth=static_cast<uint32_t>(width);
    out.cfg.sourceHeight=static_cast<uint32_t>(height);
    if(read()!=Read::Line||!parse::split_exact(line,fields,kMaxObservationToken)||fields[0]!="POSE"||
       !parse::finite_decimal(fields[1],out.yaw)||!parse::finite_decimal(fields[2],out.pitch)||
       !parse::finite_decimal(fields[3],out.roll)||std::abs(out.yaw)>360.0||
       std::abs(out.pitch)>89.0||std::abs(out.roll)>180.0)return false;
    if(read()!=Read::Line||!parse::split_exact(line,fields,kMaxObservationToken)||fields[0]!="MEASURE"||
       !parse::finite_decimal(fields[1],out.cfg.mountPitchDeg)||
       !parse::finite_decimal(fields[2],out.leftRow)||!parse::finite_decimal(fields[3],out.rightRow))return false;
    return read()==Read::End;
}

void ObservationReport(const char* status,const char* reason,const PreviewResult* preview=nullptr){
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"status\":\""<<status<<"\",\"reason\":\""<<reason
             <<"\",\"advisory_only\":true,\"provenance_verified\":false,\"runtime_applied\":false"
             <<",\"physical_mount_claim\":false,\"physiological_claim\":false,\"world_horizon_derived\":false";
    if(preview){
        const auto& r=*preview;
        // Only derived candidate values, never original feature rows, source
        // identities or a claim that the image was physically transformed.
        const double residual=r.lrVerticalDisparityPx+r.leftEye.deltaPx-r.rightEye.deltaPx;
        const auto& q=*r.worldFromHead;
        std::cout<<std::setprecision(std::numeric_limits<double>::max_digits10)
                 <<",\"nonidentity_preview\":"<<(r.applied?"true":"false")
                 <<",\"mount_pitch_deg\":"<<r.mountPitchDeg<<",\"lr_disparity_px\":"<<r.lrVerticalDisparityPx
                 <<",\"base_eye_offset_y_px\":"<<r.baseEyeOffsetY<<",\"left_delta_px\":"<<r.leftEye.deltaPx
                 <<",\"right_delta_px\":"<<r.rightEye.deltaPx<<",\"left_preview_y_px\":"<<r.leftEye.previewY
                 <<",\"right_preview_y_px\":"<<r.rightEye.previewY<<",\"calculated_relative_residual_px\":"<<residual
                 <<",\"preview_orientation_wxyz\":["<<q.w()<<','<<q.x()<<','<<q.y()<<','<<q.z()<<']';
    }
    std::cout<<"}\n";
}
int RunObservation(){
    try{
#ifdef _WIN32
        if(_setmode(_fileno(stdin),_O_BINARY)==-1){ObservationReport("INVALID_INPUT","invalid_format");return 2;}
#endif
        Observation o;
        if(!ReadObservation(std::cin,o)){ObservationReport("INVALID_INPUT","invalid_format");return 2;}
        // Match the existing preview policy; no fallback source dimensions.
        if(o.cfg.sourceWidth<4u||o.cfg.sourceHeight<2u||(o.cfg.sourceWidth%2u)!=0u){
            ObservationReport("PREVIEW_REFUSED",RejectReasonName(RejectReason::InvalidDimensions));return 1;
        }
        const double lastRow=static_cast<double>(o.cfg.sourceHeight-1u);
        if(o.leftRow<0.0||o.leftRow>lastRow||o.rightRow<0.0||o.rightRow>lastRow){
            ObservationReport("PREVIEW_REFUSED","feature_row_out_of_bounds");return 1;
        }
        // Both independently observed feature rows use the same y-down
        // source-pixel convention. For additive preview offsets, d=L-R
        // makes L-d/2 and R+d/2 equal without changing their mean.
        o.cfg.lrVerticalDisparityPx=o.leftRow-o.rightRow;
        o.cfg.enabled=true;
        o.cfg.expectedGeneration=1u;o.cfg.expectedPair={1u,1u};
        SampleHeader hdr{};
        hdr.expectedGeneration=hdr.sampleGeneration=hdr.sequence=1u;
        hdr.provenance=Provenance::OperatorDeclared;hdr.pair=o.cfg.expectedPair;
        const auto orientation=BuildMountOrientation(o.yaw,o.pitch,o.roll);
        if(!orientation){ObservationReport("INVALID_INPUT","invalid_orientation");return 2;}
        const auto result=EvaluatePreview(o.cfg,hdr,*orientation);
        if(!result.valid){ObservationReport("PREVIEW_REFUSED",RejectReasonName(result.reason));return 1;}
        if(!result.worldFromHead){ObservationReport("INVALID_INPUT","invalid_orientation");return 2;}
        ObservationReport("PREVIEW_READY","none",&result);return 0;
    }catch(...){ObservationReport("INVALID_INPUT","invalid_format");return 2;}
}
void Help(){
    std::cout<<"P3 local mathematical phone-mount preview; no device access or applying settings.\n"
             <<"Usage: phone_mount_alignment_cli --independent-mount-observation < explicit-input.txt\n"
             <<"Provide four exact terminated ASCII lines, then EOF (LF or CRLF):\n"
             <<"VRFUSION_PHONE_MOUNT_OBSERVATION_V1\n"
             <<"SOURCE width height base_eye_offset_y_px\n"
             <<"POSE yaw_deg imu_pitch_deg imu_roll_deg\n"
             <<"MEASURE local_mount_pitch_deg left_feature_row_px right_feature_row_px\n"
             <<"Explicit even stereo width >=4, height >=2; rows in [0,height-1], one source\n"
             <<"pixel convention (+Y down), same independently observed feature in both eyes.\n"
             <<"Disparity = left-right; symmetric additive mathematical shifts -d/2,+d/2.\n"
             <<"Pitch is an independently supplied local hypothesis, not a world horizon.\n"
             <<"Existing limits: +/-10 deg mount pitch, +/-15 px disparity, preview Y bounded\n"
             <<"by one quarter of source height. No identity/stamp or implicit dimensions.\n"
             <<"This does not verify physical provenance, calibration, visual comfort or\n"
             <<"actual runtime adjustment. Exit 0: mathematical preview ready; 1: refused;\n"
             <<"2: invalid input. Legacy flags and --synthetic remain available.\n";
}

} // namespace

int main(int argc, char** argv) {
    if (argc==2&&std::strcmp(argv[1],"--independent-mount-observation")==0)return RunObservation();
    if (argc==2&&std::strcmp(argv[1],"--help")==0){Help();return 0;}
    if (argc == 2 && std::strcmp(argv[1], "--synthetic") == 0) {
        return RunSyntheticSuite();
    }

    Config cfg{};
    cfg.sourceWidth = 2160u;
    cfg.sourceHeight = 1080u;
    SampleHeader hdr{};
    double yawDeg = 0.0, imuPitchDeg = 0.0, imuRollDeg = 0.0;
    std::unordered_set<std::string> seen;

    for (int i = 1; i < argc; ++i) {
        const std::string arg = argv[i];
        if (!seen.insert(arg).second) {
            std::cerr << "duplicate_flag\n";
            return 2;
        }
        auto nextArg = [&]() -> const char* {
            return (i + 1 < argc) ? argv[++i] : nullptr;
        };
        if (arg == "--enabled") {
            uint32_t v = 0;
            if (!ParseStrictU32(nextArg(), v) || v > 1u) { std::cerr << "bad_enabled\n"; return 2; }
            cfg.enabled = (v == 1u);
        } else if (arg == "--pitch-deg") {
            if (!ParseStrictDouble(nextArg(), cfg.mountPitchDeg)) { std::cerr << "bad_pitch_deg\n"; return 2; }
        } else if (arg == "--lr-disparity-px") {
            if (!ParseStrictDouble(nextArg(), cfg.lrVerticalDisparityPx)) { std::cerr << "bad_lr_disparity_px\n"; return 2; }
        } else if (arg == "--yaw-deg") {
            if (!ParseStrictDouble(nextArg(), yawDeg) || std::fabs(yawDeg) > 360.0) { std::cerr << "bad_yaw_deg\n"; return 2; }
        } else if (arg == "--imu-pitch-deg") {
            if (!ParseStrictDouble(nextArg(), imuPitchDeg) || std::fabs(imuPitchDeg) > 89.0) { std::cerr << "bad_imu_pitch_deg\n"; return 2; }
        } else if (arg == "--imu-roll-deg") {
            if (!ParseStrictDouble(nextArg(), imuRollDeg) || std::fabs(imuRollDeg) > 180.0) { std::cerr << "bad_imu_roll_deg\n"; return 2; }
        } else if (arg == "--width") {
            if (!ParseStrictU32(nextArg(), cfg.sourceWidth)) { std::cerr << "bad_width\n"; return 2; }
        } else if (arg == "--height") {
            if (!ParseStrictU32(nextArg(), cfg.sourceHeight)) { std::cerr << "bad_height\n"; return 2; }
        } else if (arg == "--base-eye-offset-y") {
            if (!ParseStrictDouble(nextArg(), cfg.baseEyeOffsetY)) { std::cerr << "bad_base_eye_offset_y\n"; return 2; }
        } else if (arg == "--gen") {
            if (!ParseStrictU64(nextArg(), cfg.expectedGeneration)) { std::cerr << "bad_gen\n"; return 2; }
            hdr.expectedGeneration = cfg.expectedGeneration;
        } else if (arg == "--sample-gen") {
            if (!ParseStrictU64(nextArg(), hdr.sampleGeneration)) { std::cerr << "bad_sample_gen\n"; return 2; }
        } else if (arg == "--expected-phone-id") {
            if (!ParseStrictU64(nextArg(), cfg.expectedPair.phoneId)) { std::cerr << "bad_expected_phone_id\n"; return 2; }
        } else if (arg == "--expected-mount-id") {
            if (!ParseStrictU64(nextArg(), cfg.expectedPair.mountId)) { std::cerr << "bad_expected_mount_id\n"; return 2; }
        } else if (arg == "--phone-id") {
            if (!ParseStrictU64(nextArg(), hdr.pair.phoneId)) { std::cerr << "bad_phone_id\n"; return 2; }
        } else if (arg == "--mount-id") {
            if (!ParseStrictU64(nextArg(), hdr.pair.mountId)) { std::cerr << "bad_mount_id\n"; return 2; }
        } else if (arg == "--seq") {
            if (!ParseStrictU64(nextArg(), hdr.sequence)) { std::cerr << "bad_seq\n"; return 2; }
        } else if (arg == "--provenance") {
            const char* v = nextArg();
            if (!v) { std::cerr << "bad_provenance\n"; return 2; }
            if (std::strcmp(v, "synthetic") == 0) hdr.provenance = Provenance::Synthetic;
            else if (std::strcmp(v, "operator") == 0) hdr.provenance = Provenance::OperatorDeclared;
            else { std::cerr << "bad_provenance\n"; return 2; }
        } else if (arg == "--revoked") {
            hdr.revoked = true;
        } else if (arg == "--stale") {
            hdr.stale = true;
        } else if (arg == "--already-corrected") {
            hdr.alreadyCorrected = true;
        } else {
            std::cerr << "unknown_flag\n";
            return 2;
        }
    }

    const auto q = BuildMountOrientation(yawDeg, imuPitchDeg, imuRollDeg);
    if (!q) { std::cerr << "invalid_orientation\n"; return 2; }
    const PreviewResult res = EvaluatePreview(cfg, hdr, *q);
    PrintResult("preview", res);
    if (res.reason == RejectReason::None || res.reason == RejectReason::Disabled) {
        return 0;
    }
    return 1;
}
