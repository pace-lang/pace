#if !defined(_WIN32) && !defined(__APPLE__)
#define _POSIX_C_SOURCE 200809L
#endif
#include <errno.h>
#include <math.h>
#if !defined(_WIN32) && !defined(__STDC_NO_ATOMICS__)
#include <stdatomic.h>
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#ifdef _WIN32
#include <direct.h>
#include <windows.h>
#ifndef S_ISREG
#define S_ISREG(m) (((m) & _S_IFMT) == _S_IFREG)
#endif
#ifndef S_ISDIR
#define S_ISDIR(m) (((m) & _S_IFMT) == _S_IFDIR)
#endif
#else
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/wait.h>
#include <unistd.h>
#ifdef __APPLE__
#include <crt_externs.h>
#include <sys/sysctl.h>
#else
extern char** environ;
#endif
#endif
#include "../pace_runtime.h"

static struct PaceString* pace_stdlib_str_slice(const char* src, size_t len) {
    return pace_string_from_len(src, len);
}

PaceResult pace_process_exec(struct PaceString* cmd) {
    if (!cmd || !cmd->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid command")};
    }
    int rc = system(cmd->data);
    if (rc == -1) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
#ifdef _WIN32
    int code = rc;
#else
    int code = WIFEXITED(rc) ? WEXITSTATUS(rc) : (WIFSIGNALED(rc) ? (128 + WTERMSIG(rc)) : rc);
#endif
    return (PaceResult){1, (void*)(intptr_t)code, NULL};
}

static char* pace_append_chunk(char* buf, size_t* len, size_t* cap, const char* chunk, size_t n) {
    if (!buf || *len + n + 1 > *cap) {
        size_t new_cap = (*cap == 0) ? 1024 : *cap * 2;
        while (new_cap < *len + n + 1) new_cap *= 2;
        char* next = (char*)mi_realloc(buf, new_cap);
        if (!next) {
            pace_panic("Fatal error: out of memory in pace_append_chunk");
        }
        buf = next;
        *cap = new_cap;
    }
    memcpy(buf + *len, chunk, n);
    *len += n;
    buf[*len] = '\0';
    return buf;
}

static PaceResult pace_make_process_output(int code, const char* out_buf, size_t out_len, const char* err_buf, size_t err_len) {
    PaceList* res = pace_list_new(3, pace_release);
    char code_buf[32];
    snprintf(code_buf, sizeof(code_buf), "%d", code);
    struct PaceString* s_code = pace_string_new(code_buf);
    struct PaceString* s_out = pace_stdlib_str_slice(out_buf ? out_buf : "", out_len);
    struct PaceString* s_err = pace_stdlib_str_slice(err_buf ? err_buf : "", err_len);
    pace_list_push(res, s_code);
    pace_list_push(res, s_out);
    pace_list_push(res, s_err);
    pace_release(s_code);
    pace_release(s_out);
    pace_release(s_err);
    return (PaceResult){1, res, NULL};
}

#ifdef _WIN32
typedef struct {
    HANDLE pipe;
    char* buf;
    size_t len;
    size_t cap;
} PacePipeReader;

static DWORD WINAPI pace_win_pipe_reader_thread(LPVOID param) {
    PacePipeReader* r = (PacePipeReader*)param;
    char chunk[4096];
    DWORD n = 0;
    while (ReadFile(r->pipe, chunk, sizeof(chunk), &n, NULL) && n > 0) {
        r->buf = pace_append_chunk(r->buf, &r->len, &r->cap, chunk, (size_t)n);
    }
    return 0;
}

