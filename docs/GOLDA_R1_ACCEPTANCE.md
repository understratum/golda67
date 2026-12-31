# R1 — acceptance ledger: exit-критерии и контракты C1–C5

Дата: 2026-12-19. **Статус R1: IN_PROGRESS. R1 не объявлен done.**
Открыто: 8 строк (❌) и 20 строк частично (◐) из 28 — ни одна строка не закрыта полностью.

Документ сводит доказательства по R1 и не меняет код. Источники:

- Требования R1: [GOLDA_FULL_REWRITE_PLAN.md, раздел R1](GOLDA_FULL_REWRITE_PLAN.md) — блок «Проверить и реализовать» (14 пунктов), блок «Выход» (9 пунктов) и статус-абзац.
- Контракты C1–C5: запись «ВОЛНА R1 COMPLETION» от 2026-12-29 в `docs/AGENT_COORDINATION.md` ветки журнала `arena/2b627d7a-golda67`.
- Доказательства: R1-документы (`GOLDA_R1_*.md`) и receipts (`GOLDA_R1_*_RECEIPT.json`, `*_EMULATION.json`).

Условные обозначения: ✅ доказано для Linux x86-64 по документу и receipt; ◐ частично (указан остаток); ❌ открыто (нет доказательства или прямо написано «не реализовано»).

Ограничения доказательств:

- Все Windows-доказательства — CPU/Win64-shim эмуляция (Unicorn). **Actual Windows native — NOT_RUN** во всех семи Windows-инкрементах.
- Receipts имеют `"passed": true`, но это исторические снимки с `created_utc` (2026-12-02…12-04). Документы прямо говорят, что они не являются freshness certificate текущего checkout.
- Сборка выполняется временным Rust B0 (`golda build`); «без Rust/C helpers» относится к производимым binaries и runtime, не к компилятору. Тестовая инфраструктура использует Rust и Python (Unicorn).
- Строки ✅/◐/❌ — по содержанию документов. PR-номера для инкрементов в журнале не записаны; доказательством служат документ и receipt.

## 1. Пункты «Проверить и реализовать» (план R1)

