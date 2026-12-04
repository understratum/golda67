#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."
mkdir -p benchmarks/bin

GOLDA="./target/release/golda"
if [ ! -x "$GOLDA" ]; then
    cargo build --release
fi

# ---------------------------------------------------------------------------
# Write identical C, C++, and Rust implementations into benchmarks/bin/
# ---------------------------------------------------------------------------

cat > benchmarks/bin/bench_05.c <<'EOF'
#include <stdint.h>
#include <stdlib.h>

static inline int64_t black_box_i64(int64_t x) {
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
}

static const int64_t SHADER_PROG[16] = {
    5, 2, 0, 4,
    11, 10,
    6, 2, 2, 9999,
    6, 3, 2, 9,
    0, 3
};

static inline int64_t exec_reg_vm(const int64_t *code, int64_t len, int64_t a, int64_t b) {
    int64_t regs[4] = {a, b, 0, 0};
    int64_t pc = 0;
    while (pc >= 0 && pc < len) {
        int64_t op = code[pc];
        switch (op) {
            case 0: return regs[code[pc + 1] & 3];
            case 5:
                regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] * code[pc + 3];
                pc += 4;
                break;
            case 6:
                regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] + code[pc + 3];
                pc += 4;
                break;
            case 11:
                pc = code[pc + 1];
                break;
            default: return -1;
        }
    }
    return regs[0];
}

__attribute__((noinline))
static int64_t run_shader_pass(const int64_t *data, int64_t n) {
    int64_t acc = 0;
    for (int64_t i = 0; i < n; i++) {
        acc += exec_reg_vm(SHADER_PROG, 16, data[i], 0);
    }
    return acc;
}

int main(void) {
    int64_t samples[64];
    int64_t seed = black_box_i64(1);
    for (int64_t i = 0; i < 64; i++) {
        samples[i] = (i + seed) * 10;
    }
    int64_t passes = black_box_i64(2000000);
    int64_t total = 0;
    for (int64_t p = 0; p < passes; p++) {
        samples[0] = p & 1;
        total += run_shader_pass(samples, 64);
    }
    if (total != 167476000000LL) abort();
    return 0;
}
EOF

cp benchmarks/bin/bench_05.c benchmarks/bin/bench_05.cpp

cat > benchmarks/bin/bench_05.rs <<'EOF'
use std::hint::black_box;

const SHADER_PROG: [i64; 16] = [
    5, 2, 0, 4,
    11, 10,
    6, 2, 2, 9999,
    6, 3, 2, 9,
    0, 3,
];

#[inline(always)]
fn exec_reg_vm(code: &[i64], a: i64, b: i64) -> i64 {
    let mut regs = [a, b, 0, 0];
    let mut pc: isize = 0;
    let len = code.len() as isize;
    while pc >= 0 && pc < len {
        let upc = pc as usize;
        match code[upc] {
            0 => return regs[(code[upc + 1] & 3) as usize],
            5 => {
                regs[(code[upc + 1] & 3) as usize] = regs[(code[upc + 2] & 3) as usize].wrapping_mul(code[upc + 3]);
                pc += 4;
            }
            6 => {
                regs[(code[upc + 1] & 3) as usize] = regs[(code[upc + 2] & 3) as usize].wrapping_add(code[upc + 3]);
                pc += 4;
            }
            11 => {
                pc = code[upc + 1] as isize;
            }
            _ => return -1,
        }
    }
    regs[0]
}

#[inline(never)]
fn run_shader_pass(data: &[i64]) -> i64 {
    let mut acc: i64 = 0;
    for &x in data {
        acc = acc.wrapping_add(exec_reg_vm(&SHADER_PROG, x, 0));
    }
    acc
}

fn main() {
    let mut samples = [0i64; 64];
    let seed = black_box(1i64);
    for i in 0..64 {
        samples[i] = (i as i64 + seed) * 10;
    }
    let passes = black_box(2_000_000usize);
    let mut total: i64 = 0;
    for p in 0..passes {
        samples[0] = (p & 1) as i64;
        total = total.wrapping_add(run_shader_pass(&samples));
    }
    assert_eq!(total, 167_476_000_000);
}
EOF

cat > benchmarks/bin/bench_06.c <<'EOF'
#include <stdint.h>
#include <stdlib.h>

static inline int64_t black_box_i64(int64_t x) {
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
}

static const int64_t COLLATZ_PROG[35] = {
    6, 2, 0, -1,
    9, 2, 33,
    6, 1, 1, 1,
    7, 2, 0, 1,
    9, 2, 28,
    5, 0, 0, 3,
    6, 0, 0, 1,
    11, 0,
    8, 0, 0,
    11, 0,
    0, 1
};

