#include "collections_common.h"

// ---------------------------------------------------------
// PaceMap Implementation
// ---------------------------------------------------------

typedef struct PaceMapEntry {
    uint64_t hash;
    void* key;
    void* val;
    uint8_t state;
    uint8_t opt_has_val;
} PaceMapEntry;

typedef struct PaceMap {
    PaceMapEntry* entries;
    size_t capacity;
    size_t count;
    size_t tombstones;
    int key_is_string;
    const PaceKeyOps* key_ops;
    void (*val_deinit)(void*);
} PaceMap;

long long pace_map_eq_any(PaceMap* a, PaceMap* b, int depth) {
    if (a == b) return 1;
    if (!a || !b) return 0;
    if (a->count != b->count) return 0;
    if (a->key_is_string != 1 || b->key_is_string != 1) {
        return a == b ? 1 : 0;
    }
    if (depth > 64) return 0;
    for (size_t i = 0; i < a->capacity; i++) {
        if (a->entries[i].state != MAP_STATE_OCCUPIED) continue;
        struct PaceString* key = (struct PaceString*)a->entries[i].key;
        int found = 0;
        PaceAny* vb = (PaceAny*)pace_map_get_str(b, key, &found);
        if (!found) return 0;
        PaceAny* va = (PaceAny*)a->entries[i].val;
        if (!pace_any_eq_depth(va, vb, depth + 1)) return 0;
    }
    return 1;
}

// kind: 1 = int/bool, 2 = float, 3 = string, 4 = bytes
long long pace_map_eq_kind(PaceMap* a, PaceMap* b, int kind) {
    if (a == b) return 1;
    if (!a || !b) return 0;
    if (a->count != b->count) return 0;
    if (a->key_is_string != 1 || b->key_is_string != 1) {
        return a == b ? 1 : 0;
    }
    for (size_t i = 0; i < a->capacity; i++) {
        if (a->entries[i].state != MAP_STATE_OCCUPIED) continue;
        struct PaceString* key = (struct PaceString*)a->entries[i].key;
        int found = 0;
        void* vb = pace_map_get_str(b, key, &found);
        if (!found) return 0;
        void* va = a->entries[i].val;
        if (kind == 1) {
            if (va != vb) return 0;
        } else if (kind == 2) {
            double da = 0.0, db = 0.0;
            uintptr_t ua = (uintptr_t)va, ub = (uintptr_t)vb;
            memcpy(&da, &ua, sizeof(double));
            memcpy(&db, &ub, sizeof(double));
            if (da != db) return 0;
        } else if (kind == 3) {
            if (!pace_string_equals((struct PaceString*)va, (struct PaceString*)vb)) return 0;
        } else if (kind == 4) {
            if (!pace_bytes_eq((PaceBytes*)va, (PaceBytes*)vb)) return 0;
        } else {
            return 0;
        }
    }
    return 1;
}

uint64_t pace_hash_int_pub(int64_t x) { return hash_int(x); }
uint64_t pace_hash_float_pub(double x) { return hash_float(x); }
uint64_t pace_hash_str_pub(struct PaceString* s) { return hash_str(s); }
uint64_t pace_hash_combine(uint64_t h, uint64_t k) { return pace_hash_combine_inline(h, k); }

static inline void* pace_map_float_to_ptr(double d) {
    uintptr_t u = 0;
    memcpy(&u, &d, sizeof(double));
    return (void*)u;
}

static inline double pace_map_ptr_to_float(void* p) {
    double d = 0.0;
    uintptr_t u = (uintptr_t)p;
    memcpy(&d, &u, sizeof(double));
    return d;
}

static void pace_map_deinit(void* obj) {
    if (!obj) return;
    PaceMap* map = (PaceMap*)obj;
    if (map->entries) {
        for (size_t i = 0; i < map->capacity; i++) {
            if (map->entries[i].state == MAP_STATE_OCCUPIED) {
                if (map->key_is_string == 1 && map->entries[i].key) {
                    pace_release(map->entries[i].key);
                } else if (map->key_is_string == 3 && map->key_ops && map->key_ops->deinit && map->entries[i].key) {
                    map->key_ops->deinit(map->entries[i].key);
                }
                if (map->val_deinit && map->entries[i].val) {
                    map->val_deinit(map->entries[i].val);
                }
            }
        }
        mi_free(map->entries);
        map->entries = NULL;
    }
}

