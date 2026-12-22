#include <ctype.h>
#include <string.h>

#include "../pace_runtime.h"

static inline char pace_ascii_toupper(char c) {
    return (c >= 'a' && c <= 'z') ? (char)(c - ('a' - 'A')) : c;
}

static inline char pace_ascii_tolower(char c) {
    return (c >= 'A' && c <= 'Z') ? (char)(c + ('a' - 'A')) : c;
}

static inline const char* pace_find_crlf(const char* p, const char* end) {
    for (const char* q = p; q + 1 < end; q++) {
        if (q[0] == '\r' && q[1] == '\n') {
            return q;
        }
    }
    return NULL;
}

static int pace_ascii_eq_ci(const char* a, size_t len, const char* lit_lower) {
    for (size_t i = 0; i < len; i++) {
        if (pace_ascii_tolower(a[i]) != lit_lower[i]) return 0;
    }
    return lit_lower[len] == '\0';
}

static int pace_ascii_contains_ci(const char* hay, size_t hlen, const char* needle_lower, size_t nlen) {
    if (nlen == 0) return 1;
    if (hlen < nlen) return 0;
    for (size_t i = 0; i <= hlen - nlen; i++) {
        size_t j = 0;
        while (j < nlen && pace_ascii_tolower(hay[i + j]) == needle_lower[j]) {
            j++;
        }
        if (j == nlen) return 1;
    }
    return 0;
}

static struct PaceString* pace_http_upper_ascii_str(const char* s, size_t len) {
    int needs_upper = 0;
    for (size_t i = 0; i < len; i++) {
        if (s[i] >= 'a' && s[i] <= 'z') {
            needs_upper = 1;
            break;
        }
    }
    if (!needs_upper) {
        return pace_string_from_len(s, len);
    }
    char stack_buf[128];
    char* buf = (len <= sizeof(stack_buf)) ? stack_buf : (char*)mi_malloc(len);
    if (!buf) {
        return pace_string_from_len(s, len);
    }
    for (size_t i = 0; i < len; i++) {
        buf[i] = pace_ascii_toupper(s[i]);
    }
    struct PaceString* out = pace_string_from_len(buf, len);
    if (buf != stack_buf) {
        mi_free(buf);
    }
    return out;
}

static struct PaceString* pace_http_lower_ascii_str(const char* s, size_t len) {
    int needs_lower = 0;
    for (size_t i = 0; i < len; i++) {
        if (s[i] >= 'A' && s[i] <= 'Z') {
            needs_lower = 1;
            break;
        }
    }
    if (!needs_lower) {
        return pace_string_from_len(s, len);
    }
    char stack_buf[128];
    char* buf = (len <= sizeof(stack_buf)) ? stack_buf : (char*)mi_malloc(len);
    if (!buf) {
        return pace_string_from_len(s, len);
    }
    for (size_t i = 0; i < len; i++) {
        buf[i] = pace_ascii_tolower(s[i]);
    }
    struct PaceString* out = pace_string_from_len(buf, len);
    if (buf != stack_buf) {
        mi_free(buf);
    }
    return out;
}

static int pace_http_has_forbidden_ctrl(const char* p, const char* end) {
    for (const char* q = p; q < end; q++) {
        unsigned char c = (unsigned char)*q;
        if (c == '\0' || c == '\r' || c == '\n') {
            return 1;
        }
    }
    return 0;
}

