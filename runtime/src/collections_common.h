#ifndef PACE_COLLECTIONS_COMMON_H
#define PACE_COLLECTIONS_COMMON_H

#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "../pace_runtime.h"

#define MAP_STATE_EMPTY 0
#define MAP_STATE_OCCUPIED 1
#define MAP_STATE_TOMBSTONE 2

extern uint64_t pace_hash_seed_cached;
uint64_t pace_hash_seed(void);

#if defined(__GNUC__) || defined(__clang__)
#define PACE_LIKELY(x) __builtin_expect(!!(x), 1)
#else
#define PACE_LIKELY(x) (x)
#endif

static inline uint64_t pace_fast_hash_seed(void) {
    uint64_t s = pace_hash_seed_cached;
    if (PACE_LIKELY(s != 0)) return s;
    return pace_hash_seed();
}

static inline uint64_t hash_int(int64_t x) {
    uint64_t z = (uint64_t)x ^ pace_fast_hash_seed();
    z = (z ^ (z >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)) * UINT64_C(0x94d049bb133111eb);
    return z ^ (z >> 31);
}

static inline int pace_float_key_eq(double a, double b) {
    return (a == b) || (isnan(a) && isnan(b));
}

static inline uint64_t hash_float(double x) {
    if (isnan(x)) {
        return hash_int((int64_t)UINT64_C(0x7ff8000000000000));
    }
    if (x == 0.0) x = 0.0;
    uint64_t bits = 0;
    memcpy(&bits, &x, sizeof(double));
    return hash_int((int64_t)bits);
}

static inline uint64_t hash_str(struct PaceString* str) {
    if (!str || !str->data) return 0;
    size_t len = str->length;
    uint64_t h = pace_fast_hash_seed() ^ ((uint64_t)len * UINT64_C(0x9e3779b97f4a7c15));
    const uint8_t* p = (const uint8_t*)str->data;
    while (len >= 8) {
        uint64_t v;
        memcpy(&v, p, 8);
        h ^= v;
        h *= UINT64_C(0xbf58476d1ce4e5b9);
        h = (h ^ (h >> 30));
        p += 8;
        len -= 8;
    }
    if (len >= 4) {
        uint32_t v;
        memcpy(&v, p, 4);
        h ^= (uint64_t)v;
        h *= UINT64_C(0x94d049bb133111eb);
        p += 4;
        len -= 4;
    }
    while (len > 0) {
        h ^= (uint64_t)(*p++);
        h *= UINT64_C(1099511628211);
        len--;
    }
    h = (h ^ (h >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 27)) * UINT64_C(0x94d049bb133111eb);
    return h ^ (h >> 31);
}

static inline size_t pace_hash_cap_for_count(size_t count) {
    if (count == 0) return 0;
    size_t needed = (count > (SIZE_MAX - 6) / 10) ? count : (count * 10 + 6) / 7;
    size_t cap = 16;
    while (cap < needed && cap <= (SIZE_MAX / 2)) cap *= 2;
    return cap;
}

static inline uint64_t pace_hash_combine_inline(uint64_t h, uint64_t k) {
    h ^= k + UINT64_C(0x9e3779b97f4a7c15) + (h << 6) + (h >> 2);
    return h;
}

static inline int key_str_eq(struct PaceString* a, struct PaceString* b) {
    if (a == b) return 1;
    if (!a || !b) return 0;
    if (a->length != b->length) return 0;
    return memcmp(a->data, b->data, a->length) == 0;
}

#endif // PACE_COLLECTIONS_COMMON_H
