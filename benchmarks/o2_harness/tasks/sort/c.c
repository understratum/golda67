/* O2 harness task "sort" (C). Same semantics and output as golda.gld. */
#include <stdint.h>
#include <stdio.h>

#define N 3000

static inline int64_t black_box_i64(int64_t x) {
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
}

static void bubble(int64_t *a, int64_t n) {
    for (int64_t i = 0; i < n; i++) {
        for (int64_t j = 0; j < n - 1 - i; j++) {
            if (a[j] > a[j + 1]) {
                int64_t t = a[j];
                a[j] = a[j + 1];
                a[j + 1] = t;
            }
        }
    }
}

static int64_t checksum(const int64_t *a, int64_t n) {
    int64_t cs = 0;
    for (int64_t i = 0; i < n; i++) cs = cs + a[i] * (i + 1);
    return cs;
}

static void fill(int64_t *a, int64_t n, int64_t seed) {
    int64_t s = seed;
    for (int64_t i = 0; i < n; i++) {
        s = (s * 1103515245 + 12345) & 0x7fffffff;
        a[i] = s & 0xfffff;
    }
}

int main(void) {
    static int64_t arr[N];
    fill(arr, N, black_box_i64(12345));
    bubble(arr, N);
    printf("sort n=3000 first=%lld last=%lld checksum=%lld\n",
           (long long)arr[0], (long long)arr[N - 1], (long long)checksum(arr, N));
    return 0;
}