PaceResult pace_http_parse_head(struct PaceString* head) {
    if (!head || !head->data || head->length == 0) {
        return (PaceResult){0, NULL, pace_string_new("Bad Request")};
    }

    const char* p = head->data;
    const char* end = p + head->length;

    // Locate end of request line (\r\n)
    const char* line_end = pace_find_crlf(p, end);
    const char* req_end = line_end ? line_end : end;
    if (pace_http_has_forbidden_ctrl(p, req_end)) {
        return (PaceResult){0, NULL, pace_string_new("Bad Request")};
    }

    // Parse METHOD SP target SP version
    const char* sp1 = (const char*)memchr(p, ' ', (size_t)(req_end - p));
    if (!sp1 || sp1 == p) {
        return (PaceResult){0, NULL, pace_string_new("Bad Request")};
    }
    const char* target_start = sp1 + 1;
    const char* sp2 = (const char*)memchr(target_start, ' ', (size_t)(req_end - target_start));
    if (!sp2 || sp2 == target_start) {
        return (PaceResult){0, NULL, pace_string_new("Bad Request")};
    }
    const char* ver_start = sp2 + 1;
    size_t ver_len = (size_t)(req_end - ver_start);
    if (ver_len < 5 || memchr(ver_start, ' ', ver_len) != NULL) {
        return (PaceResult){0, NULL, pace_string_new("Bad Request")};
    }
    if (pace_ascii_toupper(ver_start[0]) != 'H' ||
        pace_ascii_toupper(ver_start[1]) != 'T' ||
        pace_ascii_toupper(ver_start[2]) != 'T' ||
        pace_ascii_toupper(ver_start[3]) != 'P' ||
        ver_start[4] != '/') {
        return (PaceResult){0, NULL, pace_string_new("Bad Request")};
    }

    size_t method_len = (size_t)(sp1 - p);
    size_t target_len = (size_t)(sp2 - target_start);
    const char* qmark = (const char*)memchr(target_start, '?', target_len);

    PaceList* out = pace_list_new(32, pace_release);
    struct PaceString* method_str = pace_http_upper_ascii_str(p, method_len);
    struct PaceString* target_str = pace_string_from_len(target_start, target_len);
    struct PaceString* raw_path_str = qmark
        ? pace_string_from_len(target_start, (size_t)(qmark - target_start))
        : (pace_retain(target_str), target_str);
    struct PaceString* query_str = qmark
        ? pace_string_from_len(qmark + 1, (size_t)(sp2 - (qmark + 1)))
        : pace_string_from_len("", 0);
    struct PaceString* ver_str = pace_http_upper_ascii_str(ver_start, ver_len);

    pace_list_push(out, method_str);
    pace_list_push(out, target_str);
    pace_list_push(out, raw_path_str);
    pace_list_push(out, query_str);
    pace_list_push(out, ver_str);
    pace_release(method_str);
    pace_release(target_str);
    pace_release(raw_path_str);
    pace_release(query_str);
    pace_release(ver_str);

    // Parse headers
    if (line_end) {
        const char* cur = line_end + 2;
        while (cur < end) {
            const char* next_crlf = pace_find_crlf(cur, end);
            const char* h_end = next_crlf ? next_crlf : end;
            if (h_end > cur) {
                if (pace_http_has_forbidden_ctrl(cur, h_end)) {
                    pace_release(out);
                    return (PaceResult){0, NULL, pace_string_new("Bad Request")};
                }
                const char* colon = (const char*)memchr(cur, ':', (size_t)(h_end - cur));
                if (!colon || colon == cur) {
                    pace_release(out);
                    return (PaceResult){0, NULL, pace_string_new("Bad Request")};
                }
                const char* name_end = colon;
                while (name_end > cur && (name_end[-1] == ' ' || name_end[-1] == '\t')) {
                    name_end--;
                }
                const char* name_start = cur;
                while (name_start < name_end && (name_start[0] == ' ' || name_start[0] == '\t')) {
                    name_start++;
                }
                if (name_end <= name_start) {
                    pace_release(out);
                    return (PaceResult){0, NULL, pace_string_new("Bad Request")};
                }
                const char* val_start = colon + 1;
                while (val_start < h_end && (val_start[0] == ' ' || val_start[0] == '\t')) {
                    val_start++;
                }
                const char* val_end = h_end;
                while (val_end > val_start && (val_end[-1] == ' ' || val_end[-1] == '\t')) {
                    val_end--;
                }
                size_t nlen = (size_t)(name_end - name_start);
                struct PaceString* lower_k = pace_http_lower_ascii_str(name_start, nlen);
                struct PaceString* disp_k = pace_string_from_len(name_start, nlen);
                struct PaceString* val_s = pace_string_from_len(val_start, (size_t)(val_end - val_start));
                pace_list_push(out, lower_k);
                pace_list_push(out, disp_k);
                pace_list_push(out, val_s);
                pace_release(lower_k);
                pace_release(disp_k);
                pace_release(val_s);
            }
            if (!next_crlf) break;
            cur = next_crlf + 2;
        }
    }

    return (PaceResult){1, out, NULL};
}

