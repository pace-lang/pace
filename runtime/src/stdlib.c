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

static int g_pace_argc = 0;
static char** g_pace_argv = NULL;

void pace_set_args(int argc, char** argv) {
    g_pace_argc = argc;
    g_pace_argv = argv;
}

PaceList* pace_process_args(void) {
    PaceList* out = pace_list_new(g_pace_argc > 4 ? (size_t)g_pace_argc : 4, pace_release);
    for (int i = 0; i < g_pace_argc; i++) {
        struct PaceString* s = pace_string_new(g_pace_argv[i] ? g_pace_argv[i] : "");
        pace_list_push(out, s);
        pace_release(s);
    }
    return out;
}

struct PaceString* pace_process_cwd(void) {
    char buf[4096];
#ifdef _WIN32
    if (_getcwd(buf, (int)sizeof(buf)) != NULL) {
#else
    if (getcwd(buf, sizeof(buf)) != NULL) {
#endif
        return pace_string_new(buf);
    }
    return pace_string_new("");
}

void pace_process_exit(int64_t code) {
    pace_thread_pool_shutdown();
    exit((int)code);
}

void pace_eprintln(struct PaceString* val) {
    if (val && val->data) {
        fprintf(stderr, "%s\n", val->data);
    } else {
        fprintf(stderr, "\n");
    }
}

PaceResult pace_read_line(void) {
    size_t cap = 128;
    size_t len = 0;
    char* line = (char*)mi_malloc(cap);
    if (!line) {
        pace_panic("Fatal error: out of memory in pace_read_line");
    }
    int c;
    while ((c = fgetc(stdin)) != EOF) {
        if (c == '\n') break;
        if (len + 1 >= cap) {
            cap *= 2;
            char* next = (char*)mi_realloc(line, cap);
            if (!next) {
                mi_free(line);
                pace_panic("Fatal error: out of memory in pace_read_line");
            }
            line = next;
        }
        line[len++] = (char)c;
    }
    if (c == EOF && len == 0) {
        mi_free(line);
        struct PaceString* err = pace_string_new("EOF");
        return (PaceResult){0, NULL, err};
    }
    while (len > 0 && line[len - 1] == '\r') {
        len--;
    }
    line[len] = '\0';
    struct PaceString* res = pace_string_new(line);
    mi_free(line);
    return (PaceResult){1, res, NULL};
}

int pace_file_exists(struct PaceString* path) {
    if (!path || !path->data) return 0;
    struct stat st;
    if (stat(path->data, &st) != 0) return 0;
    return S_ISREG(st.st_mode) ? 1 : 0;
}

static int pace_read_all_stream(FILE* f, char** out_buf, size_t* out_len, int* out_err) {
    if (fseek(f, 0, SEEK_END) == 0) {
        long sz = ftell(f);
        if (sz >= 0 && fseek(f, 0, SEEK_SET) == 0) {
            char* buf = (char*)mi_malloc((size_t)sz + 1);
            if (!buf) {
                *out_err = ENOMEM;
                return -1;
            }
            size_t read_n = sz > 0 ? fread(buf, 1, (size_t)sz, f) : 0;
            if (ferror(f)) {
                *out_err = errno ? errno : EIO;
                mi_free(buf);
                return -1;
            }
            buf[read_n] = '\0';
            *out_buf = buf;
            *out_len = read_n;
            return 0;
        }
    }
    // Non-seekable stream (pipe, FIFO, /proc, /dev/stdin, etc.)
    size_t cap = 4096;
    size_t len = 0;
    char* buf = (char*)mi_malloc(cap);
    if (!buf) {
        *out_err = ENOMEM;
        return -1;
    }
    for (;;) {
        if (len + 1 >= cap) {
            if (cap > SIZE_MAX / 2) {
                *out_err = ENOMEM;
                mi_free(buf);
                return -1;
            }
            cap *= 2;
            char* nb = (char*)mi_realloc(buf, cap);
            if (!nb) {
                *out_err = ENOMEM;
                mi_free(buf);
                return -1;
            }
            buf = nb;
        }
        size_t n = fread(buf + len, 1, cap - len - 1, f);
        len += n;
        if (n == 0) {
            if (ferror(f)) {
                *out_err = errno ? errno : EIO;
                mi_free(buf);
                return -1;
            }
            break;
        }
    }
    buf[len] = '\0';
    *out_buf = buf;
    *out_len = len;
    return 0;
}

PaceResult pace_file_read_text(struct PaceString* path) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    struct stat st;
    if (stat(path->data, &st) == 0 && S_ISDIR(st.st_mode)) {
        return (PaceResult){0, NULL, pace_string_new(strerror(EISDIR))};
    }
    FILE* f = fopen(path->data, "rb");
    if (!f) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    char* buf = NULL;
    size_t read_n = 0;
    int err = 0;
    if (pace_read_all_stream(f, &buf, &read_n, &err) != 0) {
        fclose(f);
        return (PaceResult){0, NULL, pace_string_new(strerror(err ? err : EINVAL))};
    }
    fclose(f);
    struct PaceString* res = pace_string_from_len(buf, read_n);
    mi_free(buf);
    return (PaceResult){1, res, NULL};
}

