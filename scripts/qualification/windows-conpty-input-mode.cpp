#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <cwchar>
#include <mutex>
#include <string>
#include <thread>

using namespace std::chrono_literals;

[[noreturn]] void fail(const char* operation, unsigned long code) {
    std::fprintf(stderr, "%s failed (%lu)\n", operation, code);
    std::_Exit(2);
}

void check(BOOL success, const char* operation) {
    if (!success) fail(operation, GetLastError());
}

void write_text(HANDLE handle, const char* text, DWORD length) {
    DWORD written = 0;
    check(WriteFile(handle, text, length, &written, nullptr), "WriteFile");
    if (written != length) fail("short WriteFile", written);
}

void child_report(HANDLE input, HANDLE output, const char* name, bool line_and_echo) {
    DWORD mode = 0;
    check(GetConsoleMode(input, &mode), "child GetConsoleMode");
    constexpr DWORD line_echo = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT;
    if ((mode & line_echo) != (line_and_echo ? line_echo : 0))
        fail("unexpected child input mode", mode);
    char text[64];
    const auto length = std::snprintf(text, sizeof(text), "%s=0x%lx\r\n", name, mode);
    write_text(output, text, static_cast<DWORD>(length));
}

void child_fixture() {
    // The launcher redirects standard streams. Open the attached console buffers directly.
    constexpr DWORD share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    const HANDLE input = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, share,
        nullptr, OPEN_EXISTING, 0, nullptr);
    if (input == INVALID_HANDLE_VALUE) fail("open child CONIN$", GetLastError());
    const HANDLE output = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, share,
        nullptr, OPEN_EXISTING, 0, nullptr);
    if (output == INVALID_HANDLE_VALUE) fail("open child CONOUT$", GetLastError());
    DWORD original = 0;
    check(GetConsoleMode(input, &original), "initial child GetConsoleMode");
    constexpr DWORD line_echo = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT;
    check(SetConsoleMode(input, original & ~line_echo), "set raw mode");
    child_report(input, output, "OW_RAW", false);

    DWORD length = 0;
    char buffer[64]{};
    check(ReadConsoleA(input, buffer, 1, &length, nullptr), "raw ReadConsoleA");
    if (length != 1 || buffer[0] != 'R') fail("unexpected raw input", length);
    constexpr char raw_ok[] = "OW_RAW_ORDINARY_INPUT_OK\r\n";
    write_text(output, raw_ok, sizeof(raw_ok) - 1);

    check(SetConsoleMode(input, original | line_echo), "set line and echo mode");
    child_report(input, output, "OW_LINE_ECHO", true);
    check(ReadConsoleA(input, buffer, sizeof(buffer) - 1, &length, nullptr), "line ReadConsoleA");
    if (std::string(buffer, length) != "ow-mode-probe\r\n")
        fail("unexpected line input", length);
    constexpr char line_ok[] = "OW_LINE_ORDINARY_INPUT_OK\r\n";
    write_text(output, line_ok, sizeof(line_ok) - 1);
    CloseHandle(input);
    CloseHandle(output);
}

void mode_unavailable(const char* phase, const char* end, HANDLE pipe) {
    DWORD mode = 0;
    const BOOL ok = GetConsoleMode(pipe, &mode);
    if (ok) fail("unexpected host pipe console mode", mode);
    const DWORD error = GetLastError();
    std::printf("%s %s GetConsoleMode error=%lu\n", phase, end, error);
    if (error != ERROR_INVALID_HANDLE) fail("unexpected host pipe mode error", error);
}