| # | Пункт плана | Доказательство | Итог |
|---|---|---|---|
| P-1 | argv | Linux: [HOST_RUNTIME](GOLDA_R1_HOST_RUNTIME.md), [HOST_RECEIPT](GOLDA_R1_HOST_RECEIPT.json). Windows: [WINDOWS_CONTEXT](GOLDA_R1_WINDOWS_CONTEXT.md), [CONTEXT_EMULATION](GOLDA_R1_WINDOWS_CONTEXT_EMULATION.json) (176/176 CPU/shim, 128 quoting executions); native NOT_RUN | ◐ Windows native открыт |
| P-2 | environment с явной политикой | Linux: [ENVIRONMENT](GOLDA_R1_ENVIRONMENT.md) (count/at/lookup, byte-exact, Result). `host_run` запускает child с **пустой** средой; configurable child environment не добавлен ([PROCESS](GOLDA_R1_PROCESS.md)). Windows: lookup в CONTEXT, native NOT_RUN | ◐ child-env policy открыта |
| P-3 | source/binary file read/write | Linux: [SOURCE_IO](GOLDA_R1_SOURCE_IO.md), [BULK_IO](GOLDA_R1_BULK_IO.md), [ARTIFACT](GOLDA_R1_ARTIFACT.md). Windows: [WINDOWS_FILE](GOLDA_R1_WINDOWS_FILE.md), [FILE_EMULATION](GOLDA_R1_WINDOWS_FILE_EMULATION.json) (160/160) | ◐ Windows native открыт |
| P-4 | stdout/stderr | Linux: file-backed capture stdout/stderr с raw wait status ([PROCESS](GOLDA_R1_PROCESS.md), [DRIVER](GOLDA_R1_DRIVER.md)); диагностика loader только в stderr ([PROJECT_LOADER](GOLDA_R1_PROJECT_LOADER.md)). Pipe streaming multiplexing не добавлен (PROCESS) | ◐ streaming открыт |
| P-5 | path handling | Linux: [DIRECTORY](GOLDA_R1_DIRECTORY.md) (byte paths). Windows: [WINDOWS_PATH](GOLDA_R1_WINDOWS_PATH.md), [PATH_EMULATION](GOLDA_R1_WINDOWS_PATH_EMULATION.json) (UTF-16, no-follow, 208 images); связывание path policy с открытием открыто | ◐ |
| P-6 | directories | Linux: [DIRECTORY](GOLDA_R1_DIRECTORY.md). Windows: [WINDOWS_DIRECTORY](GOLDA_R1_WINDOWS_DIRECTORY.md), [DIRECTORY_EMULATION](GOLDA_R1_WINDOWS_DIRECTORY_EMULATION.json) (272 images), native NOT_RUN | ◐ |
| P-7 | error codes | Linux: negative errno во всех API ([DIRECTORY](GOLDA_R1_DIRECTORY.md), [METADATA](GOLDA_R1_METADATA.md), [RANDOM_IO](GOLDA_R1_RANDOM_IO.md)). Windows: Result/Option wrappers ([WINDOWS_FILE](GOLDA_R1_WINDOWS_FILE.md)), native NOT_RUN | ◐ Windows native открыт |
| P-8 | executable permissions / launch / wait | Linux: `host_chmod`, run, wait status, ENOENT/EACCES/ENOEXEC отдельно от child exit 127 ([PROCESS](GOLDA_R1_PROCESS.md), [DRIVER](GOLDA_R1_DRIVER.md)). Windows: [WINDOWS_PROCESS](GOLDA_R1_WINDOWS_PROCESS_RECEIPT.json) + [PROCESS_EMULATION](GOLDA_R1_WINDOWS_PROCESS_EMULATION.json) (160/160), native NOT_RUN; Windows `host_chmod` остаётся E0902 ([WINDOWS_PATH](GOLDA_R1_WINDOWS_PATH.md)) | ◐ |
| P-9 | Linux x86-64 и Windows x86-64 host layers без Rust/C wrapper | Linux: emitted binaries делают syscalls напрямую ([HOST_RUNTIME](GOLDA_R1_HOST_RUNTIME.md), [DRIVER](GOLDA_R1_DRIVER.md)); сборка — временный Rust B0. Windows: PE-образы проверены только эмуляцией, native NOT_RUN | ◐ |
| P-10 | allocator grow/reuse/free, крупные буферы | Linux: [RECOVERABLE](GOLDA_R1_RECOVERABLE.md) (`cli_exhaustion.json`), [ALLOCATOR](GOLDA_R1_ALLOCATOR.md) (OS-backed, resize), [PROJECT_HEAP](GOLDA_R1_PROJECT_HEAP.md). Windows: [WINDOWS_MEMORY](GOLDA_R1_WINDOWS_MEMORY.md) (VirtualAlloc, 56/56 shim). Крупные входы — C2 открыт; thread-safe allocator не реализован ([ALLOCATOR](GOLDA_R1_ALLOCATOR.md)) | ◐ (C2) |
| P-11 | stdout/stderr, UTF-8/byte, monotonic timing | UTF-8 строгий: [SOURCE_IO](GOLDA_R1_SOURCE_IO.md), [WINDOWS_FILE](GOLDA_R1_WINDOWS_FILE.md). Monotonic: [CLOCK](GOLDA_R1_CLOCK.md), [CLOCK_RECEIPT](GOLDA_R1_CLOCK_RECEIPT.json) (Linux). Clock для Windows не разблокирован ([WINDOWS_PATH](GOLDA_R1_WINDOWS_PATH.md)) | ◐ Windows clock открыт |
| P-12 | multi-file loading, symbol identity, deterministic order, forward/mutual refs | Linux: [PROJECT_LOADER](GOLDA_R1_PROJECT_LOADER.md) (dependency graph, identity `st_dev`+`st_ino` по fd, детерминированный порядок), [DECLARATIONS](GOLDA_R1_DECLARATIONS.md) (sealed explicit declarations, cross-file mutual calls). Ограничения: нет независимого порядка всех declarations и module system; identity — не символьная ([PROJECT_LOADER](GOLDA_R1_PROJECT_LOADER.md)). Windows integrated loader не реализован | ◐ |
| P-13 | thread/task primitives, deterministic join («при необходимости») | Не реализовано. Журнал не содержит решения о необходимости | ❌ открыто |
| P-14 | checked low-level primitives: endian I/O, shifts, wide arithmetic, CPU query | Есть явный little-endian decode ([METADATA](GOLDA_R1_METADATA.md), [CLOCK](GOLDA_R1_CLOCK.md)). Golda-API для shifts, wide arithmetic и CPU query в R1-документах не найдено; CPUID выполняется только при старте ([HOST_RUNTIME](GOLDA_R1_HOST_RUNTIME.md)). См. C5 | ❌ открыто |