static PaceResult pace_win_run_cmdline(char* cmdline) {
    SECURITY_ATTRIBUTES sa;
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;

    HANDLE out_read = NULL, out_write = NULL;
    HANDLE err_read = NULL, err_write = NULL;
    if (!CreatePipe(&out_read, &out_write, &sa, 0)) {
        return (PaceResult){0, NULL, pace_string_new("Failed to create stdout pipe")};
    }
    SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0);
    if (!CreatePipe(&err_read, &err_write, &sa, 0)) {
        CloseHandle(out_read);
        CloseHandle(out_write);
        return (PaceResult){0, NULL, pace_string_new("Failed to create stderr pipe")};
    }
    SetHandleInformation(err_read, HANDLE_FLAG_INHERIT, 0);

    STARTUPINFOA si;
    ZeroMemory(&si, sizeof(si));
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = out_write;
    si.hStdError = err_write;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);

    PROCESS_INFORMATION pi;
    ZeroMemory(&pi, sizeof(pi));
    BOOL ok = CreateProcessA(NULL, cmdline, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi);
    CloseHandle(out_write);
    CloseHandle(err_write);
    if (!ok) {
        CloseHandle(out_read);
        CloseHandle(err_read);
        return (PaceResult){0, NULL, pace_string_new("Failed to start process")};
    }

    PacePipeReader out_r = {out_read, (char*)mi_malloc(1024), 0, 1024};
    PacePipeReader err_r = {err_read, (char*)mi_malloc(1024), 0, 1024};
    if (out_r.buf) out_r.buf[0] = '\0'; else out_r.cap = 0;
    if (err_r.buf) err_r.buf[0] = '\0'; else err_r.cap = 0;

    HANDLE threads[2];
    threads[0] = CreateThread(NULL, 0, pace_win_pipe_reader_thread, &out_r, 0, NULL);
    threads[1] = CreateThread(NULL, 0, pace_win_pipe_reader_thread, &err_r, 0, NULL);
    if (threads[0]) { WaitForSingleObject(threads[0], INFINITE); CloseHandle(threads[0]); }
    if (threads[1]) { WaitForSingleObject(threads[1], INFINITE); CloseHandle(threads[1]); }
    CloseHandle(out_read);
    CloseHandle(err_read);

    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD exit_code = 1;
    GetExitCodeProcess(pi.hProcess, &exit_code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);

    PaceResult res = pace_make_process_output((int)exit_code, out_r.buf, out_r.len, err_r.buf, err_r.len);
    mi_free(out_r.buf);
    mi_free(err_r.buf);
    return res;
}

static void pace_win_append_quoted_arg(char** buf, size_t* len, size_t* cap, const char* arg) {
    int needs_quotes = (*arg == '\0');
    for (const char* p = arg; *p; p++) {
        if (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\v' || *p == '"') {
            needs_quotes = 1;
            break;
        }
    }
    if (!needs_quotes) {
        *buf = pace_append_chunk(*buf, len, cap, arg, strlen(arg));
        return;
    }
    *buf = pace_append_chunk(*buf, len, cap, "\"", 1);
    for (const char* p = arg; ; p++) {
        size_t backslashes = 0;
        while (*p == '\\') { backslashes++; p++; }
        if (*p == '\0') {
            for (size_t i = 0; i < backslashes * 2; i++) *buf = pace_append_chunk(*buf, len, cap, "\\", 1);
            break;
        } else if (*p == '"') {
            for (size_t i = 0; i < backslashes * 2 + 1; i++) *buf = pace_append_chunk(*buf, len, cap, "\\", 1);
            *buf = pace_append_chunk(*buf, len, cap, "\"", 1);
        } else {
            for (size_t i = 0; i < backslashes; i++) *buf = pace_append_chunk(*buf, len, cap, "\\", 1);
            *buf = pace_append_chunk(*buf, len, cap, p, 1);
        }
    }
    *buf = pace_append_chunk(*buf, len, cap, "\"", 1);
}
#else
static PaceResult pace_posix_collect_process(pid_t pid, int out_fd, int err_fd) {
    char* out_buf = (char*)mi_malloc(1024);
    char* err_buf = (char*)mi_malloc(1024);
    size_t out_len = 0, out_cap = out_buf ? 1024 : 0;
    size_t err_len = 0, err_cap = err_buf ? 1024 : 0;
    if (out_buf) out_buf[0] = '\0';
    if (err_buf) err_buf[0] = '\0';

    struct pollfd fds[2];
    fds[0].fd = out_fd;
    fds[0].events = POLLIN;
    fds[1].fd = err_fd;
    fds[1].events = POLLIN;
    int open_fds = 2;
    char chunk[4096];

    while (open_fds > 0) {
        int pr = poll(fds, 2, -1);
        if (pr < 0) {
            if (errno == EINTR) continue;
            break;
        }
        for (int i = 0; i < 2; i++) {
            if (fds[i].fd < 0) continue;
            if (fds[i].revents & (POLLIN | POLLHUP | POLLERR)) {
                ssize_t n = read(fds[i].fd, chunk, sizeof(chunk));
                if (n > 0) {
                    if (i == 0) out_buf = pace_append_chunk(out_buf, &out_len, &out_cap, chunk, (size_t)n);
                    else err_buf = pace_append_chunk(err_buf, &err_len, &err_cap, chunk, (size_t)n);
                } else if (n == 0 || (n < 0 && errno != EINTR)) {
                    close(fds[i].fd);
                    fds[i].fd = -1;
                    open_fds--;
                }
            }
        }
    }
    if (fds[0].fd >= 0) close(fds[0].fd);
    if (fds[1].fd >= 0) close(fds[1].fd);

    int status = 0;
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {}
    int code = WIFEXITED(status) ? WEXITSTATUS(status) : (WIFSIGNALED(status) ? (128 + WTERMSIG(status)) : status);

    PaceResult res = pace_make_process_output(code, out_buf, out_len, err_buf, err_len);
    mi_free(out_buf);
    mi_free(err_buf);
    return res;
}
#endif

