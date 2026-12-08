#include "../pace_runtime.h"
#include <errno.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// FNV-1a collection type_id tags matching pace-codegen/src/c_backend/emit.rs
enum {
    PACE_TY_INT = 3,
    PACE_TY_FLOAT = 4,
    PACE_TY_BOOL = 5,
    PACE_TY_STRING = 6,
    PACE_TY_ANY = 9,
    PACE_TY_LIST = 10,
    PACE_TY_MAP = 11
};

static inline uint32_t pace_fnv_mix(uint32_t h, uint8_t b) {
    h ^= (uint32_t)b;
    return h * UINT32_C(16777619);
}

static inline uint32_t pace_fnv_pair(uint8_t a, uint8_t b) {
    uint32_t h = UINT32_C(2166136261);
    h = pace_fnv_mix(h, a);
    h = pace_fnv_mix(h, b);
    return h == 0 ? 1 : h;
}

static inline uint32_t pace_fnv_triple(uint8_t a, uint8_t b, uint8_t c) {
    uint32_t h = UINT32_C(2166136261);
    h = pace_fnv_mix(h, a);
    h = pace_fnv_mix(h, b);
    h = pace_fnv_mix(h, c);
    return h == 0 ? 1 : h;
}

static inline double json_ptr_to_float(void* p) {
    double d = 0.0;
    uintptr_t u = (uintptr_t)p;
    memcpy(&d, &u, sizeof(double));
    return d;
}

static inline uint32_t pace_fnv_quad(uint8_t a, uint8_t b, uint8_t c, uint8_t d) {
    uint32_t h = UINT32_C(2166136261);
    h = pace_fnv_mix(h, a);
    h = pace_fnv_mix(h, b);
    h = pace_fnv_mix(h, c);
    h = pace_fnv_mix(h, d);
    return h == 0 ? 1 : h;
}

static inline uint32_t tid_list_any(void) { return pace_fnv_pair(PACE_TY_LIST, PACE_TY_ANY); }
static inline uint32_t tid_list_str(void) { return pace_fnv_pair(PACE_TY_LIST, PACE_TY_STRING); }
static inline uint32_t tid_list_int(void) { return pace_fnv_pair(PACE_TY_LIST, PACE_TY_INT); }
static inline uint32_t tid_list_float(void) { return pace_fnv_pair(PACE_TY_LIST, PACE_TY_FLOAT); }
static inline uint32_t tid_list_bool(void) { return pace_fnv_pair(PACE_TY_LIST, PACE_TY_BOOL); }
static inline uint32_t tid_list_list_any(void) { return pace_fnv_triple(PACE_TY_LIST, PACE_TY_LIST, PACE_TY_ANY); }
static inline uint32_t tid_list_map_str_any(void) { return pace_fnv_quad(PACE_TY_LIST, PACE_TY_MAP, PACE_TY_STRING, PACE_TY_ANY); }
static inline uint32_t tid_list_map_str_str(void) { return pace_fnv_quad(PACE_TY_LIST, PACE_TY_MAP, PACE_TY_STRING, PACE_TY_STRING); }

