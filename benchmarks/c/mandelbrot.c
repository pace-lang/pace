#include <stdint.h>
#include <stdio.h>

static int64_t steps(double cx, double cy, int64_t limit) {
    double x = 0.0, y = 0.0;
    int64_t n = 0;
    while (n < limit) {
        double xx = x * x;
        double yy = y * y;
        if (xx + yy > 4.0) return n;
        y = 2.0 * x * y + cy;
        x = xx - yy + cx;
        n += 1;
    }
    return n;
}

int main(void) {
    const int64_t size = 1200;
    int64_t total = 0;
    double cy = -1.5;
    for (int64_t row = 0; row < size; row++) {
        double cx = -2.0;
        for (int64_t col = 0; col < size; col++) {
            total += steps(cx, cy, 400);
            cx += 0.0025;
        }
        cy += 0.0025;
    }
    printf("%lld\n", (long long)total);
    return 0;
}
