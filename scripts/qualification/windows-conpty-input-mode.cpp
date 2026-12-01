#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <tlhelp32.h>

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <cwchar>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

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

std::vector<DWORD> console_host_children() {
    // Keep only console hosts directly parented to this disposable fixture process.
    const HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snapshot == INVALID_HANDLE_VALUE) fail("console process snapshot", GetLastError());
    PROCESSENTRY32W entry{};
    entry.dwSize = sizeof(entry);
    check(Process32FirstW(snapshot, &entry), "first console process snapshot entry");
    std::vector<DWORD> children;
    do {
        if (entry.th32ParentProcessID == GetCurrentProcessId() &&
            (_wcsicmp(entry.szExeFile, L"conhost.exe") == 0 ||
             _wcsicmp(entry.szExeFile, L"OpenConsole.exe") == 0))
            children.push_back(entry.th32ProcessID);
    } while (Process32NextW(snapshot, &entry));
    const DWORD end = GetLastError();
    CloseHandle(snapshot);
    if (end != ERROR_NO_MORE_FILES) fail("console process snapshot enumeration", end);
    return children;
}

void report_console_host_child(const std::vector<DWORD>& before) {
    DWORD candidate = 0;
    for (DWORD pid : console_host_children()) {
        if (std::find(before.begin(), before.end(), pid) != before.end()) continue;
        if (candidate) fail("ambiguous console host child", 0);
        candidate = pid;
    }
    if (!candidate) {
        std::puts("console_host_child=unavailable");
        return;
    }
    const HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, candidate);
    if (!process) fail("open console host child", GetLastError());
    wchar_t image[32768]{};
    DWORD length = _countof(image);
    check(QueryFullProcessImageNameW(process, 0, image, &length), "console host child image");
    CloseHandle(process);
    std::printf("console_host_child=%ls\n", image);
}

std::wstring read_input_events(HANDLE input, std::chrono::milliseconds window) {
    const auto deadline = std::chrono::steady_clock::now() + window;
    std::wstring received;
    for (;;) {
        const auto remaining = std::chrono::duration_cast<std::chrono::milliseconds>(
            deadline - std::chrono::steady_clock::now()).count();
        if (remaining <= 0) break;
        const DWORD ready = WaitForSingleObject(input, static_cast<DWORD>(remaining));
        if (ready == WAIT_TIMEOUT) break;
        if (ready != WAIT_OBJECT_0) fail("wait for query input", GetLastError());
        INPUT_RECORD events[16]{};
        DWORD count = 0;
        check(ReadConsoleInputW(input, events, _countof(events), &count), "read query input events");
        for (DWORD index = 0; index < count; ++index) {
            const auto& event = events[index];
            if (event.EventType != KEY_EVENT || !event.Event.KeyEvent.bKeyDown) continue;
            const wchar_t character = event.Event.KeyEvent.uChar.UnicodeChar;
            if (character) received.append(event.Event.KeyEvent.wRepeatCount, character);
            if (received.size() > 128) fail("query character cap", 0);
        }
    }
    return received;
}

void query_color(HANDLE input, HANDLE output, unsigned code, const char* query, DWORD query_length) {
    write_text(output, query, query_length);
    const std::wstring received = read_input_events(input, 350ms);
    const std::wstring prefix = L"\x1b]" + std::to_wstring(code) + L";rgb:";
    const auto start = received.find(prefix);
    const bool report = start != std::wstring::npos &&
        (received.find(L'\x07', start + prefix.size()) != std::wstring::npos ||
         received.find(L"\x1b\\", start + prefix.size()) != std::wstring::npos);
    char line[80];
    const auto size = std::snprintf(line, sizeof(line), "OW_QUERY_%u chars=%zu report=%s\r\n",
        code, received.size(), report ? "yes" : "no");
    write_text(output, line, static_cast<DWORD>(size));
}

