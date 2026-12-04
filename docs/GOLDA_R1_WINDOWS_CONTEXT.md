# R1 этап 5 — Windows argv/environment (третий increment)

Дата: 2026-11-28. **Этап 5 — IN_PROGRESS. Actual Windows native — NOT_RUN.**
> Следующее продолжение: [Windows descriptor metadata / random access](GOLDA_R1_WINDOWS_METADATA.md).
> Ниже — исторический context-increment snapshot; свежие receipts находятся там.

Продолжение [checked Windows file I/O](GOLDA_R1_WINDOWS_FILE.md) и
[Windows memory foundation](GOLDA_R1_WINDOWS_MEMORY.md).
Это runtime foundation, не Windows project driver, source compiler или self-hosting.

## Что реализовано

На Windows x86-64 разрешены ещё четыре checked host intrinsics:
`host_arg_count`, `host_arg_at`, `host_env_count`, `host_env_at`.
Остальные platform-specific операции не были глобально разблокированы.

- `GetCommandLineW` → bounded counted command-line parse → strict UTF-8 snapshot.
- `GetEnvironmentStringsW` → bounded raw entry enumeration → strict UTF-8 snapshot
  → `FreeEnvironmentStringsW` до публикации snapshot.
- `WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, explicit UTF-16 length)`:
  никакого locale/code-page fallback, WTF-8 или replacement для surrogate errors.
- Независимая lazy initialization для argv и environment; успешные borrowed
  strings неизменяемы и живут до process exit, включая последующие host calls.
- Golda Result/Option wrappers и **exact-key** lookup с различением absent/empty.
- Win64 stack alignment/shadow space, сохранение nonvolatile GPRs и XMM0..5;
  Linux entry-stack path остаётся прежним и не используется Windows helpers.
- PE import layout расширен с 12 до 16 KERNEL32 imports. Layout проверяется
  независимым PE parser; bounded pointer/count arithmetic и RIP-relative
  context relocations дополнительно проходят CPU/shim execution checks.

### Исходники

- [`runtime/host/windows_context.gld`](../runtime/host/windows_context.gld) — Golda
  API wrappers и policy, включая `windows_env_lookup_exact`.
- [`selfhost/r1/windows/context_probe.gld`](../selfhost/r1/windows/context_probe.gld)
  — live scalar/FP/borrow acceptance input.
- [`windows_context_x86.s`](../runtime/host/windows_context_x86.s) — временный B0
  обозримый encoding source; [`generate_windows_context.py`](../selfhost/tools/generate_windows_context.py)
  — deterministic GNU binutils encoder/`--check`;
  [`src/windows_context_x86.rs`](../src/windows_context_x86.rs) — checked-in bytes
  и symbolic import/BSS relocations.

Ни Cargo build, ни компиляция Golda source, ни emitted executable не запускают
этот assembler/generator. PE не требует CRT/Rust/Python/C runtime helper и
обращается напрямую к KERNEL32. Сам B0 compiler всё ещё Rust; template, generated
Rust и Python tools явно включены в [retirement ledger](GOLDA_REWRITE_MANIFEST.json).
Это не завершённый Golda-only build/release path.

## Command-line contract

Windows предоставляет **одну UTF-16 command line**, а не POSIX argv vector.
Определена следующая Golda grammar (не shell и не обещание полной совместимости
со всеми Windows runtimes):

1. Space и TAB вне quotes разделяют tokens; ведущие/повторные разделители
   пропускаются. CR/LF и другие characters не являются разделителями.
2. `"` группирует текст; `""` создаёт пустой token, если это целый argument.
   Внутри quoted segment две соседние quotes дают literal quote.
3. Перед quote `2n` backslashes дают `n` backslashes и quote rule; `2n+1`
   дают `n` backslashes и literal quote. Не перед quote backslashes буквальны.
4. Quoted/unquoted fragments одного token склеиваются; незакрытая quote
   потребляет остаток command line. Wildcard/env/response-file/shell expansion нет.