static void pace_map_resize(PaceMap* map, size_t new_cap) {
    PaceMapEntry* old_entries = map->entries;
    size_t old_cap = map->capacity;

    PaceMapEntry* new_entries = (PaceMapEntry*)mi_calloc(new_cap, sizeof(PaceMapEntry));
    if (!new_entries) {
        pace_panic("Fatal error: out of memory in pace_map_resize");
    }

    map->entries = new_entries;
    map->capacity = new_cap;
    map->count = 0;
    map->tombstones = 0;

    uint64_t mask = (uint64_t)(new_cap - 1);
    for (size_t i = 0; i < old_cap; i++) {
        if (old_entries[i].state == MAP_STATE_OCCUPIED) {
            uint64_t h = old_entries[i].hash;
            size_t idx = (size_t)(h & mask);
            while (map->entries[idx].state == MAP_STATE_OCCUPIED) {
                idx = (idx + 1) & mask;
            }
            map->entries[idx] = old_entries[i];
            map->count++;
        }
    }

    mi_free(old_entries);
}

PaceMap* pace_map_new(size_t capacity, int key_is_string, void (*val_deinit)(void*)) {
    PaceMap* map = (PaceMap*)pace_alloc(sizeof(PaceMap), pace_map_deinit);
    if ((int64_t)capacity <= 0) {
        map->entries = NULL;
        map->capacity = 0;
        map->count = 0;
        map->tombstones = 0;
        map->key_is_string = key_is_string;
        map->val_deinit = val_deinit;
        return map;
    }
    size_t cap = pace_hash_cap_for_count(capacity);
    map->entries = (PaceMapEntry*)mi_calloc(cap, sizeof(PaceMapEntry));
    if (!map->entries) {
        pace_panic("Fatal error: out of memory in pace_map_new");
    }
    map->capacity = cap;
    map->count = 0;
    map->tombstones = 0;
    map->key_is_string = key_is_string;
    map->val_deinit = val_deinit;
    return map;
}

PaceMap* pace_map_new_custom(size_t capacity, const PaceKeyOps* ops, void (*val_deinit)(void*)) {
    PaceMap* map = pace_map_new(capacity, 3, val_deinit);
    map->key_ops = ops;
    return map;
}

void pace_map_set_custom_opt(PaceMap* map, const void* key, int has_val, void* val) {
    if (!map || !map->key_ops || !key) return;
    if ((map->count + map->tombstones + 1) * 10 >= map->capacity * 7) {
        size_t new_cap = (map->capacity == 0) ? 16 : ((map->count * 2 < map->capacity) ? map->capacity : map->capacity * 2);
        pace_map_resize(map, new_cap);
    }
    uint64_t h = map->key_ops->hash(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    size_t first_tomb = (size_t)-1;
    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target = (first_tomb != (size_t)-1) ? first_tomb : idx;
            if (first_tomb != (size_t)-1) map->tombstones--;
            void* stored_key = map->key_ops->clone ? map->key_ops->clone(key) : (void*)key;
            if (map->val_deinit && has_val && val) pace_retain(val);
            map->entries[target].hash = h;
            map->entries[target].key = stored_key;
            map->entries[target].val = has_val ? val : NULL;
            map->entries[target].state = MAP_STATE_OCCUPIED;
            map->entries[target].opt_has_val = has_val ? 1 : 0;
            map->count++;
            return;
        }
        if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tomb == (size_t)-1) first_tomb = idx;
        } else if (e->hash == h && map->key_ops->eq(e->key, key)) {
            void* old_val = e->val;
            if (map->val_deinit && has_val && val) pace_retain(val);
            e->val = has_val ? val : NULL;
            e->opt_has_val = has_val ? 1 : 0;
            if (map->val_deinit && old_val) map->val_deinit(old_val);
            return;
        }
        idx = (idx + 1) & mask;
    }
}

void pace_map_set_custom(PaceMap* map, const void* key, void* val) {
    pace_map_set_custom_opt(map, key, 1, val);
}

