# R1 — самостоятельный Golda project loader / source bundler

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Продолжение [borrowed byte strings / source reader](GOLDA_R1_SOURCE_IO.md).

Исторический receipt increment 11 сохранён. Новый heap-backed driver с ростом
ёмкостей и свежая cumulative regression — [increment 12](GOLDA_R1_PROJECT_HEAP.md);
bounded CLI ниже остаётся доступен с прежними лимитами.

## Что теперь выполняется на Golda

Нативная Golda-программа сама открывает entry file, читает dependency graph,
проверяет source bytes, дедуплицирует файлы, строит детерминированный DFS postorder
и выдаёт один source stream в stdout. **Во время этого запуска она не вызывает
B0, Rust, Python, shell или другой executable.** Для первоначальной сборки самого
инструмента B0 пока нужен.

Это **source bundler, не самостоятельный compiler driver**: parse/typecheck,
optimization, executable emission, chmod/launch/capture результата здесь ещё не
реализованы на Golda. В end-to-end tests полученный stream отдельно компилируется
B0 через **source API без file import bundler**, затем выполняется нативно.
Так проверяется настоящий результат Golda loader, а не повторная обработка
исходного проекта старым Rust loader. B0 file API/default CLI не переключены
на новый инструмент: старый line-based/canonical loader остаётся отдельным
bootstrap path со своими ограничениями. Пример CLI ниже использует простой
существующий fixture; tests общих bundles намеренно обходят повторный B0 file scan.

| Файл | Роль |
|---|---|
| `selfhost/driver/project_scan.gld` | Byte-oriented scanner local imports, nested comments/quotes, byte-path join |
| `selfhost/driver/project_loader.gld` | FD-bound read/identity, caller-owned cache/tables, iterative DFS, output |
| `selfhost/driver/project_bundle.gld` | Native CLI и stderr diagnostics |
| `tests/project_loader_runtime_tests.rs` | Временный B0 independent/native harness, 8 tests |
| `runtime/host/linux_source_io.gld` | Выделен переиспользуемый `host_read_fd_buffer`; fd остаётся собственностью caller |

```sh
# Bootstrap build, ещё с B0:
target/debug/golda build -O2 selfhost/driver/project_bundle.gld -o tmp_bench/project_bundle

# Самостоятельный Golda loader, без compiler/helper subprocess:
tmp_bench/project_bundle selfhost/r1/declarations/probe.gld > tmp_bench/project.gld

# Отдельный, пока B0 compiler step:
target/debug/golda run -O2 tmp_bench/project.gld
```

Не направлять stdout на один из source files: shell открывает redirect **до**
запуска loader. Инструмент сам не создаёт и не заменяет output file.

## Import / order contract

- Local dependency — **явный quoted path**: `import "relative/file.gld";`.
  Расширение не дописывается; имя не преобразуется из dotted module spelling.
  Разрешены пробелы и UTF-8 в quoted path. Escape sequences, control bytes и
  пустой local specifier отвергаются. Корневой argv path — raw OS bytes и может
  быть non-UTF8. Absolute quoted paths также разрешены.
- Bare `import std.ascii;` и другие `std...` directives сохраняются для следующего
  compiler step. Их существование/смысл проверяет compiler, не loader. Standard
  directive отделяется newline/semicolon. Другой bare local import → **-95**,
  а не догадка о filename или молчаливое игнорирование.
- Scanner ищет `import` как целое слово на brace-depth zero. Строки, escaped
  quotes, character literals, line comments и **вложенные block comments** не
  создают зависимости. Imports внутри brace bodies не раскрываются.
- Это dependency scanner, **не полный Golda lexer/parser или macro expander**.
  Он диагностирует незавершённые quotes/comments и несбалансированные braces,
  но не гарантирует синтаксическую/семантическую корректность всего проекта.
  Неподдерживаемые language/macro-generated import forms не объявлены реализованными.
- Относительный path присоединяется к directory **первого обнаруженного spelling**
  parent file. `.` / `..` намеренно не нормализуются: OS lookup сохраняет symlink
  semantics. Root confinement/sandbox и запрет выхода через `..` не обещаются.
- Identity — **полные 64-bit `st_dev` + `st_ino`** из `fstat` открытого fd.
  Сравнение сохраняет все bits, даже если int-carrier signed. Hard links,
  symlink aliases, `./` и повторный spelling одного inode не создают второй node.
- Gray cycle edge и black repeated/diamond edge не обходятся повторно. Порядок
  children — source order; emission — DFS postorder, каждый node ровно один раз.
  При alias через другую directory dependency base остаётся от первого spelling.
  Это явная first-spelling policy, **не canonical-path policy старого B0 loader**.