5. **Одинаковая grammar применяется к argv[0]**, в отличие от особого CRT
   executable-name parser. Для стандартно quoted executable path это совпадает
   с обычным запуском; для exotic raw command lines CRT equivalence не заявлена.
6. Пустая/whitespace-only command line → 0 arguments, без подстановки executable
   имени. В штатном OS launch argv[0] — переданный executable token, не заново
   вычисленный GetModuleFileNameW path.
7. Command line ограничена **32766 UTF-16 units + NUL**, descriptor capacity
   32768 entries. Oversize → `-7` до allocation. Каждый token конвертируется
   строго: непарный surrogate в любом argument отвергает **весь** snapshot.

Future Windows process-launch encoder должен соблюдать этот контракт, а не
считать shell string или POSIX vector взаимозаменяемыми. В данном increment
CreateProcessW/launch/wait ещё не реализованы.

## Environment contract

- Snapshot **lazy на первом env query**, а не обещанный snapshot на момент
  process entry. Windows environment mutations/reentrant/concurrent init не
  поддержаны. При отсутствии mutators среда является inherited environment.
- Исходный OS buffer освобождается после копирования. Borrowed strings указывают
  на собственный immutable UTF-8 arena, а не на освобождённые UTF-16 entries.
- Raw order, duplicate entries, case, extra `=` в value и hidden `=drive:...`
  entries сохраняются. Entry без `=` также сохраняется raw enumeration.
- Block bound: **1048576 UTF-16 units, включая double NUL**; максимум **65536
  entries**. Larger block/count → `-7`; нет молчаливого truncation/partial result.
- Непарный surrogate в любом entry → `-84` для всего env snapshot. Это явный
  strict-Unicode policy, не byte-exact parity с Linux raw envp и не WTF-16 lossless.
- `windows_env_lookup_exact(key)` сравнивает **точные UTF-8 bytes**, first exact
  match wins; hidden entries/no-equals не трактуются как normal keys. Это **не**
  GetEnvironmentVariableW Unicode case-insensitive lookup. Нет скрытого ASCII
  folding, normalization или locale dependency.
- Empty key, NUL/`=` в key → Err(-22); malformed UTF-8 key → Err(-84).
  Empty value → Some(""); missing key → None. Неверный key проверяется до env init.

## Status / lifetime / resource contract

| Условие | Результат |
|---|---|
| Successful raw `*_count()` | nonnegative count |
| Raw `*_at(index)` in bounds, successful init | readonly process-lifetime str |
| Negative index | empty str, **без initialization/API call** |
| Out-of-range index / cached init error | empty str; сначала проверить count |
| Invalid UTF-16 / conversion ERROR_NO_UNICODE_TRANSLATION | cached **-84** |
| Command source NULL / other conversion error / overreported count | cached **-5** |
| Environment source NULL / snapshot VirtualAlloc NULL | cached **-12** |
| Source/entry count exceeds explicit limit | cached **-7** |
| Failed temporary VirtualFree / FreeEnvironmentStringsW | fail-stop **exit 103** |

`windows_argument_count` / `windows_environment_count` возвращают Result;
`windows_argument(index)` — Result[Option[str], int], отрицательный index →
Err(-22), out-of-range → Ok(None), настоящий empty argument → Ok(Some("")).
Raw str-only API не может сам выразить error/empty distinction: его count-status
протокол обязателен. Ошибка кэшируется, не превращается в успешный count=0 и
не вызывает бесконечные allocation/retry при повторных запросах.

Два disjoint BSS state slots `0xA00..0xA10` (сразу после descriptor table,
до legacy arena): 0=uninitialized, negative=cached error, positive=snapshot.
Publish происходит только после полного parse/conversion/cleanup. При обычной
ошибке все частичные snapshot allocations и OS environment buffer освобождены;
cleanup failure не маскируется recoverable success.

Successful argv arena: **1 MiB**, env arena: **8 MiB**; это bounded immutable
process-lifetime storage, **намеренно не free на возврате query**. После первых
успешных запросов остаются максимум две allocations / 9 MiB, repeated calls
не растят их число. Snapshot payload не является публичным OwnedBuf header,
не передаётся в `free_buf` и не предоставляет writable pointer capability.
Такой lifetime отличен от освобождаемых temporary/file buffers. При fail-stop
оставшиеся mappings передаются process teardown; native OS reclamation ещё
не была проверена. Thread safety/refresh/mutation APIs не заявляются.