__attribute__((noinline))
static int64_t exec_collatz_vm(int64_t a, int64_t b) {
    const int64_t *code = COLLATZ_PROG;
    int64_t regs[4] = {a, b, 0, 0};
    int64_t pc = 0;
    while (pc >= 0 && pc < 35) {
        switch (code[pc]) {
            case 0: return regs[code[pc + 1] & 3];
            case 5:
                regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] * code[pc + 3];
                pc += 4;
                break;
            case 6:
                regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] + code[pc + 3];
                pc += 4;
                break;
            case 7:
                regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] & code[pc + 3];
                pc += 4;
                break;
            case 8:
                regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] >> 1;
                pc += 3;
                break;
            case 9:
                if (regs[code[pc + 1] & 3] == 0) pc = code[pc + 2];
                else pc += 3;
                break;
            case 11:
                pc = code[pc + 1];
                break;
            default: return -1;
        }
    }
    return regs[0];
}

int main(void) {
    int64_t base = black_box_i64(27);
    int64_t runs = black_box_i64(2000000);
    int64_t total = 0;
    for (int64_t k = 0; k < runs; k++) {
        total += exec_collatz_vm(base + (k & 1), 0);
    }
    if (total != 129000000LL) abort();
    return 0;
}
EOF

cp benchmarks/bin/bench_06.c benchmarks/bin/bench_06.cpp

cat > benchmarks/bin/bench_06.rs <<'EOF'
use std::hint::black_box;

const COLLATZ_PROG: [i64; 35] = [
    6, 2, 0, -1,
    9, 2, 33,
    6, 1, 1, 1,
    7, 2, 0, 1,
    9, 2, 28,
    5, 0, 0, 3,
    6, 0, 0, 1,
    11, 0,
    8, 0, 0,
    11, 0,
    0, 1,
];

#[inline(never)]
fn exec_collatz_vm(a: i64, b: i64) -> i64 {
    let code = &COLLATZ_PROG;
    let mut regs = [a, b, 0, 0];
    let mut pc: isize = 0;
    while pc >= 0 && pc < 35 {
        let upc = pc as usize;
        match code[upc] {
            0 => return regs[(code[upc + 1] & 3) as usize],
            5 => {
                regs[(code[upc + 1] & 3) as usize] = regs[(code[upc + 2] & 3) as usize].wrapping_mul(code[upc + 3]);
                pc += 4;
            }
            6 => {
                regs[(code[upc + 1] & 3) as usize] = regs[(code[upc + 2] & 3) as usize].wrapping_add(code[upc + 3]);
                pc += 4;
            }
            7 => {
                regs[(code[upc + 1] & 3) as usize] = regs[(code[upc + 2] & 3) as usize] & code[upc + 3];
                pc += 4;
            }
            8 => {
                regs[(code[upc + 1] & 3) as usize] = regs[(code[upc + 2] & 3) as usize] >> 1;
                pc += 3;
            }
            9 => {
                if regs[(code[upc + 1] & 3) as usize] == 0 {
                    pc = code[upc + 2] as isize;
                } else {
                    pc += 3;
                }
            }
            11 => {
                pc = code[upc + 1] as isize;
            }
            _ => return -1,
        }
    }
    regs[0]
}

fn main() {
    let base = black_box(27i64);
    let runs = black_box(2_000_000i64);
    let mut total: i64 = 0;
    let mut k = 0i64;
    while k < runs {
        total = total.wrapping_add(exec_collatz_vm(base + (k & 1), 0));
        k += 1;
    }
    assert_eq!(total, 129_000_000);
}
EOF

cat > benchmarks/bin/bench_07.c <<'EOF'
#include <stdint.h>
#include <stdlib.h>

static inline int64_t black_box_i64(int64_t x) {
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
}

static const int64_t REGEX_PROG[26] = {
    1, 97, 8, 4,
    1, 98, 8, 24,
    1, 97, 8, 12,
    1, 98, 8, 16,
    1, 99, 20, 24,
    1, 33, 25, 24,
    2,
    0
};

__attribute__((noinline))
static int64_t match_regex_vm(const uint8_t *text, int64_t n) {
    int64_t pos = 0;
    int64_t pc = 0;
    while (pc >= 0 && pc < 26) {
        switch (REGEX_PROG[pc]) {
            case 0: return pos == n ? 1 : 0;
            case 1: {
                int64_t ch = (pos >= 0 && pos < n) ? (int64_t)text[pos] : -1;
                if (ch == REGEX_PROG[pc + 1]) {
                    pos += 1;
                    pc = REGEX_PROG[pc + 2];
                } else {
                    pc = REGEX_PROG[pc + 3];
                }
                break;
            }
            default: return 0;
        }
    }
    return 0;
}

