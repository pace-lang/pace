#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "../pace_runtime.h"

// ---------------------------------------------------------
// PaceList Implementation
// ---------------------------------------------------------

typedef struct PaceList {
    void** data;
    uint8_t* opt_present;
    size_t length;
    size_t capacity;
    void (*elem_deinit)(void*);
} PaceList;

long long pace_list_eq_any(PaceList* a, PaceList* b, int depth) {
    if (a == b) return 1;
    if (!a || !b) return 0;
    if (a->length != b->length) return 0;
    if (depth > 64) return 0;
    for (size_t i = 0; i < a->length; i++) {
        if (!pace_any_eq_depth((PaceAny*)a->data[i], (PaceAny*)b->data[i], depth + 1)) {
            return 0;
        }
    }
    return 1;
}

// kind: 1 = int/bool, 2 = float, 3 = string, 4 = bytes
long long pace_list_eq_kind(PaceList* a, PaceList* b, int kind) {
    if (a == b) return 1;
    if (!a || !b) return 0;
    if (a->length != b->length) return 0;
    for (size_t i = 0; i < a->length; i++) {
        if (kind == 1) {
            if (a->data[i] != b->data[i]) return 0;
        } else if (kind == 2) {
            double da = 0.0, db = 0.0;
            uintptr_t ua = (uintptr_t)a->data[i], ub = (uintptr_t)b->data[i];
            memcpy(&da, &ua, sizeof(double));
            memcpy(&db, &ub, sizeof(double));
            if (da != db) return 0;
        } else if (kind == 3) {
            if (!pace_string_equals((struct PaceString*)a->data[i], (struct PaceString*)b->data[i])) return 0;
        } else if (kind == 4) {
            if (!pace_bytes_eq((PaceBytes*)a->data[i], (PaceBytes*)b->data[i])) return 0;
        } else {
            return 0;
        }
    }
    return 1;
}

static void pace_list_ensure_opt_present(PaceList* list) {
    if (list->opt_present) return;
    if (list->capacity == 0) return;
    list->opt_present = (uint8_t*)mi_malloc(list->capacity * sizeof(uint8_t));
    if (!list->opt_present) {
        pace_panic("Fatal error: out of memory in pace_list_ensure_opt_present");
    }
    for (size_t i = 0; i < list->length; i++) {
        list->opt_present[i] = 1;
    }
}

static void pace_list_grow(PaceList* list) {
    size_t new_cap = list->capacity < 4 ? 4 : list->capacity * 2;
    void** new_data = (void**)mi_realloc(list->data, new_cap * sizeof(void*));
    if (!new_data) {
        pace_panic("Fatal error: out of memory in pace_list_grow");
    }
    list->data = new_data;
    if (list->opt_present) {
        uint8_t* new_present = (uint8_t*)mi_realloc(list->opt_present, new_cap * sizeof(uint8_t));
        if (!new_present) {
            pace_panic("Fatal error: out of memory in pace_list_grow");
        }
        list->opt_present = new_present;
    }
    list->capacity = new_cap;
}

static void pace_list_deinit(void* obj) {
    if (!obj) return;
    PaceList* list = (PaceList*)obj;
    if (list->data) {
        if (list->elem_deinit) {
            for (size_t i = 0; i < list->length; i++) {
                if (list->data[i]) {
                    list->elem_deinit(list->data[i]);
                }
            }
        }
        mi_free(list->data);
        list->data = NULL;
    }
    if (list->opt_present) {
        mi_free(list->opt_present);
        list->opt_present = NULL;
    }
}

PaceList* pace_list_new(size_t capacity, void (*elem_deinit)(void*)) {
    PaceList* list = (PaceList*)pace_alloc(sizeof(PaceList), pace_list_deinit);
    list->opt_present = NULL;
    if ((int64_t)capacity <= 0) {
        list->data = NULL;
        list->length = 0;
        list->capacity = 0;
        list->elem_deinit = elem_deinit;
        return list;
    }
    if (capacity < 4) capacity = 4;
    list->data = (void**)mi_malloc(capacity * sizeof(void*));
    if (!list->data) {
        pace_panic("Fatal error: out of memory in pace_list_new");
    }
    list->length = 0;
    list->capacity = capacity;
    list->elem_deinit = elem_deinit;
    return list;
}

