# R1 этап 2 — project input contract v1 и source mapping

Дата: 2026-11-28. **Этап 2 реализован и проверен для Linux runtime/driver API; полный R1 — IN_PROGRESS.**
Продолжение [recoverable memory, этап 1](GOLDA_R1_RECOVERABLE.md).

## Явный входной контракт v1

Это контракт текущего native Golda project loader/source bundler, не новая
модульная система языка и не уже готовый self-hosted compiler.

- Вход — **один явный путь к entry source file**, не directory discovery,
  glob, package name, manifest или автоматический поиск `main.gld`.
  Относительная entry интерпретируется относительно inherited cwd.
- Файлы должны быть regular files. Source — строгий UTF-8 без NUL. Чтение до EOF,
  а не до размера из stat. Байты, CRLF, отсутствие финального LF и BOM не
  нормализуются. BOM не удаляется; допустимость прочего синтаксиса решает compiler.
- File imports: top-level `import "path"`, опциональный `;`. Путь не пуст,
  без escape sequences и control bytes <32. Комментарии/trivia перед путём
  разрешены. Строки, chars, nested block comments и function bodies не порождают
  зависимости. Bare `std` imports сохраняются для compiler. Прочие bare forms
  отклоняются с `-95`. Scanner — не полноценный Golda parser.
- Относительный import — относительно **первого использованного spelling пути
  импортирующего файла**, абсолютный `/...` не получает prefix. Нет extension
  inference, PATH/module search path, env search или lexical `..` collapse.
- Это trusted-project loader, **не sandbox/root confinement**: absolute paths,
  symlinks и `..` разрешены с обычной Linux filesystem семантикой. Entry path
  может быть arbitrary non-NUL byte path; import literal ограничен UTF-8 source.
- Identity loaded file = `(device, inode)` по открытому fd. Hardlinks, symlinks
  и повторные spellings одного inode загружаются один раз. Первое spelling
  задаёт дальнейшую относительную базу и отображаемый source path.
- Порядок = iterative depth-first postorder в порядке imports в source. Gray
  cycle edges и black repeated edges не загружаются снова. Sorting по имени нет.
  Детерминизм относится к **одинаковому snapshot/entry spelling**, не к гонкам FS.
- Все файлы используют **общее пространство деклараций**. Нет автоматических
  namespaces, alias imports или разрешения collisions. Dependency declarations
  precede importers; для mutual references нужны явные forward declarations
  существующего языка. Дубликаты definitions/несовместимые declarations — compiler
  errors, не silently renamed symbols.
- Snapshot хранит полные оригинальные bytes каждого загруженного файла и path
  spelling в caller-owned storage. Не обещаются atomic filesystem snapshot,
  race-free project consistency или содержание файла после его изменения на диске.
- Graph полностью загружается до source emission. Capacity errors `-7/-27/-36`
  ограничены явной heap policy; recoverable allocation errno возвращается после
  cleanup. Неограниченное потребление памяти и recovery от Linux OOM-kill не обещаются.

## Точный контракт bundle bytes

Для каждого файла в postorder:

1. Copied runs сохраняются byte-for-byte.
2. Каждая локальная file-import directive, от слова `import` до `next` scanner,
   заменяется **одним LF**. Spaces/tabs/CR *перед* необязательным `;` входят в
   удаляемую часть; после `;` остаются. Bare std imports не удаляются.
3. После каждого module, включая пустой, добавляется **один LF**.

Это сохраняет разделение токенов, но не сохраняет глобальные offset/line numbers.
Именно поэтому нельзя интерпретировать compiler span bundle как исходный file span.

## Новый native Golda source-map API

[`selfhost/driver/project_source_map.gld`](../selfhost/driver/project_source_map.gld)
работает с immutable views **того же loaded snapshot**, который используется
emitter. Mapping не перечитывает файлы по path, не хранит raw pointers в integers
и не добавляет heap owner/GC. Caller должен сохранять snapshot до окончания
mapping; вернуть scalar location не означает сохранить source bytes после free.

