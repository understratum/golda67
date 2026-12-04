# R1 — adaptive heap-backed Golda project storage

> Продолжение: [R1 этап 1 — recoverable allocation / grow](GOLDA_R1_RECOVERABLE.md). Ниже — исторический контракт и результаты этого increment.

Дата: 2026-11-28. **Increment 12 реализован; R1 остаётся IN_PROGRESS.**
Продолжение [native project loader](GOLDA_R1_PROJECT_LOADER.md).

Этот receipt исторический: новая cumulative regression и checked timing API
приведены в [increment 13](GOLDA_R1_CLOCK.md). Heap-backed CLI сохранён.

## Реализовано

`selfhost/driver/project_bundle_heap.gld` — самостоятельный native source bundler:
во время работы он не запускает B0, Rust, Python, shell или другой executable.
B0 нужен для первоначальной сборки инструмента, а не для загрузки проекта.

Новый Golda driver выделяет шесть `OwnedBuf`: paths, sources, nodes, DFS stack,
postorder и path scratch. При исчерпании ёмкости он освобождает **все** buffers,
увеличивает соответствующий размер и заново загружает graph с entry file.
Это allocate/free/reload, **не in-place resize** и не сохранение заимствованных
views через realloc. FD каждого файла закрывается внутри существующего loader.

| Файл | Назначение |
|---|---|
| `selfhost/driver/project_heap.gld` | Allocation attempt, single cleanup point, capped retry policy |
| `selfhost/driver/project_bundle_heap.gld` | Native adaptive CLI |
| `selfhost/driver/project_diagnostic.gld` | Общий signed errno formatter, выделенный из bounded CLI |
| `tests/project_heap_runtime_tests.rs` | Временный B0 harness: 6 tests, native all-tier и independent OS checks |

Существующий `project_bundle.gld` сохранён как bounded CLI; его storage limits
и формат diagnostics не изменены. Scanner, graph traversal, import policy,
source validation и emission переиспользуются без изменений.

```sh
mkdir -p tmp_bench
target/debug/golda build -O2 selfhost/driver/project_bundle_heap.gld -o tmp_bench/project_bundle_heap
# Следующий процесс — только native Golda loader, без helper subprocess:
tmp_bench/project_bundle_heap selfhost/r1/declarations/probe.gld > tmp_bench/project.gld
# Это отдельный, пока ещё B0 compiler step:
target/debug/golda run -O2 tmp_bench/project.gld
```

Не redirect stdout в один из source files: redirect открывается до запуска CLI.
Для общих bundles B0 source API остаётся предпочтительным последующим шагом:
старый file-import bundler B0 имеет отдельную, более узкую import grammar.

## Контракт ёмкостей и ошибок

`project_bundle_heap(entry, fd, initial, limits) -> Result[int,int]` принимает
два массива/views длиной **4**: `[nodes, path_bytes, source_bytes, scratch_bytes]`.
`Ok(0)` — завершение emission, **не число записанных bytes**; `Err(-errno)` — ошибка.
Все initial capacities положительны и не больше inclusive limits.
Неверная policy возвращает `-22` **до file access/allocation**.

| Storage | Initial CLI | Hard maximum / default CLI limit |
|---|---:|---:|
| Nodes | 64 | 4096 |
| Cached path bytes | 65536 | 1048576 (1 MiB) |
| Cached source bytes | 262144 | 16777216 (16 MiB) |
| Scratch bytes | 4096 | 65536 |

- Graph `-7`: удвоить nodes (и связанные nodes×8 / stack / order allocations).
- Graph `-27`: удвоить source capacity.
- Graph `-36`: удвоить **и paths, и scratch**, если хотя бы один ещё может расти.
  Graph/OS используют один errno для path cache, scratch и реального
  `ENAMETOOLONG`. Это не точная диагностика места exhaustion: невозможный OS path
  тоже может вызвать бесполезные, но ограниченные повторные чтения.
- Рост — `min(current * 2, limit)`. Policy hard ceilings исключают int overflow.
  Каждая повторная попытка строго увеличивает хотя бы одну capacity;
  retry loop конечен даже при меняющейся файловой системе.
- Ошибки остальных классов, в том числе missing/invalid UTF-8/NUL/bare import,
  терминальны. После достижения нужного limit возвращается исходный errno.
- **Никаких stdout/source bytes до завершения graph load.** Неуспешные load
  attempts не публикуют усечённый bundle. После начала emission ошибок retry
  больше нет: частичный output при I/O failure допустим и не откатывается.
- Внутренний scalar attempt protocol: отрицательный graph errno, положительный
  emission errno, ноль success. Он не позволяет принять ошибку записи за повод
  повторить emission и продублировать уже записанный prefix.
- CLI: argc != 2 → 64; error → signed errno на stderr и exit 1; success → 0.

**Memory accounting:** B0 `buf_slice` требует один выделенный qword на lane,
в том числе для packed `u8` view. Поэтому logical byte capacities стоят **8×**
памяти. Payload ceiling шести owners:
`8 * (paths + sources + scratch + 10 * nodes)` — около **136.81 MiB** при
максимальной policy, плюс headers/page rounding и обычные runtime/stack данные.
Старый и новый наборы owners одновременно не удерживаются между attempts.
Лимиты — не обещание успешной allocation: allocator OOM по-прежнему
**fail-stop exit 103**, не recoverable `Result`. Ранее выделенные mappings в этом
случае забирает OS при завершении процесса.

## B0 contracts без ослабления verifier