void pace_list_reserve(PaceList* list, int64_t additional) {
    if (!list || additional <= 0) return;
    size_t add = (size_t)additional;
    if (add > SIZE_MAX - list->length) {
        pace_panic("Fatal error: capacity overflow in pace_list_reserve");
    }
    size_t needed = list->length + add;
    if (needed <= list->capacity) return;
    size_t new_cap = list->capacity < 4 ? 4 : list->capacity;
    while (new_cap < needed && new_cap <= (SIZE_MAX / 2)) {
        new_cap *= 2;
    }
    if (new_cap < needed) new_cap = needed;
    void** new_data = (void**)mi_realloc(list->data, new_cap * sizeof(void*));
    if (!new_data) {
        pace_panic("Fatal error: out of memory in pace_list_reserve");
    }
    list->data = new_data;
    if (list->opt_present) {
        uint8_t* new_present = (uint8_t*)mi_realloc(list->opt_present, new_cap * sizeof(uint8_t));
        if (!new_present) {
            pace_panic("Fatal error: out of memory in pace_list_reserve");
        }
        list->opt_present = new_present;
    }
    list->capacity = new_cap;
}

void pace_list_push(PaceList* list, void* val) {
    if (!list) return;
    if (list->length >= list->capacity) {
        pace_list_grow(list);
    }
    if (list->elem_deinit && val) {
        pace_retain(val);
    }
    if (list->opt_present) {
        list->opt_present[list->length] = 1;
    }
    list->data[list->length++] = val;
}

void pace_list_push_opt(PaceList* list, int has_val, void* val) {
    if (!list) return;
    if (list->length >= list->capacity) {
        pace_list_grow(list);
    }
    if (!has_val && !list->opt_present) {
        pace_list_ensure_opt_present(list);
    }
    if (list->opt_present) {
        list->opt_present[list->length] = has_val ? 1 : 0;
    }
    list->data[list->length++] = has_val ? val : NULL;
}

void* pace_list_pop(PaceList* list) {
    if (!list || list->length == 0) return NULL;
    return list->data[--list->length];
}

void* pace_list_pop_opt(PaceList* list, int* has_val) {
    if (!list || list->length == 0) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    size_t idx = --list->length;
    if (has_val) *has_val = list->opt_present ? list->opt_present[idx] : 1;
    return list->data[idx];
}

void* pace_list_get(PaceList* list, int64_t index) {
    if (!list) return NULL;
    if (index < 0 || (size_t)index >= list->length) {
        pace_panic("List index out of bounds");
    }
    return list->data[(size_t)index];
}

void* pace_list_get_opt(PaceList* list, int64_t index, int* has_val) {
    if (!list) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    if (index < 0 || (size_t)index >= list->length) {
        pace_panic("List index out of bounds");
    }
    size_t idx = (size_t)index;
    if (has_val) *has_val = list->opt_present ? list->opt_present[idx] : 1;
    return list->data[idx];
}

void pace_list_set(PaceList* list, int64_t index, void* val) {
    if (!list) return;
    if (index < 0 || (size_t)index >= list->length) {
        pace_panic("List index out of bounds");
    }
    void* old = list->data[(size_t)index];
    if (list->elem_deinit) {
        if (val) pace_retain(val);
        list->data[(size_t)index] = val;
        if (old) list->elem_deinit(old);
    } else {
        list->data[(size_t)index] = val;
    }
    if (list->opt_present) {
        list->opt_present[(size_t)index] = 1;
    }
}

void pace_list_set_opt(PaceList* list, int64_t index, int has_val, void* val) {
    if (!list) return;
    if (index < 0 || (size_t)index >= list->length) {
        pace_panic("List index out of bounds");
    }
    if (!has_val && !list->opt_present) {
        pace_list_ensure_opt_present(list);
    }
    size_t idx = (size_t)index;
    list->data[idx] = has_val ? val : NULL;
    if (list->opt_present) {
        list->opt_present[idx] = has_val ? 1 : 0;
    }
}

