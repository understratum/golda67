/* O2 harness task "search" (C). Same semantics and output as golda.gld. */
#include <stdint.h>
#include <stdio.h>

#define TN 50000
#define PM 7

static inline int64_t black_box_i64(int64_t x) {
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
}

static void fill(int64_t *t, int64_t n, int64_t seed) {
    int64_t s = seed;
    for (int64_t i = 0; i < n; i++) {
        s = (s * 1103515245 + 12345) & 0x7fffffff;
        t[i] = (s >> 16) & 3;
    }
}

static int64_t count_matches(const int64_t *t, int64_t n, const int64_t *pat, int64_t m) {
    int64_t count = 0;
    for (int64_t i = 0; i < n - m + 1; i++) {
        int ok = 1;
        for (int64_t j = 0; j < m; j++) {
            if (t[i + j] != pat[j]) { ok = 0; break; }
        }
        if (ok) count = count + 1;
    }
    return count;
}

int main(void) {
    static int64_t text[TN];
    int64_t pat[PM] = {0, 1, 2, 3, 0, 1, 2};
    fill(text, TN, black_box_i64(12345));
    int64_t passes = black_box_i64(400);
    int64_t total = 0;
    for (int64_t p = 0; p < passes; p++) {
        total = total + count_matches(text, TN, pat, PM);
    }
    printf("search n=50000 passes=%lld matches=%lld\n", (long long)passes, (long long)total);
    return 0;
}
