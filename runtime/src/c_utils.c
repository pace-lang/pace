#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#include "../pace_runtime.h"

struct PaceString* pace_format_string(const char* fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int size = vsnprintf(NULL, 0, fmt, args);
    va_end(args);
    if (size < 0) {
        abort();
    }

    struct PaceString* s = pace_string_alloc((size_t)size);
    va_start(args, fmt);
    vsnprintf(s->data, (size_t)size + 1, fmt, args);
    va_end(args);

    return s;
}

int pace_rt_printf(const char* fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int res = vprintf(fmt, args);
    va_end(args);
    return res;
}

int pace_rt_eprintf(const char* fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int res = vfprintf(stderr, fmt, args);
    va_end(args);
    fflush(stderr);
    return res;
}
