# Полный rewrite компилятора на Golda

Дата: 2026-11-28. Статус: **R0 baseline завершён; R1 IN_PROGRESS; R2–R11 PLANNED**.

Результаты и воспроизведение: [GOLDA_R0_BASELINE.md](GOLDA_R0_BASELINE.md).

Это основной план последующего переноса. Решение пользователя: конечная система
полностью на Golda, **без Rust как постоянной реализации, oracle, build tool или
обязательной зависимости**. Прежнее требование навсегда сохранять Rust oracle
заменено этим решением. Независимость проверок сохраняется другими средствами.

Старый `SELF_HOSTING.md` описывал более ограниченную миграцию. При расхождении
приоритет имеет этот документ. По поручению пользователя начато выполнение:
R0 зафиксировал исходное поведение и executable capabilities. Это не позволяет
считать compiler rewrite, P4 или language extensions уже реализованными.
Работа ведётся без commit/push.

## 1. Что означает «всё на Golda»

В конечном дереве на Golda реализованы:

1. CLI, чтение исходников, загрузка модулей, diagnostics и build driver.
2. Lexer/parser, типизация, generics, traits, ownership, dependent kernel.
3. CTFE, пользовательские `@fn`, reflection, derive и standard-library generators.
4. IR, все обязательные проверки, revisions/handles и ABI/layout contracts.
5. Все существующие optimizer families и backend-модули.
6. ELF/PE serialization, relocations, runtime helpers, включая software FMA.
7. Независимые interpreters/oracles, generators, fuzzers и migration comparison.
8. Unit/integration/compile-fail/native tests, benchmarks и release/bootstrap tools.

Нет «Golda-обёртки над Rust», Rust service, Rust DLL, hidden Cargo build,
скомпилированных Rust helpers, обязательного Python generator или C helper,
нужного для восстановления compiler/runtime из исходников. Исторические
сравнительные результаты можно оставить в документации, но это не исключение
для выполняемой логики.

Текстовые specs, README, JSON manifests, test fixtures и LICENSE не обязаны
становиться программами Golda. Machine instructions, созданные Golda backend,
не являются отдельной реализацией на ассемблере: OS entry/syscall/CPUID/encoding
primitives описываются и генерируются Golda-кодом. Зависимость исполняемого файла
от ОС и процессора, разумеется, остаётся.

**Независимые оси готовности:**

- rewrite complete: вся реализация и инфраструктура перенесены, bootstrap
  воспроизводим, Rust больше не нужен;
- language/safety complete: отдельно выполнены gates заявленных возможностей.

Перенос незавершённой проверки не завершает её автоматически. Требование по
пунктам 1–2 P4 сохраняется отдельной работой внутри этапа R6; статус нельзя
скрыть успешной самосборкой.

## 2. Проверенный масштаб исходного дерева

Инвентаризация на момент плана:

- `src/*.rs`: **67 файлов, 68 233 строки**;
- `tests/*.rs`: **25 файлов, 8 917 строк**;
- ещё 4 Rust benchmark programs в `examples/`;
- C/Python software-FMA toolchain в `runtime/`;
- Python/shell/PowerShell/C/assembly benchmark infrastructure;
- 17 существующих numbered Golda examples сохраняются как compatibility corpus.

Это физические строки файлов, не оценка трудозатрат или числа дефектов.
Последний подтверждённый в сессии test receipt — 563 debug и 563 release tests;
при старте R0 counts и окружение измеряются заново, а не принимаются по памяти.

Полное соответствие **каждого** исходного файла, его phase, target и критерия
проверки: [GOLDA_REWRITE_INVENTORY.md](GOLDA_REWRITE_INVENTORY.md).
Машиночитаемая версия с source hashes:
[GOLDA_REWRITE_MANIFEST.json](GOLDA_REWRITE_MANIFEST.json).

Правило покрытия: у каждого исходного файла есть реализация на Golda либо явная
декомпозиция на несколько Golda-модулей. Удаление/исключение функциональности не
считается переносом. Если код заменяется generated Golda, manifest указывает
**generator и semantic schema**, а не только результат генерации.

## 3. Использовать Golda по максимуму, но не слепо

### 3.1. Типы и представления

| Данные | Выбор |
|---|---|
| Predicate, permission flag | `bool`, не произвольный `int` |
| x86 ModR/M `mod`, SIB `scale` | `u2` |
| ModR/M `reg/rm`, SIB `index/base` | `u3` для трёхбитного поля; extension bit отдельно |
| Logical GPR number при 16 регистрах | `u4`, не `u3` |
| Vector register number при 32 регистрах | `u5`, если выбранная ISA действительно предоставляет 32 |
| 64-bit shift count | `u6` только там, где домен именно 0..63; width=64 и sentinel хранятся отдельно |
| Byte stream / machine code / serialized bits | `u8` buffers |
| Token/opcode/tag kind | enum/ADT либо width, вычисленный из полного числа вариантов |
| Bounded static table index | `int[lo..hi]` или подходящий bit-int с проверенной границей |
| NodeId, FuncId, BlockId, TypeId, SymbolId | отдельные nominal wrappers/handles, не взаимозаменяемые integers |
| Object generation, sizes, offsets, capacities | checked arithmetic; width по доказанному пределу, не по сегодняшнему маленькому corpus |
| Интервальная арифметика шире 64 бит | отдельные wide signed/unsigned операции на limbs с overflow contracts |

