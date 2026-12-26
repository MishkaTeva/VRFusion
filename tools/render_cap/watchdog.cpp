// Small Windows render-cap lease watcher. No OpenVR, CLR or polling while idle.
// The existing, checked PowerShell recovery is run only when the verified
// launcher has exited AND a durable journal may still require recovery.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <cstdint>
#include <cwchar>
#include <filesystem>
#include <limits>
#include <string>
#include <vector>

namespace {
struct Handle {
    HANDLE value = nullptr;
    explicit Handle(HANDLE h = nullptr) noexcept : value(h) {}
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    explicit operator bool() const noexcept { return value && value != INVALID_HANDLE_VALUE; }
};

bool decimal(const wchar_t* text, std::uint64_t& value) noexcept {
    if (!text || !*text) return false;
    value = 0;
    for (; *text; ++text) {
        if (*text < L'0' || *text > L'9') return false;
        const auto digit = static_cast<std::uint64_t>(*text - L'0');
        if (value > ((std::numeric_limits<std::uint64_t>::max)() - digit) / 10) return false;
        value = value * 10 + digit;
    }
    return true;
}

bool owner_matches(HANDLE owner, std::uint64_t ticks) noexcept {
    FILETIME creation{}, exit{}, kernel{}, user{};
    if (!GetProcessTimes(owner, &creation, &exit, &kernel, &user)) return false;
    ULARGE_INTEGER filetime{};
    filetime.LowPart = creation.dwLowDateTime;
    filetime.HighPart = creation.dwHighDateTime;
    // .NET UTC ticks epoch is 0001-01-01; FILETIME is 1601-01-01.
    constexpr std::uint64_t EpochDelta = 504911232000000000ULL;
    return ticks >= EpochDelta && filetime.QuadPart == ticks - EpochDelta;
}

std::filesystem::path own_path() {
    std::wstring path(32768, L'\0');
    const DWORD n = GetModuleFileNameW(nullptr, path.data(), static_cast<DWORD>(path.size()));
    if (n == 0 || n >= path.size()) return {};
    path.resize(n);
    return std::filesystem::path(path);
}

std::filesystem::path owner_shell(HANDLE owner) {
    std::wstring path(32768, L'\0');
    DWORD n = static_cast<DWORD>(path.size());
    if (!QueryFullProcessImageNameW(owner, 0, path.data(), &n) || n == 0) return {};
    path.resize(n);
    const auto full = std::filesystem::path(path);
    const auto name = full.filename().wstring();
    if (_wcsicmp(name.c_str(), L"powershell.exe") && _wcsicmp(name.c_str(), L"pwsh.exe")) return {};
    return full;
}

std::filesystem::path journal_path() {
    const DWORD capacity = GetEnvironmentVariableW(L"LOCALAPPDATA", nullptr, 0);
    if (!capacity || capacity > 32768) return {};
    std::wstring local(capacity, L'\0');
    const DWORD n = GetEnvironmentVariableW(L"LOCALAPPDATA", local.data(), capacity);
    if (!n || n >= capacity) return {};
    local.resize(n);
    const std::filesystem::path base(local);
    if (!base.is_absolute()) return {};
    return base / L"VRFusion" / L"render-cap-lease-v1.json";
}

bool regular_file(const std::filesystem::path& path) noexcept {
    const DWORD attr = GetFileAttributesW(path.c_str());
    return attr != INVALID_FILE_ATTRIBUTES && !(attr & FILE_ATTRIBUTE_DIRECTORY);
}

// Quote a single Windows argv argument, including backslashes before quotes.
std::wstring quote(const std::wstring& value) {
    std::wstring result = L"\"";
    std::size_t slashes = 0;
    for (const wchar_t c : value) {
        if (c == L'\\') { ++slashes; continue; }
        if (c == L'"') {
            result.append(slashes * 2 + 1, L'\\');
            result.push_back(c);
        } else {
            result.append(slashes, L'\\');
            result.push_back(c);
        }
        slashes = 0;
    }
    result.append(slashes * 2, L'\\');
    result.push_back(L'"');
    return result;
}

int run_recovery(const std::filesystem::path& shell, const std::filesystem::path& script,
                 const std::wstring& pid, const std::wstring& ticks) {
    const std::wstring cmd = quote(shell.wstring()) +
        L" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File " + quote(script.wstring()) +
        L" -OwnerPid " + quote(pid) + L" -OwnerTicks " + quote(ticks) + L" -RecoveryOnly";
    std::vector<wchar_t> args(cmd.begin(), cmd.end());
    args.push_back(L'\0');
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process{};
    const auto directory = script.parent_path();
    if (!CreateProcessW(shell.c_str(), args.data(), nullptr, nullptr, FALSE,
                        CREATE_NO_WINDOW, nullptr, directory.c_str(), &startup, &process)) return 4;
    Handle child(process.hProcess), thread(process.hThread);
    if (WaitForSingleObject(child.value, INFINITE) != WAIT_OBJECT_0) return 4;
    DWORD status = 0;
    return GetExitCodeProcess(child.value, &status) && status == 0 ? 0 : 4;
}
}

int wmain(int argc, wchar_t** argv) {
    try {
        if (argc != 5 || std::wcscmp(argv[1], L"--owner-pid") || std::wcscmp(argv[3], L"--owner-ticks")) return 1;
        std::uint64_t pid = 0, ticks = 0;
        if (!decimal(argv[2], pid) || !pid || pid > (std::numeric_limits<DWORD>::max)() ||
            !decimal(argv[4], ticks) || !ticks) return 1;
        const Handle owner(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, static_cast<DWORD>(pid)));
        if (!owner || !owner_matches(owner.value, ticks)) return 2;
        const auto shell = owner_shell(owner.value);
        const auto self = own_path();
        const auto journal = journal_path();
        if (shell.empty() || self.empty() || journal.empty()) return 2;
        // Exact project-relative recovery entry point, never an arbitrary script from argv.
        const auto script = self.parent_path().parent_path().parent_path() / L"SteamVR_Render_Cap_Watchdog.ps1";
        if (!regular_file(script) || !regular_file(journal)) return 2;
        // Use canonical decimal spelling matching the parent marker exactly.
        const auto pid_text = std::to_wstring(pid), ticks_text = std::to_wstring(ticks);
        const auto ready = journal.parent_path() / (L"render-cap-watchdog-" + pid_text + L"-" + ticks_text + L".ready");
        {
            // No stale marker is overwritten. Parent validates its journal under
            // the existing lease mutex and acknowledges only this exact filename.
            const Handle marker(CreateFileW(ready.c_str(), GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_DELETE,
                    nullptr, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr));
            if (!marker) return 3;
        }
        // Handle pins the verified process identity across PID reuse.
        if (WaitForSingleObject(owner.value, INFINITE) != WAIT_OBJECT_0) return 3;
        // Normal graceful lease release has already removed the journal: do not
        // start a second PowerShell (or load OpenVR / compile C#).
        const DWORD attr = GetFileAttributesW(journal.c_str());
        if (attr == INVALID_FILE_ATTRIBUTES) {
            const DWORD err = GetLastError();
            if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND) return 0;
            // Inconclusive read: let the established recovery handle it.
        } else if (attr & FILE_ATTRIBUTE_DIRECTORY) return 4;
        return run_recovery(shell, script, pid_text, ticks_text);
    } catch (...) {
        // No setting writes in this process; durable recovery journal survives.
        return 5;
    }
}