int64_t pace_list_len(PaceList* list) {
    if (!list) return 0;
    return (int64_t)list->length;
}

void pace_list_clear(PaceList* list) {
    if (!list) return;
    if (list->elem_deinit) {
        for (size_t i = 0; i < list->length; i++) {
            if (list->data[i]) {
                list->elem_deinit(list->data[i]);
            }
        }
    }
    list->length = 0;
}

void pace_list_insert(PaceList* list, int64_t index, void* val) {
    if (!list) return;
    if (index < 0 || (size_t)index > list->length) {
        pace_panic("List insert index out of bounds");
    }
    if (list->length >= list->capacity) {
        pace_list_grow(list);
    }
    for (size_t i = list->length; i > (size_t)index; i--) {
        list->data[i] = list->data[i - 1];
        if (list->opt_present) {
            list->opt_present[i] = list->opt_present[i - 1];
        }
    }
    if (list->elem_deinit && val) {
        pace_retain(val);
    }
    list->data[(size_t)index] = val;
    if (list->opt_present) {
        list->opt_present[(size_t)index] = 1;
    }
    list->length++;
}

void pace_list_insert_opt(PaceList* list, int64_t index, int has_val, void* val) {
    if (!list) return;
    if (index < 0 || (size_t)index > list->length) {
        pace_panic("List insert index out of bounds");
    }
    if (list->length >= list->capacity) {
        pace_list_grow(list);
    }
    if (!has_val && !list->opt_present) {
        pace_list_ensure_opt_present(list);
    }
    for (size_t i = list->length; i > (size_t)index; i--) {
        list->data[i] = list->data[i - 1];
        if (list->opt_present) {
            list->opt_present[i] = list->opt_present[i - 1];
        }
    }
    list->data[(size_t)index] = has_val ? val : NULL;
    if (list->opt_present) {
        list->opt_present[(size_t)index] = has_val ? 1 : 0;
    }
    list->length++;
}

void* pace_list_remove_at(PaceList* list, int64_t index) {
    if (!list) return NULL;
    if (index < 0 || (size_t)index >= list->length) {
        pace_panic("List removeAt index out of bounds");
    }
    void* removed = list->data[(size_t)index];
    for (size_t i = (size_t)index; i + 1 < list->length; i++) {
        list->data[i] = list->data[i + 1];
        if (list->opt_present) {
            list->opt_present[i] = list->opt_present[i + 1];
        }
    }
    list->length--;
    return removed;
}

void* pace_list_remove_at_opt(PaceList* list, int64_t index, int* has_val) {
    if (!list) {
        if (has_val) *has_val = 0;
        return NULL;
    }
    if (index < 0 || (size_t)index >= list->length) {
        pace_panic("List removeAt index out of bounds");
    }
    size_t idx = (size_t)index;
    void* removed = list->data[idx];
    if (has_val) *has_val = list->opt_present ? list->opt_present[idx] : 1;
    for (size_t i = idx; i + 1 < list->length; i++) {
        list->data[i] = list->data[i + 1];
        if (list->opt_present) {
            list->opt_present[i] = list->opt_present[i + 1];
        }
    }
    list->length--;
    return removed;
}

int64_t pace_list_index_of_int(PaceList* list, int64_t val) {
    if (!list) return -1;
    for (size_t i = 0; i < list->length; i++) {
        if ((int64_t)(intptr_t)list->data[i] == val) return (int64_t)i;
    }
    return -1;
}

int64_t pace_list_index_of_float(PaceList* list, double val) {
    if (!list) return -1;
    for (size_t i = 0; i < list->length; i++) {
        double elem = 0.0;
        uintptr_t u = (uintptr_t)list->data[i];
        memcpy(&elem, &u, sizeof(double));
        if (elem == val) return (int64_t)i;
    }
    return -1;
}

int64_t pace_list_index_of_str(PaceList* list, struct PaceString* val) {
    if (!list) return -1;
    for (size_t i = 0; i < list->length; i++) {
        if (pace_string_equals((struct PaceString*)list->data[i], val)) return (int64_t)i;
    }
    return -1;
}

