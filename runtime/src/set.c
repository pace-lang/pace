#include "collections_common.h"

// ---------------------------------------------------------
// PaceSet Implementation (Open-Addressing Hash Set)
// ---------------------------------------------------------

typedef struct PaceSetEntry {
    uint64_t hash;
    void* key;
    uint8_t state;
} PaceSetEntry;

typedef struct PaceSet {
    PaceSetEntry* entries;
    size_t capacity;
    size_t count;
    size_t tombstones;
    int key_is_string;
    const PaceKeyOps* key_ops;
} PaceSet;

static inline void* pace_set_float_to_ptr(double d) {
    uintptr_t u = 0;
    memcpy(&u, &d, sizeof(double));
    return (void*)u;
}

static inline double pace_set_ptr_to_float(void* p) {
    double d = 0.0;
    uintptr_t u = (uintptr_t)p;
    memcpy(&d, &u, sizeof(double));
    return d;
}

static void pace_set_deinit(void* obj) {
    if (!obj) return;
    PaceSet* set = (PaceSet*)obj;
    if (set->entries) {
        if (set->key_is_string == 1) {
            for (size_t i = 0; i < set->capacity; i++) {
                if (set->entries[i].state == MAP_STATE_OCCUPIED && set->entries[i].key) {
                    pace_release(set->entries[i].key);
                }
            }
        } else if (set->key_is_string == 3 && set->key_ops && set->key_ops->deinit) {
            for (size_t i = 0; i < set->capacity; i++) {
                if (set->entries[i].state == MAP_STATE_OCCUPIED && set->entries[i].key) {
                    set->key_ops->deinit(set->entries[i].key);
                }
            }
        }
        mi_free(set->entries);
        set->entries = NULL;
    }
}

static void pace_set_resize(PaceSet* set, size_t new_cap) {
    if (new_cap < 16) new_cap = 16;
    PaceSetEntry* new_entries = (PaceSetEntry*)mi_calloc(new_cap, sizeof(PaceSetEntry));
    if (!new_entries) pace_panic("Fatal error: out of memory in pace_set_resize");
    uint64_t mask = (uint64_t)(new_cap - 1);
    for (size_t i = 0; i < set->capacity; i++) {
        if (set->entries[i].state == MAP_STATE_OCCUPIED) {
            size_t idx = (size_t)(set->entries[i].hash & mask);
            while (new_entries[idx].state == MAP_STATE_OCCUPIED) {
                idx = (idx + 1) & mask;
            }
            new_entries[idx] = set->entries[i];
        }
    }
    mi_free(set->entries);
    set->entries = new_entries;
    set->capacity = new_cap;
    set->tombstones = 0;
}

PaceSet* pace_set_new(size_t capacity, int key_is_string) {
    PaceSet* set = (PaceSet*)pace_alloc(sizeof(PaceSet), pace_set_deinit);
    if ((int64_t)capacity <= 0) {
        set->entries = NULL;
        set->capacity = 0;
        set->count = 0;
        set->tombstones = 0;
        set->key_is_string = key_is_string;
        return set;
    }
    size_t cap = pace_hash_cap_for_count(capacity);
    set->entries = (PaceSetEntry*)mi_calloc(cap, sizeof(PaceSetEntry));
    if (!set->entries) pace_panic("Fatal error: out of memory in pace_set_new");
    set->capacity = cap;
    set->count = 0;
    set->tombstones = 0;
    set->key_is_string = key_is_string;
    return set;
}

PaceSet* pace_set_new_custom(size_t capacity, const PaceKeyOps* ops) {
    PaceSet* set = pace_set_new(capacity, 3);
    set->key_ops = ops;
    return set;
}

