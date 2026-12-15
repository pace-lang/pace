#include <ctype.h>
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../pace_runtime.h"

static struct PaceString* pace_string_from_slice(const char* src, size_t len) {
    return pace_string_from_len(src, len);
}

static size_t pace_utf8_char_len(const char* data, size_t byte_len, size_t offset) {
    if (offset >= byte_len) return 0;
    unsigned char c = (unsigned char)data[offset];
    size_t char_len = 1;
    if ((c & 0x80) == 0) char_len = 1;
    else if ((c & 0xE0) == 0xC0) char_len = 2;
    else if ((c & 0xF0) == 0xE0) char_len = 3;
    else if ((c & 0xF8) == 0xF0) char_len = 4;
    if (offset + char_len > byte_len) char_len = byte_len - offset;
    return char_len;
}

static size_t pace_utf8_count_range(const char* data, size_t byte_len) {
    size_t i = 0;
    size_t count = 0;
    while (i < byte_len) {
        while (i + sizeof(uint64_t) <= byte_len) {
            uint64_t w;
            memcpy(&w, data + i, sizeof(uint64_t));
            if ((w & UINT64_C(0x8080808080808080)) != 0) break;
            i += sizeof(uint64_t);
            count += 8;
        }
        if (i >= byte_len) break;
        size_t cl = pace_utf8_char_len(data, byte_len, i);
        if (cl == 0) break;
        i += cl;
        count++;
    }
    return count;
}

static size_t pace_utf8_byte_offset(const char* data, size_t byte_len, int64_t cp_index) {
    if (cp_index <= 0) return 0;
    size_t i = 0;
    int64_t count = 0;
    while (i < byte_len && count < cp_index) {
        while (count + 8 <= cp_index && i + sizeof(uint64_t) <= byte_len) {
            uint64_t w;
            memcpy(&w, data + i, sizeof(uint64_t));
            if ((w & UINT64_C(0x8080808080808080)) != 0) break;
            i += sizeof(uint64_t);
            count += 8;
        }
        if (i >= byte_len || count >= cp_index) break;
        size_t cl = pace_utf8_char_len(data, byte_len, i);
        if (cl == 0) break;
        i += cl;
        count++;
    }
    return i;
}

int64_t pace_string_len(struct PaceString* s) {
    if (!s || !s->data) return 0;
    return (int64_t)pace_utf8_count_range(s->data, s->length);
}

int64_t pace_string_index_of(struct PaceString* s, struct PaceString* sub) {
    if (!s || !sub || !s->data || !sub->data) return -1;
    if (sub->length == 0) return 0;
    if (sub->length > s->length) return -1;
    unsigned char first = (unsigned char)sub->data[0];
    if (sub->length == 1) {
        const char* hit = (const char*)memchr(s->data, first, s->length);
        if (!hit) return -1;
        return (int64_t)pace_utf8_count_range(s->data, (size_t)(hit - s->data));
    }
    const char* cur = s->data;
    const char* last = s->data + (s->length - sub->length);
    while (cur <= last) {
        const char* hit = (const char*)memchr(cur, first, (size_t)(last - cur + 1));
        if (!hit) return -1;
        if (memcmp(hit + 1, sub->data + 1, sub->length - 1) == 0) {
            return (int64_t)pace_utf8_count_range(s->data, (size_t)(hit - s->data));
        }
        cur = hit + 1;
    }
    return -1;
}

int64_t pace_string_index_of_from(struct PaceString* s, struct PaceString* sub, int64_t from_byte) {
    if (!s || !sub || !s->data || !sub->data) return -1;
    if (from_byte < 0) from_byte = 0;
    size_t start = (size_t)from_byte;
    if (start > s->length) return -1;
    if (sub->length == 0) return (int64_t)start;
    if (sub->length > s->length - start) return -1;
    unsigned char first = (unsigned char)sub->data[0];
    if (sub->length == 1) {
        const char* hit = (const char*)memchr(s->data + start, first, s->length - start);
        return hit ? (int64_t)(hit - s->data) : -1;
    }
    const char* cur = s->data + start;
    const char* last = s->data + (s->length - sub->length);
    while (cur <= last) {
        const char* hit = (const char*)memchr(cur, first, (size_t)(last - cur + 1));
        if (!hit) return -1;
        if (memcmp(hit + 1, sub->data + 1, sub->length - 1) == 0) {
            return (int64_t)(hit - s->data);
        }
        cur = hit + 1;
    }
    return -1;
}