PaceResult pace_process_run_raw(struct PaceString* cmd) {
    if (!cmd || !cmd->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid command")};
    }
#ifdef _WIN32
    size_t clen = cmd->length + 16;
    char* cmdline = (char*)mi_malloc(clen);
    if (!cmdline) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    snprintf(cmdline, clen, "cmd.exe /c %s", cmd->data);
    PaceResult res = pace_win_run_cmdline(cmdline);
    mi_free(cmdline);
    return res;
#else
    int out_pipe[2];
    int err_pipe[2];
    if (pipe(out_pipe) != 0) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    if (pipe(err_pipe) != 0) {
        int err = errno;
        close(out_pipe[0]);
        close(out_pipe[1]);
        return (PaceResult){0, NULL, pace_string_new(strerror(err))};
    }
    pid_t pid = fork();
    if (pid < 0) {
        int err = errno;
        close(out_pipe[0]);
        close(out_pipe[1]);
        close(err_pipe[0]);
        close(err_pipe[1]);
        return (PaceResult){0, NULL, pace_string_new(strerror(err))};
    }
    if (pid == 0) {
        dup2(out_pipe[1], STDOUT_FILENO);
        dup2(err_pipe[1], STDERR_FILENO);
        close(out_pipe[0]);
        close(out_pipe[1]);
        close(err_pipe[0]);
        close(err_pipe[1]);
        execl("/bin/sh", "sh", "-c", cmd->data, (char*)NULL);
        _exit(127);
    }
    close(out_pipe[1]);
    close(err_pipe[1]);
    return pace_posix_collect_process(pid, out_pipe[0], err_pipe[0]);
#endif
}