void* pace_map_get_custom_opt(PaceMap* map, const void* key, int* found, int* has_val) {
    if (!map || !map->key_ops || !key || map->capacity == 0) {
        if (found) *found = 0;
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = map->key_ops->hash(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (found) *found = 0;
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && map->key_ops->eq(e->key, key)) {
            if (found) *found = 1;
            if (has_val) *has_val = e->opt_has_val;
            if (map->val_deinit && e->opt_has_val && e->val) pace_retain(e->val);
            return e->opt_has_val ? e->val : NULL;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_get_custom(PaceMap* map, const void* key, int* found) {
    return pace_map_get_custom_opt(map, key, found, NULL);
}

int pace_map_has_custom(PaceMap* map, const void* key) {
    int found = 0;
    if (!map || !map->key_ops || !key || map->capacity == 0) return 0;
    uint64_t h = map->key_ops->hash(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return 0;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && map->key_ops->eq(e->key, key)) {
            found = 1;
            break;
        }
        idx = (idx + 1) & mask;
    }
    return found;
}

void* pace_map_remove_custom_opt(PaceMap* map, const void* key, int* has_val) {
    if (!map || !map->key_ops || !key || map->capacity == 0) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = map->key_ops->hash(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && map->key_ops->eq(e->key, key)) {
            void* old_key = e->key;
            void* old_val = e->opt_has_val ? e->val : NULL;
            if (has_val) *has_val = e->opt_has_val;
            e->state = MAP_STATE_TOMBSTONE;
            e->key = NULL;
            e->val = NULL;
            e->opt_has_val = 0;
            map->count--;
            map->tombstones++;
            if (map->key_ops->deinit && old_key) map->key_ops->deinit(old_key);
            return old_val;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_remove_custom(PaceMap* map, const void* key) {
    return pace_map_remove_custom_opt(map, key, NULL);
}

void pace_map_reserve(PaceMap* map, int64_t additional) {
    if (!map || additional <= 0) return;
    size_t add = (size_t)additional;
    if (add > SIZE_MAX - map->count) {
        pace_panic("Fatal error: capacity overflow in pace_map_reserve");
    }
    size_t needed_cap = pace_hash_cap_for_count(map->count + add);
    if (needed_cap > map->capacity) {
        pace_map_resize(map, needed_cap);
    }
}

void pace_map_set_int_opt(PaceMap* map, int64_t key, int has_val, void* val) {
    if (!map) return;
    if ((map->count + map->tombstones + 1) * 10 >= map->capacity * 7) {
        size_t new_cap = (map->capacity == 0) ? 16 : ((map->count * 2 < map->capacity) ? map->capacity : map->capacity * 2);
        pace_map_resize(map, new_cap);
    }

    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    int64_t first_tombstone = -1;

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target_idx = (first_tombstone != -1) ? (size_t)first_tombstone : idx;
            if (first_tombstone != -1) {
                map->tombstones--;
            }
            map->entries[target_idx].hash = h;
            map->entries[target_idx].key = (void*)(intptr_t)key;
            map->entries[target_idx].val = has_val ? val : NULL;
            map->entries[target_idx].state = MAP_STATE_OCCUPIED;
            map->entries[target_idx].opt_has_val = has_val ? 1 : 0;
            map->count++;
            return;
        } else if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tombstone == -1) {
                first_tombstone = (int64_t)idx;
            }
        } else if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            e->val = has_val ? val : NULL;
            e->opt_has_val = has_val ? 1 : 0;
            return;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_get_int_opt(PaceMap* map, int64_t key, int* found, int* has_val) {
    if (!map || map->count == 0) {
        if (found) *found = 0;
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (found) *found = 0;
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            if (found) *found = 1;
            if (has_val) *has_val = e->opt_has_val;
            return e->val;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_remove_int_opt(PaceMap* map, int64_t key, int* has_val) {
    if (!map || map->count == 0) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            e->state = MAP_STATE_TOMBSTONE;
            if (has_val) *has_val = e->opt_has_val;
            void* removed = e->val;
            e->val = NULL;
            e->opt_has_val = 0;
            map->count--;
            map->tombstones++;
            return removed;
        }
        idx = (idx + 1) & mask;
    }
}

void pace_map_set_int(PaceMap* map, int64_t key, void* val) {
    if (!map) return;
    if ((map->count + map->tombstones + 1) * 10 >= map->capacity * 7) {
        size_t new_cap = (map->capacity == 0) ? 16 : ((map->count * 2 < map->capacity) ? map->capacity : map->capacity * 2);
        pace_map_resize(map, new_cap);
    }

    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    int64_t first_tombstone = -1;

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target_idx = (first_tombstone != -1) ? (size_t)first_tombstone : idx;
            if (first_tombstone != -1) {
                map->tombstones--;
            }
            if (map->val_deinit && val) pace_retain(val);
            map->entries[target_idx].hash = h;
            map->entries[target_idx].key = (void*)(intptr_t)key;
            map->entries[target_idx].val = val;
            map->entries[target_idx].state = MAP_STATE_OCCUPIED;
            map->entries[target_idx].opt_has_val = 1;
            map->count++;
            return;
        } else if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tombstone == -1) {
                first_tombstone = (int64_t)idx;
            }
        } else if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            void* old = e->val;
            if (map->val_deinit && val) pace_retain(val);
            e->val = val;
            if (map->val_deinit && old) map->val_deinit(old);
            return;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_get_int(PaceMap* map, int64_t key, int* found) {
    if (!map || map->count == 0) {
        if (found) *found = 0;
        return NULL;
    }
    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (found) *found = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            if (found) *found = 1;
            return e->val;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_map_has_int(PaceMap* map, int64_t key) {
    int found = 0;
    pace_map_get_int(map, key, &found);
    return found;
}

void* pace_map_remove_int(PaceMap* map, int64_t key) {
    if (!map || map->count == 0) return NULL;
    uint64_t h = hash_int(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return NULL;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            e->state = MAP_STATE_TOMBSTONE;
            void* removed = e->val;
            e->val = NULL;
            map->count--;
            map->tombstones++;
            return removed;
        }
        idx = (idx + 1) & mask;
    }
}