int pace_set_add_custom(PaceSet* set, const void* key) {
    if (!set || !set->key_ops || !key) return 0;
    if ((set->count + set->tombstones + 1) * 10 >= set->capacity * 7) {
        size_t new_cap = (set->capacity == 0) ? 16 : ((set->count * 2 < set->capacity) ? set->capacity : set->capacity * 2);
        pace_set_resize(set, new_cap);
    }
    uint64_t h = set->key_ops->hash(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    size_t first_tomb = (size_t)-1;
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target = (first_tomb != (size_t)-1) ? first_tomb : idx;
            if (first_tomb != (size_t)-1) set->tombstones--;
            void* stored_key = set->key_ops->clone ? set->key_ops->clone(key) : (void*)key;
            set->entries[target].hash = h;
            set->entries[target].key = stored_key;
            set->entries[target].state = MAP_STATE_OCCUPIED;
            set->count++;
            return 1;
        }
        if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tomb == (size_t)-1) first_tomb = idx;
        } else if (e->hash == h && set->key_ops->eq(e->key, key)) {
            return 0;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_set_has_custom(PaceSet* set, const void* key) {
    if (!set || !set->key_ops || !key || set->capacity == 0) return 0;
    uint64_t h = set->key_ops->hash(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && set->key_ops->eq(e->key, key)) return 1;
        idx = (idx + 1) & mask;
    }
}

int pace_set_remove_custom(PaceSet* set, const void* key) {
    if (!set || !set->key_ops || !key || set->capacity == 0) return 0;
    uint64_t h = set->key_ops->hash(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && set->key_ops->eq(e->key, key)) {
            void* old_key = e->key;
            e->state = MAP_STATE_TOMBSTONE;
            e->key = NULL;
            set->count--;
            set->tombstones++;
            if (set->key_ops->deinit && old_key) set->key_ops->deinit(old_key);
            return 1;
        }
        idx = (idx + 1) & mask;
    }
}

void pace_set_reserve(PaceSet* set, int64_t additional) {
    if (!set || additional <= 0) return;
    size_t add = (size_t)additional;
    if (add > SIZE_MAX - set->count) {
        pace_panic("Fatal error: capacity overflow in pace_set_reserve");
    }
    size_t needed_cap = pace_hash_cap_for_count(set->count + add);
    if (needed_cap > set->capacity) {
        pace_set_resize(set, needed_cap);
    }
}

int pace_set_add_int(PaceSet* set, int64_t key) {
    if (!set) return 0;
    if ((set->count + set->tombstones + 1) * 10 >= set->capacity * 7) {
        size_t new_cap = (set->capacity == 0) ? 16 : ((set->count * 2 < set->capacity) ? set->capacity : set->capacity * 2);
        pace_set_resize(set, new_cap);
    }
    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    size_t first_tomb = (size_t)-1;
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target = (first_tomb != (size_t)-1) ? first_tomb : idx;
            if (first_tomb != (size_t)-1) set->tombstones--;
            set->entries[target].hash = h;
            set->entries[target].key = (void*)(intptr_t)key;
            set->entries[target].state = MAP_STATE_OCCUPIED;
            set->count++;
            return 1;
        }
        if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tomb == (size_t)-1) first_tomb = idx;
        } else if (e->hash == h && (int64_t)(intptr_t)e->key == key) {
            return 0;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_set_has_int(PaceSet* set, int64_t key) {
    if (!set || set->count == 0) return 0;
    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) return 1;
        idx = (idx + 1) & mask;
    }
}

