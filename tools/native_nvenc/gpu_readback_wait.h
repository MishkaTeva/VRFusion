#pragma once
#include <chrono>
#include <stdexcept>
#include <type_traits>
#include <utility>
#ifdef _WIN32
#include <d3d11.h>
#include <string>
#endif

namespace vrfusion_native::metadata_readback {
using Clock=std::chrono::steady_clock;
inline constexpr auto kBudget=std::chrono::seconds(1);
// Secondary cap for a broken/non-yielding poll wait or stalled clock. With
// the normal private 1ms wait the absolute clock budget dominates.
inline constexpr unsigned kMaxProbes=2048;

class Budget {
    using Duration=Clock::duration;
    using Unsigned=std::make_unsigned_t<Duration::rep>;
    Clock::time_point start_,last_;
public:
    explicit Budget(Clock::time_point start) noexcept:start_(start),last_(start){}
    void Check(Clock::time_point now){
        if(now<last_)throw std::runtime_error("GPU metadata readback clock regressed; abandon generation");
        // Unsigned elapsed arithmetic avoids signed overflow even when a
        // synthetic clock crosses the full representable ordered range.
        const auto elapsed=static_cast<Unsigned>(now.time_since_epoch().count())-
                           static_cast<Unsigned>(start_.time_since_epoch().count());
        const auto limit=static_cast<Unsigned>(std::chrono::duration_cast<Duration>(kBudget).count());
        if(elapsed>=limit)throw std::runtime_error("GPU metadata readback timeout; abandon generation");
        last_=now;
    }
};

// One local software deadline for all nonblocking Map attempts plus compact
// copy/Unmap and owner observations. A vendor call already entered cannot be
// interrupted; a late return must not publish metadata. TryMap returns true
// exactly for a successfully acquired mapping, false for still drawing, or
// throws a terminal native error. Read copies only a value, not a mapped
// pointer. Current may throw on cancellation, owner or power-clock loss.
template<class Current,class TryMap,class Read,class Unmap,class Wait,class Now>
auto Copy(Current&& current,TryMap&& tryMap,Read&& read,Unmap&& unmap,Wait&& wait,Now&& now){
    using Result=decltype(read());
    static_assert(!std::is_reference_v<Result>&&!std::is_pointer_v<Result>&&std::is_trivially_copyable_v<Result>,
                  "readback must copy compact value data");
    Budget budget(now());
    const auto checkedCurrent=[&](){budget.Check(now());current();budget.Check(now());};
    for(unsigned attempt=0;attempt<kMaxProbes;++attempt){
        checkedCurrent();
        if(!tryMap()){
            checkedCurrent();
            if(attempt+1<kMaxProbes)wait();
            continue;
        }
        bool mapped=true;
        try{
            checkedCurrent();
            auto value=read();
            checkedCurrent();
            mapped=false; // never retry an entered Unmap, even on failure
            unmap();
            checkedCurrent();
            return value;
        }catch(...){
            if(mapped)unmap();
            throw;
        }
    }
    throw std::runtime_error("GPU metadata readback probe limit; abandon generation");
}

#ifdef _WIN32
// Context/resource templates permit testing the exact Map mode/flags/error
// dispatch and one-Unmap semantics with fake D3D calls, no device required.
template<class Context,class Resource,class Current,class Read,class Wait,class Now>
auto CopyStaging(Context* ctx,Resource* staging,const char* operation,
                 Current&& current,Read&& read,Wait&& wait,Now&& now){
    D3D11_MAPPED_SUBRESOURCE mapped{};
    const auto tryMap=[&](){
        mapped={};
        const HRESULT hr=ctx->Map(staging,0,D3D11_MAP_READ,D3D11_MAP_FLAG_DO_NOT_WAIT,&mapped);
        if(hr==DXGI_ERROR_WAS_STILL_DRAWING)return false;
        if(hr!=S_OK)throw std::runtime_error(std::string(operation)+" HRESULT="+std::to_string(static_cast<unsigned>(hr)));
        return true;
    };
    return Copy(std::forward<Current>(current),tryMap,[&](){
        if(!mapped.pData)throw std::runtime_error("GPU metadata readback null mapping");
        return read(static_cast<const void*>(mapped.pData));
    },[&]{ctx->Unmap(staging,0);},std::forward<Wait>(wait),std::forward<Now>(now));
}
#endif
}