void pace_map_set_float_opt(PaceMap* map, double key, int has_val, void* val) {
    if (!map) return;
    if ((map->count + map->tombstones + 1) * 10 >= map->capacity * 7) {
        size_t new_cap = (map->capacity == 0) ? 16 : ((map->count * 2 < map->capacity) ? map->capacity : map->capacity * 2);
        pace_map_resize(map, new_cap);
    }

    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    int64_t first_tombstone = -1;

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target_idx = (first_tombstone != -1) ? (size_t)first_tombstone : idx;
            if (first_tombstone != -1) {
                map->tombstones--;
            }
            map->entries[target_idx].hash = h;
            map->entries[target_idx].key = pace_map_float_to_ptr(key);
            map->entries[target_idx].val = has_val ? val : NULL;
            map->entries[target_idx].state = MAP_STATE_OCCUPIED;
            map->entries[target_idx].opt_has_val = has_val ? 1 : 0;
            map->count++;
            return;
        } else if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tombstone == -1) {
                first_tombstone = (int64_t)idx;
            }
        } else if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_map_ptr_to_float(e->key) == key) {
            e->val = has_val ? val : NULL;
            e->opt_has_val = has_val ? 1 : 0;
            return;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_get_float_opt(PaceMap* map, double key, int* found, int* has_val) {
    if (!map || map->count == 0) {
        if (found) *found = 0;
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (found) *found = 0;
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_map_ptr_to_float(e->key) == key) {
            if (found) *found = 1;
            if (has_val) *has_val = e->opt_has_val;
            return e->val;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_remove_float_opt(PaceMap* map, double key, int* has_val) {
    if (!map || map->count == 0) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_map_ptr_to_float(e->key) == key) {
            e->state = MAP_STATE_TOMBSTONE;
            if (has_val) *has_val = e->opt_has_val;
            void* removed = e->val;
            e->val = NULL;
            e->opt_has_val = 0;
            map->count--;
            map->tombstones++;
            return removed;
        }
        idx = (idx + 1) & mask;
    }
}

void pace_map_set_float(PaceMap* map, double key, void* val) {
    if (!map) return;
    if ((map->count + map->tombstones + 1) * 10 >= map->capacity * 7) {
        size_t new_cap = (map->capacity == 0) ? 16 : ((map->count * 2 < map->capacity) ? map->capacity : map->capacity * 2);
        pace_map_resize(map, new_cap);
    }

    if (key == 0.0) key = 0.0;
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    int64_t first_tombstone = -1;

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target_idx = (first_tombstone != -1) ? (size_t)first_tombstone : idx;
            if (first_tombstone != -1) {
                map->tombstones--;
            }
            if (map->val_deinit && val) pace_retain(val);
            map->entries[target_idx].hash = h;
            map->entries[target_idx].key = pace_map_float_to_ptr(key);
            map->entries[target_idx].val = val;
            map->entries[target_idx].state = MAP_STATE_OCCUPIED;
            map->entries[target_idx].opt_has_val = 1;
            map->count++;
            return;
        } else if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tombstone == -1) {
                first_tombstone = (int64_t)idx;
            }
        } else if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_float_key_eq(pace_map_ptr_to_float(e->key), key)) {
            void* old = e->val;
            if (map->val_deinit && val) pace_retain(val);
            e->val = val;
            if (map->val_deinit && old) map->val_deinit(old);
            return;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_get_float(PaceMap* map, double key, int* found) {
    if (!map || map->count == 0) {
        if (found) *found = 0;
        return NULL;
    }
    if (key == 0.0) key = 0.0;
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (found) *found = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_float_key_eq(pace_map_ptr_to_float(e->key), key)) {
            if (found) *found = 1;
            return e->val;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_map_has_float(PaceMap* map, double key) {
    int found = 0;
    pace_map_get_float(map, key, &found);
    return found;
}

void* pace_map_remove_float(PaceMap* map, double key) {
    if (!map || map->count == 0) return NULL;
    if (key == 0.0) key = 0.0;
    uint64_t h = hash_float(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return NULL;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_float_key_eq(pace_map_ptr_to_float(e->key), key)) {
            e->state = MAP_STATE_TOMBSTONE;
            e->key = NULL;
            void* removed = e->val;
            e->val = NULL;
            map->count--;
            map->tombstones++;
            return removed;
        }
        idx = (idx + 1) & mask;
    }
}

void pace_map_set_str_opt(PaceMap* map, struct PaceString* key, int has_val, void* val) {
    if (!map || !key) return;
    if ((map->count + map->tombstones + 1) * 10 >= map->capacity * 7) {
        size_t new_cap = (map->capacity == 0) ? 16 : ((map->count * 2 < map->capacity) ? map->capacity : map->capacity * 2);
        pace_map_resize(map, new_cap);
    }

    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    int64_t first_tombstone = -1;

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target_idx = (first_tombstone != -1) ? (size_t)first_tombstone : idx;
            if (first_tombstone != -1) {
                map->tombstones--;
            }
            pace_retain(key);
            map->entries[target_idx].hash = h;
            map->entries[target_idx].key = key;
            map->entries[target_idx].val = has_val ? val : NULL;
            map->entries[target_idx].state = MAP_STATE_OCCUPIED;
            map->entries[target_idx].opt_has_val = has_val ? 1 : 0;
            map->count++;
            return;
        } else if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tombstone == -1) {
                first_tombstone = (int64_t)idx;
            }
        } else if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_string_equals((struct PaceString*)e->key, key)) {
            e->val = has_val ? val : NULL;
            e->opt_has_val = has_val ? 1 : 0;
            return;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_get_str_opt(PaceMap* map, struct PaceString* key, int* found, int* has_val) {
    if (!map || !key || map->count == 0) {
        if (found) *found = 0;
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (found) *found = 0;
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_string_equals((struct PaceString*)e->key, key)) {
            if (found) *found = 1;
            if (has_val) *has_val = e->opt_has_val;
            return e->val;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_remove_str_opt(PaceMap* map, struct PaceString* key, int* has_val) {
    if (!map || !key || map->count == 0) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (has_val) *has_val = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && pace_string_equals((struct PaceString*)e->key, key)) {
            e->state = MAP_STATE_TOMBSTONE;
            if (has_val) *has_val = e->opt_has_val;
            void* old_key = e->key;
            void* removed = e->val;
            e->key = NULL;
            e->val = NULL;
            e->opt_has_val = 0;
            map->count--;
            map->tombstones++;
            if (old_key) pace_release(old_key);
            return removed;
        }
        idx = (idx + 1) & mask;
    }
}

void pace_map_set_str(PaceMap* map, struct PaceString* key, void* val) {
    if (!map || !key) return;
    if ((map->count + map->tombstones + 1) * 10 >= map->capacity * 7) {
        size_t new_cap = (map->capacity == 0) ? 16 : ((map->count * 2 < map->capacity) ? map->capacity : map->capacity * 2);
        pace_map_resize(map, new_cap);
    }

    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    int64_t first_tombstone = -1;

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            size_t target_idx = (first_tombstone != -1) ? (size_t)first_tombstone : idx;
            if (first_tombstone != -1) {
                map->tombstones--;
            }
            pace_retain(key);
            if (map->val_deinit && val) pace_retain(val);
            map->entries[target_idx].hash = h;
            map->entries[target_idx].key = key;
            map->entries[target_idx].val = val;
            map->entries[target_idx].state = MAP_STATE_OCCUPIED;
            map->entries[target_idx].opt_has_val = 1;
            map->count++;
            return;
        } else if (e->state == MAP_STATE_TOMBSTONE) {
            if (first_tombstone == -1) {
                first_tombstone = (int64_t)idx;
            }
        } else if (e->state == MAP_STATE_OCCUPIED && e->hash == h && key_str_eq((struct PaceString*)e->key, key)) {
            void* old = e->val;
            if (map->val_deinit && val) pace_retain(val);
            e->val = val;
            if (map->val_deinit && old) map->val_deinit(old);
            return;
        }
        idx = (idx + 1) & mask;
    }
}

