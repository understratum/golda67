#!/usr/bin/env bash
# Diagnostic runner for CI: compile page_mapping.gld for linux-aarch64 and
# linux-riscv64 at O0..O3 and emulate each ELF under Unicorn. Output goes to
# stdout and to $OUT (default benchmarks/p9_qemu/probe_out.txt).
set -u
OUT=${OUT:-benchmarks/p9_qemu/probe_out.txt}
GOLDA=${GOLDA:-./target/release/golda}
SRC=${SRC:-benchmarks/p9_qemu/page_mapping.gld}
: > "$OUT"
exec > >(tee -a "$OUT") 2>&1
echo "source=$SRC golda=$($GOLDA --version 2>/dev/null | head -1)"
echo "=== SIR dump (O0) of $SRC"
cp benchmarks/p9_qemu/dump_sir.rs examples/p9_dump_sir.rs
cargo run --quiet --release --example p9_dump_sir -- "$SRC" 2>&1
rm -f examples/p9_dump_sir.rs
for target in linux-aarch64 linux-riscv64; do
  case $target in linux-aarch64) arch=aarch64;; linux-riscv64) arch=riscv64;; esac
  for O in 0 1 2 3; do
    elf=/tmp/pm_${arch}_O${O}.elf
    echo "=== build $target -O$O"
    $GOLDA build -O$O --target $target "$SRC" -o "$elf"
    echo "build_rc=$?"
    echo "=== emulate $arch -O$O"
    python3 benchmarks/p9_qemu/unicorn_linux_svc.py $arch "$elf"
    echo "emulate_rc=$?"
  done
done
