#pragma once
#include <windows.h>
#include <atomic>
#include <chrono>

namespace vrfusion {
constexpr DWORD kCameraPipeQuota = 64 * 1024;
constexpr auto kCameraWriteLimit = std::chrono::milliseconds(250);

// Only the camera writer touches the pipe, event and buffer. A cancelled
// operation must finish before the OVERLAPPED or buffer is reused.
inline bool FinishCameraPipeIo(HANDLE pipe, OVERLAPPED& op, DWORD& transferred,
                               const std::atomic<bool>& running,
                               std::chrono::steady_clock::time_point deadline) {
    while (running.load() && std::chrono::steady_clock::now() < deadline) {
        const DWORD wait = WaitForSingleObject(op.hEvent, 20);
        if (wait == WAIT_OBJECT_0) return GetOverlappedResult(pipe, &op, &transferred, FALSE) != FALSE;
        if (wait != WAIT_TIMEOUT) break;
    }
    CancelIoEx(pipe, &op);
    GetOverlappedResult(pipe, &op, &transferred, TRUE);
    return false;
}

inline bool ConnectCameraPipe(HANDLE pipe, HANDLE event, const std::atomic<bool>& running) {
    if (!running.load()) return false;
    OVERLAPPED op{};
    op.hEvent = event;
    ResetEvent(event);
    if (ConnectNamedPipe(pipe, &op)) return true;
    const DWORD error = GetLastError();
    DWORD ignored = 0;
    return error == ERROR_PIPE_CONNECTED || (error == ERROR_IO_PENDING &&
        FinishCameraPipeIo(pipe, op, ignored, running, (std::chrono::steady_clock::time_point::max)()));
}

inline bool WriteCameraPipeFrame(HANDLE pipe, HANDLE event, const void* data, DWORD size,
                                 const std::atomic<bool>& running) {
    if (!running.load()) return false;
    OVERLAPPED op{};
    op.hEvent = event;
    ResetEvent(event);
    DWORD written = 0;
    const auto deadline = std::chrono::steady_clock::now() + kCameraWriteLimit;
    if (WriteFile(pipe, data, size, nullptr, &op)) {
        if (!GetOverlappedResult(pipe, &op, &written, FALSE)) return false;
    } else if (GetLastError() != ERROR_IO_PENDING ||
               !FinishCameraPipeIo(pipe, op, written, running, deadline)) {
        return false;
    }
    return written == size;
}
} // namespace vrfusion