void* pace_map_get_str(PaceMap* map, struct PaceString* key, int* found) {
    if (!map || !key || map->count == 0) {
        if (found) *found = 0;
        return NULL;
    }
    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) {
            if (found) *found = 0;
            return NULL;
        }
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && key_str_eq((struct PaceString*)e->key, key)) {
            if (found) *found = 1;
            return e->val;
        }
        idx = (idx + 1) & mask;
    }
}

int pace_map_has_str(PaceMap* map, struct PaceString* key) {
    int found = 0;
    pace_map_get_str(map, key, &found);
    return found;
}

void* pace_map_remove_str(PaceMap* map, struct PaceString* key) {
    if (!map || !key || map->count == 0) return NULL;
    uint64_t h = hash_str(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);

    while (1) {
        PaceMapEntry* e = &map->entries[idx];
        if (e->state == MAP_STATE_EMPTY) return NULL;
        if (e->state == MAP_STATE_OCCUPIED && e->hash == h && key_str_eq((struct PaceString*)e->key, key)) {
            e->state = MAP_STATE_TOMBSTONE;
            pace_release(e->key);
            e->key = NULL;
            void* removed = e->val;
            e->val = NULL;
            map->count--;
            map->tombstones++;
            return removed;
        }
        idx = (idx + 1) & mask;
    }
}

