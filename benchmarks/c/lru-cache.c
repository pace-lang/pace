#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#define MAP_CAP 32768
#define MAP_MASK (MAP_CAP - 1)

static size_t map_hash(int64_t key) {
    int64_t h = (key ^ (key >> 16)) * 1140071481LL;
    if (h < 0) h = -h;
    return (size_t)(h & MAP_MASK);
}

static void map_put(int64_t *keys, size_t *vals, uint8_t *states, int64_t key, size_t val) {
    size_t idx = map_hash(key);
    size_t first_tomb = MAP_CAP;
    for (size_t step = 0; step < MAP_CAP; step++) {
        uint8_t st = states[idx];
        if (st == 0) {
            if (first_tomb < MAP_CAP) idx = first_tomb;
            keys[idx] = key;
            vals[idx] = val;
            states[idx] = 1;
            return;
        } else if (st == 2) {
            if (first_tomb == MAP_CAP) first_tomb = idx;
        } else if (keys[idx] == key) {
            vals[idx] = val;
            return;
        }
        idx = (idx + 1) & MAP_MASK;
    }
    if (first_tomb < MAP_CAP) {
        keys[first_tomb] = key;
        vals[first_tomb] = val;
        states[first_tomb] = 1;
    }
}

static size_t map_get(const int64_t *keys, const size_t *vals, const uint8_t *states, int64_t key) {
    size_t idx = map_hash(key);
    for (size_t step = 0; step < MAP_CAP; step++) {
        uint8_t st = states[idx];
        if (st == 0) return 0;
        if (st == 1 && keys[idx] == key) return vals[idx];
        idx = (idx + 1) & MAP_MASK;
    }
    return 0;
}

static void map_remove(const int64_t *keys, uint8_t *states, int64_t key) {
    size_t idx = map_hash(key);
    for (size_t step = 0; step < MAP_CAP; step++) {
        uint8_t st = states[idx];
        if (st == 0) return;
        if (st == 1 && keys[idx] == key) {
            states[idx] = 2;
            return;
        }
        idx = (idx + 1) & MAP_MASK;
    }
}

static void unlink_node(size_t *next, size_t *before, size_t at) {
    size_t a = before[at];
    size_t b = next[at];
    next[a] = b;
    before[b] = a;
}

static void move_first(size_t *next, size_t *before, size_t at) {
    size_t b = next[0];
    next[0] = at;
    before[at] = 0;
    next[at] = b;
    before[b] = at;
}

int main(void) {
    const size_t room = 10000;
    size_t next[10001] = {0};
    size_t before[10001] = {0};
    int64_t keys[10001] = {0};
    int64_t values[10001] = {0};
    int64_t m_keys[MAP_CAP] = {0};
    size_t m_vals[MAP_CAP] = {0};
    uint8_t m_states[MAP_CAP] = {0};
    size_t used = 0;
    int64_t hits = 0;
    int64_t sum = 0;
    int64_t state = 42;
    for (int64_t i = 0; i < 5000000LL; i++) {
        state = (state * 1103515245LL + 12345LL) & 2147483647LL;
        int64_t key = (state >> 8) % 15000;
        size_t found = map_get(m_keys, m_vals, m_states, key);
        if (found != 0) {
            hits += 1;
            sum += values[found];
            unlink_node(next, before, found);
            move_first(next, before, found);
        } else {
            size_t at = used + 1;
            if (used < room) {
                used += 1;
            } else {
                at = before[0];
                unlink_node(next, before, at);
                map_remove(m_keys, m_states, keys[at]);
            }
            keys[at] = key;
            values[at] = i & 1023;
            map_put(m_keys, m_vals, m_states, key, at);
            move_first(next, before, at);
        }
    }
    printf("%lld\n", (long long)(hits * 1000003LL + sum));
    return 0;
}
