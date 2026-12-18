#include "../pace_runtime.h"
#include <string.h>

typedef struct PaceBytes {
    uint8_t* data;
    size_t length;
    size_t capacity;
} PaceBytes;

static void pace_bytes_deinit(void* obj) {
    if (!obj) return;
    PaceBytes* b = (PaceBytes*)obj;
    if (b->data) {
        mi_free(b->data);
        b->data = NULL;
    }
}

static void pace_bytes_ensure_cap(PaceBytes* b, size_t needed) {
    if (needed <= b->capacity) return;
    size_t new_cap = b->capacity < 16 ? 16 : b->capacity * 2;
    while (new_cap < needed) {
        new_cap *= 2;
    }
    uint8_t* new_data = (uint8_t*)mi_realloc(b->data, new_cap);
    if (!new_data) pace_panic("Fatal error: out of memory in pace_bytes_ensure_cap");
    b->data = new_data;
    b->capacity = new_cap;
}

PaceBytes* pace_bytes_new(void) {
    PaceBytes* b = (PaceBytes*)pace_alloc(sizeof(PaceBytes), pace_bytes_deinit);
    b->capacity = 0;
    b->length = 0;
    b->data = NULL;
    return b;
}

PaceBytes* pace_bytes_alloc_buf(size_t cap) {
    if (cap == 0) return pace_bytes_new();
    PaceBytes* b = (PaceBytes*)pace_alloc(sizeof(PaceBytes), pace_bytes_deinit);
    b->capacity = cap;
    b->length = 0;
    b->data = (uint8_t*)mi_malloc(cap);
    if (!b->data) pace_panic("Fatal error: out of memory in pace_bytes_alloc_buf");
    return b;
}

uint8_t* pace_bytes_raw_mut(PaceBytes* b) {
    return b ? b->data : NULL;
}

void pace_bytes_set_len(PaceBytes* b, size_t len) {
    if (b && len <= b->capacity) {
        b->length = len;
    }
}

PaceBytes* pace_bytes_with_len(int64_t len) {
    if (len <= 0) return pace_bytes_new();
    size_t n = (size_t)len;
    PaceBytes* b = (PaceBytes*)pace_alloc(sizeof(PaceBytes), pace_bytes_deinit);
    b->capacity = n < 16 ? 16 : n;
    b->length = n;
    b->data = (uint8_t*)mi_calloc(1, b->capacity);
    if (!b->data) pace_panic("Fatal error: out of memory in pace_bytes_with_len");
    return b;
}

PaceBytes* pace_bytes_from_raw(const uint8_t* data, size_t len) {
    if (!data || len == 0) return pace_bytes_new();
    PaceBytes* b = (PaceBytes*)pace_alloc(sizeof(PaceBytes), pace_bytes_deinit);
    b->capacity = len < 16 ? 16 : len;
    b->length = len;
    b->data = (uint8_t*)mi_malloc(b->capacity);
    if (!b->data) pace_panic("Fatal error: out of memory in pace_bytes_from_raw");
    memcpy(b->data, data, len);
    return b;
}

PaceBytes* pace_bytes_from_string(struct PaceString* s) {
    if (!s || !s->data || s->length == 0) return pace_bytes_new();
    return pace_bytes_from_raw((const uint8_t*)s->data, s->length);
}

PaceBytes* pace_bytes_from_list(PaceList* list) {
    if (!list) return pace_bytes_new();
    int64_t n = pace_list_len(list);
    if (n <= 0) return pace_bytes_new();
    PaceBytes* b = (PaceBytes*)pace_alloc(sizeof(PaceBytes), pace_bytes_deinit);
    b->capacity = (size_t)n < 16 ? 16 : (size_t)n;
    b->length = (size_t)n;
    b->data = (uint8_t*)mi_malloc(b->capacity);
    if (!b->data) pace_panic("Fatal error: out of memory in pace_bytes_from_list");
    for (int64_t i = 0; i < n; i++) {
        b->data[i] = (uint8_t)((intptr_t)pace_list_get(list, i) & 0xFF);
    }
    return b;
}

