#ifndef PACE_RUNTIME_H
#define PACE_RUNTIME_H

#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifndef _WIN32
#include <pthread.h>
#else
typedef void* pthread_mutex_t;
#define PTHREAD_MUTEX_INITIALIZER NULL
#endif

#ifdef __cplusplus
extern "C" {
#endif

// Pace Runtime FFI

struct PaceString;
const char* pace_strerror_buf(int err, char* buf, size_t buf_len);
struct PaceString* pace_strerror_string(int err);
#if defined(__GNUC__) || defined(__clang__)
#define PACE_NORETURN __attribute__((noreturn))
#elif defined(_MSC_VER)
#define PACE_NORETURN __declspec(noreturn)
#else
#define PACE_NORETURN
#endif
PACE_NORETURN void pace_panic(const char* msg);
PACE_NORETURN void pace_panic_str(struct PaceString* msg);
void* pace_alloc(size_t size, void (*deinit)(void*));
void* pace_raw_malloc(size_t count, size_t size);
void* pace_raw_calloc(size_t count, size_t size);
void pace_raw_free(void* ptr);
int64_t pace_arena_new(int64_t initial_cap);
void* pace_arena_alloc(int64_t handle, int64_t size, int64_t align);
void pace_arena_reset(int64_t handle);
void pace_arena_free(int64_t handle);
int64_t pace_arena_used(int64_t handle);
int64_t pace_arena_capacity(int64_t handle);
void pace_retain(void* obj);
void pace_release(void* obj);
void pace_release_slow(void* obj);
void pace_weak_retain(void* obj);
void* pace_weak_downgrade(void* obj);
void pace_weak_release(void* obj);
void* pace_weak_upgrade(void* obj);
#ifdef PACE_SYSTEM_ALLOC
#include <stdlib.h>
#define mi_malloc(sz) malloc(sz)
#define mi_calloc(n, sz) calloc((n), (sz))
#define mi_realloc(p, sz) realloc((p), (sz))
#define mi_free(p) free(p)
#else
void* mi_malloc(size_t size);
void* mi_calloc(size_t count, size_t size);
void* mi_realloc(void* p, size_t newsize);
void mi_free(void* p);
#endif

typedef struct PaceArcHeader {
    size_t ref_count;
    size_t weak_count;
    size_t size;
    void (*deinit)(void*);
} PaceArcHeader;

#if defined(__GNUC__) || defined(__clang__)
static inline void pace_retain_fast(void* obj) {
    if (!obj) return;
    PaceArcHeader* h = (PaceArcHeader*)((char*)obj - sizeof(PaceArcHeader));
    if (__atomic_load_n(&h->ref_count, __ATOMIC_RELAXED) == SIZE_MAX) return;
    __atomic_fetch_add(&h->ref_count, 1, __ATOMIC_RELAXED);
}
static inline void pace_release_fast(void* obj) {
    if (!obj) return;
    PaceArcHeader* h = (PaceArcHeader*)((char*)obj - sizeof(PaceArcHeader));
    if (__atomic_load_n(&h->ref_count, __ATOMIC_RELAXED) == SIZE_MAX) return;
    if (__atomic_fetch_sub(&h->ref_count, 1, __ATOMIC_ACQ_REL) == 1) {
        pace_release_slow(obj);
    }
}
#else
static inline void pace_retain_fast(void* obj) { pace_retain(obj); }
static inline void pace_release_fast(void* obj) { pace_release(obj); }
#endif

static inline void pace_retain_local(void* obj) {
    if (!obj) return;
    PaceArcHeader* h = (PaceArcHeader*)((char*)obj - sizeof(PaceArcHeader));
    size_t rc = h->ref_count;
    if (rc == SIZE_MAX) return;
    h->ref_count = rc + 1;
}
static inline void pace_release_local(void* obj) {
    if (!obj) return;
    PaceArcHeader* h = (PaceArcHeader*)((char*)obj - sizeof(PaceArcHeader));
    size_t rc = h->ref_count;
    if (rc == SIZE_MAX) return;
    if (rc == 1) {
        h->ref_count = 0;
#if !(defined(PACE_SYSTEM_ALLOC) && defined(_WIN32))
        if (h->weak_count == 1) {
            void (*dtor)(void*) = h->deinit;
            if (dtor) dtor(obj);
            mi_free(h);
            return;
        }
#endif
        pace_release_slow(obj);
    } else {
        h->ref_count = rc - 1;
    }
}

#if !defined(PACE_RUNTIME_IMPL) && !(defined(PACE_SYSTEM_ALLOC) && defined(_WIN32))
static inline void* pace_alloc_inline(size_t size, void (*deinit)(void*)) {
    if (size > SIZE_MAX - sizeof(PaceArcHeader)) {
        pace_panic("Allocation size overflow");
    }
    PaceArcHeader* h = (PaceArcHeader*)mi_malloc(sizeof(PaceArcHeader) + size);
    if (!h) {
        pace_panic("Fatal error: out of memory in pace_alloc");
    }
    h->ref_count = 1;
    h->weak_count = 1;
    h->size = size;
    h->deinit = deinit;
    void* payload = (void*)(h + 1);
    if (size > 0) {
        memset(payload, 0, size);
    }
    return payload;
}
#define pace_alloc(size, deinit) pace_alloc_inline((size), (deinit))
#endif

struct PaceString {
    char* data;
    size_t length;
};

typedef struct PaceResult {
    int is_ok;
    void* value;
    void* error;
} PaceResult;

static inline void pace_result_deinit_ok(void* p) {
    PaceResult* r = (PaceResult*)p;
    if (r->is_ok == 1 && r->value) pace_release_fast(r->value);
}

static inline void pace_result_deinit_err(void* p) {
    PaceResult* r = (PaceResult*)p;
    if (r->is_ok == 0 && r->error) pace_release_fast(r->error);
}

static inline void pace_result_deinit_both(void* p) {
    PaceResult* r = (PaceResult*)p;
    if (r->is_ok == 1) {
        if (r->value) pace_release_fast(r->value);
    } else if (r->is_ok == 0) {
        if (r->error) pace_release_fast(r->error);
    }
}

static inline void* pace_result_box_alloc(PaceResult r, int retain_ok, int retain_err) {
    void (*dtor)(void*) = NULL;
    if (retain_ok && retain_err) dtor = pace_result_deinit_both;
    else if (retain_ok) dtor = pace_result_deinit_ok;
    else if (retain_err) dtor = pace_result_deinit_err;
    PaceResult* box = (PaceResult*)pace_alloc(sizeof(PaceResult), dtor);
    *box = r;
    if (r.is_ok == 1) {
        if (retain_ok && r.value) pace_retain_fast(r.value);
    } else if (r.is_ok == 0) {
        if (retain_err && r.error) pace_retain_fast(r.error);
    }
    return box;
}

struct PaceString* pace_string_alloc(size_t len);
struct PaceString* pace_string_new(const char* c_str);
struct PaceString* pace_string_from_len(const char* ptr, size_t len);
struct PaceString* pace_format_string(const char* fmt, ...);

void pace_print_int_raw(long long val);
void pace_print_float_raw(double val);
void pace_print_bool_raw(int val);
void pace_print_string_raw(struct PaceString* val);
void pace_print_int(long long val);
void pace_print_float(double val);
void pace_print_bool(int val);
void pace_print_string(struct PaceString* val);
void pace_println();
void pace_assert(int cond, struct PaceString* msg);
int pace_string_equals(struct PaceString* a, struct PaceString* b);

// Concurrency API
// Event Loop (Thread-local reactor per worker thread)
void pace_event_loop_init(void);
void pace_event_loop_run(void);
void pace_event_loop_cleanup(void);
void pace_reactor_run_workers(int64_t num_workers, void (*entry)(void*), void* arg);
void pace_reactor_run_workers_closure(int64_t num_workers, void* closure_ptr);
int64_t pace_reactor_worker_id(void);
int64_t pace_mutex_new(void);
void pace_mutex_lock(int64_t handle);
void pace_mutex_unlock(int64_t handle);
void pace_mutex_free(int64_t handle);
int64_t pace_notify_new(void);
void pace_notify_free(int64_t handle);
int64_t pace_notify_epoch(int64_t handle);
void pace_notify_wake(int64_t handle);
int pace_notify_wait(int64_t handle, int64_t expected_epoch, int64_t timeout_ms);
struct PaceList;
int pace_notify_wait_many(struct PaceList* handles, struct PaceList* epochs, int64_t timeout_ms);
void* pace_spawn_fiber(void (*func)(void*), void* arg);
void* pace_await_fiber(void* fiber_ptr);
void pace_fiber_set_result(void* fiber_ptr, void* result);
void pace_fiber_set_current_result(void* result);
void pace_fiber_set_current_result_arc(void* result, int is_arc);
void* pace_sleep(long long ms);

// Thread Pool (for Actors)
void pace_thread_pool_init(size_t num_threads);
void pace_thread_pool_shutdown(void);

// Actor Mailbox implementation
struct PaceActorMessage {
    void (*func)(void*);
    void* arg;
    void* future; // PaceFiber*
    struct PaceActorMessage* next;
};

struct PaceActorBase {
    void* vtable;
    pthread_mutex_t mailbox_mutex;
    struct PaceActorMessage* mailbox_head;
    struct PaceActorMessage* mailbox_tail;
    int is_running;
};

void* pace_send_actor_message(void* actor, void (*func)(void*), void* arg);
void pace_send_actor_message_detached(void* actor, void (*func)(void*), void* arg);
void pace_actor_deinit_mailbox(void* actor);

// Collections API
typedef struct PaceList {
    void** data;
    uint8_t* opt_present;
    size_t length;
    size_t capacity;
    void (*elem_deinit)(void*);
} PaceList;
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
    const struct PaceKeyOps* key_ops;
    void (*val_deinit)(void*);
} PaceMap;
struct PaceSet;