static inline uint32_t tid_map_str_any(void) { return pace_fnv_triple(PACE_TY_MAP, PACE_TY_STRING, PACE_TY_ANY); }
static inline uint32_t tid_map_str_str(void) { return pace_fnv_triple(PACE_TY_MAP, PACE_TY_STRING, PACE_TY_STRING); }
static inline uint32_t tid_map_str_int(void) { return pace_fnv_triple(PACE_TY_MAP, PACE_TY_STRING, PACE_TY_INT); }
static inline uint32_t tid_map_str_float(void) { return pace_fnv_triple(PACE_TY_MAP, PACE_TY_STRING, PACE_TY_FLOAT); }
static inline uint32_t tid_map_str_bool(void) { return pace_fnv_triple(PACE_TY_MAP, PACE_TY_STRING, PACE_TY_BOOL); }
static inline uint32_t tid_map_str_list_any(void) { return pace_fnv_quad(PACE_TY_MAP, PACE_TY_STRING, PACE_TY_LIST, PACE_TY_ANY); }
static inline uint32_t tid_map_str_list_str(void) { return pace_fnv_quad(PACE_TY_MAP, PACE_TY_STRING, PACE_TY_LIST, PACE_TY_STRING); }
static inline uint32_t tid_map_str_map_str_any(void) {
    uint32_t h = UINT32_C(2166136261);
    h = pace_fnv_mix(h, PACE_TY_MAP);
    h = pace_fnv_mix(h, PACE_TY_STRING);
    h = pace_fnv_mix(h, PACE_TY_MAP);
    h = pace_fnv_mix(h, PACE_TY_STRING);
    h = pace_fnv_mix(h, PACE_TY_ANY);
    return h == 0 ? 1 : h;
}

// ---------------------------------------------------------
// Single-Pass JSON Parser -> PaceAny / PaceMap / PaceList
// ---------------------------------------------------------

typedef struct JsonParser {
    const char* src;
    size_t len;
    size_t pos;
    int64_t max_depth;
    char err[160];
} JsonParser;

static void jp_set_err(JsonParser* p, const char* msg) {
    if (p->err[0] == '\0') {
        snprintf(p->err, sizeof(p->err), "%s", msg);
    }
}

static void jp_skip_ws(JsonParser* p) {
    while (p->pos < p->len) {
        char c = p->src[p->pos];
        if (c == ' ' || c == '\t' || c == '\n' || c == '\r') {
            p->pos++;
        } else {
            break;
        }
    }
}

static int jp_hex_val(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
    if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
    return -1;
}

static int jp_parse_hex4(JsonParser* p, uint32_t* out) {
    if (p->pos + 4 > p->len) {
        jp_set_err(p, "Unterminated \\uXXXX escape in JSON string");
        return 0;
    }
    uint32_t v = 0;
    for (int i = 0; i < 4; i++) {
        int d = jp_hex_val(p->src[p->pos + (size_t)i]);
        if (d < 0) {
            jp_set_err(p, "Invalid hex digit in \\uXXXX escape");
            return 0;
        }
        v = (v << 4) | (uint32_t)d;
    }
    p->pos += 4;
    *out = v;
    return 1;
}

static void jp_append_utf8(PaceStringBuilder* sb, uint32_t cp) {
    char buf[4];
    if (cp <= 0x7F) {
        buf[0] = (char)cp;
        pace_sb_append_cstr_len(sb, buf, 1);
    } else if (cp <= 0x7FF) {
        buf[0] = (char)(0xC0 | (cp >> 6));
        buf[1] = (char)(0x80 | (cp & 0x3F));
        pace_sb_append_cstr_len(sb, buf, 2);
    } else if (cp <= 0xFFFF) {
        buf[0] = (char)(0xE0 | (cp >> 12));
        buf[1] = (char)(0x80 | ((cp >> 6) & 0x3F));
        buf[2] = (char)(0x80 | (cp & 0x3F));
        pace_sb_append_cstr_len(sb, buf, 3);
    } else {
        buf[0] = (char)(0xF0 | (cp >> 18));
        buf[1] = (char)(0x80 | ((cp >> 12) & 0x3F));
        buf[2] = (char)(0x80 | ((cp >> 6) & 0x3F));
        buf[3] = (char)(0x80 | (cp & 0x3F));
        pace_sb_append_cstr_len(sb, buf, 4);
    }
}

static struct PaceString* jp_parse_string(JsonParser* p) {
    if (p->pos >= p->len || p->src[p->pos] != '"') {
        jp_set_err(p, "Expected '\"' to start JSON string");
        return NULL;
    }
    p->pos++; // skip opening '"'
    size_t chunk_start = p->pos;
    PaceStringBuilder* sb = NULL;

