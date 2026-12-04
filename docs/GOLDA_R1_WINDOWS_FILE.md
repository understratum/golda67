# R1 этап 5 — Windows checked file I/O (второй increment)

Дата: 2026-11-28. **Этап 5 — IN_PROGRESS. Native Windows — NOT_RUN.**
> Последующее продолжение: [Windows argv/environment](GOLDA_R1_WINDOWS_CONTEXT.md).
> Ниже — исторический file-increment snapshot; свежие regression receipts там.

Продолжение [Windows memory foundation](GOLDA_R1_WINDOWS_MEMORY.md).
Реализован Windows x86-64 backend для `host_open`, `host_create_new`,
`host_read`, `host_write`, `host_close` и Golda Result/Option wrappers.
Это не Windows project driver, не source compiler и не self-hosting.

## Реализация и границы

- [`runtime/host/windows_file.gld`](../runtime/host/windows_file.gld): строгая
  проверка пути, open/create/close, write-all, Option-byte read / checked byte write.
- [`src/windows_file_x86.rs`](../src/windows_file_x86.rs): checked-in B0 encodings;
  [`windows_file_x86.s`](../runtime/host/windows_file_x86.s) — обозримый encoding
  source; [`generate_windows_file.py`](../selfhost/tools/generate_windows_file.py)
  — детерминированный временный генератор/`--check` (GNU binutils).
  **Ни Cargo build, ни Golda compilation, ни emitted executable не запускают
  assembler/generator/linker или Rust/Python/C runtime helper.** Исполняемый PE
  обращается непосредственно к KERNEL32. Rust B0 compiler и временные средства
  генерации/тестирования ещё не перенесены на Golda; они явно включены в
  [retirement ledger](GOLDA_REWRITE_MANIFEST.json).
- PE import layout расширен с 9 до 12 imports: `GetLastError`,
  `MultiByteToWideChar`, `CreateFileW`. Размеры IAT/ILT/descriptor вычисляются,
  rodata payload отделён от import block 1024 bytes. Старый `CreateFileA`
  остаётся для legacy `std.fs.write_file`; этот legacy API **не стал** новым
  checked Unicode API и не входит в данный acceptance.
- RIP-relative IAT/BSS relocations; Win64 shadow space, 16-byte stack alignment,
  сохранение nonvolatile GPRs и live Golda XMM0..5. Не добавлены CRT DLL wrappers.
- Mandatory verifiers не ослаблены: arity/types, initialized byte views,
  mutability/borrows, purity/IRQ и target seals остаются обязательными.
  Разрешены только указанные пять host APIs на Windows x86-64.

## Контракт путей

Путь — counted Golda `str`, содержащий **строгий UTF-8 без embedded NUL**.
Raw helper повторно проверяет его на границе OS; Golda preflight не заменяет
проверку storage/type безопасности и не является единственной UTF-8 проверкой.

1. Empty/NUL/invalid open mode → `-22`; byte length >131068 → `-36`.
2. `MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, explicit byte length)`:
   invalid UTF-8 → `-84`, никаких replacement characters.
3. Не более **32766 UTF-16 code units**, плюс завершающий NUL. Supplementary
   scalar занимает две code units. Временный zeroed buffer 65536 bytes выделен
   через `VirtualAlloc`; повторная конверсия обязана вернуть ожидаемый размер.