typedef struct PaceSet PaceSet;

PaceList* pace_list_new(size_t capacity, void (*elem_deinit)(void*));
void pace_list_reserve(PaceList* list, int64_t additional);
void pace_list_push(PaceList* list, void* val);
void pace_list_push_opt(PaceList* list, int has_val, void* val);
void* pace_list_pop(PaceList* list);
void* pace_list_pop_opt(PaceList* list, int* has_val);
void* pace_list_get(PaceList* list, int64_t index);
void* pace_list_get_opt(PaceList* list, int64_t index, int* has_val);
void pace_list_set(PaceList* list, int64_t index, void* val);
void pace_list_set_opt(PaceList* list, int64_t index, int has_val, void* val);
int64_t pace_list_len(PaceList* list);
void pace_list_clear(PaceList* list);
void pace_list_insert(PaceList* list, int64_t index, void* val);
void pace_list_insert_opt(PaceList* list, int64_t index, int has_val, void* val);
void* pace_list_remove_at(PaceList* list, int64_t index);
void* pace_list_remove_at_opt(PaceList* list, int64_t index, int* has_val);
int pace_list_contains_int(PaceList* list, int64_t val);
int pace_list_contains_float(PaceList* list, double val);
int pace_list_contains_str(PaceList* list, struct PaceString* val);
int pace_list_contains_ptr(PaceList* list, void* val);
int pace_list_contains_opt_int(PaceList* list, int has_val, int64_t val);
int pace_list_contains_opt_float(PaceList* list, int has_val, double val);
int64_t pace_list_index_of_int(PaceList* list, int64_t val);
int64_t pace_list_index_of_float(PaceList* list, double val);
int64_t pace_list_index_of_str(PaceList* list, struct PaceString* val);
int64_t pace_list_index_of_ptr(PaceList* list, void* val);
int64_t pace_list_index_of_opt_int(PaceList* list, int has_val, int64_t val);
int64_t pace_list_index_of_opt_float(PaceList* list, int has_val, double val);
PaceList* pace_list_slice(PaceList* list, int64_t start, int64_t end);
PaceList* pace_list_reversed(PaceList* list);
void pace_list_reverse(PaceList* list);
void pace_list_sort_int(PaceList* list);
void pace_list_sort_float(PaceList* list);
void pace_list_sort_str(PaceList* list);
void pace_list_sort_opt_int(PaceList* list);
void pace_list_sort_opt_float(PaceList* list);
PaceList* pace_list_clone(PaceList* list);
PaceList* pace_list_concat(PaceList* a, PaceList* b);
PaceList* pace_list_take(PaceList* list, int64_t n);
PaceList* pace_list_skip(PaceList* list, int64_t n);
PaceList* pace_list_chunk(PaceList* list, int64_t size);
int64_t pace_list_last_index_of_int(PaceList* list, int64_t val);
int64_t pace_list_last_index_of_float(PaceList* list, double val);
int64_t pace_list_last_index_of_str(PaceList* list, struct PaceString* val);
int64_t pace_list_sum_int(PaceList* list);
double pace_list_sum_float(PaceList* list);
int64_t pace_list_min_int(PaceList* list);
int64_t pace_list_max_int(PaceList* list);
double pace_list_min_float(PaceList* list);
double pace_list_max_float(PaceList* list);
struct PaceString* pace_list_min_str(PaceList* list);
struct PaceString* pace_list_max_str(PaceList* list);
struct PaceString* pace_list_join(PaceList* list, struct PaceString* sep);