void child_fixture(bool query_only) {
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
    if (query_only) {
        DWORD output_mode = 0;
        check(GetConsoleMode(output, &output_mode), "query output mode");
        check(SetConsoleMode(output, output_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING), "enable VT output");
        const DWORD query_mode = (original & ~(line_echo | ENABLE_PROCESSED_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT;
        check(SetConsoleMode(input, query_mode), "enable raw VT input");
        constexpr char foreground[] = "\x1b]10;?\x1b\\";
        constexpr char background[] = "\x1b]11;?\x1b\\";
        query_color(input, output, 10, foreground, sizeof(foreground) - 1);
        query_color(input, output, 11, background, sizeof(background) - 1);
        INPUT_RECORD sentinel{};
        sentinel.EventType = KEY_EVENT;
        sentinel.Event.KeyEvent.bKeyDown = TRUE;
        sentinel.Event.KeyEvent.wRepeatCount = 1;
        sentinel.Event.KeyEvent.uChar.UnicodeChar = L'Q';
        DWORD injected = 0;
        check(WriteConsoleInputW(input, &sentinel, 1, &injected), "positive input control");
        if (injected != 1 || read_input_events(input, 50ms) != L"Q") fail("query input control", injected);
        check(SetConsoleMode(input, original & ~line_echo), "restore raw input");
        check(SetConsoleMode(output, output_mode), "restore output mode");
        constexpr char done[] = "OW_QUERY_DONE\r\n";
        write_text(output, done, sizeof(done) - 1);
    }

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

struct WrapFixture {
    const wchar_t* name;
    SHORT columns;
    int rows;
    const wchar_t* tail;
};

const WrapFixture* find_wrap_fixture(const wchar_t* name) {
    static constexpr WrapFixture fixtures[] = {
        {L"logical", 80, 1, L"tail\r\nafter\r\n"},
        {L"spanning", 511, 16, L"tail"},
        {L"exit", 80, 1, L""},
    };
    for (const auto& fixture : fixtures) {
        if (std::wcscmp(name, fixture.name) == 0) return &fixture;
    }
    return nullptr;
}

void wrap_child(const WrapFixture& fixture, bool vt) {
    constexpr DWORD share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    const HANDLE output = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, share,
        nullptr, OPEN_EXISTING, 0, nullptr);
    if (output == INVALID_HANDLE_VALUE) fail("open wrap child CONOUT$", GetLastError());

    DWORD original = 0;
    check(GetConsoleMode(output, &original), "read initial wrap output mode");
    const DWORD legacy = (original | ENABLE_PROCESSED_OUTPUT) & ~ENABLE_VIRTUAL_TERMINAL_PROCESSING;
    const DWORD requested = vt ? legacy | ENABLE_VIRTUAL_TERMINAL_PROCESSING : legacy;
    check(SetConsoleMode(output, requested), "set wrap output mode");
    DWORD effective = 0;
    check(GetConsoleMode(output, &effective), "read effective wrap output mode");
    if (effective != requested) fail("unexpected wrap output mode", effective);

    std::wstring payload;
    for (int row = 0; row < fixture.rows; ++row) {
        payload.append(fixture.columns, L'a');
        payload.append(L"\r\n");
    }
    payload.append(fixture.tail);
    DWORD written = 0;
    check(WriteConsoleW(output, payload.data(), static_cast<DWORD>(payload.size()), &written, nullptr),
        "write wrap payload");
    if (written != payload.size()) fail("short wrap write", written);

    // Keep mode and write evidence out of the observed console stream.
    std::FILE* report = nullptr;
    const auto error = _wfopen_s(&report, L"console-mode.txt", L"w");
    if (error) fail("open wrap mode report", error);
    if (std::fprintf(report, "original=0x%lx effective=0x%lx written=%lu\n",
        original, effective, written) < 0 || std::fclose(report) != 0)
        fail("write wrap mode report", 0);
    CloseHandle(output);
}

void save_wrap_capture(const std::string& output) {
    std::FILE* capture = nullptr;
    const auto error = _wfopen_s(&capture, L"conpty-output.bin", L"wb");
    if (error) fail("open wrap capture", error);
    if (std::fwrite(output.data(), 1, output.size(), capture) != output.size() ||
        std::fclose(capture) != 0)
        fail("write wrap capture", 0);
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
        child_fixture(false);
        return 0;
    }
    if (argc == 2 && std::wcscmp(argv[1], L"--fixture-query-child") == 0) {
        child_fixture(true);
        return 0;
    }
    const bool query_only = argc == 2 && std::wcscmp(argv[1], L"--query-only") == 0;
    const WrapFixture* wrap = argc == 3 ? find_wrap_fixture(argv[2]) : nullptr;
    const bool wrap_vt = wrap && std::wcscmp(argv[1], L"--wrap-vt") == 0;
    const bool wrap_legacy = wrap && std::wcscmp(argv[1], L"--wrap-legacy") == 0;
    if (wrap && (std::wcscmp(argv[1], L"--fixture-wrap-vt") == 0 ||
        std::wcscmp(argv[1], L"--fixture-wrap-legacy") == 0)) {
        wrap_child(*wrap, std::wcscmp(argv[1], L"--fixture-wrap-vt") == 0);
        return 0;
    }
    if (argc != 1 && !query_only && !wrap_vt && !wrap_legacy) return 2;
    const bool measure_wrap = wrap_vt || wrap_legacy;
    const bool report_host = query_only || measure_wrap;
    if (report_host) {
        const auto kernel = GetModuleHandleW(L"kernel32.dll");
        const auto entry = GetProcAddress(kernel, "CreatePseudoConsole");
        HMODULE module = nullptr;
        check(entry && GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
            GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, reinterpret_cast<LPCWSTR>(entry), &module),
            "CreatePseudoConsole module");
        wchar_t module_path[32768]{};
        const DWORD length = GetModuleFileNameW(module, module_path, _countof(module_path));
        if (!length || length == _countof(module_path)) fail("API module image", GetLastError());
        std::printf("create_module=%ls\n", module_path);
    }

    HANDLE child_input = nullptr, host_input = nullptr, host_output = nullptr, child_output = nullptr;
    check(CreatePipe(&child_input, &host_input, nullptr, 0), "input CreatePipe");
    check(CreatePipe(&host_output, &child_output, nullptr, 0), "output CreatePipe");
    const auto hosts_before = report_host ? console_host_children() : std::vector<DWORD>{};
    const COORD size = measure_wrap ? COORD{wrap->columns, 24} : COORD{120, 30};
    HPCON console = nullptr;
    const HRESULT created = CreatePseudoConsole(size, child_input, child_output, 0, &console);
    if (FAILED(created)) fail("CreatePseudoConsole", static_cast<unsigned long>(created));
    if (report_host) report_console_host_child(hosts_before);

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
    const wchar_t* child_argument = query_only ? L" --fixture-query-child" : L" --fixture-child";
    if (measure_wrap) child_argument = wrap_vt ? L" --fixture-wrap-vt " : L" --fixture-wrap-legacy ";
    std::wstring command = L"\"" + std::wstring(path) + L"\"" + child_argument;
    if (measure_wrap) command += wrap->name;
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

    if (!measure_wrap) {
        require_marker("OW_RAW=");
        mode_unavailable("raw", "input-write", host_input);
        mode_unavailable("raw", "output-read", host_output);
        if (query_only) require_marker("OW_QUERY_DONE");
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
    }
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
    if (measure_wrap) {
        save_wrap_capture(output);
        std::puts("PASS");
        return 0;
    }
    // Print fixed evidence only. ConPTY output can include the fixture's title and path.
    for (const char* marker : {"OW_RAW=", "OW_LINE_ECHO="}) {
        const auto from = output.find(marker);
        const auto to = output.find_first_of("\r\n", from);
        std::puts(output.substr(from, to - from).c_str());
    }
    std::puts("Raw input, line input, and echo verified.");
    if (query_only) {
        for (const char* marker : {"OW_QUERY_10 ", "OW_QUERY_11 "}) {
            const auto from = output.find(marker);
            if (from == std::string::npos) fail("missing query receipt", 0);
            const auto to = output.find_first_of("\r\n", from);
            std::puts(output.substr(from, to - from).c_str());
        }
        for (const char* selector : {"10", "11"}) {
            const std::string query = std::string("\x1b]") + selector + ";?";
            const bool seen = output.find(query + '\x07') != std::string::npos ||
                output.find(query + "\x1b\\") != std::string::npos;
            std::printf("host_query_%s=%s\n", selector, seen ? "yes" : "no");
        }
    }
    std::puts("PASS");
    return 0;
}