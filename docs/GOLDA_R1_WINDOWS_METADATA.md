# R1 этап 5 — Windows descriptor metadata / random access (четвёртый increment)

Дата: 2026-11-28. **Этап 5 — IN_PROGRESS, actual Windows native — NOT_RUN.**
Продолжение [argv/environment](GOLDA_R1_WINDOWS_CONTEXT.md),
[checked file I/O](GOLDA_R1_WINDOWS_FILE.md) и [memory](GOLDA_R1_WINDOWS_MEMORY.md).
Реализованы `host_fstat`, `host_seek`, `host_truncate` для private Windows disk
files и отдельные Golda wrappers. **Path-based no-follow `host_lstat`, directories,
publication и process launch здесь не реализованы** и не разблокированы случайно.

> Исторический snapshot четвёртого increment. Следующий
> [Windows paths/publication increment](GOLDA_R1_WINDOWS_PATH.md) добавляет
> отдельный GWP1 `host_lstat` и directory/publication primitives; прежние
> E0902-ограничения ниже описывают состояние этого snapshot, не текущую ветку.
> Старые receipt/counts не переименованы в новые результаты.

## Реализация

- [`runtime/host/windows_metadata.gld`](../runtime/host/windows_metadata.gld):
  WindowsFileMetadata, GWM1 decoder, identity tuple comparison, typed seek/EOF.
- [`selfhost/r1/windows/metadata_probe.gld`](../selfhost/r1/windows/metadata_probe.gld):
  Unicode file, binary data, live GPR/FP/borrow checks, cursor/length/identity.
- [`windows_metadata_x86.s`](../runtime/host/windows_metadata_x86.s): временный B0
  encoding source; [`generate_windows_metadata.py`](../selfhost/tools/generate_windows_metadata.py)
  — deterministic binutils encoder/`--check`;
  [`src/windows_metadata_x86.rs`](../src/windows_metadata_x86.rs) — checked-in
  byte tables и symbolic IAT/BSS relocations.
- PE import count 16→20: GetFileType, GetFileInformationByHandle,
  SetFilePointerEx, SetFileInformationByHandle. IAT/ILT/descriptor/name positions
  вычисляются из count, остаются внутри 1024-byte block вне user rodata.
- Mandatory verifier modules не изменены: initialized mutable u8 view обязателен
  для output, readonly inputs нельзя превратить в writable storage, target,
  arity/type/effect contracts остаются обязательными.

Emitted PE вызывает KERNEL32 напрямую: ни CRT, ни Rust/Python/C runtime helper,
ни assembler/linker executable не вызываются программой. Cargo/Golda compilation
не запускают генератор: encodings checked-in. B0 compiler всё ещё Rust; все
новые host-language/template/test tools включены в
[retirement ledger](GOLDA_REWRITE_MANIFEST.json), не объявлены Golda-only rewrite.

## Descriptor и error policy

Поддержаны **только private fd 3..255**, выданные Windows host_open/create_new,
с полным 64-bit HANDLE из существующей таблицы. 0/1/2 остаются borrowed streams:
новые операции на них → -9, даже если stdout был redirected в disk file.
Closed/negative/wide numeric fd → -9. Нет CRT fd/foreign HANDLE import.
При нескольких invalid inputs сначала проверяется numeric fd range, затем
arguments/buffer bounds, затем slot/type lookup; precedence отличается от
произвольной Windows/POSIX syscall реализации.
Runtime single-threaded: concurrent close/reuse/seek/truncate не поддержаны.

GetFileType обязан вернуть FILE_TYPE_DISK (1). Pipe/char/other type:
seek/truncate → **-29**, fstat → **-95**; GetFileType=0 читает GetLastError,
unknown failure → -5. Это bounded disk-file increment, не generic device metadata.
GetFileInformationByHandle не предоставляет no-follow path lookup; handle,
полученный обычным host_open, имеет обычную Windows follow/reparse semantics.

