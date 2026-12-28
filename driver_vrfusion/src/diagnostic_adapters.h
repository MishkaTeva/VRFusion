#pragma once
#include <optional>
#include "error_catalog.h"
#include "mirror_lifecycle.h"

namespace vrfusion {

// Pure non-intrusive diagnostic adapters from existing typed outcomes to I1 codes.
// Success outcomes return std::nullopt and are NEVER encoded as UNKNOWN errors.
constexpr std::optional<DiagnosticCode> MapMirrorStartResult(MirrorWorkerLifecycle::StartResult result) noexcept {
    switch (result) {
        case MirrorWorkerLifecycle::StartResult::Started:
            return std::nullopt;
        case MirrorWorkerLifecycle::StartResult::AlreadyRunning:
            return DiagnosticCode::RESOURCE_BUSY;
        case MirrorWorkerLifecycle::StartResult::Failed:
            return DiagnosticCode::OWNERSHIP_UNKNOWN;
    }
    return DiagnosticCode::UNKNOWN;
}

} // namespace vrfusion
