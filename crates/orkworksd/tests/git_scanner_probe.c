// Disposable macOS qualification worker. No Keychain or sidecar code.
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc != 3 || strcmp(argv[1], "--git-context-scan") != 0) return 1;
    if (getenv("SCANNER_PRIVATE") || getenv("HOME")) return 2;
    if (fcntl(PROBE_FD, F_GETFD) != -1 || errno != EBADF) return 3;
    if (chdir(argv[2]) != 0) return 4;
    if (access("record", F_OK) == 0) {
        FILE *marker = fopen("ran", "w");
        if (!marker) return 7;
        fclose(marker);
    }
    if (access("stall", F_OK) == 0) {
        FILE *record = fopen("pid", "w");
        if (!record) return 5;
        fprintf(record, "%d\n", getpid());
        fclose(record);
        sleep(20);
        return 6;
    }
    if (access("pipe", F_OK) == 0) {
        if (fork() == 0) sleep(10);
        return 0;
    }
    puts("ORKWORKS_GIT_CONTEXT {\"dirty\":true,\"changed_files\":7,\"is_worktree\":false}");
    return 0;
}