GetLastError нормализуется до возвращения helper: базовый subset из file layer
(2/3→-2, 5→-13, 6→-9, 8/14→-12, 32/33→-16, 39/112→-28,
80/183→-17, 87/123→-22, 206→-36, 1113→-84, 995→-125,
109/232→-32, unknown→-5) плюс **131→-22**, **534→-75**,
**1/50→-95**, **19→-30**. Это policy subset, не полный raw Win32/POSIX mapping.

## GWM1: не Linux struct stat

Raw `host_fstat(fd, initialized_mutable_bytes)` требует capacity≥64 и при успехе
возвращает **64**, публикуя ровно первые 64 bytes. Suffix не затрагивается.
Короткий buffer → -22; API сначала пишет в private 52-byte local
BY_HANDLE_FILE_INFORMATION. Caller output обновляется только после success и
проверки signed size range, при failure/overflow остаётся прежним.

| Offset | Width | Little-endian field |
|---|---|---|
| 0 | 4 | ASCII `GWM1` (0x314d5747) |
| 4 | 4 | record extent 64 |
| 8 | 4 | raw Windows file attributes |
| 12 | 4 | volume serial number |
| 16 | 8 | classic file index high/low combined, **unsigned** |
| 24 | 8 | file size, nonnegative signed 64-bit |
| 32 | 4 | link count |
| 36 | 4 | kind 1 = disk handle |
| 40 | 8 | creation FILETIME |
| 48 | 8 | last access FILETIME |
| 56 | 8 | last write FILETIME |

FILETIME — raw unsigned 100ns ticks since 1601, **не Unix nanoseconds**.
Attributes — не Linux mode/permissions; uid/gid не синтезируются.
Size с установленным sign bit → -75 **до caller publication**.
Decoder проверяет used=64, bounds, magic/extent, kind и signed size.
Linux decoder ожидает used=144 и отклоняет GWM1, вместо тихой ложной POSIX metadata.
Запись — versioned Windows adapter contract, не готовый cross-platform project
metadata schema или persisted source-map format.

`windows_same_file` сравнивает `(volume_serial,file_index)`. Classic 64-bit IDs
не являются FileIdInfo 128-bit identifier, глобальным security identity или
защитой от reuse после delete/rename. Filesystem/network provider может иметь
собственные ограничения stable IDs; unsupported-provider detection и project
identity policy ещё нужны перед интегрированным Windows loader. Metadata может
измениться сразу после query; TOCTOU/hostile-parent protection не заявляется.

## Seek / truncate

`host_seek(fd, signed_offset, whence)`:

- whence 0/1/2 = FILE_BEGIN/CURRENT/END, остальные full-width values → -22;
- negative Start → -22 до OS call; negative Current/End допустимы, пока resulting
  position допустима Windows; arithmetic/negative-seek error нормализуется;
- SetFilePointerEx получает signed **64-bit** offset и private out-position;
  success возвращает nonnegative position. Неправдоподобный negative result →
  -75, без обещания rollback уже изменённого foreign cursor;
- position >4 GiB не усечена; seek сам не расширяет файл. Это не atomic seek+I/O.

`host_truncate(fd, nonnegative_length)` использует
**SetFileInformationByHandle(FileEndOfFileInfo, 8-byte signed EOF)**, а не
seek→SetEndOfFile→restore. Поэтому backend не переставляет cursor и не создаёт
неоднозначного restore-failure path. Length<0 → -22, readonly отказ сохраняется
как negative status. На success возвращается 0; cursor может оставаться за EOF.

**Расширение не обещает zero-filled/initialized bytes**: это Windows EOF policy,
не перенос Linux ftruncate hole contract. Caller должен явно записать bytes до
чтения/разбора. Shim специально заполняет extension `0xCC`, а не нулями.
Ошибка не обещает transactional rollback чужих/OS partial changes или concurrent
writer effects. Нет fsync/crash-durability, atomic read-modify-write или sparse
allocation guarantee. Native fixture не создаёт гигабайтный EOF для проверки
64-bit arithmetic: используется большой position без write/extension.

## Проверки и native gate

