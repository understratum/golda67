// O2 harness task "search" (Rust). Same semantics and output as golda.gld.
use std::hint::black_box;

const TN: usize = 50000;

fn fill(t: &mut [i64], seed: i64) {
    let mut s = seed;
    for i in 0..t.len() {
        s = (s * 1103515245 + 12345) & 0x7fffffff;
        t[i] = (s >> 16) & 3;
    }
}

fn count_matches(t: &[i64], pat: &[i64]) -> i64 {
    let n = t.len();
    let m = pat.len();
    let mut count: i64 = 0;
    for i in 0..(n - m + 1) {
        let mut ok = true;
        for j in 0..m {
            if t[i + j] != pat[j] {
                ok = false;
                break;
            }
        }
        if ok {
            count = count + 1;
        }
    }
    count
}

fn main() {
    let mut text = vec![0i64; TN];
    fill(&mut text, black_box(12345));
    let pat = [0i64, 1, 2, 3, 0, 1, 2];
    let passes = black_box(400i64);
    let mut total: i64 = 0;
    for _ in 0..passes {
        total = total + count_matches(&text, &pat);
    }
    println!("search n=50000 passes={} matches={}", passes, total);
}