Пользовательский `@fn` наподобие существующего `@TokenKind(bits)` создаёт нужные
целочисленные типы; типизированные `@fn`, `@IntFitting` и `@UnsignedInt` применяются
для вычисления границ. Для вычисляемого enum width учитываются нулевой/один
вариант и sentinel; изменение каталога должно либо корректно расширять тип,
либо давать compile-time error, но не обрезать tag.

**Важная фактическая граница:** сейчас `u3` не означает три бита в каждом месте.
`Type::byte_size` округляет bit-int array storage до 1/2/4/8 bytes; scalar/struct
lanes и ABI могут занимать полное машинное слово. Поэтому:

- узкие типы сразу используются как semantic contracts;
- реальная экономия измеряется по layout, ABI, RSS, binary size;
- для плотных наборов применяются bitsets/explicit bit packing и SoA;
- новый packed struct ABI вводится только как отдельное специфицированное
  изменение с verifier и oracle checks, не как случайный эффект rewrite;
- sentinel `-1` не записывается в unsigned ID: используются Option/ADT или
  явно зарезервированное, проверенное значение.

### 3.2. Traits, ADT, generics, ownership

- Статические traits для `ByteSink`, `ByteSource`, `TargetEncoding`,
  `DiagnosticSink`, `IRReader`, `Hash`/`Eq`/`Ord` и алгоритмов worklist/bitsets.
  Эти названия — проектируемые интерфейсы, не уже существующие built-ins.
- `impl` содержит локальные invariants и constructors. Generic code
  мономорфизируется там, где это полезно; code-size и compile-time regressions
  проверяются. Не создаём ненужную specialization на каждый node ID.
- ADT/`Option`/`Result` представляют ошибки, отсутствующие факты, termination
  outcomes и variants; `?`, `defer`, `errdefer` — нормальный основной синтаксис.
- `&T` — immutable shared; пока borrow live, owner mutation/free запрещены.
  `&mut [T]` и новые container APIs не должны обходить это через erased carriers.
- Owned aggregates используются после реализации их настоящей field-sensitive
  семантики. До этого bootstrap-модули могут временно использовать explicit
  owner contexts + copyable IDs, но это не основание оставить nested ownership
  навсегда неподдержанным или назвать P4 завершённым.
- Recursive IR удобнее хранить в typed arenas с индексами и generations, а не
  механически воспроизводить Rust `Box`-деревья. Semantics сохраняется, архитектура
  представления может улучшаться.

### 3.3. Comptime как основной инструмент

Применяем существующие `@fn`, typed `@fn`, `comptime fn`, reflection, derives,
`@perfect_hash`, `@regex_match`, `@bake_table`, `@comptime_assert` и собственные
компиляторы небольших DSL:

1. Keywords, token properties, FIRST/FOLLOW и LL(1) tables.
2. Operator precedence и exhaustive node/statement traversal generation.
3. Intrinsic catalog: signatures, arity, effects, docs и coverage matrices.
4. Target opcodes, relocation kinds, ABI lanes, encoding patterns.
5. Binary schemas, fixed headers, enum/tag serializers и checked decoders.
6. Repetitive optimizer rules с явными preconditions и generated negative cases.
7. Catalog-based test generation и deterministic fuzz seed families.

Ограничения учитываются в плане, а не замалчиваются:

- текущий `@perfect_hash` ограничен 64 keys/512 buckets: большой каталог требует
  проверенной композиции таблиц или расширения implementation;
- текущий `@derive(Binary)` не даёт универсального decoder, имеет ограничения
  типов/размеров; decoder и versioned formats проектируются отдельно;
- textual `@fn` может повторно вычислить аргумент. Side-effecting аргументы
  фиксируются один раз либо используются typed functions;
- embed во время CTFE — не runtime file I/O и не гарантия compact rodata;
- budgets CTFE не превращаются в proof. Generated code имеет source mapping,
  deterministic inputs, size/work limits и доступный для audit expansion dump;
- `@is_pure_fn`/reflection/annotations не заменяют body-derived verifier;
- независимый oracle **не генерируется из той же transfer rule/encoding таблицы**,
  иначе теряется независимость.

### 3.4. Dependent types и параллелизм

Dependent kernel переносится полностью, включая normalization, substitution,
conversion и отрицательные tests. Его runtime refinement bridge развивается
отдельно: нельзя считать, что существующий erased core уже проверяет все
runtime container lengths/ABI relations.

Параллелятся только действительно независимые функции/единицы работы, после
реализации нужной host thread/task инфраструктуры. `par_reduce` используется для
подходящих associative reductions, а не как волшебная замена произвольным
shared-state threads. Serial mode остаётся контрольным; output deterministic.

