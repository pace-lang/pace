#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#include <stdint.h>
#include "../pace_runtime.h"

const char* pace_strerror_buf(int err, char* buf, size_t buf_len) {
    if (!buf || buf_len == 0) {
        return "";
    }
    buf[0] = '\0';
#ifdef _WIN32
    if (strerror_s(buf, buf_len, err) != 0) {
        snprintf(buf, buf_len, "error %d", err);
    }
    return buf;
#elif defined(__GLIBC__) && ((defined(_POSIX_C_SOURCE) && _POSIX_C_SOURCE >= 200112L && !defined(_GNU_SOURCE)) || (defined(_XOPEN_SOURCE) && _XOPEN_SOURCE >= 600 && !defined(_GNU_SOURCE)))
    if (strerror_r(err, buf, buf_len) != 0) {
        snprintf(buf, buf_len, "error %d", err);
    }
    return buf;
#elif defined(__GLIBC__)
    const char* msg = strerror_r(err, buf, buf_len);
    return msg ? msg : "";
#else
    if (strerror_r(err, buf, buf_len) != 0) {
        snprintf(buf, buf_len, "error %d", err);
    }
    return buf;
#endif
}

struct PaceString* pace_strerror_string(int err) {
    char buf[256];
    return pace_string_new(pace_strerror_buf(err, buf, sizeof(buf)));
}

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

typedef struct PaceArenaBlock {
    struct PaceArenaBlock* next;
    size_t cap;
    size_t used;
    uint8_t data[];
} PaceArenaBlock;

typedef struct PaceArena {
    PaceArenaBlock* head;
    PaceArenaBlock* current;
    size_t default_block_size;
    size_t total_cap;
    size_t total_used;
} PaceArena;

static PaceArenaBlock* pace_arena_block_new(size_t cap) {
    if (cap < 256) cap = 256;
    if (cap > SIZE_MAX - sizeof(PaceArenaBlock)) {
        pace_panic("Fatal error: arena block size overflow in pace_arena_block_new");
    }
    PaceArenaBlock* b = (PaceArenaBlock*)mi_malloc(sizeof(PaceArenaBlock) + cap);
    if (!b) {
        pace_panic("Fatal error: out of memory in pace_arena_block_new");
    }
    b->next = NULL;
    b->cap = cap;
    b->used = 0;
    return b;
}

int64_t pace_arena_new(int64_t initial_cap) {
    size_t cap = initial_cap > 0 ? (size_t)initial_cap : 65536;
    PaceArena* arena = (PaceArena*)mi_malloc(sizeof(PaceArena));
    if (!arena) {
        pace_panic("Fatal error: out of memory in pace_arena_new");
    }
    PaceArenaBlock* first = pace_arena_block_new(cap);
    arena->head = first;
    arena->current = first;
    arena->default_block_size = first->cap;
    arena->total_cap = first->cap;
    arena->total_used = 0;
    return (int64_t)(intptr_t)arena;
}

void* pace_arena_alloc(int64_t handle, int64_t size, int64_t align) {
    if (handle == 0) {
        pace_panic("Attempted to allocate from freed Arena");
    }
    if (size <= 0) {
        size = 1;
    }
    size_t a = (align > 0) ? (size_t)align : 8;
    // Round align up to a power of two if needed.
    if ((a & (a - 1)) != 0) {
        if (a > (SIZE_MAX / 2) + 1) {
            pace_panic("Arena allocation alignment overflow");
        }
        size_t p = 1;
        while (p < a) p <<= 1;
        a = p;
    }
    size_t sz = (size_t)size;
    PaceArena* arena = (PaceArena*)(intptr_t)handle;

    PaceArenaBlock* cur = arena->current;
    while (cur) {
        uintptr_t base = (uintptr_t)(cur->data + cur->used);
        size_t misalign = (size_t)(base & (a - 1));
        size_t pad = misalign ? (a - misalign) : 0;
        size_t avail = cur->cap - cur->used;
        if (pad <= avail && sz <= avail - pad) {
            size_t total = pad + sz;
            uint8_t* ptr = cur->data + cur->used + pad;
            cur->used += total;
            arena->total_used += total;
            arena->current = cur;
            return ptr;
        }
        cur = cur->next;
    }

    if (sz > SIZE_MAX - a) {
        pace_panic("Arena allocation size overflow");
    }
    size_t needed = sz + a;
    size_t next_cap = arena->default_block_size;
    if (next_cap < needed) {
        next_cap = needed;
    }
    PaceArenaBlock* nb = pace_arena_block_new(next_cap);
    PaceArenaBlock* tail = arena->head;
    while (tail->next) tail = tail->next;
    tail->next = nb;
    arena->total_cap += nb->cap;
    arena->current = nb;

    uintptr_t base = (uintptr_t)nb->data;
    size_t misalign = (size_t)(base & (a - 1));
    size_t pad = misalign ? (a - misalign) : 0;
    uint8_t* ptr = nb->data + pad;
    nb->used = pad + sz;
    arena->total_used += pad + sz;
    return ptr;
}

void pace_arena_reset(int64_t handle) {
    if (handle == 0) return;
    PaceArena* arena = (PaceArena*)(intptr_t)handle;
    PaceArenaBlock* b = arena->head;
    while (b) {
        b->used = 0;
        b = b->next;
    }
    arena->current = arena->head;
    arena->total_used = 0;
}

void pace_arena_free(int64_t handle) {
    if (handle == 0) return;
    PaceArena* arena = (PaceArena*)(intptr_t)handle;
    PaceArenaBlock* b = arena->head;
    while (b) {
        PaceArenaBlock* next = b->next;
        mi_free(b);
        b = next;
    }
    mi_free(arena);
}

int64_t pace_arena_used(int64_t handle) {
    if (handle == 0) return 0;
    PaceArena* arena = (PaceArena*)(intptr_t)handle;
    return (int64_t)arena->total_used;
}

int64_t pace_arena_capacity(int64_t handle) {
    if (handle == 0) return 0;
    PaceArena* arena = (PaceArena*)(intptr_t)handle;
    return (int64_t)arena->total_cap;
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
