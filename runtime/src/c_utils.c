#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#include "../pace_runtime.h"

struct PaceString* pace_format_string(const char* fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int size = vsnprintf(NULL, 0, fmt, args);
    va_end(args);
    if (size < 0) {
        abort();
    }

    struct PaceString* s = pace_string_alloc((size_t)size);
    va_start(args, fmt);
    vsnprintf(s->data, (size_t)size + 1, fmt, args);
    va_end(args);

    return s;
}

int pace_rt_printf(const char* fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int res = vprintf(fmt, args);
    va_end(args);
    return res;
}

int pace_rt_eprintf(const char* fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int res = vfprintf(stderr, fmt, args);
    va_end(args);
    fflush(stderr);
    return res;
}

void* pace_raw_calloc(size_t count, size_t size) {
    return mi_calloc(count, size);
}

void pace_raw_free(void* ptr) {
    mi_free(ptr);
}

#ifdef _WIN32
#include <windows.h>
#else
#include <time.h>
#include <unistd.h>
#endif

static uint64_t pace_mix_seed(uint64_t x) {
    x = (x ^ (x >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)) * UINT64_C(0x94d049bb133111eb);
    x ^= (x >> 31);
    return x ? x : UINT64_C(0x9e3779b97f4a7c15);
}

uint64_t pace_hash_seed_cached = 0;

uint64_t pace_hash_seed(void) {
#ifdef _MSC_VER
    int64_t cur = InterlockedCompareExchange64((volatile int64_t*)&pace_hash_seed_cached, 0, 0);
#else
    uint64_t cur = __atomic_load_n(&pace_hash_seed_cached, __ATOMIC_RELAXED);
#endif
    if (cur != 0) {
        return cur;
    }

    uint64_t seed = 0;
#ifdef _WIN32
    LARGE_INTEGER qpc;
    QueryPerformanceCounter(&qpc);
    seed = ((uint64_t)qpc.QuadPart) ^ ((uint64_t)GetCurrentProcessId() << 32) ^ (uintptr_t)&seed;
#else
    FILE* f = fopen("/dev/urandom", "rb");
    if (f) {
        if (fread(&seed, sizeof(seed), 1, f) != 1) {
            seed = 0;
        }
        fclose(f);
    }
    if (seed == 0) {
        seed = ((uint64_t)time(NULL) << 32) ^ ((uint64_t)getpid() << 16) ^ (uintptr_t)&seed ^ (uintptr_t)&pace_hash_seed;
    }
#endif
    seed = pace_mix_seed(seed);

#ifdef _MSC_VER
    int64_t prev = InterlockedCompareExchange64((volatile int64_t*)&pace_hash_seed_cached, (int64_t)seed, 0);
    return prev != 0 ? (uint64_t)prev : seed;
#else
    uint64_t expected = 0;
    if (__atomic_compare_exchange_n(&pace_hash_seed_cached, &expected, seed, 0, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
        return seed;
    }
    return expected;
#endif
}