int main(void) {
    const uint8_t *s_hit_0  = black_box_i64(1) == 1 ? (const uint8_t *)"abbaaabbc!" : (const uint8_t *)"zz";
    const uint8_t *s_hit_1  = black_box_i64(1) == 1 ? (const uint8_t *)"babababbc!" : (const uint8_t *)"zz";
    const uint8_t *s_miss_0 = black_box_i64(1) == 1 ? (const uint8_t *)"abbaaabbx!" : (const uint8_t *)"ac!";
    const uint8_t *s_miss_1 = black_box_i64(1) == 1 ? (const uint8_t *)"babababbz!" : (const uint8_t *)"bc!";
    int64_t len = black_box_i64(10);
    int64_t runs = black_box_i64(5000000);
    int64_t hits = 0;
    for (int64_t i = 0; i < runs; i++) {
        if ((i & 1) == 0) {
            hits += match_regex_vm(s_hit_0, len) + match_regex_vm(s_miss_0, len);
        } else {
            hits += match_regex_vm(s_hit_1, len) + match_regex_vm(s_miss_1, len);
        }
    }
    if (hits != 5000000LL) abort();
    return 0;
}
EOF

cp benchmarks/bin/bench_07.c benchmarks/bin/bench_07.cpp

cat > benchmarks/bin/bench_07.rs <<'EOF'
use std::hint::black_box;

const REGEX_PROG: [i64; 26] = [
    1, 97, 8, 4,
    1, 98, 8, 24,
    1, 97, 8, 12,
    1, 98, 8, 16,
    1, 99, 20, 24,
    1, 33, 25, 24,
    2,
    0,
];

#[inline(never)]
fn match_regex_vm(text: &[u8]) -> i64 {
    let mut pos: usize = 0;
    let mut pc: isize = 0;
    let n = text.len();
    while pc >= 0 && pc < 26 {
        let upc = pc as usize;
        match REGEX_PROG[upc] {
            0 => return if pos == n { 1 } else { 0 },
            1 => {
                let ch = if pos < n { text[pos] as i64 } else { -1 };
                if ch == REGEX_PROG[upc + 1] {
                    pos += 1;
                    pc = REGEX_PROG[upc + 2] as isize;
                } else {
                    pc = REGEX_PROG[upc + 3] as isize;
                }
            }
            _ => return 0,
        }
    }
    0
}

fn main() {
    let s_hit_0: &[u8] = if black_box(1) == 1 { b"abbaaabbc!" } else { b"zz" };
    let s_hit_1: &[u8] = if black_box(1) == 1 { b"babababbc!" } else { b"zz" };
    let s_miss_0: &[u8] = if black_box(1) == 1 { b"abbaaabbx!" } else { b"ac!" };
    let s_miss_1: &[u8] = if black_box(1) == 1 { b"babababbz!" } else { b"bc!" };
    let runs = black_box(5_000_000usize);
    let mut hits: i64 = 0;
    for i in 0..runs {
        if (i & 1) == 0 {
            hits += match_regex_vm(s_hit_0) + match_regex_vm(s_miss_0);
        } else {
            hits += match_regex_vm(s_hit_1) + match_regex_vm(s_miss_1);
        }
    }
    assert_eq!(hits, 5_000_000);
}
EOF

echo "=============================================================================="
echo " GOLDA v0.7.0 COMPLETE FUTAMURA PROJECTION ENGINE vs C / C++ / ZIG / RUST"
echo "=============================================================================="

HAS_GCC=0; command -v gcc   >/dev/null 2>&1 && HAS_GCC=1
HAS_GPP=0; command -v g++   >/dev/null 2>&1 && HAS_GPP=1
HAS_ZIG=0; command -v zig   >/dev/null 2>&1 && HAS_ZIG=1
HAS_RSC=0; command -v rustc >/dev/null 2>&1 && HAS_RSC=1

"$GOLDA" build -O3 -native benchmarks/golda_05_futamura_simd_shader.gld -o benchmarks/bin/gld_05 >/dev/null
"$GOLDA" build -O3 -native benchmarks/golda_06_futamura_cyclic_vm.gld   -o benchmarks/bin/gld_06 >/dev/null
"$GOLDA" build -O3 -native benchmarks/golda_07_futamura_cogen_regex.gld -o benchmarks/bin/gld_07 >/dev/null

for id in 05 06 07; do
    if [ "$HAS_GCC" -eq 1 ]; then
        gcc -O3 -march=native -flto "benchmarks/bin/bench_${id}.c" -o "benchmarks/bin/c_${id}"
    fi
    if [ "$HAS_GPP" -eq 1 ]; then
        g++ -O3 -march=native -flto "benchmarks/bin/bench_${id}.cpp" -o "benchmarks/bin/cpp_${id}"
    fi
    if [ "$HAS_ZIG" -eq 1 ]; then
        zig cc -O3 -march=native "benchmarks/bin/bench_${id}.c" -o "benchmarks/bin/zig_${id}"
    fi
    if [ "$HAS_RSC" -eq 1 ]; then
        rustc -C opt-level=3 -C target-cpu=native -C codegen-units=1 -C panic=abort "benchmarks/bin/bench_${id}.rs" -o "benchmarks/bin/rs_${id}"
    fi
