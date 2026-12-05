#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <bcrypt.h>
#include <tlhelp32.h>

#pragma comment(lib, "Bcrypt.lib")

#include <algorithm>
#include <array>
#include <atomic>
#include <cerrno>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <cstdint>
#include <cwchar>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace {

constexpr DWORD witness_rights = SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
constexpr DWORD job_termination_code = 90;
constexpr DWORD attempt_ms = 15000;
constexpr DWORD cleanup_ms = 4000;
constexpr DWORD stream_limit = 1024 * 1024;
constexpr std::uint32_t end_frame = 0xffffffffu;

class Handle {
public:
    explicit Handle(HANDLE handle = nullptr) : handle_(handle) {}
    ~Handle() { close(); }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    HANDLE get() const { return handle_; }
    explicit operator bool() const { return handle_ && handle_ != INVALID_HANDLE_VALUE; }
    void close() {
        if (*this) CloseHandle(handle_);
        handle_ = nullptr;
    }

private:
    HANDLE handle_;
};

struct Failure {
    const char* operation;
    DWORD error;
};

void require(bool success, const char* operation) {
    if (!success) throw Failure{operation, GetLastError()};
}

[[noreturn]] void stop(DWORD status) {
    // Workers can be inside synchronous stdio calls. At this point the
    // supervisor has already terminated and inspected its Job.
    TerminateProcess(GetCurrentProcess(), status);
    std::abort();
}

bool live(HANDLE process) {
    return WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
}

bool exited(HANDLE process) {
    return WaitForSingleObject(process, 0) == WAIT_OBJECT_0;
}

