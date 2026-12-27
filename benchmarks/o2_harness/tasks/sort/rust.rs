// O2 harness task "sort" (Rust). Same semantics and output as golda.gld.
use std::hint::black_box;

const N: usize = 3000;

fn bubble(a: &mut [i64]) {
    let n = a.len();
    for i in 0..n {
        for j in 0..(n - 1 - i) {
            if a[j] > a[j + 1] {
                a.swap(j, j + 1);
            }
        }
    }
}

fn checksum(a: &[i64]) -> i64 {
    let mut cs: i64 = 0;
    for i in 0..a.len() {
        cs = cs + a[i] * (i as i64 + 1);
    }
    cs
}

fn fill(a: &mut [i64], seed: i64) {
    let mut s = seed;
    for i in 0..a.len() {
        s = (s * 1103515245 + 12345) & 0x7fffffff;
        a[i] = s & 0xfffff;
    }
}

fn main() {
    let mut arr = [0i64; N];
    fill(&mut arr, black_box(12345));
    bubble(&mut arr);
    println!("sort n=3000 first={} last={} checksum={}", arr[0], arr[N - 1], checksum(&arr));
}
