#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    const int64_t n = 1000000;
    int64_t total = 0;
    for (int64_t round = 0; round < 500; round++) {
        int64_t *values = (int64_t *)malloc((size_t)n * sizeof(int64_t));
        if (!values) return 1;
        for (int64_t i = 0; i < n; i++) {
            values[i] = (i * 17 + round) % 997;
        }
        int64_t sum = 0;
        for (int64_t k = 0; k < n; k++) {
            sum += values[k];
        }
        total += sum;
        free(values);
    }
    printf("%lld\n", (long long)total);
    return 0;
}