    while (p->pos < p->len) {
        unsigned char c = (unsigned char)p->src[p->pos];
        if (c == '"') {
            size_t end_pos = p->pos;
            p->pos++; // skip closing '"'
            if (!sb) {
                return pace_string_from_len(p->src + chunk_start, end_pos - chunk_start);
            }
            if (end_pos > chunk_start) {
                pace_sb_append_cstr_len(sb, p->src + chunk_start, end_pos - chunk_start);
            }
            struct PaceString* res = pace_sb_to_string(sb);
            pace_release(sb);
            return res;
        }
        if (c < 0x20) {
            if (sb) pace_release(sb);
            jp_set_err(p, "Unescaped control character in JSON string");
            return NULL;
        }
        if (c == '\\') {
            if (!sb) {
                sb = pace_sb_new();
            }
            if (p->pos > chunk_start) {
                pace_sb_append_cstr_len(sb, p->src + chunk_start, p->pos - chunk_start);
            }
            p->pos++; // skip '\\'
            if (p->pos >= p->len) {
                pace_release(sb);
                jp_set_err(p, "Unterminated escape in JSON string");
                return NULL;
            }
            char esc = p->src[p->pos++];
            switch (esc) {
                case '"': pace_sb_append_cstr_len(sb, "\"", 1); break;
                case '\\': pace_sb_append_cstr_len(sb, "\\", 1); break;
                case '/': pace_sb_append_cstr_len(sb, "/", 1); break;
                case 'b': pace_sb_append_cstr_len(sb, "\b", 1); break;
                case 'f': pace_sb_append_cstr_len(sb, "\f", 1); break;
                case 'n': pace_sb_append_cstr_len(sb, "\n", 1); break;
                case 'r': pace_sb_append_cstr_len(sb, "\r", 1); break;
                case 't': pace_sb_append_cstr_len(sb, "\t", 1); break;
                case 'u': {
                    uint32_t u1 = 0;
                    if (!jp_parse_hex4(p, &u1)) {
                        pace_release(sb);
                        return NULL;
                    }
                    if (u1 >= 0xD800 && u1 <= 0xDBFF) {
                        if (p->pos + 2 > p->len || p->src[p->pos] != '\\' || p->src[p->pos + 1] != 'u') {
                            pace_release(sb);
                            jp_set_err(p, "Lone high surrogate in JSON string");
                            return NULL;
                        }
                        p->pos += 2;
                        uint32_t u2 = 0;
                        if (!jp_parse_hex4(p, &u2)) {
                            pace_release(sb);
                            return NULL;
                        }
                        if (u2 < 0xDC00 || u2 > 0xDFFF) {
                            pace_release(sb);
                            jp_set_err(p, "Invalid low surrogate in JSON string");
                            return NULL;
                        }
                        uint32_t cp = 0x10000 + (((u1 - 0xD800) << 10) | (u2 - 0xDC00));
                        jp_append_utf8(sb, cp);
                    } else if (u1 >= 0xDC00 && u1 <= 0xDFFF) {
                        pace_release(sb);
                        jp_set_err(p, "Lone low surrogate in JSON string");
                        return NULL;
                    } else {
                        jp_append_utf8(sb, u1);
                    }
                    break;
                }
                default:
                    pace_release(sb);
                    jp_set_err(p, "Invalid escape sequence in JSON string");
                    return NULL;
            }
            chunk_start = p->pos;
            continue;
        }
        p->pos++;
    }

    if (sb) pace_release(sb);
    jp_set_err(p, "Unterminated JSON string");
    return NULL;
}