PaceList* pace_http_scan_meta(struct PaceString* head) {
    int expect_continue = 0;
    int is_chunked = 0;
    int cl_seen = 0;
    int cl_conflict = 0;
    const char* cl_start = NULL;
    size_t cl_len = 0;

    if (head && head->data && head->length > 0) {
        const char* p = head->data;
        const char* end = p + head->length;
        const char* line_end = pace_find_crlf(p, end);
        if (line_end) {
            const char* cur = line_end + 2;
            while (cur < end) {
                const char* next_crlf = pace_find_crlf(cur, end);
                const char* h_end = next_crlf ? next_crlf : end;
                if (h_end > cur) {
                    const char* colon = (const char*)memchr(cur, ':', (size_t)(h_end - cur));
                    if (colon && colon > cur) {
                        const char* name_end = colon;
                        while (name_end > cur && (name_end[-1] == ' ' || name_end[-1] == '\t')) {
                            name_end--;
                        }
                        const char* name_start = cur;
                        while (name_start < name_end && (name_start[0] == ' ' || name_start[0] == '\t')) {
                            name_start++;
                        }
                        size_t nlen = (size_t)(name_end - name_start);
                        if (nlen == 6 || nlen == 14 || nlen == 17) {
                            const char* val_start = colon + 1;
                            while (val_start < h_end && (val_start[0] == ' ' || val_start[0] == '\t')) {
                                val_start++;
                            }
                            const char* val_end = h_end;
                            while (val_end > val_start && (val_end[-1] == ' ' || val_end[-1] == '\t')) {
                                val_end--;
                            }
                            size_t vlen = (size_t)(val_end - val_start);
                            if (nlen == 6 && pace_ascii_eq_ci(name_start, nlen, "expect")) {
                                if (pace_ascii_contains_ci(val_start, vlen, "100-continue", 12)) {
                                    expect_continue = 1;
                                }
                            } else if (nlen == 17 && pace_ascii_eq_ci(name_start, nlen, "transfer-encoding")) {
                                if (pace_ascii_contains_ci(val_start, vlen, "chunked", 7)) {
                                    is_chunked = 1;
                                }
                            } else if (nlen == 14 && pace_ascii_eq_ci(name_start, nlen, "content-length")) {
                                if (cl_seen) {
                                    cl_conflict = 1;
                                } else {
                                    cl_seen = 1;
                                    cl_start = val_start;
                                    cl_len = vlen;
                                }
                            }
                        }
                    }
                }
                if (!next_crlf) break;
                cur = next_crlf + 2;
            }
        }
    }

    PaceList* out = pace_list_new(4, pace_release);
    struct PaceString* exp_s = pace_string_from_len(expect_continue ? "1" : "0", 1);
    struct PaceString* chk_s = pace_string_from_len(is_chunked ? "1" : "0", 1);
    struct PaceString* cl_s = cl_conflict
        ? pace_string_new("invalid-duplicate-content-length")
        : (cl_start ? pace_string_from_len(cl_start, cl_len) : pace_string_from_len("", 0));
    pace_list_push(out, exp_s);
    pace_list_push(out, chk_s);
    pace_list_push(out, cl_s);
    pace_release(exp_s);
    pace_release(chk_s);
    pace_release(cl_s);
    return out;
}
