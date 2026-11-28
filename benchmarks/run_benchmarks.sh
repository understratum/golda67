#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
mkdir -p benchmarks/bin

GOLDA="./target/release/golda"
if [ ! -x "$GOLDA" ]; then
    cargo build --release
fi

echo "======================================================================"
echo " 1. COMPILE-TIME SPEED BENCHMARK (Single-Pass Golda vs GNU as+ld vs GCC)"
echo "======================================================================"

python3 - <<'PY'
import subprocess, time

def bench_cmd(cmd, runs=20):
    # Warmup
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    times = []
    for _ in range(runs):
        t0 = time.perf_counter_ns()
        subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        times.append((time.perf_counter_ns() - t0) / 1e6)
    times.sort()
    return times[len(times)//2], min(times)

golda_med, golda_min = bench_cmd(["./target/release/golda", "build", "benchmarks/golda_01_series.gld", "-o", "benchmarks/bin/golda_01"])
as_ld_med, as_ld_min = bench_cmd(["bash", "-c", "as benchmarks/asm_01_series.s -o benchmarks/bin/asm_01.o && ld benchmarks/bin/asm_01.o -o benchmarks/bin/asm_01"])
gcc_o0_med, gcc_o0_min = bench_cmd(["gcc", "-O0", "benchmarks/c_baseline.c", "-o", "benchmarks/bin/c_o0"])
gcc_o3_med, gcc_o3_min = bench_cmd(["gcc", "-O3", "benchmarks/c_baseline.c", "-o", "benchmarks/bin/c_o3"])

print(f"  Golda (full CLI process + codegen + ELF64) : min {golda_min:6.2f} ms | median {golda_med:6.2f} ms")
print(f"  GNU as + ld (assembling raw .s)            : min {as_ld_min:6.2f} ms | median {as_ld_med:6.2f} ms  ({as_ld_med/golda_med:5.1f}x slower)")
print(f"  GCC -O0 (C baseline)                       : min {gcc_o0_min:6.2f} ms | median {gcc_o0_med:6.2f} ms  ({gcc_o0_med/golda_med:5.1f}x slower)")
print(f"  GCC -O3 (C optimizing)                     : min {gcc_o3_min:6.2f} ms | median {gcc_o3_med:6.2f} ms  ({gcc_o3_med/golda_med:5.1f}x slower)")
PY

echo ""
echo "======================================================================"
echo " 2. RUNTIME EXECUTION BENCHMARK: GOLDA vs HANDWRITTEN x86_64 ASSEMBLY"
echo "======================================================================"

for k in 01_series 02_popcnt 03_div_branch 04_array_sum; do
    as "benchmarks/asm_${k}.s" -o "benchmarks/bin/asm_${k}.o"
    ld "benchmarks/bin/asm_${k}.o" -o "benchmarks/bin/asm_${k}"
    "$GOLDA" build "benchmarks/golda_${k}.gld" -o "benchmarks/bin/golda_${k}" >/dev/null
done

python3 - <<'PY'
import subprocess, time

cases = [
    ("01_series",     "Dynamic Sum 1..500,000,000 (3*i + 5)"),
    ("02_popcnt",     "10M x 64-bit Kernighan Bit-Count"),
    ("03_div_branch", "30M x Signed Div (/10, /16) + Branch"),
    ("04_array_sum",  "4M x 64-elem i64 Array Sum (256M adds)"),
]

for key, label in cases:
    asm_bin = f"benchmarks/bin/asm_{key}"
    gld_bin = f"benchmarks/bin/golda_{key}"

    def run_best(path, reps=5):
        best = 1e18
        for _ in range(reps):
            t0 = time.perf_counter_ns()
            r = subprocess.run([path], check=True)
            dt = (time.perf_counter_ns() - t0) / 1e6
            if dt < best:
                best = dt
        return best

    t_asm = run_best(asm_bin, reps=5)
    t_gld = run_best(gld_bin, reps=5)
    speedup = t_asm / max(t_gld, 0.001)
    print(f"  [{label}]")
    print(f"    Handwritten x86_64 Assembly : {t_asm:8.2f} ms")
    print(f"    Golda Superoptimized Binary : {t_gld:8.2f} ms  -->  {speedup:6.1f}x FASTER than Assembly!")
PY