## 2. Блок «Выход» (план R1)

| # | Критерий выхода | Доказательство | Итог |
|---|---|---|---|
| E-1 | Golda-программа сама читает проект из нескольких файлов | Linux: [PROJECT_LOADER](GOLDA_R1_PROJECT_LOADER.md), [PROJECT_HEAP](GOLDA_R1_PROJECT_HEAP.md), [DRIVER](GOLDA_R1_DRIVER.md). Windows integrated loader не реализован (C1, C4) | ◐ |
| E-2 | выделяет, освобождает и растит память | Linux: [RECOVERABLE](GOLDA_R1_RECOVERABLE.md), [ALLOCATOR](GOLDA_R1_ALLOCATOR.md). Windows: [WINDOWS_MEMORY](GOLDA_R1_WINDOWS_MEMORY.md), shim-only | ◐ |
| E-3 | пишет executable | Linux: публикация готовых bytes с no-clobber ([ARTIFACT](GOLDA_R1_ARTIFACT.md), [PUBLICATION](GOLDA_R1_PUBLICATION.md), [DRIVER](GOLDA_R1_DRIVER.md)). **Source → executable не реализован** (`run-ready` принимает готовый executable; R4–R7) | ◐ |
| E-4 | запускает child | Linux: [PROCESS](GOLDA_R1_PROCESS.md), [DRIVER](GOLDA_R1_DRIVER.md). Windows: shim-only | ◐ |
| E-5 | собирает status / stdout / stderr | Linux: raw wait status и file-backed capture ([DRIVER](GOLDA_R1_DRIVER.md)). Windows: shim-only | ◐ |
| E-6 | работает на файлах с пробелами и UTF-8 | Linux: пробелы в argv ([PROCESS](GOLDA_R1_PROCESS.md)), UTF-8 ([SOURCE_IO](GOLDA_R1_SOURCE_IO.md)). Windows: UTF-16 пути в эмуляции ([WINDOWS_FILE](GOLDA_R1_WINDOWS_FILE.md)) | ◐ Windows native открыт |
| E-7 | большие inputs | Не доказано. Открыто в [WINDOWS_DIRECTORY](GOLDA_R1_WINDOWS_DIRECTORY.md) и [WINDOWS_PATH](GOLDA_R1_WINDOWS_PATH.md): large packed storage, stack probing, large-input acceptance. Linux — только bounded лимиты | ❌ открыто (C2) |
| E-8 | ошибки I/O и exhaustion | Linux: [RECOVERABLE](GOLDA_R1_RECOVERABLE.md) (`cli_exhaustion.json`), exhausted node/path/scratch в [PROJECT_LOADER](GOLDA_R1_PROJECT_LOADER.md). Large-exhaustion на Windows открыт | ◐ (C2, Windows) |
| E-9 | не вызывает Rust / Python / C helpers | Производимые Linux binaries — да ([HOST_RUNTIME](GOLDA_R1_HOST_RUNTIME.md)). Сборка — временный Rust B0; Windows-эмуляция — Python/Unicorn | ◐ (C4) |