int64_t pace_list_index_of_ptr(PaceList* list, void* val) {
    if (!list) return -1;
    for (size_t i = 0; i < list->length; i++) {
        if (list->data[i] == val) return (int64_t)i;
    }
    return -1;
}

int pace_list_contains_int(PaceList* list, int64_t val) {
    return pace_list_index_of_int(list, val) >= 0;
}

int pace_list_contains_float(PaceList* list, double val) {
    return pace_list_index_of_float(list, val) >= 0;
}

int pace_list_contains_str(PaceList* list, struct PaceString* val) {
    return pace_list_index_of_str(list, val) >= 0;
}

int pace_list_contains_ptr(PaceList* list, void* val) {
    return pace_list_index_of_ptr(list, val) >= 0;
}

int64_t pace_list_index_of_opt_int(PaceList* list, int has_val, int64_t val) {
    if (!list) return -1;
    for (size_t i = 0; i < list->length; i++) {
        int elem_has = list->opt_present ? list->opt_present[i] : 1;
        if (!has_val) {
            if (!elem_has) return (int64_t)i;
        } else if (elem_has && (int64_t)(intptr_t)list->data[i] == val) {
            return (int64_t)i;
        }
    }
    return -1;
}

int64_t pace_list_index_of_opt_float(PaceList* list, int has_val, double val) {
    if (!list) return -1;
    for (size_t i = 0; i < list->length; i++) {
        int elem_has = list->opt_present ? list->opt_present[i] : 1;
        if (!has_val) {
            if (!elem_has) return (int64_t)i;
        } else if (elem_has) {
            double elem = 0.0;
            uintptr_t u = (uintptr_t)list->data[i];
            memcpy(&elem, &u, sizeof(double));
            if (elem == val) return (int64_t)i;
        }
    }
    return -1;
}

int pace_list_contains_opt_int(PaceList* list, int has_val, int64_t val) {
    return pace_list_index_of_opt_int(list, has_val, val) >= 0;
}

int pace_list_contains_opt_float(PaceList* list, int has_val, double val) {
    return pace_list_index_of_opt_float(list, has_val, val) >= 0;
}

PaceList* pace_list_slice(PaceList* list, int64_t start, int64_t end) {
    if (!list) return pace_list_new(4, NULL);
    int64_t len = (int64_t)list->length;
    if (start < 0) start = 0;
    if (end > len) end = len;
    if (end < start) end = start;
    size_t count = (size_t)(end - start);
    PaceList* out = pace_list_new(count < 4 ? 4 : count, list->elem_deinit);
    if (list->opt_present) {
        for (size_t i = (size_t)start; i < (size_t)end; i++) {
            pace_list_push_opt(out, list->opt_present[i], list->data[i]);
        }
    } else {
        for (size_t i = (size_t)start; i < (size_t)end; i++) {
            pace_list_push(out, list->data[i]);
        }
    }
    return out;
}

PaceList* pace_list_reversed(PaceList* list) {
    if (!list) return pace_list_new(4, NULL);
    PaceList* out = pace_list_new(list->length < 4 ? 4 : list->length, list->elem_deinit);
    if (list->opt_present) {
        for (size_t i = list->length; i > 0; i--) {
            pace_list_push_opt(out, list->opt_present[i - 1], list->data[i - 1]);
        }
    } else {
        for (size_t i = list->length; i > 0; i--) {
            pace_list_push(out, list->data[i - 1]);
        }
    }
    return out;
}

struct PaceString* pace_list_join(PaceList* list, struct PaceString* sep) {
    if (!list || list->length == 0) return pace_string_new("");
    size_t sep_len = sep ? sep->length : 0;
    size_t total = 0;
    for (size_t i = 0; i < list->length; i++) {
        struct PaceString* s = (struct PaceString*)list->data[i];
        if (s) total += s->length;
        if (i + 1 < list->length) total += sep_len;
    }
    struct PaceString* res = pace_string_alloc(total);
    char* buf = res->data;
    size_t pos = 0;
    for (size_t i = 0; i < list->length; i++) {
        struct PaceString* s = (struct PaceString*)list->data[i];
        if (s && s->length > 0) {
            memcpy(buf + pos, s->data, s->length);
            pos += s->length;
        }
        if (i + 1 < list->length && sep && sep_len > 0) {
            memcpy(buf + pos, sep->data, sep_len);
            pos += sep_len;
        }
    }
    buf[pos] = '\0';
    return res;
}

