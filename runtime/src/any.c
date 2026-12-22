#include "../pace_runtime.h"
#include <stdio.h>
#include <string.h>

static int pace_any_tag_has_ptr(uint32_t tag) {
    return tag == PACE_ANY_STRING ||
           tag == PACE_ANY_LIST ||
           tag == PACE_ANY_MAP ||
           tag == PACE_ANY_SET ||
           tag == PACE_ANY_STRING_BUILDER ||
           tag == PACE_ANY_BYTES ||
           tag == PACE_ANY_CLOSURE ||
           tag == PACE_ANY_CLASS ||
           tag == PACE_ANY_STRUCT ||
           tag == PACE_ANY_ENUM ||
           tag == PACE_ANY_ACTOR;
}

void pace_any_deinit(void* ptr) {
    PaceAny* a = (PaceAny*)ptr;
    if (a && pace_any_tag_has_ptr(a->tag) && a->data.ptr) {
        pace_release(a->data.ptr);
        a->data.ptr = NULL;
    }
}

PaceAny* pace_any_from_unit(void) {
    PaceAny* a = (PaceAny*)pace_alloc(sizeof(PaceAny), pace_any_deinit);
    a->tag = PACE_ANY_UNIT;
    a->type_id = 0;
    a->data.i = 0;
    return a;
}

PaceAny* pace_any_from_int(long long v) {
    PaceAny* a = (PaceAny*)pace_alloc(sizeof(PaceAny), pace_any_deinit);
    a->tag = PACE_ANY_INT;
    a->type_id = 0;
    a->data.i = v;
    return a;
}

PaceAny* pace_any_from_float(double v) {
    PaceAny* a = (PaceAny*)pace_alloc(sizeof(PaceAny), pace_any_deinit);
    a->tag = PACE_ANY_FLOAT;
    a->type_id = 0;
    a->data.f = v;
    return a;
}

PaceAny* pace_any_from_bool(long long v) {
    PaceAny* a = (PaceAny*)pace_alloc(sizeof(PaceAny), pace_any_deinit);
    a->tag = PACE_ANY_BOOL;
    a->type_id = 0;
    a->data.i = v ? 1 : 0;
    return a;
}

PaceAny* pace_any_from_rc(uint32_t tag, uint32_t type_id, void* ptr) {
    PaceAny* a = (PaceAny*)pace_alloc(sizeof(PaceAny), pace_any_deinit);
    a->tag = tag;
    a->type_id = type_id;
    a->data.ptr = ptr;
    if (ptr && pace_any_tag_has_ptr(tag)) {
        pace_retain(ptr);
    }
    return a;
}

PaceAny* pace_any_from_boxed(uint32_t tag, uint32_t type_id, void* boxed_ptr) {
    PaceAny* a = (PaceAny*)pace_alloc(sizeof(PaceAny), pace_any_deinit);
    a->tag = tag;
    a->type_id = type_id;
    a->data.ptr = boxed_ptr;
    return a;
}

long long pace_any_is(PaceAny* a, uint32_t tag, uint32_t type_id, int (*is_sub)(uint32_t, uint32_t)) {
    if (!a) return 0;
    if (a->tag != tag) return 0;
    if (tag == PACE_ANY_CLASS) {
        if (a->type_id == type_id) return 1;
        return is_sub ? (long long)is_sub(a->type_id, type_id) : 0;
    }
    if (tag == PACE_ANY_STRUCT || tag == PACE_ANY_ENUM || tag == PACE_ANY_ACTOR || tag == PACE_ANY_LIST || tag == PACE_ANY_MAP || tag == PACE_ANY_SET) {
        return a->type_id == type_id ? 1 : 0;
    }
    return 1;
}

int pace_any_try_int(PaceAny* a, long long* out) {
    if (!a || a->tag != PACE_ANY_INT) return 0;
    *out = a->data.i;
    return 1;
}

int pace_any_try_float(PaceAny* a, double* out) {
    if (!a || a->tag != PACE_ANY_FLOAT) return 0;
    *out = a->data.f;
    return 1;
}

int pace_any_try_bool(PaceAny* a, long long* out) {
    if (!a || a->tag != PACE_ANY_BOOL) return 0;
    *out = a->data.i;
    return 1;
}

void* pace_any_as_rc(PaceAny* a, uint32_t tag, uint32_t type_id, int (*is_sub)(uint32_t, uint32_t)) {
    if (!pace_any_is(a, tag, type_id, is_sub)) return NULL;
    if (a->data.ptr && pace_any_tag_has_ptr(tag)) {
        pace_retain(a->data.ptr);
    }
    return a->data.ptr;
}

long long pace_any_unbox_int(PaceAny* a) {
    if (!a || a->tag != PACE_ANY_INT) pace_panic("Any cast failed: expected int");
    return a->data.i;
}

double pace_any_unbox_float(PaceAny* a) {
    if (!a || a->tag != PACE_ANY_FLOAT) pace_panic("Any cast failed: expected float");
    return a->data.f;
}

long long pace_any_unbox_bool(PaceAny* a) {
    if (!a || a->tag != PACE_ANY_BOOL) pace_panic("Any cast failed: expected bool");
    return a->data.i;
}

void* pace_any_unbox_rc(PaceAny* a, uint32_t tag, uint32_t type_id, int (*is_sub)(uint32_t, uint32_t)) {
    if (!pace_any_is(a, tag, type_id, is_sub)) pace_panic("Any cast failed: unexpected runtime type");
    if (a->data.ptr && pace_any_tag_has_ptr(tag)) {
        pace_retain(a->data.ptr);
    }
    return a->data.ptr;
}