static PaceResult pace_file_write_mode(struct PaceString* path, struct PaceString* contents, const char* mode) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    FILE* f = fopen(path->data, mode);
    if (!f) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    if (contents && contents->data && contents->length > 0) {
        size_t written = fwrite(contents->data, 1, contents->length, f);
        if (written != contents->length) {
            int err = errno;
            fclose(f);
            return (PaceResult){0, NULL, pace_string_new(strerror(err))};
        }
    }
    fclose(f);
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_file_read_bytes(struct PaceString* path) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    struct stat st;
    if (stat(path->data, &st) == 0 && S_ISDIR(st.st_mode)) {
        return (PaceResult){0, NULL, pace_string_new(strerror(EISDIR))};
    }
    FILE* f = fopen(path->data, "rb");
    if (!f) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    char* buf = NULL;
    size_t read_n = 0;
    int err = 0;
    if (pace_read_all_stream(f, &buf, &read_n, &err) != 0) {
        fclose(f);
        return (PaceResult){0, NULL, pace_string_new(strerror(err ? err : EINVAL))};
    }
    fclose(f);
    size_t cap = read_n > 4 ? read_n : 4;
    PaceList* list = pace_list_new(cap, NULL);
    for (size_t i = 0; i < read_n; i++) {
        pace_list_push(list, (void*)(intptr_t)(unsigned char)buf[i]);
    }
    mi_free(buf);
    return (PaceResult){1, list, NULL};
}

PaceResult pace_file_write_bytes(struct PaceString* path, PaceList* bytes) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    FILE* f = fopen(path->data, "wb");
    if (!f) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    if (bytes) {
        int64_t n = pace_list_len(bytes);
        unsigned char chunk[4096];
        int64_t idx = 0;
        while (idx < n) {
            size_t count = 0;
            while (idx < n && count < sizeof(chunk)) {
                intptr_t v = (intptr_t)pace_list_get(bytes, idx++);
                chunk[count++] = (unsigned char)(v & 0xFF);
            }
            size_t written = fwrite(chunk, 1, count, f);
            if (written != count) {
                int err = errno;
                fclose(f);
                return (PaceResult){0, NULL, pace_string_new(strerror(err ? err : EIO))};
            }
        }
    }
    fclose(f);
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_file_write_text(struct PaceString* path, struct PaceString* contents) {
    return pace_file_write_mode(path, contents, "wb");
}

PaceResult pace_file_append_text(struct PaceString* path, struct PaceString* contents) {
    return pace_file_write_mode(path, contents, "ab");
}