struct PaceString* pace_bytes_to_string(PaceBytes* b) {
    if (!b || b->length == 0) return pace_string_new("");
    return pace_string_from_len((const char*)b->data, b->length);
}

PaceList* pace_bytes_to_list(PaceBytes* b) {
    if (!b || b->length == 0) return pace_list_new(4, NULL);
    PaceList* list = pace_list_new(b->length < 4 ? 4 : b->length, NULL);
    for (size_t i = 0; i < b->length; i++) {
        pace_list_push(list, (void*)(intptr_t)b->data[i]);
    }
    return list;
}

int64_t pace_bytes_len(PaceBytes* b) {
    if (!b) return 0;
    return (int64_t)b->length;
}

const uint8_t* pace_bytes_data(PaceBytes* b) {
    if (!b) return NULL;
    return b->data;
}

int64_t pace_bytes_get(PaceBytes* b, int64_t index) {
    if (!b) pace_panic("Bytes is null");
    if (index < 0 || (size_t)index >= b->length) {
        pace_panic("Bytes index out of bounds");
    }
    return (int64_t)b->data[(size_t)index];
}

void pace_bytes_set(PaceBytes* b, int64_t index, int64_t value) {
    if (!b) return;
    if (index < 0 || (size_t)index >= b->length) {
        pace_panic("Bytes index out of bounds");
    }
    b->data[(size_t)index] = (uint8_t)(value & 0xFF);
}

void pace_bytes_push(PaceBytes* b, int64_t value) {
    if (!b) return;
    pace_bytes_ensure_cap(b, b->length + 1);
    b->data[b->length++] = (uint8_t)(value & 0xFF);
}

void pace_bytes_append(PaceBytes* b, PaceBytes* other) {
    if (!b || !other || other->length == 0) return;
    size_t add_len = other->length;
    if (b == other) {
        pace_bytes_ensure_cap(b, b->length + add_len);
        memcpy(b->data + b->length, b->data, add_len);
        b->length += add_len;
        return;
    }
    pace_bytes_ensure_cap(b, b->length + add_len);
    memcpy(b->data + b->length, other->data, add_len);
    b->length += add_len;
}

PaceBytes* pace_bytes_slice(PaceBytes* b, int64_t start, int64_t end) {
    if (!b || b->length == 0) return pace_bytes_new();
    int64_t len = (int64_t)b->length;
    if (start < 0) start = 0;
    if (end > len) end = len;
    if (start >= end) return pace_bytes_new();
    return pace_bytes_from_raw(b->data + start, (size_t)(end - start));
}

PaceBytes* pace_bytes_concat(PaceBytes* a, PaceBytes* b) {
    size_t la = a ? a->length : 0;
    size_t lb = b ? b->length : 0;
    if (la + lb == 0) return pace_bytes_new();
    PaceBytes* out = (PaceBytes*)pace_alloc(sizeof(PaceBytes), pace_bytes_deinit);
    out->capacity = (la + lb) < 16 ? 16 : (la + lb);
    out->length = la + lb;
    out->data = (uint8_t*)mi_malloc(out->capacity);
    if (!out->data) pace_panic("Fatal error: out of memory in pace_bytes_concat");
    if (la > 0) memcpy(out->data, a->data, la);
    if (lb > 0) memcpy(out->data + la, b->data, lb);
    return out;
}

void pace_bytes_clear(PaceBytes* b) {
    if (!b) return;
    b->length = 0;
}

int64_t pace_bytes_eq(PaceBytes* a, PaceBytes* b) {
    if (a == b) return 1;
    if (!a || !b) return 0;
    if (a->length != b->length) return 0;
    if (a->length == 0) return 1;
    return memcmp(a->data, b->data, a->length) == 0 ? 1 : 0;
}
