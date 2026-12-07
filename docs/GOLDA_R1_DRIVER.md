# R1 этап 4 — интегрированный Linux project/artifact driver

Дата: 2026-11-28. **Этап 4 реализован и проверен как Linux x86-64 runtime orchestration driver.
Полный R1 — IN_PROGRESS.**
Продолжение [этапа 3: binary/executable artifacts](GOLDA_R1_ARTIFACT.md).

## Назначение и граница

Один native Golda driver соединяет:

1. Явный entry → adaptive allocate/load/free/reload multi-file project.
2. Успешно загруженный snapshot → source bundle и persisted source map.
3. **Явно предоставленный готовый executable** → streaming copy, chmod,
   no-clobber publication.
4. Запуск опубликованного executable → file-backed stdout/stderr capture,
   raw wait status, exit/signal classification.

**Source → executable compiler здесь не реализован.** `run-ready` намеренно
назван не `build`/`compile`: ready executable не выводится из source bundle,
не проверяется на соответствие source и не связывается с ним подписью/hash.
Проект и ready executable — два независимых явных входа. Тест намеренно передаёт
source, не являющийся программой child, и отдельно проверяет ENOEXEC, чтобы не
подменять source compilation копированием файла.

Это интеграция Linux R1 runtime path, не готовый self-hosted compiler/build
pipeline. Frontend/IR/codegen перенос остаётся R4–R7, Windows parity — следующий
этап, итоговый cross-platform acceptance R1 ещё открыт.

## Реализация на Golda

| Файл | Ответственность |
|---|---|
| [`project_driver_snapshot.gld`](../selfhost/driver/project_driver_snapshot.gld) | Единая adaptive memory policy, snapshot, bundle+map publication, source/load diagnostics |
| [`project_driver_run.gld`](../selfhost/driver/project_driver_run.gld) | Ready executable publication, exclusive captures, exec/wait и close/cleanup status |
| [`project_driver.gld`](../selfhost/driver/project_driver.gld) | CLI, packed child argv, checked status stream и exit classification |

Использованы API этапов 1–3. В production path нет shell, compiler subprocess,
Rust/Python/C helper или временных B0 test binaries. Rust compiler source не
менялся; Rust/Python остаются только в явно временной проверочной инфраструктуре.

## CLI contract v1

```text
project-driver snapshot ENTRY BUNDLE_STAGE BUNDLE MAP_STAGE MAP
project-driver run-ready ENTRY READY_EXEC BUNDLE_STAGE BUNDLE MAP_STAGE MAP EXEC_STAGE EXEC STDOUT STDERR [CHILD_ARG ...]
```

Пример ручного использования (stage parent должен быть private/trusted):

```sh
golda build -O2 selfhost/driver/project_driver.gld -o project-driver
./project-driver snapshot 'project/main.gld' private/bundle.stage bundle.gld private/map.stage source.map
./project-driver run-ready 'project/main.gld' ready-program private/b2.stage bundle2.gld private/m2.stage source2.map private/e.stage program stdout.bin stderr.bin 'argument with spaces' ''
```

Все имена output/stage задаются явно, никаких implicit cwd/temp naming, extension
inference, PATH search или shell parsing. Для повторного запуска нужны новые
output names либо явное удаление принадлежащих caller старых файлов.

- `snapshot`: ровно 5 path arguments после mode.
- `run-ready`: 10 path arguments после mode; остальные — child arguments.
- Child argv[0] = опубликованный EXEC path. Пустые arguments и пробелы сохраняются.
  Packed argv ≤65536 bytes, ≤4096 entries вместе с argv[0]. CLI проверяет эти
  пределы до loading/publication. Неверные mode/argc/argv → exit 64.
- stdin child = `/dev/null`, environment пустой, cwd inherited. Driver запускает
  именно EXEC path, не READY_EXEC и не source. Child stdout/stderr идут только
  в capture files, driver stdout не содержит payload.
- Child запускается синхронно, file-backed streams не блокируются из-за
  переполнения pipe buffer. **Нет timeout, sandbox, quota на capture size или
  ограничения работы child.** Входной executable должен быть доверенным.

## Snapshot и adaptive policy

CLI capacities `[nodes, path bytes, source bytes, scratch bytes]`:

```text
initial = [64, 65536, 262144, 4096]
limits  = [4096, 1048576, 16777216, 65536]
```

API `project_driver_snapshot` принимает caller policy в этих пределах и report
slice длиной ≥5. Validation precedes allocation/I/O; слишком короткий report
возвращает `-22` без mutation. Borrowed policy/report views должны быть disjoint.

Каждый retry освобождает все предыдущие owners и загружает проект с entry заново.
Увеличиваются только capacities, соответствующие load errors `-7`, `-27`, `-36`;
лимиты inclusive, doubling capped. Allocation failure не повторяется бесконечно:
ошибка возвращается после освобождения частично выделенных owners. По B0 contract
byte lanes в OwnedBuf занимают по word (8 bytes), не один физический byte.

