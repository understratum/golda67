# R1 — acceptance ledger: exit-критерии и контракты C1–C5

Состояние: `main` **1ee46a4** (после мержей #265–#276) + PR-ветка `arena/6609a177-golda67` (ledger).
**Статус R1: IN_PROGRESS. R1 не объявлен done.**

Итог: из 28 строк ✅ 9, ◐ 17, ❌ 1, ⊘ 1 (P-13 — вне R1 exit по решению coordinator). Строка с ❌ — E-7 (большие inputs). Ни один контракт C1–C5 не закрыт полностью.

Источники:

- Требования R1: [GOLDA_FULL_REWRITE_PLAN.md, раздел R1](GOLDA_FULL_REWRITE_PLAN.md) — блок «Проверить и реализовать» (14 пунктов), блок «Выход» (9 пунктов).
- Контракты C1–C5 и решения coordinator: `docs/AGENT_COORDINATION.md` ветки журнала `arena/2b627d7a-golda67` (записи 2026-12-29 и 2027-01-01; решения D1–D3 в `2e82a7b`, #273 в `8924421`, #276 в `3725765`, #275 в `e04b0bb`).
- Доказательства в merged-дереве: файлы `src/`, `runtime/`, `selfhost/`, `tests/`, workflows `.github/workflows/`, увеличенные R1-документы и receipts.

Условные обозначения:

- ✅ — доказано в merged-дереве (код/тест/gate) для заявленной области.
- ◐ — частично; остаток назван в строке.
- ❌ — открыто; доказательства нет.
- ⊘ — не реализовано, но вне R1 exit по решению coordinator.

Ограничения доказательств:

- Windows native gates (`windows-memory.yml`, `windows-process.yml`) триггерятся только на `pull_request`. Зелёные прогоны — на PR-head'ах: `3ad5461` (#275, run 53168740338 и 53168740280, success), `49ebde5` (#276, run 53173271108 и 53173271075, success), `592339b` (#273). На `main` эти workflows отдельно не запускались.
- Receipts R1 — исторические снимки (`created_utc` 2026-12-02…12-04, `"passed": true`). Два signed receipts содержат stale `images:208` (журнал, #275); гейтом они не являются.
- Сборка `golda build` выполняется временным Rust B0. «Без Rust/Python/C helpers» относится к производимым binaries и runtime. Тестовые скрипты (`r1_fresh_env_check.py`, Unicorn shims) — вне runtime-пути.

## 1. Merged-PR, учтённые в этом проходе

| PR | Merge | Что закрывает | Строки |
|---|---|---|---|
| #265 | dca03d1 | C5 срез 1: битовые примитивы (замер ширины) | P-14 |
| #266 | 0b3d84e | C1 driver-level binding: authority grammar, re-open под root fd с (dev,ino,size), two-name transaction bundle+map; resolve = 14 (openat2, `project_bind_resolve()`); fresh-env PASS | C1, P-12, E-1 |
| #267 | 8a86506 | A3 `source_graph` (pure module graph, frontend.rs): дедуп по device+inode, точная reachable closure, fail-closed | P-12 |
| #268 | 35cbdd6 | A7: cross-host parity corpus и Windows native gates (process/memory/file/context/metadata/path/directory) | C3, P-1, P-3, P-5, P-6, P-7, P-8, E-4, E-6 |
| #269 | f862090 | A6: mmap-frame 37000 через rbp, реальный rsp сохранён, argv-index в r11d, munmap cleanup | C2, P-9 |
| #270 | 661012f | C5 срез 1b: shift/rotl/rotr замер, bit_reverse pins, negative d | P-14 |
| #271 | 441fd2c | C5 срез 1c: shift semantics pinned to promotion | P-14 |
| #272 | 1097614 | C5 срез 2: MulHi64/UMulHi64, endian pack, CPU query (`cpu_has`) | C5, P-14 |
| #273 | f16960a | A2 срез 3: все превышения `VerificationLimits` (28 сайтов, structural + target-capability) → E0905 через `resource_diagnostic`; канон глубины 256 | C2, E-8 |
| #274 | f99603a | C5/A4: runtime mul_hi64/umul_hi64 в reference_eval, oracle_vm, memory_oracle | C5, P-14 |
| #275 | 1ee46a4 | A7 defect-fix: четыре зарегистрированных parity-дефекта исправлены; `expected_defects` пуст; `R1_PARITY_ALL_MASKS` | C3 |
| #276 | 270fd0e | A4 D2/D3: reference_eval depth guards и oracle_vm frames выровнены по канону 256; D3 Fuel-аномалия закрыта | C2 |

Журнал: A2 срез 3 закрыт целиком (срезы 1, 1b, 1c, 2, 3), A4 D2/D3 закрыт, A7 defect-fix закрыт, A5 (C1) смержен, A3 source_graph смержен, A6 mmap-frame смержен.

## 2. Пункты «Проверить и реализовать» (план R1)

| # | Пункт плана | Доказательство в merged-дереве | Итог |
|---|---|---|---|
| P-1 | argv | Linux: HOST_RUNTIME, HOST_RECEIPT. Windows: native gate контекста (`windows-memory.yml`, шаг argv/environment) на 3ad5461, зелёный; CONTEXT_EMULATION 176/176 | ✅ |
| P-2 | environment с явной политикой | Чтение env: ENVIRONMENT (count/at/lookup, byte-exact). Child environment **не** настраивается: `execve` с пустым env (`src/host_runtime_x86.rs`, ~L4526). Configurable child env не добавлен | ◐ child env policy |
| P-3 | source/binary file read/write | Linux: SOURCE_IO, BULK_IO, ARTIFACT. Windows: file native gate (`windows-memory.yml`), UTF-8/UTF-16 с `данные 😀 space.bin` | ✅ |
| P-4 | stdout/stderr | Linux: file-backed capture stdout/stderr, raw wait status (PROCESS, DRIVER). Pipe streaming multiplexing не добавлен (PROCESS). Windows capture stdout/stderr в native gates не проверяется (gate проверяет exit codes) | ◐ streaming и Windows capture |
| P-5 | path handling | Linux: DIRECTORY (byte paths). Windows: path native gate (no-follow, UTF-16, namespace), WINDOWS_PATH. Binding к открытию — C1 | ✅ |
| P-6 | directories | Linux: DIRECTORY. Windows: directory native gate (`windows-memory.yml`, handle-based iteration) | ✅ |
| P-7 | error codes | Linux: negative errno во всех API. Windows: проверки кодов в `windows_path_tests.rs` (8 упоминаний), `windows_process_tests.rs`, native gates | ✅ |
| P-8 | executable permissions / launch / wait | Linux: `host_chmod`, run, wait status, ENOENT/EACCES/ENOEXEC отдельно от child exit 127. Windows: launch/wait — process native gate (`windows-process.yml`); **`host_chmod` на Windows — E0902** (сознательно, журнал #275) | ◐ Windows chmod |
| P-9 | Linux x86-64 и Windows x86-64 host layers без Rust/C wrapper | Linux: emitted binaries — прямые syscalls. Windows: PE images на native gates. Остаток: E0902 на Windows chmod; stack probe для фреймов >2 MiB не сделан (журнал #275) | ◐ |
| P-10 | allocator grow/reuse/free, крупные буферы | Linux: RECOVERABLE (`cli_exhaustion.json`), ALLOCATOR, PROJECT_HEAP. Windows: memory native gate (VirtualAlloc, transactional resize). Крупные буферы и stack probing — C2 | ◐ (C2) |
| P-11 | stdout/stderr, UTF-8/byte, monotonic timing | UTF-8 строгий: SOURCE_IO, Windows file gate. Monotonic: CLOCK (Linux, `GOLDA_R1_CLOCK_RECEIPT.json`). **Windows clock не реализован** (в `runtime/host/windows*.gld` нет clock) | ◐ Windows clock |
| P-12 | multi-file loading, symbol identity, deterministic order, forward/mutual refs | Linux: PROJECT_LOADER (граф, identity `st_dev`+`st_ino` по fd, детерминированный порядок), DECLARATIONS (sealed explicit declarations, cross-file mutual calls). A3 `source_graph` (#267) — pure graph, fail-closed. Integrated Windows loader не реализован. Symbol identity — не символьная (PROJECT_LOADER) | ◐ Windows loader |
| P-13 | thread/task primitives, deterministic join («при необходимости») | Не реализовано. Решение coordinator: **не требуется для R1 exit** | ⊘ вне R1 exit |
| P-14 | checked low-level primitives: endian I/O, shifts, wide arithmetic, CPU query | См. C5 | ◐ (C5) |

## 3. Блок «Выход» (план R1)

| # | Критерий выхода | Доказательство | Итог |
|---|---|---|---|
| E-1 | Golda-программа сама читает проект из нескольких файлов | Linux: PROJECT_LOADER, PROJECT_HEAP, DRIVER, C1 binding (#266), source_graph (#267). Windows integrated loader — нет | ◐ Windows |
| E-2 | выделяет, освобождает и растит память | Linux: RECOVERABLE, ALLOCATOR. Windows: memory native gate (owned try_resize, grow/free) на PR-head 3ad5461 | ✅ |
| E-3 | пишет executable и запускает готовый executable (решение coordinator: **E-3 в R1 = run-ready готового executable**) | Linux: `run-ready` принимает готовый executable, публикует через no-clobber, запускает, собирает raw wait status (DRIVER, PUBLICATION, ARTIFACT). Source→executable компилятор в R1 не требуется | ✅ (Linux; Windows driver — C4) |
| E-4 | запускает child | Linux: PROCESS, DRIVER. Windows: process native gate (`windows-process.yml`) на 3ad5461 — зелёный; exit codes, включая child_exit=42 (эмуляция) | ✅ |
| E-5 | собирает status / stdout / stderr | Linux: file-backed stdout/stderr capture и raw wait status (DRIVER). Windows: exit code собирается; stdout/stderr capture в native gate не проверяется | ◐ Windows capture |
| E-6 | работает на файлах с пробелами и UTF-8 | Linux: пробелы в argv (PROCESS), UTF-8 (SOURCE_IO). Windows: file native gate с `данные 😀 space.bin` и `arg with spaces` (process) | ✅ |
| E-7 | большие inputs | Acceptance для больших inputs не выполнен. Журнал: large-input acceptance открыт. Бюджеты (#273) и depth canon (#276) — это лимиты, не приёмка больших входов | ❌ открыто |
| E-8 | ошибки I/O и exhaustion | Linux: RECOVERABLE (`cli_exhaustion.json`), exhausted node/path/scratch (PROJECT_LOADER). Бюджетные превышения → E0905 (#273). Large-exhaustion на Windows не сделан | ◐ (C2, Windows) |
| E-9 | не вызывает Rust / Python / C helpers | Производимые Linux binaries и runtime — без helpers. Сборка — временный Rust B0; тестовые скрипты — Python/Unicorn вне runtime-пути | ◐ (C4) |

## 4. Контракты C1–C5 (журнал coordinator)

| Контракт | Содержание | Доказательство | Итог |
|---|---|---|---|
| C1 | path/identity binding fail-closed | Linux driver-level (#266): `selfhost/driver/project_binding.gld`, grammar authority, re-open под root fd, сверка (dev,ino,size), resolve = 14 по hex-константам openat2 (`project_bind_resolve()` + контрактный тест на биты), two-name transaction, fresh-env PASS (21 trap). Ограничения: cross-mount — цитата заголовка, не замер; TOCTOU/concurrent mutation не снимается (PROJECT_LOADER). Windows binding — нет | ◐ (Linux ✅, Windows ❌) |
| C2 | large-input / stack-probing bounded | Бюджеты (#273): все превышения VerificationLimits → E0905, тесты `c2_depth_boundary_tests.rs` (16). Канон глубины 256 (#276). A6 mmap-frame 37000 (#269). Открыто: stack probe для фреймов >2 MiB (журнал #275); приёмка больших inputs (E-7); large packed OS-backed storage на Windows | ◐ |
| C3 | Windows native parity (не только shim) | Native gates в CI на PR-head'ах для memory, file, context, metadata, path, directory, process (`windows-memory.yml`, `windows-process.yml`); parity corpus Linux↔Windows (`parity-linux`, `process-native`), `expected_defects: {}` (#275, PR checks 21/21 на 3ad5461). Открыто: integrated Windows driver (C4); `host_chmod` E0902 на Windows; 8.3/trailing-dot aliases; stack probe >2 MiB; Windows clock; stale `images:208` в двух signed receipts (гейтом не является) | ◐ |
| C4 | интегрированный Golda driver end-to-end без Rust/Python/C helpers | Linux driver (DRIVER, #266): явный entry → snapshot → bundle/map → publish готового executable → run → capture. Открыто: Windows driver; сборка через Rust B0; нет external compiler adapter, timeout/capture quotas, multi-file transaction (DRIVER «Что остаётся») | ◐ |
| C5 | checked primitives (endian / shifts / wide / CPU): verifier + oracle + runtime | Mulhi: runtime native = spec i128/u128 на 121 точке × signed/unsigned × O0–O3; const-fold = reference_eval = spec; reference_eval и oracle_vm/memory_oracle (#274). Shifts: pinned to promotion (#270, #271). Endian pack: native = reference (#272), `pack_*_le` маскирует &255. CPU: `cpu_has` runtime-пин (#272), список имён по has_feature. Открыто: `bit_reverse` на runtime-операндах — native E0902, reference Unsupported (пин `bit_reverse_runtime_has_no_executable_path`); baseline-имена cpu.rs вне среза | ◐ |

## 5. Строки с итоговым статусом

| Строка | Итог |
|---|---|
| P-1, P-3, P-5, P-6, P-7 | ✅ |
| P-2, P-4, P-8, P-9, P-10, P-11, P-12, P-14 | ◐ |
| P-13 | ⊘ (вне R1 exit) |
| E-2, E-3, E-4, E-6 | ✅ |
| E-1, E-5, E-8, E-9 | ◐ |
| E-7 | ❌ |
| C1–C5 | ◐ (ни один не ✅) |

## 6. Что остаётся до R1 done

- Windows integrated driver и Windows path/identity binding (C1, C4, E-1).
- Stack probe для фреймов >2 MiB; приёмка больших inputs (C2, E-7).
- Windows: `host_chmod` (E0902), clock, stdout/stderr capture (P-8, P-11, E-5).
- Child environment policy и pipe streaming (P-2, P-4).
- `bit_reverse` на runtime-операндах (C5).
- Свежие signed receipts без stale `images:208` (C3, гейтом не является).

Источники данных: журнал `arena/2b627d7a-golda67` (read-only); PR-статусы через `gh pr view` и `gh run list`; код и тесты — merged-дерево после `git merge origin/main` (1ee46a4).
