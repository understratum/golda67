# R1 — Linux file metadata и typed Golda decoder

Дата: 2026-11-28. Статус: **реализован increment; R1 IN_PROGRESS**.
Предыдущий increment: [inherited environment](GOLDA_R1_ENVIRONMENT.md).

## Что добавлено

- `host_lstat(path: str, bytes: &mut [u8]) -> int`, alias
  `std.fs.host_lstat`: Linux x86-64 `newfstatat(AT_FDCWD, path, scratch,
  AT_SYMLINK_NOFOLLOW)` без libc/Rust runtime wrapper. Успех → **144**, ошибка →
  **negative Linux errno**. Это отдельное API, не смена поведения старых
  `file_exists`/`file_size` и не compile-time file embedding.
- `runtime/host/linux_metadata.gld`: typed `HostMetadata`, pure byte decoder,
  checked syscall wrapper и type/permissions masks.
- `runtime/host/metadata_probe.gld`: импортирует Golda library, принимает
  runtime argv path, печатает decimal `mode|size|kind|permissions`; ошибка →
  `error:<negative errno>` и exit 1; неверный argc → exit 64.

```sh
golda build -O2 runtime/host/metadata_probe.gld -o /tmp/golda-metadata
/tmp/golda-metadata 'path with spaces'
golda test -O2 runtime/host/linux_metadata.gld
cargo test --test metadata_runtime_tests
```

## Native boundary contract

Path — exact bytes, без UTF-8 requirement/normalization, shell expansion или
NUL-termination assumption. Native helper проверяет length ≤4095 (иначе -36),
отклоняет interior NUL (-22), копирует bounded view в private NUL-terminated
stack storage. Empty path передаётся OS без AT_EMPTY_PATH → -2. Relative path
разрешается от inherited cwd, absolute path — от filesystem root процесса.

Output обязан быть **initialized mutable nominal u8 slice** не короче 144 bytes;
короткий slice → -22 ещё до проверки path. Никаких casts из `&str`, `i8`, `u1`,
`u16`, `int`, `bool` или immutable bytes. Размер больше 144 допустим, suffix
остаётся нетронутым; разрешены unaligned mutable subslices.

Helper выделяет private path[4096], **zero-initialized stat[144]** и saved output
pointer (4248 stack bytes), повторяет syscall при EINTR. На OS/validation error
не копирует ничего в caller output. На успехе копирует ровно 144 bytes, включая
инициализированные padding/reserved bytes. Нет pointer на stack в возвращаемом
значении, heap allocation, open fd или скрытой зависимости от `errno` libc.
Это не atomic publication для нескольких threads и не consistency guarantee
между несколькими filesystem operations.

### Symlinks, permissions и races

**Последний symlink не разыменовывается.** Его mode/size относятся к link;
dangling link доступен. Но это **не** запрет разыменования всех компонентов:
предыдущие компоненты проходят обычный OS lookup. Trailing slash требует
traversal directory по Linux semantics и может разыменовать terminal symlink;
dangling link со slash даёт ENOENT. Symlink loop в traversed component → ELOOP.

Нет dirfd-relative/beneath resolution, sandbox, mount boundary policy,
follow-mode toggle, secure-open certificate или TOCTOU защиты. Полученный mode
не является разрешением последующего open/exec: права/target могут измениться.
Snapshot может отражать разные моменты обновления полей ядром. Permissions
сохраняются как mode bits, а не трактуются как effective access текущего uid.

## Golda schema и decoder

`host_metadata_decode(bytes: &[u8], used: int) -> Result[HostMetadata,int]`
проверяет **used == 144** и **len(bytes) ≥144**; при нарушении — Err(-22).
Это decoder Linux x86-64 ABI, **не portable on-disk serialization**:

| Field | Golda type | Offset / bytes |
|---|---|---|
| device_id | u64 | 0 / 8 |
| inode | u64 | 8 / 8 |
| links | u64 | 16 / 8 |
| mode | u32 | 24 / 4 |
| uid | u32 | 28 / 4 |
| gid | u32 | 32 / 4 |
| size | i64 | 48 / 8 |

Decode — explicit little-endian bit assembly на Golda, включая high-bit/raw
u64 patterns и signed i64 size; нет Rust decoder в emitted executable. Результат
— nominal value, не borrow временного syscall scratch. Другие поля stat не
выдаются за portable semantics и пока не публикуются библиотекой.

`host_metadata_kind(mode: u32) -> u4` сохраняет четыре S_IFMT bits (regular=8,
directory=4, symlink=10, а также остальные значения).
`host_metadata_permissions(mode: u32) -> u12` сохраняет 12 low bits, включая
setuid/setgid/sticky; никаких обещаний, что special bits разрешены при exec.
Разрядность выбрана по домену, не по ширине native syscall registers.

`host_metadata(path: str) -> Result[HostMetadata,int]` владеет initialized local
array, передаёт его checked mutable view, проверяет syscall result и возвращает
**value** decoder. Вложенный `Result[HostMetadata,int]` проходит typed aggregate
ABI и interprocedural lifetime pipeline без escape local buffer.

## Signature / verifier / effects / lowering

Добавлены intrinsic enum/resolver/all_names, arity=2, signature (str, mutable
u8 slice)→int, x86 support map и Linux-only target seal. Windows x86-64,
AArch64 и RISC-V получают **E0902**, не поддельный stat record.