int pace_string_contains(struct PaceString* s, struct PaceString* sub) {
    return pace_string_index_of(s, sub) >= 0;
}

int pace_string_starts_with(struct PaceString* s, struct PaceString* prefix) {
    if (!s || !prefix) return 0;
    if (prefix->length > s->length) return 0;
    return memcmp(s->data, prefix->data, prefix->length) == 0;
}

int pace_string_starts_with_at(struct PaceString* s, struct PaceString* prefix, int64_t at_byte) {
    if (!s || !prefix || !s->data || !prefix->data) return 0;
    if (at_byte < 0) return 0;
    size_t off = (size_t)at_byte;
    if (off > s->length || prefix->length > s->length - off) return 0;
    return memcmp(s->data + off, prefix->data, prefix->length) == 0;
}

int pace_string_ends_with(struct PaceString* s, struct PaceString* suffix) {
    if (!s || !suffix) return 0;
    if (suffix->length > s->length) return 0;
    return memcmp(s->data + (s->length - suffix->length), suffix->data, suffix->length) == 0;
}

struct PaceString* pace_string_trim(struct PaceString* s) {
    if (!s || s->length == 0) return pace_string_new("");
    size_t start = 0;
    while (start < s->length && isspace((unsigned char)s->data[start])) start++;
    size_t end = s->length;
    while (end > start && isspace((unsigned char)s->data[end - 1])) end--;
    return pace_string_from_slice(s->data + start, end - start);
}

struct PaceString* pace_string_slice(struct PaceString* s, int64_t start, int64_t end) {
    if (!s || !s->data || s->length == 0) return pace_string_from_len(NULL, 0);
    if (start < 0) start = 0;
    if (end <= start) return pace_string_from_len(NULL, 0);
    if (start == 0 && (size_t)end >= s->length) {
        pace_retain(s);
        return s;
    }
    size_t byte_start = pace_utf8_byte_offset(s->data, s->length, start);
    if (byte_start >= s->length) return pace_string_from_len(NULL, 0);
    size_t byte_end = byte_start + pace_utf8_byte_offset(s->data + byte_start, s->length - byte_start, end - start);
    if (byte_end <= byte_start) return pace_string_from_len(NULL, 0);
    if (byte_start == 0 && byte_end == s->length) {
        pace_retain(s);
        return s;
    }
    return pace_string_from_slice(s->data + byte_start, byte_end - byte_start);
}

struct PaceString* pace_string_slice_bytes(struct PaceString* s, int64_t start, int64_t end) {
    if (!s || !s->data || s->length == 0) return pace_string_from_len(NULL, 0);
    if (start < 0) start = 0;
    if (end <= start) return pace_string_from_len(NULL, 0);
    size_t byte_start = (size_t)start;
    if (byte_start >= s->length) return pace_string_from_len(NULL, 0);
    size_t byte_end = (size_t)end;
    if (byte_end > s->length) byte_end = s->length;
    if (byte_end <= byte_start) return pace_string_from_len(NULL, 0);
    if (byte_start == 0 && byte_end == s->length) {
        pace_retain(s);
        return s;
    }
    return pace_string_from_slice(s->data + byte_start, byte_end - byte_start);
}

struct PaceString* pace_string_to_lower(struct PaceString* s) {
    if (!s) return pace_string_new("");
    struct PaceString* res = pace_string_alloc(s->length);
    for (size_t i = 0; i < s->length; i++) {
        res->data[i] = (char)tolower((unsigned char)s->data[i]);
    }
    return res;
}

struct PaceString* pace_string_to_upper(struct PaceString* s) {
    if (!s) return pace_string_new("");
    struct PaceString* res = pace_string_alloc(s->length);
    for (size_t i = 0; i < s->length; i++) {
        res->data[i] = (char)toupper((unsigned char)s->data[i]);
    }
    return res;
}

static const char* pace_memmem(const char* haystack, size_t hlen, const char* needle, size_t nlen) {
    if (nlen == 0) return haystack;
    if (!haystack || !needle || hlen < nlen) return NULL;
    size_t limit = hlen - nlen;
    for (size_t i = 0; i <= limit; i++) {
        if (haystack[i] == needle[0] && memcmp(haystack + i, needle, nlen) == 0) {
            return haystack + i;
        }
    }
    return NULL;
}