## 4. Предлагаемое конечное дерево

```text
compiler/
  main.gld                  # CLI entry, без host-language launcher
  driver/                   # project loader, pipeline, options, CPU/PGO
  core/                     # IDs, arenas, vectors, maps, bitsets, wide ints
  syntax/                   # spans, diagnostics, lexer, grammar, parser
  semantic/                 # types, traits, generics, ownership, dependent kernel
  comptime/                 # evaluator, user @fn, derives, DSLs, binary codecs
  ir/                       # SIR/LIR, visitors, schemas, revision handles
  verify/                   # все mandatory gates и memory/ABI contracts
  opt/                      # все существующие optimization families
  target/                   # target policy, CPU features, machine ABI
  backend/{x86_64,aarch64,riscv64}/
  format/                   # ELF, PE, relocation and image serialization
stdlib/                     # исходники библиотек Golda вместо Rust string catalogs
runtime/                    # Golda allocator, OS primitives, integer soft-FMA
oracles/                    # независимые scalar VM/tree и concrete memory model
schemas/                    # semantic catalogs / DSL inputs для comptime
selfhost/tests/             # native test blocks + compile-fail/malformed corpora
selfhost/fixtures/           # данные, не host-language logic
selfhost/benchmarks/         # benchmark programs на Golda
selfhost/tools/              # build/test/bootstrap/fuzz/release/report на Golda
bootstrap/                  # seed manifest, hashes, инструкции доверия
```

`selfhost/` временно позволяет сосуществовать с нынешним Rust деревом. К концу
R11 Rust дерево удаляется; имена финальных директорий фиксируются в R0. Изменения
пути записываются в manifest, но ни один исходный файл не должен потеряться.
Нельзя переключаться на другую git-ветку ради этого плана: текущая ветка сессии
остаётся рабочей до явных действий пользователя в интерфейсе.

## 5. Bootstrap: без магического круга

Обозначения:

- **B0** — нынешний Rust compiler, временный bootstrap/migration reference;
- **G** — исходники нового компилятора на Golda;
- **G1 = B0(G)** — первый полный Golda compiler executable;
- **G2 = G1(G)**;
- **G3 = G2(G)**.

Сравнение B0 и G1 — семантическое/дифференциальное, не требование одинаковых bytes
двух разных реализаций. Для G2/G3 одной реализации при одном target/options и
нормализованном environment требуем воспроизводимые bytes. Одинаковые hashes
полезны, но не доказывают корректность и не устраняют trusting-trust проблему.

После cutover обычная сборка и CI используют Golda seed → Golda sources. Rust
не требуется. В `bootstrap/` сохраняются hashes, target/ABI, build options,
source revision и происхождение seed. Предыдущие Golda seeds архивируются как
релизные артефакты. История первого Rust seed документируется, но не остаётся
скрытой зависимостью нормальной сборки.

Первый native seed нельзя получить «из исходников без любого предшествующего
исполняемого инструмента». Это bootstrap trust root, не часть compiler logic,
которую якобы забыли переписать. Если нужен дополнительный независимый bootstrap
путь, его trust base и стоимость фиксируются отдельно; один self-rebuild не
выдаётся за diverse double compilation.

## 6. Этапы реализации и обязательные выходы

Статусы этапов сейчас: **R0 BASELINE_COMPLETE; R1 IN_PROGRESS; R2–R11 PLANNED**.
Статусы пофайлового переноса исходной реализации остаются PLANNED. Номера обозначают зависимость, а не оценку
в днях. Tests каждого модуля переносятся вместе с модулем, а не откладываются до
последнего этапа.

### R0 — Contract, baseline, полный учёт

**Действия:**

- Перемерить debug/release tests, примеры, LL(1), native/target matrix и benchmarks.
- Разобрать CLI commands, public library entry points, diagnostic codes, defaults,
  generated helpers и checked boundaries. Создать feature/command parity matrix.
- Зафиксировать IR/schema serialization для differential runs, including
  source-level and raw malformed-IR cases. Никаких host pointers в protocol.
- Manifest: каждый файл, test family, embedded source и generated artifact имеет
  owner phase, destination и acceptance record.
- Для каждой используемой Golda-фичи запустить executable capability probe через
  B0: implemented / extension required / target restricted. Не верить одной docs.

**Выход:** воспроизводимый baseline report, полный inventory, feature matrix,
формат migration receipts, список blockers R1/R2/R6. Текущий inventory этого
документа был начальным input R0. Теперь baseline audit и результаты:
[GOLDA_R0_BASELINE.md](GOLDA_R0_BASELINE.md);
[IR/receipt contract](GOLDA_MIGRATION_PROTOCOL.md).

### R1 — Достаточная host/runtime среда на Golda