void pace_list_reverse(PaceList* list) {
    if (!list || list->length <= 1) return;
    size_t i = 0;
    size_t j = list->length - 1;
    while (i < j) {
        void* tmp = list->data[i];
        list->data[i] = list->data[j];
        list->data[j] = tmp;
        if (list->opt_present) {
            uint8_t tmpp = list->opt_present[i];
            list->opt_present[i] = list->opt_present[j];
            list->opt_present[j] = tmpp;
        }
        i++;
        j--;
    }
}

static int pace_cmp_int(const void* a, const void* b) {
    int64_t va = (int64_t)(intptr_t)(*(void* const*)a);
    int64_t vb = (int64_t)(intptr_t)(*(void* const*)b);
    return (va > vb) - (va < vb);
}

static int pace_cmp_float(const void* a, const void* b) {
    double da = 0.0;
    double db = 0.0;
    uintptr_t ua = (uintptr_t)(*(void* const*)a);
    uintptr_t ub = (uintptr_t)(*(void* const*)b);
    memcpy(&da, &ua, sizeof(double));
    memcpy(&db, &ub, sizeof(double));
    return (da > db) - (da < db);
}

static int pace_cmp_str(const void* a, const void* b) {
    struct PaceString* sa = (struct PaceString*)(*(void* const*)a);
    struct PaceString* sb = (struct PaceString*)(*(void* const*)b);
    const char* pa = (sa && sa->data) ? sa->data : "";
    const char* pb = (sb && sb->data) ? sb->data : "";
    return strcmp(pa, pb);
}

void pace_list_sort_int(PaceList* list) {
    if (!list || list->length <= 1) return;
    qsort(list->data, list->length, sizeof(void*), pace_cmp_int);
}

void pace_list_sort_float(PaceList* list) {
    if (!list || list->length <= 1) return;
    qsort(list->data, list->length, sizeof(void*), pace_cmp_float);
}

void pace_list_sort_str(PaceList* list) {
    if (!list || list->length <= 1) return;
    qsort(list->data, list->length, sizeof(void*), pace_cmp_str);
}

void pace_list_sort_opt_int(PaceList* list) {
    if (!list || list->length <= 1) return;
    if (!list->opt_present) {
        pace_list_sort_int(list);
        return;
    }
    for (size_t i = 1; i < list->length; i++) {
        uint8_t hp = list->opt_present[i];
        void* dp = list->data[i];
        int64_t vp = (int64_t)(intptr_t)dp;
        size_t j = i;
        while (j > 0) {
            uint8_t hj = list->opt_present[j - 1];
            if (!hj && hp) break;
            if (!hp && hj) {
                list->opt_present[j] = hj;
                list->data[j] = list->data[j - 1];
                j--;
                continue;
            }
            if (hp && hj && (int64_t)(intptr_t)list->data[j - 1] > vp) {
                list->opt_present[j] = hj;
                list->data[j] = list->data[j - 1];
                j--;
                continue;
            }
            break;
        }
        list->opt_present[j] = hp;
        list->data[j] = dp;
    }
}

void pace_list_sort_opt_float(PaceList* list) {
    if (!list || list->length <= 1) return;
    if (!list->opt_present) {
        pace_list_sort_float(list);
        return;
    }
    for (size_t i = 1; i < list->length; i++) {
        uint8_t hp = list->opt_present[i];
        void* dp = list->data[i];
        double vp = 0.0;
        uintptr_t up = (uintptr_t)dp;
        memcpy(&vp, &up, sizeof(double));
        size_t j = i;
        while (j > 0) {
            uint8_t hj = list->opt_present[j - 1];
            if (!hj && hp) break;
            if (!hp && hj) {
                list->opt_present[j] = hj;
                list->data[j] = list->data[j - 1];
                j--;
                continue;
            }
            if (hp && hj) {
                double vj = 0.0;
                uintptr_t uj = (uintptr_t)list->data[j - 1];
                memcpy(&vj, &uj, sizeof(double));
                if (vj > vp) {
                    list->opt_present[j] = hj;
                    list->data[j] = list->data[j - 1];
                    j--;
                    continue;
                }
            }
            break;
        }
        list->opt_present[j] = hp;
        list->data[j] = dp;
    }
}