static PaceAny* jp_parse_number(JsonParser* p) {
    size_t start = p->pos;
    if (p->pos < p->len && p->src[p->pos] == '-') {
        p->pos++;
    }
    if (p->pos >= p->len || p->src[p->pos] < '0' || p->src[p->pos] > '9') {
        jp_set_err(p, "Invalid JSON number");
        return NULL;
    }
    if (p->src[p->pos] == '0') {
        p->pos++;
        if (p->pos < p->len && p->src[p->pos] >= '0' && p->src[p->pos] <= '9') {
            jp_set_err(p, "Leading zeros are not allowed in JSON numbers");
            return NULL;
        }
    } else {
        while (p->pos < p->len && p->src[p->pos] >= '0' && p->src[p->pos] <= '9') {
            p->pos++;
        }
    }

    int is_float = 0;
    if (p->pos < p->len && p->src[p->pos] == '.') {
        is_float = 1;
        p->pos++;
        if (p->pos >= p->len || p->src[p->pos] < '0' || p->src[p->pos] > '9') {
            jp_set_err(p, "Expected digit after decimal point in JSON number");
            return NULL;
        }
        while (p->pos < p->len && p->src[p->pos] >= '0' && p->src[p->pos] <= '9') {
            p->pos++;
        }
    }

    if (p->pos < p->len && (p->src[p->pos] == 'e' || p->src[p->pos] == 'E')) {
        is_float = 1;
        p->pos++;
        if (p->pos < p->len && (p->src[p->pos] == '+' || p->src[p->pos] == '-')) {
            p->pos++;
        }
        if (p->pos >= p->len || p->src[p->pos] < '0' || p->src[p->pos] > '9') {
            jp_set_err(p, "Expected exponent digits in JSON number");
            return NULL;
        }
        while (p->pos < p->len && p->src[p->pos] >= '0' && p->src[p->pos] <= '9') {
            p->pos++;
        }
    }

    size_t num_len = p->pos - start;
    char stack_buf[64];
    char* tmp = stack_buf;
    if (num_len >= sizeof(stack_buf)) {
        tmp = (char*)mi_malloc(num_len + 1);
        if (!tmp) {
            jp_set_err(p, "Out of memory parsing JSON number");
            return NULL;
        }
    }
    memcpy(tmp, p->src + start, num_len);
    tmp[num_len] = '\0';

    PaceAny* out = NULL;
    if (!is_float) {
        errno = 0;
        char* endptr = NULL;
        long long iv = strtoll(tmp, &endptr, 10);
        if (errno != ERANGE && endptr == tmp + num_len) {
            out = pace_any_from_int(iv);
        }
    }
    if (!out) {
        errno = 0;
        char* endptr = NULL;
        double dv = strtod(tmp, &endptr);
        if (endptr != tmp + num_len) {
            if (tmp != stack_buf) mi_free(tmp);
            jp_set_err(p, "Invalid JSON number");
            return NULL;
        }
        out = pace_any_from_float(dv);
    }
    if (tmp != stack_buf) mi_free(tmp);
    return out;
}

static PaceAny* jp_parse_value(JsonParser* p, int64_t depth);

static PaceList* jp_parse_array_raw(JsonParser* p, int64_t depth) {
    if (depth > p->max_depth) {
        jp_set_err(p, "Maximum JSON nesting depth exceeded");
        return NULL;
    }
    p->pos++; // skip '['
    PaceList* list = pace_list_new(8, pace_release);
    jp_skip_ws(p);
    if (p->pos < p->len && p->src[p->pos] == ']') {
        p->pos++;
        return list;
    }
    for (;;) {
        jp_skip_ws(p);
        PaceAny* elem = jp_parse_value(p, depth);
        if (!elem) {
            pace_release(list);
            return NULL;
        }
        pace_list_push(list, elem);
        pace_release(elem);
        jp_skip_ws(p);
        if (p->pos >= p->len) {
            pace_release(list);
            jp_set_err(p, "Unterminated JSON array");
            return NULL;
        }
        if (p->src[p->pos] == ',') {
            p->pos++;
            continue;
        }
        if (p->src[p->pos] == ']') {
            p->pos++;
            return list;
        }
        pace_release(list);
        jp_set_err(p, "Expected ',' or ']' in JSON array");
        return NULL;
    }
}

