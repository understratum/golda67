# R1 этап 5 — Windows parity: memory foundation (первый increment)

Дата: 2026-11-28. **Этап 5 — IN_PROGRESS, не завершён.**
Реализован Windows x86-64 memory backend; PE structure/CPU+API-shim tests проходят.
**Native Windows execution — NOT_RUN.** Это исторический memory-increment snapshot;
последующее checked file I/O и свежие regression receipts описаны в
[Windows file increment](GOLDA_R1_WINDOWS_FILE.md). Windows project driver ещё не реализован.
Продолжение [интегрированного Linux driver, этап 4](GOLDA_R1_DRIVER.md).

## Что изменено

В Windows backend раньше `alloc_buf` использовал bounded BSS bump arena,
`free_buf` только обнулял header, а `empty_buf`/`try_resize_buf` отвергались E0902.
Это не обеспечивало parity с освобождаемой Linux OS-backed памятью.

Теперь реализованы:

- `alloc_buf` → `VirtualAlloc(NULL, bytes, MEM_RESERVE|MEM_COMMIT, PAGE_READWRITE)`;
- `free_buf` → `VirtualFree(base, 0, MEM_RELEASE)`;
- `empty_buf` — static zero-count header, без OS allocation/release;
- `try_resize_buf` — allocate/copy/release, сохранение старого owner и bytes при
  recoverable failure; zeroed fresh tail по контракту VirtualAlloc;
- Win64 foreign-call boundary: shadow space, stack alignment, nonvolatile GPRs,
  сохранение volatile XMM0..5 для live scalar FP значений Golda;
- PE IAT/ILT/descriptor/name layout, вычисляемый из количества imports,
  `VirtualAlloc`/`VirtualFree` imports и RIP-relative call relocations.
- Optional header: `SizeOfStackCommit == SizeOfStackReserve` (2 MiB). Golda входит
  во фрейм одним `sub rsp, imm` без probe-последовательности и без `__chkstk`,
  поэтому программа имеет право трогать только уже закоммиченный стек; кадра глубже
  резерва по-прежнему дают STATUS_ACCESS_VIOLATION (и теряют буферизованный stdout),
  но 64 KiB commit больше не ограничивает большие локальные массивы.

Production executables не вызывают CRT, Rust/Python/C helper, DLL wrapper,
assembler или linker. Это **временное B0 lowering в Rust compiler**, аналогичное
Linux helper encodings, не уже перенесённый Golda compiler. Новый B0 module
занесён в retirement ledger с Golda destinations.

### Файлы

- [`src/windows_memory_x86.rs`](../src/windows_memory_x86.rs) — machine-code helpers.
- [`src/pe64.rs`](../src/pe64.rs) — checked import-block separation и memory imports.
- [`src/codegen_x86_64.rs`](../src/codegen_x86_64.rs) — Windows allocation/free dispatch,
  helper emission и IAT relocations вместо legacy OwnedBuf arena.
- [`src/stdlib.rs`](../src/stdlib.rs) — memory intrinsics больше не Linux-only;
  остальные checked host operations сохраняют target gate.
- [`runtime/host/try_owned_buffer.gld`](../runtime/host/try_owned_buffer.gld) — общий
  Golda wrapper/контракт Linux/Windows x86-64.
- [`selfhost/r1/windows/memory_probe.gld`](../selfhost/r1/windows/memory_probe.gld) —
  acceptance input, без host argv/I/O intrinsics кроме уже существующего println.

## Memory contract

Physical owner layout прежний: `[word_count, zeroed word payload...]`.
Byte views по-прежнему word-oriented storage, а не packed-byte allocator.
Размер проверяется до `(words+1)*8` и до WinAPI call. Нулевая/отрицательная
allocation не создаёт mapping; bounds/initialization/linear-owner/borrow guards
не изменены и не отключены.

| Ситуация | Windows policy |
|---|---|
| `empty_buf()` / free empty owner | без WinAPI memory calls |
| raw `alloc_buf`: invalid size / overflow / OS refusal | fail-stop exit 103 |
| `try_resize_buf`: short status slice | trap 102 до allocation |
| requested words ≤0 | unchanged old owner, status -22 |
| byte arithmetic overflow | unchanged old owner, status -75 |
| VirtualAlloc returns NULL | unchanged old owner, **normalized -12** |
| new allocation и release old успешны | new owner, status 0 |
| old VirtualFree refused, rollback new успешен | unchanged old owner/bytes, **normalized -5** |
| rollback new тоже refused | fail-stop exit 103, не ложный recoverable success |
| ordinary `free_buf`: VirtualFree refused | fail-stop exit 103 |

`-12/-5` — явная cross-platform policy, **не raw GetLastError и не доказанное
равенство всех Windows ошибок Linux errno**. OS allocation refusal и arithmetic
validation различаются. Нет обещания recovery от process kill, OS crash или
неисправимого cleanup failure. Returned owner всегда единственный допустимый
owner после consuming resize, включая failure. Старые borrows не оживают.

