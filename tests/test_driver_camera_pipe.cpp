#include "../driver_vrfusion/src/kinect_camera.h"
#include "../driver_vrfusion/src/kinect_camera_pipe.h"

#include <algorithm>
#include <cassert>
#include <cstdio>
#include <future>
#include <string>
#include <vector>

using namespace std::chrono_literals;

struct Fixture {
    std::string name = "\\\\.\\pipe\\vrfusion_camera_test_" + std::to_string(GetCurrentProcessId());
    HANDLE event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    HANDLE server = INVALID_HANDLE_VALUE;
    std::atomic<bool> running{true};

    explicit Fixture(DWORD quota = vrfusion::kCameraPipeQuota) {
        server = CreateNamedPipeA(name.c_str(), PIPE_ACCESS_OUTBOUND | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT, 1, quota, 4096, 0, nullptr);
        assert(event && server != INVALID_HANDLE_VALUE);
    }
    ~Fixture() { CloseHandle(server); CloseHandle(event); }

    HANDLE Open() const {
        HANDLE file = CreateFileA(name.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr, OPEN_EXISTING, 0, nullptr);
        if (file == INVALID_HANDLE_VALUE) std::fprintf(stderr, "CreateFile failed: %lu\n", GetLastError());
        assert(file != INVALID_HANDLE_VALUE);
        return file;
    }
    bool Connect() { return vrfusion::ConnectCameraPipe(server, event, running); }
    bool Write(const std::vector<std::uint8_t>& frame) {
        return vrfusion::WriteCameraPipeFrame(server, event, frame.data(), static_cast<DWORD>(frame.size()), running);
    }
};

void ReadFrame(HANDLE client, std::vector<std::uint8_t>& frame) {
    size_t read = 0;
    while (read < frame.size()) {
        DWORD got = 0;
        assert(ReadFile(client, frame.data() + read, static_cast<DWORD>(frame.size() - read), &got, nullptr));
        assert(got > 0);
        read += got;
    }
}

int QueueAfterPause(DWORD quota) {
    Fixture fixture(quota);
    HANDLE client = fixture.Open(); // Exercises ERROR_PIPE_CONNECTED (early client).
    assert(fixture.Connect());
    std::vector<std::uint8_t> frame(vrfusion::kCameraRgbaBytes, 15), received(frame.size());
    std::atomic<int> sent{0};
    std::promise<void> started;
    auto ready = started.get_future();
    auto writer = std::async(std::launch::async, [&] {
        started.set_value();
        for (int i = 1; i <= 5; ++i) {
            frame.front() = frame.back() = static_cast<std::uint8_t>(i);
            if (!fixture.Write(frame)) {
                DisconnectNamedPipe(fixture.server);
                return false;
            }
            sent.store(i);
        }
        return true;
    });
    assert(ready.wait_for(1s) == std::future_status::ready);
    Sleep(100);
    const int queued = sent.load();
    for (int i = 1; i <= 5; ++i) {
        ReadFrame(client, received);
        assert(received.front() == i && received.back() == i && received[1] == 15);
    }
    assert(writer.get());
    CloseHandle(client);
    return queued;
}

int main() {
    const auto legacy = QueueAfterPause(4 * 1024 * 1024);
    const auto current = QueueAfterPause(vrfusion::kCameraPipeQuota);
    std::printf("Complete frames queued without a reader: 4 MiB=%d, 64 KiB=%d\n", legacy, current);
    assert(current == 0);

    {
        Fixture fixture;
        const auto client = fixture.Open();
        assert(fixture.Connect());
        std::vector<std::uint8_t> frame(vrfusion::kCameraRgbaBytes, 3), received(frame.size());
        const auto before = std::chrono::steady_clock::now();
        assert(!fixture.Write(frame)); // Client connected but never read.
        assert(std::chrono::steady_clock::now() - before < 2s);
        assert(DisconnectNamedPipe(fixture.server));
        DWORD stale = 0;
        assert(!ReadFile(client, received.data(), 1, &stale, nullptr));
        CloseHandle(client);
        auto connect = std::async(std::launch::async, [&] { return fixture.Connect(); });
        assert(WaitNamedPipeA(fixture.name.c_str(), 500));
        const auto next = fixture.Open();
        assert(connect.get());
        std::fill(frame.begin(), frame.end(), std::uint8_t{9});
        auto writer = std::async(std::launch::async, [&] { return fixture.Write(frame); });
        ReadFrame(next, received);
        assert(writer.get() && frame == received);
        CloseHandle(next);
    }
    {
        Fixture fixture;
        const auto client = fixture.Open();
        assert(fixture.Connect());
        std::vector<std::uint8_t> frame(vrfusion::kCameraRgbaBytes, 7);
        auto writer = std::async(std::launch::async, [&] { return fixture.Write(frame); });
        std::uint8_t partial[13]{};
        DWORD got = 0;
        assert(ReadFile(client, partial, sizeof(partial), &got, nullptr) && got == sizeof(partial));
        assert(partial[0] == 7);
        CloseHandle(client);
        assert(writer.wait_for(1s) == std::future_status::ready && !writer.get());
    }
    {
        Fixture fixture;
        auto connect = std::async(std::launch::async, [&] { return fixture.Connect(); });
        assert(connect.wait_for(70ms) == std::future_status::timeout);
        fixture.running = false;
        assert(connect.wait_for(1s) == std::future_status::ready && !connect.get());
    }
    {
        Fixture fixture;
        auto client = fixture.Open();
        assert(fixture.Connect());
        std::vector<std::uint8_t> frame(vrfusion::kCameraRgbaBytes, 3);
        auto writer = std::async(std::launch::async, [&] { return fixture.Write(frame); });
        assert(writer.wait_for(55ms) == std::future_status::timeout);
        fixture.running = false;
        assert(writer.wait_for(1s) == std::future_status::ready && !writer.get());
        CloseHandle(client);
    }
}