struct PaceString* pace_string_replace(struct PaceString* s, struct PaceString* from, struct PaceString* to) {
    if (!s) return pace_string_new("");
    if (!from || from->length == 0 || !to) return pace_string_from_slice(s->data, s->length);

    size_t count = 0;
    const char* end = s->data + s->length;
    const char* p = s->data;
    while (p < end) {
        const char* hit = pace_memmem(p, (size_t)(end - p), from->data, from->length);
        if (!hit) break;
        count++;
        p = hit + from->length;
    }
    if (count == 0) return pace_string_from_slice(s->data, s->length);

    size_t removed = count * from->length;
    if (to->length > 0 && count > (SIZE_MAX - 1) / to->length) {
        pace_panic("String replace length overflow");
    }
    size_t added = count * to->length;
    size_t base = s->length - removed;
    if (added > SIZE_MAX - 1 - base) {
        pace_panic("String replace length overflow");
    }
    size_t new_len = base + added;
    struct PaceString* res = pace_string_alloc(new_len);

    char* dst = res->data;
    p = s->data;
    while (p < end) {
        const char* hit = pace_memmem(p, (size_t)(end - p), from->data, from->length);
        if (!hit) break;
        size_t chunk = (size_t)(hit - p);
        if (chunk > 0) {
            memcpy(dst, p, chunk);
            dst += chunk;
        }
        if (to->length > 0) {
            memcpy(dst, to->data, to->length);
            dst += to->length;
        }
        p = hit + from->length;
    }
    size_t tail = (size_t)(end - p);
    if (tail > 0) {
        memcpy(dst, p, tail);
    }
    dst[tail] = '\0';

    return res;
}

PaceList* pace_string_split(struct PaceString* s, struct PaceString* delim) {
    PaceList* out = pace_list_new(8, pace_release);
    if (!s) return out;
    if (!delim || delim->length == 0) {
        size_t i = 0;
        while (i < s->length) {
            size_t char_len = pace_utf8_char_len(s->data, s->length, i);
            if (char_len == 0) break;
            struct PaceString* ch = pace_string_from_slice(s->data + i, char_len);
            pace_list_push(out, ch);
            pace_release(ch);
            i += char_len;
        }
        return out;
    }
    const char* end = s->data + s->length;
    const char* p = s->data;
    while (p <= end) {
        const char* hit = pace_memmem(p, (size_t)(end - p), delim->data, delim->length);
        if (!hit) break;
        struct PaceString* part = pace_string_from_slice(p, (size_t)(hit - p));
        pace_list_push(out, part);
        pace_release(part);
        p = hit + delim->length;
    }
    struct PaceString* tail = pace_string_from_slice(p, (size_t)(end - p));
    pace_list_push(out, tail);
    pace_release(tail);
    return out;
}
// ---------------------------------------------------------
// PaceStringBuilder Implementation
// ---------------------------------------------------------

// PaceStringBuilder is defined in pace_runtime.h

static void pace_sb_deinit(void* obj) {
    if (!obj) return;
    PaceStringBuilder* sb = (PaceStringBuilder*)obj;
    if (sb->buf && sb->owns_buf) {
        mi_free(sb->buf);
        sb->buf = NULL;
    }
}

static inline void pace_sb_ensure(PaceStringBuilder* sb, size_t needed) {
    if (needed <= sb->capacity) return;
    size_t new_cap = sb->capacity > 0 ? sb->capacity * 2 : 64;
    while (new_cap < needed) new_cap *= 2;
    char* new_buf;
    if (sb->owns_buf) {
        new_buf = (char*)mi_realloc(sb->buf, new_cap);
    } else {
        new_buf = (char*)mi_malloc(new_cap);
        if (new_buf && sb->length > 0) {
            memcpy(new_buf, sb->buf, sb->length);
        }
        sb->owns_buf = 1;
    }
    if (!new_buf) pace_panic("Fatal error: out of memory in pace_sb_ensure");
    sb->buf = new_buf;
    sb->capacity = new_cap;
}

PaceStringBuilder* pace_sb_new(void) {
    PaceStringBuilder* sb = (PaceStringBuilder*)pace_alloc(sizeof(PaceStringBuilder), pace_sb_deinit);
    sb->capacity = 64;
    sb->length = 0;
    sb->owns_buf = 1;
    sb->buf = (char*)mi_malloc(sb->capacity);
    if (!sb->buf) pace_panic("Fatal error: out of memory in pace_sb_new");
    sb->buf[0] = '\0';
    return sb;
}