**IN_PROGRESS:** checked argv/byte-I/O описан в
[GOLDA_R1_HOST_RUNTIME.md](GOLDA_R1_HOST_RUNTIME.md), второй increment —
[typed bulk I/O и bounded-memory streaming copy](GOLDA_R1_BULK_IO.md), третий —
[Linux OS-backed OwnedBuf и Golda resize](GOLDA_R1_ALLOCATOR.md), четвёртый —
[Linux synchronous exec/wait/chmod и file-backed capture](GOLDA_R1_PROCESS.md), пятый —
[directories / byte paths и Golda dirent parser](GOLDA_R1_DIRECTORY.md), шестой —
[inherited environment и byte-exact Golda lookup](GOLDA_R1_ENVIRONMENT.md), седьмой —
[Linux file metadata и typed Golda decoder](GOLDA_R1_METADATA.md), восьмой —
[random-access I/O и descriptor metadata](GOLDA_R1_RANDOM_IO.md), девятый —
[sealed explicit function declarations и cross-file mutual calls](GOLDA_R1_DECLARATIONS.md), десятый —
[borrowed byte strings, strict UTF-8 и bounded source reader](GOLDA_R1_SOURCE_IO.md), одиннадцатый —
[самостоятельный Golda project loader / deterministic source bundler](GOLDA_R1_PROJECT_LOADER.md), двенадцатый —
[adaptive heap-backed project storage / allocate-free-reload](GOLDA_R1_PROJECT_HEAP.md), тринадцатый —
[checked monotonic/boottime timing и timed project bundler](GOLDA_R1_CLOCK.md), четырнадцатый —
[exclusive create / no-clobber source artifact publication](GOLDA_R1_PUBLICATION.md),
[recoverable allocation / grow и rollback частичных ресурсов](GOLDA_R1_RECOVERABLE.md). Ниже остаётся **полный**
acceptance R1; recoverable memory для Linux реализован в этапе 1.
[Этап 2: project input contract/source mapping/diagnostics](GOLDA_R1_PROJECT_INPUT.md) —
Linux runtime/driver API реализован и проверен; не готовый compiler pipeline.
[Этап 3: binary/executable artifacts и persisted map](GOLDA_R1_ARTIFACT.md) —
Linux API реализован и проверен (699 debug + 699 release; Golda 116 records /
980 executions PASS); ready bytes/ELF envelope
не являются source compiler.
[Этап 4: integrated Linux project/artifact driver](GOLDA_R1_DRIVER.md) —
adaptive snapshot + bundle/map + ready-executable publication + child capture
реализованы и проверены (709 debug + 709 release; Golda 128 records /
1304 executions PASS). `run-ready` принимает отдельный
готовый executable, не компилирует source.
[Этап 5, первый increment: Windows memory foundation](GOLDA_R1_WINDOWS_MEMORY.md) —
VirtualAlloc/VirtualFree/transactional resize и PE/CPU+Win64-shim checks реализованы
(56 PE images PASS; Linux 711 debug + 711 release; Golda 132 records /
1324 executions PASS);
Эти memory-increment counts/receipts — исторический snapshot.
[Этап 5, второй increment: Windows checked file I/O](GOLDA_R1_WINDOWS_FILE.md) —
UTF-8→UTF-16 paths, private descriptors, open/create/read/write/close и Golda
Result/Option wrappers реализованы; 160 PE CPU/Win64-shim images PASS.
Свежая регрессия: 713 debug + 713 release PASS; Golda 140 records /
1340 executions PASS; receipt 287 records / 255 source hashes валиден.
Memory CPU/Win64-shim 56/56 повторно PASS; **actual Windows native execution NOT_RUN**.
[Этап 5, третий increment: Windows argv/environment](GOLDA_R1_WINDOWS_CONTEXT.md) —
strict UTF-16→UTF-8 immutable snapshots, explicit quoting grammar и exact-key
lookup реализованы: 715 debug + 715 release PASS; Golda 148 records /
1348 executions PASS; receipt 287 records / 264 source hashes валиден.
Context CPU/Win64-shim 176/176 и 128 independent quoting executions PASS;
file 160/160 и memory 56/56 повторно PASS. Native Windows NOT_RUN.
[Этап 5, четвёртый increment: descriptor metadata / random access](GOLDA_R1_WINDOWS_METADATA.md) —
GWM1 Windows-specific record, private disk fd fstat, 64-bit seek и cursor-preserving
EOF реализованы: 717 debug + 717 release PASS; Golda 156 records /
1380 executions PASS; receipt 287 records / 273 source hashes валиден.
Metadata CPU/Win64-shim 112/112 PASS, остальные три shim suites повторно PASS.
Actual Windows native NOT_RUN. Это исторический snapshot четвёртого increment.
[Этап 5, пятый increment: Windows paths/publication](GOLDA_R1_WINDOWS_PATH.md) —
GWP1 final-component no-follow metadata, opaque reparse classification,
CreateDirectoryW/DeleteFileW/RemoveDirectoryW и MoveFileExW(flags=0) реализованы.
Свежая регрессия: 719 debug + 719 release PASS; Golda 164 records /
1404 executions PASS; receipt 287 records / 282 source hashes валиден.
208 PE CPU/WinAPI-shim images PASS; 48 images подготовлены для native gate,
включая junction/dangling-junction fixtures без ручной сверки файлов.
Actual Windows native NOT_RUN. Workflow с шестью native gates подготовлен,
успешный CI run не заявлен.
[Этап 5, шестой increment: Windows directory iteration](GOLDA_R1_WINDOWS_DIRECTORY.md) —
handle-based `host_open_dir`/`host_read_dir`/`host_close`, отдельный descriptor
namespace, 64 KiB `FILE_FULL_DIR_INFO` ABI, retained pending record, latched
EOF/error и strict Unicode/GWD1 decoder реализованы: 272 PE CPU/WinAPI-shim
images PASS, 56 images подготовлены для native gate. Свежая Golda matrix
172 records / 1420 executions PASS; baseline receipt 287 records / 291 source
hashes валиден. Actual Windows native NOT_RUN.
[Этап 5, седьмой increment: Windows process launch/wait/capture](GOLDA_R1_PROCESS.md) —
Win64 CreateProcessW → WaitForSingleObject → GetExitCodeProcess → CloseHandle →
VirtualFree → ExitProcess pipeline, packed argv → UTF-16 command line с пробелом
между quoted-аргументами, normalized errno mapping (−2/−5/−6), STILL_ACTIVE → −5,
fatal-path partial cleanup реализованы. Rust-gate 3/3 PASS (160 PE images, 20
cases × 4 tiers × 2 modes); Unicorn shim **160/160 PASS**; full cargo suite
54 binaries / 0 failures. Receipts: `GOLDA_R1_WINDOWS_PROCESS_RECEIPT.json`,
`GOLDA_R1_WINDOWS_PROCESS_EMULATION.json`. Actual Windows native NOT_RUN —
shims это CPU/Win64 emulation, не native acceptance.
Integrated project driver, связывание path/identity policy с открытием и
large-input/stack-probing acceptance остаются открыты.
Windows parity и самостоятельный Golda compiler/build driver ещё не завершены.