static PaceMap* jp_parse_object_raw(JsonParser* p, int64_t depth) {
    if (depth > p->max_depth) {
        jp_set_err(p, "Maximum JSON nesting depth exceeded");
        return NULL;
    }
    p->pos++; // skip '{'
    PaceMap* map = pace_map_new(16, 1, pace_release);
    jp_skip_ws(p);
    if (p->pos < p->len && p->src[p->pos] == '}') {
        p->pos++;
        return map;
    }
    for (;;) {
        jp_skip_ws(p);
        if (p->pos >= p->len || p->src[p->pos] != '"') {
            pace_release(map);
            jp_set_err(p, "Expected string key in JSON object");
            return NULL;
        }
        struct PaceString* key = jp_parse_string(p);
        if (!key) {
            pace_release(map);
            return NULL;
        }
        jp_skip_ws(p);
        if (p->pos >= p->len || p->src[p->pos] != ':') {
            pace_release(key);
            pace_release(map);
            jp_set_err(p, "Expected ':' after JSON object key");
            return NULL;
        }
        p->pos++; // skip ':'
        jp_skip_ws(p);
        PaceAny* val = jp_parse_value(p, depth);
        if (!val) {
            pace_release(key);
            pace_release(map);
            return NULL;
        }
        pace_map_set_str(map, key, val);
        pace_release(key);
        pace_release(val);

        jp_skip_ws(p);
        if (p->pos >= p->len) {
            pace_release(map);
            jp_set_err(p, "Unterminated JSON object");
            return NULL;
        }
        if (p->src[p->pos] == ',') {
            p->pos++;
            continue;
        }
        if (p->src[p->pos] == '}') {
            p->pos++;
            return map;
        }
        pace_release(map);
        jp_set_err(p, "Expected ',' or '}' in JSON object");
        return NULL;
    }
}

static PaceAny* jp_parse_value(JsonParser* p, int64_t depth) {
    jp_skip_ws(p);
    if (p->pos >= p->len) {
        jp_set_err(p, "Unexpected end of JSON input");
        return NULL;
    }
    char c = p->src[p->pos];
    if (c == '"') {
        struct PaceString* s = jp_parse_string(p);
        if (!s) return NULL;
        PaceAny* a = pace_any_from_rc(PACE_ANY_STRING, 0, s);
        pace_release(s);
        return a;
    }
    if (c == '{') {
        PaceMap* m = jp_parse_object_raw(p, depth + 1);
        if (!m) return NULL;
        PaceAny* a = pace_any_from_rc(PACE_ANY_MAP, tid_map_str_any(), m);
        pace_release(m);
        return a;
    }
    if (c == '[') {
        PaceList* l = jp_parse_array_raw(p, depth + 1);
        if (!l) return NULL;
        PaceAny* a = pace_any_from_rc(PACE_ANY_LIST, tid_list_any(), l);
        pace_release(l);
        return a;
    }
    if (c == 't' && p->pos + 4 <= p->len && memcmp(p->src + p->pos, "true", 4) == 0) {
        p->pos += 4;
        return pace_any_from_bool(1);
    }
    if (c == 'f' && p->pos + 5 <= p->len && memcmp(p->src + p->pos, "false", 5) == 0) {
        p->pos += 5;
        return pace_any_from_bool(0);
    }
    if (c == 'n' && p->pos + 4 <= p->len && memcmp(p->src + p->pos, "null", 4) == 0) {
        p->pos += 4;
        return pace_any_from_unit();
    }
    if (c == '-' || (c >= '0' && c <= '9')) {
        return jp_parse_number(p);
    }
    snprintf(p->err, sizeof(p->err), "Unexpected character at position %zu", p->pos);
    return NULL;
}

