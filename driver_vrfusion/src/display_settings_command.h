#pragma once
#include "driver_command_dispatch.h"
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
inline DisplayCommand DisplayCommandFromDispatch(const DriverCommandDispatch& d) {
    using K=DriverCommandKind;
    switch(d.kind){
    case K::GET_DISPLAY_CONTROLS:return {DisplayCommandKind::Query,d.valid,0};
    case K::TOGGLE_CAM_MODE:return {DisplayCommandKind::ToggleCamera,d.valid,0};
    case K::SET_IPD_SHIFT:{
        const int value=d.ints[0];
        return {DisplayCommandKind::Shift,d.valid,value < -kMaxDisplayShift ? -kMaxDisplayShift : (value>kMaxDisplayShift?kMaxDisplayShift:value)};
    }
    case K::SET_CAM_MODE:{
        const int value=d.ints[0];return {DisplayCommandKind::Camera,d.valid,value<0?0:(value>4?4:value)};
    }
    default:return {};
    }
}
inline DisplayCommand ParseDisplayCommand(std::string_view command) {
    return DisplayCommandFromDispatch(ParseDriverCommand(command));
}

inline std::string FormatDisplayControls(int shift,int cameraMode,bool cameraReady) {
    return "DISPLAY_CONTROLS:SHIFT="+std::to_string(shift)+";CAM_MODE="+
        std::to_string(cameraMode)+";CAM_READY="+((cameraMode!=0 && cameraReady)?"1":"0");
}

} // namespace vrfusion