**Статус R1: IN_PROGRESS, не done.** Acceptance ledger (состояние main 1ee46a4, после мержей #265–#276): [GOLDA_R1_ACCEPTANCE.md](GOLDA_R1_ACCEPTANCE.md). Из 28 строк: ✅ 9, ◐ 17, ❌ 1 (E-7 большие inputs), ⊘ 1 (P-13 вне R1 exit по решению coordinator). Контракты C1–C5 — все ◐. Windows native gates зелёные на PR-head'ах (не на main: workflows только pull_request); Windows integrated driver и Windows path binding не реализованы.

Это обязательный этап, а не предположение «раз язык есть, compiler уже соберётся».

**Проверить и реализовать недостающее:**

- argv, environment с явной политикой, source/binary file read/write, streams,
  path handling, directories, error codes, executable permissions/launch/wait;
- Linux x86-64 и Windows x86-64 host layers без Rust/C runtime wrapper;
- allocator с grow/reuse/free и крупными буферами: нельзя строить compiler на
  ограниченном bump pool, который годится только для маленьких примеров;
- stdout/stderr, UTF-8/byte handling, monotonic timing;
- multi-file module loading, symbol identity, deterministic dependency order,
  разрешение forward/mutual references или корректная декларационная фаза;
- при необходимости thread/task primitives и deterministic join;
- checked low-level primitives для endian I/O, shifts, wide arithmetic, CPU query.

В R0 runtime read-file/argv/process APIs не были подтверждены: существующее
`@embed_str` читает файл в Rust compiler при CTFE, а `WriteFile` не решает runtime
чтение. Новые checked host primitives описаны в R1 increments выше; это ещё не
полный project driver или cross-platform parity. Каждый оставшийся пробел — отдельная Golda
standard-library/compiler feature с signature, verifier rule, lowering, oracle и
negative tests. Временные additions в B0 допустимы для раскрутки; та же логика
обязательно переносится в G и отражается в inventory addendum.

**Выход:** собранная Golda-программа самостоятельно читает проект из нескольких
файлов, выделяет/освобождает и растит память, пишет executable, запускает child,
собирает status/stdout/stderr. Работает на файлах с пробелами/UTF-8, больших inputs,
ошибках I/O и exhaustion, не вызывает Rust/Python/C helpers.

### R2 — Containers, typed handles, safe compiler data

**Действия:**

- Golda `Vec`, string/byte builder, string interner, maps/sets, worklists,
  bitsets, typed arenas, revisions/generations и checked arithmetic.
- Зафиксировать reallocation/borrow invalidation; callbacks/iterators не могут
  держать указатель через grow. Handles связаны с owner/revision, а не только ID.
- Убрать фиксированные masks на 127 объектов как универсальный предел модели:
  scalable bitsets/IDs, sparse/dense representation по измерениям.
- Wide arithmetic для 128-bit interval/proof operations и FP integer algorithms.
- Разделить semantic integer width, physical storage width и serialized width.

**Выход:** property/random/negative tests на collections и revisions; большие
IR/object sets за текущими малыми thresholds; overflow и invalidation не дают
silent wrap/alias. Выход за явно выделенные ресурсы диагностируется, не proof.

### R3 — IR и schema-driven foundations

**Файлы:** `ast`, `checked_arena`, `verified`, `lir_x86_64` и связанные layouts.

**Действия:**

- Разделить monolithic AST на types, nodes, statements, CFG и program directory.
- Nominal IDs; typed entity tables; explicit storage/ABI/origin information.
- На Golda comptime DSL генерировать visitors, constructors, codecs и exhaustive
  node coverage. Новый node обязан потребовать классификации effects/verifier.
- Independent decoder валидирует untrusted IR до получения checked handles.
- Checked revision нельзя подделать через public constructor или повторно
  использовать после изменения callee/schema/target.

**Выход:** Rust↔Golda data exchange во время миграции, roundtrip/negative corpus,
exhaustive visitor coverage, owner/revision/target boundary tests.
Rust serialization — временный adapter, не финальная зависимость.

### R4 — Lexer, diagnostics, parser

**Файлы:** `span`, `diag`, `lexer`, `ll1`, parser-части `frontend*`.

**Действия:**

- Использовать Golda str/slices, enums, pattern matching и checked offsets;
  lexer tables/perfect-hash keywords и грамматику генерировать comptime.
- Сохранить source spans, diagnostic codes, macro expansion origins, invalid
  UTF-8 policy, number/string edge cases и executable compile-fail suite.
- Разделить прежний большой frontend на parser, scopes, declarations,
  expressions/statements и lowering; запрета на разумную декомпозицию нет.
- Cross-file declaration handling из R1 должно работать на собственном compiler
  graph, а не только на искусственно склеенном single-file примере.

**Выход:** весь текущий valid/invalid syntax corpus проходит в Golda; tokens,
parse decisions и diagnostics сравниваются с baseline. Строгость LL(1) и изменение
грамматики измеряются повторно; старые counts не объявляются вечной константой.

### R5 — Semantics, stdlib, dependent kernel и весь comptime

**Файлы:** `adt_generics`, `traits`, `dependent`, `comptime*`, `std_catalog`,
`stdlib`, `intrinsic_contracts`, semantic/CTFE-части `frontend*`.

**Действия:**

- Generic/const instantiation, trait resolution, ADT layout, pattern matching,
  Result/Option, defer/errdefer, interval typing и function checking.
- Полный dependent core; tests на substitution, binders, normalization,
  conversion, induction, fuel и invalid evidence. Runtime bridge — отдельные
  checked rules, не доверие annotation.
- CTFE evaluator и собственные пользовательские `@fn` полностью на Golda;
  reflection, derive, DSL compilation, binary encoding/decoding и catalog tools.
- Rust string-embedded standard library становится обычными Golda modules.
- Generation limits, cache keys/dependencies и diagnostics не теряются.

**Выход:** `golda test` для всех language/comptime pillars; examples 14–17,
metaprogram-generated compiler tables, negative hygiene/effect/arity/type tests.
Ни одна необходимая Golda-фича не остаётся навсегда реализованной только в B0.

### R6 — Все mandatory checks и незакрытые пункты 1–2 P4

**Файлы:** всё семейство `sir_*`, `hw_safety`, safety-части `verified`.

**Действия:**

1. Logical types, initialization, ranges, regions и typed physical ABI gates.
2. Descriptors: object/generation, absolute offsets, extent, mutability,
   storage encoding; pointer/length relation через packing, calls и SRET.
3. Byte-sensitive initializedness и payload effects, direct/indirect coherence,
   overlapping stores/copy/fill/atomic/vector effects и allocation/reuse.
4. **Nested owned aggregates/arrays/ADT payloads:** per-field acquisition,
   move/free, partial move, drop obligation, rebinding, branches/loops, returns,
   by-value parameters и SRET. Нельзя просто снять нынешний layout rejection.
5. Recursive/guarded interprocedural relations, changing payload/heap contexts,
   fresh allocation abstraction и generation relations. Existing numeric
   generalization переносится, но не объявляется полной моделью changing heap.
6. Shared freeze и write/free/move restrictions на всех объявленных borrow paths.
7. Dependency/revision invalidation и mandatory gate после каждой преобразующей
   фазы и на каждом public emitter/inspection entry point.

Проверки пишутся **на Golda**, а не в Rust library под капотом. Во время миграции
B0 помогает находить несовпадения; новые правила отдельно сопоставляются с Golda
reference models и adversarial native cases.

**Выход:** для каждого правила есть specification, transfer invariant,
positive/negative/merge/recursive cases и phase-boundary corruption tests.
Нет empty facts при unsupported, ошибки не превращаются в successful receipts.
Явные resource limits допускаются как диагностика, но не считаются поддержкой
отсутствующей language feature или proof. Отдельный coverage ledger описывает
claimed language fragment: «все безопасные программы любого вида» не является
честно проверяемым acceptance test статического анализатора.

Полный P4 также содержит refinements и general backend equivalence; перенос
модулей не закрывает эти отдельные gates автоматически.

### R7 — Полный безопасный O0 compiler и первый G1

**Файлы:** baseline x86 backend/LIR, ELF/PE, driver/CLI, runtime.

**Действия:**

- Native machine emission из Golda, typed ABI/SRET, relocations, code/data layout,
  CPU baseline, checked image writing, error paths и W^X policy.
- Software FMA переносится из C/Python/generated-Rust chain в integer-only Golda
  algorithm + Golda emitter/generation path. Его сборка не должна сама требовать
  уже существующего FMA helper: исключить bootstrap cycle.
- Полная O0 цепочка собирает **весь G**, не toy lexer или маленький subset.
- Первая Golda CLI поддерживает достаточные build/check/test/run commands для
  дальнейшей разработки; остальные команды отмечены как незавершённый parity.

**Выход:** `B0(G)=G1`, затем `G1(G)=G2`; G2 собирает и проверяет свои tests и
compatibility corpus. Это milestone, но ещё не весь rewrite: оптимизации и
остальные инструменты закрываются дальше. Cargo нельзя удалить на этом шаге.

### R8 — Все optimizer families, без потери возможностей

**Файлы:** `sroa_escape`, `ssa_opt`, `egraph`, `scev`, `loop_nest`, `vectorizer`,
`regalloc`, `whole_prog`, `supercompile`, `futamura`, `superopt`, `stoke`,
`cost_model`, `tiers`, `pgo_branch`, `multiversion`.

**Порядок:** canonicalization/DCE → SROA/SSA/GVN → CFG/loops/SCEV → inlining/TCO/
whole-program → register allocation → vectorization → supercompilation/Futamura/
e-graph/STOKE → tier/PGO/multiversion orchestration. Зависимости уточняются по
реальному pipeline, не по удобству имени файла.

- Typed IR APIs и generated visitors вместо частичных hand-written walkers.
- Каждый pass проверяется отдельно: pre/post valid IR, independent semantics,
  negative preconditions, deterministic fuzzing, revision invalidation.
- Старые optimization-specific tests сохраняются: output correctness не
  оправдывает незаметное отключение всех optimizations.
- Сохранить бюджеты/termination guards без превращения exhaustion в equivalence.

**Выход:** все O0/O1/O2/O3 families и CLI options учтены parity matrix, self-build
на tiers, correctness corpus и измерения compile time/RSS/code size. Нет обещания,
что rewrite автоматически быстрее: thresholds фиксируются по R0 measurement.

### R9 — Все backend-модули и target matrix

**Файлы:** x86 extension paths, AArch64, RISC-V, formats и target policies.

- Перенести каждый существующий encoding/lowering/gate; x86 baseline и ISA
  extensions, ABI boundaries, prologue/epilogue, calls, packed tails, relocation
  overflow, syscall/OS paths и FP policy проверяются отдельно.
- Native execution на доступных CI runners. Если нужен emulator для другого
  target, это явно external test environment, не runtime dependency compiler.
- Текущие ARM/RV restrictions нельзя молча назвать полной поддержкой этих targets.
  Rewrite обязан сохранить реализованные paths; расширение target support
  требует собственного native/emulated acceptance corpus.
- Cross-host/cross-target `comptime` использует target data model, а не случайные
  widths/endianness хоста.

**Выход:** documented host×target×ISA×tier matrix, все перенесённые файлы учтены,
unsupported paths fail-closed и не засчитаны как execution agreement.

### R10 — Независимые Golda oracles, полный test/tool parity

Работа начинается с R2 и сопровождает каждый этап; R10 — итоговый gate покрытия.

- `reference_eval`, `oracle_vm`, `memory_oracle`, `oracle_capsule`, `trust`
  переписать на Golda с сохранением разных representations/algorithms.
- Oracle для memory использует concrete object/byte/generation state, verifier —
  abstract facts; VM не повторяет tree evaluator. Encoders проверяются отдельными
  decoders/reference expectations, не одной generated implementation дважды.
- Все 25 Rust test files перенести по manifest в native `test "..."` blocks и
  Golda integration driver. Compile-fail fixtures — данные для child compiler;
  malformed IR строится отдельным checked test builder/decoder path.
- Corpus comparison учитывает stdout/stderr, full return value где доступно,
  OS exit status/signals, timeout и diagnostics. Exit code modulo 256 не является
  сравнением всех 64-bit значений.
- Unsupported/Inconclusive/Fuel/ResourceLimit — отдельные outcomes, не Agree.
- Fuzz/property/metamorphic/shrinking tools и deterministic seeds — на Golda.
- Benchmark/report/PGO/release tooling переносится с Python/sh/PowerShell.
  Rust/C/asm comparative baselines заменяются Golda equivalents для внутреннего
  harness; внешние compiler comparisons допускаются как optional external
  experiments без встроенного Rust/C source и без влияния на default build.
- OS/FS/process test isolation, temp cleanup и expected-failure handling
  реализуются в Golda driver. Build/test runner не использует сам себя как
  единственный oracle правильности generated executable.

**Выход:** в обязательных tests/build/release нет Rust/Python/C/sh/PowerShell
logic. Минимальная декларативная CI-конфигурация запускает Golda driver, а не
содержит скрытую реализацию compiler pipeline. Утилиты ОС/CI и external audit
инструменты перечислены как environment, не заявлены Golda исходниками.

### R11 — Reproducible self-bootstrap и окончательное удаление Rust

**До удаления:**

- G1/G2/G3 собраны; G2/G3 reproducible при одинаковых параметрах.
- Full-source self-build на O0 и release tier; оптимизации не маскируют bootstrap
  defects. Проверки после фаз включены.
- Все rows manifest имеют implementation + test receipt + reviewer/audit note.
- Все CLI/library capabilities имеют Golda equivalent; interop API при
  необходимости оформлен как versioned protocol, не обещание сохранить Rust API.
- Fresh environment: нет `cargo`, `rustc`, Python, GCC и host-language helpers в
  default execution path. Seed + repository достаточно для build/test/release
  при наличии поддержанной ОС и permissions.
- Build attempt с установленными trap executables вместо запрещённых tools
  обнаруживает скрытые вызовы. Extension scan дополняется поиском embedded
  Rust/C/shell source, executable blobs и generated-code provenance.
- Differential migration debts разобраны. Различие valid output не просто
  «обновляет golden»: оно привязано к specification или исправленному defect.

**Удаление:** `src/*.rs`, `tests/*.rs`, Rust examples, Cargo files и временные
Rust adapters; C/Python runtime generation chain; заменённые benchmark scripts.
История git не переписывается. Перенос не требует удалять сам `.git` или корень
репозитория. Seed artifacts хранятся по release/external-storage policy, не
раздувают source tree.

**Финальный выход:** `golda` и все обязательные инструменты собираются, тестируются
и выпускаются Golda toolchain. В нормальном workflow Rust отсутствует полностью.
После этого Rust — только исторический факт происхождения B0, не часть продукта.

## 7. Receipt для каждого модуля — что считать выполненным

Каждый manifest item проходит:

`PLANNED → CONTRACT → IMPLEMENTED → DIFFERENTIAL → INTEGRATED → SELFHOSTED → RETIRED_LEGACY`.

До последнего шага нельзя считать старый файл ненужным только по количеству
перенесённых строк. Receipt содержит:

- source/target hashes, compiler stage, host/target/ISA/tier;
- реализованные entry points и invariants, новые language extensions;
- test/corpus IDs, counts passed/failed/inconclusive/unsupported;
- native/external checks, compile-time/RSS/binary-size measurements где относятся;
- открытые ограничения, mismatch resolution, resource limits;
- dependency/invalidation audit и воспроизводимые команды Golda driver.

Progress считается по закрытым semantic contracts и parity rows, а не только по
проценту `.rs` без текста. Frontend/backend допускают разумное split/merge, но
каждая строка ledger сохраняет трассируемость поведения.

## 8. Основные риски и решения

| Риск | Решение |
|---|---|
| B0 не может выразить или собрать G | Capability probes R0; runtime/language additions R1/R2; каждое addition переносится в G |
| Compiler должен использовать ещё недоделанный ownership | Explicit handles для ранних фаз; полноценная field/ADT ownership семантика в R6; не отключать проверки |
| Ошибка общей реализации заражает compiler и verifier | Разные Golda reference algorithms, concrete vs abstract state, native/external/metamorphic checks, сохранение corpus |
| Comptime генерирует всё из одной ошибочной таблицы | Independent validation expectations, generated negative cases, audit DSL schemas; oracle rules отдельно |
| Узкие types портят indices/offsets | Domain proofs + checked conversion + sentinel ADT + boundary tests + layout reports |
| Monomorphization/CTFE взрывают время/размер | Budgets, sharing, ограничение ненужных specializations, раздельные measurements |
| Переносятся старые дефекты как «эталон» | Baseline не непогрешим; mismatch решается по spec и независимым моделям |
| Удаление Rust слишком рано | Только R11 с fresh-machine no-Rust gate; до этого отсутствие cutover явно видно |
| Зелёные tests выдаются за 100% безопасность | Claimed invariants/coverage/limits отдельно; self-hosting и hash equality не proof |

## 9. С чего начинается следующая реализация

R0 завершён: baseline, executable probes и ограничения записаны в
[GOLDA_R0_BASELINE.md](GOLDA_R0_BASELINE.md). Следующий пакет — **R1**,
а не массовое переименование `.rs` в `.gld`:

1. При каждом source change обновлять manifest и baseline receipts; R0 runner уже создан.
2. Создать первые Golda build/test-driver entry points и capability fixtures.
3. Протестировать runtime source-file read, argv, grow/reuse allocation, binary
   output, process execution и multi-file declarations.
4. Реализовать обнаруженные blockers со всей цепочкой contracts→verifier→backend.
5. Начать `core` wide integers, buffers, IDs/arenas и native tests.

Нельзя подменить этот пакет toy self-hosted tokenizer и объявить «compiler уже
переписан». Конечная цель плана остаётся **полная Golda implementation без Rust**.