До успешного graph load **ни один stage не создаётся**. Missing entry/import,
включая имя entry, совпадающее со stage, не может случайно стать readable input.
Перед emission snapshot проверяется source-map validator.

Bundle и map используют **одни и те же in-memory paths/sources/nodes/order**;
между их записью project files не перечитываются. Но loader не обещает atomic
filesystem snapshot при внешних изменениях. Последовательность публикации:
**bundle → map → executable → captures → child**. Ошибка output никогда не
интерпретируется как причина увеличить capacity/reload.

Terminal load error рендерится до освобождения snapshot, с escaped path,
import/scan anchor и candidate там, где они доступны. Промежуточные capacity
retries не засоряют stderr. Ошибка renderer сохраняется отдельно от primary
load error; allocation/output errors получают общий checked status record.

## No-clobber, cleanup и частичная готовность

Bundle/map/executable используют exclusive stage + no-replace rename. Как и в
этапе 3, нет hostile-directory race protection, fsync/crash durability или
multi-file atomic commit. Stage parent — private/trusted; rename должен быть
возможен в пределах filesystem. Existing paths/symlinks не заменяются.

Captures используют **exclusive create**, не create/truncate из старого
`host_run_to_files`. Если второй create не удался, driver закрывает descriptors
и удаляет только первый capture, созданный этим вызовом. Existing stdout/stderr
и symlink targets остаются нетронутыми; одинаковые capture names дают collision.
После создания обоих captures они сохраняются даже при exec/close error, чтобы
caller мог исследовать результат; bit8 в report отмечает этот факт.

Уже опубликованные bundle/map/executable **не удаляются при последующей ошибке**:
иначе driver мог бы скрыть partial completion или удалить не принадлежащий ему
путь после race. Caller получает completed mask, а не ложное обещание rollback
всего набора. Failed stage удаляется только стандартным publication cleanup;
secondary unlink error может оставить stage/capture и сообщается отдельно.

Все открытые fd закрываются ровно один раз на каждой ветке, без retry close(EINTR).
Close failures не объявляются успешной reclamation. Среди secondary cleanup
errors сохраняется первый close либо unlink с приоритетом unlink, в зависимости
от завершавшейся операции. Из этапа 3 наследуется точный `HostPublication` contract.

## Result/report protocol

API возвращает `0` или отрицательный host/graph errno. Неотрицательный raw wait
status хранится **отдельно** от errno в initialized report:

| Индекс | Поле |
|---|---|
| 0 | phase: 1 policy, 2 allocate, 3 load, 4 bundle, 5 map, 6 executable, 7 capture setup/close, 8 exec/wait, 9 complete |
| 1 | secondary cleanup errno, 0 если отсутствует |
| 2 | source/load diagnostic errno, 0 если отсутствует |
| 3 | completed bits: 1 bundle, 2 map, 4 executable, 8 оба captures созданы, 16 child termination получен |
| 4 | raw Linux wait status; -1 если не получен |

`project_driver_run_ready` принимает report успешного snapshot (`phase=9`,
`completed=3`, `wait=-1`) и дополняет его. Low-level attempt/capture helpers имеют
preconditions вызывающих функций, не отдельный untrusted wire protocol. Внутри
snapshot scalar observer payloads переводятся в свежие константы finite Linux
errno domain перед освобождением owners и записью в caller report; compiler
lifetime guards не ослаблялись.

CLI всегда пытается записать на stderr checked ASCII record:

```text
driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait 9472
```

Это успешная orchestration с **child exit 37**, не errno 9472.

- exit 0: успешный snapshot либо child exit 0;
- child exited: точный child exit 0..255;
- child signaled: 128 + signal;
- exit 1 + `status < 0`: driver/host error (отличается от child exit 1 с status 0);
- exit 64: usage/argv error до работы;
- exit 74: финальный status stream не удалось вывести; операции уже могли
  завершиться, filesystem/child effects при этом не откатываются.

Неуспешный exec (например ENOEXEC) даёт отрицательный status, phase8 и wait=-1;
реальный child signal даёт status0, completed31 и raw wait с signal bits.
После успешного wait последующий close error сохраняет raw wait/completed16,
но возвращает errno и phase7, не затирает результат child.

## Проверка

Новый временный B0 harness:
[`tests/project_driver_runtime_tests.rs`](../tests/project_driver_runtime_tests.rs).
**10 targeted tests PASS**. Native consumers проверяются O0–O3, normal и diagnostic
codegen (8 вариантов каждого consumer):

- 71-node / >262144-byte проект: переход начальных node/source capacities,
  independent byte-exact bundle oracle и независимый GLDMAP1 reader проверяют
  все original source/path records, node indices, postorder и bundle size.