Новые Rust compiler/runtime primitives не добавлялись; verifier budgets,
loan/descriptor rules и frozen capability expectations не изменены.
Используются существующие typed `buf_slice` views и `free_buf`.

B0 консервативно сохраняет observer loans в некоторых scalar Result payloads.
Completed order передаётся read-only subview, а не отдельным count с may-origin
facts в impure Result call. Перед освобождением owners статус нормализуется по
конечному Linux errno domain `[-4095,4095]`: loop выбирает свежий integer counter,
а не возвращает borrowed scalar payload. Zero сохраняется; значение вне domain
становится `-5`. Эта нормализация предназначена только для **errno**, не для
произвольного pointer/length, не создаёт address authority и не хранит старый view.
У функции attempt один cleanup point после allocations; каждый из шести owners
освобождается в success, load-error и output-error paths.

## Проверки и границы утверждений

Новый suite исполняет native ELF на **O0/O1/O2/O3**, в том числе diagnostic emitter:

- 71-file project с source >262144 bytes: рост nodes и sources, byte-for-byte
  independent expected stream, повторяемый output и executable, отдельно
  скомпилированный через B0 **source API**, без повторного Rust file bundling.
- Late missing dependency после большой уже загруженной части graph: stdout пуст.
- 400 уникальных файлов с длинными путями: aggregate path cache >65536 bytes;
  UTF-8/space directory, non-UTF8 root argv, symlink alias и cycle dedup.
- Tiny initial capacities принудительно вызывают retries, включая scratch.
  Configured boundaries: 4 nodes помещаются / 5 → `-7`;
  256 source bytes помещаются / 257 → `-27`; path/scratch limits → `-36`.
  Invalid/oversized policy → `-22`; полная hard-ceiling policy принимается.
  Это **не** полный runtime sweep всех hard maxima.
- Missing, invalid UTF-8, NUL, bare import, directory, OS overlong path;
  argc64, bad output fd `-9`, `/dev/full` `-28`. Load failure stdout пуст.
- 32 цикла × 6 success/error вызовов × 4 tiers × 2 emitter modes в
  долгоживущих Golda-процессах. Между handshake points сравниваются `/proc/PID/maps`
  (сумма mapped bytes) и `/proc/PID/fd`: exact equality до/после. Success проходит
  несколько source/path/scratch retries; ошибки включают missing, encoding,
  exhausted scratch/source и emission. Это OS reclamation check, не просто
  освобождение при выходе процесса и не обещание адресного reuse.
- Positive live heap byte-view fixture и negatives use-after-free,
  free/new-owner/stale-view, readonly store; unsupported native targets → E0902.

## Fresh regression receipt

| Проверка | Результат |
|---|---|
| Cargo debug | **656 passed**, 0 failed, 0 ignored |
| Cargo release | **656 passed**, 0 failed, 0 ignored |
| Новый native heap-driver suite | **6/6**, входит в оба профиля |
| Старый project-loader suite | **8/8**, входит в оба профиля |
| Golda runtime/project matrix | **48 source/tier records, 188 successful test executions** |
| Уникальные Golda test blocks | **27**: 108 tier executions + 80 импортированных повторов |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **213 source hashes**, stable_sources=true, сверены с current bytes |
| Inventory | **130 retirement rows / 29 R1 Golda assets** |

Сверены current source/compiler bytes, raw→compact receipt SHA256 и linkage
Golda matrix с baseline. B0 compiler не менялся; debug SHA256:
`1c4500a1219e039e5522999ebc19532a5200118b3ed221fcafe21e847032edcb`.
Frozen capability expectations не обновлялись для обхода failures.
11 receipt-harness и 3 benchmark-harness tests также прошли в полном runner.

Компактный receipt: [GOLDA_R1_PROJECT_HEAP_RECEIPT.json](GOLDA_R1_PROJECT_HEAP_RECEIPT.json).
Raw evidence (ignored): `tmp_bench/r1_project_heap/receipt.json`,
`tmp_bench/r1_project_heap/golda_tests.json`,
`tmp_bench/r1_project_heap_regression.log`.
Raw receipt SHA256:
`e765e61355b23360c2ca0a86db5137225eb89c797797874950d9e52fba10ab97`.
Runner сохраняет реальный clock sandbox в `created_utc`; он расходится с датой
задачи выше. Timestamp не использовался как доказательство freshness: для этого
проверены source/compiler SHA256 и stable_sources.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_project_heap \
  --summary docs/GOLDA_R1_PROJECT_HEAP_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_project_heap/receipt.json
for tier in 0 1 2 3; do
  target/debug/golda test -O$tier selfhost/driver/project_bundle_heap.gld
done
```

Размер B0: 68 Rust compiler modules / 69090 physical lines, 37 Rust test files /
10733 lines. Это inventory, **не процент rewrite**. Python orchestration и Rust
native tests остаются временными до соответствующих retirement gates.

## Что остаётся открытым

Это **не** executable-producing Golda compiler/build driver и не self-hosting.
Загрузка проекта всё ещё даёт flat source stream без source map/module scopes;
следующие compiler phases выполняются B0. OS/file race policy прежняя:
**каждый retry заново читает файлы, атомарного snapshot нет**. Нет incremental
cache, гарантии неизменности файлов, confinement, recoverable allocator OOM,
Windows host parity или поддержки больших проектов без explicit maxima.
Полный acceptance остаётся в [rewrite plan](GOLDA_FULL_REWRITE_PLAN.md).