- Каждый dependency целиком предшествует module body. Это не B0 in-place textual
  expansion в точке каждой import line. Нужные cross-file forward/mutual calls
  используют [explicit declarations](GOLDA_R1_DECLARATIONS.md); arbitrary forward
  types и независимый порядок всех declarations не появились. Namespace остаётся
  плоским: file identity — не namespace/export/separate-compilation symbol model.
- Local import directive удаляется с заменой на один LF; остальные bytes вокруг
  directive сохраняются. Каждый module завершается ещё одним LF, в том числе
  пустой: trailing `// comment` без newline не может поглотить следующий module.
  Имена/исходные spans не remap'ятся; source-map diagnostics остаются в R4.

## Storage / IO / error contract

`project_graph` принимает initialized caller-owned paths/source arenas, node table,
state, work stack, order и scratch. В persisted state хранятся **offsets/lengths и
integer node IDs**, не borrowed pointers. Stack и tables передаются отдельно;
caller обязан предоставлять отдельные backing buffers. CLI это обеспечивает.
Конструктор graph проверяет table geometry до файловых операций.

CLI capacity намеренно ограничена и видна в source:

| Ресурс | Capacity |
|---|---|
| Unique file nodes / DFS stack / output order | 64 |
| Суммарный source cache | 262144 bytes |
| Суммарный path cache | 65536 bytes |
| Один assembled candidate path / root argv | 4096 bytes |

Это **не универсальные пределы будущего compiler**. Более крупный динамический
project cache/collections и recoverable allocation ещё нужны. Попытки сделать
stack arrays на 1 MiB упёрлись в текущие initialization-fact budgets; budgets
не повышались и проверки не отключались. Выбраны меньшие явные capacities.

Каждый кандидат открывается отдельно; `fstat`, identity lookup и source read
используют **один fd**. Duplicate inode закрывается без повторного чтения, даже
когда cache уже полностью заполнен. New node публикуется только после полного
read-to-EOF и UTF-8/NUL validation. Чтение не доверяет stat size; exact capacity
проверяется дополнительным byte read. При всех выходах `defer` вызывает close.
Close errors не заменяют исходный result; EINTR/cancellation/retry policy не добавлена.

Допускаются только regular files по mode из `fstat`. Это не неблокирующий API:
например, открытие FIFO может заблокироваться **до** проверки mode. Concurrent
mutation между/во время reads не исключена; FD-bound identity не является
атомарным snapshot всех files и не снимает filesystem races/TOCTOU.

| Ошибка | Policy |
|---|---|
| -22 | Invalid graph geometry / malformed scanner input / source NUL / non-regular file |
| -84 | Invalid UTF-8 source |
| -95 | Unsupported bare local import spelling |
| -7 | Unique-node table исчерпана |
| -27 | Суммарный source cache исчерпан |
| -36 | Path cache либо candidate/root path capacity исчерпана |
| Иной negative errno | Open/fstat/read/write failure |

CLI принимает ровно один entry path, иначе exit **64**. Load failure → exit **1**,
сообщение и negative status **только в stderr**, stdout остаётся пустым. Emission
начинается лишь после успешной загрузки всего graph. Write failure тоже exit 1
и stderr status, но уже записанный output не откатывается. Success → exit 0 и
только bundled source bytes в stdout. `project_graph` error может оставлять
частичный cache/state; caller не должен его emit'ить. Следующий graph call сбрасывает
counts и может переиспользовать тот же storage.

## Две точечные B0 contract corrections

Новых intrinsics/syscalls нет. В ходе реализации исправлены два ограничения
существующего memory/origin model:

1. **Bounded subslice indices — числа, не новая address authority.** Runtime
   clamps оба индекса внутри исходного view. Lifetime и interprocedural replay
   сохраняют base descriptor/address taint, encoding, stride, generation,
   readonly и extent; numeric index taint не превращает bounded result в
   unchecked pointer arithmetic. Отдельные length loans/snapshot facts по-прежнему
   переносятся. Invalid base и readonly repack не стали допустимыми.
2. **Синхронные path syscalls возвращают данные/handles, не borrow pathname.**
   После open fd не держит указатель на caller's path bytes. Lifetime scalar
   path-observer rules и region classification для `HostOpen` это отражают.
   Path read/initialized-byte checks, syscall effects и target gates сохранены.

Негативные проверки используют настоящий **raw SIR**, а не несуществующие source
функции `fat_ptr_raw_ptr`/`fat_ptr_make`. Новый regression test строит реальный
address-derived numeric index и invalid/readonly descriptors. В предыдущей
source I/O suite UTF-8 gate probe также усилен: теперь сначала принимается
structurally valid raw SIR, затем проверяется именно E0902 target rejection,
а не случайный Bool→int type error.

