#pragma once
#include "eye_shift_regions.h"
#include <charconv>
#include <string>
#include <string_view>

namespace vrfusion {

constexpr int kMaxDisplayShift=100;
enum class DisplayCommandKind { None, Shift, Camera, ToggleCamera, Query };
struct DisplayCommand {
    DisplayCommandKind kind = DisplayCommandKind::None;
    bool valid = false;
    int value = 0;
};

// These user-visible settings require exact ACK rather than generic OK:
// malformed or partially parsed requests must not silently change the driver.
inline DisplayCommand ParseDisplayCommand(std::string_view command) {
    if(command=="GET_DISPLAY_CONTROLS") return {DisplayCommandKind::Query,true,0};
    if(command=="TOGGLE_CAM_MODE") return {DisplayCommandKind::ToggleCamera,true,0};
    const std::string_view shift="SET_IPD_SHIFT", camera="SET_CAM_MODE";
    const bool isShift=command.substr(0,shift.size())==shift;
    const bool isCamera=command.substr(0,camera.size())==camera;
    if(!isShift&&!isCamera)return {};
    DisplayCommand result{isShift?DisplayCommandKind::Shift:DisplayCommandKind::Camera,false,0};
    const auto length=isShift?shift.size():camera.size();
    if(command.size()<=length+1 || command[length]!=' ')return result;
    const char* first=command.data()+length+1;
    const char* last=command.data()+command.size();
    int value=0;
    const auto parsed=std::from_chars(first,last,value);
    if(parsed.ec!=std::errc{} || parsed.ptr!=last)return result;
    result.valid=true;
    result.value=isShift?(value < -kMaxDisplayShift ? -kMaxDisplayShift :
        (value>kMaxDisplayShift?kMaxDisplayShift:value)):(value<0?0:(value>4?4:value));
    return result;
}

inline std::string FormatDisplayControls(int shift,int cameraMode,bool cameraReady) {
    return "DISPLAY_CONTROLS:SHIFT="+std::to_string(shift)+";CAM_MODE="+
        std::to_string(cameraMode)+";CAM_READY="+((cameraMode!=0 && cameraReady)?"1":"0");
}

} // namespace vrfusion