### `project_map_validate(paths, sources, nodes, order) -> Result[int, int]`

Принимает только используемый contiguous node table: `len(nodes) == len(order)*8`,
1..4096 nodes. Проверяет permutation order, bounds всех path/source extents,
NUL в путях, отсутствие overlapping непустых source extents, finished color,
source encoding, scanner validity и checked total bundle size. Возвращает точное
число output bytes. Malformed table → `-22`, unsupported import → `-95`, invalid
UTF-8 → `-84`, arithmetic overflow → `-75`. Функция не доказывает, что внешняя
таблица действительно построена loader или что caller не изменит её после проверки.

### `project_map_locate(..., bundle_offset) -> Result[ProjectLocation, int]`

`ProjectLocation = {node, source, kind, line, column}`:

- `node` индексирует тот же validated node table, path —
  `paths[nodes[node*8+2] .. + nodes[node*8+3]]`;
- `source` — **module-relative byte offset**, не offset в source pool;
- `line` и `column` — 1-based **byte** coordinates. Только LF увеличивает line;
  CR и каждый UTF-8 byte увеличивают column. Это не Unicode grapheme/display width;
- `kind=1` copied source byte;
- `kind=2` synthetic replacement import LF, anchored к `import` directive start;
- `kind=3` synthetic module separator LF, anchored к module EOF;
- `kind=4` bundle EOF, anchored к EOF последнего module.

Range `[0,total]` допустим; `<0`/`>total` → `-22`. Offset на границе принадлежит
следующему actual run; preceding module separator — отдельный byte с kind 3.
Пустой module всё равно имеет separator. EOF — не последняя source byte.

### `project_map_span(..., start, end) -> Result[ProjectSourceSpan, int]`

Half-open span `[start,end)`. Только contiguous copied bytes одного source file
преобразуются в `{node,start,end,line,column}`. Cross-file и synthetic-containing
spans → `-95`, а не clamp к произвольному файлу. Empty spans разрешены в copied
source position и bundle EOF; synthetic point не выдаётся за source span.
Invalid/reversed/out-of-range span → `-22`.

### `project_emit_mapped(fd, paths, sources, nodes, order)`

Validation и exact-size calculation выполняются до первого output write;
возвращённое число bytes сверяется с emitted bytes. Write failure может оставить
prefix на fd — для файлов нужен существующий no-clobber publication layer.
Heap-backed stdout/timed/publication drivers используют этот checked sink через
`project_heap_emit`; старый low-level `project_emit` остаётся совместимым API.

Map v1 вычисляет runs из snapshot, не создавая per-byte таблицу. Один lookup
заново валидирует граф и сканирует prefix; это корректностный API, **не обещание
быстрой массовой диагностики**. Для compiler-scale batches понадобится cached
validated/indexed plan в последующем integrated driver. Limits verifier не повышены.

## Контекст ошибок загрузки и renderer

В `project_graph` добавлен **необязательный** diagnostic tail. Caller с прежним
`state: [int;4]` получает старый результат/вывод. При `len(state)>=8` слова 4..7
заполняются как `[phase, node, anchor, candidate_length]`:

| phase | Значение |
|---|---|
| 0 | Нет контекста / успешное завершение; node=-1, anchor=0, candidate=0 |
| 1 | Entry read/open/encoding failure; имя entry передаётся renderer отдельно |
| 2 | Scanner failure: anchor — начало scan attempt, **не точная позиция ошибки** |
| 3 | Path-join failure: anchor — начало import directive; candidate не готов |
| 4 | Dependency load failure: import anchor + полный candidate path в scratch |

Context очищается в начале graph call и после успеха. Данные полезны только с
тем же partial snapshot и scratch, **до** их перезаписи, retry/free. Это не
Result с owning fields и не сохранённый pointer. Политика первой spelling/inode
identity не менялась. Invalid caller storage может вернуть ошибку без diagnostic
phase; renderer в этом случае отказывает, не выдумывает location.

