#pragma once
#include "../h2_tls/h2_tls_abi.h"
#include "h2_sender_session.h"
#include <array>
#include <memory>
#include <string>
#include <string_view>

#ifdef _WIN32
namespace vrfusion_native::h2 {
inline H2SelectedScope NativeScope(const Scope& s)noexcept{return {s.attempt,s.revision,static_cast<uint64_t>(s.generation),s.epoch,static_cast<uint32_t>(s.codec),static_cast<uint32_t>(s.width),static_cast<uint32_t>(s.height),static_cast<uint32_t>(s.fpsMilli)};}
// RAII bridge for the concrete selected Windows ADB/TLS ABI. The coordinator
// must preserve this same instance from displayed PC fingerprint to stream.
class SelectedSenderTransport final:public SenderTransport{
    H2SelectedHandle* handle_=nullptr;
    std::optional<Scope> scope_;std::function<bool()> source_;
    explicit SelectedSenderTransport(H2SelectedHandle* h):handle_(h){}
    bool SourceCurrent()noexcept{
        if(!scope_||!source_)return false;
        try{if(source_())return true;}catch(...){}
        // A failed source lease is terminal, even if a later probe would pass.
        Close();
        return false;
    }
public:
    static std::unique_ptr<SelectedSenderTransport> Begin(std::wstring_view adb,H2SelectedRoute route,H2SelectedCallbacks callbacks){
        static_assert(sizeof(wchar_t)==sizeof(uint16_t));
        auto* raw=h2_selected_begin(reinterpret_cast<const uint16_t*>(adb.data()),adb.size(),route,callbacks);
        if(!raw)return {};
        try{return std::unique_ptr<SelectedSenderTransport>(new SelectedSenderTransport(raw));}catch(...){h2_selected_free(raw);throw;}
    }
    ~SelectedSenderTransport()override{if(handle_)h2_selected_free(handle_);}
    SelectedSenderTransport(const SelectedSenderTransport&)=delete;SelectedSenderTransport& operator=(const SelectedSenderTransport&)=delete;
    bool PublicPin(std::array<uint8_t,32>& out)const noexcept{return h2_selected_pin(handle_,out.data(),out.size())==1;}
    bool Prepare(unsigned timeout=5000)noexcept{return h2_selected_prepare(handle_,timeout)==1;}
    bool Open(const Scope& s,unsigned timeout=5000)noexcept{if(scope_||!s.Valid()||h2_selected_open(handle_,NativeScope(s),timeout)!=1){Close();return false;}scope_=s;return true;}
    const std::optional<Scope>& Intent()const noexcept{return scope_;}
    bool BindSourceFence(std::function<bool()> source){if(!scope_||source_||!source){Close();return false;}source_=std::move(source);return SourceCurrent();}
    std::string Challenge()const{
        std::array<uint8_t,16> b{};if(h2_selected_challenge(handle_,b.data(),b.size())!=1)return {};
        static constexpr char hex[]="0123456789abcdef";std::string value;value.reserve(32);for(auto n:b){value+=hex[n>>4];value+=hex[n&15];}return value;
    }
    // Both ABI calls can consult the selected owner. Its source may retire
    // during the call, before admission or the first byte of a write.
    bool Current()noexcept override{return SourceCurrent()&&h2_selected_current(handle_)==1&&SourceCurrent();}
    bool Window(unsigned ms)noexcept override{return Current()&&h2_selected_window(handle_,ms)==1&&SourceCurrent();}
    ptrdiff_t Write(const uint8_t* d,size_t n)noexcept override{if(!Current())return -1;const auto w=h2_selected_write(handle_,d,n);return SourceCurrent()?w:-1;}
    ptrdiff_t WriteFirst(const uint8_t* d,size_t n,SourceAgeFence source)noexcept override{
        // The extra owner probe may itself consume the source deadline.
        // Observe age at this last C++ boundary; an ABI call already entered
        // cannot be recalled, even if a later deadline/owner check fails.
        if(!Current()||source.Current()!=FrameAge::Fresh)return -1;
        const auto w=h2_selected_write(handle_,d,n);return SourceCurrent()?w:-1;
    }
    bool Flush()noexcept override{return Current()&&h2_selected_flush(handle_)==1&&SourceCurrent();}
    ptrdiff_t Poll(uint8_t* d,size_t n)noexcept override{if(!Current())return -1;const auto r=h2_selected_poll(handle_,d,n);return SourceCurrent()?r:-1;}
    void Close()noexcept override{scope_.reset();source_=nullptr;h2_selected_retire(handle_);}
};
} // namespace vrfusion_native::h2
#endif