int64_t pace_map_len(PaceMap* map) {
    if (!map) return 0;
    return (int64_t)map->count;
}

void pace_map_clear(PaceMap* map) {
    if (!map) return;
    for (size_t i = 0; i < map->capacity; i++) {
        if (map->entries[i].state == MAP_STATE_OCCUPIED) {
            if (map->key_is_string == 1 && map->entries[i].key) {
                pace_release(map->entries[i].key);
            }
            if (map->val_deinit && map->entries[i].val) {
                map->val_deinit(map->entries[i].val);
            }
        }
        map->entries[i].state = MAP_STATE_EMPTY;
    }
    map->count = 0;
    map->tombstones = 0;
}


PaceList* pace_map_keys(PaceMap* map) {
    if (!map) return pace_list_new(4, NULL);
    void (*deinit)(void*) = (map->key_is_string == 1) ? pace_release : NULL;
    PaceList* out = pace_list_new(map->count < 4 ? 4 : map->count, deinit);
    for (size_t i = 0; i < map->capacity; i++) {
        if (map->entries[i].state == MAP_STATE_OCCUPIED) {
            pace_list_push(out, map->entries[i].key);
        }
    }
    return out;
}

PaceList* pace_map_values(PaceMap* map) {
    if (!map) return pace_list_new(4, NULL);
    PaceList* out = pace_list_new(map->count < 4 ? 4 : map->count, map->val_deinit);
    for (size_t i = 0; i < map->capacity; i++) {
        if (map->entries[i].state == MAP_STATE_OCCUPIED) {
            pace_list_push(out, map->entries[i].val);
        }
    }
    return out;
}