[`project_source_diagnostic.gld`](../selfhost/driver/project_source_diagnostic.gld):

- `project_render_load_error(fd, entry, paths, sources, nodes, state, scratch, errno)`
  печатает primary errno, escaped entry или parent scan/import anchor; phase 4
  добавляет candidate path. Возвращает **отдельный** write errno. Он не подменяет
  primary graph errno и не заявляет exact token location при scan failure.
- `project_render_span(fd, paths, sources, nodes, order, start, end)` — compiler-facing
  renderer уже имеющегося bundle span через validated source map. Вывод:
  `source "escaped path":line:column byte start..end (byte columns)`.
  Spans через synthetic/cross-file runs и invalid context отказывают **до** вывода.
- Path escaping ASCII-only: обычные printable bytes, кроме quote/backslash,
  выводятся как есть; остальные — `\xhh`, включая UTF-8 bytes, LF и ESC. Нельзя
  внедрить дополнительные diagnostic lines или terminal controls через filename.
- Числа форматируются с поддержкой signed i64 minimum без переполнения abs.
  Каждая запись checked: `/dev/full`/invalid fd возвращают errno; write failure
  может оставить prefix записи, но не превращается в успешную полную диагностику.

[`project_bundle_diagnostic.gld`](../selfhost/driver/project_bundle_diagnostic.gld)
— отдельный native bounded CLI `entry`, не ломает legacy output contracts:

```sh
target/debug/golda build -O2 selfhost/driver/project_bundle_diagnostic.gld -o tmp_bench/project_bundle_diagnostic
tmp_bench/project_bundle_diagnostic 'project with spaces/main.gld'
```

Success: прежние source-bundle bytes на stdout, stderr пуст. Load failure:
stdout пуст, context на stderr, exit 1; usage — 64, diagnostic/emission I/O failure
— 74. Bounds: 64 nodes, 65536 path bytes, 262144 source bytes, 4096 scratch bytes.
Это отдельный bounded entrypoint, **не** скрытая замена adaptive heap driver;
adaptive multi-attempt diagnostic policy относится к integrated driver этапа 4.
Вынесенная slice-taking snapshot boundary удерживает B0 replay в прежнем budget:
первая монолитная форма CLI отклонялась на O2/O3, guards не ослаблялись.

Тест `mapped_renderer_uses_real_compiler_span_from_bundle_and_original_snapshot`
передаёт в native Golda renderer **реальный frontend diagnostic span**, полученный
временным B0 из fixture bundle с ошибкой в зависимости; independent expected
path/byte/line/column сверяются на O0–O3 normal+diagnostic. Это проверка интерфейса,
**не** утверждение, что runtime CLI уже компилирует проект или запускает B0. Сам
native CLI/renderer не вызывает никакой helper process.

## Проверка и оставшаяся работа

Добавлен временный B0 harness
[`tests/project_source_map_tests.rs`](../tests/project_source_map_tests.rs):
independent fragment-composed byte provenance, cycles, hardlinks, empty modules,
adjacent imports, Unicode/CRLF/no-final-LF, every byte + EOF и malformed tables,
contiguous/cross-fragment spans, no output on preflight failure; native O0–O3,
normal + diagnostic codegen. Это тестовая оркестрация Rust, не runtime helper.

Отрицательная матрица разбита на независимые fixtures после попадания combined
fixture в существующий bounded verifier state budget. Бюджеты не подняты и guards
не отключены. Ошибка первого independent expected output (space после `;` должен
сохраняться) исправлена в ожидаемом результате, не в scanner/emitter.

Первый исторический checkpoint (до context/renderer):

- Golda built-in suite: **14 tests × 4 tiers = 56 executions**, все PASS;
  это 11 imported tests и 3 новых source-map tests.
- Native source-map suite: **3 tests**, каждый строит O0–O3 / normal+diagnostic
  fixtures; проверяются все bytes/EOF двух графов и 11 independent negative/span
  fixtures. Свежий повтор после test-only additions — **3 passed, 0 failed**
  (194.02 s).