#ifndef PACE_RUNTIME_IMPL
#if defined(__GNUC__) || defined(__clang__)
#define PACE_UNLIKELY(x) __builtin_expect(!!(x), 0)
#else
#define PACE_UNLIKELY(x) (x)
#endif

static inline void* pace_list_get_inline(PaceList* list, int64_t index) {
    if (PACE_UNLIKELY(!list)) return NULL;
    if (PACE_UNLIKELY((uint64_t)index >= (uint64_t)list->length)) {
        pace_panic("List index out of bounds");
    }
    return list->data[(size_t)index];
}

static inline void pace_list_set_inline(PaceList* list, int64_t index, void* val) {
    if (PACE_UNLIKELY(!list)) return;
    if (PACE_UNLIKELY((uint64_t)index >= (uint64_t)list->length)) {
        pace_panic("List index out of bounds");
    }
    if (PACE_UNLIKELY(list->elem_deinit != NULL)) {
        pace_list_set(list, index, val);
        return;
    }
    list->data[(size_t)index] = val;
    if (PACE_UNLIKELY(list->opt_present != NULL)) {
        list->opt_present[(size_t)index] = 1;
    }
}

static inline int64_t pace_list_len_inline(PaceList* list) {
    return list ? (int64_t)list->length : 0;
}

static inline void pace_list_push_inline(PaceList* list, void* val) {
    if (PACE_UNLIKELY(!list)) return;
    if (PACE_UNLIKELY(list->length >= list->capacity || list->elem_deinit != NULL || list->opt_present != NULL)) {
        pace_list_push(list, val);
        return;
    }
    list->data[list->length++] = val;
}

#define pace_list_get(list, index) pace_list_get_inline((list), (index))
#define pace_list_set(list, index, val) pace_list_set_inline((list), (index), (val))
#define pace_list_len(list) pace_list_len_inline((list))
#define pace_list_push(list, val) pace_list_push_inline((list), (val))
#endif

typedef struct PaceKeyOps {
    uint64_t (*hash)(const void* key);
    int (*eq)(const void* a, const void* b);
    void* (*clone)(const void* key);
    void (*deinit)(void* key);
} PaceKeyOps;

extern uint64_t pace_hash_seed_cached;
uint64_t pace_hash_seed(void);

uint64_t pace_hash_int_pub(int64_t x);
uint64_t pace_hash_float_pub(double x);
uint64_t pace_hash_str_pub(struct PaceString* s);
uint64_t pace_hash_combine(uint64_t h, uint64_t k);

