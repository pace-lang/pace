#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint64_t sieve(size_t n) {
    uint8_t *composite = (uint8_t *)calloc(n, 1);
    if (!composite) return 0;
    for (size_t p = 2; p * p < n; p++) {
        if (composite[p] == 0) {
            for (size_t j = p * p; j < n; j += p) {
                composite[j] = 1;
            }
        }
    }
    uint64_t count = 0;
    uint64_t sum = 0;
    for (size_t i = 2; i < n; i++) {
        if (composite[i] == 0) {
            count += 1;
            sum += i;
        }
    }
    free(composite);
    return count ^ sum;
}

int main(void) {
    printf("%llu\n", (unsigned long long)sieve(50000000));
    return 0;
}