PaceResult pace_file_remove(struct PaceString* path) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    if (remove(path->data) != 0) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_file_copy(struct PaceString* src, struct PaceString* dst) {
    if (!src || !src->data || !dst || !dst->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    FILE* in = fopen(src->data, "rb");
    if (!in) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    FILE* out = fopen(dst->data, "wb");
    if (!out) {
        int err = errno;
        fclose(in);
        return (PaceResult){0, NULL, pace_string_new(strerror(err))};
    }
    char buf[8192];
    size_t n;
    while ((n = fread(buf, 1, sizeof(buf), in)) > 0) {
        if (fwrite(buf, 1, n, out) != n) {
            int err = errno;
            fclose(in);
            fclose(out);
            return (PaceResult){0, NULL, pace_string_new(strerror(err))};
        }
    }
    if (ferror(in)) {
        int err = errno;
        fclose(in);
        fclose(out);
        return (PaceResult){0, NULL, pace_string_new(strerror(err))};
    }
    fclose(in);
    fclose(out);
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_file_move(struct PaceString* src, struct PaceString* dst) {
    if (!src || !src->data || !dst || !dst->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
#ifdef _WIN32
    if (!MoveFileExA(src->data, dst->data, MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED)) {
        return (PaceResult){0, NULL, pace_string_new("Failed to move file")};
    }
    return (PaceResult){1, NULL, NULL};
#else
    if (rename(src->data, dst->data) == 0) {
        return (PaceResult){1, NULL, NULL};
    }
    if (errno == EXDEV) {
        PaceResult cp = pace_file_copy(src, dst);
        if (!cp.is_ok) return cp;
        return pace_file_remove(src);
    }
    return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
#endif
}

PaceResult pace_file_size(struct PaceString* path) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    struct stat st;
    if (stat(path->data, &st) != 0) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    return (PaceResult){1, (void*)(intptr_t)st.st_size, NULL};
}

int pace_dir_exists(struct PaceString* path) {
    if (!path || !path->data) return 0;
    struct stat st;
    if (stat(path->data, &st) != 0) return 0;
    return S_ISDIR(st.st_mode) ? 1 : 0;
}

PaceResult pace_dir_make(struct PaceString* path) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
#ifdef _WIN32
    int rc = _mkdir(path->data);
#else
    int rc = mkdir(path->data, 0755);
#endif
    if (rc != 0 && errno != EEXIST) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    return (PaceResult){1, NULL, NULL};
}

static int pace_mkdir_single(const char* p) {
#ifdef _WIN32
    int rc = _mkdir(p);
#else
    int rc = mkdir(p, 0755);
#endif
    if (rc == 0) return 0;
    if (errno == EEXIST) {
        struct stat st;
        if (stat(p, &st) == 0 && S_ISDIR(st.st_mode)) {
            return 0;
        }
        errno = ENOTDIR;
    }
    return -1;
}

PaceResult pace_dir_make_all(struct PaceString* path) {
    if (!path || !path->data || path->length == 0) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    char* buf = (char*)mi_malloc(path->length + 1);
    if (!buf) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    memcpy(buf, path->data, path->length + 1);
    for (size_t i = 1; i < path->length; i++) {
        if (buf[i] == '/' || buf[i] == '\\') {
#ifdef _WIN32
            if (i == 2 && buf[1] == ':') continue;
#endif
            char saved = buf[i];
            buf[i] = '\0';
            if (pace_mkdir_single(buf) != 0) {
                int err = errno;
                mi_free(buf);
                return (PaceResult){0, NULL, pace_string_new(strerror(err))};
            }
            buf[i] = saved;
        }
    }
    if (pace_mkdir_single(buf) != 0) {
        int err = errno;
        mi_free(buf);
        return (PaceResult){0, NULL, pace_string_new(strerror(err))};
    }
    mi_free(buf);
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_dir_list(struct PaceString* path) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    PaceList* list = pace_list_new(16, pace_release);
#ifdef _WIN32
    size_t len = path->length;
    char* pattern = (char*)mi_malloc(len + 4);
    if (!pattern) {
        pace_release(list);
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    memcpy(pattern, path->data, len);
    if (len > 0 && path->data[len - 1] != '/' && path->data[len - 1] != '\\') {
        pattern[len++] = '\\';
    }
    pattern[len++] = '*';
    pattern[len] = '\0';
    WIN32_FIND_DATAA fd;
    HANDLE h = FindFirstFileA(pattern, &fd);
    mi_free(pattern);
    if (h == INVALID_HANDLE_VALUE) {
        pace_release(list);
        return (PaceResult){0, NULL, pace_string_new("Failed to open directory")};
    }
    do {
        if (strcmp(fd.cFileName, ".") != 0 && strcmp(fd.cFileName, "..") != 0) {
            struct PaceString* entry = pace_string_new(fd.cFileName);
            pace_list_push(list, entry);
            pace_release(entry);
        }
    } while (FindNextFileA(h, &fd));
    FindClose(h);
#else
    DIR* d = opendir(path->data);
    if (!d) {
        pace_release(list);
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") != 0 && strcmp(ent->d_name, "..") != 0) {
            struct PaceString* entry = pace_string_new(ent->d_name);
            pace_list_push(list, entry);
            pace_release(entry);
        }
    }
    closedir(d);
#endif
    return (PaceResult){1, list, NULL};
}

static int pace_dir_remove_cstr(const char* path) {
    struct stat st;
    if (stat(path, &st) != 0) return -1;
    if (!S_ISDIR(st.st_mode)) {
        return remove(path);
    }
#ifdef _WIN32
    size_t len = strlen(path);
    char* pattern = (char*)mi_malloc(len + 4);
    if (!pattern) return -1;
    memcpy(pattern, path, len);
    if (len > 0 && path[len - 1] != '/' && path[len - 1] != '\\') pattern[len++] = '\\';
    pattern[len++] = '*';
    pattern[len] = '\0';
    WIN32_FIND_DATAA fd;
    HANDLE h = FindFirstFileA(pattern, &fd);
    mi_free(pattern);
    if (h != INVALID_HANDLE_VALUE) {
        do {
            if (strcmp(fd.cFileName, ".") == 0 || strcmp(fd.cFileName, "..") == 0) continue;
            size_t clen = len + 1 + strlen(fd.cFileName) + 2;
            char* child = (char*)mi_malloc(clen);
            if (child) {
                snprintf(child, clen, "%s\\%s", path, fd.cFileName);
                pace_dir_remove_cstr(child);
                mi_free(child);
            }
        } while (FindNextFileA(h, &fd));
        FindClose(h);
    }
    return _rmdir(path);
#else
    DIR* d = opendir(path);
    if (!d) return -1;
    struct dirent* ent;
    int rc = 0;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        size_t clen = strlen(path) + 1 + strlen(ent->d_name) + 1;
        char* child = (char*)mi_malloc(clen);
        if (!child) { rc = -1; break; }
        snprintf(child, clen, "%s/%s", path, ent->d_name);
        if (pace_dir_remove_cstr(child) != 0) rc = -1;
        mi_free(child);
        if (rc != 0) break;
    }
    closedir(d);
    if (rc != 0) return -1;
    return rmdir(path);
#endif
}

