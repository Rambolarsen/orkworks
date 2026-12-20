#include <Security/Security.h>
#include <CoreFoundation/CoreFoundation.h>
#include <string.h>

OSStatus orkworks_scanner_identity(pid_t pid, const char *pin) {
    if (!pin || strlen(pin) != 40 || strspn(pin, "0123456789abcdef") != 40)
        return errSecParam;

    CFNumberRef value = CFNumberCreate(NULL, kCFNumberIntType, &pid);
    if (!value) return errSecAllocate;
    const void *keys[] = {kSecGuestAttributePid};
    const void *values[] = {value};
    CFDictionaryRef attrs = CFDictionaryCreate(NULL, keys, values, 1,
        &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFRelease(value);
    if (!attrs) return errSecAllocate;

    SecCodeRef guest = NULL;
    OSStatus status = SecCodeCopyGuestWithAttributes(NULL, attrs, kSecCSDefaultFlags, &guest);
    CFRelease(attrs);
    if (status) return status;

    CFStringRef text = CFStringCreateWithFormat(NULL, NULL, CFSTR("cdhash H\"%s\""), pin);
    SecRequirementRef req = NULL;
    status = text ? SecRequirementCreateWithString(text, kSecCSDefaultFlags, &req)
                  : errSecAllocate;
    if (text) CFRelease(text);
    if (!status) {
        status = SecCodeCheckValidity(guest, kSecCSDefaultFlags, req);
        CFRelease(req);
    }
    CFRelease(guest);
    return status;
}

#include <errno.h>
#include <signal.h>
#include <spawn.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/wait.h>
#include <unistd.h>

_Static_assert(ATOMIC_INT_LOCK_FREE == 2, "signal-safe PID ownership");
static atomic_int candidate;

static int reap_candidate(pid_t pid) {
    int result;
    int killed = kill(pid, SIGKILL);
    pid_t waited;
    do {
        waited = waitpid(pid, &result, 0);
    } while (waited < 0 && errno == EINTR);
    if (killed || waited != pid ||
        !WIFSIGNALED(result) || WTERMSIG(result) != SIGKILL) return 0;
    return 1;
}

// Keep the outer Python timeout from orphaning a suspended child if Security stalls.
// Only async-signal-safe calls are allowed here.
static void timed_out(int signo) {
    pid_t pid = atomic_exchange(&candidate, 0);
    if (pid > 0) _exit(reap_candidate(pid) ? 5 : 6);
}

// Run only in the test's private directory. Never resume the candidate.
int main(int argc, char **argv) {
    if (argc != 3 || signal(SIGALRM, timed_out) == SIG_ERR) return 1;
    posix_spawnattr_t attr;
    if (posix_spawnattr_init(&attr)) return 2;
    pid_t pid;
    char *args[] = {"candidate", NULL};
    int failed = posix_spawnattr_setflags(&attr,
        POSIX_SPAWN_START_SUSPENDED | POSIX_SPAWN_CLOEXEC_DEFAULT) ||
        posix_spawn(&pid, "./candidate", NULL, &attr, args, NULL);
    posix_spawnattr_destroy(&attr);
    if (failed) return 3;

    candidate = pid;
    int stall = !strcmp(argv[2], "stall");
    alarm(stall ? 1 : 5);
    if (stall) pause();
    int restore_failed = !strcmp(argv[2], "restore") && rename("saved", "candidate");
    OSStatus status = orkworks_scanner_identity(pid, argv[1]);
    alarm(0);
    // A pending alarm may run on another thread. Only one path owns cleanup.
    if (!atomic_exchange(&candidate, 0)) {
        for (;;) pause();
    }
    if (!reap_candidate(pid) || restore_failed) return 4;
    printf("%d\n", (int)status);
    return 0;
}