## Проверки: CPU/shims и actual Windows — разные уровни

[`tests/windows_context_tests.rs`](../tests/windows_context_tests.rs):
**176 PE images = 22 cases × O0–O3 × normal/diagnostic**. Независимый PE parser
проверяет 16 imports и раздельный import/payload layout. Type/readonly/purity и
non-x86 target gates сохраняются; mandatory verifiers не отключены/не изменены.

[`windows_context_emulate.py`](../tests/support/windows_context_emulate.py),
Unicorn 2.1.4, выполняет реальные x86 instructions с instrumented API shims:

- init через `*_at` до `*_count`, borrow stability, live integer/FP values;
- spaces/TAB/empty/quotes/backslashes, supplementary Unicode, unmatched quotes;
- raw duplicate/case/hidden/malformed env entries, empty env и command line;
- actual malformed UTF-16 inputs; cached failures, NULL/overreported API results,
  allocation refusal, cleanup failures и fail-stop;
- **12001 arguments**, **70005-byte env entry**, oversize command/block,
  65537-entry refusal; no partial snapshot publication;
- high 64-bit pointers, stack alignment, poisoning volatile GPR/XMM/home slots,
  prohibition Linux syscall, live mapping/OS buffer accounting.

Дополнительно: **64 deterministic vectors × 2 codegen variants = 128 executions**
с независимым CPython `subprocess.list2cmdline` quoting encoder и byte-exact
comparison decoded arguments. Это проверка inverse encode/decode на данной
выборке, не доказательство для всех command lines и не native Windows PASS.

**40** из 176 images предназначены для actual Windows gate: success, argument
enumeration, negative-index no-init, invalid UTF-16 argv/env, по 8 variants.
Native Rust harness передаёт Unicode/empty/quote/backslash arguments и controlled
environment; непарные surrogate строятся через Windows OsString::from_wide,
без runtime CRT shim. Остальные **136** raw grammar/limit/fault fixtures — только
instrumented tests. Поле image `native` означает eligibility, не факт запуска.

[`windows_context_native_gate.py`](../selfhost/tools/windows_context_native_gate.py)
требует actual Windows x86-64, три executed Rust tests, ровно 40 уникальных
native markers, точный 176-image manifest и fresh source/image hashes. Linux
проверка реально завершилась **2 / NATIVE_WINDOWS_REQUIRED**. Negative tests
отвергают missing/duplicate/extra markers/images, stale sources, false platform,
неверные schema/case/exit/path и подмену shim fixtures на native execution.
Workflow [windows-memory.yml](../.github/workflows/windows-memory.yml) теперь
содержит три native gates. **Он не запускался; CI success/URL не выдумываются.**

## Результаты текущей ревизии

| Проверка | Результат |
|---|---|
| Full Linux Rust debug, включая doctests | **715 PASS**, 0 failed, 0 ignored |
| Full Linux Rust release, включая doctests | **715 PASS**, 0 failed, 0 ignored |
| R1 baseline / independent receipt verifier | **287 records PASS**, 264 свежих source hashes |
| Golda O0–O3 native Linux test matrix | **148 records / 37 entrypoints / 1348 executions PASS** |
| Context PE CPU/Win64-shim | **176/176 PASS** |
| Independent quoting vectors | **64 vectors / 128 executions PASS** |
| File PE CPU/Win64-shim, повторно на новом compiler | **160/160 PASS** |
| Memory PE CPU/Win64-shim, повторно на новом compiler | **56/56 PASS** |
| Python tooling / native-gate negatives | **48 PASS** |
| Both encoding generators / inventory / whitespace | **PASS** |
| Actual Windows native execution | **NOT_RUN; required** |
| Этап 5 / full R1 | **IN_PROGRESS** |

