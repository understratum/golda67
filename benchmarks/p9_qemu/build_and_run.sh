#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

OUT="tmp_bench/p9_qemu"
LOGS="$OUT/logs"
mkdir -p "$OUT" "$LOGS"

status=0

build_target() {
  local target="$1"
  local output="$2"
  local log="$3"
  local code=0

  ./target/release/golda build benchmarks/p9_qemu/cross_add_mul.gld \
    --target "$target" -o "$output" >"$log" 2>&1 || code=$?
  if [[ "$code" -ne 0 ]]; then
    echo "BUILD_FAILED target=$target exit=$code log=$log"
    return 1
  fi
  echo "BUILD_OK target=$target output=$output"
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

  if ! command -v "$qemu" >/dev/null 2>&1; then
    echo "SKIP $qemu: command not found"
    echo "SKIP $qemu: command not found" >"$log"
    return 0
  fi

  local code=0
  "$qemu" "$binary" >"$log" 2>&1 || code=$?
  cat "$log"
  echo "$qemu exit=$code" | tee -a "$log"
  if [[ "$code" -ne 45 ]]; then
    return 1
  fi
}

if ! build_target linux-aarch64 "$OUT/prog_aarch64" "$LOGS/aarch64-build.log"; then
  status=1
fi
if ! build_target linux-riscv64 "$OUT/prog_riscv64" "$LOGS/riscv64-build.log"; then
  status=1
fi

if [[ "$status" -eq 0 ]]; then
  if ! check_machine "$OUT/prog_aarch64" 183 "$LOGS/aarch64-machine.log"; then
    status=1
  fi
  if ! check_machine "$OUT/prog_riscv64" 243 "$LOGS/riscv64-machine.log"; then
    status=1
  fi
  if ! run_qemu qemu-aarch64 "$OUT/prog_aarch64" "$LOGS/aarch64-qemu.log"; then
    status=1
  fi
  if ! run_qemu qemu-riscv64 "$OUT/prog_riscv64" "$LOGS/riscv64-qemu.log"; then
    status=1
  fi
else
  echo "SKIP execution: cross build failed"
fi

exit "$status"
