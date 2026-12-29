#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static inline uint32_t rotr(uint32_t x, uint32_t n) {
    return (x >> n) | (x << (32 - n));
}

static void digest(const uint8_t *message, size_t len, const uint32_t k[64], uint32_t h[8]) {
    uint32_t w[64];
    for (size_t at = 0; at + 64 <= len; at += 64) {
        for (size_t t = 0; t < 16; t++) {
            size_t p = at + t * 4;
            w[t] = ((uint32_t)message[p] << 24) | ((uint32_t)message[p + 1] << 16) |
                   ((uint32_t)message[p + 2] << 8) | (uint32_t)message[p + 3];
        }
        for (size_t t = 16; t < 64; t++) {
            uint32_t x = w[t - 15], y = w[t - 2];
            uint32_t s0 = rotr(x, 7) ^ rotr(x, 18) ^ (x >> 3);
            uint32_t s1 = rotr(y, 17) ^ rotr(y, 19) ^ (y >> 10);
            w[t] = w[t - 16] + s0 + w[t - 7] + s1;
        }
        uint32_t a = h[0], b = h[1], c = h[2], d = h[3];
        uint32_t e = h[4], f = h[5], g = h[6], l = h[7];
        for (size_t t = 0; t < 64; t++) {
            uint32_t s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
            uint32_t ch = (e & f) ^ (~e & g);
            uint32_t t1 = l + s1 + ch + k[t] + w[t];
            uint32_t s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
            uint32_t t2 = s0 + ((a & b) ^ (a & c) ^ (b & c));
            l = g; g = f; f = e; e = d + t1;
            d = c; c = b; b = a; a = t1 + t2;
        }
        h[0] += a; h[1] += b; h[2] += c; h[3] += d;
        h[4] += e; h[5] += f; h[6] += g; h[7] += l;
    }
}

int main(void) {
    const size_t n = 33554432;
    uint8_t *message = (uint8_t *)calloc(n, 1);
    if (!message) return 1;
    for (size_t i = 0; i < n; i += 4099) message[i] = 97;
    static const uint32_t k[64] = {
        1116352408U, 1899447441U, 3049323471U, 3921009573U, 961987163U, 1508970993U, 2453635748U, 2870763221U,
        3624381080U, 310598401U, 607225278U, 1426881987U, 1925078388U, 2162078206U, 2614888103U, 3248222580U,
        3835390401U, 4022224774U, 264347078U, 604807628U, 770255983U, 1249150122U, 1555081692U, 1996064986U,
        2554220882U, 2821834349U, 2952996808U, 3210313671U, 3336571891U, 3584528711U, 113926993U, 338241895U,
        666307205U, 773529912U, 1294757372U, 1396182291U, 1695183700U, 1986661051U, 2177026350U, 2456956037U,
        2730485921U, 2820302411U, 3259730800U, 3345764771U, 3516065817U, 3600352804U, 4094571909U, 275423344U,
        430227734U, 506948616U, 659060556U, 883997877U, 958139571U, 1322822218U, 1537002063U, 1747873779U,
        1955562222U, 2024104815U, 2227730452U, 2361852424U, 2428436474U, 2756734187U, 3204031479U, 3329325298U,
    };
    uint32_t h[8] = {
        1779033703U, 3144134277U, 1013904242U, 2773480762U,
        1359893119U, 2600822924U, 528734635U, 1541459225U,
    };
    digest(message, n, k, h);
    printf("%llu\n", (unsigned long long)((uint64_t)h[0] * 1000003ULL + (uint64_t)h[7]));
    free(message);
    return 0;
}