Свежий summary:
[GOLDA_R1_WINDOWS_CONTEXT_RECEIPT.json](GOLDA_R1_WINDOWS_CONTEXT_RECEIPT.json),
раздел `stage5_increment` с `stage5_complete=false` и
`native_windows.executed=false`. Persisted CPU/shim evidence:
[GOLDA_R1_WINDOWS_CONTEXT_EMULATION.json](GOLDA_R1_WINDOWS_CONTEXT_EMULATION.json).
Это **не native Windows acceptance**. cfg(Windows) execution tests на Linux не
выполнялись, не учитываются как PASS и не скрыты как ignored.

Из существующих compiler modules после file increment изменены только
`lib.rs`, `codegen_x86_64.rs`, `pe64.rs`, `stdlib.rs`; добавлен
`windows_context_x86.rs`. Все остальные compiler hashes, включая mandatory
verifiers и Windows file/memory lowering, совпали с предыдущим file receipt.
Ledger: **159 rows / 52 Golda assets**, 71 compiler Rust files / 69899 lines,
47 Rust test suites / 11990 lines. Это retirement coverage, не процент rewrite.

- Raw receipt SHA-256: `8679529f92bff5ef7849efdc0383386f57d96c43a7feb56c484bab34f5fbeeac`.
- Golda matrix SHA-256: `3350263aec853e78e936688ee76d3260d37241cebbfd7d602215a6dd2dad4204`.
- Debug B0 compiler SHA-256: `1258270f8ef61ada5b3f167ff406c31f25c794c2d8af5504650221541b45036e`.

Raw evidence (ignored):
`tmp_bench/r1_windows_context/{receipt.json,debug-test.json,release-test.json,golda_tests.json}`,
`tmp_bench/windows_context/{images/manifest.json,emulation.json}`,
`tmp_bench/windows_file/{images/manifest.json,emulation.json}`,
`tmp_bench/windows_memory/{images/manifest.json,emulation.json}`.
Финальные логи: `tmp_bench/r1_windows_context_regression.log`,
`tmp_bench/r1_windows_context_golda_tests.log`,
`tmp_bench/windows_context_emulation_final.log`,
`tmp_bench/windows_context_file_emulation.log`,
`tmp_bench/windows_context_memory_emulation.log`,
`tmp_bench/windows_context_python_tests.log`.

Предыдущие file/memory receipts — исторические snapshots их ревизий, не свежий
acceptance изменённого compiler. Native Windows **NOT_RUN**, весь этап 5 открыт.
Commit/push/PR и успешный CI run не выполнялись и не заявляются.

## Воспроизведение

Linux B0 environment с полным Rust toolchain:

```sh
export RUSTFLAGS='-C linker=cc -C linker-features=-lld'
export RUST_MIN_STACK=16777216
python3 selfhost/tools/generate_windows_context.py --check
python3 selfhost/tools/generate_windows_file.py --check
python3 selfhost/tools/rewrite_inventory.py --check
python3 -m unittest discover -s selfhost/tools
cargo test --test windows_context_tests --test windows_file_tests --test windows_memory_tests
# Test-only external dependency, не compiler/runtime dependency:
python3 -m pip install --target .local/windows-test-deps unicorn==2.1.4
PYTHONPATH=.local/windows-test-deps python3 tests/support/windows_context_emulate.py
python3 selfhost/tools/r0_baseline.py --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_windows_context \
  --summary docs/GOLDA_R1_WINDOWS_CONTEXT_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_windows_context/receipt.json
```

На actual Windows x86-64 (без Linux linker flags):

```text
python selfhost/tools/windows_memory_native_gate.py
python selfhost/tools/windows_file_native_gate.py
python selfhost/tools/windows_context_native_gate.py
```

## Дальнейший этап 5

Actual Windows native execution; metadata/identity, random access, directory and
publication primitives; strict project source loading и adaptive snapshots;
CreateProcessW аргументы/environment/handle inheritance, wait/exit и captures;
integrated Windows project driver, large packed-byte inputs/resource checks.
Full R1 / rewrite R2–R11 / итоговый acceptance этапа 6 не завершены.