PaceResult pace_process_run_args(PaceList* args) {
    int64_t argc = pace_list_len(args);
    if (!args || argc <= 0) {
        return (PaceResult){0, NULL, pace_string_new("process.runArgs requires at least 1 argument")};
    }
#ifdef _WIN32
    size_t cap = 256, len = 0;
    char* cmdline = (char*)mi_malloc(cap);
    if (!cmdline) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    cmdline[0] = '\0';
    for (int64_t i = 0; i < argc; i++) {
        struct PaceString* s = (struct PaceString*)pace_list_get(args, i);
        if (i > 0) cmdline = pace_append_chunk(cmdline, &len, &cap, " ", 1);
        pace_win_append_quoted_arg(&cmdline, &len, &cap, (s && s->data) ? s->data : "");
    }
    PaceResult res = pace_win_run_cmdline(cmdline);
    mi_free(cmdline);
    return res;
#else
    char** argv = (char**)mi_calloc((size_t)argc + 1, sizeof(char*));
    if (!argv) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    for (int64_t i = 0; i < argc; i++) {
        struct PaceString* s = (struct PaceString*)pace_list_get(args, i);
        argv[i] = (s && s->data) ? s->data : "";
    }
    argv[argc] = NULL;

    int out_pipe[2];
    int err_pipe[2];
    if (pipe(out_pipe) != 0) {
        mi_free(argv);
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    if (pipe(err_pipe) != 0) {
        int err = errno;
        close(out_pipe[0]);
        close(out_pipe[1]);
        mi_free(argv);
        return (PaceResult){0, NULL, pace_string_new(strerror(err))};
    }
    pid_t pid = fork();
    if (pid < 0) {
        int err = errno;
        close(out_pipe[0]);
        close(out_pipe[1]);
        close(err_pipe[0]);
        close(err_pipe[1]);
        mi_free(argv);
        return (PaceResult){0, NULL, pace_string_new(strerror(err))};
    }
    if (pid == 0) {
        dup2(out_pipe[1], STDOUT_FILENO);
        dup2(err_pipe[1], STDERR_FILENO);
        close(out_pipe[0]);
        close(out_pipe[1]);
        close(err_pipe[0]);
        close(err_pipe[1]);
        execvp(argv[0], argv);
        _exit(127);
    }
    close(out_pipe[1]);
    close(err_pipe[1]);
    mi_free(argv);
    return pace_posix_collect_process(pid, out_pipe[0], err_pipe[0]);
#endif
}

struct PaceString* pace_env_get(struct PaceString* key) {
    if (!key || !key->data) return NULL;
#ifdef _WIN32
    DWORD needed = GetEnvironmentVariableA(key->data, NULL, 0);
    if (needed == 0) {
        if (GetLastError() == ERROR_ENVVAR_NOT_FOUND) return NULL;
        return pace_string_new("");
    }
    char* buf = (char*)mi_malloc(needed);
    if (!buf) return NULL;
    DWORD written = GetEnvironmentVariableA(key->data, buf, needed);
    struct PaceString* res = pace_stdlib_str_slice(buf, (size_t)written);
    mi_free(buf);
    return res;
#else
    const char* v = getenv(key->data);
    if (!v) return NULL;
    return pace_string_new(v);
#endif
}

void pace_env_set(struct PaceString* key, struct PaceString* val) {
    if (!key || !key->data) return;
    const char* v = (val && val->data) ? val->data : "";
#ifdef _WIN32
    SetEnvironmentVariableA(key->data, v);
#else
    setenv(key->data, v, 1);
#endif
}

int pace_env_has(struct PaceString* key) {
    if (!key || !key->data) return 0;
#ifdef _WIN32
    DWORD needed = GetEnvironmentVariableA(key->data, NULL, 0);
    if (needed == 0 && GetLastError() == ERROR_ENVVAR_NOT_FOUND) return 0;
    return 1;
#else
    return getenv(key->data) != NULL ? 1 : 0;
#endif
}

void pace_env_remove(struct PaceString* key) {
    if (!key || !key->data) return;
#ifdef _WIN32
    SetEnvironmentVariableA(key->data, NULL);
#else
    unsetenv(key->data);
#endif
}

PaceMap* pace_env_vars(void) {
    PaceMap* map = pace_map_new(32, 1, pace_release);
#ifdef _WIN32
    LPCH env = GetEnvironmentStringsA();
    if (env) {
        for (const char* p = env; *p != '\0'; p += strlen(p) + 1) {
            const char* eq = strchr(p, '=');
            if (eq && eq > p) {
                struct PaceString* k = pace_stdlib_str_slice(p, (size_t)(eq - p));
                struct PaceString* v = pace_string_new(eq + 1);
                pace_map_set_str(map, k, v);
                pace_release(k);
                pace_release(v);
            }
        }
        FreeEnvironmentStringsA(env);
    }
#else
#ifdef __APPLE__
    char** envp = *_NSGetEnviron();
#else
    char** envp = environ;
#endif
    if (envp) {
        for (char** p = envp; *p != NULL; p++) {
            const char* eq = strchr(*p, '=');
            if (eq && eq > *p) {
                struct PaceString* k = pace_stdlib_str_slice(*p, (size_t)(eq - *p));
                struct PaceString* v = pace_string_new(eq + 1);
                pace_map_set_str(map, k, v);
                pace_release(k);
                pace_release(v);
            }
        }
    }
#endif
    return map;
}

struct PaceString* pace_os_name(void) {
#if defined(__APPLE__)
    return pace_string_new("macos");
#elif defined(_WIN32)
    return pace_string_new("windows");
#else
    return pace_string_new("linux");
#endif
}

struct PaceString* pace_os_arch(void) {
#if defined(__x86_64__) || defined(_M_X64)
    return pace_string_new("x86_64");
#elif defined(__aarch64__) || defined(_M_ARM64)
    return pace_string_new("aarch64");
#elif defined(__i386__) || defined(_M_IX86)
    return pace_string_new("x86");
#elif defined(__arm__) || defined(_M_ARM)
    return pace_string_new("arm");
#elif defined(__riscv)
    return pace_string_new("riscv64");
#else
    return pace_string_new("unknown");
#endif
}

struct PaceString* pace_os_home_dir(void) {
#ifdef _WIN32
    const char* home = getenv("USERPROFILE");
    if (!home || !*home) home = getenv("HOME");
#else
    const char* home = getenv("HOME");
#endif
    if (!home || !*home) return NULL;
    return pace_string_new(home);
}

struct PaceString* pace_os_temp_dir(void) {
#ifdef _WIN32
    char buf[MAX_PATH + 1];
    DWORD n = GetTempPathA(MAX_PATH, buf);
    if (n > 0 && n <= MAX_PATH) {
        while (n > 1 && (buf[n - 1] == '\\' || buf[n - 1] == '/')) {
            buf[--n] = '\0';
        }
        return pace_string_new(buf);
    }
    return pace_string_new("C:\\Windows\\Temp");
#else
    const char* tmp = getenv("TMPDIR");
    if (tmp && *tmp) {
        size_t len = strlen(tmp);
        while (len > 1 && tmp[len - 1] == '/') len--;
        return pace_stdlib_str_slice(tmp, len);
    }
    return pace_string_new("/tmp");
#endif
}

int64_t pace_os_cpus(void) {
#ifdef _WIN32
    SYSTEM_INFO sysinfo;
    GetSystemInfo(&sysinfo);
    return sysinfo.dwNumberOfProcessors > 0 ? (int64_t)sysinfo.dwNumberOfProcessors : 1;
#elif defined(__APPLE__)
    int count = 0;
    size_t size = sizeof(count);
    if (sysctlbyname("hw.ncpu", &count, &size, NULL, 0) == 0 && count > 0) {
        return (int64_t)count;
    }
    return 1;
#else
    long n = sysconf(_SC_NPROCESSORS_ONLN);
    return n > 0 ? (int64_t)n : 1;
#endif
}

int64_t pace_os_pid(void) {
#ifdef _WIN32
    return (int64_t)GetCurrentProcessId();
#else
    return (int64_t)getpid();
#endif
}

struct PaceString* pace_os_hostname(void) {
#ifdef _WIN32
    char buf[256];
    DWORD sz = sizeof(buf);
    if (GetComputerNameA(buf, &sz)) {
        return pace_string_new(buf);
    }
    return pace_string_new("unknown");
#else
    char buf[256];
    if (gethostname(buf, sizeof(buf)) == 0) {
        buf[sizeof(buf) - 1] = '\0';
        return pace_string_new(buf);
    }
    return pace_string_new("unknown");
#endif
}

