# R1 этап 3 — binary/executable artifacts и persisted source map

Дата: 2026-11-28. **Этап 3 реализован и проверен как Linux x86-64 runtime/artifact API; полный R1 — IN_PROGRESS.**
Продолжение [этапа 2](GOLDA_R1_PROJECT_INPUT.md).

## Что реализовано

Production path написан на Golda, без новых изменений Rust compiler/runtime:

| Модуль | Назначение |
|---|---|
| [`linux_artifact.gld`](../runtime/host/linux_artifact.gld) | Публикация готового byte buffer или streaming copy открытого input; явные виды Binary/Executable |
| [`linux_elf64_artifact.gld`](../runtime/host/linux_elf64_artifact.gld) | ELF64 envelope для **уже готового** x86-64 machine code |
| [`binary_wire.gld`](../runtime/host/binary_wire.gld) | Checked LE64 metadata codec без native structs/padding |
| [`artifact_copy.gld`](../selfhost/driver/artifact_copy.gld) | Самостоятельный native CLI для копирования готового binary/executable |
| [`project_map_artifact.gld`](../selfhost/driver/project_map_artifact.gld) | Versioned persisted snapshot: emit, publish, preflight, decode для source mapping |

**Это не source → executable compiler.** Копирование executable и обёртывание
готового machine code не реализуют frontend, IR, optimizer, code generator,
assembler или linker. Native test fixture поставляет известные machine-code bytes;
Rust используется только как временный B0 compiler/test harness, не вызывается
из Golda publisher. Полный compiler переносится в R4–R7.

## Binary publication contract

- Payload — `&[u8]`, включая NUL и все 256 значений, без UTF-8 проверки и без
  text conversion. `used` проверяется до создания stage.
- `host_artifact_publish_file` сначала открывает input, затем создаёт **новый**
  stage через exclusive create. Input не может случайно создать сам себя.
  Input fd закрывается на всех ветках; caller-owned fd в `copy_fd` не закрывается.
- Streaming copy использует caller-owned непустой scratch, читает до EOF,
  обрабатывает short writes через `host_write_all`, не доверяет stat size.
  `maximum` — явный предел: ровно maximum разрешён только при EOF;
  дополнительный byte → `-27`, без публикации partial output. Проверка EOF
  потребляет один дополнительный byte; API не восстанавливает позицию input fd.
- Binary: create mode `0600`, ограниченный inherited umask, без execute bits.
  Executable: явный `chmod 0700` до публикации. Это permission policy, **не**
  проверка формата/архитектуры/безопасности executable.
- После работы stage закрывается ровно один раз, затем выполняется atomic
  no-replace rename. Существующий destination, включая symlink, не заменяется.
  При work/chmod/close/rename error удаляется только созданный stage.
- `HostPublication.status` — primary error, `cleanup` — secondary cleanup error
  (unlink либо input-close; если их несколько, сохраняется unlink). Close не
  повторяется после EINTR. Не обещается recovery от отказа самого OS close:
  остаточный fd при искусственном отказе не объявляется успешно освобождённым.
- Stage parent должен быть private/trusted. Нет защиты от hostile directory
  races, replace mode, fsync/crash durability или multi-file atomic transaction.
  Stage и destination должны допускать rename в пределах filesystem.

### CLI

```text
golda build -O2 selfhost/driver/artifact_copy.gld -o artifact-copy
./artifact-copy binary input.bin private-stage output.bin
./artifact-copy executable ready-program private-stage program
```

Ровно четыре аргумента: mode, input, stage, destination. Scratch 8192 bytes,
максимум payload 1 GiB. Exit 64 — usage, 1 — publication error (primary и
secondary errno на stderr), 0 — success. Shell в production path не запускается;
команды выше — только пример ручного вызова. Paths с пробелами/UTF-8 передаются
как отдельные argv, extension не определяет mode. Все пути — обычные OS paths,
не sandbox confinement. Blocking input может ждать EOF.

## ELF64 contract v1

