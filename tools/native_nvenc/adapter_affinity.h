#pragma once
#include <cstdint>
#include <string>
#include <stdexcept>
#include "../../driver_vrfusion/src/error_catalog.h"

namespace vrfusion_native {
// N5/Q3: classify only a completed successful adapter enumeration. An
// incomplete enumeration or a later D3D/NVENC failure says nothing about
// whether a matching NVIDIA adapter was available.
struct AdapterKey {
    int32_t high;
    uint32_t low;
    constexpr bool operator==(AdapterKey other) const noexcept {
        return high==other.high && low==other.low;
    }
};
class AdapterAffinity {
    AdapterKey producer_;
    bool seenNvidia_=false, matched_=false;
public:
    explicit constexpr AdapterAffinity(AdapterKey producer) noexcept : producer_(producer) {}
    constexpr bool SameProducer(AdapterKey current) const noexcept {return current==producer_;}
    constexpr bool MatchesDevice(uint32_t vendor,AdapterKey actual) const noexcept {return vendor==0x10de&&SameProducer(actual);}
    constexpr bool Observe(uint32_t vendor, AdapterKey candidate) noexcept {
        if(vendor!=0x10de)return false;
        seenNvidia_=true;
        if(!SameProducer(candidate))return false;
        matched_=true;
        return true;
    }
    constexpr vrfusion::DiagnosticCode FailureCode(bool enumerationComplete) const noexcept {
        using Code=vrfusion::DiagnosticCode;
        if(!enumerationComplete||matched_)return Code::UNKNOWN;
        return seenNvidia_?Code::ADAPTER_LUID_MISMATCH:Code::NO_NVIDIA_ADAPTER;
    }
};
inline std::string AdapterFailureText(vrfusion::DiagnosticCode code) {
    // Existing launcher treats this as ordinary GPU_NATIVE_FAILED reason.
    // The fixed canonical code/symbol contain no raw LUID/vendor detail.
    using Code=vrfusion::DiagnosticCode;
    if(code!=Code::NO_NVIDIA_ADAPTER&&code!=Code::ADAPTER_LUID_MISMATCH)
        return "matching NVIDIA adapter unavailable";
    const auto id=static_cast<uint16_t>(code);
    return std::string("matching NVIDIA adapter unavailable [")+std::to_string(id)+
        ":"+vrfusion::DiagnosticSymbol(id)+"]";
}
inline const char* AdapterFailureMarker(vrfusion::DiagnosticCode code) noexcept {
    using Code=vrfusion::DiagnosticCode;
    if(code==Code::NO_NVIDIA_ADAPTER)return "GPU_NATIVE_ADAPTER_V1 200 END_ADAPTER";
    if(code==Code::ADAPTER_LUID_MISMATCH)return "GPU_NATIVE_ADAPTER_V1 201 END_ADAPTER";
    return nullptr;
}
class AdapterAffinityError final:public std::runtime_error {
public:
    const vrfusion::DiagnosticCode code;
    explicit AdapterAffinityError(vrfusion::DiagnosticCode value):std::runtime_error(AdapterFailureText(value)),code(value){}
};
}