DWORD parent_pid(DWORD pid) {
    const Handle snapshot(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
    if (!snapshot) return 0;
    PROCESSENTRY32W entry{};
    entry.dwSize = sizeof(entry);
    if (!Process32FirstW(snapshot.get(), &entry)) return 0;
    do {
        if (entry.th32ProcessID == pid) return entry.th32ParentProcessID;
    } while (Process32NextW(snapshot.get(), &entry));
    return 0;
}

bool predates(HANDLE older, HANDLE newer) {
    FILETIME old_created{}, new_created{}, unused{};
    require(GetProcessTimes(older, &old_created, &unused, &unused, &unused), "owner-time");
    require(GetProcessTimes(newer, &new_created, &unused, &unused, &unused), "launcher-time");
    return CompareFileTime(&old_created, &new_created) <= 0;
}

std::wstring self_path() {
    wchar_t path[32768];
    const DWORD length = GetModuleFileNameW(nullptr, path, _countof(path));
    require(length && length < _countof(path), "self-path");
    return std::wstring(path, length);
}

std::wstring process_image(HANDLE process) {
    wchar_t path[32768];
    DWORD length = _countof(path);
    require(QueryFullProcessImageNameW(process, 0, path, &length), "process-image");
    return std::wstring(path, length);
}

bool token_valid(const std::wstring& token) {
    return token.size() == 32 && token.find_first_not_of(L"0123456789abcdef") == token.npos;
}

bool mode_valid(const std::wstring& mode) {
    return mode == L"roundtrip" || mode == L"hold" || mode == L"pressure" || mode == L"excess";
}

DWORD pid_arg(const wchar_t* text) {
    if (!*text || std::wstring(text).find_first_not_of(L"0123456789") != std::wstring::npos)
        return 0;
    wchar_t* end = nullptr;
    errno = 0;
    const unsigned long value = std::wcstoul(text, &end, 10);
    return errno == ERANGE || *end ? 0 : value;
}

std::wstring pipe_path(const std::wstring& token, bool handoff) {
    return L"\\\\.\\pipe\\orkworks-harmless-" + token + (handoff ? L"-handoff" : L"");
}

HANDLE local_pipe(const std::wstring& path) {
    return CreateNamedPipeW(path.c_str(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1, 4096, 4096, 0, nullptr);
}

bool connected(HANDLE pipe) {
    if (ConnectNamedPipe(pipe, nullptr)) return false; // The instance started listening.
    const DWORD error = GetLastError();
    if (error == ERROR_PIPE_CONNECTED) return true;
    if (error == ERROR_PIPE_LISTENING) return false;
    if (error == ERROR_NO_DATA) {
        DisconnectNamedPipe(pipe);
        return false;
    }
    throw Failure{"pipe-connect", error};
}

bool peer_is(HANDLE pipe, HANDLE expected) {
    ULONG pid = 0;
    if (!GetNamedPipeClientProcessId(pipe, &pid) || pid != GetProcessId(expected)) return false;
    const Handle peer(OpenProcess(witness_rights, FALSE, pid));
    const HMODULE kernel = GetModuleHandleW(L"KernelBase.dll");
    const auto compare = kernel
        ? reinterpret_cast<decltype(&CompareObjectHandles)>(GetProcAddress(kernel, "CompareObjectHandles"))
        : nullptr;
    require(compare != nullptr, "peer-object-identity");
    return peer && live(expected) && compare(peer.get(), expected);
}

bool pipe_read(HANDLE pipe, char* byte) {
    DWORD received = 0;
    if (ReadFile(pipe, byte, 1, &received, nullptr)) return received == 1;
    const DWORD error = GetLastError();
    if (error == ERROR_NO_DATA) return false;
    throw Failure{"control-lost", error};
}

void write_all(HANDLE handle, const void* bytes, DWORD size, const char* operation) {
    const auto* cursor = static_cast<const char*>(bytes);
    while (size != 0) {
        DWORD sent = 0;
        require(WriteFile(handle, cursor, size, &sent, nullptr) && sent, operation);
        cursor += sent;
        size -= sent;
    }
}

void receipt(HANDLE pipe, const std::string& line) {
    // PIPE_NOWAIT prevents an unread control connection from blocking the supervisor.
    write_all(pipe, line.data(), static_cast<DWORD>(line.size()), "receipt-write");
}

class Attributes {
public:
    explicit Attributes(DWORD count) {
        SIZE_T bytes = 0;
        InitializeProcThreadAttributeList(nullptr, count, 0, &bytes);
        storage_.resize(bytes);
        require(InitializeProcThreadAttributeList(get(), count, 0, &bytes), "attribute-list");
    }

    ~Attributes() { DeleteProcThreadAttributeList(get()); }

    LPPROC_THREAD_ATTRIBUTE_LIST get() {
        return reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage_.data());
    }

    void add(DWORD_PTR key, void* value, SIZE_T size) {
        require(UpdateProcThreadAttribute(get(), 0, key, value, size, nullptr, nullptr), "attribute");
    }

private:
    std::vector<unsigned char> storage_;
};

PROCESS_INFORMATION create_child(std::wstring command, HANDLE (&stdio_handles)[3], HANDLE job) {
    HANDLE jobs[] = {job};
    Attributes attributes(job ? 2 : 1);
    attributes.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, stdio_handles, sizeof(stdio_handles));
    if (job) attributes.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs, sizeof(jobs));
    STARTUPINFOEXW startup{};
    startup.StartupInfo.cb = sizeof(startup);
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = stdio_handles[0];
    startup.StartupInfo.hStdOutput = stdio_handles[1];
    startup.StartupInfo.hStdError = stdio_handles[2];
    startup.lpAttributeList = attributes.get();
    const std::wstring image = self_path();
    command = L"\"" + image + L"\" " + command;
    wchar_t environment[] = {L'\0', L'\0'};
    PROCESS_INFORMATION child{};
    require(CreateProcessW(image.c_str(), command.data(), nullptr, nullptr, TRUE,
        EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
        environment, nullptr, &startup.StartupInfo, &child), "child-create");
    return child;
}

void resume(HANDLE thread) {
    require(ResumeThread(thread) == 1, "child-resume");
}

bool in_job(HANDLE process, HANDLE job) {
    BOOL member = FALSE;
    require(IsProcessInJob(process, job, &member), "job-membership");
    return member != FALSE;
}

struct Pipe {
    HANDLE raw_read = nullptr, raw_write = nullptr;
    Handle read, write;

    explicit Pipe(bool inherit_read) : read(make_pipe()), write(raw_write) {
        require(SetHandleInformation(inherit_read ? read.get() : write.get(),
            HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT), "stdio-inherit");
    }

