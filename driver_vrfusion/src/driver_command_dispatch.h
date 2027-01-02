#pragma once
#include <string_view>
#include <charconv>
#include <cmath>
#include <array>
#include <cstddef>
#include <cstdint>
#include <limits>
#include "kinect_sensor_selection.h"
#include "elbow_preview_lease.h"
#include "imu_session.h"
#include "pad_route.h"

namespace vrfusion {

enum class DriverCommandKind {
    Unknown,
    BIND_IMU_SESSION,
    BIND_IMU_SESSION_EXCLUSIVE,
    CONFIRM_YAW_NEUTRAL,
    FBT_AUTO,
    FBT_AUTO_AVATAR,
    FBT_CANCEL,
    FBT_FREEZE_CAPTURE,
    FBT_FREEZE_CAPTURE_ALL,
    FBT_FREEZE_DESKTOP,
    FBT_FREEZE_DESKTOP_V2,
    FBT_FREEZE_RELEASE,
    FBT_FREEZE_RENEW,
    FBT_RESET,
    GET_CAPTURE_STAT,
    GET_PRESENT_CADENCE,
    GET_RENDER_TIMING_EVIDENCE,
    GET_DISPLAY_CONTROLS,
    GET_FBT_DESKTOP_V2,
    GET_FBT_FREEZE,
    GET_FBT_OFFSETS,
    GET_FBT_POSES,
    GET_FBT_PREVIEW,
    GET_FBT_PREVIEW_V2,
    GET_IMU_SESSION,
    GET_KINECT_DIAG,
    GET_KINECT_BUDGET,
    GET_JOINT_CONFIDENCE,
    GET_KINECT_SENSORS,
    GET_KINECT_SENSORS_V2,
    GET_PAD,
    GET_PAD_ROUTE,
    GET_STAT,
    GET_TELEMETRY,
    KINECT_HEIGHT_DOWN,
    KINECT_HEIGHT_UP,
    KINECT_HEIGHT_ZERO,
    KINECT_TILT_DOWN,
    KINECT_TILT_UP,
    KINECT_TILT_ZERO,
    MAP_AXIS,
    MAP_BTN,
    MAP_AXIS_ROUTE,
    MAP_BTN_ROUTE,
    PHONE_BATT,
    PING,
    RECENTER_KINECT,
    RENEW_IMU_SESSION,
    RESET_FBT_OFFSETS,
    RESET_MAP,
    RESET_YAW_FIX,
    SELECT_KINECT,
    PREVIEW_ELBOW_FILTER,
    CANCEL_ELBOW_PREVIEW,
    SET_AUTO_YAW_FIX,
    SET_CAM_MODE,
    SET_CENTER_Z,
    SET_CTRL_MODE,
    SET_DEADZONE,
    SET_FBT_OFFSETS,
    SET_FBT_PROFILE,
    SET_HAPTIC,
    SET_IPD,
    SET_IPD_SHIFT,
    SET_KINECT_AUTO_TILT,
    SET_KINECT_HEIGHT,
    SET_KINECT_MIRROR,
    SET_KINECT_MOTOR_LOCK,
    SET_KINECT_SEATED,
    SET_KINECT_TILT,
    SET_NECK_OFFSET,
    SET_SMOOTH,
    SET_STICK_SENS,
    SET_STICK_SRC,
    SET_XINPUT_IDX,
    SHUTDOWN_KINECT,
    SWAP_STICKS,
    TEST_HAPTIC,
    TEST_HAPTIC_L,
    TEST_HAPTIC_R,
    TOGGLE_CAM_MODE,
    TOGGLE_KINECT_AUTO_TILT,
    TOGGLE_KINECT_MIRROR,
    TOGGLE_KINECT_MOTOR_LOCK,
    TOGGLE_KINECT_SEATED,
    UNBIND_IMU_SESSION,
};
enum class DriverCommandForm { Exact, Arguments, FixedArgument, OptionalArguments };
struct DriverCommandSpec {
    DriverCommandKind kind;
    std::string_view verb;
    DriverCommandForm form;
    bool loopbackOnly;
    std::string_view fixedArgument{};
};

// One exact verb inventory for current UDP dispatch. Session and FBT
// operations are explicitly loopback-only before their dedicated handlers.
inline constexpr DriverCommandSpec kDriverCommands[] = {
    {DriverCommandKind::BIND_IMU_SESSION, "BIND_IMU_SESSION", DriverCommandForm::Arguments, true},
    {DriverCommandKind::BIND_IMU_SESSION_EXCLUSIVE, "BIND_IMU_SESSION_EXCLUSIVE", DriverCommandForm::Arguments, true},
    {DriverCommandKind::CONFIRM_YAW_NEUTRAL, "CONFIRM_YAW_NEUTRAL", DriverCommandForm::Arguments, true},
    {DriverCommandKind::FBT_AUTO, "FBT_AUTO", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_AUTO_AVATAR, "FBT_AUTO_AVATAR", DriverCommandForm::Arguments, true},
    {DriverCommandKind::FBT_CANCEL, "FBT_CANCEL", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_CAPTURE, "FBT_FREEZE_CAPTURE", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_CAPTURE_ALL, "FBT_FREEZE_CAPTURE_ALL", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_DESKTOP, "FBT_FREEZE_DESKTOP", DriverCommandForm::FixedArgument, true, "CONFIRM_HEADSET_REMOVED"},
    {DriverCommandKind::FBT_FREEZE_DESKTOP_V2, "FBT_FREEZE_DESKTOP_V2", DriverCommandForm::Arguments, true},
    {DriverCommandKind::FBT_FREEZE_RELEASE, "FBT_FREEZE_RELEASE", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_RENEW, "FBT_FREEZE_RENEW", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_RESET, "FBT_RESET", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_CAPTURE_STAT, "GET_CAPTURE_STAT", DriverCommandForm::Exact, false},
    {DriverCommandKind::GET_PRESENT_CADENCE, "GET_PRESENT_CADENCE", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_RENDER_TIMING_EVIDENCE, "GET_RENDER_TIMING_EVIDENCE", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_DISPLAY_CONTROLS, "GET_DISPLAY_CONTROLS", DriverCommandForm::Exact, false},
    {DriverCommandKind::GET_FBT_DESKTOP_V2, "GET_FBT_DESKTOP_V2", DriverCommandForm::Arguments, true},
    {DriverCommandKind::GET_FBT_FREEZE, "GET_FBT_FREEZE", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_FBT_OFFSETS, "GET_FBT_OFFSETS", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_FBT_POSES, "GET_FBT_POSES", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_FBT_PREVIEW, "GET_FBT_PREVIEW", DriverCommandForm::Arguments, true},
    {DriverCommandKind::GET_FBT_PREVIEW_V2, "GET_FBT_PREVIEW_V2", DriverCommandForm::Arguments, true},
    {DriverCommandKind::GET_IMU_SESSION, "GET_IMU_SESSION", DriverCommandForm::OptionalArguments, true},
    {DriverCommandKind::GET_KINECT_DIAG, "GET_KINECT_DIAG", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_KINECT_BUDGET, "GET_KINECT_BUDGET", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_JOINT_CONFIDENCE, "GET_JOINT_CONFIDENCE", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_KINECT_SENSORS, "GET_KINECT_SENSORS", DriverCommandForm::Arguments, true},
    {DriverCommandKind::GET_KINECT_SENSORS_V2, "GET_KINECT_SENSORS_V2", DriverCommandForm::Arguments, true},
    {DriverCommandKind::GET_PAD, "GET_PAD", DriverCommandForm::Exact, false},
    {DriverCommandKind::GET_PAD_ROUTE, "GET_PAD_ROUTE", DriverCommandForm::Arguments, true},
    {DriverCommandKind::GET_STAT, "GET_STAT", DriverCommandForm::Exact, false},
    {DriverCommandKind::GET_TELEMETRY, "GET_TELEMETRY", DriverCommandForm::Exact, false},
    {DriverCommandKind::KINECT_HEIGHT_DOWN, "KINECT_HEIGHT_DOWN", DriverCommandForm::Exact, true},
    {DriverCommandKind::KINECT_HEIGHT_UP, "KINECT_HEIGHT_UP", DriverCommandForm::Exact, true},
    {DriverCommandKind::KINECT_HEIGHT_ZERO, "KINECT_HEIGHT_ZERO", DriverCommandForm::Exact, true},
    {DriverCommandKind::KINECT_TILT_DOWN, "KINECT_TILT_DOWN", DriverCommandForm::Exact, true},
    {DriverCommandKind::KINECT_TILT_UP, "KINECT_TILT_UP", DriverCommandForm::Exact, true},
    {DriverCommandKind::KINECT_TILT_ZERO, "KINECT_TILT_ZERO", DriverCommandForm::Exact, true},
    {DriverCommandKind::MAP_AXIS, "MAP_AXIS", DriverCommandForm::Arguments, true},
    {DriverCommandKind::MAP_BTN, "MAP_BTN", DriverCommandForm::Arguments, true},
    {DriverCommandKind::MAP_AXIS_ROUTE, "MAP_AXIS_ROUTE", DriverCommandForm::Arguments, true},
    {DriverCommandKind::MAP_BTN_ROUTE, "MAP_BTN_ROUTE", DriverCommandForm::Arguments, true},
    {DriverCommandKind::PHONE_BATT, "PHONE_BATT", DriverCommandForm::Arguments, false},
    {DriverCommandKind::PING, "PING", DriverCommandForm::Exact, false},
    {DriverCommandKind::RECENTER_KINECT, "RECENTER_KINECT", DriverCommandForm::Exact, false},
    {DriverCommandKind::RENEW_IMU_SESSION, "RENEW_IMU_SESSION", DriverCommandForm::Arguments, true},
    {DriverCommandKind::RESET_FBT_OFFSETS, "RESET_FBT_OFFSETS", DriverCommandForm::Exact, true},
    {DriverCommandKind::RESET_MAP, "RESET_MAP", DriverCommandForm::Exact, true},
    {DriverCommandKind::RESET_YAW_FIX, "RESET_YAW_FIX", DriverCommandForm::Exact, false},
    {DriverCommandKind::SELECT_KINECT, "SELECT_KINECT", DriverCommandForm::Arguments, true},
    {DriverCommandKind::PREVIEW_ELBOW_FILTER, "PREVIEW_ELBOW_FILTER", DriverCommandForm::Arguments, true},
    {DriverCommandKind::CANCEL_ELBOW_PREVIEW, "CANCEL_ELBOW_PREVIEW", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_AUTO_YAW_FIX, "SET_AUTO_YAW_FIX", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_CAM_MODE, "SET_CAM_MODE", DriverCommandForm::Arguments, false},
    {DriverCommandKind::SET_CENTER_Z, "SET_CENTER_Z", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_CTRL_MODE, "SET_CTRL_MODE", DriverCommandForm::Arguments, false},
    {DriverCommandKind::SET_DEADZONE, "SET_DEADZONE", DriverCommandForm::Arguments, false},
    {DriverCommandKind::SET_FBT_OFFSETS, "SET_FBT_OFFSETS", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_FBT_PROFILE, "SET_FBT_PROFILE", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_HAPTIC, "SET_HAPTIC", DriverCommandForm::Arguments, false},
    {DriverCommandKind::SET_IPD, "SET_IPD", DriverCommandForm::Arguments, false},
    {DriverCommandKind::SET_IPD_SHIFT, "SET_IPD_SHIFT", DriverCommandForm::Arguments, false},
    {DriverCommandKind::SET_KINECT_AUTO_TILT, "SET_KINECT_AUTO_TILT", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_KINECT_HEIGHT, "SET_KINECT_HEIGHT", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_KINECT_MIRROR, "SET_KINECT_MIRROR", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_KINECT_MOTOR_LOCK, "SET_KINECT_MOTOR_LOCK", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_KINECT_SEATED, "SET_KINECT_SEATED", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_KINECT_TILT, "SET_KINECT_TILT", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_NECK_OFFSET, "SET_NECK_OFFSET", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_SMOOTH, "SET_SMOOTH", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_STICK_SENS, "SET_STICK_SENS", DriverCommandForm::Arguments, false},
    {DriverCommandKind::SET_STICK_SRC, "SET_STICK_SRC", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SET_XINPUT_IDX, "SET_XINPUT_IDX", DriverCommandForm::Arguments, true},
    {DriverCommandKind::SHUTDOWN_KINECT, "SHUTDOWN_KINECT", DriverCommandForm::Exact, true},
    {DriverCommandKind::SWAP_STICKS, "SWAP_STICKS", DriverCommandForm::Arguments, true},
    {DriverCommandKind::TEST_HAPTIC, "TEST_HAPTIC", DriverCommandForm::Exact, true},
    {DriverCommandKind::TEST_HAPTIC_L, "TEST_HAPTIC_L", DriverCommandForm::Exact, true},
    {DriverCommandKind::TEST_HAPTIC_R, "TEST_HAPTIC_R", DriverCommandForm::Exact, true},
    {DriverCommandKind::TOGGLE_CAM_MODE, "TOGGLE_CAM_MODE", DriverCommandForm::Exact, false},
    {DriverCommandKind::TOGGLE_KINECT_AUTO_TILT, "TOGGLE_KINECT_AUTO_TILT", DriverCommandForm::Exact, true},
    {DriverCommandKind::TOGGLE_KINECT_MIRROR, "TOGGLE_KINECT_MIRROR", DriverCommandForm::Exact, true},
    {DriverCommandKind::TOGGLE_KINECT_MOTOR_LOCK, "TOGGLE_KINECT_MOTOR_LOCK", DriverCommandForm::Exact, true},
    {DriverCommandKind::TOGGLE_KINECT_SEATED, "TOGGLE_KINECT_SEATED", DriverCommandForm::Exact, true},
    {DriverCommandKind::UNBIND_IMU_SESSION, "UNBIND_IMU_SESSION", DriverCommandForm::Arguments, true},
};

// The nonce correlates a reply only. Locality is checked separately.
struct DesktopV2Request {
    std::array<char,16> nonce{};
    KinectActiveRoute route{};
    uint64_t generation=0,frozenAt=0;
};
inline bool ParseDesktopV2(std::string_view args,bool lock,DesktopV2Request& out) {
    if(args.size()>=256)return false;
    DesktopV2Request request;
    if(!lock) {
        if(!KinectOpaqueHex(args,16))return false;
        std::copy(args.begin(),args.end(),request.nonce.begin());
    } else {
        // The first three fields have the same fixed grammar as SELECT_KINECT.
        constexpr std::size_t targetLength=16+1+32+1+1;
        if(args.size()<=targetLength||args[targetLength]!=' ')return false;
        KinectSelectionCommand target;
        if(!ParseKinectSensorSelect(args.substr(0,targetLength),target))return false;
        std::copy(target.nonce.begin(),target.nonce.end(),request.nonce.begin());
        std::copy(target.epoch.begin(),target.epoch.end(),request.route.epoch.begin());
        request.route.slot=target.slot;
        args.remove_prefix(targetLength+1);
        auto positive=[&](uint64_t& value) {
            auto space=args.find(' ');
            if(space==std::string_view::npos||space==0||space>20||args.front()=='0')return false;
            const auto result=std::from_chars(args.data(),args.data()+space,value);
            if(result.ec!=std::errc{}||result.ptr!=args.data()+space||!value)return false;
            args.remove_prefix(space+1);
            return true;
        };
        if(!positive(request.generation)||!positive(request.frozenAt)||args!="CONFIRM_HEADSET_REMOVED")return false;
    }
    out=request;
    return true;
}

struct DriverCommandDispatch {
    DriverCommandKind kind = DriverCommandKind::Unknown;
    bool valid = false;
    bool loopbackOnly = false;
    std::array<int,3> ints{};
    float number = 0;
    int count = 0;
    uint64_t clickMs = 0;
    DesktopV2Request desktop{};
    bool Is(DriverCommandKind expected) const { return valid && kind == expected; }
};

// Strict bounded numeric parsing; structured FBT/session payloads retain their
// dedicated semantic parsers. Optional legacy MAP_AXIS/PHONE_BATT arguments stay optional.
inline bool ParseDriverArguments(std::string_view args, DriverCommandDispatch& d) {
    using K=DriverCommandKind;
    auto floats=[&](float lo,float hi) {
        const auto p=std::from_chars(args.data(),args.data()+args.size(),d.number);
        return p.ec==std::errc{} && p.ptr==args.data()+args.size() &&
            std::isfinite(d.number) && d.number>=lo && d.number<=hi;
    };
    auto integers=[&](int minCount,int maxCount) {
        while(!args.empty()) {
            if(d.count==maxCount)return false;
            const auto space=args.find(' ');const auto token=args.substr(0,space);
            auto& v=d.ints[static_cast<std::size_t>(d.count++)];
            const auto p=std::from_chars(token.data(),token.data()+token.size(),v);
            if(p.ec!=std::errc{} || p.ptr!=token.data()+token.size())return false;
            if(space==std::string_view::npos)break;
            args.remove_prefix(space+1);
        }
        return d.count>=minCount;
    };
    auto integer=[&](int lo,int hi){return integers(1,1)&&d.ints[0]>=lo&&d.ints[0]<=hi;};
    switch(d.kind) {
    case K::CONFIRM_YAW_NEUTRAL: {
        const auto p=std::from_chars(args.data(),args.data()+args.size(),d.clickMs);
        return p.ec==std::errc{} && p.ptr==args.data()+args.size() && d.clickMs>0;
    }
    case K::GET_IMU_SESSION:case K::GET_PAD_ROUTE:return ValidImuProofRequest(args);
    case K::MAP_AXIS_ROUTE:case K::MAP_BTN_ROUTE:{PadRouteCommand request;return ParsePadRouteMap(args,d.kind==K::MAP_AXIS_ROUTE,request);}
    case K::GET_FBT_DESKTOP_V2:return ParseDesktopV2(args,false,d.desktop);
    case K::FBT_FREEZE_DESKTOP_V2:return ParseDesktopV2(args,true,d.desktop);
    case K::GET_KINECT_SENSORS:case K::GET_KINECT_SENSORS_V2: {KinectSelectionCommand request;return ParseKinectSensorQuery(args,request);}
    case K::SELECT_KINECT: {KinectSelectionCommand request;return ParseKinectSensorSelect(args,request);}
    case K::CANCEL_ELBOW_PREVIEW: {KinectSelectionCommand request;return ParseKinectSensorSelect(args,request);}
    case K::PREVIEW_ELBOW_FILTER: {ElbowPreviewCommand request;return ParseElbowPreview(args,request);}
    case K::SET_KINECT_HEIGHT:return floats(-2.0f,2.0f);
    case K::SET_IPD:return floats(.050f,.080f);
    case K::SET_NECK_OFFSET:return floats(0,.25f);
    case K::SET_DEADZONE:return floats(0,.4f);
    case K::SET_STICK_SENS:return floats(.3f,2.f);
    case K::SET_CENTER_Z:return floats(.8f,4.f);
    case K::SET_HAPTIC:return floats(0,1.f);
    case K::SET_SMOOTH:return floats(0,.9f);
    case K::SET_KINECT_TILT:return integer(-27,27);
    case K::SET_XINPUT_IDX:return integer(-1,3);
    case K::SET_CTRL_MODE:case K::SET_KINECT_MOTOR_LOCK:case K::SET_KINECT_SEATED:
    case K::SET_KINECT_AUTO_TILT:case K::SET_KINECT_MIRROR:case K::SET_AUTO_YAW_FIX:
    case K::SWAP_STICKS:return integer(0,1);
    case K::SET_STICK_SRC:return integers(2,2)&&d.ints[0]>=0&&d.ints[0]<=1&&d.ints[1]>=0&&d.ints[1]<=3;
    case K::MAP_AXIS:return integers(2,3)&&d.ints[0]>=0&&d.ints[0]<4&&d.ints[1]>=-1&&d.ints[1]<6&&
        (d.count==2||d.ints[2]==-1||d.ints[2]==1);
    case K::MAP_BTN:return integers(2,2)&&d.ints[0]>=0&&d.ints[0]<16&&d.ints[1]>=0&&d.ints[1]<=12;
    case K::PHONE_BATT:return integers(1,2)&&d.ints[0]>=0&&d.ints[0]<=100&&(d.count==1||d.ints[1]==0||d.ints[1]==1);
    case K::SET_IPD_SHIFT:case K::SET_CAM_MODE:return integers(1,1);
    default:return true;
    }
}

// Only the literal ASCII-space separator matches existing argument handlers.
// A recognized local verb remains local-only even with malformed arguments;
// tabs before the separator, case variations, and suffixes never match a verb.
inline DriverCommandDispatch ParseDriverCommand(std::string_view command) {
    const auto separator = command.find(' ');
    const auto verb = command.substr(0, separator);
    for (const auto& spec : kDriverCommands) {
        if (spec.verb != verb) continue;
        bool valid = false;
        if (spec.form == DriverCommandForm::Exact) valid = separator == std::string_view::npos;
        else if(spec.form==DriverCommandForm::OptionalArguments&&separator==std::string_view::npos)valid=true;
        else if (separator != std::string_view::npos && separator + 1 < command.size()) {
            valid = spec.form == DriverCommandForm::Arguments || spec.form == DriverCommandForm::OptionalArguments || command.substr(separator + 1) == spec.fixedArgument;
        }
        // Never allow a C-string payload parser to truncate a datagram.
        for (char c : command) if (static_cast<unsigned char>(c) < 32) valid = false;
        if(command.back()==' ' || command.find("  ")!=std::string_view::npos) valid=false;
        DriverCommandDispatch result{spec.kind,valid,spec.loopbackOnly};
        if(valid && (spec.form==DriverCommandForm::Arguments||(spec.form==DriverCommandForm::OptionalArguments&&separator!=std::string_view::npos)))
            result.valid=ParseDriverArguments(command.substr(separator+1),result);
        return result;
    }
    return {};
}

inline bool RequiresActiveKinectSensor(const DriverCommandDispatch& d) {
    if(!d.valid)return false;
    using K=DriverCommandKind;
    switch(d.kind) {
    case K::KINECT_TILT_UP:case K::KINECT_TILT_DOWN:case K::KINECT_TILT_ZERO:case K::SET_KINECT_TILT:
    case K::SET_KINECT_AUTO_TILT:case K::TOGGLE_KINECT_AUTO_TILT:
    case K::SET_KINECT_SEATED:case K::TOGGLE_KINECT_SEATED:
    case K::RECENTER_KINECT:case K::CONFIRM_YAW_NEUTRAL:
    case K::FBT_AUTO:case K::FBT_AUTO_AVATAR:case K::FBT_FREEZE_CAPTURE:case K::FBT_FREEZE_CAPTURE_ALL:
    case K::FBT_FREEZE_RENEW:case K::FBT_FREEZE_DESKTOP:case K::FBT_FREEZE_DESKTOP_V2:return true;
    default:return false;
    }
}

inline bool RequiresLoopbackDriverControl(std::string_view command) {
    return ParseDriverCommand(command).loopbackOnly;
}

// Keep malformed V2 separators out of the generic error-reply path. Only an
// exact, valid dispatch can reach the mutation in DesktopV2Reply.
inline bool IsDesktopV2Envelope(const DriverCommandDispatch& d,std::string_view command) {
    using K=DriverCommandKind;
    if(d.kind==K::GET_FBT_DESKTOP_V2||d.kind==K::FBT_FREEZE_DESKTOP_V2)return true;
    if(d.kind!=K::Unknown)return false;
    const auto first=command.find_first_not_of(" \t\r\n\v\f");
    if(first==std::string_view::npos)return false;
    command.remove_prefix(first);
    return command.find("GET_FBT_DESKTOP_V2")==0||command.find("FBT_FREEZE_DESKTOP_V2")==0;
}

inline constexpr const char* DefaultDriverCommandReply(bool valid) {
    return valid ? "OK" : "ERROR:invalid-command";
}

} // namespace vrfusion