При preflight Result-returning nested trivia helpers исчерпали replay work
budget. Они упрощены до scalar `offset-or-negative-status`, без изменения scanner
policy. Долго живущие string views в mutable graph также вызывали conservative
alias failures: scanner теперь непосредственно читает byte slices, а временный
path view ограничен отдельным synchronous-open helper. Никакие verification
budgets, optimization tiers или mandatory gates ради сборки не ослаблялись.
Bool field в nested Result metadata был заменён явным integer 0/1 carrier из-за
существующего nominal bool/int lowering limitation; полноценный fix — residual R4/R6.

## Evidence

Новая suite проверяет:

- scanner lexical edge cases и явные malformed/unsupported diagnostics;
- cyclic diamond с hand-composed expected postorder/output, repeated deterministic
  bytes, normal и diagnostic native emission, отдельно executable результата;
- реальные inode/hardlink/symlink aliases и first-spelling dependency base;
- UTF-8/space import paths и non-UTF8 root argv, standard import preservation,
  false imports в comments/strings и trailing-comment separator;
- missing/non-regular/invalid encoding/NUL files, stderr-only errors, `/dev/full`,
  exact/overflow source capacity, full-table cycle, exhausted node/path/scratch
  capacities, full-cache duplicate identity без повторного чтения;
- **64 повторения × 4 пути × 4 tiers** success/invalid encoding/missing dependency/
  missing entry в одном native process с повторным использованием buffers;
  следующий fd остаётся 3 — утечек на этих путях не наблюдалось;
- native bounded slicing с address-derived numeric indices, invalid base и
  readonly raw-SIR negatives; fd возвращается из helper с local byte pathname;
- host-free scanner Windows PE image checks и явный отказ project CLI на
  Windows/ARM64/RV64. Windows execution не заявляется.

Во всех tier comparisons независимое ожидание задают fixture graph/hand-composed
source chunks, filesystem metadata и ожидаемое поведение executable, а не копия
Golda scanner. Interpreter Unsupported/error не засчитывается как equivalence.

Fresh полный regression **завершён**:

| Проверка | Результат |
|---|---|
| Cargo debug | **650 passed**, 0 failed, 0 ignored |
| Cargo release | **650 passed**, 0 failed, 0 ignored |
| Новая project-loader suite | **8/8**, входит в оба профиля выше |
| Golda runtime/project matrix | **140 successful test executions** на O0–O3 |
| Уникальные Golda test blocks | **26**: 104 tier executions + 36 повторов импортированных runtime tests |
| Полный baseline | **287 records, 0 unexpected** |
| Freshness | **209 source hashes**, stable_sources=true; сверены с current bytes |
| Temporary harness tests | 11 receipt tests + 3 benchmark harness tests прошли |

Сверены SHA256 raw receipt, его компактного представления, всех current source
и compiler bytes и linkage отдельной Golda matrix с полным baseline. Debug
compiler SHA256:
`1c4500a1219e039e5522999ebc19532a5200118b3ed221fcafe21e847032edcb`.
Frozen R0/R1 capability expectations не изменены.

Receipt: [GOLDA_R1_PROJECT_LOADER_RECEIPT.json](GOLDA_R1_PROJECT_LOADER_RECEIPT.json).
Raw logs/records: ignored `tmp_bench/r1_project_loader/`; Golda matrix:
`tmp_bench/r1_project_loader/golda_tests.json`.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_project_loader \
  --summary docs/GOLDA_R1_PROJECT_LOADER_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_project_loader/receipt.json
```

## Migration и remaining

Inventory: **129 retirement rows / 26 R1 Golda assets**; 68 Rust compiler files /
69090 physical lines и 36 Rust test files / 10605 lines. Это coverage/размер B0,
не процент rewrite. Новые Golda scanner/loader/CLI сохраняются в G. Изменения
Rust verifier/origin contracts и Rust native driver переносятся в соответствующие
Golda phases; Python harness всё ещё temporary B0 orchestration.

**R1 IN_PROGRESS.** Следующие независимые gates: growable/recoverable project
storage, полноценная module/symbol/source-map policy, самостоятельный Golda
compiler/project build driver с executable emission/launch/capture и Windows
host parity. Уже существующие allocator fail-stop, frontend refinement-LHS,
bounded-state и P4 blocks 1/2 residuals не закрыты этим increment. Скорость
rewrite или готовность self-hosted compiler по этому запуску не заявляются.