    HANDLE make_pipe() {
        require(CreatePipe(&raw_read, &raw_write, nullptr, 4096), "stdio-pipe");
        return raw_read;
    }
};

bool pipe_eof(DWORD error) {
    return error == ERROR_BROKEN_PIPE || error == ERROR_PIPE_NOT_CONNECTED;
}

bool read_exact(HANDLE file, void* data, DWORD length) {
    auto* cursor = static_cast<char*>(data);
    while (length) {
        DWORD read = 0;
        if (!ReadFile(file, cursor, length, &read, nullptr) || !read) return false;
        cursor += read;
        length -= read;
    }
    return true;
}

bool expect_eof(HANDLE pipe) {
    char extra = 0;
    DWORD received = 0;
    // A successful zero-byte named-pipe read is not proof the writer closed.
    do {
        if (!ReadFile(pipe, &extra, 1, &received, nullptr)) return pipe_eof(GetLastError());
    } while (!received);
    return false;
}

struct Input {
    std::atomic<bool> done = false;
    std::atomic<bool> broken = false;

    void forward(Handle& destination, bool roundtrip) {
        const HANDLE source = GetStdHandle(STD_INPUT_HANDLE);
        try {
            // The closed fixture protocol permits one data frame in roundtrip
            // mode. The fixed end frame must precede EOF on this same pipe.
            std::uint32_t header = 0;
            if (roundtrip) {
                std::array<char, 1024> frame{};
                require(read_exact(source, &header, sizeof(header)) && header <= frame.size() &&
                    read_exact(source, frame.data(), header), "input-frame");
                write_all(destination.get(), &header, sizeof(header), "input-header");
                write_all(destination.get(), frame.data(), header, "input-payload");
            }
            require(read_exact(source, &header, sizeof(header)) && header == end_frame, "input-end");
            write_all(destination.get(), &header, sizeof(header), "input-end");
            require(expect_eof(source), "input-eof");
        } catch (const Failure&) {
            broken = true;
        }
        destination.close();
        done = true;
    }
};

struct Output {
    std::vector<char> bytes = std::vector<char>(stream_limit);
    std::mutex mutex;
    std::condition_variable changed;
    std::size_t received = 0;
    bool eof = false;
    std::atomic<bool> broken = false;
    std::atomic<bool> excess = false;
    std::atomic<bool> done = false;

    void read(HANDLE source) {
        char block[4096];
        DWORD size = 0;
        for (;;) {
            const BOOL read_ok = ReadFile(source, block, sizeof(block), &size, nullptr);
            const DWORD error = read_ok ? ERROR_SUCCESS : GetLastError();
            std::lock_guard<std::mutex> lock(mutex);
            if (!read_ok || !size) {
                broken = !read_ok && !pipe_eof(error);
                eof = true;
                changed.notify_one();
                return;
            }
            if (size > bytes.size() - received) {
                excess = true;
                return;
            }
            std::copy_n(block, size, bytes.data() + received);
            received += size;
            changed.notify_one();
        }
    }

    void write(HANDLE destination) {
        char block[4096];
        std::size_t sent = 0;
        for (;;) {
            DWORD count = 0;
            {
                std::unique_lock<std::mutex> lock(mutex);
                changed.wait(lock, [&] { return sent != received || eof; });
                if (sent == received) break;
                count = static_cast<DWORD>(std::min(sizeof(block), received - sent));
                std::copy_n(bytes.data() + sent, count, block);
            }
            try {
                write_all(destination, block, count, "output-write");
            } catch (const Failure&) {
                broken = true;
                return;
            }
            sent += count;
        }
        done = true;
    }
};

bool census_empty(HANDLE job) {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
    require(QueryInformationJobObject(job, JobObjectBasicAccountingInformation,
        &accounting, sizeof(accounting), nullptr), "job-census");
    return accounting.ActiveProcesses == 0;
}

bool settled(HANDLE job, HANDLE root, HANDLE descendant, ULONGLONG deadline) {
    do {
        if (exited(root) && exited(descendant) && census_empty(job)) return true;
        Sleep(10);
    } while (GetTickCount64() < deadline);
    return false;
}

