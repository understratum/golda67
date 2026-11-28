#include <stdio.h>
#include <stdint.h>

int main(void) {
    int64_t sum = 0;
    for (int64_t i = 1; i <= 1000; i++) {
        sum += i * 3 + 5;
    }
    printf("sum=%lld\n", (long long)sum);
    return 0;
}