done

HAS_GCC="$HAS_GCC" HAS_GPP="$HAS_GPP" HAS_ZIG="$HAS_ZIG" HAS_RSC="$HAS_RSC" GOLDA="$GOLDA" python3 - <<'PY'
import os, subprocess, time

golda = os.environ["GOLDA"]
has_gcc = os.environ["HAS_GCC"] == "1"
has_gpp = os.environ["HAS_GPP"] == "1"
has_zig = os.environ["HAS_ZIG"] == "1"
has_rsc = os.environ["HAS_RSC"] == "1"

def best_cmd_ms(cmd, reps=5):
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    best = 1e18
    for _ in range(reps):
        t0 = time.perf_counter_ns()
        subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        dt = (time.perf_counter_ns() - t0) / 1e6
        if dt < best:
            best = dt
    return best

print("\n[Compile-Time] Full CLI -> Standalone Native ELF64 on [05] Shader VM (best of 5)")
ct_gld = best_cmd_ms([golda, "build", "-O3", "-native", "benchmarks/golda_05_futamura_simd_shader.gld", "-o", "benchmarks/bin/gld_05"])
print(f"  Golda v0.7.0 (-O3 -native + Alive2) : {ct_gld:8.2f} ms")
if has_gcc:
    ct = best_cmd_ms(["gcc", "-O3", "-march=native", "-flto", "benchmarks/bin/bench_05.c", "-o", "benchmarks/bin/c_05"])
    print(f"  C   (gcc -O3 -march=native -flto)   : {ct:8.2f} ms  ({ct/ct_gld:6.2f}x slower compile)")
if has_gpp:
    ct = best_cmd_ms(["g++", "-O3", "-march=native", "-flto", "benchmarks/bin/bench_05.cpp", "-o", "benchmarks/bin/cpp_05"])
    print(f"  C++ (g++ -O3 -march=native -flto)   : {ct:8.2f} ms  ({ct/ct_gld:6.2f}x slower compile)")
if has_zig:
    ct = best_cmd_ms(["zig", "cc", "-O3", "-march=native", "benchmarks/bin/bench_05.c", "-o", "benchmarks/bin/zig_05"])
    print(f"  Zig (zig cc -O3 -march=native)      : {ct:8.2f} ms  ({ct/ct_gld:6.2f}x slower compile)")
if has_rsc:
    ct = best_cmd_ms(["rustc", "-C", "opt-level=3", "-C", "target-cpu=native", "-C", "codegen-units=1", "-C", "panic=abort", "benchmarks/bin/bench_05.rs", "-o", "benchmarks/bin/rs_05"])
    print(f"  Rust (rustc -O3 target-cpu=native)  : {ct:8.2f} ms  ({ct/ct_gld:6.2f}x slower compile)")

suites = [
    ("05", "Bytecode Shader Pipeline (128M VM evals -> 2nd Futamura + AVX2 SIMD)"),
    ("06", "Cyclic Turing-Complete Collatz VM (2M runs -> Direct LIR CFG + Array SROA)"),
    ("07", "Bytecode Regex `(a|b)+c!` (10M matches -> 3rd Futamura `cogen` DFA)"),
]

for sid, title in suites:
    t_gld = best_cmd_ms([f"benchmarks/bin/gld_{sid}"])
    print(f"\n[{sid}] {title}")
    print(f"  Golda v0.7.0 (-O3 -native)          : {t_gld:8.2f} ms")
    if has_gcc:
        t_c = best_cmd_ms([f"benchmarks/bin/c_{sid}"])
        print(f"  C   (gcc -O3 -march=native -flto)   : {t_c:8.2f} ms  ({t_c/t_gld:6.2f}x slower than Golda)")
    if has_gpp:
        t_cpp = best_cmd_ms([f"benchmarks/bin/cpp_{sid}"])
        print(f"  C++ (g++ -O3 -march=native -flto)   : {t_cpp:8.2f} ms  ({t_cpp/t_gld:6.2f}x slower than Golda)")
    if has_zig:
        t_zig = best_cmd_ms([f"benchmarks/bin/zig_{sid}"])
        print(f"  Zig (zig cc -O3 -march=native)      : {t_zig:8.2f} ms  ({t_zig/t_gld:6.2f}x slower than Golda)")
    if has_rsc:
        t_rs = best_cmd_ms([f"benchmarks/bin/rs_{sid}"])
        print(f"  Rust (rustc -O3 target-cpu=native)  : {t_rs:8.2f} ms  ({t_rs/t_gld:6.2f}x slower than Golda)")
PY