bool success_status(HANDLE process) {
    DWORD code = 0;
    return GetExitCodeProcess(process, &code) && code == 0;
}

void wait_connect(HANDLE pipe, HANDLE expected, HANDLE controller, ULONGLONG deadline) {
    while (live(controller) && live(expected) && GetTickCount64() < deadline) {
        if (connected(pipe)) {
            if (peer_is(pipe, expected)) return;
            DisconnectNamedPipe(pipe);
        }
        Sleep(10);
    }
    throw Failure{"peer-unavailable", WAIT_TIMEOUT};
}

HANDLE receive_descendant(HANDLE handoff, HANDLE root, HANDLE controller, ULONGLONG deadline) {
    std::uintptr_t number = 0;
    auto* cursor = reinterpret_cast<char*>(&number);
    std::size_t offset = 0;
    while (live(controller) && live(root) && GetTickCount64() < deadline) {
        if (pipe_read(handoff, cursor + offset) && ++offset == sizeof(number)) {
            HANDLE witness = nullptr;
            require(DuplicateHandle(root, reinterpret_cast<HANDLE>(number), GetCurrentProcess(),
                &witness, witness_rights, FALSE, 0), "descendant-witness");
            return witness;
        }
        Sleep(1);
    }
    throw Failure{"descendant-unavailable", WAIT_TIMEOUT};
}

std::string witness_for(HANDLE target, HANDLE observer) {
    HANDLE witness = nullptr;
    require(DuplicateHandle(GetCurrentProcess(), target, observer, &witness, witness_rights, FALSE, 0),
        "observer-witness");
    return std::to_string(reinterpret_cast<std::uintptr_t>(witness));
}