static void jp_init(JsonParser* p, struct PaceString* raw, int64_t max_depth) {
    p->src = (raw && raw->data) ? raw->data : "";
    p->len = raw ? raw->length : 0;
    p->pos = 0;
    p->max_depth = max_depth;
    p->err[0] = '\0';
}

PaceResult pace_json_decode(struct PaceString* raw, int64_t max_depth) {
    if (max_depth <= 0) {
        return (PaceResult){0, NULL, pace_string_new("Invalid maxDepth: must be > 0")};
    }
    JsonParser p;
    jp_init(&p, raw, max_depth);
    PaceAny* val = jp_parse_value(&p, 0);
    if (!val) {
        return (PaceResult){0, NULL, pace_string_new(p.err[0] ? p.err : "JSON parse error")};
    }
    jp_skip_ws(&p);
    if (p.pos != p.len) {
        pace_release(val);
        char msg[96];
        snprintf(msg, sizeof(msg), "Unexpected trailing content at position %zu", p.pos);
        return (PaceResult){0, NULL, pace_string_new(msg)};
    }
    return (PaceResult){1, val, NULL};
}

PaceResult pace_json_decode_object(struct PaceString* raw, int64_t max_depth) {
    if (max_depth <= 0) {
        return (PaceResult){0, NULL, pace_string_new("Invalid maxDepth: must be > 0")};
    }
    JsonParser p;
    jp_init(&p, raw, max_depth);
    jp_skip_ws(&p);
    if (p.pos >= p.len || p.src[p.pos] != '{') {
        return (PaceResult){0, NULL, pace_string_new("Expected JSON object")};
    }
    PaceMap* map = jp_parse_object_raw(&p, 1);
    if (!map) {
        return (PaceResult){0, NULL, pace_string_new(p.err[0] ? p.err : "JSON parse error")};
    }
    jp_skip_ws(&p);
    if (p.pos != p.len) {
        pace_release(map);
        char msg[96];
        snprintf(msg, sizeof(msg), "Unexpected trailing content at position %zu", p.pos);
        return (PaceResult){0, NULL, pace_string_new(msg)};
    }
    return (PaceResult){1, map, NULL};
}

PaceResult pace_json_decode_array(struct PaceString* raw, int64_t max_depth) {
    if (max_depth <= 0) {
        return (PaceResult){0, NULL, pace_string_new("Invalid maxDepth: must be > 0")};
    }
    JsonParser p;
    jp_init(&p, raw, max_depth);
    jp_skip_ws(&p);
    if (p.pos >= p.len || p.src[p.pos] != '[') {
        return (PaceResult){0, NULL, pace_string_new("Expected JSON array")};
    }
    PaceList* list = jp_parse_array_raw(&p, 1);
    if (!list) {
        return (PaceResult){0, NULL, pace_string_new(p.err[0] ? p.err : "JSON parse error")};
    }
    jp_skip_ws(&p);
    if (p.pos != p.len) {
        pace_release(list);
        char msg[96];
        snprintf(msg, sizeof(msg), "Unexpected trailing content at position %zu", p.pos);
        return (PaceResult){0, NULL, pace_string_new(msg)};
    }
    return (PaceResult){1, list, NULL};
}

// ---------------------------------------------------------
// Single-Pass JSON Serializer <- PaceAny / PaceMap / PaceList
// ---------------------------------------------------------

static void je_append_indent(PaceStringBuilder* sb, int depth) {
    for (int i = 0; i < depth; i++) {
        pace_sb_append_cstr_len(sb, "  ", 2);
    }
}

static void je_append_sep(PaceStringBuilder* sb, size_t idx, int pretty, int depth) {
    if (idx > 0) {
        pace_sb_append_cstr_len(sb, ",", 1);
    }
    if (pretty) {
        pace_sb_append_cstr_len(sb, "\n", 1);
        je_append_indent(sb, depth);
    }
}