4. `CreateFileW`: без normalization, slash rewrite, implicit `\\?\` prefix или
   locale/code-page fallback. Relative paths относятся к OS working directory.
   Windows reserved names, symlinks, sharing/access rules и ограничения long
   paths остаются правилами OS. Это не sandbox/hostile-parent protection и не
   обещание, что каждый допустимый Unicode path будет принят Windows.
5. Ошибка CreateFile/конверсии сохраняется **до cleanup**. Temporary mapping
   освобождается и при success, и при recoverable failure; отказ VirtualFree
   — fail-stop **exit 103**, а не ложный успешный open.

`host_open(path,0)` → GENERIC_READ / OPEN_EXISTING;
`host_open(path,1)` → GENERIC_WRITE / CREATE_ALWAYS;
`host_create_new(path)` → GENERIC_WRITE / CREATE_NEW (не clobber existing).
Share mode READ|WRITE|DELETE, ordinary file attributes, security attributes NULL,
не inheritable. Append/seek/truncate/directory modes здесь не реализованы.

## Дескрипторы и checked I/O

В BSS явно зарезервирован непересекающийся диапазон `0x200..0xA00`: 256
64-bit slots. Это **Golda numeric fd**, не raw Win32 HANDLE и не CRT fd.

- 0/1/2 — borrowed standard handles через GetStdHandle; `host_close(0..2)` → `-9`.
- 3..255 — максимум **253** private files. Full table → `-24` **до создания
  файла**. Освобождённый slot переиспользуется; Windows HANDLE хранится без
  усечения до 32 bits. NULL/INVALID std handle → `-9`.
- `host_close` retires slot ровно один раз **до CloseHandle**. FALSE возвращает
  normalized error; повторять close нельзя. При неоднозначном отказе raw HANDLE
  может остаться до process teardown — это не обещание recoverable cleanup без
  потери ресурса. Fault test явно учитывает этот случай отдельно от normal
  no-leak assertions. Numeric stale-fd alias после reuse имеет обычную fd
  семантику; это не generation-safe owner type.
- Таблица — процессная, **single-threaded**: concurrent/reentrant runtime file
  operations не поддержаны. Нет передачи arbitrary foreign HANDLE в `host_*`.
- `host_read(fd,&mut [u8],offset,count)` / `host_write(fd,&[u8],offset,count)`:
  fd вне 0..255 → `-9`; negative/overflow/out-of-view bounds → `-22`, без OS I/O.
  Полностью initialized byte views обязательны даже для read.
- Valid numeric fd + valid bounds + count=0 → 0 без lookup/OS call, даже если
  private slot закрыт; invalid numeric fd остаётся ошибкой. Это явная policy.
- Каждый OS transfer ограничен **65536 bytes**, возвращается фактический count;
  short transfer не ошибка. Returned count > requested → `-5`.
- Read EOF, ERROR_HANDLE_EOF (38), ERROR_BROKEN_PIPE (109) → 0.
  Прочие ошибки отрицательные; read error не выдаёт initialization credit для
  untouched tail и не обещает rollback уже изменённых OS bytes.
- `windows_write_all` повторяет partial writes; нулевой progress → Err(-5).
  При ошибке уже записанный prefix не откатывается.
- `windows_next_byte` возвращает Option[u8]: EOF отдельно от каждого byte 0..255.
  `windows_put_byte` — checked bulk-backed write. Старые raw `host_read_byte` /
  `host_write_byte` по-прежнему **E0902** на Windows, а не fake success.

Нормализация GetLastError (не raw OS numbers, не полная POSIX equivalence):

| Win32 error | status |
|---|---|
| 2, 3 | -2 (missing) |
| 4 | -24 (descriptors) |
| 5 | -13 (access) |
| 6 | -9 (handle) |
| 8, 14 / NULL temporary allocation | -12 (memory) |
| 32, 33 | -16 (sharing/lock) |
| 39, 112 | -28 (space) |
| 80, 183 | -17 (exists) |
| 87, 123 | -22 (invalid) |
| 206 | -36 (path length) |
| 1113 | -84 (encoding) |
| 109, 232 on write / other non-EOF paths | -32 (pipe) |
| 995 | -125 (cancelled) |
| unclassified | -5 (I/O) |

## Независимые проверки и native gate

[`tests/windows_file_tests.rs`](../tests/windows_file_tests.rs) формирует
**160 PE images = 20 cases × O0–O3 × normal/diagnostic**.
[`windows_pe.rs`](../tests/support/windows_pe.rs) независимо разбирает PE imports,
проверяет их границы и RIP-relative descriptor-table relocations; используется
также memory suite, без зависимости от compiler encoder.

[`windows_file_emulate.py`](../tests/support/windows_file_emulate.py), Unicorn
2.1.4, выполняет машинные инструкции и instrumented Win64 API shims:

- roundtrip с `данные 😀 space.bin`, binary NUL/255/CRLF, supplementary scalar,
  CreateNew collision, overwrite/truncation, close/reuse, EOF;
- raw invalid UTF-8, NUL/empty path, mode/bounds/negative errors, реальные
  counted strings длиной 32767 и 131069 bytes, missing parent;
- 253 одновременных private handles, refusal 254-го без создания файла,
  285 успешных opens/closes за сценарий;
- 132096-byte file в 129 chunks; binary stdin/stdout/stderr;
- allocation/conversion/mismatched conversion/CreateFile failures, fatal temp
  cleanup, retired failed close, failed/zero/overreported writes, read
  cancellation/broken pipe/EOF, write-all partial progress и 65536-byte cap;
- raw HANDLE выше 32-bit диапазона; poisoning всех volatile GPR/XMM0..5 и home
  slots; stack alignment, syscall prohibition и accounting handles/mappings.

**Shim PASS не является native Windows PASS.** Из этих 160 образов ровно
**40** (первые пять cases × 8) предназначены для actual Windows OS execution.
Поле `native` в image manifest — **пригодность для native gate**, а не
свидетельство запуска; в emulation receipt `native_windows=false`.
Остальные 120 используют fault/cap instrumentation и не считаются native
acceptance. Cap fixture использует большой local byte array и не доказывает
native Windows large-stack safety; перенос больших packed-byte inputs на
OS-backed storage/stack-probing и large-input Windows gate ещё открыт.

[`windows_file_native_gate.py`](../selfhost/tools/windows_file_native_gate.py)
на actual Windows x86-64 требует три выполненных Rust tests, 40 уникальных
native markers, точный 160-image manifest, hashes и неизменные sources. Native
Rust test запускает PE в fresh directories, проверяет exit/stdout/stderr и
фактическое содержимое Unicode/chunk files, piped binary input, non-creation при
full table. Linux gate обязан завершаться кодом **2 NATIVE_WINDOWS_REQUIRED**.
Negative tests отвергают missing/duplicate/extra markers/images, stale sources,
неверный schema/target/exit/case, path escape и попытку выдать shim case за native.
Workflow [windows-memory.yml](../.github/workflows/windows-memory.yml) подготовлен
для обоих native gates, но здесь не dispatch/run и не источник полученного PASS.

## Воспроизведение

В Linux sandbox с полным Rust toolchain и GNU binutils:

```sh
export RUSTFLAGS='-C linker=cc -C linker-features=-lld'
export RUST_MIN_STACK=16777216
python3 selfhost/tools/generate_windows_file.py --check
python3 selfhost/tools/rewrite_inventory.py --check
python3 -m unittest discover -s selfhost/tools
cargo test --test windows_file_tests --test windows_memory_tests
# Отдельная test-only dependency; не часть compiler/runtime:
python3 -m pip install --target .local/windows-test-deps unicorn==2.1.4
PYTHONPATH=.local/windows-test-deps python3 tests/support/windows_file_emulate.py
PYTHONPATH=.local/windows-test-deps python3 tests/support/windows_memory_emulate.py
python3 selfhost/tools/r0_baseline.py --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_windows_file \
  --summary docs/GOLDA_R1_WINDOWS_FILE_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_windows_file/receipt.json