void pace_sb_init_stack(PaceStringBuilder* sb, char* stack_buf, size_t cap) {
    sb->buf = stack_buf;
    sb->length = 0;
    sb->capacity = cap;
    sb->owns_buf = 0;
    if (cap > 0) stack_buf[0] = '\0';
}

struct PaceString* pace_sb_finish_stack(PaceStringBuilder* sb) {
    if (!sb) return pace_string_new("");
    struct PaceString* out = pace_string_from_slice(sb->buf, sb->length);
    if (sb->buf && sb->owns_buf) {
        mi_free(sb->buf);
        sb->buf = NULL;
    }
    return out;
}

void pace_sb_append(PaceStringBuilder* sb, struct PaceString* s) {
    if (!sb || !s || s->length == 0) return;
    pace_sb_ensure(sb, sb->length + s->length + 1);
    memcpy(sb->buf + sb->length, s->data, s->length);
    sb->length += s->length;
    sb->buf[sb->length] = '\0';
}

struct PaceString* pace_sb_to_string(PaceStringBuilder* sb) {
    if (!sb) return pace_string_new("");
    return pace_string_from_slice(sb->buf, sb->length);
}

int64_t pace_sb_len(PaceStringBuilder* sb) {
    if (!sb) return 0;
    return (int64_t)sb->length;
}

void pace_sb_clear(PaceStringBuilder* sb) {
    if (!sb) return;
    sb->length = 0;
    if (sb->buf) sb->buf[0] = '\0';
}

PaceResult pace_string_to_int(struct PaceString* s) {
    if (!s || !s->data || s->length == 0) {
        return (PaceResult){0, NULL, pace_string_new("Cannot parse empty string as int")};
    }
    const char* start = s->data;
    while (*start && isspace((unsigned char)*start)) start++;
    if (*start == '\0') {
        return (PaceResult){0, NULL, pace_string_new("Cannot parse whitespace string as int")};
    }
    errno = 0;
    char* endptr = NULL;
    long long val = strtoll(start, &endptr, 10);
    if (errno == ERANGE) {
        return (PaceResult){0, NULL, pace_string_new("Integer value out of range")};
    }
    while (endptr && *endptr && isspace((unsigned char)*endptr)) endptr++;
    if (!endptr || *endptr != '\0') {
        return (PaceResult){0, NULL, pace_string_new("Invalid integer literal")};
    }
    return (PaceResult){1, (void*)(intptr_t)val, NULL};
}

PaceResult pace_string_to_float(struct PaceString* s) {
    if (!s || !s->data || s->length == 0) {
        return (PaceResult){0, NULL, pace_string_new("Cannot parse empty string as float")};
    }
    const char* start = s->data;
    while (*start && isspace((unsigned char)*start)) start++;
    if (*start == '\0') {
        return (PaceResult){0, NULL, pace_string_new("Cannot parse whitespace string as float")};
    }
    errno = 0;
    char* endptr = NULL;
    double val = strtod(start, &endptr);
    if (errno == ERANGE) {
        return (PaceResult){0, NULL, pace_string_new("Float value out of range")};
    }
    while (endptr && *endptr && isspace((unsigned char)*endptr)) endptr++;
    if (!endptr || *endptr != '\0') {
        return (PaceResult){0, NULL, pace_string_new("Invalid float literal")};
    }
    double* boxed = (double*)pace_alloc(sizeof(double), NULL);
    *boxed = val;
    return (PaceResult){1, boxed, NULL};
}

struct PaceString* pace_string_char_at(struct PaceString* s, int64_t index) {
    if (!s || !s->data || index < 0) {
        return NULL;
    }
    size_t byte_off = pace_utf8_byte_offset(s->data, s->length, index);
    if (byte_off >= s->length) {
        return NULL;
    }
    size_t char_len = pace_utf8_char_len(s->data, s->length, byte_off);
    return pace_string_from_slice(s->data + byte_off, char_len);
}

PaceList* pace_string_chars(struct PaceString* s) {
    size_t cap = (s && s->length > 4) ? s->length : 4;
    PaceList* out = pace_list_new(cap, pace_release);
    if (!s || !s->data || s->length == 0) return out;
    size_t i = 0;
    while (i < s->length) {
        size_t char_len = pace_utf8_char_len(s->data, s->length, i);
        if (char_len == 0) break;
        struct PaceString* ch = pace_string_from_slice(s->data + i, char_len);
        pace_list_push(out, ch);
        pace_release(ch);
        i += char_len;
    }
    return out;
}

