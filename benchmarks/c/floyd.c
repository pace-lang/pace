#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static void shorten(int64_t *d, size_t n) {
    for (size_t k = 0; k < n; k++) {
        for (size_t i = 0; i < n; i++) {
            int64_t first = d[i * n + k];
            for (size_t j = 0; j < n; j++) {
                int64_t through = first + d[k * n + j];
                if (through < d[i * n + j]) {
                    d[i * n + j] = through;
                }
            }
        }
    }
}

int main(void) {
    const size_t n = 700;
    const size_t total_cells = n * n;
    int64_t *d = (int64_t *)malloc(total_cells * sizeof(int64_t));
    if (!d) return 1;
    int64_t state = 42;
    for (size_t i = 0; i < total_cells; i++) {
        state = (state * 1103515245LL + 12345LL) & 2147483647LL;
        d[i] = state % 10000 + 1;
    }
    for (size_t i = 0; i < n; i++) d[i * n + i] = 0;
    shorten(d, n);
    int64_t total = 0;
    for (size_t i = 0; i < total_cells; i++) total += d[i];
    printf("%lld\n", (long long)total);
    free(d);
    return 0;
}