DMA legacy arena не преобразована в VirtualAlloc: это другой capability path,
и данный increment не объявляет hardware/DMA parity.

## Проверка: три разных уровня, их нельзя смешивать

### 1. PE/target/linear-contract tests — PASS

[`tests/windows_memory_tests.rs`](../tests/windows_memory_tests.rs):
два cross-host Rust tests, 56 PE images = семь cases × O0–O3 × normal/diagnostic.

- Independent PE parser проверяет AMD64/PE32+, import directory, IAT/ILT,
  все девять names, terminators и отсутствие overlap с names/payload.
- При append imports offsets больше не hardcoded на семь entries: import block
  вырос с 512 до 1024 bytes, relocation uses обновлены согласованно.
- Stale owner/borrow rejects сохраняются для Windows.
- На memory-increment ревизии checked Linux host I/O и `project_driver`
  **fail closed с E0902** на Windows; memory support не открывает случайно
  Linux syscall helpers. Последующий file increment открывает только пять
  перечисленных там host APIs; project driver и raw byte APIs остаются закрыты.
- Export manifest явно различает Windows-target binary и native host execution.

### 2. x86 CPU + instrumented Win64 API shims — PASS, **не native**

[`tests/support/windows_memory_emulate.py`](../tests/support/windows_memory_emulate.py)
независимо загружает PE и исполняет его в Unicorn 2.1.4 с узким WinAPI shim.
**56/56 images PASS**, ни одного выполненного Linux syscall.

Семь cases: success, allocation refusal, successful rollback after refused old
release, double cleanup failure, ordinary free failure, short status, raw alloc
refusal. Fault injection заменяет только конкретные IAT call instructions в
**тестовых copies** на FALSE/NULL return, не модифицирует production DLL/runtime.

Проверяется не только return value:

- WinAPI entry RSP alignment и выделенный 32-byte shadow space;
- poison volatile RCX/RDX/R8–R11 и XMM0–5, overwrite shadow space;
- правильные VirtualAlloc/VirtualFree arguments;
- live integer/string/scalar-FP values через foreign calls (inputs black_box);
- сохранение prefix и untouched old owner при refusal/rollback;
- две одновременно живые allocations по 16 MiB и 16 repeated allocate/free
  pairs, zeroed tail и отсутствие overlap;
- в success case **35 allocations / 35 releases**, один большой allocation
  refusal, zero remaining mappings; max modeled live mapping bytes 33562624;
- fail-stop cases допускают остаточные mappings только перед process teardown,
  не объявляют их успешно освобождёнными.

**Shim не является Windows kernel, loader, memory manager, commit accounting или
native ABI implementation.** Этот результат нельзя использовать для закрытия
Windows native acceptance или полного этапа 5.

### 3. Actual Windows execution — **NOT_RUN / required**

В текущей среде Linux; `wine`, `wine64` и native Windows runner отсутствуют.
Wine также не подменял бы требуемый actual Windows gate. Никакой успешный Windows
CI run, job URL или receipt не придуман.

Добавлены готовые native gate и CI configuration:

- [`native_windows_executes_all_memory_images`](../tests/windows_memory_tests.rs)
  существует только под `cfg(windows, x86_64)` и реально запускает все 56 PE.
  Проверяет exit code, stdout и stderr каждого child; marker печатается только
  после assertions.
- [`windows_memory_native_gate.py`](../selfhost/tools/windows_memory_native_gate.py)
  отказывается работать на non-Windows-x86-64 (проверено: exit 2), требует три
  выполненных Rust tests, 56 уникальных execution markers, правильный manifest,
  свежие source/image hashes. Просто экспорт PE не может стать native PASS.
- [`test_windows_memory_gate.py`](../selfhost/tools/test_windows_memory_gate.py)
  проверяет negative cases: missing/duplicate markers, emulation schema,
  non-native target, stale sources, failed process и отсутствие native test.
- [`.github/workflows/windows-memory.yml`](../.github/workflows/windows-memory.yml)
  — `windows-2022`, manual dispatch / pull request, сохранение receipt/logs/images
  даже при failure. Workflow **подготовлен, но из этой сессии не запускался**;
  commit/push/PR для запуска не выполнялись.

Ожидаемый native output — `tmp_bench/windows_memory/native.json` со scope
**memory foundation only**. Даже успешный этот gate не закрыл бы ещё отсутствующие
Windows project I/O/process APIs.

## Linux regression / evidence

Финальные результаты после полного повторного прогона:

| Проверка | Результат |
|---|---|
| Linux Cargo debug, включая compile-fail doctests | **711 passed, 0 failed, 0 ignored** |
| Linux Cargo release, включая compile-fail doctests | **711 passed, 0 failed, 0 ignored** |
| Golda O0–O3 matrix | **132 records / 33 entrypoints / 1324 test executions, PASS** |
| B0 baseline/capabilities/targets/examples/tooling/benchmark | **287 records, 0 failed** |
| Independent receipt structure/freshness | **PASS, 245 source hashes** |
| PE CPU + Win64-shim, после финального export | **56/56 PASS; native_windows=false** |
| Inventory | **144 rows / 48 Golda assets; all row/asset hashes verified** |
| Actual Windows native execution | **NOT_RUN; required** |
| Этап 5 целиком | **IN_PROGRESS / stage5_complete=false** |

Linux baseline summary:
[GOLDA_R1_WINDOWS_MEMORY_RECEIPT.json](GOLDA_R1_WINDOWS_MEMORY_RECEIPT.json),
раздел `stage5_increment` с явным `native_windows.executed=false`.
Отдельный persisted non-native evidence:
[GOLDA_R1_WINDOWS_MEMORY_EMULATION.json](GOLDA_R1_WINDOWS_MEMORY_EMULATION.json).
Ни один из этих документов не является Windows native acceptance receipt.

Raw evidence (ignored artifacts):
`tmp_bench/r1_windows_memory/{receipt.json,debug-test.json,release-test.json,golda_tests.json}`,
`tmp_bench/windows_memory/{images/manifest.json,emulation.json}`.
Финальные логи: `tmp_bench/r1_windows_memory_regression.log`,
`tmp_bench/r1_windows_memory_golda_tests.log`, `tmp_bench/windows_emulation_final.log`.

- Raw Linux baseline SHA-256: `2b18fb72513e8eecc4198923ba71b3dcfd2551953df28f07154a9f6ea1acb91a`.
- Golda matrix SHA-256: `ddb00dc4332a0ff051617ebd9a687de2d869c2841c37df17fbdba41d35cef672`.
- Debug B0 compiler SHA-256: `1c16abd7a6e29c9f48c5025182f9317e5004c5468e6f49194989eb8c388abcda`.

Оба compiler binary hashes новые; существующие изменённые compiler modules —
`lib.rs`, `codegen_x86_64.rs`, `pe64.rs`, `stdlib.rs`, плюс новый
`windows_memory_x86.rs`. Все остальные `src/` hashes сверены с этапом 4, включая
mandatory verifier modules: они не менялись. Ни один тест не отключён, полный
Rust toolchain включает rustdoc. Windows native-only test не компилировался на
Linux и отдельно отмечен NOT_RUN, а не спрятан за ignored/pass.
Первый полный прогон был остановлен после успешного debug suite во время
release build: исправлен parser native markers для single-thread libtest output
(`test name ... WINDOWS_NATIVE_PASS ...`). Артефакты этого незавершённого прогона
сохранены в `tmp_bench/r1_windows_memory_before_marker_fix/` и **исключены из
финального baseline**. Полный прогон перезапущен после исправления. Golda matrix
из независимого запуска остаётся валидной: B0 binary и все её source hashes
сверяются отдельно и исправлением Python gate не изменены.

Изменён B0 compiler, поэтому старые receipts этапов 1–4 не считаются проверкой
этого increment. Cross-host tests и emulation не выдаются за Windows native tests.

## Воспроизведение

На Linux для PE/CPU-shim проверки (temporary B0 tooling):

```sh
cargo test --test windows_memory_tests
python3 -m pip install --target .local/windows-test-deps unicorn==2.1.4
PYTHONPATH="$PWD/.local/windows-test-deps" python3 tests/support/windows_memory_emulate.py
```

На actual Windows x86-64 с Python и полным Rust toolchain:

```text
python selfhost/tools/windows_memory_native_gate.py
```

Full Linux regression требует полного toolchain с rustdoc:

```sh
RUSTFLAGS='-C linker=cc -C linker-features=-lld' RUST_MIN_STACK=16777216 \
python3 selfhost/tools/r0_baseline.py \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_windows_memory \
  --summary docs/GOLDA_R1_WINDOWS_MEMORY_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_windows_memory/receipt.json
```

Unicorn/Python — только отдельная временная тестовая инфраструктура, не default
production dependency и не способ запуска Golda программ на Windows.

## Открытые пункты этапа 5

1. Получить actual Windows native receipt для memory foundation.
2. UTF-8/UTF-16 path/argv contract; Wide WinAPI file I/O, real handle ownership,
   short I/O, no-clobber publication и error mapping.
3. Windows metadata/file identity и project path semantics, strict source loading,
   adaptive project snapshot, persisted map и artifact publication.
4. CreateProcessW argv/environment/handle inheritance, binary file captures,
   wait/exit semantics и cleanup faults.
5. Integrated Windows driver, resource/exhaustion/UTF-8/space-path tests на actual
   Windows; затем отдельный итоговый acceptance этапа 6.

**Полный R1 и этап 5 остаются IN_PROGRESS.** PE export, CPU emulation и добавление
CI yaml не превращаются в native parity; compiler/self-hosting этим не заявлены.
