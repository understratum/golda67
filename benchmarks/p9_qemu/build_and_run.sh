#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

OUT="tmp_bench/p9_qemu"
LOGS="$OUT/logs"
mkdir -p "$OUT" "$LOGS"

status=0

build_page_mapping() {
  local target="$1"
  local output="$2"
  local log="$3"
  local code=0

  ./target/release/golda build benchmarks/p9_qemu/page_mapping.gld \
    --target "$target" -o "$output" >"$log" 2>&1 || code=$?
  if [[ "$code" -ne 0 ]]; then
    echo "BUILD_FAILED fixture=page_mapping target=$target exit=$code log=$log"
    return 1
  fi
  echo "BUILD_OK fixture=page_mapping target=$target output=$output"
}

build_cross_add_mul() {
  local target="$1"
  local output="$2"
  local log="$3"
  local code=0

  ./target/release/golda build -O0 benchmarks/p9_qemu/cross_add_mul.gld \
    --target "$target" -o "$output" >"$log" 2>&1 || code=$?
  if [[ "$code" -ne 0 ]]; then
    echo "BUILD_FAILED fixture=cross_add_mul target=$target exit=$code log=$log"
    return 1
  fi
  echo "BUILD_OK fixture=cross_add_mul target=$target output=$output"
}

check_machine() {
  local binary="$1"
  local expected="$2"
  local log="$3"

  python3 -c 'import sys; data=open(sys.argv[1],"rb").read(); machine=int.from_bytes(data[18:20],"little"); expected=int(sys.argv[2]); print("machine=%d expected=%d" % (machine, expected)); sys.exit(0 if machine == expected else 1)' \
    "$binary" "$expected" 2>&1 | tee "$log"
}

run_qemu() {
  local qemu="$1"
  local binary="$2"
  local log="$3"
  local expected="$4"

  if ! command -v "$qemu" >/dev/null 2>&1; then
    echo "SKIP $qemu: command not found"
    echo "SKIP $qemu: command not found" >"$log"
    return 0
  fi

  local code=0
  "$qemu" "$binary" >"$log" 2>&1 || code=$?
  cat "$log"
  echo "$qemu exit=$code expected=$expected" | tee -a "$log"
  if [[ "$code" -ne "$expected" ]]; then
    return 1
  fi
}

run_page_mapping_target() {
  local target="$1"
  local qemu machine suffix
  case "$target" in
    linux-aarch64) qemu=qemu-aarch64; machine=183; suffix=aarch64 ;;
    linux-riscv64) qemu=qemu-riscv64; machine=243; suffix=riscv64 ;;
    *) echo "UNKNOWN_TARGET target=$target"; status=1; return 0 ;;
  esac

  if ! build_page_mapping "$target" "$OUT/page_mapping_$suffix" "$LOGS/page_mapping_$suffix-build.log"; then
    status=1
    return 0
  fi
  if ! check_machine "$OUT/page_mapping_$suffix" "$machine" "$LOGS/page_mapping_$suffix-machine.log"; then
    status=1
    return 0
  fi
  if ! run_qemu "$qemu" "$OUT/page_mapping_$suffix" "$LOGS/page_mapping_$suffix-qemu.log" 0; then
    status=1
  fi
}

run_cross_add_mul_target() {
  local target="$1"
  local qemu machine suffix
  case "$target" in
    linux-aarch64) qemu=qemu-aarch64; machine=183; suffix=aarch64 ;;
    linux-riscv64) qemu=qemu-riscv64; machine=243; suffix=riscv64 ;;
    *) echo "UNKNOWN_TARGET target=$target"; status=1; return 0 ;;
  esac

  if ! build_cross_add_mul "$target" "$OUT/cross_add_mul_$suffix" "$LOGS/cross_add_mul_$suffix-build.log"; then
    status=1
    return 0
  fi
  if ! check_machine "$OUT/cross_add_mul_$suffix" "$machine" "$LOGS/cross_add_mul_$suffix-machine.log"; then
    status=1
    return 0
  fi
  if ! run_qemu "$qemu" "$OUT/cross_add_mul_$suffix" "$LOGS/cross_add_mul_$suffix-qemu.log" 45; then
    status=1
  fi
}

# Tier 2 runs first; cross_add_mul is built only with the requested -O0 tier.
for target in linux-aarch64 linux-riscv64; do
  run_page_mapping_target "$target"
done
for target in linux-aarch64 linux-riscv64; do
  run_cross_add_mul_target "$target"
done

exit "$status"