void* pace_any_unbox_boxed_ptr(PaceAny* a, uint32_t tag, uint32_t type_id) {
    if (!pace_any_is(a, tag, type_id, NULL) || !a->data.ptr) {
        pace_panic("Any cast failed: unexpected runtime value type");
    }
    return a->data.ptr;
}

#define PACE_ANY_EQ_MAX_DEPTH 64

static uint32_t pace_any_fnv_mix(uint32_t h, uint8_t b) {
    h ^= (uint32_t)b;
    return h * 16777619u;
}

static uint32_t pace_any_list_type_id(uint8_t elem_tag) {
    // Matches CGenerator::any_collection_type_id(Ty::List(elem)).
    uint32_t h = 2166136261u;
    h = pace_any_fnv_mix(h, 10);
    h = pace_any_fnv_mix(h, elem_tag);
    return h == 0 ? 1u : h;
}

static uint32_t pace_any_map_str_type_id(uint8_t val_tag) {
    // Matches CGenerator::any_collection_type_id(Ty::Map(Ty::String, val)).
    uint32_t h = 2166136261u;
    h = pace_any_fnv_mix(h, 11);
    h = pace_any_fnv_mix(h, 6);
    h = pace_any_fnv_mix(h, val_tag);
    return h == 0 ? 1u : h;
}

long long pace_any_eq_depth(PaceAny* a, PaceAny* b, int depth) {
    if (a == b) return 1;
    if (!a || !b) return 0;
    if (a->tag != b->tag || a->type_id != b->type_id) return 0;
    if (depth > PACE_ANY_EQ_MAX_DEPTH) return 0;
    switch (a->tag) {
        case PACE_ANY_UNIT:
            return 1;
        case PACE_ANY_INT:
        case PACE_ANY_BOOL:
            return a->data.i == b->data.i ? 1 : 0;
        case PACE_ANY_FLOAT:
            return a->data.f == b->data.f ? 1 : 0;
        case PACE_ANY_STRING:
            return pace_string_equals((struct PaceString*)a->data.ptr, (struct PaceString*)b->data.ptr);
        case PACE_ANY_BYTES:
            return pace_bytes_eq((PaceBytes*)a->data.ptr, (PaceBytes*)b->data.ptr);
        case PACE_ANY_LIST: {
            uint32_t tid = a->type_id;
            if (tid == pace_any_list_type_id(9)) {
                return pace_list_eq_any((PaceList*)a->data.ptr, (PaceList*)b->data.ptr, depth + 1);
            }
            if (tid == pace_any_list_type_id(3) || tid == pace_any_list_type_id(5)) {
                return pace_list_eq_kind((PaceList*)a->data.ptr, (PaceList*)b->data.ptr, 1);
            }
            if (tid == pace_any_list_type_id(4)) {
                return pace_list_eq_kind((PaceList*)a->data.ptr, (PaceList*)b->data.ptr, 2);
            }
            if (tid == pace_any_list_type_id(6)) {
                return pace_list_eq_kind((PaceList*)a->data.ptr, (PaceList*)b->data.ptr, 3);
            }
            if (tid == pace_any_list_type_id(16)) {
                return pace_list_eq_kind((PaceList*)a->data.ptr, (PaceList*)b->data.ptr, 4);
            }
            return a->data.ptr == b->data.ptr ? 1 : 0;
        }
        case PACE_ANY_MAP: {
            uint32_t tid = a->type_id;
            if (tid == pace_any_map_str_type_id(9)) {
                return pace_map_eq_any((PaceMap*)a->data.ptr, (PaceMap*)b->data.ptr, depth + 1);
            }
            if (tid == pace_any_map_str_type_id(3) || tid == pace_any_map_str_type_id(5)) {
                return pace_map_eq_kind((PaceMap*)a->data.ptr, (PaceMap*)b->data.ptr, 1);
            }
            if (tid == pace_any_map_str_type_id(4)) {
                return pace_map_eq_kind((PaceMap*)a->data.ptr, (PaceMap*)b->data.ptr, 2);
            }
            if (tid == pace_any_map_str_type_id(6)) {
                return pace_map_eq_kind((PaceMap*)a->data.ptr, (PaceMap*)b->data.ptr, 3);
            }
            if (tid == pace_any_map_str_type_id(16)) {
                return pace_map_eq_kind((PaceMap*)a->data.ptr, (PaceMap*)b->data.ptr, 4);
            }
            return a->data.ptr == b->data.ptr ? 1 : 0;
        }
        default:
            return a->data.ptr == b->data.ptr ? 1 : 0;
    }
}

long long pace_any_eq(PaceAny* a, PaceAny* b) {
    return pace_any_eq_depth(a, b, 0);
}

struct PaceString* pace_any_to_string(PaceAny* a) {
    if (!a) return pace_string_new("null");
    switch (a->tag) {
        case PACE_ANY_UNIT:
            return pace_string_new("()");
        case PACE_ANY_INT: {
            char buf[32];
            snprintf(buf, sizeof(buf), "%lld", a->data.i);
            return pace_string_new(buf);
        }
        case PACE_ANY_FLOAT: {
            char buf[64];
            snprintf(buf, sizeof(buf), "%g", a->data.f);
            return pace_string_new(buf);
        }
        case PACE_ANY_BOOL:
            return pace_string_new(a->data.i ? "true" : "false");
        case PACE_ANY_STRING:
            if (a->data.ptr) {
                pace_retain(a->data.ptr);
                return (struct PaceString*)a->data.ptr;
            }
            return pace_string_new("");
        default: {
            char buf[64];
            snprintf(buf, sizeof(buf), "<Any#%u>", a->tag);
            return pace_string_new(buf);
        }
    }
}
