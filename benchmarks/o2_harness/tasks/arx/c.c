/* O2 harness task "arx" (C). Same semantics and output as golda.gld. */
#include <stdint.h>
#include <stdio.h>

static inline int64_t black_box_i64(int64_t x) {
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
}

static int64_t rotl32(int64_t x, int64_t r) {
    return ((x << r) | (x >> (32 - r))) & 0xffffffffLL;
}

int main(void) {
    int64_t rounds = black_box_i64(2000000);
    int64_t s[8];
    for (int64_t i = 0; i < 8; i++) {
        s[i] = (i * 0x9e3779b9LL + 0x243f6a88LL) & 0xffffffffLL;
    }
    for (int64_t r = 0; r < rounds; r++) {
        for (int64_t i = 0; i < 8; i++) {
            int64_t a = s[i] + s[(i + 1) & 7];
            s[i] = rotl32((a & 0xffffffffLL) ^ s[(i + 3) & 7], 7);
        }
    }
    printf("arx rounds=%lld digest=%lld %lld\n", (long long)rounds, (long long)s[0], (long long)s[7]);
    return 0;
}
