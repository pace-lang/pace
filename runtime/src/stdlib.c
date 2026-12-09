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

