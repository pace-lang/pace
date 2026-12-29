#include <stdint.h>
#include <stdio.h>

static int64_t collatz_steps(int64_t start) {
    int64_t n = start;
    int64_t steps = 0;
    while (n != 1) {
        if (n % 2 == 0) {
            n /= 2;
        } else {
            n = n * 3 + 1;
        }
        steps += 1;
    }
    return steps;
}

int main(void) {
    int64_t total = 0;
    for (int64_t i = 1; i <= 1000000LL; i++) {
        total += collatz_steps(i);
    }
    printf("%lld\n", (long long)total);
    return 0;
}