[`tests/windows_metadata_tests.rs`](../tests/windows_metadata_tests.rs):
**112 PE images = 14 cases × O0–O3 × normal/diagnostic**.
Независимый PE parser проверяет 20 imports, table boundaries и payload separation;
CPU execution проверяет RIP-relative descriptor lookups и полные HANDLE values.
Негативные tests оставляют lstat/directories/publication на E0902 и сохраняют
non-x86, initialized-output и mutable-view guards.

[`windows_metadata_emulate.py`](../tests/support/windows_metadata_emulate.py),
Unicorn 2.1.4, независимо моделирует file bytes/position/identity:

- binary Unicode-file roundtrip, seek beyond 4 GiB без huge allocation,
  negative Current/End, invalid origins, grow/shrink без cursor movement;
- тот же identity после close/reopen и при hard-link alias, другой ID у other file;
- **byte-exact 64-byte record oracle**, high volume/index/FILETIME bits и
  size=5368709137; raw header никогда не заменяется platform struct dump;
- short buffer, untouched prefix/suffix, closed/std/wide fd, non-disk handles;
- failed/partially written private OS output, signed-size overflow,
  negative/overflow seek errors, impossible result, EOF access/write-protect,
  failed GetFileType; failures не публикуют caller record;
- high raw HANDLEs, 16-byte Win64 alignment, shadow space, poisoning всех
  volatile GPR/XMM0..5, resource accounting, zero Linux syscalls.

Golda fixed-field decoder использует immutable field bindings. Первоначальная
форма с повторными helper calls внутри return/short-circuit expression была
отклонена existing O2/O3 initialization verifier (E0901); код переформулирован,
**verifier не ослаблялся**, все tiers проверяются на окончательной форме.

**24** images предназначены для actual Windows (success/bounds/identity × 8).
Native Rust harness запускает PE в fresh directories, создаёт реальные hard
links, проверяет итоговые file bytes и сравнивает record attributes/size/
creation/write time с независимым std::os::windows::fs::MetadataExt.
Остальные **88** raw/fault fixtures — CPU/shim-only. Image field `native` —
eligibility, не факт выполнения.

[`windows_metadata_native_gate.py`](../selfhost/tools/windows_metadata_native_gate.py)
требует Windows x86-64, три executed Rust tests, точный 112-image manifest,
24 уникальных native markers и fresh source/image hashes. Non-Windows gate
реально завершился **2 / NATIVE_WINDOWS_REQUIRED**. Negative tooling tests
отвергают stale/partial/emulated/duplicated/forged-case evidence.
[Workflow](../.github/workflows/windows-memory.yml) подготовлен для четырёх gates,
но **не запускался**. Native Windows в этой среде отсутствует.

## Результаты текущей ревизии

| Проверка | Результат |
|---|---|
| Full Linux Rust debug, включая doctests | **717 PASS**, 0 failed, 0 ignored |
| Full Linux Rust release, включая doctests | **717 PASS**, 0 failed, 0 ignored |
| R1 baseline / independent receipt verifier | **287 records PASS**, 273 свежих source hashes |
| Golda O0–O3 native Linux test matrix | **156 records / 39 entrypoints / 1380 executions PASS** |
| Metadata PE CPU/Win64-shim | **112/112 PASS** |
| Context PE CPU/Win64-shim, повторно | **176/176 + 128 quoting executions PASS** |
| File PE CPU/Win64-shim, повторно | **160/160 PASS** |
| Memory PE CPU/Win64-shim, повторно | **56/56 PASS** |
| Python tooling / native-gate negatives | **65 PASS** |
| Three encoding generators / inventory / whitespace | **PASS** |
| Actual Windows native execution | **NOT_RUN; required** |
| Этап 5 / full R1 | **IN_PROGRESS** |

Свежий summary:
[GOLDA_R1_WINDOWS_METADATA_RECEIPT.json](GOLDA_R1_WINDOWS_METADATA_RECEIPT.json),
раздел `stage5_increment` с `stage5_complete=false` и
`native_windows.executed=false`. Persisted CPU/shim evidence:
[GOLDA_R1_WINDOWS_METADATA_EMULATION.json](GOLDA_R1_WINDOWS_METADATA_EMULATION.json).
Это **не native Windows acceptance**. cfg(Windows) execution tests на Linux не
выполнялись и не учитываются как PASS или ignored; Linux tests не отключались.

