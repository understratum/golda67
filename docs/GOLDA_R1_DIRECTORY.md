# R1 — Linux directories и byte-path операции

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Предыдущий increment: [child execution и capture](GOLDA_R1_PROCESS.md).
Это не завершённый Windows filesystem layer, module loader или project driver.

## Новые контракты

Все операции impure/runtime-only, возвращают negative Linux errno, а не
boolean «не получилось». Prelude и `std.fs` используют одинаковые имена.

| API | Signature | Контракт |
|---|---|---|
| `host_mkdir` | `(path: str, mode: int) -> int` | 0 / −errno; mode 0..0777, применяется inherited umask |
| `host_remove` | `(path: str, kind: int) -> int` | kind 0: unlink file/symlink; kind 1: удалить **пустую** директорию; 0 / −errno |
| `host_rename` | `(source: str, destination: str) -> int` | Linux rename, 0 / −errno; replacement по правилам ОС |
| `host_open_dir` | `(path: str) -> int` | fd ≥0 / −errno; O_RDONLY, O_DIRECTORY, O_CLOEXEC |
| `host_read_dir` | `(fd: int, data: &mut [u8]) -> int` | getdents64 bytes ≥0, 0 = EOF; −errno при ошибке |

Native Linux x86-64: прямые syscalls, без Rust/C/Python wrappers. Helpers
сохраняют Golda live/scratch registers; две rename strings передаются как
отдельные ptr+len snapshots с evaluation слева направо. Windows x86-64,
AArch64 и RISC-V получают **E0902**, без stubs с фиктивным success.

## Path / error policy

- Absolute и cwd-relative paths передаются ОС как bytes. Нет PATH search,
  Unicode normalization, UTF-8 requirement или автоматического path joining.
- Каждый string view проверяется и копируется в private NUL-terminated storage:
  максимум **4095 bytes**, без предположения о NUL в исходном str slice.
  Interior NUL → −22, превышение bound → −36. Rename проверяет обе строки.
- Mode вне 0..0777 и remove kind вне {0,1} → −22 **до syscall**.
  Нет suid/sgid/sticky mode flags или recursive remove API в этом increment.
- Lookup, `.`/`..`, symlinks и trailing separators следуют Linux semantics.
  `open_dir` следует directory symlink; `remove(path,0)` удаляет сам symlink,
  не его target. Rename может заменить существующий destination.
- Никакого «безопасного удаления дерева», sandbox, beneath-root guarantee,
  TOCTOU protection, no-follow policy, fsync/durability guarantee или
  cross-filesystem copy/unlink fallback. В частности, rename EXDEV не скрывается.
- mkdir/remove/rename не повторяются автоматически после EINTR: потенциально
  неоднозначный результат mutation не превращается в повторную операцию над
  заменённым path. OpenDir/readDir повторяют EINTR; close — нет.
- Typical errors сохраняются: EEXIST −17, ENOTDIR −20, EISDIR −21,
  ENOTEMPTY −39, ENOENT −2. Это не исчерпывающий список Linux errno.

FD остаётся OS integer, не linear owner. Вызвавший код обязан закрыть его и
учитывать общий directory cursor у aliases одного open file description.
Iteration order — **OS order**, не sorted/deterministic order для compiler.
Изменение директории во время чтения не получает snapshot guarantee.

## Checked directory bytes и verifier

ReadDir требует **полностью инициализированный mutable u8 view до вызова**.
Нельзя передать immutable/word/bool/i8 slice или erased Fat как byte proof.
Capacity должна быть **1..65536 bytes**; иначе −22. При слишком маленьком буфере
для следующей записи syscall может вернуть EINVAL. FD предварительно проверяется
как unsigned ≤ INT_MAX, чтобы wide integers не обрезались до другого fd.

EOF, partial success и errors **не добавляют initialized bytes** в модели.
Оставшийся tail сохраняет прежние facts; extent не initialization certificate.
Обязательны descriptor encoding/stride/mutability, frozen-alias и live-generation
checks. Нельзя обойти initialization malformed raw SIR.

Изменения проведены через signatures/arity, nominal и register typing,
lifetime/byte masks, interprocedural memory replay/effects, regions и lowering.
ReadDir invalidates aliased numeric memory facts в SSA GVN/LICM. Static-memory
supercompilation/Futamura не специализируют функции с этим внешним write и
соответствующие call chains, как ранее для bulk read. Numeric syscall result
не приобретает pointer identity. Mandatory gates остаются включены.

Path primitives используют те же проверяемые read-only string rules и
conservative interprocedural fallback, что host open/chmod: неизвестная форма
не объявляется пустым успешным memory contract.

## Логика на Golda

`runtime/host/linux_directory.gld` содержит Result wrappers и **сам parser
Linux dirent64**, не вызов Rust decoder:

- `HostDirRecord {next, name_start, name_end, kind: u8}` — numeric offsets;
- проверка `0 ≤ at ≤ used ≤ len(data)` и минимум 24 visible bytes;
- LE u16 record size по offsets 16..17, минимум 24, alignment 8, не за used;
- bounded NUL search от offset 19; обязательное непустое имя без slash;
- `kind` из offset 18 сохраняется как raw hint, включая DT_UNKNOWN и
  неизвестные значения; это **не** file-type proof;
- inode/cookie/padding не интерпретируются. Проверяется только returned prefix,
  а не весь capacity или bytes от прошлого batch.

`.` и `..` не удаляются parser автоматически. У него нет recursive traversal
или права считать metadata прочитанного имени неизменным при следующем open.

