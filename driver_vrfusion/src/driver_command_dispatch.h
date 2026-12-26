#pragma once
#include <string_view>
#include <charconv>
#include <cmath>
#include <array>
#include <cstddef>
#include <limits>

namespace vrfusion {

enum class DriverCommandKind {
    Unknown,
    BIND_IMU_SESSION,
    FBT_AUTO,
    FBT_AUTO_AVATAR,
    FBT_CANCEL,
    FBT_FREEZE_CAPTURE,
    FBT_FREEZE_CAPTURE_ALL,
    FBT_FREEZE_DESKTOP,
    FBT_FREEZE_RELEASE,
    FBT_FREEZE_RENEW,
    FBT_RESET,
    GET_CAPTURE_STAT,
    GET_DISPLAY_CONTROLS,
    GET_FBT_FREEZE,
    GET_FBT_OFFSETS,
    GET_FBT_POSES,
    GET_IMU_SESSION,
    GET_PAD,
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
    PHONE_BATT,
    PING,
    RECENTER_KINECT,
    RENEW_IMU_SESSION,
    RESET_FBT_OFFSETS,
    RESET_MAP,
    RESET_YAW_FIX,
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
enum class DriverCommandForm { Exact, Arguments, FixedArgument };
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
    {DriverCommandKind::FBT_AUTO, "FBT_AUTO", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_AUTO_AVATAR, "FBT_AUTO_AVATAR", DriverCommandForm::Arguments, true},
    {DriverCommandKind::FBT_CANCEL, "FBT_CANCEL", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_CAPTURE, "FBT_FREEZE_CAPTURE", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_CAPTURE_ALL, "FBT_FREEZE_CAPTURE_ALL", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_DESKTOP, "FBT_FREEZE_DESKTOP", DriverCommandForm::FixedArgument, true, "CONFIRM_HEADSET_REMOVED"},
    {DriverCommandKind::FBT_FREEZE_RELEASE, "FBT_FREEZE_RELEASE", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_FREEZE_RENEW, "FBT_FREEZE_RENEW", DriverCommandForm::Exact, true},
    {DriverCommandKind::FBT_RESET, "FBT_RESET", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_CAPTURE_STAT, "GET_CAPTURE_STAT", DriverCommandForm::Exact, false},
    {DriverCommandKind::GET_DISPLAY_CONTROLS, "GET_DISPLAY_CONTROLS", DriverCommandForm::Exact, false},
    {DriverCommandKind::GET_FBT_FREEZE, "GET_FBT_FREEZE", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_FBT_OFFSETS, "GET_FBT_OFFSETS", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_FBT_POSES, "GET_FBT_POSES", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_IMU_SESSION, "GET_IMU_SESSION", DriverCommandForm::Exact, true},
    {DriverCommandKind::GET_PAD, "GET_PAD", DriverCommandForm::Exact, false},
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
    {DriverCommandKind::PHONE_BATT, "PHONE_BATT", DriverCommandForm::Arguments, false},
    {DriverCommandKind::PING, "PING", DriverCommandForm::Exact, false},
    {DriverCommandKind::RECENTER_KINECT, "RECENTER_KINECT", DriverCommandForm::Exact, false},
    {DriverCommandKind::RENEW_IMU_SESSION, "RENEW_IMU_SESSION", DriverCommandForm::Arguments, true},
    {DriverCommandKind::RESET_FBT_OFFSETS, "RESET_FBT_OFFSETS", DriverCommandForm::Exact, true},
    {DriverCommandKind::RESET_MAP, "RESET_MAP", DriverCommandForm::Exact, true},
    {DriverCommandKind::RESET_YAW_FIX, "RESET_YAW_FIX", DriverCommandForm::Exact, false},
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

struct DriverCommandDispatch {
    DriverCommandKind kind = DriverCommandKind::Unknown;
    bool valid = false;
    bool loopbackOnly = false;
    std::array<int,3> ints{};
    float number = 0;
    int count = 0;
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
        else if (separator != std::string_view::npos && separator + 1 < command.size()) {
            valid = spec.form == DriverCommandForm::Arguments || command.substr(separator + 1) == spec.fixedArgument;
        }
        // Never allow a C-string payload parser to truncate a datagram.
        for (char c : command) if (static_cast<unsigned char>(c) < 32) valid = false;
        if(command.back()==' ' || command.find("  ")!=std::string_view::npos) valid=false;
        DriverCommandDispatch result{spec.kind,valid,spec.loopbackOnly};
        if(valid && spec.form==DriverCommandForm::Arguments) result.valid=ParseDriverArguments(command.substr(separator+1),result);
        return result;
    }
    return {};
}

inline bool RequiresLoopbackDriverControl(std::string_view command) {
    return ParseDriverCommand(command).loopbackOnly;
}

inline constexpr const char* DefaultDriverCommandReply(bool valid) {
    return valid ? "OK" : "ERROR:invalid-command";
}

} // namespace vrfusion
