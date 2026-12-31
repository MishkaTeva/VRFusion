// Optional ABI proof against the exact upstream Valve v2.15.6 C API header.
// Define VRFUSION_OPENVR_CAPI_HEADER to the quoted local path of that header.
// Source: https://github.com/ValveSoftware/openvr/blob/v2.15.6/headers/openvr_capi.h
// SHA256: 3d32d8eb5bcbe2e250610123aee8142c68f0e7d4da823f87513b6a2a333078d7
#include <cstddef>
#include <cstring>
#include <type_traits>
#ifndef __OPENVR_API_FLAT_H__
#include VRFUSION_OPENVR_CAPI_HEADER
#endif
static_assert(sizeof(TrackedDevicePose_t)==80&&alignof(TrackedDevicePose_t)==4);
static_assert(offsetof(TrackedDevicePose_t,mDeviceToAbsoluteTracking)==0);
static_assert(offsetof(TrackedDevicePose_t,vVelocity)==48&&offsetof(TrackedDevicePose_t,vAngularVelocity)==60);
static_assert(offsetof(TrackedDevicePose_t,eTrackingResult)==72&&offsetof(TrackedDevicePose_t,bPoseIsValid)==76&&offsetof(TrackedDevicePose_t,bDeviceIsConnected)==77);
static_assert(offsetof(VR_IVRSystem_FnTable,GetDeviceToAbsoluteTrackingPose)==12*sizeof(void*));
static_assert(offsetof(VR_IVRSystem_FnTable,GetRawZeroPoseToStandingAbsoluteTrackingPose)==14*sizeof(void*));
static_assert(ETrackingUniverseOrigin_TrackingUniverseStanding==1&&ETrackingResult_TrackingResult_Running_OK==200);
using Fn=void (OPENVR_FNTABLE_CALLTYPE *)(ETrackingUniverseOrigin,float,TrackedDevicePose_t*,uint32_t);
static_assert(std::is_same_v<decltype(VR_IVRSystem_FnTable::GetDeviceToAbsoluteTrackingPose),Fn>);
using Origin=HmdMatrix34_t (OPENVR_FNTABLE_CALLTYPE *)();
static_assert(std::is_same_v<decltype(VR_IVRSystem_FnTable::GetRawZeroPoseToStandingAbsoluteTrackingPose),Origin>);
int main(){return std::strcmp(IVRSystem_Version,"IVRSystem_026")||std::strcmp(IVROverlay_Version,"IVROverlay_028");}
