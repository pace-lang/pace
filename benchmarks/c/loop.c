#include <stdint.h>
#include <stdio.h>

static int64_t lcg(int64_t count, int64_t seed) {
    int64_t n = count;
    int64_t state = seed;
    while (n > 0) {
        state = (state * 1103515245LL + 12345LL) & 2147483647LL;
        n -= 1;
    }
    return state;
}

int main(void) {
    printf("%lld\n", (long long)lcg(50000000LL, 42LL));
    return 0;
}