`host_elf64_publish(stage, destination, code, entry)` принимает непустой ready
machine-code slice и entry offset **внутри code**, не file offset. Invalid entry
отклоняется до создания stage. Адреса/размеры ограничены low canonical user range.

- Linux x86-64, ELF64 little-endian, ET_EXEC, machine 62, base `0x400000`.
- 176-byte header/program-header envelope, code начинается с file offset 176;
  entry = `0x400000 + 176 + entry`.
- Один RX PT_LOAD; PT_GNU_STACK RW, без execute permission.
- Нет section table, dynamic loader, relocations, отдельного writable data/BSS,
  PIE/ASLR-контракта или проверки корректности инструкций. Payload может содержать
  read-only RIP-relative data; kernel исполняет его с обычным process ABI.

Запись arbitrary bytes как Executable может успешно завершиться, а exec вернёт
`-8` (ENOEXEC). Это проверяется отдельно и не скрывается под успехом публикации.

## Persisted map wire contract v1

Binary format, все числа — LE64 в диапазоне `0..2^63-1`:

```text
8 bytes   "GLDMAP1\0"
u64       node_count
u64       exact_emitted_bundle_size
repeat node_count times, in postorder:
  u64     original_node_index
  u64     path_byte_count
  u64     source_byte_count
  bytes   original path spelling
  bytes   original source
```

Нет pointers, native struct dumps, padding, inode/device/timestamps. Формат
сохраняет node indices, postorder, path spellings и оригинальный source, из
которых восстанавливается [mapping contract этапа 2](GOLDA_R1_PROJECT_INPUT.md).
Это snapshot с полным source, а не компактная external debug-info таблица.

Reader проверяет magic/version, 1..4096 nodes, уникальную permutation indices,
непустые NUL-free paths (arbitrary non-NUL OS bytes, **не обязательно UTF-8**),
строгий UTF-8/NUL-free source, scanner/import validity, точный bundle size,
overflow, capacities, truncation и отсутствие trailing bytes. Чужая версия не
угадывается. Duplicate detection ограничен 4096 nodes и имеет O(n²) complexity.

`project_map_artifact_decode` выполняет **полный preflight до изменения output**.
Caller передаёт disjoint initialized input/output views и явные capacities;
результат — count, используемые nodes/order views имеют длину `count*8`/`count`.
Path/source used extents заданы decoded node table. Неподходящие capacities дают
ошибку, автоматического grow reader не выполняет. На ошибке output неизменён.

Decoded snapshot предназначен **только для mapping/emission/diagnostics**:
`device=0`, `inode=node`, `cursor=0`, `color=2` — синтетические поля, не live
filesystem identity. Его нельзя подавать как graph для продолжения loading.
Emit/publish заново валидируют snapshot. Изменение filesystem не меняет сохранённый
source. Формат не содержит cryptographic authenticity/integrity signature.

Map и executable публикуются независимо: crash между ними не образует transaction.
Автоматическая пара output+map и подключение persisted map к adaptive Linux driver
остаются интеграционной работой этапа 4, не скрытым helper в этом этапе.

## Проверка

Новый временный B0 harness:
[`tests/artifact_runtime_tests.rs`](../tests/artifact_runtime_tests.rs).
**9 native/contract tests PASS**; native consumers исполняются O0–O3 в normal и
diagnostic codegen modes (8 вариантов каждого consumer):

- Независимый ELF header oracle, точное сравнение payload и реальное выполнение
  опубликованного ELF **из Golda** через `host_run_to_files`: exit 37,
  stdout `[0,255,65,10]`, stderr `[254,0,66,10]`. Entry offset 2 пропускает UD2.
- Binary copy 4 MiB + 17 bytes, все 256 byte values, UTF-8/space paths, точные
  output bytes и permissions; executable copy готового B0 ELF с реальным запуском.
- Empty input, exact limit 8 и overflow 9, invalid input/directory, existing output,
  symlink collision, usage/mode errors; существующие bytes не повреждаются.