```

На **actual Windows x86-64**, с Rust/Cargo/Python для временного B0 test runner
(не с Linux RUSTFLAGS/linker settings):

```text
python selfhost/tools/windows_memory_native_gate.py
python selfhost/tools/windows_file_native_gate.py
```

Если gate не был реально выполнен на Windows, отсутствие native receipt нельзя
заменить exported PE, synthetic marker fixture или успешной Linux регрессией.

## Результаты текущей ревизии

| Проверка | Результат |
|---|---|
| Full Linux Rust debug, включая doctests | **713 PASS**, 0 failed, 0 ignored |
| Full Linux Rust release, включая doctests | **713 PASS**, 0 failed, 0 ignored |
| R1 baseline / independent receipt verifier | **287 records PASS**, 255 свежих source hashes |
| Golda O0–O3 native Linux test matrix | **140 records / 35 entrypoints / 1340 executions PASS** |
| Windows file PE CPU/Win64-shim | **160/160 PASS** |
| Windows memory PE CPU/Win64-shim, повторно на новом compiler | **56/56 PASS** |
| Python tooling / native-gate negative tests | **31 PASS** |
| Generator determinism / inventory / whitespace | **PASS** |
| Actual Windows native execution | **NOT_RUN; required** |
| Этап 5 / full R1 | **IN_PROGRESS** |

Свежий summary: [GOLDA_R1_WINDOWS_FILE_RECEIPT.json](GOLDA_R1_WINDOWS_FILE_RECEIPT.json),
раздел `stage5_increment`, где `stage5_complete=false` и
`native_windows.executed=false`. Отдельный persisted file CPU/shim evidence:
[GOLDA_R1_WINDOWS_FILE_EMULATION.json](GOLDA_R1_WINDOWS_FILE_EMULATION.json).
Это **не native Windows receipts**. Отдельные cfg(Windows) execution tests на
Linux не выполнялись и не учитываются как PASS; ни один Linux test не отключён.

- Raw receipt SHA-256: `07593c5cc088ebaf8e1d0081e83c9b80d34b23a020ef9221e3f4b18d85fb837a`.
- Golda matrix SHA-256: `c193746b05dc9676009c854dd1b02801d2955700beaa3a2ef535727f06133be7`.
- Debug B0 compiler SHA-256: `d7b7912560bea0852a8465199659f9715c967af97d89eb7eac541f70be6805d3`.

Из существующих compiler modules после memory increment изменены только
`lib.rs`, `codegen_x86_64.rs`, `pe64.rs`, `stdlib.rs`; добавлен
`windows_file_x86.rs`. Все остальные compiler source hashes, включая mandatory
verifiers и memory lowering, совпали с предыдущим memory receipt. Ledger:
**152 rows / 50 Golda assets**, 70 compiler Rust files / 69672 lines,
46 Rust test suites / 11889 lines. Это retirement coverage, не процент rewrite.

Raw evidence (ignored):
`tmp_bench/r1_windows_file/{receipt.json,debug-test.json,release-test.json,golda_tests.json}`,
`tmp_bench/windows_file/{images/manifest.json,emulation.json}`,
`tmp_bench/windows_memory/{images/manifest.json,emulation.json}`.
Логи: `tmp_bench/r1_windows_file_regression.log`,
`tmp_bench/r1_windows_file_golda_tests.log`, `tmp_bench/windows_file_emulation.log`,
`tmp_bench/windows_file_memory_emulation.log`, `tmp_bench/windows_file_python_tests.log`.
Non-Windows native gate действительно завершился кодом 2; успешный CI run,
commit, push или PR не заявляются.

Предыдущие memory/driver receipts — исторические snapshots их исходных ревизий,
не свежие receipts изменённого compiler. Они не переписываются задним числом.

## Что остаётся в этапе 5

Actual Windows x86-64 runs; OS-backed large packed-byte buffers/large-input and
resource exhaustion checks; argv/environment с явной UTF-16 policy; checked
metadata/identity/random access/directories/publication; process launch/wait и
capture; integrated Windows project driver. Linux-only regressions, PE export
и CPU emulation не закрывают эти пункты. Full R1 и rewrite R2–R11 не завершены.