PaceList* pace_list_clone(PaceList* list) {
    if (!list || list->length == 0) return pace_list_new(0, list ? list->elem_deinit : NULL);
    PaceList* out = pace_list_new(list->length, list->elem_deinit);
    if (!list->opt_present && !list->elem_deinit) {
        memcpy(out->data, list->data, list->length * sizeof(void*));
        out->length = list->length;
        return out;
    }
    if (list->opt_present) {
        for (size_t i = 0; i < list->length; i++) {
            pace_list_push_opt(out, list->opt_present[i], list->data[i]);
        }
    } else {
        for (size_t i = 0; i < list->length; i++) {
            void* val = list->data[i];
            if (val) pace_retain_fast(val);
            out->data[i] = val;
        }
        out->length = list->length;
    }
    return out;
}

PaceList* pace_list_concat(PaceList* a, PaceList* b) {
    size_t len_a = a ? a->length : 0;
    size_t len_b = b ? b->length : 0;
    void (*deinit)(void*) = a ? a->elem_deinit : (b ? b->elem_deinit : NULL);
    size_t total = len_a + len_b;
    if (total == 0) return pace_list_new(0, deinit);
    PaceList* out = pace_list_new(total, deinit);
    if (!((a && a->opt_present) || (b && b->opt_present)) && !deinit) {
        if (len_a > 0) memcpy(out->data, a->data, len_a * sizeof(void*));
        if (len_b > 0) memcpy(out->data + len_a, b->data, len_b * sizeof(void*));
        out->length = total;
        return out;
    }
    if ((a && a->opt_present) || (b && b->opt_present)) {
        for (size_t i = 0; i < len_a; i++) {
            pace_list_push_opt(out, a->opt_present ? a->opt_present[i] : 1, a->data[i]);
        }
        for (size_t i = 0; i < len_b; i++) {
            pace_list_push_opt(out, b->opt_present ? b->opt_present[i] : 1, b->data[i]);
        }
    } else {
        for (size_t i = 0; i < len_a; i++) {
            void* val = a->data[i];
            if (val) pace_retain_fast(val);
            out->data[i] = val;
        }
        for (size_t i = 0; i < len_b; i++) {
            void* val = b->data[i];
            if (val) pace_retain_fast(val);
            out->data[len_a + i] = val;
        }
        out->length = total;
    }
    return out;
}

PaceList* pace_list_take(PaceList* list, int64_t n) {
    if (!list || n <= 0) return pace_list_new(4, list ? list->elem_deinit : NULL);
    size_t count = (size_t)n < list->length ? (size_t)n : list->length;
    PaceList* out = pace_list_new(count < 4 ? 4 : count, list->elem_deinit);
    for (size_t i = 0; i < count; i++) {
        pace_list_push(out, list->data[i]);
    }
    return out;
}

PaceList* pace_list_skip(PaceList* list, int64_t n) {
    if (!list) return pace_list_new(4, NULL);
    size_t start = (n <= 0) ? 0 : ((size_t)n < list->length ? (size_t)n : list->length);
    size_t rem = list->length - start;
    PaceList* out = pace_list_new(rem < 4 ? 4 : rem, list->elem_deinit);
    for (size_t i = start; i < list->length; i++) {
        pace_list_push(out, list->data[i]);
    }
    return out;
}

PaceList* pace_list_chunk(PaceList* list, int64_t size) {
    PaceList* out = pace_list_new(4, pace_release);
    if (!list || list->length == 0 || size <= 0) return out;
    size_t step = (size_t)size;
    for (size_t i = 0; i < list->length; i += step) {
        size_t end = i + step < list->length ? i + step : list->length;
        PaceList* chunk = pace_list_new(end - i, list->elem_deinit);
        for (size_t j = i; j < end; j++) {
            pace_list_push(chunk, list->data[j]);
        }
        pace_list_push(out, chunk);
        pace_release(chunk);
    }
    return out;
}