std::string new_challenge() {
    std::array<unsigned char, 16> random{};
    require(BCryptGenRandom(nullptr, random.data(), static_cast<ULONG>(random.size()),
        BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0, "receipt-challenge");
    constexpr char hex[] = "0123456789abcdef";
    std::string challenge;
    challenge.reserve(2 * random.size());
    for (const unsigned char byte : random) {
        challenge.push_back(hex[byte >> 4]);
        challenge.push_back(hex[byte & 0xf]);
    }
    return challenge;
}

bool acknowledged(HANDLE pipe, HANDLE controller, const std::string& challenge) {
    const std::string expected = "A" + challenge;
    std::size_t read = 0;
    const ULONGLONG deadline = GetTickCount64() + 2000;
    while (live(controller) && GetTickCount64() < deadline) {
        char byte = 0;
        if (!pipe_read(pipe, &byte)) {
            Sleep(10);
            continue;
        }
        if (byte != expected[read]) return false;
        if (++read == expected.size()) return true;
    }
    return false;
}

int supervise(const std::wstring& mode, DWORD owner_pid, const std::wstring& token, DWORD observer_pid) {
    const Handle controller(OpenProcess(witness_rights, FALSE, owner_pid));
    require(controller && parent_pid(GetCurrentProcessId()) == owner_pid &&
        predates(controller.get(), GetCurrentProcess()) && live(controller.get()), "owner-identity");
    const Handle observer(observer_pid ? OpenProcess(witness_rights | PROCESS_DUP_HANDLE, FALSE, observer_pid)
                                      : nullptr);
    if (observer_pid) {
        const DWORD observer_parent = parent_pid(observer_pid);
        require(observer && observer_parent &&
            (observer_parent == owner_pid || observer_parent == parent_pid(owner_pid)) &&
            live(observer.get()) &&
            _wcsicmp(process_image(observer.get()).c_str(), self_path().c_str()) == 0, "observer-identity");
    }
    for (const DWORD stream : {STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE})
        require(GetFileType(GetStdHandle(stream)) == FILE_TYPE_PIPE, "controller-stdio");

    const Handle control(local_pipe(pipe_path(token, false)));
    require(static_cast<bool>(control), "control-pipe");
    const ULONGLONG deadline = GetTickCount64() + attempt_ms;
    wait_connect(control.get(), controller.get(), controller.get(), deadline);
    char hello = 0;
    while (!pipe_read(control.get(), &hello) && live(controller.get()) && GetTickCount64() < deadline)
        Sleep(10);
    require(hello == 'H' && live(controller.get()), "owner-hello");

    const Handle handoff(local_pipe(pipe_path(token, true)));
    require(static_cast<bool>(handoff), "handoff-pipe");
    const Handle job(CreateJobObjectW(nullptr, nullptr));
    require(static_cast<bool>(job), "job-create");
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    require(SetInformationJobObject(job.get(), JobObjectExtendedLimitInformation,
        &limits, sizeof(limits)), "job-limits");

    Pipe stdin_pipe(true), stdout_pipe(false), stderr_pipe(false);
    HANDLE stdio_handles[] = {stdin_pipe.read.get(), stdout_pipe.write.get(), stderr_pipe.write.get()};
    require(live(controller.get()), "owner-before-launch");
    const auto process = create_child(L"--root " + mode + L" " + token, stdio_handles, job.get());
    const Handle root(process.hProcess), root_thread(process.hThread);
    stdin_pipe.read.close();
    stdout_pipe.write.close();
    stderr_pipe.write.close();

    const Handle descendant([&] {
        try {
            if (!in_job(root.get(), job.get())) throw Failure{"root-job", 0};
            resume(root_thread.get());
            wait_connect(handoff.get(), root.get(), controller.get(), deadline);
            return receive_descendant(handoff.get(), root.get(), controller.get(), deadline);
        } catch (...) {
            // Admission can fail before we acquire the descendant witness. Inspect
            // both the retained root and the live Job while reporting no receipt.
            TerminateProcess(root.get(), job_termination_code);
            TerminateJobObject(job.get(), job_termination_code);
            settled(job.get(), root.get(), root.get(), GetTickCount64() + cleanup_ms);
            stop(12);
        }
    }());

    std::string id;
    for (const wchar_t character : token) id.push_back(static_cast<char>(character));
    Input input;
    Output out, err;
    const char* result = nullptr;
    DWORD status = 11;
    try {
        const DWORD descendant_pid = GetProcessId(descendant.get());
        require(descendant_pid && parent_pid(descendant_pid) == process.dwProcessId &&
            in_job(descendant.get(), job.get()) && live(descendant.get()), "descendant-job");
        std::string ready = "ready " + id + " " + std::to_string(process.dwProcessId)
            + " " + std::to_string(descendant_pid);
        if (observer) ready += " " + witness_for(root.get(), observer.get())
            + " " + witness_for(descendant.get(), observer.get())
            + " " + witness_for(GetCurrentProcess(), observer.get());

        // Thread handles are not inherited. The owning thread never joins a worker
        // during failure settlement. The OS ends workers when the launcher exits.
        std::thread([&] { input.forward(stdin_pipe.write, mode == L"roundtrip"); }).detach();
        std::thread([&] { out.read(stdout_pipe.read.get()); }).detach();
        std::thread([&] { out.write(GetStdHandle(STD_OUTPUT_HANDLE)); }).detach();
        std::thread([&] { err.read(stderr_pipe.read.get()); }).detach();
        std::thread([&] { err.write(GetStdHandle(STD_ERROR_HANDLE)); }).detach();

        require(live(controller.get()), "owner-before-release");
        receipt(handoff.get(), "R");
        receipt(control.get(), ready + "\n");
        while (!result) {
            if (!live(controller.get())) result = "owner-exited";
            else if (GetTickCount64() >= deadline) result = "deadline";
            else if (input.broken) result = "input-broken";
            else if (out.excess || err.excess) result = "output-excess";
            else if (out.broken || err.broken) result = "output-broken";
            else {
                char command = 0;
                if (pipe_read(control.get(), &command)) {
                    if (command == 'C') {
                        result = "cancelled";
                        status = 10;
                    } else {
                        result = "invalid-control";
                    }
                }
                if (!result && exited(root.get()) && exited(descendant.get()) && census_empty(job.get())) {
                    if (!success_status(root.get()) || !success_status(descendant.get()))
                        result = "target-failed";
                    else if (input.done && out.done && err.done && !input.broken &&
                             !out.broken && !err.broken) {
                        result = "complete";
                        status = 0;
                    }
                }
            }
            if (!result) Sleep(10);
        }
    } catch (const Failure& failure) {
        result = failure.operation;
    } catch (...) {
        result = "worker-start";
    }

    try {
        if (status != 0 &&
            (!TerminateJobObject(job.get(), job_termination_code) ||
             !settled(job.get(), root.get(), descendant.get(), GetTickCount64() + cleanup_ms)))
            stop(12);
    } catch (const Failure&) {
        stop(12);
    }

    try {
        // Exit 13 is available to the observer only after the two process
        // witnesses and the Job census succeeded and the controller is gone.
        if (exited(controller.get())) stop(13);
        const std::string challenge = new_challenge();
        receipt(control.get(), std::string(result) + " " + id +
            " root=1 descendant=1 active=0 ack=" + challenge + "\n");
        if (acknowledged(control.get(), controller.get(), challenge)) stop(status);
        stop(exited(controller.get()) ? 13 : 12);
    } catch (const Failure&) {
        // The controller's pipe can close just before its process is signaled.
        stop(WaitForSingleObject(controller.get(), 250) == WAIT_OBJECT_0 ? 13 : 12);
    }
}

void marker(const char* text, DWORD length) {
    write_all(GetStdHandle(STD_ERROR_HANDLE), text, length, "stderr-marker");
}

int root_fixture(const std::wstring& mode, const std::wstring& token) {
    Handle handoff(CreateFileW(pipe_path(token, true).c_str(), GENERIC_READ | GENERIC_WRITE,
        0, nullptr, OPEN_EXISTING, 0, nullptr));
    require(static_cast<bool>(handoff), "fixture-handoff");
    ULONG server_pid = 0;
    const DWORD pid = GetCurrentProcessId();
    require(GetNamedPipeServerProcessId(handoff.get(), &server_pid) && server_pid == parent_pid(pid),
        "fixture-handoff-parent");
    const Handle server(OpenProcess(witness_rights, FALSE, server_pid));
    require(server && live(server.get()) && predates(server.get(), GetCurrentProcess()) &&
        _wcsicmp(process_image(server.get()).c_str(), self_path().c_str()) == 0 &&
        in_job(GetCurrentProcess(), nullptr), "fixture-handoff-server");
    HANDLE handles[] = {GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE),
        GetStdHandle(STD_ERROR_HANDLE)};
    for (HANDLE handle : handles) {
        require(GetFileType(handle) == FILE_TYPE_PIPE, "child-stdio");
        require(SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT), "child-stdio-inherit");
    }
    // The actual root creates the descendant. Windows inherits the root's Job.
    const auto process = create_child(L"--descendant " + mode + L" " + std::to_wstring(pid), handles, nullptr);
    const Handle descendant(process.hProcess), thread(process.hThread);
    const auto number = reinterpret_cast<std::uintptr_t>(descendant.get());
    write_all(handoff.get(), &number, sizeof(number), "fixture-witness");
    char release = 0;
    require(read_exact(handoff.get(), &release, 1) && release == 'R', "fixture-release");
    resume(thread.get());
    handoff.close();

    marker("root\n", 5);
    if (mode == L"pressure" || mode == L"excess") {
        constexpr DWORD block_size = 4096;
        const std::array<char, block_size> data{};
        const DWORD target_bytes = mode == L"pressure" ? stream_limit / 2 : stream_limit + block_size;
        for (DWORD sent = 0; sent < target_bytes; sent += block_size)
            write_all(handles[1], data.data(), block_size, "fixture-stdout-pressure");
        marker("pressure\n", 9);
    } else if (mode == L"roundtrip") {
        std::uint32_t size = 0;
        std::array<char, 1024> frame{};
        require(read_exact(handles[0], &size, sizeof(size)) && size <= frame.size() &&
            read_exact(handles[0], frame.data(), size), "fixture-frame");
        write_all(handles[1], &size, sizeof(size), "fixture-frame-header");
        write_all(handles[1], frame.data(), size, "fixture-frame-body");
    }

    std::uint32_t end = 0;
    require(read_exact(handles[0], &end, sizeof(end)) && end == end_frame &&
        expect_eof(handles[0]), "fixture-stdin-eof");
    return 0;
}

