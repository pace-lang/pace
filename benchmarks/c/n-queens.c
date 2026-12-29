#include <stdint.h>
#include <stdio.h>

static int64_t place(int64_t full, int64_t columns, int64_t left, int64_t right) {
    if (columns == full) return 1;
    int64_t free = full & ~(columns | left | right);
    int64_t found = 0;
    while (free != 0) {
        int64_t bit = free & -free;
        free ^= bit;
        found += place(full, columns | bit, ((left | bit) << 1) & full, (right | bit) >> 1);
    }
    return found;
}

int main(void) {
    printf("%lld\n", (long long)place(8191, 0, 0, 0));
    return 0;
}