## 3. Контракты C1–C5 (запись журнала 2026-12-29)

| Контракт | Содержание | Доказательство | Итог |
|---|---|---|---|
| C1 | path/identity binding fail-closed | Linux: identity по открытому fd ([PROJECT_LOADER](GOLDA_R1_PROJECT_LOADER.md)). Гонки TOCTOU не сняты (там же). Windows: связывание открыто ([WINDOWS_PATH](GOLDA_R1_WINDOWS_PATH.md)) | ❌ открыто |
| C2 | large-input / stack-probing bounded | Не доказано (E-7, P-10) | ❌ открыто |
| C3 | Windows native parity (не только shim) | Все семь Windows-инкрементов: native NOT_RUN; есть только эмуляция | ❌ открыто |
| C4 | интегрированный Golda driver end-to-end без Rust/Python/C helpers | Linux driver ([DRIVER](GOLDA_R1_DRIVER.md)): `run-ready` без source→executable компиляции; сборка через Rust B0; нет внешнего compiler adapter, timeout/capture quotas, multi-file transaction (там же). Windows driver не реализован | ❌ открыто |
| C5 | checked primitives (endian / shifts / wide / CPU): verifier + oracle + runtime | Частично: LE decode и Rust i128 oracle для clock ([CLOCK](GOLDA_R1_CLOCK.md)). Shifts, wide arithmetic и CPU query как Golda-примитивы не найдены | ❌ открыто |

## 4. Инкременты и receipts (индекс доказательств)

Linux (этапы 1–4 и increments 1–14):

| Инкремент | Документ | Receipt |
|---|---|---|
| 1 argv/byte I/O | [HOST_RUNTIME](GOLDA_R1_HOST_RUNTIME.md) | GOLDA_R1_HOST_RECEIPT.json |
| 2 bulk I/O | [BULK_IO](GOLDA_R1_BULK_IO.md) | GOLDA_R1_BULK_RECEIPT.json |
| 3 OwnedBuf/resize | [ALLOCATOR](GOLDA_R1_ALLOCATOR.md) | GOLDA_R1_ALLOCATOR_RECEIPT.json |
| 4 process/capture | [PROCESS](GOLDA_R1_PROCESS.md) | GOLDA_R1_PROCESS_RECEIPT.json |
| 5 directories/paths | [DIRECTORY](GOLDA_R1_DIRECTORY.md) | GOLDA_R1_DIRECTORY_RECEIPT.json |
| 6 environment | [ENVIRONMENT](GOLDA_R1_ENVIRONMENT.md) | GOLDA_R1_ENVIRONMENT_RECEIPT.json |
| 7 metadata | [METADATA](GOLDA_R1_METADATA.md) | GOLDA_R1_METADATA_RECEIPT.json |
| 8 random I/O | [RANDOM_IO](GOLDA_R1_RANDOM_IO.md) | GOLDA_R1_RANDOM_IO_RECEIPT.json |
| 9 declarations | [DECLARATIONS](GOLDA_R1_DECLARATIONS.md) | GOLDA_R1_DECLARATIONS_RECEIPT.json |
| 10 source I/O | [SOURCE_IO](GOLDA_R1_SOURCE_IO.md) | GOLDA_R1_SOURCE_IO_RECEIPT.json |
| 11 project loader | [PROJECT_LOADER](GOLDA_R1_PROJECT_LOADER.md) | GOLDA_R1_PROJECT_LOADER_RECEIPT.json |
| 12 project heap | [PROJECT_HEAP](GOLDA_R1_PROJECT_HEAP.md) | GOLDA_R1_PROJECT_HEAP_RECEIPT.json |
| 13 clock | [CLOCK](GOLDA_R1_CLOCK.md) | GOLDA_R1_CLOCK_RECEIPT.json |
| 14 publication | [PUBLICATION](GOLDA_R1_PUBLICATION.md) | GOLDA_R1_PUBLICATION_RECEIPT.json |
| Этап 1 recoverable | [RECOVERABLE](GOLDA_R1_RECOVERABLE.md) | GOLDA_R1_RECOVERABLE_RECEIPT.json |
| Этап 2 project input | [PROJECT_INPUT](GOLDA_R1_PROJECT_INPUT.md) | GOLDA_R1_PROJECT_INPUT_RECEIPT.json (checkpoint: IN_PROGRESS) |
| Этап 3 artifact | [ARTIFACT](GOLDA_R1_ARTIFACT.md) | GOLDA_R1_ARTIFACT_RECEIPT.json |
| Этап 4 driver | [DRIVER](GOLDA_R1_DRIVER.md) | GOLDA_R1_DRIVER_RECEIPT.json |

