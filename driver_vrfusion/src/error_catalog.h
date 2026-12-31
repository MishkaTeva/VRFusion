#pragma once
#include <array>
#include <cstdint>

namespace vrfusion {

// Canonical whitelist-only diagnostic error catalog (schema_version = 1).
// Must stay byte-for-byte consistent with tools/diagnostics/error_catalog.json.
// Never store raw exception messages, file paths, hostnames, IPs, tokens, or serials.
inline constexpr uint16_t kDiagnosticSchemaVersion = 1;

enum class DiagnosticSeverity : uint8_t { Info = 0, Warn = 1, Error = 2, Critical = 3 };
enum class DiagnosticOrigin : uint8_t {
    Unknown = 0,
    TransportControl = 1,
    VideoPipeline = 2,
    AudioPipeline = 3,
    TrackingInput = 4,
};
enum class DiagnosticRetryClass : uint8_t {
    None = 0,
    ImmediateOnce = 1,
    Backoff = 2,
    UserAction = 3,
    FatalStop = 4,
};
enum class DiagnosticCapabilityImpact : uint8_t {
    None = 0,
    DegradedVideo = 1,
    DegradedAudio = 2,
    DegradedTracking = 3,
    SessionStopped = 4,
    Unknown = 5,
};

enum class DiagnosticCode : uint16_t {
    UNKNOWN = 0,
    ACK_TIMEOUT = 100,
    LEASE_EXPIRED = 101,
    LEASE_STALE_EPOCH = 102,
    FOREIGN_OWNER_DENIED = 103,
    COMMAND_QUEUE_FULL = 104,
    UDP_SILENT_CAUSE_UNKNOWN = 105,
    INVALID_INPUT = 106,
    RESOURCE_BUSY = 107,
    OWNERSHIP_UNKNOWN = 108,
    SKIPPED_ACTIVE_SESSION = 109,
    ADB_SELECTED_UNAVAILABLE = 110,
    ADB_SELECTION_AMBIGUOUS = 111,
    WINDOWS_SLEEP_BIAS = 112,
    WINDOWS_POWER_CLOCK_UNKNOWN = 113,
    DIRECT_LAN_UNAVAILABLE = 114,
    NO_NVIDIA_ADAPTER = 200,
    ADAPTER_LUID_MISMATCH = 201,
    DEVICE_REMOVED = 202,
    NVENC_INIT_FAILED = 203,
    DECODER_CONFIG_FAILED = 204,
    COLOR_MODE_REVOKED = 205,
    VIDEO_PEER_READY_REJECTED = 206,
    VIDEO_PEER_READY_TIMEOUT = 207,
    LEASE_PIPE_REJECTED = 300,
    CAPTURE_BUSY_TIMEOUT = 301,
    CAPTURE_UNCERTAIN_QUARANTINE = 302,
    MIC_PERMISSION_OR_FGS_DENIED = 303,
    IMU_SESSION_UNBOUND = 400,
    KINECT_UNAVAILABLE = 401,
    FLOOR_UNMEASURED_OR_NO_DEPTH = 402,
};

struct DiagnosticEntry {
    DiagnosticCode code;
    const char* symbol;
    DiagnosticSeverity severity;
    DiagnosticOrigin origin;
    DiagnosticRetryClass retryClass;
    const char* remediationKey;
    DiagnosticCapabilityImpact impact;
};

inline constexpr std::array<DiagnosticEntry, 31> kDiagnosticCatalog = {{
    { DiagnosticCode::UNKNOWN, "UNKNOWN", DiagnosticSeverity::Error, DiagnosticOrigin::Unknown, DiagnosticRetryClass::UserAction, "diag.remediation.unknown", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::ACK_TIMEOUT, "ACK_TIMEOUT", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::Backoff, "diag.remediation.ack_timeout", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::LEASE_EXPIRED, "LEASE_EXPIRED", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::Backoff, "diag.remediation.lease_expired", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::LEASE_STALE_EPOCH, "LEASE_STALE_EPOCH", DiagnosticSeverity::Info, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::None, "diag.remediation.lease_stale_epoch", DiagnosticCapabilityImpact::None },
    { DiagnosticCode::FOREIGN_OWNER_DENIED, "FOREIGN_OWNER_DENIED", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::None, "diag.remediation.foreign_owner_denied", DiagnosticCapabilityImpact::None },
    { DiagnosticCode::COMMAND_QUEUE_FULL, "COMMAND_QUEUE_FULL", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::ImmediateOnce, "diag.remediation.command_queue_full", DiagnosticCapabilityImpact::None },
    { DiagnosticCode::UDP_SILENT_CAUSE_UNKNOWN, "UDP_SILENT_CAUSE_UNKNOWN", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.udp_silent_unknown", DiagnosticCapabilityImpact::DegradedTracking },
    { DiagnosticCode::INVALID_INPUT, "INVALID_INPUT", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::None, "diag.remediation.invalid_input", DiagnosticCapabilityImpact::None },
    { DiagnosticCode::RESOURCE_BUSY, "RESOURCE_BUSY", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::Backoff, "diag.remediation.resource_busy", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::OWNERSHIP_UNKNOWN, "OWNERSHIP_UNKNOWN", DiagnosticSeverity::Error, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.ownership_unknown", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::SKIPPED_ACTIVE_SESSION, "SKIPPED_ACTIVE_SESSION", DiagnosticSeverity::Info, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.skipped_active_session", DiagnosticCapabilityImpact::None },
    { DiagnosticCode::ADB_SELECTED_UNAVAILABLE, "ADB_SELECTED_UNAVAILABLE", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.adb_selected_unavailable", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::ADB_SELECTION_AMBIGUOUS, "ADB_SELECTION_AMBIGUOUS", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.adb_selection_ambiguous", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::WINDOWS_SLEEP_BIAS, "WINDOWS_SLEEP_BIAS", DiagnosticSeverity::Error, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.windows_sleep_bias", DiagnosticCapabilityImpact::SessionStopped },
    { DiagnosticCode::WINDOWS_POWER_CLOCK_UNKNOWN, "WINDOWS_POWER_CLOCK_UNKNOWN", DiagnosticSeverity::Error, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.windows_power_clock_unknown", DiagnosticCapabilityImpact::SessionStopped },
    { DiagnosticCode::DIRECT_LAN_UNAVAILABLE, "DIRECT_LAN_UNAVAILABLE", DiagnosticSeverity::Warn, DiagnosticOrigin::TransportControl, DiagnosticRetryClass::UserAction, "diag.remediation.direct_lan_unavailable", DiagnosticCapabilityImpact::Unknown },
    { DiagnosticCode::NO_NVIDIA_ADAPTER, "NO_NVIDIA_ADAPTER", DiagnosticSeverity::Error, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.no_nvidia_adapter", DiagnosticCapabilityImpact::DegradedVideo },
    { DiagnosticCode::ADAPTER_LUID_MISMATCH, "ADAPTER_LUID_MISMATCH", DiagnosticSeverity::Error, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.adapter_luid_mismatch", DiagnosticCapabilityImpact::DegradedVideo },
    { DiagnosticCode::DEVICE_REMOVED, "DEVICE_REMOVED", DiagnosticSeverity::Critical, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::Backoff, "diag.remediation.device_removed", DiagnosticCapabilityImpact::SessionStopped },
    { DiagnosticCode::NVENC_INIT_FAILED, "NVENC_INIT_FAILED", DiagnosticSeverity::Error, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::Backoff, "diag.remediation.nvenc_init_failed", DiagnosticCapabilityImpact::DegradedVideo },
    { DiagnosticCode::DECODER_CONFIG_FAILED, "DECODER_CONFIG_FAILED", DiagnosticSeverity::Error, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.decoder_config_failed", DiagnosticCapabilityImpact::DegradedVideo },
    { DiagnosticCode::COLOR_MODE_REVOKED, "COLOR_MODE_REVOKED", DiagnosticSeverity::Warn, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.color_mode_revoked", DiagnosticCapabilityImpact::DegradedVideo },
    { DiagnosticCode::VIDEO_PEER_READY_REJECTED, "VIDEO_PEER_READY_REJECTED", DiagnosticSeverity::Error, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.video_peer_ready_rejected", DiagnosticCapabilityImpact::SessionStopped },
    { DiagnosticCode::VIDEO_PEER_READY_TIMEOUT, "VIDEO_PEER_READY_TIMEOUT", DiagnosticSeverity::Error, DiagnosticOrigin::VideoPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.video_peer_ready_timeout", DiagnosticCapabilityImpact::SessionStopped },
    { DiagnosticCode::LEASE_PIPE_REJECTED, "LEASE_PIPE_REJECTED", DiagnosticSeverity::Warn, DiagnosticOrigin::AudioPipeline, DiagnosticRetryClass::None, "diag.remediation.lease_pipe_rejected", DiagnosticCapabilityImpact::DegradedAudio },
    { DiagnosticCode::CAPTURE_BUSY_TIMEOUT, "CAPTURE_BUSY_TIMEOUT", DiagnosticSeverity::Warn, DiagnosticOrigin::AudioPipeline, DiagnosticRetryClass::Backoff, "diag.remediation.capture_busy_timeout", DiagnosticCapabilityImpact::DegradedAudio },
    { DiagnosticCode::CAPTURE_UNCERTAIN_QUARANTINE, "CAPTURE_UNCERTAIN_QUARANTINE", DiagnosticSeverity::Error, DiagnosticOrigin::AudioPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.capture_uncertain_quarantine", DiagnosticCapabilityImpact::DegradedAudio },
    { DiagnosticCode::MIC_PERMISSION_OR_FGS_DENIED, "MIC_PERMISSION_OR_FGS_DENIED", DiagnosticSeverity::Warn, DiagnosticOrigin::AudioPipeline, DiagnosticRetryClass::UserAction, "diag.remediation.mic_permission_denied", DiagnosticCapabilityImpact::DegradedAudio },
    { DiagnosticCode::IMU_SESSION_UNBOUND, "IMU_SESSION_UNBOUND", DiagnosticSeverity::Info, DiagnosticOrigin::TrackingInput, DiagnosticRetryClass::Backoff, "diag.remediation.imu_session_unbound", DiagnosticCapabilityImpact::DegradedTracking },
    { DiagnosticCode::KINECT_UNAVAILABLE, "KINECT_UNAVAILABLE", DiagnosticSeverity::Warn, DiagnosticOrigin::TrackingInput, DiagnosticRetryClass::Backoff, "diag.remediation.kinect_unavailable", DiagnosticCapabilityImpact::DegradedTracking },
    { DiagnosticCode::FLOOR_UNMEASURED_OR_NO_DEPTH, "FLOOR_UNMEASURED_OR_NO_DEPTH", DiagnosticSeverity::Warn, DiagnosticOrigin::TrackingInput, DiagnosticRetryClass::None, "diag.remediation.floor_or_no_depth", DiagnosticCapabilityImpact::DegradedTracking },
}};

// Fail-closed lookup: any unknown or future code ID maps to UNKNOWN (0).
constexpr const DiagnosticEntry& LookupDiagnosticError(uint16_t codeId) noexcept {
    for (const auto& entry : kDiagnosticCatalog) {
        if (static_cast<uint16_t>(entry.code) == codeId) return entry;
    }
    return kDiagnosticCatalog[0];
}

// Boundary-checked lookup: rejects schema mismatch and out-of-range raw IDs
// BEFORE any narrowing to uint16_t (e.g., -1, 65536, 65636 all map to UNKNOWN).
constexpr const DiagnosticEntry& LookupDiagnosticErrorChecked(int64_t rawCode, uint32_t schemaVersion) noexcept {
    if (schemaVersion != kDiagnosticSchemaVersion) return kDiagnosticCatalog[0];
    if (rawCode < 0 || rawCode > 65535) return kDiagnosticCatalog[0];
    return LookupDiagnosticError(static_cast<uint16_t>(rawCode));
}

// Returns strictly static whitelisted symbol; arbitrary caller text is never accepted.
constexpr const char* DiagnosticSymbol(uint16_t codeId) noexcept {
    return LookupDiagnosticError(codeId).symbol;
}

constexpr const char* DiagnosticSymbolChecked(int64_t rawCode, uint32_t schemaVersion) noexcept {
    return LookupDiagnosticErrorChecked(rawCode, schemaVersion).symbol;
}

} // namespace vrfusion
