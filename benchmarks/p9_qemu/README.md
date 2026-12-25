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