- Полный run-ready: child получает empty env, EOF stdin, space/empty args;
  stdout и stderr по **81920 binary bytes** каждый, точное сравнение всех bytes,
  exit37/raw9472; published executable byte-identical READY_EXEC и mode0700.
- Коллизии на bundle/map/executable/stdout/stderr, capture name alias и symlink:
  primary errno, phase, completed prefix, сохранение existing bytes и очистка
  только принадлежащего driver незавершённого stage/capture.
- Missing entry/import с escaped newline path и import candidate; ни одного
  stage до успешного load. Unknown mode/argc → usage.
- Missing ready executable → phase6/completed3; arbitrary non-ELF bytes →
  ENOEXEC/phase8/completed15. Эти тесты явно не позволяют считать bundling
  или chmod source compilation.
- mmap fault на каждом из шести allocation positions: независимый ptrace tracer
  подтверждает N mmap / N-1 munmap и отсутствие artifacts.
- Реальный **24 MiB RLIMIT_AS**, project >3 MiB: recoverable `-12`, без injection,
  без artifacts и без изменения memory/compiler policy.
- 16 повторений full snapshot+copy+child+capture, terminal capacity failure и
  missing-input failure в одном процессе: `/proc/PID/maps` и fd count до/после
  равны. Renderer с fd=-1 сообщает secondary `-9`, не скрывает primary error.
- Rename и cleanup fault injection: primary/secondary errno разделены,
  completed prefix корректен, existing destination не повреждается.
- Реальный SIGILL child: status0 + signal wait result, CLI exit132;
  cross-target Windows/AArch64/RISC-V host consumer fail closed с E0902.

Свежая полная регрессия завершена успешно:

| Проверка | Результат |
|---|---|
| Cargo debug, включая compile-fail doctests | **709 passed, 0 failed, 0 ignored** |
| Cargo release, включая compile-fail doctests | **709 passed, 0 failed, 0 ignored** |
| Golda O0–O3 matrix | **128 records / 32 entrypoints / 1304 test executions, PASS** |
| Baseline/capabilities/targets/examples/tooling/benchmark | **287 records, 0 failed** |
| Independent receipt structure/freshness | **PASS, 239 source hashes** |
| Inventory | **138 rows / 47 Golda assets; all asset hashes verified** |

Compact receipt: [GOLDA_R1_DRIVER_RECEIPT.json](GOLDA_R1_DRIVER_RECEIPT.json),
раздел `stage4_evidence`. Raw evidence (ignored build artifacts):
`tmp_bench/r1_driver/{receipt.json,debug-test.json,release-test.json,golda_tests.json}`.
Логи: `tmp_bench/r1_driver_regression.log`, `tmp_bench/r1_driver_golda_tests.log`.
Receipt этапа 3 — исторический, не доказательство новых driver modules.

- Raw receipt SHA-256: `3983c453fcb6f11f3583257f8ab455c79c5cb4a9fddf661f8390daf146231f78`.
- Golda matrix SHA-256: `9367a23f329329134d810f4b96271ac9744f9579f6b0165c31150567eb58b548`.
- Debug B0 compiler SHA-256: `4176454361f0f3c3cfbccb5ec2070efe7f5e2ae72ca862ee0d2d63b06dd385bf`.

Debug/release compiler binaries byte-identical этапу 3; все `src/` source hashes
также сверены с ним. Ни один тест не отключён, full toolchain включает rustdoc.
Все новые source hashes отражены в обновлённом inventory и свежем receipt.

## Воспроизведение

Нужен полный Rust B0 toolchain с rustdoc; temporary verification only:

```sh
RUSTFLAGS='-C linker=cc -C linker-features=-lld' RUST_MIN_STACK=16777216 \
python3 selfhost/tools/r0_baseline.py \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_driver \
  --summary docs/GOLDA_R1_DRIVER_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_driver/receipt.json
cargo test --test project_driver_runtime_tests
```

Golda matrix: `golda test -O0`…`-O3` для всех top-level-test modules в
`runtime/host`, `selfhost/driver`, `selfhost/r1/declarations`, плюс
`project_bundle`, `project_bundle_heap`, `project_bundle_timed`,
`project_bundle_new`, `project_bundle_diagnostic`, `artifact_copy`, `project_driver`.
Raw records содержат точные argv/stdout/stderr/source hashes.

## Что остаётся

Windows native parity, интегрированный cross-platform acceptance и дальнейший
перенос compiler/tooling. Persisted map reader этапа 3 остаётся library API:
в этом driver интегрировано **создание** map из live snapshot, но нет отдельного
CLI для загрузки map и разбора compiler diagnostic protocol. Нет произвольного
external compiler adapter, output/source binding, timeout/capture quotas или
multi-file transaction. Это не скрытые production helpers и не объявленные
реализованными возможности.
