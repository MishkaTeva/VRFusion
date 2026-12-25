#pragma once
#include <array>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <vector>

namespace vrfusion {
// Single capture producer; at most one latest published frame and two active
// consumers (phone and desktop mirror). Readers keep immutable shared
// ownership until their synchronous write ends. No consumer copies pixel data,
// and a slow consumer cannot overwrite, queue or retain arbitrary old frames.
class StereoFramePool {
public:
    using Buffer = std::vector<std::uint8_t>;
    using WriteBuffer = std::shared_ptr<Buffer>;
    using Snapshot = std::shared_ptr<const Buffer>;
    static constexpr std::size_t kSlots = 4;
    explicit StereoFramePool(std::size_t frameBytes) : frameBytes_(frameBytes) {}

    // Before starting the capture thread. Never allocate in the normal
    // producer/consumer path.
    void Prepare() {
        for (auto& frame : buffers_) frame = std::make_shared<Buffer>(frameBytes_);
    }
    void Clear() {
        for (auto& frame : buffers_) frame.reset();
    }

    // Only the producer can obtain a writable handle. If the pool holds the
    // sole reference, no reader can acquire another reference to that buffer:
    // it is neither the current published frame nor an in-flight write.
    // If any unforeseen consumer retains too many snapshots, drop capture
    // instead of blocking the compositor or allocating unbounded memory.
    WriteBuffer TryAcquire() {
        for (auto& frame : buffers_)
            if (frame && frame.use_count() == 1) return frame;
        return {};
    }

private:
    const std::size_t frameBytes_;
    std::array<WriteBuffer, kSlots> buffers_{};
};
} // namespace vrfusion