Windows (этап 5, increments 1–7; native NOT_RUN во всех):

| Инкремент | Документ | Receipt / эмуляция |
|---|---|---|
| 1 memory | [WINDOWS_MEMORY](GOLDA_R1_WINDOWS_MEMORY.md) | GOLDA_R1_WINDOWS_MEMORY_RECEIPT.json, GOLDA_R1_WINDOWS_MEMORY_EMULATION.json |
| 2 file I/O | [WINDOWS_FILE](GOLDA_R1_WINDOWS_FILE.md) | GOLDA_R1_WINDOWS_FILE_RECEIPT.json, GOLDA_R1_WINDOWS_FILE_EMULATION.json |
| 3 argv/env | [WINDOWS_CONTEXT](GOLDA_R1_WINDOWS_CONTEXT.md) | GOLDA_R1_WINDOWS_CONTEXT_RECEIPT.json, GOLDA_R1_WINDOWS_CONTEXT_EMULATION.json |
| 4 metadata | [WINDOWS_METADATA](GOLDA_R1_WINDOWS_METADATA.md) | GOLDA_R1_WINDOWS_METADATA_RECEIPT.json, GOLDA_R1_WINDOWS_METADATA_EMULATION.json |
| 5 paths/publication | [WINDOWS_PATH](GOLDA_R1_WINDOWS_PATH.md) | GOLDA_R1_WINDOWS_PATH_RECEIPT.json, GOLDA_R1_WINDOWS_PATH_EMULATION.json |
| 6 directories | [WINDOWS_DIRECTORY](GOLDA_R1_WINDOWS_DIRECTORY.md) | GOLDA_R1_WINDOWS_DIRECTORY_RECEIPT.json, GOLDA_R1_WINDOWS_DIRECTORY_EMULATION.json |
| 7 process | [WINDOWS_PROCESS](GOLDA_R1_PROCESS.md) (раздел «Windows») | GOLDA_R1_WINDOWS_PROCESS_RECEIPT.json, GOLDA_R1_WINDOWS_PROCESS_EMULATION.json |

## 5. Итог

- R1 **IN_PROGRESS**. Done не объявлен.
- Строк ✅ (полностью закрытых): 0 из 28.
- Строк ❌ (открыто): P-13, P-14, E-7, C1, C2, C3, C4, C5 — 8.
- Строк ◐ (частично): P-1…P-12, E-1…E-6, E-8, E-9 — 20.
- Для закрытия R1 нужны минимум: actual Windows native для всех Windows-инкрементов (C3); integrated Windows driver и path/identity binding (C1, C4); large-input и stack-probing acceptance (C2); checked primitives с verifier, oracle и runtime (C5); child environment policy и pipe streaming (P-2, P-4); решение и реализация thread/task или отметка «не нужно» в журнале (P-13).
- E-3 (пишет executable): R1-документы фиксируют, что source→executable компилятор не реализован и переносится в R4–R7. Засчитывается ли E-3 в R1 в текущем виде («пишет executable» = запись готового executable), решает координатор; до решения строка остаётся ◐.