- Integration debug suites: **32 passed, 0 failed, 0 ignored** — loader 8,
  heap 6, publication 8, recoverable memory 10. Native tests включают large inputs,
  cleanup, no-clobber races, errno injection и отсутствие mappings/fd leaks.
- Inventory: **135 retirement rows, 37 Golda R1 assets**, `--check` PASS.

Это был targeted checkpoint, **не полная debug/release регрессия**. Предыдущие
682+682 относятся только к этапу 1. Логи — ignored `tmp_bench/source_map_*.log`
и `tmp_bench/project_input_integration.log`.
Hashes source/compiler/logs сохранены в
[checkpoint evidence](GOLDA_R1_PROJECT_INPUT_CHECKPOINT.json), явно с
`status=IN_PROGRESS` и `full_regression=false`.

Продолжение checkpoint: добавлены context и mapped diagnostic renderer, native
suite `tests/project_diagnostic_runtime_tests.rs` — **5 passed** (all-tier,
normal+diagnostic fixtures). В том числе реальный compiler-span integration,
byte-path escaping, minimum-int formatting, malformed preflight и `/dev/full`.

### Итоговая регрессия этапа 2

| Проверка | Результат |
|---|---|
| Полный debug `cargo test`, включая compile-fail doctests | **690 passed, 0 failed, 0 ignored** |
| Полный release `cargo test --release`, включая doctests | **690 passed, 0 failed, 0 ignored** |
| Новые native Rust suites | source map **3**, diagnostics **5**, оба профиля PASS |
| Golda O0–O3 source matrix | **100 records / 844 executions**, все PASS |
| Frozen baseline / CLI / capabilities / benchmark / harnesses | **287 records, 0 unexpected**, 229 source hashes |
| Retirement inventory | **136 rows / 39 Golda R1 assets**, hash checks PASS |

[Полный compact receipt](GOLDA_R1_PROJECT_INPUT_RECEIPT.json) связывает результаты
с текущими source/compiler hashes. Raw evidence — ignored
`tmp_bench/r1_project_input/{receipt.json,golda_tests.json}`. Receipt независимо
проверен `selfhost/tools/r0_verify.py`, а SHA256 всех measured sources/binaries и
Golda matrix linkage дополнительно сверены с текущим workspace. Frozen capability
expectations не менялись. Это свежий full run после context/renderer changes.

- Raw receipt SHA256: `144004df46aebe8db82287ea2703a04d127d166b167c7456b9a755070c49e65e`.
- Debug compiler SHA256: `4176454361f0f3c3cfbccb5ec2070efe7f5e2ae72ca862ee0d2d63b06dd385bf`.

Compiler source в этом продолжении не менялся: новые API/renderer/CLI написаны
на Golda. Rust additions — временный test harness, отражённый в retirement ledger.
Совпадение compiler hash с этапом 1 нормально; свежесть runtime assets проверяется
по source hashes, а не по compiler hash или дате в одиночку.

Первый полный прогон был остановлен infrastructure failure: восстановленный
локальный Rust toolchain 1.97 не содержал `rustdoc`. 686 unit/native tests прошли,
но doctests не запускались, поэтому этот прогон **не** считается successful full
regression. Сохранён в ignored `tmp_bench/r1_project_input_missing_rustdoc/`.
Установлен полный toolchain с rustdoc, проверки не отключались; свежий
полный baseline завершён, включая docs tests. Toolchains/build artifacts остаются ignored.
Checkpoint JSON выше — историческое targeted evidence,
не доказательство актуальности всех последующих изменений.

**Не входит в готовность этого runtime/API слоя:** persisted map artifact format
(согласуется с этапом 3), единый adaptive Linux compiler/build driver (этап 4),
Windows parity (этап 5), полный source→executable/self-hosting (зависит также от
R4–R7 compiler rewrite). Renderer готов принимать compiler spans, но production
Golda compiler pipeline пока не реализован и не выдаётся за реализованный.
Прежние receipts этапа 1 не подтверждают новые файлы этапа 2.