static void je_append_string(PaceStringBuilder* sb, struct PaceString* s) {
    pace_sb_append_cstr_len(sb, "\"", 1);
    if (s && s->data && s->length > 0) {
        static const char hex[] = "0123456789abcdef";
        size_t chunk_start = 0;
        for (size_t i = 0; i < s->length; i++) {
            unsigned char b = (unsigned char)s->data[i];
            if (b == '"' || b == '\\' || b < 0x20) {
                if (i > chunk_start) {
                    pace_sb_append_cstr_len(sb, s->data + chunk_start, i - chunk_start);
                }
                switch (b) {
                    case '"': pace_sb_append_cstr_len(sb, "\\\"", 2); break;
                    case '\\': pace_sb_append_cstr_len(sb, "\\\\", 2); break;
                    case '\b': pace_sb_append_cstr_len(sb, "\\b", 2); break;
                    case '\f': pace_sb_append_cstr_len(sb, "\\f", 2); break;
                    case '\n': pace_sb_append_cstr_len(sb, "\\n", 2); break;
                    case '\r': pace_sb_append_cstr_len(sb, "\\r", 2); break;
                    case '\t': pace_sb_append_cstr_len(sb, "\\t", 2); break;
                    default: {
                        char esc[6] = {'\\', 'u', '0', '0', hex[(b >> 4) & 15], hex[b & 15]};
                        pace_sb_append_cstr_len(sb, esc, 6);
                        break;
                    }
                }
                chunk_start = i + 1;
            }
        }
        if (s->length > chunk_start) {
            pace_sb_append_cstr_len(sb, s->data + chunk_start, s->length - chunk_start);
        }
    }
    pace_sb_append_cstr_len(sb, "\"", 1);
}

static void je_append_float(PaceStringBuilder* sb, double v) {
    if (isnan(v) || isinf(v)) {
        pace_sb_append_cstr_len(sb, "null", 4);
    } else {
        pace_sb_append_float(sb, v);
    }
}

static void je_append_any(PaceStringBuilder* sb, PaceAny* a, int pretty, int depth);
static void je_append_map(PaceStringBuilder* sb, PaceMap* map, uint32_t type_id, int pretty, int depth);

static void je_append_list(PaceStringBuilder* sb, PaceList* list, uint32_t type_id, int pretty, int depth) {
    int64_t len = pace_list_len(list);
    if (len <= 0) {
        pace_sb_append_cstr_len(sb, "[]", 2);
        return;
    }
    pace_sb_append_cstr_len(sb, "[", 1);
    for (int64_t i = 0; i < len; i++) {
        je_append_sep(sb, (size_t)i, pretty, depth + 1);
        void* raw = pace_list_get(list, i);
        if (type_id == tid_list_any()) {
            je_append_any(sb, (PaceAny*)raw, pretty, depth + 1);
        } else if (type_id == tid_list_str()) {
            je_append_string(sb, (struct PaceString*)raw);
        } else if (type_id == tid_list_int()) {
            pace_sb_append_int(sb, (int64_t)(intptr_t)raw);
        } else if (type_id == tid_list_float()) {
            je_append_float(sb, json_ptr_to_float(raw));
        } else if (type_id == tid_list_bool()) {
            pace_sb_append_bool(sb, (int64_t)(intptr_t)raw != 0);
        } else if (type_id == tid_list_list_any()) {
            je_append_list(sb, (PaceList*)raw, tid_list_any(), pretty, depth + 1);
        } else if (type_id == tid_list_map_str_any()) {
            je_append_map(sb, (PaceMap*)raw, tid_map_str_any(), pretty, depth + 1);
        } else if (type_id == tid_list_map_str_str()) {
            je_append_map(sb, (PaceMap*)raw, tid_map_str_str(), pretty, depth + 1);
        } else {
            pace_sb_append_cstr_len(sb, "null", 4);
        }
    }
    if (pretty) {
        pace_sb_append_cstr_len(sb, "\n", 1);
        je_append_indent(sb, depth);
    }
    pace_sb_append_cstr_len(sb, "]", 1);
}

