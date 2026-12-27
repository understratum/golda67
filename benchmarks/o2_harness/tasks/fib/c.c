/* O2 harness task "fib" (C). Same semantics and output as golda.gld. */
#include <stdint.h>
#include <stdio.h>

static inline int64_t black_box_i64(int64_t x) {
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
}

static int64_t fib(int64_t n) {
    if (n < 2) return n;
    return fib(n - 1) + fib(n - 2);
}

int main(void) {
    int64_t n = black_box_i64(35);
    printf("fib(%lld) = %lld\n", (long long)n, (long long)fib(n));
    return 0;
}