int64_t pace_list_last_index_of_int(PaceList* list, int64_t val) {
    if (!list) return -1;
    for (size_t i = list->length; i > 0; i--) {
        if ((int64_t)(intptr_t)list->data[i - 1] == val) return (int64_t)(i - 1);
    }
    return -1;
}

static inline double pace_list_unbox_float(void* p) {
    double elem = 0.0;
    uintptr_t u = (uintptr_t)p;
    memcpy(&elem, &u, sizeof(double));
    return elem;
}

int64_t pace_list_last_index_of_float(PaceList* list, double val) {
    if (!list) return -1;
    for (size_t i = list->length; i > 0; i--) {
        if (pace_list_unbox_float(list->data[i - 1]) == val) return (int64_t)(i - 1);
    }
    return -1;
}

int64_t pace_list_last_index_of_str(PaceList* list, struct PaceString* val) {
    if (!list) return -1;
    for (size_t i = list->length; i > 0; i--) {
        if (pace_string_equals((struct PaceString*)list->data[i - 1], val)) return (int64_t)(i - 1);
    }
    return -1;
}

int64_t pace_list_sum_int(PaceList* list) {
    if (!list) return 0;
    int64_t acc = 0;
    for (size_t i = 0; i < list->length; i++) {
        acc += (int64_t)(intptr_t)list->data[i];
    }
    return acc;
}

double pace_list_sum_float(PaceList* list) {
    if (!list) return 0.0;
    double acc = 0.0;
    for (size_t i = 0; i < list->length; i++) {
        acc += pace_list_unbox_float(list->data[i]);
    }
    return acc;
}

int64_t pace_list_min_int(PaceList* list) {
    if (!list || list->length == 0) return 0;
    int64_t best = (int64_t)(intptr_t)list->data[0];
    for (size_t i = 1; i < list->length; i++) {
        int64_t v = (int64_t)(intptr_t)list->data[i];
        if (v < best) best = v;
    }
    return best;
}

int64_t pace_list_max_int(PaceList* list) {
    if (!list || list->length == 0) return 0;
    int64_t best = (int64_t)(intptr_t)list->data[0];
    for (size_t i = 1; i < list->length; i++) {
        int64_t v = (int64_t)(intptr_t)list->data[i];
        if (v > best) best = v;
    }
    return best;
}

double pace_list_min_float(PaceList* list) {
    if (!list || list->length == 0) return 0.0;
    double best = pace_list_unbox_float(list->data[0]);
    for (size_t i = 1; i < list->length; i++) {
        double v = pace_list_unbox_float(list->data[i]);
        if (v < best) best = v;
    }
    return best;
}

double pace_list_max_float(PaceList* list) {
    if (!list || list->length == 0) return 0.0;
    double best = pace_list_unbox_float(list->data[0]);
    for (size_t i = 1; i < list->length; i++) {
        double v = pace_list_unbox_float(list->data[i]);
        if (v > best) best = v;
    }
    return best;
}

struct PaceString* pace_list_min_str(PaceList* list) {
    if (!list || list->length == 0) return NULL;
    struct PaceString* best = (struct PaceString*)list->data[0];
    for (size_t i = 1; i < list->length; i++) {
        struct PaceString* v = (struct PaceString*)list->data[i];
        const char* pv = (v && v->data) ? v->data : "";
        const char* pb = (best && best->data) ? best->data : "";
        if (strcmp(pv, pb) < 0) best = v;
    }
    if (best) pace_retain(best);
    return best;
}

struct PaceString* pace_list_max_str(PaceList* list) {
    if (!list || list->length == 0) return NULL;
    struct PaceString* best = (struct PaceString*)list->data[0];
    for (size_t i = 1; i < list->length; i++) {
        struct PaceString* v = (struct PaceString*)list->data[i];
        const char* pv = (v && v->data) ? v->data : "";
        const char* pb = (best && best->data) ? best->data : "";
        if (strcmp(pv, pb) > 0) best = v;
    }
    if (best) pace_retain(best);
    return best;
}

