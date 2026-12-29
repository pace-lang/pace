#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static int64_t sum_passes(const int64_t *values, size_t n, int64_t passes) {
    int64_t sum = 0;
    for (int64_t pass = 0; pass < passes; pass++) {
        for (size_t i = 0; i < n; i++) {
            sum += values[i];
        }
    }
    return sum;
}

int main(void) {
    const size_t n = 1000000;
    int64_t *values = (int64_t *)malloc(n * sizeof(int64_t));
    if (!values) return 1;
    for (size_t i = 0; i < n; i++) {
        values[i] = ((int64_t)i * 17 + 3) % 997;
    }
    printf("%lld\n", (long long)sum_passes(values, n, 500));
    free(values);
    return 0;
}