int pace_set_remove_int(PaceSet* set, int64_t key) {
    if (!set || set->count == 0) return 0;
    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            e->state = MAP_STATE_TOMBSTONE;
            e->key = NULL;
            set->count--;
            set->tombstones++;
            return 1;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_set_add_str(PaceSet* set, struct PaceString* key) {
    if (!set || !key) return 0;
    if ((set->count + set->tombstones + 1) * 10 >= set->capacity * 7) {
        size_t new_cap = (set->capacity == 0) ? 16 : ((set->count * 2 < set->capacity) ? set->capacity : set->capacity * 2);
        pace_set_resize(set, new_cap);
    }
    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    size_t first_tomb = (size_t)-1;
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target = (first_tomb != (size_t)-1) ? first_tomb : idx;
            if (first_tomb != (size_t)-1) set->tombstones--;
            pace_retain(key);
            set->entries[target].hash = h;
            set->entries[target].key = key;
            set->entries[target].state = MAP_STATE_OCCUPIED;
            set->count++;
            return 1;
        }
        if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tomb == (size_t)-1) first_tomb = idx;
        } else if (e->hash == h && key_str_eq((struct PaceString*)e->key, key)) {
            return 0;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_set_has_str(PaceSet* set, struct PaceString* key) {
    if (!set || !key || set->count == 0) return 0;
    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && key_str_eq((struct PaceString*)e->key, key)) return 1;
        idx = (idx + 1) & mask;
    }
}

int pace_set_remove_str(PaceSet* set, struct PaceString* key) {
    if (!set || !key || set->count == 0) return 0;
    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && key_str_eq((struct PaceString*)e->key, key)) {
            e->state = MAP_STATE_TOMBSTONE;
            pace_release(e->key);
            e->key = NULL;
            set->count--;
            set->tombstones++;
            return 1;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_set_add_float(PaceSet* set, double key) {
    if (!set) return 0;
    if ((set->count + set->tombstones + 1) * 10 >= set->capacity * 7) {
        size_t new_cap = (set->count * 2 < set->capacity) ? set->capacity : set->capacity * 2;
        pace_set_resize(set, new_cap);
    }
    if (key == 0.0) key = 0.0;
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    size_t first_tomb = (size_t)-1;
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target = (first_tomb != (size_t)-1) ? first_tomb : idx;
            if (first_tomb != (size_t)-1) set->tombstones--;
            set->entries[target].hash = h;
            set->entries[target].key = pace_set_float_to_ptr(key);
            set->entries[target].state = MAP_STATE_OCCUPIED;
            set->count++;
            return 1;
        }
        if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tomb == (size_t)-1) first_tomb = idx;
        } else if (e->hash == h && pace_float_key_eq(pace_set_ptr_to_float(e->key), key)) {
            return 0;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_set_has_float(PaceSet* set, double key) {
    if (!set || set->count == 0) return 0;
    if (key == 0.0) key = 0.0;
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_float_key_eq(pace_set_ptr_to_float(e->key), key)) return 1;
        idx = (idx + 1) & mask;
    }
}

int pace_set_remove_float(PaceSet* set, double key) {
    if (!set || set->count == 0) return 0;
    if (key == 0.0) key = 0.0;
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(set->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceSetEntry* e = &set->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_float_key_eq(pace_set_ptr_to_float(e->key), key)) {
            e->state = MAP_STATE_TOMBSTONE;
            e->key = NULL;
            set->count--;
            set->tombstones++;
            return 1;
        }
        idx = (idx + 1) & mask;
    }
}

int64_t pace_set_len(PaceSet* set) {
    if (!set) return 0;
    return (int64_t)set->count;
}

void pace_set_clear(PaceSet* set) {
    if (!set) return;
    if (set->key_is_string == 1) {
        for (size_t i = 0; i < set->capacity; i++) {
            if (set->entries[i].state == MAP_STATE_OCCUPIED && set->entries[i].key) {
                pace_release(set->entries[i].key);
            }
        }
    }
    memset(set->entries, 0, set->capacity * sizeof(PaceSetEntry));
    set->count = 0;
    set->tombstones = 0;
}

PaceList* pace_set_to_list(PaceSet* set) {
    if (!set) return pace_list_new(4, NULL);
    void (*deinit)(void*) = (set->key_is_string == 1) ? pace_release : NULL;
    PaceList* out = pace_list_new(set->count < 4 ? 4 : set->count, deinit);
    for (size_t i = 0; i < set->capacity; i++) {
        if (set->entries[i].state == MAP_STATE_OCCUPIED) {
            pace_list_push(out, set->entries[i].key);
        }
    }
    return out;
}

