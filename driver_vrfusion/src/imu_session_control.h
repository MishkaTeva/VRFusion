#pragma once
#include "driver_command_dispatch.h"
#include <string>
#include <string_view>

namespace vrfusion {
// Dedicated exact loopback lease command seam, used by the real driver and
// host tests. Caller serializes the authority and performs expiry/reset
// before writing any ACK; this result contains no raw authentication data.
struct ImuSessionControlResult { std::string reply; bool reset=false; };
inline ImuSessionControlResult HandleImuSessionControl(ImuSession& session,
    std::string_view command,bool local,uint64_t now,std::string_view epochCandidate={},uint64_t acceptedStamp=0) {
    if(!local){++session.cmdRejected;return {"ERROR:local-only",false};}
    const auto dispatch=ParseDriverCommand(command);
    using K=DriverCommandKind;
    if(!dispatch.valid)return {"ERROR:invalid-imu-session",false};
    const auto sep=command.find(' ');
    const auto args=sep==std::string_view::npos?std::string_view{}:command.substr(sep+1);
    if(dispatch.Is(K::GET_IMU_SESSION))return {session.FormatStatus(now,args,acceptedStamp),false};
    if(dispatch.Is(K::BIND_IMU_SESSION)||dispatch.Is(K::BIND_IMU_SESSION_EXCLUSIVE)){
        const auto pos=args.find(' ');
        if(pos==std::string_view::npos)return {"ERROR:invalid-imu-session",false};
        const std::string ip(args.substr(0,pos)),nonce(args.substr(pos+1));
        uint32_t parsedIp=0;
        if(!ParseImuSessionIp(ip,parsedIp)||!ValidImuSessionNonce(nonce))return {"ERROR:invalid-imu-session",false};
        bool changed=false;
        const bool exclusive=dispatch.Is(K::BIND_IMU_SESSION_EXCLUSIVE);
        if(exclusive&&!ValidImuProofHex(nonce,32))return {"ERROR:invalid-imu-session",false};
        const bool bound=exclusive?session.BindExclusive(ip,nonce,now,changed,epochCandidate):session.Bind(ip,nonce,now,changed,epochCandidate);
        if(bound)return {exclusive?"OK:IMU_SESSION_EXCLUSIVE_BOUND":"OK:IMU_SESSION_BOUND",changed};
        return {"ERROR:imu-session-mismatch",false};
    }
    if(dispatch.Is(K::RENEW_IMU_SESSION)||dispatch.Is(K::UNBIND_IMU_SESSION)){
        const std::string nonce(args);
        if(!ValidImuSessionNonce(nonce))return {"ERROR:invalid-imu-session",false};
        if(dispatch.Is(K::RENEW_IMU_SESSION))
            return {session.Renew(nonce,now)?"OK:IMU_SESSION_RENEWED":"ERROR:imu-session-mismatch",false};
        if(session.Unbind(nonce,now))return {"OK:IMU_SESSION_UNBOUND",true};
        return {"ERROR:imu-session-mismatch",false};
    }
    return {"ERROR:invalid-imu-session",false};
}
} // namespace vrfusion