static void je_append_map(PaceStringBuilder* sb, PaceMap* map, uint32_t type_id, int pretty, int depth) {
    int64_t cap = pace_map_capacity(map);
    int64_t count = pace_map_len(map);
    if (count <= 0 || cap <= 0) {
        pace_sb_append_cstr_len(sb, "{}", 2);
        return;
    }
    pace_sb_append_cstr_len(sb, "{", 1);
    size_t idx = 0;
    for (int64_t b = 0; b < cap; b++) {
        if (!pace_map_bucket_occupied(map, b)) continue;
        struct PaceString* k = (struct PaceString*)pace_map_bucket_key(map, b);
        void* raw_v = pace_map_bucket_val(map, b);
        je_append_sep(sb, idx++, pretty, depth + 1);
        je_append_string(sb, k);
        pace_sb_append_cstr_len(sb, pretty ? ": " : ":", pretty ? 2 : 1);
        if (type_id == tid_map_str_any()) {
            je_append_any(sb, (PaceAny*)raw_v, pretty, depth + 1);
        } else if (type_id == tid_map_str_str()) {
            je_append_string(sb, (struct PaceString*)raw_v);
        } else if (type_id == tid_map_str_int()) {
            pace_sb_append_int(sb, (int64_t)(intptr_t)raw_v);
        } else if (type_id == tid_map_str_float()) {
            je_append_float(sb, json_ptr_to_float(raw_v));
        } else if (type_id == tid_map_str_bool()) {
            pace_sb_append_bool(sb, (int64_t)(intptr_t)raw_v != 0);
        } else if (type_id == tid_map_str_list_any()) {
            je_append_list(sb, (PaceList*)raw_v, tid_list_any(), pretty, depth + 1);
        } else if (type_id == tid_map_str_list_str()) {
            je_append_list(sb, (PaceList*)raw_v, tid_list_str(), pretty, depth + 1);
        } else if (type_id == tid_map_str_map_str_any()) {
            je_append_map(sb, (PaceMap*)raw_v, tid_map_str_any(), pretty, depth + 1);
        } else {
            pace_sb_append_cstr_len(sb, "null", 4);
        }
    }
    if (pretty) {
        pace_sb_append_cstr_len(sb, "\n", 1);
        je_append_indent(sb, depth);
    }
    pace_sb_append_cstr_len(sb, "}", 1);
}

static void je_append_any(PaceStringBuilder* sb, PaceAny* a, int pretty, int depth) {
    if (!a || a->tag == PACE_ANY_UNIT) {
        pace_sb_append_cstr_len(sb, "null", 4);
        return;
    }
    switch (a->tag) {
        case PACE_ANY_BOOL:
            pace_sb_append_bool(sb, a->data.i != 0);
            break;
        case PACE_ANY_INT:
            pace_sb_append_int(sb, a->data.i);
            break;
        case PACE_ANY_FLOAT:
            je_append_float(sb, a->data.f);
            break;
        case PACE_ANY_STRING:
            je_append_string(sb, (struct PaceString*)a->data.ptr);
            break;
        case PACE_ANY_LIST:
            je_append_list(sb, (PaceList*)a->data.ptr, a->type_id, pretty, depth);
            break;
        case PACE_ANY_MAP:
            je_append_map(sb, (PaceMap*)a->data.ptr, a->type_id, pretty, depth);
            break;
        default:
            pace_sb_append_cstr_len(sb, "null", 4);
            break;
    }
}

struct PaceString* pace_json_encode(PaceAny* val, int64_t pretty) {
    PaceStringBuilder* sb = pace_sb_new();
    je_append_any(sb, val, pretty != 0, 0);
    struct PaceString* out = pace_sb_to_string(sb);
    pace_release(sb);
    return out;
}