int64_t pace_set_capacity(PaceSet* set) {
    return set ? (int64_t)set->capacity : 0;
}

int pace_set_bucket_occupied(PaceSet* set, int64_t idx) {
    if (!set || idx < 0 || (size_t)idx >= set->capacity) return 0;
    return set->entries[(size_t)idx].state == MAP_STATE_OCCUPIED;
}

void* pace_set_bucket_key(PaceSet* set, int64_t idx) {
    if (!set || idx < 0 || (size_t)idx >= set->capacity) return NULL;
    return set->entries[(size_t)idx].key;
}

PaceSet* pace_set_union(PaceSet* a, PaceSet* b) {
    int is_str = a ? a->key_is_string : (b ? b->key_is_string : 0);
    size_t total = (a ? a->count : 0) + (b ? b->count : 0);
    PaceSet* out = pace_set_new(total, is_str);
    if (a) {
        for (size_t i = 0; i < a->capacity; i++) {
            if (a->entries[i].state == MAP_STATE_OCCUPIED) {
                if (is_str == 1) pace_set_add_str(out, (struct PaceString*)a->entries[i].key);
                else if (is_str == 2) pace_set_add_float(out, pace_set_ptr_to_float(a->entries[i].key));
                else pace_set_add_int(out, (int64_t)(intptr_t)a->entries[i].key);
            }
        }
    }
    if (b) {
        for (size_t i = 0; i < b->capacity; i++) {
            if (b->entries[i].state == MAP_STATE_OCCUPIED) {
                if (is_str == 1) pace_set_add_str(out, (struct PaceString*)b->entries[i].key);
                else if (is_str == 2) pace_set_add_float(out, pace_set_ptr_to_float(b->entries[i].key));
                else pace_set_add_int(out, (int64_t)(intptr_t)b->entries[i].key);
            }
        }
    }
    return out;
}

PaceSet* pace_set_intersection(PaceSet* a, PaceSet* b) {
    int is_str = a ? a->key_is_string : 0;
    PaceSet* out = pace_set_new(16, is_str);
    if (!a || !b) return out;
    for (size_t i = 0; i < a->capacity; i++) {
        if (a->entries[i].state == MAP_STATE_OCCUPIED) {
            if (is_str == 1) {
                struct PaceString* k = (struct PaceString*)a->entries[i].key;
                if (pace_set_has_str(b, k)) pace_set_add_str(out, k);
            } else if (is_str == 2) {
                double k = pace_set_ptr_to_float(a->entries[i].key);
                if (pace_set_has_float(b, k)) pace_set_add_float(out, k);
            } else {
                int64_t k = (int64_t)(intptr_t)a->entries[i].key;
                if (pace_set_has_int(b, k)) pace_set_add_int(out, k);
            }
        }
    }
    return out;
}

PaceSet* pace_set_difference(PaceSet* a, PaceSet* b) {
    int is_str = a ? a->key_is_string : 0;
    PaceSet* out = pace_set_new(16, is_str);
    if (!a) return out;
    for (size_t i = 0; i < a->capacity; i++) {
        if (a->entries[i].state == MAP_STATE_OCCUPIED) {
            if (is_str == 1) {
                struct PaceString* k = (struct PaceString*)a->entries[i].key;
                if (!b || !pace_set_has_str(b, k)) pace_set_add_str(out, k);
            } else if (is_str == 2) {
                double k = pace_set_ptr_to_float(a->entries[i].key);
                if (!b || !pace_set_has_float(b, k)) pace_set_add_float(out, k);
            } else {
                int64_t k = (int64_t)(intptr_t)a->entries[i].key;
                if (!b || !pace_set_has_int(b, k)) pace_set_add_int(out, k);
            }
        }
    }
    return out;
}

