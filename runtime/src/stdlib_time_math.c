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

int64_t pace_time_monotonic_ns(void) {
#ifdef _WIN32
    static LARGE_INTEGER freq = {0};
    LARGE_INTEGER counter;
    if (freq.QuadPart == 0) {
        QueryPerformanceFrequency(&freq);
    }
    QueryPerformanceCounter(&counter);
    int64_t secs = counter.QuadPart / freq.QuadPart;
    int64_t rem = counter.QuadPart % freq.QuadPart;
    return secs * 1000000000LL + (rem * 1000000000LL) / freq.QuadPart;
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
#endif
}

void pace_time_sleep_ms(int64_t ms) {
    if (ms <= 0) return;
    if (pace_in_fiber()) {
        pace_fiber_yield_ms(ms);
        return;
    }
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
static int g_pace_test_failed = 0;
static int g_pace_test_atexit_registered = 0;
static void (*g_pace_test_finish_fn)(void*) = NULL;
static void* g_pace_test_finish_env = NULL;

static void pace_test_atexit_check(void) {
    if (!g_pace_test_used) {
        return;
    }
    if (g_pace_test_finish_fn) {
        void (*fn)(void*) = g_pace_test_finish_fn;
        void* env = g_pace_test_finish_env;
        g_pace_test_finish_fn = NULL;
        g_pace_test_finish_env = NULL;
        fn(env);
    }
    if (g_pace_test_failed) {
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

void pace_test_mark_failed(void) {
    g_pace_test_failed = 1;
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

void pace_test_register_finish(void* closure_ptr) {
    if (!closure_ptr) return;
    PaceTestClosure* c = (PaceTestClosure*)closure_ptr;
    g_pace_test_finish_fn = c->func;
    g_pace_test_finish_env = c->env;
    pace_test_mark_used();
}

static inline PaceResult pace_fh_err(const char* msg) {
    return (PaceResult){0, NULL, pace_string_new(msg ? msg : "unknown error")};
}

static inline PaceResult pace_fh_errno(int err) {
    return (PaceResult){0, NULL, pace_strerror_string(err)};
}

PaceResult pace_fh_open(struct PaceString* path, struct PaceString* mode) {
    const char* p = (path && path->data) ? path->data : "";
    const char* m = (mode && mode->data) ? mode->data : "r";
    FILE* fp = fopen(p, m);
    if (!fp) {
        return pace_fh_errno(errno);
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
    if (max_bytes <= 0) return (PaceResult){1, pace_bytes_new(), NULL};
    uint8_t* buf = (uint8_t*)mi_malloc((size_t)max_bytes);
    if (!buf) return pace_fh_err("Out of memory");
    errno = 0;
    size_t n = fread(buf, 1, (size_t)max_bytes, fp);
    if (n < (size_t)max_bytes && ferror(fp)) {
        int err = errno;
        mi_free(buf);
        return err ? pace_fh_errno(err) : pace_fh_err("Read error");
    }
    PaceBytes* out = pace_bytes_from_raw(buf, n);
    mi_free(buf);
    return (PaceResult){1, out, NULL};
}

PaceResult pace_fh_write_text(int64_t handle, struct PaceString* text) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    if (text && text->data && text->length > 0) {
        if (fwrite(text->data, 1, text->length, fp) != text->length) {
            return pace_fh_errno(errno);
        }
    }
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_fh_write_bytes(int64_t handle, PaceBytes* bytes) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    int64_t n = bytes ? pace_bytes_len(bytes) : 0;
    const uint8_t* data = bytes ? pace_bytes_data(bytes) : NULL;
    if (n > 0 && data) {
        size_t written = fwrite(data, 1, (size_t)n, fp);
        if (written != (size_t)n) {
            return pace_fh_errno(errno);
        }
    }
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_fh_flush(int64_t handle) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (!fp) return pace_fh_err("FileHandle is closed");
    if (fflush(fp) != 0) return pace_fh_errno(errno);
    return (PaceResult){1, NULL, NULL};
}

void pace_fh_close(int64_t handle) {
    FILE* fp = (FILE*)(intptr_t)handle;
    if (fp) {
        fclose(fp);
    }
}