`runtime/host/directory_probe.gld` — multi-file Golda listing: open/read batches,
Golda validation, запись каждого имени как bytes + **NUL**, close/error cleanup.
Так сохраняются newline и invalid UTF-8 в filenames. Никаких shell/host helpers
при исполнении probe. Имена не сортируются; сам probe ничего не удаляет.

```sh
golda build -O2 runtime/host/directory_probe.gld -o /tmp/golda-directory
/tmp/golda-directory 'каталог с пробелами'
golda test -O2 runtime/host/linux_directory.gld
cargo test --test directory_runtime_tests
```

## Проверки

`tests/directory_runtime_tests.rs`: 8 новых tests:

1. Signatures/arity/byte mutability, resolver aliases, impurity/CTFE, 5 APIs ×
   3 unsupported targets × O0–O3.
2. Raw SIR без initialized backing не получает сертификат от readDir.
3. Tree/VM/memory OS oracles явно **Unsupported**, не fake successful no-ops.
4. mkdir/EEXIST, unlink directory/EISDIR, nonempty/ENOTEMPTY, file/ENOTDIR,
   rename replacement, directory rename, empty rmdir, invalid mode/kind;
   target удалённого symlink сохраняется, содержимое replacement сверяется с ОС.
5. **507 names** с dot entries, 500 regular files, directories, dangling link,
   spaces/newline/UTF-8/invalid UTF-8 и 255-byte component. Несколько batches,
   exact bytes/set/count совпадают с OS expectation на каждом tier.
6. Interprocedural readDir invalidates pre-read array constants; EOF/error и
   untouched tail, zero/oversized capacity, fd truncation boundaries и ENOTDIR;
   normal/diagnostic emission на O0–O3.
7. Две non-NUL-terminated rename views, live scalar/string parameters через
   syscall, NUL/long paths в обоих operands, сохранение нетронутого file.
8. Golda parser против **отдельного Rust slicing/u16/position decoder**:
   27 synthetic records/offset/count cases × O0–O3 = **108 native comparisons**,
   positive fields и malformed lengths/terminators/names. Это временный B0
   reference, не финальный host-language oracle после rewrite.

Два встроенных Golda test blocks выполнены на всех tiers. Свежий полный запуск
завершён успешно:

| Gate | Результат |
|---|---|
| Полный debug suite | **600 passed**, 0 failed, 0 ignored |
| Полный release suite | **600 passed**, 0 failed, 0 ignored |
| Новая directory suite | **8/8** в каждом profile, включены в 600 |
| Golda runtime tests | (3 byte + 2 bulk + 2 allocator + 2 process + 2 directory) × O0–O3 = **44 успешных исполнения** |
| Полный regression runner | **287 records**, 0 unexpected outcomes |
| Freshness | **187 source hashes**, stable inputs; checker прошёл |
| Остальной corpus | 17 O3 examples, LL(1), prove/fuzz/CLI/target matrix, 726 benchmark samples |
| Tooling | **11** receipt harness tests + 3 benchmark harness tests прошли |

Полный receipt: [GOLDA_R1_DIRECTORY_RECEIPT.json](GOLDA_R1_DIRECTORY_RECEIPT.json).
Raw logs/receipt: ignored `tmp_bench/r1_directory/`; дополнительный Golda receipt:
`tmp_bench/r1_directory/golda_tests.json`. Проверены raw SHA256 компактного receipt,
все текущие source hashes и соответствие source/compiler hashes отдельного Golda
receipt полному запуску. Предыдущие 592/profile сохранены как исторические
результаты process increment, не как freshness новых sources.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_directory \
  --summary docs/GOLDA_R1_DIRECTORY_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_directory/receipt.json
```

## Migration и остаток R1

Golda parser/Result wrappers/probe сохраняются в G. B0 syscall encodings →
Golda native runtime/backend (R1–R7); signatures/verification/invalidation rules →
соответствующие Golda schemas/verifiers/optimizers. Новая Rust suite и reference
→ `selfhost/tests/directory_runtime_tests.gld` и независимый Golda decoder.
Ledger: **123 retirement rows и 10 R1 Golda assets**, не процент завершения.
Frozen R0 inputs и current capability expectations не переписаны.

Остаются Windows parity, recoverable allocation/byte collections, дополнительные
path/environment/metadata операции, deterministic module/declaration model и
native multi-file project driver. Рекурсивная безопасная работа с каталогами,
stat/no-follow/dirfd-relative operations, environment access/configuration и
async process policy ещё не реализованы. P4/R6 residuals не закрыты.
Ни меньшее число syscalls, ни новое API не доказывают ускорение compiler rewrite.

Исторический остаток environment access выше реализован следующим
[inherited environment increment](GOLDA_R1_ENVIRONMENT.md); configurable child env
и environment mutation по-прежнему отсутствуют.

### Выявленный frontend defect для R4

Минимальный B0 probe с `let mut failure = 0` и
`while offset < 1 and failure == 0 { failure = 1; ... }` отклоняет assignment
с **E0015** (`left-hand side ... not assignable`). Реальное воспроизведение
с переносами строк сохранено в ignored `tmp_bench/r1_directory_lhs_probe.gld`.
Это отдельный дефект обработки LHS при refinement, не реализованный в этом
runtime increment. Directory probe использует обычный explicit `break` после
error, а не этот loop guard. Проверки/verifiers не отключались; frontend defect
не объявлен исправленным и остаётся обязательством semantic/frontend rewrite R4.
