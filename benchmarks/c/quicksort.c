#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static void quick(int64_t *a, size_t low0, size_t high0) {
    size_t low = low0;
    size_t high = high0;
    while (low < high) {
        int64_t pivot = a[low + ((high - low) >> 1)];
        size_t i = low;
        size_t j = high;
        while (i <= j) {
            while (a[i] < pivot) i++;
            while (a[j] > pivot) j--;
            if (i <= j) {
                int64_t held = a[i];
                a[i] = a[j];
                a[j] = held;
                i++;
                if (j == 0) break;
                j--;
            }
        }
        if (j < low + (high - i)) {
            if (low < j) quick(a, low, j);
            low = i;
        } else {
            if (i < high) quick(a, i, high);
            high = j;
        }
    }
}

int main(void) {
    const size_t n = 2000000;
    int64_t *a = (int64_t *)malloc(n * sizeof(int64_t));
    if (!a) return 1;
    int64_t state = 42;
    for (size_t i = 0; i < n; i++) {
        state = (state * 1103515245LL + 12345LL) & 2147483647LL;
        a[i] = state;
    }
    quick(a, 0, n - 1);
    int64_t checksum = 0;
    for (size_t i = 0; i < n; i++) {
        if (i > 0 && a[i - 1] > a[i]) {
            free(a);
            return 2;
        }
        checksum = (checksum * 31 + a[i]) & 2147483647LL;
    }
    printf("%lld\n", (long long)checksum);
    free(a);
    return 0;
}