int64_t pace_map_capacity(PaceMap* map) {
    return map ? (int64_t)map->capacity : 0;
}

int pace_map_bucket_occupied(PaceMap* map, int64_t idx) {
    if (!map || idx < 0 || (size_t)idx >= map->capacity) return 0;
    return map->entries[(size_t)idx].state == MAP_STATE_OCCUPIED;
}

void* pace_map_bucket_key(PaceMap* map, int64_t idx) {
    if (!map || idx < 0 || (size_t)idx >= map->capacity) return NULL;
    return map->entries[(size_t)idx].key;
}

void* pace_map_bucket_val(PaceMap* map, int64_t idx) {
    if (!map || idx < 0 || (size_t)idx >= map->capacity) return NULL;
    return map->entries[(size_t)idx].val;
}

void* pace_map_bucket_val_opt(PaceMap* map, int64_t idx, int* has_val) {
    if (!map || idx < 0 || (size_t)idx >= map->capacity) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    if (has_val) *has_val = map->entries[(size_t)idx].opt_has_val;
    return map->entries[(size_t)idx].val;
}

static void pace_map_insert_raw(PaceMap* dst, void* key, void* val) {
    if (dst->key_is_string == 1) {
        pace_map_set_str(dst, (struct PaceString*)key, val);
    } else if (dst->key_is_string == 2) {
        pace_map_set_float(dst, pace_map_ptr_to_float(key), val);
    } else {
        pace_map_set_int(dst, (int64_t)(intptr_t)key, val);
    }
}

PaceMap* pace_map_clone(PaceMap* map) {
    if (!map || map->count == 0) {
        return pace_map_new(0, map ? map->key_is_string : 0, map ? map->val_deinit : NULL);
    }
    PaceMap* out = pace_map_new(map->count, map->key_is_string, map->val_deinit);
    if (out->capacity == map->capacity) {
        memcpy(out->entries, map->entries, map->capacity * sizeof(PaceMapEntry));
        out->count = map->count;
        out->tombstones = map->tombstones;
        if (map->key_is_string == 1 || map->val_deinit) {
            for (size_t i = 0; i < out->capacity; i++) {
                if (out->entries[i].state == MAP_STATE_OCCUPIED) {
                    if (map->key_is_string == 1 && out->entries[i].key) {
                        pace_retain_fast(out->entries[i].key);
                    }
                    if (map->val_deinit && out->entries[i].val) {
                        pace_retain_fast(out->entries[i].val);
                    }
                }
            }
        }
        return out;
    }
    uint64_t mask = (uint64_t)(out->capacity - 1);
    for (size_t i = 0; i < map->capacity; i++) {
        if (map->entries[i].state == MAP_STATE_OCCUPIED) {
            PaceMapEntry entry = map->entries[i];
            if (map->key_is_string == 1 && entry.key) pace_retain_fast(entry.key);
            if (map->val_deinit && entry.val) pace_retain_fast(entry.val);
            size_t idx = (size_t)(entry.hash & mask);
            while (out->entries[idx].state == MAP_STATE_OCCUPIED) {
                idx = (idx + 1) & mask;
            }
            out->entries[idx] = entry;
            out->count++;
        }
    }
    return out;
}

PaceMap* pace_map_merge(PaceMap* a, PaceMap* b) {
    size_t count_a = a ? a->count : 0;
    size_t count_b = b ? b->count : 0;
    int key_is_str = a ? a->key_is_string : (b ? b->key_is_string : 0);
    void (*val_deinit)(void*) = a ? a->val_deinit : (b ? b->val_deinit : NULL);
    PaceMap* out = pace_map_new(count_a + count_b, key_is_str, val_deinit);
    if (a) {
        for (size_t i = 0; i < a->capacity; i++) {
            if (a->entries[i].state == MAP_STATE_OCCUPIED) {
                pace_map_insert_raw(out, a->entries[i].key, a->entries[i].val);
            }
        }
    }
    if (b) {
        for (size_t i = 0; i < b->capacity; i++) {
            if (b->entries[i].state == MAP_STATE_OCCUPIED) {
                pace_map_insert_raw(out, b->entries[i].key, b->entries[i].val);
            }
        }
    }
    return out;
}