PaceResult pace_dir_remove(struct PaceString* path) {
    if (!path || !path->data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid path")};
    }
    struct stat st;
    if (stat(path->data, &st) != 0) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    if (!S_ISDIR(st.st_mode)) {
        return (PaceResult){0, NULL, pace_string_new(strerror(ENOTDIR))};
    }
    if (pace_dir_remove_cstr(path->data) != 0) {
        return (PaceResult){0, NULL, pace_string_new(strerror(errno))};
    }
    return (PaceResult){1, NULL, NULL};
}

static int pace_is_sep(char c) {
    return c == '/' || c == '\\';
}

struct PaceString* pace_path_join(struct PaceString* a, struct PaceString* b) {
    const char* sa = (a && a->data) ? a->data : "";
    size_t la = (a && a->data) ? a->length : 0;
    const char* sb = (b && b->data) ? b->data : "";
    size_t lb = (b && b->data) ? b->length : 0;
    if (la == 0) return pace_stdlib_str_slice(sb, lb);
    if (lb == 0) return pace_stdlib_str_slice(sa, la);
    if (pace_is_sep(sb[0])) return pace_stdlib_str_slice(sb, lb);
    while (la > 1 && pace_is_sep(sa[la - 1])) la--;
    int need_sep = !pace_is_sep(sa[la - 1]);
    char* buf = (char*)mi_malloc(la + (size_t)need_sep + lb + 1);
    if (!buf) return pace_string_new("");
    memcpy(buf, sa, la);
    size_t pos = la;
#ifdef _WIN32
    if (need_sep) buf[pos++] = '\\';
#else
    if (need_sep) buf[pos++] = '/';
#endif
    memcpy(buf + pos, sb, lb);
    buf[pos + lb] = '\0';
    struct PaceString* res = pace_string_new(buf);
    mi_free(buf);
    return res;
}