int64_t pace_string_byte_len(struct PaceString* s) {
    return s ? (int64_t)s->length : 0;
}

int64_t pace_string_byte_at(struct PaceString* s, int64_t index) {
    if (!s || !s->data || index < 0 || (size_t)index >= s->length) {
        return -1;
    }
    return (int64_t)(unsigned char)s->data[index];
}

PaceList* pace_string_bytes(struct PaceString* s) {
    size_t cap = (s && s->length > 4) ? s->length : 4;
    PaceList* out = pace_list_new(cap, NULL);
    if (!s || !s->data) return out;
    for (size_t i = 0; i < s->length; i++) {
        pace_list_push(out, (void*)(intptr_t)(unsigned char)s->data[i]);
    }
    return out;
}

struct PaceString* pace_string_trim_start(struct PaceString* s) {
    if (!s || s->length == 0) return pace_string_new("");
    size_t start = 0;
    while (start < s->length && isspace((unsigned char)s->data[start])) start++;
    return pace_string_from_slice(s->data + start, s->length - start);
}

struct PaceString* pace_string_trim_end(struct PaceString* s) {
    if (!s || s->length == 0) return pace_string_new("");
    size_t end = s->length;
    while (end > 0 && isspace((unsigned char)s->data[end - 1])) end--;
    return pace_string_from_slice(s->data, end);
}

int64_t pace_string_last_index_of(struct PaceString* s, struct PaceString* sub) {
    if (!s || !sub) return -1;
    if (sub->length == 0) return pace_string_len(s);
    if (sub->length > s->length) return -1;
    for (size_t i = s->length - sub->length + 1; i > 0; i--) {
        size_t pos = i - 1;
        if (memcmp(s->data + pos, sub->data, sub->length) == 0) {
            return (int64_t)pace_utf8_count_range(s->data, pos);
        }
    }
    return -1;
}

struct PaceString* pace_string_repeat(struct PaceString* s, int64_t count) {
    if (!s || !s->data || s->length == 0 || count <= 0) return pace_string_new("");
    if ((size_t)count > (SIZE_MAX - 1) / s->length) {
        pace_panic("String repeat length overflow");
    }
    size_t total = s->length * (size_t)count;
    struct PaceString* res = pace_string_alloc(total);
    char* dst = res->data;
    for (int64_t i = 0; i < count; i++) {
        memcpy(dst, s->data, s->length);
        dst += s->length;
    }
    return res;
}

static struct PaceString* pace_string_pad_impl(
    struct PaceString* s,
    int64_t target_len,
    struct PaceString* pad,
    int pad_left
) {
    if (!s || !s->data) s = pace_string_new("");
    int64_t cur_chars = pace_string_len(s);
    if (target_len <= cur_chars || !pad || !pad->data || pad->length == 0) {
        return pace_string_from_slice(s->data, s->length);
    }
    int64_t pad_chars = pace_string_len(pad);
    if (pad_chars <= 0) {
        return pace_string_from_slice(s->data, s->length);
    }
    int64_t needed_chars = target_len - cur_chars;
    size_t full_repeats = (size_t)(needed_chars / pad_chars);
    int64_t rem_chars = needed_chars % pad_chars;
    size_t rem_bytes = rem_chars > 0 ? pace_utf8_byte_offset(pad->data, pad->length, rem_chars) : 0;
    if (full_repeats > 0 && pad->length > (SIZE_MAX - 1 - rem_bytes) / full_repeats) {
        pace_panic("String pad length overflow");
    }
    size_t pad_total_bytes = full_repeats * pad->length + rem_bytes;
    if (pad_total_bytes > SIZE_MAX - 1 - s->length) {
        pace_panic("String pad length overflow");
    }

    struct PaceString* res = pace_string_alloc(s->length + pad_total_bytes);
    char* dst = res->data;
    if (!pad_left) {
        memcpy(dst, s->data, s->length);
        dst += s->length;
    }
    for (size_t i = 0; i < full_repeats; i++) {
        memcpy(dst, pad->data, pad->length);
        dst += pad->length;
    }
    if (rem_bytes > 0) {
        memcpy(dst, pad->data, rem_bytes);
        dst += rem_bytes;
    }
    if (pad_left) {
        memcpy(dst, s->data, s->length);
    }
    return res;
}