static int pace_set_has_raw_key(PaceSet* set, void* key, int key_is_string) {
    if (!set) return 0;
    if (key_is_string == 1) {
        return pace_set_has_str(set, (struct PaceString*)key);
    } else if (key_is_string == 2) {
        return pace_set_has_float(set, pace_set_ptr_to_float(key));
    } else {
        return pace_set_has_int(set, (int64_t)(intptr_t)key);
    }
}

int pace_set_is_subset(PaceSet* a, PaceSet* b) {
    if (!a || a->count == 0) return 1;
    if (!b || a->count > b->count) return 0;
    for (size_t i = 0; i < a->capacity; i++) {
        if (a->entries[i].state == MAP_STATE_OCCUPIED) {
            if (!pace_set_has_raw_key(b, a->entries[i].key, a->key_is_string)) {
                return 0;
            }
        }
    }
    return 1;
}

int pace_set_is_superset(PaceSet* a, PaceSet* b) {
    return pace_set_is_subset(b, a);
}

int pace_set_is_disjoint(PaceSet* a, PaceSet* b) {
    if (!a || !b || a->count == 0 || b->count == 0) return 1;
    for (size_t i = 0; i < a->capacity; i++) {
        if (a->entries[i].state == MAP_STATE_OCCUPIED) {
            if (pace_set_has_raw_key(b, a->entries[i].key, a->key_is_string)) {
                return 0;
            }
        }
    }
    return 1;
}

static void pace_set_add_raw_key(PaceSet* dst, void* key, int key_is_string) {
    if (!dst) return;
    if (key_is_string == 1) {
        pace_set_add_str(dst, (struct PaceString*)key);
    } else if (key_is_string == 2) {
        pace_set_add_float(dst, pace_set_ptr_to_float(key));
    } else {
        pace_set_add_int(dst, (int64_t)(intptr_t)key);
    }
}

PaceSet* pace_set_clone(PaceSet* set) {
    if (!set) return pace_set_new(4, 0);
    PaceSet* out = pace_set_new(set->count < 4 ? 4 : set->count * 2, set->key_is_string);
    for (size_t i = 0; i < set->capacity; i++) {
        if (set->entries[i].state == MAP_STATE_OCCUPIED) {
            pace_set_add_raw_key(out, set->entries[i].key, set->key_is_string);
        }
    }
    return out;
}

PaceSet* pace_set_symmetric_difference(PaceSet* a, PaceSet* b) {
    int kind = a ? a->key_is_string : (b ? b->key_is_string : 0);
    PaceSet* out = pace_set_new(4, kind);
    if (a) {
        for (size_t i = 0; i < a->capacity; i++) {
            if (a->entries[i].state == MAP_STATE_OCCUPIED &&
                (!b || !pace_set_has_raw_key(b, a->entries[i].key, kind))) {
                pace_set_add_raw_key(out, a->entries[i].key, kind);
            }
        }
    }
    if (b) {
        for (size_t i = 0; i < b->capacity; i++) {
            if (b->entries[i].state == MAP_STATE_OCCUPIED &&
                (!a || !pace_set_has_raw_key(a, b->entries[i].key, kind))) {
                pace_set_add_raw_key(out, b->entries[i].key, kind);
            }
        }
    }
    return out;
}

void pace_set_add_all_set(PaceSet* dst, PaceSet* src) {
    if (!dst || !src) return;
    for (size_t i = 0; i < src->capacity; i++) {
        if (src->entries[i].state == MAP_STATE_OCCUPIED) {
            pace_set_add_raw_key(dst, src->entries[i].key, dst->key_is_string);
        }
    }
}

void pace_set_add_all_list(PaceSet* dst, PaceList* src, int elem_kind) {
    if (!dst || !src) return;
    int64_t n = pace_list_len(src);
    for (int64_t i = 0; i < n; i++) {
        pace_set_add_raw_key(dst, pace_list_get(src, i), elem_kind);
    }
}