static size_t pace_trimmed_path_len(const char* s, size_t len) {
    while (len > 1 && pace_is_sep(s[len - 1])) len--;
    return len;
}

struct PaceString* pace_path_dirname(struct PaceString* path) {
    if (!path || !path->data || path->length == 0) return pace_string_new(".");
    size_t len = pace_trimmed_path_len(path->data, path->length);
    for (size_t i = len; i > 0; i--) {
        if (pace_is_sep(path->data[i - 1])) {
            if (i == 1) return pace_stdlib_str_slice(path->data, 1);
            return pace_stdlib_str_slice(path->data, i - 1);
        }
    }
    return pace_string_new(".");
}

struct PaceString* pace_path_basename(struct PaceString* path) {
    if (!path || !path->data || path->length == 0) return pace_string_new("");
    size_t len = pace_trimmed_path_len(path->data, path->length);
    for (size_t i = len; i > 0; i--) {
        if (pace_is_sep(path->data[i - 1])) {
            return pace_stdlib_str_slice(path->data + i, len - i);
        }
    }
    return pace_stdlib_str_slice(path->data, len);
}

struct PaceString* pace_path_ext(struct PaceString* path) {
    struct PaceString* base = pace_path_basename(path);
    if (!base || !base->data || base->length == 0) {
        if (base) pace_release(base);
        return pace_string_new("");
    }
    struct PaceString* res = pace_string_new("");
    for (size_t i = base->length; i > 1; i--) {
        if (base->data[i - 1] == '.') {
            pace_release(res);
            res = pace_stdlib_str_slice(base->data + i - 1, base->length - (i - 1));
            break;
        }
    }
    pace_release(base);
    return res;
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

int64_t pace_time_now_ms(void) {
    struct timespec ts;
#ifdef _WIN32
    timespec_get(&ts, TIME_UTC);
#else
    clock_gettime(CLOCK_REALTIME, &ts);
#endif
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
}

int64_t pace_time_monotonic_ms(void) {
#ifdef _WIN32
    static LARGE_INTEGER freq = {0};
    LARGE_INTEGER counter;
    if (freq.QuadPart == 0) {
        QueryPerformanceFrequency(&freq);
    }
    QueryPerformanceCounter(&counter);
    return (int64_t)((counter.QuadPart * 1000) / freq.QuadPart);
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
#endif
}

void pace_time_sleep_ms(int64_t ms) {
    if (ms <= 0) return;
#ifdef _WIN32
    Sleep((DWORD)ms);
#else
    struct timespec ts, rem;
    ts.tv_sec = ms / 1000;
    ts.tv_nsec = (ms % 1000) * 1000000L;
    while (nanosleep(&ts, &rem) == -1 && errno == EINTR) {
        ts = rem;
    }
#endif
}

static int64_t pace_days_from_civil(int64_t y, int64_t m, int64_t d) {
    y -= m <= 2;
    int64_t era = (y >= 0 ? y : y - 399) / 400;
    int64_t yoe = y - era * 400;
    int64_t doy = (153 * (m + (m > 2 ? -3 : 9)) + 2) / 5 + d - 1;
    int64_t doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    return era * 146097 + doe - 719468;
}

static int pace_is_leap_year(int64_t y) {
    return (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0);
}

static int pace_days_in_month(int64_t y, int64_t m) {
    static const int days[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    if (m < 1 || m > 12) return 0;
    if (m == 2 && pace_is_leap_year(y)) return 29;
    return days[m - 1];
}

static int pace_validate_calendar_parts(
    int64_t year, int64_t month, int64_t day,
    int64_t hour, int64_t minute, int64_t second, int64_t ms
) {
    if (month < 1 || month > 12) return 0;
    int max_day = pace_days_in_month(year, month);
    if (day < 1 || day > max_day) return 0;
    if (hour < 0 || hour > 23) return 0;
    if (minute < 0 || minute > 59) return 0;
    if (second < 0 || second > 59) return 0;
    if (ms < 0 || ms > 999) return 0;
    return 1;
}

static void pace_split_epoch_ms(int64_t epoch_ms, time_t* out_sec, int64_t* out_ms) {
    int64_t sec = epoch_ms / 1000;
    int64_t rem = epoch_ms % 1000;
    if (rem < 0) {
        rem += 1000;
        sec -= 1;
    }
    *out_sec = (time_t)sec;
    *out_ms = rem;
}

static PaceList* pace_tm_to_parts(const struct tm* t, int64_t ms, int64_t offset_sec) {
    PaceList* out = pace_list_new(10, NULL);
    pace_list_push(out, (void*)(intptr_t)(t->tm_year + 1900));
    pace_list_push(out, (void*)(intptr_t)(t->tm_mon + 1));
    pace_list_push(out, (void*)(intptr_t)t->tm_mday);
    pace_list_push(out, (void*)(intptr_t)t->tm_hour);
    pace_list_push(out, (void*)(intptr_t)t->tm_min);
    pace_list_push(out, (void*)(intptr_t)t->tm_sec);
    pace_list_push(out, (void*)(intptr_t)ms);
    pace_list_push(out, (void*)(intptr_t)t->tm_wday);
    pace_list_push(out, (void*)(intptr_t)(t->tm_yday + 1));
    pace_list_push(out, (void*)(intptr_t)offset_sec);
    return out;
}

PaceList* pace_datetime_utc_parts(int64_t epoch_ms) {
    time_t sec = 0;
    int64_t ms = 0;
    pace_split_epoch_ms(epoch_ms, &sec, &ms);
    struct tm tm_utc;
    memset(&tm_utc, 0, sizeof(tm_utc));
#ifdef _WIN32
    gmtime_s(&tm_utc, &sec);
#else
    gmtime_r(&sec, &tm_utc);
#endif
    return pace_tm_to_parts(&tm_utc, ms, 0);
}

PaceList* pace_datetime_local_parts(int64_t epoch_ms) {
    time_t sec = 0;
    int64_t ms = 0;
    pace_split_epoch_ms(epoch_ms, &sec, &ms);
    struct tm tm_local;
    memset(&tm_local, 0, sizeof(tm_local));
#ifdef _WIN32
    localtime_s(&tm_local, &sec);
#else
    localtime_r(&sec, &tm_local);
#endif
    int64_t local_as_utc_days = pace_days_from_civil(
        (int64_t)tm_local.tm_year + 1900,
        (int64_t)tm_local.tm_mon + 1,
        (int64_t)tm_local.tm_mday
    );
    int64_t local_as_utc_sec = local_as_utc_days * 86400
        + (int64_t)tm_local.tm_hour * 3600
        + (int64_t)tm_local.tm_min * 60
        + (int64_t)tm_local.tm_sec;
    int64_t offset_sec = local_as_utc_sec - (int64_t)sec;
    return pace_tm_to_parts(&tm_local, ms, offset_sec);
}

PaceResult pace_datetime_from_utc_parts(
    int64_t year, int64_t month, int64_t day,
    int64_t hour, int64_t minute, int64_t second, int64_t ms
) {
    if (!pace_validate_calendar_parts(year, month, day, hour, minute, second, ms)) {
        return (PaceResult){0, NULL, pace_string_new("Invalid UTC DateTime components")};
    }
    int64_t days = pace_days_from_civil(year, month, day);
    int64_t epoch_sec = days * 86400 + hour * 3600 + minute * 60 + second;
    int64_t epoch_ms = epoch_sec * 1000 + ms;
    return (PaceResult){1, (void*)(intptr_t)epoch_ms, NULL};
}

PaceResult pace_datetime_from_local_parts(
    int64_t year, int64_t month, int64_t day,
    int64_t hour, int64_t minute, int64_t second, int64_t ms
) {
    if (!pace_validate_calendar_parts(year, month, day, hour, minute, second, ms)) {
        return (PaceResult){0, NULL, pace_string_new("Invalid local DateTime components")};
    }
    struct tm t;
    memset(&t, 0, sizeof(t));
    t.tm_year = (int)(year - 1900);
    t.tm_mon = (int)(month - 1);
    t.tm_mday = (int)day;
    t.tm_hour = (int)hour;
    t.tm_min = (int)minute;
    t.tm_sec = (int)second;
    t.tm_isdst = -1;
    errno = 0;
    time_t sec = mktime(&t);
    if (sec == (time_t)-1 && errno != 0) {
        return (PaceResult){0, NULL, pace_string_new("Failed to convert local DateTime")};
    }
    int64_t epoch_ms = (int64_t)sec * 1000 + ms;
    return (PaceResult){1, (void*)(intptr_t)epoch_ms, NULL};
}

double pace_math_sqrt(double x) { return sqrt(x); }
double pace_math_pow(double x, double y) { return pow(x, y); }
double pace_math_abs(double x) { return fabs(x); }
double pace_math_round(double x) { return round(x); }
double pace_math_floor(double x) { return floor(x); }
double pace_math_ceil(double x) { return ceil(x); }
double pace_math_sin(double x) { return sin(x); }
double pace_math_cos(double x) { return cos(x); }
double pace_math_tan(double x) { return tan(x); }
double pace_math_log(double x) { return log(x); }
double pace_math_exp(double x) { return exp(x); }
double pace_math_atan2(double y, double x) { return atan2(y, x); }
int pace_math_is_nan(double x) { return isnan(x) ? 1 : 0; }

#if !defined(_WIN32) && !defined(__STDC_NO_ATOMICS__)
static _Atomic uint64_t g_pace_rng_state = 0;

double pace_math_random(void) {
    uint64_t cur = atomic_load_explicit(&g_pace_rng_state, memory_order_relaxed);
    uint64_t next;
    do {
        uint64_t x = cur;
        if (x == 0) {
            x = (uint64_t)pace_time_monotonic_ms() ^ ((uint64_t)pace_os_pid() << 16) ^ 0x9e3779b97f4a7c15ULL;
            if (x == 0) x = 0x9e3779b97f4a7c15ULL;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        next = x;
    } while (!atomic_compare_exchange_weak_explicit(
        &g_pace_rng_state,
        &cur,
        next,
        memory_order_relaxed,
        memory_order_relaxed
    ));
    uint64_t r = next * 0x2545F4914F6CDD1DULL;
    return (double)(r >> 11) * (1.0 / 9007199254740992.0);
}
#else
static volatile LONG64 g_pace_rng_state = 0;

double pace_math_random(void) {
    LONG64 cur = g_pace_rng_state;
    LONG64 next;
    for (;;) {
        uint64_t x = (uint64_t)cur;
        if (x == 0) {
            x = (uint64_t)pace_time_monotonic_ms() ^ ((uint64_t)pace_os_pid() << 16) ^ 0x9e3779b97f4a7c15ULL;
            if (x == 0) x = 0x9e3779b97f4a7c15ULL;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        next = (LONG64)x;
        LONG64 prev = InterlockedCompareExchange64(&g_pace_rng_state, next, cur);
        if (prev == cur) break;
        cur = prev;
    }
    uint64_t r = (uint64_t)next * 0x2545F4914F6CDD1DULL;
    return (double)(r >> 11) * (1.0 / 9007199254740992.0);
}
#endif

static int g_pace_test_used = 0;
static int g_pace_test_finished = 0;
static int g_pace_test_atexit_registered = 0;

static void pace_test_atexit_check(void) {
    if (g_pace_test_used && !g_pace_test_finished) {
        fprintf(stderr, "Error: std/test assertions or test() blocks ran without calling finishTests()\n");
        _Exit(1);
    }
}

void pace_test_mark_used(void) {
    g_pace_test_used = 1;
    if (!g_pace_test_atexit_registered) {
        g_pace_test_atexit_registered = 1;
        atexit(pace_test_atexit_check);
    }
}

#include <setjmp.h>

static jmp_buf g_pace_panic_env;
static int g_pace_panic_active = 0;
static char g_pace_panic_msg[512];

void pace_panic_try_longjmp(const char* msg) {
    if (g_pace_panic_active) {
        snprintf(g_pace_panic_msg, sizeof(g_pace_panic_msg), "%s", msg ? msg : "panic");
        longjmp(g_pace_panic_env, 1);
    }
}

typedef struct {
    void (*func)(void*);
    void* env;
} PaceTestClosure;

struct PaceString* pace_test_catch_panic(void* closure_ptr) {
    if (!closure_ptr) return NULL;
    PaceTestClosure* c = (PaceTestClosure*)closure_ptr;
    int prev = g_pace_panic_active;
    jmp_buf prev_env;
    if (prev) memcpy(&prev_env, &g_pace_panic_env, sizeof(jmp_buf));
    g_pace_panic_active = 1;
    g_pace_panic_msg[0] = '\0';
    if (setjmp(g_pace_panic_env) == 0) {
        void (*fn)(void*) = c->func;
        fn(c->env);
        g_pace_panic_active = prev;
        if (prev) memcpy(&g_pace_panic_env, &prev_env, sizeof(jmp_buf));
        return NULL;
    }
    g_pace_panic_active = prev;
    if (prev) memcpy(&g_pace_panic_env, &prev_env, sizeof(jmp_buf));
    return pace_string_new(g_pace_panic_msg);
}

void pace_test_mark_finished(void) {
    g_pace_test_finished = 1;
}

static inline PaceResult pace_fh_err(const char* msg) {
    return (PaceResult){0, NULL, pace_string_new(msg ? msg : "unknown error")};
}

PaceResult pace_fh_open(struct PaceString* path, struct PaceString* mode) {
    const char* p = (path && path->data) ? path->data : "";
    const char* m = (mode && mode->data) ? mode->data : "r";
    FILE* fp = fopen(p, m);
    if (!fp) {
        return pace_fh_err(strerror(errno));
    }
    return (PaceResult){1, (void*)(intptr_t)fp, NULL};
}

int pace_fh_eof(int64_t handle) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return 1;
    int c = fgetc(fp);
    if (c == EOF) return 1;
    ungetc(c, fp);
    return 0;
}

PaceResult pace_fh_read_line(int64_t handle) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    size_t cap = 128;
    size_t len = 0;
    char* buf = (char*)mi_malloc(cap);
    if (!buf) return pace_fh_err("Out of memory");
    int c;
    while ((c = fgetc(fp)) != EOF) {
        if (c == '\n') break;
        if (len + 1 >= cap) {
            cap *= 2;
            char* next = (char*)mi_realloc(buf, cap);
            if (!next) {
                mi_free(buf);
                return pace_fh_err("Out of memory");
            }
            buf = next;
        }
        buf[len++] = (char)c;
    }
    if (len > 0 && buf[len - 1] == '\r') {
        len--;
    }
    struct PaceString* out = pace_string_from_len(buf, len);
    mi_free(buf);
    return (PaceResult){1, out, NULL};
}

PaceResult pace_fh_read_bytes(int64_t handle, int64_t max_bytes) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    if (max_bytes <= 0) return (PaceResult){1, pace_list_new(4, NULL), NULL};
    char* buf = (char*)mi_malloc((size_t)max_bytes);
    if (!buf) return pace_fh_err("Out of memory");
    size_t n = fread(buf, 1, (size_t)max_bytes, fp);
    PaceList* out = pace_list_new(n < 4 ? 4 : n, NULL);
    for (size_t i = 0; i < n; i++) {
        pace_list_push(out, (void*)(intptr_t)(unsigned char)buf[i]);
    }
    mi_free(buf);
    return (PaceResult){1, out, NULL};
}

PaceResult pace_fh_write_text(int64_t handle, struct PaceString* text) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    if (text && text->data && text->length > 0) {
        if (fwrite(text->data, 1, text->length, fp) != text->length) {
            return pace_fh_err(strerror(errno));
        }
    }
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_fh_write_bytes(int64_t handle, PaceList* bytes) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    int64_t n = bytes ? pace_list_len(bytes) : 0;
    if (n > 0) {
        char* buf = (char*)mi_malloc((size_t)n);
        if (!buf) return pace_fh_err("Out of memory");
        for (int64_t i = 0; i < n; i++) {
            buf[i] = (char)(unsigned char)((int64_t)(intptr_t)pace_list_get(bytes, i) & 0xFF);
        }
        size_t written = fwrite(buf, 1, (size_t)n, fp);
        mi_free(buf);
        if (written != (size_t)n) {
            return pace_fh_err(strerror(errno));
        }
    }
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_fh_flush(int64_t handle) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    if (fflush(fp) != 0) return pace_fh_err(strerror(errno));
    return (PaceResult){1, NULL, NULL};
}

void pace_fh_close(int64_t handle) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (fp) {
        fclose(fp);
    }
}