struct PaceString* pace_string_pad_start(struct PaceString* s, int64_t target_len, struct PaceString* pad) {
    return pace_string_pad_impl(s, target_len, pad, 1);
}

struct PaceString* pace_string_pad_end(struct PaceString* s, int64_t target_len, struct PaceString* pad) {
    return pace_string_pad_impl(s, target_len, pad, 0);
}

PaceList* pace_string_lines(struct PaceString* s) {
    PaceList* out = pace_list_new(8, pace_release);
    if (!s || !s->data || s->length == 0) return out;
    size_t start = 0;
    for (size_t i = 0; i <= s->length; i++) {
        if (i == s->length || s->data[i] == '\n') {
            size_t end = i;
            if (end > start && s->data[end - 1] == '\r') {
                end--;
            }
            struct PaceString* line = pace_string_from_slice(s->data + start, end - start);
            pace_list_push(out, line);
            pace_release(line);
            start = i + 1;
            if (i == s->length - 1 && s->data[i] == '\n') {
                break;
            }
        }
    }
    return out;
}

void pace_sb_append_cstr_len(PaceStringBuilder* sb, const char* data, size_t len) {
    if (!sb || !data || len == 0) return;
    pace_sb_ensure(sb, sb->length + len + 1);
    memcpy(sb->buf + sb->length, data, len);
    sb->length += len;
    sb->buf[sb->length] = '\0';
}

void pace_sb_append_line(PaceStringBuilder* sb, struct PaceString* s) {
    if (!sb) return;
    if (s && s->length > 0) {
        pace_sb_append(sb, s);
    }
    pace_sb_append_cstr_len(sb, "\n", 1);
}

static inline size_t pace_format_i64(char* buf_end, int64_t v) {
    char* p = buf_end;
    uint64_t u = (v < 0) ? (uint64_t)(-(v + 1)) + 1ULL : (uint64_t)v;
    do {
        *--p = (char)('0' + (u % 10));
        u /= 10;
    } while (u != 0);
    if (v < 0) *--p = '-';
    return (size_t)(buf_end - p);
}

void pace_sb_append_int(PaceStringBuilder* sb, int64_t v) {
    char buf[32];
    size_t len = pace_format_i64(buf + sizeof(buf), v);
    pace_sb_append_cstr_len(sb, buf + sizeof(buf) - len, len);
}

void pace_sb_append_float(PaceStringBuilder* sb, double v) {
    char buf[64];
    int n = snprintf(buf, sizeof(buf), "%g", v);
    if (n > 0) {
        size_t len = (size_t)n < sizeof(buf) ? (size_t)n : sizeof(buf) - 1;
        pace_sb_append_cstr_len(sb, buf, len);
    }
}

void pace_sb_append_bool(PaceStringBuilder* sb, int v) {
    if (v) {
        pace_sb_append_cstr_len(sb, "true", 4);
    } else {
        pace_sb_append_cstr_len(sb, "false", 5);
    }
}

void pace_sb_append_byte(PaceStringBuilder* sb, int64_t b) {
    char c = (char)(unsigned char)(b & 0xFF);
    pace_sb_append_cstr_len(sb, &c, 1);
}

struct PaceString* pace_int_to_string(int64_t v) {
    char buf[32];
    size_t len = pace_format_i64(buf + sizeof(buf), v);
    return pace_string_from_len(buf + sizeof(buf) - len, len);
}

struct PaceString* pace_float_to_string(double v) {
    char buf[64];
    int n = snprintf(buf, sizeof(buf), "%g", v);
    if (n <= 0) return pace_string_from_len("", 0);
    size_t len = (size_t)n < sizeof(buf) ? (size_t)n : sizeof(buf) - 1;
    return pace_string_from_len(buf, len);
}

struct PaceString* pace_bool_to_string(int v) {
    return v ? pace_string_from_len("true", 4) : pace_string_from_len("false", 5);
}

double pace_int_to_float(int64_t v) { return (double)v; }
int64_t pace_float_to_int(double v) { return (int64_t)v; }
int64_t pace_int_abs(int64_t v) { return v < 0 ? -v : v; }
double pace_float_abs(double v) { return v < 0.0 ? -v : v; }