PaceMap* pace_map_new(size_t capacity, int key_is_string, void (*val_deinit)(void*));
PaceMap* pace_map_new_custom(size_t capacity, const PaceKeyOps* ops, void (*val_deinit)(void*));
void pace_map_set_custom(PaceMap* map, const void* key, void* val);
void pace_map_set_custom_opt(PaceMap* map, const void* key, int has_val, void* val);
void* pace_map_get_custom(PaceMap* map, const void* key, int* found);
void* pace_map_get_custom_opt(PaceMap* map, const void* key, int* found, int* has_val);
int pace_map_has_custom(PaceMap* map, const void* key);
void* pace_map_remove_custom(PaceMap* map, const void* key);
void* pace_map_remove_custom_opt(PaceMap* map, const void* key, int* has_val);
void pace_map_reserve(PaceMap* map, int64_t additional);
void pace_map_set_int(PaceMap* map, int64_t key, void* val);
void pace_map_set_int_opt(PaceMap* map, int64_t key, int has_val, void* val);
void* pace_map_get_int(PaceMap* map, int64_t key, int* found);
#ifndef PACE_RUNTIME_IMPL
static inline uint64_t pace_hash_int_inline_hdr(int64_t x) {
    uint64_t s = pace_hash_seed_cached;
    if (PACE_UNLIKELY(s == 0)) s = pace_hash_seed();
    uint64_t z = (uint64_t)x ^ s;
    z = (z ^ (z >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)) * UINT64_C(0x94d049bb133111eb);
    return z ^ (z >> 31);
}