int descendant_fixture(const std::wstring& mode, DWORD root_pid) {
    const Handle root(OpenProcess(witness_rights, FALSE, root_pid));
    require(root && parent_pid(GetCurrentProcessId()) == root_pid &&
        predates(root.get(), GetCurrentProcess()), "fixture-root-witness");
    require(WaitForSingleObject(root.get(), attempt_ms) == WAIT_OBJECT_0, "fixture-root-exit");
    if (mode != L"roundtrip") {
        marker("root-exited\n", 12);
        Sleep(INFINITE);
    }
    Sleep(75);
    constexpr char frame[] = {4, 0, 0, 0, 'l', 'a', 't', 'e'};
    write_all(GetStdHandle(STD_OUTPUT_HANDLE), frame, sizeof(frame), "fixture-late-frame");
    marker("late\n", 5);
    return 0;
}

int observe() {
    char line[128]{};
    DWORD launcher_pid = 0, root_pid = 0, descendant_pid = 0;
    unsigned long long first = 0, second = 0, third = 0;
    char extra = 0;
    if (!std::fgets(line, sizeof(line), stdin) ||
        sscanf_s(line, "%lu %lu %lu %llu %llu %llu %c",
            &launcher_pid, &root_pid, &descendant_pid, &first, &second, &third, &extra, 1u) != 6)
        return 2;
    const Handle root(reinterpret_cast<HANDLE>(static_cast<std::uintptr_t>(first)));
    const Handle descendant(reinterpret_cast<HANDLE>(static_cast<std::uintptr_t>(second)));
    const Handle launcher(reinterpret_cast<HANDLE>(static_cast<std::uintptr_t>(third)));
    require(launcher_pid && root_pid && descendant_pid && root_pid != descendant_pid &&
        GetProcessId(root.get()) == root_pid && GetProcessId(descendant.get()) == descendant_pid &&
        GetProcessId(launcher.get()) == launcher_pid && live(launcher.get()) &&
        live(root.get()) && live(descendant.get()), "observer-processes");
    const auto report = [](const std::string& line) {
        write_all(GetStdHandle(STD_OUTPUT_HANDLE), line.data(),
            static_cast<DWORD>(line.size()), "observer-report");
    };
    report("observing " + std::to_string(root_pid) + " " + std::to_string(descendant_pid) + "\n");

    const HANDLE processes[] = {root.get(), descendant.get()};
    WaitForMultipleObjects(_countof(processes), processes, TRUE, attempt_ms + cleanup_ms);
    const bool root_exited = exited(root.get());
    const bool descendant_exited = exited(descendant.get());
    report("exited root=" + std::to_string(root_exited) +
        " descendant=" + std::to_string(descendant_exited) + " census=unavailable\n");

    DWORD launcher_status = 0;
    require(WaitForSingleObject(launcher.get(), cleanup_ms) == WAIT_OBJECT_0 &&
        GetExitCodeProcess(launcher.get(), &launcher_status), "observer-launcher-exit");
    report("launcher-exit " + std::to_string(launcher_status) + "\n");
    return root_exited && descendant_exited ? 0 : 2;
}

} // namespace

int wmain(int argc, wchar_t** argv) {
    try {
        if (argc == 6 && std::wcscmp(argv[1], L"--run") == 0 && mode_valid(argv[2]) &&
            pid_arg(argv[3]) && token_valid(argv[4]) && (pid_arg(argv[5]) || std::wcscmp(argv[5], L"0") == 0))
            return supervise(argv[2], pid_arg(argv[3]), argv[4], pid_arg(argv[5]));
        if (argc == 4 && std::wcscmp(argv[1], L"--root") == 0 && mode_valid(argv[2]) && token_valid(argv[3]))
            return root_fixture(argv[2], argv[3]);
        if (argc == 4 && std::wcscmp(argv[1], L"--descendant") == 0 && mode_valid(argv[2]) && pid_arg(argv[3]))
            return descendant_fixture(argv[2], pid_arg(argv[3]));
        if (argc == 2 && std::wcscmp(argv[1], L"--observe") == 0) return observe();
    } catch (const Failure&) {
        // Its stderr stream is reserved for harmless target bytes.
        return 2;
    }
    return 2;
}
