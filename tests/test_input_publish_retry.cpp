#include "../driver_vrfusion/src/input_publish_retry.h"
#include <array>
#include <cstdlib>
#include <iostream>
#include <limits>

using vrfusion::InputPublishDecision;
using vrfusion::InputPublishRetry;
using vrfusion::InputPublishBatch;
#define CHECK(x) do { if (!(x)) { std::cerr << "line=" << __LINE__ << " failed: " #x << "\n"; std::abort(); } } while(false)

// A fake sink models actual boolean/scalar acknowledgement without OpenVR.
struct Sink {
    enum : std::uint64_t { Press=1, Axis=2, Touch=3 };
    bool pressed=false, touched=false;
    float axis=0.0f;
    std::uint64_t fail=0;
    unsigned attempts=0;
    bool SetBool(std::uint64_t h, bool value) {
        ++attempts;
        if (h==fail) return false;
        if (h==Press) pressed=value;
        else if (h==Touch) touched=value;
        else std::abort();
        return true;
    }
    bool SetScalar(std::uint64_t h,float value) {
        ++attempts;
        if (h==fail) return false;
        CHECK(h==Axis); axis=value; return true;
    }
};
static void Publish(Sink& sink,InputPublishRetry& gate,bool pressed,float axis,
                    bool touched,std::uint64_t now) {
    InputPublishBatch batch;
    unsigned optionalCalls=0;
    batch.Attempt(std::uint64_t{0}, [&](std::uint64_t){ ++optionalCalls; return true; });
    CHECK(optionalCalls==0);
    batch.Attempt(std::uint64_t{Sink::Press},[&](std::uint64_t h){return sink.SetBool(h,pressed);});
    batch.Attempt(std::uint64_t{Sink::Axis},[&](std::uint64_t h){return sink.SetScalar(h,axis);});
    batch.Attempt(std::uint64_t{Sink::Touch},[&](std::uint64_t h){return sink.SetBool(h,touched);});
    gate.Complete(batch.Succeeded(),now);
}
int main() {
    using D=InputPublishDecision;
    InputPublishRetry gate; Sink sink;
    CHECK(gate.Decide(false,false,0)==D::Skip);
    CHECK(gate.Decide(true,false,0)==D::Full); // activation, slot change, missing interface recovery
    Publish(sink,gate,true,.5f,true,0);
    CHECK(sink.pressed && sink.touched && sink.axis==.5f && sink.attempts==3);
    CHECK(gate.Decide(false,false,1)==D::Skip && gate.Decide(false,true,1)==D::Changed);
    // Disconnect: neutral publication fails first button but must still send
    // later scalar/touch release; the old pressed state remains observable.
    sink.fail=Sink::Press; CHECK(gate.Decide(true,true,10)==D::Full);
    Publish(sink,gate,false,0.0f,false,10);
    CHECK(sink.pressed && !sink.touched && sink.axis==0.0f && sink.attempts==6);
    CHECK(gate.Decide(false,false,109)==D::Skip);
    CHECK(gate.Decide(false,false,110)==D::Full);
    sink.fail=0; Publish(sink,gate,false,0.0f,false,110);
    CHECK(!sink.pressed && sink.axis==0.0f && !sink.touched && sink.attempts==9);
    CHECK(gate.Decide(false,false,111)==D::Skip);
    // A changed physical sample/remap/slot before retry deadline must repair
    // current values, not replay the failed snapshot. A scalar failure also
    // leaves later boolean publication attempted.
    sink.fail=Sink::Axis; Publish(sink,gate,true,.8f,true,120);
    CHECK(sink.pressed && sink.touched && sink.axis==0.0f && sink.attempts==12);
    CHECK(gate.Decide(false,false,121)==D::Skip);
    CHECK(gate.Decide(false,true,121)==D::Full);
    CHECK(gate.Decide(true,false,121)==D::Full);
    sink.fail=0; Publish(sink,gate,false,-.25f,false,121);
    CHECK(!sink.pressed && !sink.touched && sink.axis==-.25f);
    // Persistent unchanged failure is bounded per completion; no busy retry.
    sink.fail=Sink::Touch; Publish(sink,gate,false,0.0f,true,130);
    for (std::uint64_t t=131;t<230;++t) CHECK(gate.Decide(false,false,t)==D::Skip);
    CHECK(gate.Decide(false,false,230)==D::Full);
    Publish(sink,gate,false,0.0f,true,230);
    CHECK(gate.Decide(false,false,329)==D::Skip && gate.Decide(false,false,330)==D::Full);
    // An impossible backward clock cannot create permanent lockout. Reset
    // on null/deactivation discards retry history; caller forces next sample.
    CHECK(gate.Decide(false,false,0)==D::Full);
    gate.Complete(false,(std::numeric_limits<std::uint64_t>::max)());
    CHECK(gate.Decide(false,false,1)==D::Full);
    gate.Reset(); CHECK(gate.Decide(false,false,1)==D::Skip);
    CHECK(gate.Decide(true,false,1)==D::Full);
    InputPublishBatch absent;
    unsigned optionalCalls=0;
    absent.Attempt(std::uint64_t{0}, [&](std::uint64_t){ ++optionalCalls; return false; });
    CHECK(optionalCalls==0);
    CHECK(absent.Succeeded());
    std::cout << "INPUT_PUBLISH_RETRY_PASS\n";
}
