# P9 QEMU: cross_add_mul

Источник: `tests/compiler_tests.rs:1582`, тест `test_v03_multitarget_aarch64_and_riscv64_elf64_and_trust_suite`; `cross_src` находится в `tests/compiler_tests.rs:1584-1592`.

```golda
fn add_mul(a: int, b: int) -> int {

    return (a + b) * 3

}

fn main() -> int {

    let v = add_mul(7, 8)

    return v

}
```

Ожидаемый exit code: `45`.

Команды сборки:

```sh
cargo build --release
./target/release/golda build benchmarks/p9_qemu/cross_add_mul.gld -o /tmp/prog_x86
./target/release/golda build benchmarks/p9_qemu/cross_add_mul.gld --target linux-aarch64 -o /tmp/prog_aarch64
./target/release/golda build benchmarks/p9_qemu/cross_add_mul.gld --target linux-riscv64 -o /tmp/prog_riscv64
```

Known issue E0902-O3: CLI default O3 for `cross_add_mul.gld` fails with `E0902 unsupported SIR expression in add_mul`; the workflow/script specify `-O0` for cross builds, and the underlying fix belongs to agent 1, not this package.

При ошибке self-contained linker используйте:

```sh
RUSTFLAGS="-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd" cargo build --release
```

## Локальный результат фазы 2

- `cargo build --release`: исходный запуск — exit `101` (self-contained linker); fallback с указанным `RUSTFLAGS` — exit `0`.
- x86_64 сборка: exit `0`; `/tmp/prog_x86` — exit `45`.
- `linux-aarch64` сборка: exit `1`, `E0902: LinuxAarch64: unsupported SIR expression in add_mul`.
- `linux-riscv64` сборка: exit `1`, `E0902: LinuxRiscv64: unsupported SIR expression in add_mul`.
- ELF machine для кросс-бинарей: `NOT_RUN_LOCAL` — `/tmp/prog_aarch64` и `/tmp/prog_riscv64` не созданы.
- `qemu-aarch64` и `qemu-riscv64`: `NOT_RUN_LOCAL` — команды локально не найдены.

## Локальный результат фазы 5

Fixture `page_mapping.gld` извлечён буквально из `CLEANUP_HELPER` (`tests/page_mapping_runtime_tests.rs:4-15`) и `src` теста `aarch64_and_riscv64_emit_typed_page_mapping_elfs` (`tests/page_mapping_runtime_tests.rs:55-68`), с конкатенацией как в `compile` (`tests/page_mapping_runtime_tests.rs:16-18`).

Команды сборки:

```sh
./target/release/golda build benchmarks/p9_qemu/page_mapping.gld --target linux-aarch64 -o /tmp/page_mapping_aarch64
./target/release/golda build benchmarks/p9_qemu/page_mapping.gld --target linux-riscv64 -o /tmp/page_mapping_riscv64
```

Фактические локальные результаты:

- `linux-aarch64` сборка: exit `0`; ELF machine в байтах 18–19 (little-endian): `183`.
- `linux-riscv64` сборка: exit `0`; ELF machine в байтах 18–19 (little-endian): `243`.
- `qemu-aarch64 /tmp/page_mapping_aarch64`: `NOT_RUN_LOCAL` — команда не найдена; exit code программы не наблюдался.
- `qemu-riscv64 /tmp/page_mapping_riscv64`: `NOT_RUN_LOCAL` — команда не найдена; exit code программы не наблюдался.
- Ожидаемый exit code workflow для каждого page-mapping запуска: `0`; это не локальный результат выполнения.

## CI результат (run `51932099968`, workflow commit `ce9bb0a`)

Только QEMU user execution; native/hardware execution не утверждается.

| Matrix job | cross_add_mul `-O0` build | QEMU cross_add_mul (expected exit `45`) | page_mapping build | ELF machine check | QEMU page_mapping (expected exit `0`) | Evidence |
|---|---|---|---|---|---|---|
| `aarch64` | success | **PASS**, numeric exit `45` | success | success, expected machine `183` | **FAIL**, numeric exit `102` | job `160563210209`; PR comment `8090386973`; artifact `qemu-targets-evidence-linux-aarch64` (`17906097022`) |
| `riscv64` | success | **PASS**, numeric exit `45` | success | success, expected machine `243` | **FAIL**, numeric exit `102` | job `160563210473`; PR comment `8090387011`; artifact `qemu-targets-evidence-linux-riscv64` (`17906007371`) |

Run: https://github.com/understratum/golda67/actions/runs/51932099968

PR comments were verified through the GitHub API. Their titles are `qemu-targets failure tail (linux-aarch64, run 1)` and `qemu-targets failure tail (linux-riscv64, run 1)`. Both comments contain the numeric exit codes `cross_add_mul ... exit=45` and `page_mapping ... exit=102`. Thus cross_add_mul QEMU passed on both targets, while page_mapping QEMU failed on both targets because the expected exit was `0` and the observed exit was `102`.

Both jobs passed checkout, toolchain selection, `cargo build --release`, QEMU/file installation, cross_add_mul `-O0` build and QEMU, page_mapping build, ELF machine check, PR comment, and evidence upload. The page_mapping QEMU step failed in both jobs, so both job conclusions remain `failure`; the comment step did not turn them green.

Historical CI run `51843312492` failed earlier at `Build AArch64 binary`; its QEMU steps were skipped. Earlier run `51927224555` had page_mapping QEMU failures with unavailable numeric exits; it is not the evidence for the results above.
