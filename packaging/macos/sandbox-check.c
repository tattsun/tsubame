// Asks the kernel what the sandbox of a running process allows it, for
// CI's check of the inference process (check-inference.sh):
//
//     sandbox-check <pid> sandboxed
//     sandbox-check <pid> <operation> [<path, or a Mach service's name>]
//
// Prints "sandboxed" or "not sandboxed", or "allowed" or "denied"; exits 2
// if the kernel gave no answer. The question is put to the sandbox's
// rules; nothing is tried, so nothing is opened, sent or started. A
// process without a sandbox is allowed everything.
//
// sandbox_check is in libSystem (libsystem_sandbox) but not in the SDK's
// headers; it is declared here as WebKit's and Chromium's sandbox code
// declare it. SANDBOX_CHECK_NO_REPORT, a flag added to the filter's type,
// keeps a denied question out of the system log.

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>

extern int sandbox_check(pid_t pid, const char *operation, int type, ...);
extern const int SANDBOX_CHECK_NO_REPORT;

enum { FILTER_NONE = 0, FILTER_PATH = 1, FILTER_GLOBAL_NAME = 2 };

int main(int argc, char **argv) {
    if (argc < 3 || argc > 4) {
        fprintf(stderr, "usage: sandbox-check <pid> sandboxed | <operation> [<path or name>]\n");
        return 2;
    }
    char *end = NULL;
    long pid = strtol(argv[1], &end, 10);
    if (*argv[1] == '\0' || *end != '\0' || pid <= 0) {
        fprintf(stderr, "sandbox-check: not a process id: %s\n", argv[1]);
        return 2;
    }
    const char *operation = argv[2];
    int sandboxed_question = strcmp(operation, "sandboxed") == 0;
    int answer;
    errno = 0;
    if (sandboxed_question) {
        answer = sandbox_check((pid_t)pid, NULL, FILTER_NONE);
    } else if (argc == 4) {
        int type = strcmp(operation, "mach-lookup") == 0 ? FILTER_GLOBAL_NAME : FILTER_PATH;
        answer = sandbox_check((pid_t)pid, operation, type | SANDBOX_CHECK_NO_REPORT, argv[3]);
    } else {
        answer = sandbox_check((pid_t)pid, operation, FILTER_NONE | SANDBOX_CHECK_NO_REPORT);
    }
    if (answer < 0) {
        fprintf(stderr, "sandbox-check: %s %s: %s\n", argv[1], operation, strerror(errno));
        return 2;
    }
    if (sandboxed_question) {
        puts(answer ? "sandboxed" : "not sandboxed");
    } else {
        puts(answer ? "denied" : "allowed");
    }
    return 0;
}