Из существующих compiler modules после context increment изменены только
`lib.rs`, `codegen_x86_64.rs`, `pe64.rs`, `stdlib.rs`; добавлен
`windows_metadata_x86.rs`. Все остальные compiler hashes, включая mandatory
verifiers и Windows file/context/memory lowering, совпали с context receipt.
Ledger: **166 rows / 54 Golda assets**, 72 compiler Rust files / 70063 lines,
48 Rust test suites / 12095 lines. Это retirement coverage, не процент rewrite.

- Raw receipt SHA-256: `9d8c9eaf4befbdb76a6016f17e72d4e9311d38cb3ae5711b8d67f9cb11823ca7`.
- Golda matrix SHA-256: `dad1b6f3cf7d9bfcb6393f310fcb9cdf23d295a032a6adcc3e4074eee9bceddd`.
- Debug B0 compiler SHA-256: `102d1096daddd8f4cb7d70d7320d58ca65ab357a0b63019dbe5ac74c0d2f12c1`.

Raw evidence (ignored):
`tmp_bench/r1_windows_metadata/{receipt.json,debug-test.json,release-test.json,golda_tests.json}`,
`tmp_bench/windows_metadata/{images/manifest.json,emulation.json}`,
`tmp_bench/windows_context/{images/manifest.json,emulation.json}`,
`tmp_bench/windows_file/{images/manifest.json,emulation.json}`,
`tmp_bench/windows_memory/{images/manifest.json,emulation.json}`.
Логи: `tmp_bench/r1_windows_metadata_regression.log`,
`tmp_bench/r1_windows_metadata_golda_tests.log`,
`tmp_bench/windows_metadata_emulation_final.log`,
`tmp_bench/windows_metadata_{context,file,memory}_emulation.log`,
`tmp_bench/windows_metadata_python_tests.log`.

Предыдущие receipts — исторические snapshots, не fresh acceptance нового
compiler. Commit/push/PR и успешный CI run не выполнялись и не заявляются.
Этап 5 / full R1 всё ещё **IN_PROGRESS**.

## Воспроизведение

Linux B0 с полным Rust toolchain и GNU binutils:

```sh
export RUSTFLAGS='-C linker=cc -C linker-features=-lld'
export RUST_MIN_STACK=16777216
python3 selfhost/tools/generate_windows_metadata.py --check
python3 selfhost/tools/rewrite_inventory.py --check
python3 -m unittest discover -s selfhost/tools
cargo test --test windows_metadata_tests
# Только external test dependency:
python3 -m pip install --target .local/windows-test-deps unicorn==2.1.4
PYTHONPATH=.local/windows-test-deps python3 tests/support/windows_metadata_emulate.py
python3 selfhost/tools/r0_baseline.py --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_windows_metadata \
  --summary docs/GOLDA_R1_WINDOWS_METADATA_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_windows_metadata/receipt.json
```

На actual Windows x86-64 с Rust/Cargo/linker и Python (без Linux linker flags):

```text
python selfhost/tools/windows_memory_native_gate.py
python selfhost/tools/windows_file_native_gate.py
python selfhost/tools/windows_context_native_gate.py
python selfhost/tools/windows_metadata_native_gate.py
```

ОС-тесты автоматические: пользователю не требуется вручную сверять каждый byte.
Но Linux/shim evidence не заменяет эти Windows runs.

## Остаётся в этапе 5

Actual Windows receipts; no-follow path metadata/reparse/identity policy;
directories и explicit publication/no-clobber/cleanup; CreateProcessW, argument
encoding, environment/handle inheritance, wait/exit/captures; integrated Windows
project loader/driver, большие packed-byte inputs и resource limits. Затем —
отдельный integrated acceptance этапа 6. Source compiler / rewrite R2–R11 не закрыты.
