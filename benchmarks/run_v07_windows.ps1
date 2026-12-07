$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)
New-Item -ItemType Directory -Force -Path "benchmarks\bin" | Out-Null

$Golda = ".\target\release\golda.exe"
if (-not (Test-Path $Golda)) {
    Write-Host "Building Golda v0.7.0 release compiler..." -ForegroundColor Cyan
    cargo build --release
}

# ---------------------------------------------------------------------------
# Write identical C and Rust reference benchmarks into benchmarks\bin\
# ---------------------------------------------------------------------------

@'
#include <stdint.h>
#include <stdlib.h>

static inline int64_t black_box_i64(int64_t x) {
#if defined(__GNUC__) || defined(__clang__)
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
#else
    volatile int64_t v = x;
    return v;
#endif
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
            case 11:
                pc = code[pc + 1];
                break;
            default: return -1;
        }
    }
    return regs[0];
}

#if defined(__GNUC__) || defined(__clang__)
__attribute__((noinline))
#else
__declspec(noinline)
#endif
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
'@ | Set-Content -Encoding Ascii "benchmarks\bin\bench_05.c"

@'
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
'@ | Set-Content -Encoding Ascii "benchmarks\bin\bench_05.rs"

@'
#include <stdint.h>
#include <stdlib.h>