- Fault injection close/chmod/write/rename и unlink cleanup: primary и secondary
  errno проверяются отдельно; partial destination не появляется. Для injection
  временный harness заменяет syscall numbers в проверяемых тестовых binaries.
- 32 повторения success/collision/missing в одном native процессе; до/после
  сравниваются `/proc/PID/maps` и fd count, stage/output не остаются.
- Независимый GLDMAP1 fixture round-trip, точные serialized bytes, original node
  mapping и emitted bundle; восемь malformed fixtures (header/truncation,
  duplicate, overflow, trailing bytes, wrong bundle size, invalid UTF-8), без
  output mutation/публикации.
- Windows x86-64, Linux AArch64/RISC-V host consumer fail closed с E0902;
  `[int]` нельзя неявно использовать как byte payload.

Свежие результаты полного прогона:

| Проверка | Результат |
|---|---|
| Cargo debug, включая compile-fail doctests | **699 passed, 0 failed, 0 ignored** |
| Cargo release, включая compile-fail doctests | **699 passed, 0 failed, 0 ignored** |
| Golda O0–O3 matrix | **116 records / 29 entrypoints / 980 test executions, PASS** |
| B0 baseline/capabilities/targets/examples/tooling/benchmark | **287 records, 0 failed** |
| Independent receipt freshness/structure verification | **PASS, 235 source hashes** |
| Inventory | **137 rows / 44 Golda assets; all asset hashes checked** |

Compact receipt: [GOLDA_R1_ARTIFACT_RECEIPT.json](GOLDA_R1_ARTIFACT_RECEIPT.json),
дополнительный раздел `stage3_evidence`. Raw evidence (ignored build artifacts):
`tmp_bench/r1_artifact/{receipt.json,debug-test.json,release-test.json,golda_tests.json}`;
логи `tmp_bench/r1_artifact_regression.log`, `tmp_bench/r1_artifact_golda_tests.log`.
Старый receipt этапа 2 не используется как доказательство новых модулей.

- Raw receipt SHA-256: `26d827c45d3384b0c722d33190f69f1115508fb4147c704ffe47cb1d7f401870`.
- Golda matrix SHA-256: `65292efaa0a2a0921a0e1be3841a6753d423c4d23524d372315f4354249bdc14`.
- B0 debug compiler SHA-256: `4176454361f0f3c3cfbccb5ec2070efe7f5e2ae72ca862ee0d2d63b06dd385bf`.

Компиляторы debug/release byte-identical этапу 2; все compiler source hashes
также независимо сверены. Изменены Golda runtime/driver modules, временный test
harness, inventory и документация, без ослабления compiler guards. Проверка
выполнена полным toolchain с rustdoc; ни один тест не отключался.

Воспроизведение baseline (нужен полный Rust toolchain, включая rustdoc):

```sh
RUSTFLAGS='-C linker=cc -C linker-features=-lld' RUST_MIN_STACK=16777216 \
python3 selfhost/tools/r0_baseline.py \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_artifact \
  --summary docs/GOLDA_R1_ARTIFACT_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_artifact/receipt.json
cargo test --test artifact_runtime_tests
```

Golda matrix запускает `golda test -O0`…`-O3` для каждого файла с top-level
`test` в `runtime/host`, `selfhost/driver`, `selfhost/r1/declarations`, плюс
consumer entrypoints `project_bundle`, `project_bundle_heap`,
`project_bundle_timed`, `project_bundle_new`, `project_bundle_diagnostic`,
`artifact_copy`. Exact argv/stdout/stderr/source hashes сохранены в raw evidence.
Эти команды — временная B0 проверка; её retirement остаётся в R10/R11.

## Граница этапа

Закрывается Linux API path: ready binary bytes → checked publication;
ready machine code → ELF64 → chmod/no-clobber publication → native child execution;
source snapshot → versioned persisted map → decoded mapping snapshot.

Не закрываются полный R1, source compiler/self-hosting, integrated multi-file
compiler/build driver, Windows native parity и общий integration acceptance.
Production Rust/Python/C helper для записи/запуска артефакта не добавлен.