static inline void* pace_map_get_int_inline(PaceMap* map, int64_t key, int* found) {
    if (PACE_UNLIKELY(!map || map->count == 0)) {
        if (found) *found = 0;
        return NULL;
    }
    uint64_t h = pace_hash_int_inline_hdr(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    PaceMapEntry* entries = map->entries;
    while (1) {
        PaceMapEntry* e = &entries[idx];
        if (e->state == 0) {
            if (found) *found = 0;
            return NULL;
        }
        if (e->state == 1 && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            if (found) *found = 1;
            return e->val;
        }
        idx = (idx + 1) & mask;
    }
}

#define pace_map_get_int(map, key, found) pace_map_get_int_inline((map), (key), (found))
#endif
void* pace_map_get_int_opt(PaceMap* map, int64_t key, int* found, int* has_val);
int pace_map_has_int(PaceMap* map, int64_t key);
void* pace_map_remove_int(PaceMap* map, int64_t key);
#ifndef PACE_RUNTIME_IMPL
static inline void pace_map_set_int_inline(PaceMap* map, int64_t key, void* val) {
    if (PACE_UNLIKELY(!map)) return;
    if (PACE_UNLIKELY((map->count + map->tombstones + 1) * 10 >= map->capacity * 7 || map->val_deinit != NULL)) {
        pace_map_set_int(map, key, val);
        return;
    }
    uint64_t h = pace_hash_int_inline_hdr(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    PaceMapEntry* entries = map->entries;
    int64_t first_tomb = -1;
    while (1) {
        PaceMapEntry* e = &entries[idx];
        if (e->state == 0) {
            size_t target = (first_tomb != -1) ? (size_t)first_tomb : idx;
            if (first_tomb != -1) map->tombstones--;
            entries[target].hash = h;
            entries[target].key = (void*)(intptr_t)key;
            entries[target].val = val;
            entries[target].state = 1;
            entries[target].opt_has_val = 1;
            map->count++;
            return;
        } else if (e->state == 2) {
            if (first_tomb == -1) first_tomb = (int64_t)idx;
        } else if (e->state == 1 && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            e->val = val;
            return;
        }
        idx = (idx + 1) & mask;
    }
}

static inline void* pace_map_remove_int_inline(PaceMap* map, int64_t key) {
    if (PACE_UNLIKELY(!map || map->count == 0)) return NULL;
    uint64_t h = pace_hash_int_inline_hdr(key);
    uint64_t mask = (uint64_t)(map->capacity - 1);
    size_t idx = (size_t)(h & mask);
    PaceMapEntry* entries = map->entries;
    while (1) {
        PaceMapEntry* e = &entries[idx];
        if (e->state == 0) return NULL;
        if (e->state == 1 && e->hash == h && (int64_t)(intptr_t)e->key == key) {
            e->state = 2;
            void* removed = e->val;
            e->val = NULL;
            map->count--;
            map->tombstones++;
            return removed;
        }
        idx = (idx + 1) & mask;
    }
}

#define pace_map_set_int(map, key, val) pace_map_set_int_inline((map), (key), (val))
#define pace_map_remove_int(map, key) pace_map_remove_int_inline((map), (key))
#endif
void* pace_map_remove_int_opt(PaceMap* map, int64_t key, int* has_val);
void pace_map_set_float(PaceMap* map, double key, void* val);
void pace_map_set_float_opt(PaceMap* map, double key, int has_val, void* val);
void* pace_map_get_float(PaceMap* map, double key, int* found);
void* pace_map_get_float_opt(PaceMap* map, double key, int* found, int* has_val);
int pace_map_has_float(PaceMap* map, double key);
void* pace_map_remove_float(PaceMap* map, double key);
void* pace_map_remove_float_opt(PaceMap* map, double key, int* has_val);
void pace_map_set_str(PaceMap* map, struct PaceString* key, void* val);
void pace_map_set_str_opt(PaceMap* map, struct PaceString* key, int has_val, void* val);
void* pace_map_get_str(PaceMap* map, struct PaceString* key, int* found);
void* pace_map_get_str_opt(PaceMap* map, struct PaceString* key, int* found, int* has_val);
int pace_map_has_str(PaceMap* map, struct PaceString* key);
void* pace_map_remove_str(PaceMap* map, struct PaceString* key);
void* pace_map_remove_str_opt(PaceMap* map, struct PaceString* key, int* has_val);
int64_t pace_map_len(PaceMap* map);
void pace_map_clear(PaceMap* map);
PaceList* pace_map_keys(PaceMap* map);
PaceList* pace_map_values(PaceMap* map);
int64_t pace_map_capacity(PaceMap* map);
int pace_map_bucket_occupied(PaceMap* map, int64_t idx);
void* pace_map_bucket_key(PaceMap* map, int64_t idx);
void* pace_map_bucket_val(PaceMap* map, int64_t idx);
void* pace_map_bucket_val_opt(PaceMap* map, int64_t idx, int* has_val);
PaceMap* pace_map_clone(PaceMap* map);
PaceMap* pace_map_merge(PaceMap* a, PaceMap* b);

PaceSet* pace_set_new(size_t capacity, int key_is_string);
PaceSet* pace_set_new_custom(size_t capacity, const PaceKeyOps* ops);
int pace_set_add_custom(PaceSet* set, const void* key);
int pace_set_has_custom(PaceSet* set, const void* key);
int pace_set_remove_custom(PaceSet* set, const void* key);
void pace_set_reserve(PaceSet* set, int64_t additional);
int pace_set_add_int(PaceSet* set, int64_t key);
int pace_set_has_int(PaceSet* set, int64_t key);
int pace_set_remove_int(PaceSet* set, int64_t key);
int pace_set_add_str(PaceSet* set, struct PaceString* key);
int pace_set_has_str(PaceSet* set, struct PaceString* key);
int pace_set_remove_str(PaceSet* set, struct PaceString* key);
int pace_set_add_float(PaceSet* set, double key);
int pace_set_has_float(PaceSet* set, double key);
int pace_set_remove_float(PaceSet* set, double key);
int64_t pace_set_len(PaceSet* set);
void pace_set_clear(PaceSet* set);
PaceList* pace_set_to_list(PaceSet* set);
PaceSet* pace_set_union(PaceSet* a, PaceSet* b);
PaceSet* pace_set_intersection(PaceSet* a, PaceSet* b);
PaceSet* pace_set_difference(PaceSet* a, PaceSet* b);
int pace_set_is_subset(PaceSet* a, PaceSet* b);
int pace_set_is_superset(PaceSet* a, PaceSet* b);
int pace_set_is_disjoint(PaceSet* a, PaceSet* b);
PaceSet* pace_set_clone(PaceSet* set);
PaceSet* pace_set_symmetric_difference(PaceSet* a, PaceSet* b);
void pace_set_add_all_set(PaceSet* dst, PaceSet* src);
void pace_set_add_all_list(PaceSet* dst, PaceList* src, int elem_kind);

// String & StringBuilder API
int64_t pace_string_len(struct PaceString* s);
int64_t pace_string_byte_len(struct PaceString* s);
int64_t pace_string_byte_at(struct PaceString* s, int64_t index);
PaceList* pace_string_bytes(struct PaceString* s);
int64_t pace_string_index_of(struct PaceString* s, struct PaceString* sub);
int64_t pace_string_index_of_from(struct PaceString* s, struct PaceString* sub, int64_t from_byte);
int64_t pace_string_last_index_of(struct PaceString* s, struct PaceString* sub);
int pace_string_contains(struct PaceString* s, struct PaceString* sub);
int pace_string_starts_with(struct PaceString* s, struct PaceString* prefix);
int pace_string_starts_with_at(struct PaceString* s, struct PaceString* prefix, int64_t at_byte);
int pace_string_ends_with(struct PaceString* s, struct PaceString* suffix);
struct PaceString* pace_string_trim(struct PaceString* s);
struct PaceString* pace_string_trim_start(struct PaceString* s);
struct PaceString* pace_string_trim_end(struct PaceString* s);
struct PaceString* pace_string_slice(struct PaceString* s, int64_t start, int64_t end);
struct PaceString* pace_string_slice_bytes(struct PaceString* s, int64_t start, int64_t end);
struct PaceString* pace_string_to_lower(struct PaceString* s);
struct PaceString* pace_string_to_upper(struct PaceString* s);
struct PaceString* pace_string_replace(struct PaceString* s, struct PaceString* from, struct PaceString* to);
struct PaceString* pace_string_repeat(struct PaceString* s, int64_t count);
struct PaceString* pace_string_pad_start(struct PaceString* s, int64_t target_len, struct PaceString* pad);
struct PaceString* pace_string_pad_end(struct PaceString* s, int64_t target_len, struct PaceString* pad);
PaceList* pace_string_split(struct PaceString* s, struct PaceString* delim);
PaceList* pace_string_lines(struct PaceString* s);
PaceResult pace_string_to_int(struct PaceString* s);
PaceResult pace_string_to_float(struct PaceString* s);
struct PaceString* pace_string_char_at(struct PaceString* s, int64_t index);
PaceList* pace_string_chars(struct PaceString* s);
struct PaceString* pace_int_to_string(int64_t v);
struct PaceString* pace_float_to_string(double v);
struct PaceString* pace_bool_to_string(int v);
double pace_int_to_float(int64_t v);
int64_t pace_float_to_int(double v);
int64_t pace_int_abs(int64_t v);
double pace_float_abs(double v);

typedef struct PaceStringBuilder {
    char* buf;
    size_t length;
    size_t capacity;
    uint8_t owns_buf;
} PaceStringBuilder;
PaceStringBuilder* pace_sb_new(void);
PaceStringBuilder* pace_sb_with_capacity(int64_t cap);
void pace_sb_init_stack(PaceStringBuilder* sb, char* stack_buf, size_t cap);
struct PaceString* pace_sb_finish_stack(PaceStringBuilder* sb);
void pace_sb_ensure_slow(PaceStringBuilder* sb, size_t needed);
#if defined(__GNUC__) || defined(__clang__)
#define PACE_UNLIKELY(x) __builtin_expect(!!(x), 0)
#else
#define PACE_UNLIKELY(x) (x)
#endif
static inline void pace_sb_append_cstr_len(PaceStringBuilder* sb, const char* data, size_t len) {
    if (!sb || !data || len == 0) return;
    size_t needed = sb->length + len + 1;
    if (PACE_UNLIKELY(needed > sb->capacity)) {
        pace_sb_ensure_slow(sb, needed);
    }
    memcpy(sb->buf + sb->length, data, len);
    sb->length += len;
    sb->buf[sb->length] = '\0';
}
static inline void pace_sb_append(PaceStringBuilder* sb, struct PaceString* s) {
    if (!sb || !s || s->length == 0) return;
    pace_sb_append_cstr_len(sb, s->data, s->length);
}
void pace_sb_append_line(PaceStringBuilder* sb, struct PaceString* s);
void pace_sb_append_int(PaceStringBuilder* sb, int64_t v);
void pace_sb_append_float(PaceStringBuilder* sb, double v);
void pace_sb_append_bool(PaceStringBuilder* sb, int v);
void pace_sb_append_byte(PaceStringBuilder* sb, int64_t b);
struct PaceString* pace_sb_to_string(PaceStringBuilder* sb);
int64_t pace_sb_len(PaceStringBuilder* sb);
void pace_sb_clear(PaceStringBuilder* sb);

typedef struct PaceBytes {
    uint8_t* data;
    size_t length;
    size_t capacity;
} PaceBytes;
PaceBytes* pace_bytes_new(void);
PaceBytes* pace_bytes_alloc_buf(size_t cap);
uint8_t* pace_bytes_raw_mut(PaceBytes* b);
void pace_bytes_set_len(PaceBytes* b, size_t len);
PaceBytes* pace_bytes_with_len(int64_t len);
PaceBytes* pace_bytes_from_raw(const uint8_t* data, size_t len);
PaceBytes* pace_bytes_from_string(struct PaceString* s);
PaceBytes* pace_bytes_from_list(PaceList* list);
struct PaceString* pace_bytes_to_string(PaceBytes* b);
PaceList* pace_bytes_to_list(PaceBytes* b);
int64_t pace_bytes_len(PaceBytes* b);
const uint8_t* pace_bytes_data(PaceBytes* b);
int64_t pace_bytes_get(PaceBytes* b, int64_t index);
void pace_bytes_set(PaceBytes* b, int64_t index, int64_t value);
#ifndef PACE_RUNTIME_IMPL
static inline int64_t pace_bytes_get_inline(PaceBytes* b, int64_t index) {
    if (PACE_UNLIKELY(!b)) pace_panic("Bytes is null");
    if (PACE_UNLIKELY((uint64_t)index >= (uint64_t)b->length)) {
        pace_panic("Bytes index out of bounds");
    }
    return (int64_t)b->data[(size_t)index];
}

static inline void pace_bytes_set_inline(PaceBytes* b, int64_t index, int64_t value) {
    if (PACE_UNLIKELY(!b)) return;
    if (PACE_UNLIKELY((uint64_t)index >= (uint64_t)b->length)) {
        pace_panic("Bytes index out of bounds");
    }
    b->data[(size_t)index] = (uint8_t)(value & 0xFF);
}

#define pace_bytes_get(b, index) pace_bytes_get_inline((b), (index))
#define pace_bytes_set(b, index, value) pace_bytes_set_inline((b), (index), (value))
#endif
void pace_bytes_push(PaceBytes* b, int64_t value);
void pace_bytes_append(PaceBytes* b, PaceBytes* other);
PaceBytes* pace_bytes_slice(PaceBytes* b, int64_t start, int64_t end);
PaceBytes* pace_bytes_concat(PaceBytes* a, PaceBytes* b);
void pace_bytes_clear(PaceBytes* b);
int64_t pace_bytes_eq(PaceBytes* a, PaceBytes* b);

// Stdlib Runtime API
void pace_set_args(int argc, char** argv);
PaceList* pace_process_args(void);
struct PaceString* pace_process_cwd(void);
void pace_process_exit(int64_t code);
void pace_eprintln(struct PaceString* val);
PaceResult pace_read_line(void);
int pace_file_exists(struct PaceString* path);
PaceResult pace_file_read_text(struct PaceString* path);
PaceResult pace_file_write_text(struct PaceString* path, struct PaceString* contents);
PaceResult pace_file_append_text(struct PaceString* path, struct PaceString* contents);
PaceResult pace_file_remove(struct PaceString* path);
PaceResult pace_file_copy(struct PaceString* src, struct PaceString* dst);
PaceResult pace_file_move(struct PaceString* src, struct PaceString* dst);
PaceResult pace_file_size(struct PaceString* path);
PaceResult pace_file_read_bytes(struct PaceString* path);
PaceResult pace_file_write_bytes(struct PaceString* path, PaceBytes* bytes);
PaceResult pace_fh_open(struct PaceString* path, struct PaceString* mode);
int pace_fh_eof(int64_t handle);
PaceResult pace_fh_read_line(int64_t handle);
PaceResult pace_fh_read_bytes(int64_t handle, int64_t max_bytes);
PaceResult pace_fh_write_text(int64_t handle, struct PaceString* text);
PaceResult pace_fh_write_bytes(int64_t handle, PaceBytes* bytes);
PaceResult pace_fh_flush(int64_t handle);
void pace_fh_close(int64_t handle);
int pace_dir_exists(struct PaceString* path);
PaceResult pace_dir_make(struct PaceString* path);
PaceResult pace_dir_make_all(struct PaceString* path);
PaceResult pace_dir_list(struct PaceString* path);
PaceResult pace_dir_remove(struct PaceString* path);
struct PaceString* pace_path_join(struct PaceString* a, struct PaceString* b);
struct PaceString* pace_path_dirname(struct PaceString* path);
struct PaceString* pace_path_basename(struct PaceString* path);
struct PaceString* pace_path_ext(struct PaceString* path);
PaceResult pace_process_exec(struct PaceString* cmd);
PaceResult pace_process_run_raw(struct PaceString* cmd);
PaceResult pace_process_run_args(PaceList* args);
struct PaceString* pace_env_get(struct PaceString* key);
void pace_env_set(struct PaceString* key, struct PaceString* val);
int pace_env_has(struct PaceString* key);
PaceMap* pace_env_vars(void);
void pace_env_remove(struct PaceString* key);
struct PaceString* pace_os_name(void);
struct PaceString* pace_os_arch(void);
struct PaceString* pace_os_home_dir(void);
struct PaceString* pace_os_temp_dir(void);
int64_t pace_os_cpus(void);
int64_t pace_os_pid(void);
struct PaceString* pace_os_hostname(void);
int64_t pace_time_now_ms(void);
int64_t pace_time_monotonic_ms(void);
int64_t pace_time_monotonic_ns(void);
void pace_time_sleep_ms(int64_t ms);
PaceList* pace_datetime_utc_parts(int64_t epoch_ms);
PaceList* pace_datetime_local_parts(int64_t epoch_ms);
PaceResult pace_datetime_from_utc_parts(
    int64_t year, int64_t month, int64_t day,
    int64_t hour, int64_t minute, int64_t second, int64_t ms);
PaceResult pace_datetime_from_local_parts(
    int64_t year, int64_t month, int64_t day,
    int64_t hour, int64_t minute, int64_t second, int64_t ms);
double pace_math_sqrt(double x);
double pace_math_pow(double x, double y);
double pace_math_abs(double x);
double pace_math_round(double x);
double pace_math_floor(double x);
double pace_math_ceil(double x);
double pace_math_sin(double x);
double pace_math_cos(double x);
double pace_math_tan(double x);
double pace_math_log(double x);
double pace_math_exp(double x);
double pace_math_atan2(double y, double x);
int pace_math_is_nan(double x);
double pace_math_random(void);
void pace_test_mark_used(void);
void pace_test_mark_failed(void);
void pace_test_register_finish(void* closure_ptr);
struct PaceString* pace_test_catch_panic(void* closure_ptr);
void pace_fiber_yield_ms(int64_t ms);
int pace_fiber_wait_io(intptr_t fd, int for_write, int64_t timeout_ms);
void pace_reactor_forget_fd(intptr_t fd);
int pace_in_fiber(void);
int pace_fiber_run_blocking(void (*fn)(void*), void (*cleanup)(void*), void* ctx, int64_t timeout_ms);
PaceResult pace_net_tcp_connect(struct PaceString* host, int64_t port, int64_t timeout_ms);
PaceResult pace_net_tcp_listen(struct PaceString* host, int64_t port, int64_t backlog);
PaceResult pace_net_tcp_listen_reuseport(struct PaceString* host, int64_t port, int64_t backlog);
PaceResult pace_net_tcp_accept(int64_t listener_fd, int64_t timeout_ms);
PaceResult pace_net_local_port(int64_t fd);
PaceResult pace_net_send(int64_t fd, struct PaceString* data);
PaceResult pace_net_send_bytes(int64_t fd, PaceBytes* bytes);
PaceResult pace_net_send_all_pair(int64_t fd, struct PaceString* first, struct PaceString* second);
PaceResult pace_net_send_all_vec(int64_t fd, PaceList* parts);
PaceResult pace_net_recv(int64_t fd, int64_t max_bytes, int64_t timeout_ms);
PaceResult pace_net_recv_bytes(int64_t fd, int64_t max_bytes, int64_t timeout_ms);
PaceResult pace_os_random_bytes(int64_t len);
PaceBytes* pace_crypto_sha256(PaceBytes* data);
PaceBytes* pace_crypto_hmac_sha256(PaceBytes* key, PaceBytes* data);
PaceResult pace_crypto_pbkdf2_sha256(PaceBytes* password, PaceBytes* salt, int64_t iterations, int64_t out_len);
int64_t pace_crypto_constant_time_eq(PaceBytes* a, PaceBytes* b);
PaceResult pace_compress_gzip(PaceBytes* data, int64_t level);
PaceResult pace_compress_gunzip(PaceBytes* data);
PaceResult pace_compress_deflate(PaceBytes* data, int64_t level);
PaceResult pace_compress_inflate(PaceBytes* data);
void pace_net_close(int64_t fd);
PaceResult pace_net_udp_bind(struct PaceString* host, int64_t port);
PaceResult pace_net_udp_send_to(int64_t fd, struct PaceString* data, struct PaceString* host, int64_t port);
PaceResult pace_net_udp_recv_from(int64_t fd, int64_t max_bytes, int64_t timeout_ms);
PaceResult pace_net_resolve(struct PaceString* host);
PaceResult pace_net_tcp_set_nodelay(int64_t fd, int64_t enabled);
PaceResult pace_net_peer_addr(int64_t fd);
PaceResult pace_net_tcp_shutdown(int64_t fd, int64_t mode);
PaceResult pace_net_udp_set_broadcast(int64_t fd, int64_t enabled);
PaceResult pace_net_udp_join_multicast(int64_t fd, struct PaceString* group, struct PaceString* iface);
PaceResult pace_net_udp_leave_multicast(int64_t fd, struct PaceString* group, struct PaceString* iface);
int pace_net_wait_fd(int64_t fd, int write_ready, int64_t timeout_ms);
PaceResult pace_http_parse_head(struct PaceString* head);
PaceList* pace_http_scan_meta(struct PaceString* head);
PaceResult pace_tls_connect(struct PaceString* host, int64_t port, int64_t timeout_ms);
PaceResult pace_tls_upgrade(int64_t fd, struct PaceString* host, int64_t timeout_ms);
PaceResult pace_tls_send(int64_t handle, struct PaceString* data);
PaceResult pace_tls_send_bytes(int64_t handle, PaceBytes* bytes);
PaceResult pace_tls_recv(int64_t handle, int64_t max_bytes, int64_t timeout_ms);
PaceResult pace_tls_recv_bytes(int64_t handle, int64_t max_bytes, int64_t timeout_ms);
PaceResult pace_tls_set_nodelay(int64_t handle, int64_t enabled);
void pace_tls_close(int64_t handle);
struct PaceString* pace_ws_accept_key(struct PaceString* key);

typedef enum PaceAnyTag {
    PACE_ANY_UNIT = 0,
    PACE_ANY_INT = 1,
    PACE_ANY_FLOAT = 2,
    PACE_ANY_BOOL = 3,
    PACE_ANY_STRING = 4,
    PACE_ANY_LIST = 5,
    PACE_ANY_MAP = 6,
    PACE_ANY_SET = 7,
    PACE_ANY_STRING_BUILDER = 8,
    PACE_ANY_CLOSURE = 9,
    PACE_ANY_CLASS = 10,
    PACE_ANY_STRUCT = 11,
    PACE_ANY_ENUM = 12,
    PACE_ANY_ACTOR = 13,
    PACE_ANY_PTR = 14,
    PACE_ANY_BYTES = 15
} PaceAnyTag;

typedef struct PaceAny {
    uint32_t tag;
    uint32_t type_id;
    union {
        long long i;
        double f;
        void* ptr;
    } data;
} PaceAny;

void pace_any_deinit(void* ptr);
PaceAny* pace_any_from_unit(void);
PaceAny* pace_any_from_int(long long v);
PaceAny* pace_any_from_float(double v);
PaceAny* pace_any_from_bool(long long v);
PaceAny* pace_any_from_rc(uint32_t tag, uint32_t type_id, void* ptr);
PaceAny* pace_any_from_boxed(uint32_t tag, uint32_t type_id, void* boxed_ptr);
long long pace_any_is(PaceAny* a, uint32_t tag, uint32_t type_id, int (*is_sub)(uint32_t, uint32_t));
int pace_any_try_int(PaceAny* a, long long* out);
int pace_any_try_float(PaceAny* a, double* out);
int pace_any_try_bool(PaceAny* a, long long* out);
void* pace_any_as_rc(PaceAny* a, uint32_t tag, uint32_t type_id, int (*is_sub)(uint32_t, uint32_t));
long long pace_any_unbox_int(PaceAny* a);
double pace_any_unbox_float(PaceAny* a);
long long pace_any_unbox_bool(PaceAny* a);
void* pace_any_unbox_rc(PaceAny* a, uint32_t tag, uint32_t type_id, int (*is_sub)(uint32_t, uint32_t));
void* pace_any_unbox_boxed_ptr(PaceAny* a, uint32_t tag, uint32_t type_id);
long long pace_any_eq(PaceAny* a, PaceAny* b);
long long pace_any_eq_depth(PaceAny* a, PaceAny* b, int depth);
long long pace_list_eq_any(PaceList* a, PaceList* b, int depth);
long long pace_list_eq_kind(PaceList* a, PaceList* b, int kind);
long long pace_map_eq_any(PaceMap* a, PaceMap* b, int depth);
long long pace_map_eq_kind(PaceMap* a, PaceMap* b, int kind);
struct PaceString* pace_any_to_string(PaceAny* a);

// Signal handling API (async-signal-safe pending flags)
int64_t pace_signal_install(int64_t sig);
int64_t pace_signal_pending(int64_t sig);
int64_t pace_signal_take(int64_t sig);
int64_t pace_signal_reset(int64_t sig);

#ifdef __cplusplus
}
#endif

#endif // PACE_RUNTIME_H