static inline int64_t black_box_i64(int64_t x) {
#if defined(__GNUC__) || defined(__clang__)
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
#else
    volatile int64_t v = x;
    return v;
#endif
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

#if defined(__GNUC__) || defined(__clang__)
__attribute__((noinline))
#else
__declspec(noinline)
#endif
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
'@ | Set-Content -Encoding Ascii "benchmarks\bin\bench_06.c"

@'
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
'@ | Set-Content -Encoding Ascii "benchmarks\bin\bench_06.rs"

@'
#include <stdint.h>
#include <stdlib.h>

static inline int64_t black_box_i64(int64_t x) {
#if defined(__GNUC__) || defined(__clang__)
    __asm__ volatile("" : "+r"(x) : : "memory");
    return x;
#else
    volatile int64_t v = x;
    return v;
#endif
}

static inline const char *black_box_ptr(const char *p) {
#if defined(__GNUC__) || defined(__clang__)
    __asm__ volatile("" : "+r"(p) : : "memory");
    return p;
#else
    const char * volatile vp = p;
    return vp;
#endif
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

#if defined(__GNUC__) || defined(__clang__)
__attribute__((noinline))
#else
__declspec(noinline)
#endif
static int64_t match_regex_vm(const char *text, int64_t n) {
    int64_t pos = 0;
    int64_t pc = 0;
    while (pc >= 0 && pc < 26) {
        switch (REGEX_PROG[pc]) {
            case 0: return pos == n ? 1 : 0;
            case 1: {
                int64_t ch = (pos >= 0 && pos < n) ? (unsigned char)text[pos] : -1;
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
    const char *s_hit_0  = black_box_ptr("abbaaabbc!");
    const char *s_hit_1  = black_box_ptr("babababbc!");
    const char *s_miss_0 = black_box_ptr("abbaaabbx!");
    const char *s_miss_1 = black_box_ptr("babababbz!");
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
'@ | Set-Content -Encoding Ascii "benchmarks\bin\bench_07.c"

@'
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
'@ | Set-Content -Encoding Ascii "benchmarks\bin\bench_07.rs"

Copy-Item "benchmarks\bin\bench_05.c" "benchmarks\bin\bench_05.cpp" -Force
Copy-Item "benchmarks\bin\bench_06.c" "benchmarks\bin\bench_06.cpp" -Force
Copy-Item "benchmarks\bin\bench_07.c" "benchmarks\bin\bench_07.cpp" -Force

$HasGcc   = [bool](Get-Command gcc   -ErrorAction SilentlyContinue)
$HasGpp   = [bool](Get-Command g++   -ErrorAction SilentlyContinue)
$HasClang = [bool](Get-Command clang -ErrorAction SilentlyContinue)
$HasZig   = [bool](Get-Command zig   -ErrorAction SilentlyContinue)
$HasRustc = [bool](Get-Command rustc -ErrorAction SilentlyContinue)

function Measure-BestMs([scriptblock]$Action, [int]$Reps = 5) {
    & $Action
    if ($LASTEXITCODE -ne 0) { throw "Benchmark command exited with non-zero code $LASTEXITCODE" }
    $best = [double]::PositiveInfinity
    for ($r = 0; $r -lt $Reps; $r++) {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        & $Action
        $sw.Stop()
        if ($LASTEXITCODE -ne 0) { throw "Benchmark command exited with non-zero code $LASTEXITCODE" }
        $ms = $sw.Elapsed.TotalMilliseconds
        if ($ms -lt $best) { $best = $ms }
    }
    return $best
}

Write-Host "==============================================================================" -ForegroundColor Cyan
Write-Host " GOLDA v0.7.0 WINDOWS x86_64 PE32+ FUTAMURA BENCHMARK vs C / C++ / ZIG / RUST" -ForegroundColor Cyan
Write-Host "==============================================================================" -ForegroundColor Cyan

& $Golda build -native benchmarks\golda_05_futamura_simd_shader.gld -o benchmarks\bin\gld_05.exe | Out-Null
& $Golda build -native benchmarks\golda_06_futamura_cyclic_vm.gld   -o benchmarks\bin\gld_06.exe | Out-Null
& $Golda build -native benchmarks\golda_07_futamura_cogen_regex.gld -o benchmarks\bin\gld_07.exe | Out-Null

foreach ($id in @("05", "06", "07")) {
    if ($HasGcc)   { gcc -O3 -march=native "benchmarks\bin\bench_$id.c" -o "benchmarks\bin\c_$id.exe" }
    if ($HasGpp)   { g++ -O3 -march=native "benchmarks\bin\bench_$id.cpp" -o "benchmarks\bin\cpp_$id.exe" }
    if ($HasClang) { clang -O3 -march=native "benchmarks\bin\bench_$id.c" -o "benchmarks\bin\clang_$id.exe" }
    if ($HasZig)   { zig cc -O3 -march=native "benchmarks\bin\bench_$id.c" -o "benchmarks\bin\zig_$id.exe" }
    if ($HasRustc) { rustc -C opt-level=3 -C target-cpu=native -C codegen-units=1 "benchmarks\bin\bench_$id.rs" -o "benchmarks\bin\rs_$id.exe" }
}

Write-Host "`n[Compile-Time] Full CLI -> Standalone Windows PE32+ .exe on [05] Shader VM (best of 5)" -ForegroundColor Yellow
$ctGld = Measure-BestMs { & $Golda build -native benchmarks\golda_05_futamura_simd_shader.gld -o benchmarks\bin\gld_05.exe | Out-Null }
Write-Host ("  Golda v0.7.0 (-native, default -O3) : {0,8:F2} ms" -f $ctGld) -ForegroundColor Green
if ($HasGcc) {
    $ct = Measure-BestMs { gcc -O3 -march=native benchmarks\bin\bench_05.c -o benchmarks\bin\c_05.exe }
    Write-Host ("  C     (gcc -O3 -march=native)       : {0,8:F2} ms  ({1,6:F2}x slower compile)" -f $ct, ($ct / $ctGld))
}
if ($HasClang) {
    $ct = Measure-BestMs { clang -O3 -march=native benchmarks\bin\bench_05.c -o benchmarks\bin\clang_05.exe }
    Write-Host ("  Clang (clang -O3 -march=native)     : {0,8:F2} ms  ({1,6:F2}x slower compile)" -f $ct, ($ct / $ctGld))
}
if ($HasZig) {
    $ct = Measure-BestMs { zig cc -O3 -march=native benchmarks\bin\bench_05.c -o benchmarks\bin\zig_05.exe }
    Write-Host ("  Zig   (zig cc -O3 -march=native)    : {0,8:F2} ms  ({1,6:F2}x slower compile)" -f $ct, ($ct / $ctGld))
}
if ($HasRustc) {
    $ct = Measure-BestMs { rustc -C opt-level=3 -C target-cpu=native -C codegen-units=1 benchmarks\bin\bench_05.rs -o benchmarks\bin\rs_05.exe }
    Write-Host ("  Rust  (rustc -O3 target-cpu=native) : {0,8:F2} ms  ({1,6:F2}x slower compile)" -f $ct, ($ct / $ctGld))
}

$Suites = @(
    @{ Id = '05'; Title = 'Bytecode Shader Pipeline (128M VM evals -> 2nd Futamura + AVX2 SIMD)' },
    @{ Id = '06'; Title = 'Cyclic Turing-Complete Collatz VM (2M runs -> Direct LIR CFG + Array SROA)' },
    @{ Id = '07'; Title = 'Bytecode Regex `(a|b)+c!` (10M matches -> 3rd Futamura `cogen` DFA)' }
)

foreach ($s in $Suites) {
    $sid = $s.Id
    $tGld = Measure-BestMs { & ".\benchmarks\bin\gld_$sid.exe" }
    Write-Host ("`n[{0}] {1}" -f $sid, $s.Title) -ForegroundColor Yellow
    Write-Host ("  Golda v0.7.0 (-native, PE32+ .exe)  : {0,8:F2} ms" -f $tGld) -ForegroundColor Green
    if ($HasGcc) {
        $t = Measure-BestMs { & ".\benchmarks\bin\c_$sid.exe" }
        Write-Host ("  C     (gcc -O3 -march=native)       : {0,8:F2} ms  ({1,6:F2}x slower than Golda)" -f $t, ($t / $tGld))
    }
    if ($HasGpp) {
        $t = Measure-BestMs { & ".\benchmarks\bin\cpp_$sid.exe" }
        Write-Host ("  C++   (g++ -O3 -march=native)       : {0,8:F2} ms  ({1,6:F2}x slower than Golda)" -f $t, ($t / $tGld))
    }
    if ($HasClang) {
        $t = Measure-BestMs { & ".\benchmarks\bin\clang_$sid.exe" }
        Write-Host ("  Clang (clang -O3 -march=native)     : {0,8:F2} ms  ({1,6:F2}x slower than Golda)" -f $t, ($t / $tGld))
    }
    if ($HasZig) {
        $t = Measure-BestMs { & ".\benchmarks\bin\zig_$sid.exe" }
        Write-Host ("  Zig   (zig cc -O3 -march=native)    : {0,8:F2} ms  ({1,6:F2}x slower than Golda)" -f $t, ($t / $tGld))
    }
    if ($HasRustc) {
        $t = Measure-BestMs { & ".\benchmarks\bin\rs_$sid.exe" }
        Write-Host ("  Rust  (rustc -O3 target-cpu=native) : {0,8:F2} ms  ({1,6:F2}x slower than Golda)" -f $t, ($t / $tGld))
    }
}