int wmain(int argc, wchar_t** argv) {
    if (argc == 2 && std::wcscmp(argv[1], L"--fixture-child") == 0) {
        child_fixture();
        return 0;
    }
    if (argc != 1) return 2;

    HANDLE child_input = nullptr, host_input = nullptr, host_output = nullptr, child_output = nullptr;
    check(CreatePipe(&child_input, &host_input, nullptr, 0), "input CreatePipe");
    check(CreatePipe(&host_output, &child_output, nullptr, 0), "output CreatePipe");
    HPCON console = nullptr;
    const HRESULT created = CreatePseudoConsole({120, 30}, child_input, child_output, 0, &console);
    if (FAILED(created)) fail("CreatePseudoConsole", static_cast<unsigned long>(created));

    STARTUPINFOEXW startup{};
    startup.StartupInfo.cb = sizeof(startup);
    SIZE_T bytes = 0;
    InitializeProcThreadAttributeList(nullptr, 2, 0, &bytes);
    startup.lpAttributeList = static_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(
        HeapAlloc(GetProcessHeap(), 0, bytes));
    if (!startup.lpAttributeList) fail("attribute allocation", 0);
    check(InitializeProcThreadAttributeList(startup.lpAttributeList, 2, 0, &bytes), "attribute list");
    check(UpdateProcThreadAttribute(startup.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
        console, sizeof(console), nullptr, nullptr), "pseudoconsole attribute");

    const HANDLE job = CreateJobObjectW(nullptr, nullptr);
    if (!job) fail("CreateJobObjectW", GetLastError());
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    check(SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits, sizeof(limits)), "job limits");
    HANDLE jobs[] = {job};
    check(UpdateProcThreadAttribute(startup.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST,
        jobs, sizeof(jobs), nullptr, nullptr), "fixture child job attribute");

    wchar_t path[32768]{};
    const auto path_length = GetModuleFileNameW(nullptr, path, _countof(path));
    if (path_length == 0 || path_length == _countof(path)) fail("GetModuleFileNameW", GetLastError());
    std::wstring command = L"\"" + std::wstring(path) + L"\" --fixture-child";
    PROCESS_INFORMATION child{};
    check(CreateProcessW(path, command.data(), nullptr, nullptr, FALSE,
        EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED, nullptr, nullptr, &startup.StartupInfo, &child),
        "fixture CreateProcessW");
    DeleteProcThreadAttributeList(startup.lpAttributeList);
    HeapFree(GetProcessHeap(), 0, startup.lpAttributeList);
    CloseHandle(child_input);
    CloseHandle(child_output);

    std::mutex mutex;
    std::condition_variable changed;
    std::string output;
    // ConPTY uses synchronous pipes. Drain output independently of input and shutdown.
    std::thread reader([&] {
        char buffer[4096];
        DWORD length = 0;
        for (;;) {
            if (!ReadFile(host_output, buffer, sizeof(buffer), &length, nullptr)) {
                const DWORD error = GetLastError();
                if (error == ERROR_BROKEN_PIPE) return;
                fail("output ReadFile", error);
            }
            if (length == 0) continue;
            std::lock_guard<std::mutex> lock(mutex);
            output.append(buffer, length);
            if (output.size() > 32768) fail("fixture output cap", 0);
            changed.notify_all();
        }
    });
    if (ResumeThread(child.hThread) == static_cast<DWORD>(-1)) fail("ResumeThread", GetLastError());
    CloseHandle(child.hThread);
    const auto read_marker = [&](const char* marker, std::chrono::milliseconds deadline) {
        std::unique_lock<std::mutex> lock(mutex);
        return changed.wait_for(lock, deadline, [&] { return output.find(marker) != std::string::npos; });
    };
    const auto require_marker = [&](const char* marker) {
        if (!read_marker(marker, 5000ms)) fail(marker, WAIT_TIMEOUT);
    };

    require_marker("OW_RAW=");
    mode_unavailable("raw", "input-write", host_input);
    mode_unavailable("raw", "output-read", host_output);
    write_text(host_input, "R", 1);
    require_marker("OW_RAW_ORDINARY_INPUT_OK");
    require_marker("OW_LINE_ECHO=");
    mode_unavailable("line+echo", "input-write", host_input);
    mode_unavailable("line+echo", "output-read", host_output);
    constexpr char witness[] = "ow-mode-probe";
    write_text(host_input, witness, sizeof(witness) - 1);
    require_marker(witness);
    if (read_marker("OW_LINE_ORDINARY_INPUT_OK", 150ms)) fail("line read before carriage return", 0);
    write_text(host_input, "\r", 1);
    require_marker("OW_LINE_ORDINARY_INPUT_OK");
    if (WaitForSingleObject(child.hProcess, 5000) != WAIT_OBJECT_0) fail("child exit", WAIT_TIMEOUT);
    DWORD status = 0;
    check(GetExitCodeProcess(child.hProcess, &status), "GetExitCodeProcess");
    if (status != 0) fail("child exit status", status);

    CloseHandle(child.hProcess);
    CloseHandle(host_input);
    ClosePseudoConsole(console);
    reader.join();
    CloseHandle(host_output);
    CloseHandle(job);
    // Print fixed evidence only. ConPTY output can include the fixture's title and path.
    for (const char* marker : {"OW_RAW=", "OW_LINE_ECHO="}) {
        const auto from = output.find(marker);
        const auto to = output.find_first_of("\r\n", from);
        std::puts(output.substr(from, to - from).c_str());
    }
    std::puts("Raw input, line input, and echo verified.");
    std::puts("PASS");
    return 0;
}