// O2 harness task "arx" (Rust). Same semantics and output as golda.gld.
use std::hint::black_box;

fn rotl32(x: i64, r: i64) -> i64 {
    ((x << r) | (x >> (32 - r))) & 0xffff_ffff
}

fn main() {
    let rounds = black_box(2000000i64);
    let mut s = [0i64; 8];
    for i in 0..8i64 {
        s[i as usize] = (i * 0x9e37_79b9 + 0x243f_6a88) & 0xffff_ffff;
    }
    for _ in 0..rounds {
        for i in 0..8usize {
            let a = s[i] + s[(i + 1) & 7];
            s[i] = rotl32((a & 0xffff_ffff) ^ s[(i + 3) & 7], 7);
        }
    }
    println!("arx rounds={} digest={} {}", rounds, s[0], s[7]);
}