Operation impure/OS-dependent, пишет caller bytes. Memory contract проверяет
path read, output descriptor writeability/encoding/initialization, консервативно
инвалидирует output payload knowledge. Lifetime pass проверяет frozen shared
objects; SSA invalidation не сохраняет старые array constants после записи.
Успешный syscall **не** используется
как доказательство инициализации прежде uninitialized memory. Existing bounds,
pre/post verifiers и fail-closed resource budgets не ослаблены.

Lowering вычисляет path/output arguments слева направо, передаёт две fat views
в private helper ABI, сохраняет Golda live/scratch registers, возвращает int.
Offline tree evaluator, VM и memory oracle возвращают **Unsupported**: это не
successful equivalence с несуществующим filesystem.

## Проверки

`tests/metadata_runtime_tests.rs` — 8 tests, включая native O0–O3 matrices:

1. Resolver/signatures/arity, impurity/CTFE refusal, immutable/wrong nominal
   byte types и readonly string laundering; 3 unsupported targets × 4 tiers → E0902.
2. Malformed SIR arguments и удалённая array initialization отклоняются;
   explicit VerifiedProgram target seal не обойти.
3. Все 3 offline OS oracles явно Unsupported.
4. Сравнение всех 7 published fields с независимым `symlink_metadata` OS oracle:
   regular file, hard link (links=2), symlink, dangling link, directory,
   invalid UTF-8/newline filename, **5 GiB+17 sparse file**. UTF-8/spaces path
   и изменённые permission bits включены.
5. Empty/short output, empty/interior-NUL/4096-byte/missing path, ENOTDIR,
   ELOOP: весь caller buffer неизменён на ошибке. Успешная запись в unaligned
   144-byte subview сохраняет prefix/suffix guards; reserved tail bytes zero.
   Предварительно прочитанные array constants инвалидируются как при прямом
   syscall, так и через helper. Normal и diagnostic codegen на всех tiers.
6. Multi-file probe: terminal symlink vs traversed component/trailing slash,
   dangling link со slash, decimal fields/protocol и usage status.
7. Path subview без trailing NUL; Result/nominal value через helper return;
   string/integer register pressure в normal/diagnostic codegen всех tiers.
8. Независимый Rust LE decoder через `from_le_bytes`: **17 synthetic records ×
   4 tiers = 68 comparisons**, в том числе all-ones, patterned data, high bit
   на границах каждого поля, signed minimum и full u32/u64 bit patterns.

Два встроенных Golda tests проверяют extent и masks. Full regression завершён:

| Проверка | Измеренный результат |
|---|---|
| Cargo debug | **616 passed**, 0 failed, 0 ignored |
| Cargo release | **616 passed**, 0 failed, 0 ignored |
| Новая metadata suite | **8/8**, входит в оба профиля выше |
| Встроенные Golda runtime tests | **60 успешных выполнений**: 15 tests × O0–O3 |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **193 source hashes**, stable_sources=true; все сверены с текущими bytes |
| Tooling | **11** receipt harness tests + 3 benchmark harness tests прошли |

Проверены raw SHA256 компактного receipt, все source hashes и соответствие
source/compiler hashes отдельного Golda receipt полному запуску. Inventory:
68 Rust compiler files / 68 930 physical lines; 32 Rust test files / 9 972 lines.
Это размер текущего B0, не процент rewrite и не показатель ускорения.

Первый full запуск остановился на stale assertion количества intrinsics
(ожидалось 174, стало 175); assertion обновлён под реально добавленное API.
После дополнительной проверки lifetime/type/SSA rules выполнен свежий полный
прогон выше. Схемы/negative tests не исключались из проверки.

При первом размещении всех 17 synthetic arrays/results внутри одной функции
сработал существующий **E0901 borrow-state memory budget exceeded**. Fixture
разделён на отдельную функцию на record; verifier budget **не увеличен и не
отключён**. Это bounded B0 analysis limitation, не доказательство total coverage
P4: scalability/remaining P4 obligations остаются в R6. Decimal INT64_MIN fixture
выражен raw hex bits, согласно текущему правилу integer literals.

## Receipt / migration / что осталось

Полный receipt: [GOLDA_R1_METADATA_RECEIPT.json](GOLDA_R1_METADATA_RECEIPT.json).
Raw receipt/logs: ignored `tmp_bench/r1_metadata/`; дополнительные Golda runtime
executions: `tmp_bench/r1_metadata/golda_tests.json`.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_metadata \
  --summary docs/GOLDA_R1_METADATA_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_metadata/receipt.json
```

Ledger: **125 retirement rows / 14 R1 Golda assets**. Golda decoder/wrapper/probe
сохраняются в G. B0 machine encodings → Golda native host/backend R1–R7;
signature/effect/memory rules → Golda schemas/verifiers; Rust OS/reference suite
→ independent Golda fixtures/test driver R1–R10. Rust/Python/Cargo по-прежнему
временные build/test tools B0, не финальный rewrite и не emitted dependency.
Frozen R0 и R1 capability expectations не переписаны.

**R1 IN_PROGRESS:** Windows parity, recoverable allocation/collections,
другие path/host операции, deterministic module/declaration identity и native
multi-file project driver. Metadata API не закрывает symlink-safe open, cwd
mutation, fd metadata, timestamps, seek/truncate или async processes. Frontend
refinement LHS defect из directory increment и P4 blocks 1/2 residuals не
исправлены этим добавлением и остаются в R4/R6. Ни завершение R1, ни ускорение
rewrite здесь не заявляются.

Следующий [random-access increment](GOLDA_R1_RANDOM_IO.md) добавляет fd metadata,
seek и truncate; приведённые выше counts/receipt — исторический metadata run.
