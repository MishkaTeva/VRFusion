#pragma once
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <mutex>

// A request is identified by its generation, not merely its angle: an
// old move can complete after lock/unlock and a new same-angle request.
class KinectTiltMailbox {
    std::mutex mutex_;
    std::atomic<long> pending_{-999L};
    std::atomic<bool> locked_{false};
    uint64_t generation_=0;
    void SetLockedInternal(bool value) {
        locked_.store(value);
        if(value){pending_.store(-999L);++generation_;}
    }
    bool QueueLocked(long angle) {
        if(locked_.load())return false;
        pending_.store(std::clamp(angle,-27L,27L));++generation_;return true;
    }
public:
    struct Request { long target; uint64_t generation; };
    long Pending() const { return pending_.load(); }
    bool Locked() const { return locked_.load(); }
    void SetLocked(bool value) { std::lock_guard<std::mutex> lock(mutex_);SetLockedInternal(value); }
    void ToggleLock() { std::lock_guard<std::mutex> lock(mutex_);SetLockedInternal(!locked_.load()); }
    bool QueueManual(long angle) { std::lock_guard<std::mutex> lock(mutex_);return QueueLocked(angle); }
    bool QueueRelative(long delta,long physical) {
        std::lock_guard<std::mutex> lock(mutex_);
        const long pending=pending_.load();
        return QueueLocked((pending==-999L?std::clamp(physical,-27L,27L):pending)+std::clamp(delta,-54L,54L));
    }
    bool QueueAuto(long angle) {
        std::lock_guard<std::mutex> lock(mutex_);
        return pending_.load()==-999L && QueueLocked(angle);
    }
    Request Claim() {
        std::lock_guard<std::mutex> lock(mutex_);
        // The hardware operation claims this request here. A lock retires
        // pending/new requests, but cannot undo an already dispatched move.
        return {locked_.load()?-999L:pending_.load(),generation_};
    }
    bool ConfirmDispatch(Request request) {
        std::lock_guard<std::mutex> lock(mutex_);
        return !locked_.load() && request.target!=-999L &&
            request.generation==generation_ && pending_.load()==request.target;
    }
    bool PublishIdleAngle(Request idle,std::atomic<long>& angle,long physical) {
        std::lock_guard<std::mutex> lock(mutex_);
        if(idle.target!=-999L || idle.generation!=generation_ || pending_.load()!=-999L)return false;
        angle.store(physical);return true;
    }
    void Complete(Request request) {
        std::lock_guard<std::mutex> lock(mutex_);
        if(request.generation==generation_ && pending_.load()==request.target)pending_.store(-999L);
    }
};

inline void RecordKinectTiltCommandResult(std::atomic<long>& angle, long target, bool accepted) {
    if (accepted) angle.store(target);
}
