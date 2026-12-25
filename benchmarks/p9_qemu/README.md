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
