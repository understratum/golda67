# R1 — no-clobber artifact publication

> Windows follow-up: [checked Unicode file I/O](GOLDA_R1_WINDOWS_FILE.md).
> Ниже сохранён Linux/historical increment contract; Windows имеет отдельные
> descriptor/path/error rules и пока не прошёл actual native acceptance.

> Продолжение: [R1 этап 1 — recoverable allocation / grow](GOLDA_R1_RECOVERABLE.md). Ниже — исторический контракт и результаты этого increment.

Дата: 2026-11-28. **Increment 14 реализован; R1 остаётся IN_PROGRESS.**
Продолжение [checked timing](GOLDA_R1_CLOCK.md) и
[adaptive project storage](GOLDA_R1_PROJECT_HEAP.md).

## Реализовано

Golda project driver теперь может сохранить source bundle в **новый** destination,
не прибегая к shell redirect, предварительному truncate или replace существующего
файла. Последовательность: fully load graph → exclusive stage create → emit →
close → atomic no-replace rename. Во время native запуска нет B0, Rust/Python/C
helpers или другого executable.

| Файл | Назначение |
|---|---|
| `runtime/host/linux_publication.gld` | Checked wrappers, close/publish/cleanup policy, primary + cleanup status |
| `selfhost/driver/project_publication.gld` | Heap-backed load/retry attempt и file-publication sink |
| `selfhost/driver/project_bundle_new.gld` | Native CLI `entry stage destination` |
| `tests/publication_runtime_tests.rs` | Временный B0 harness: 8 independent/native tests |
| `src/host_runtime_x86.rs` | Временная B0 syscall encoding для exclusive create / renameat2 |

Это **source artifact publication, не компиляция проекта в executable**. ELF/PE
emission и полноценный Golda compiler/build pipeline ещё впереди. Сам CLI пока
первоначально собирается B0; существующие stdout/timed bundlers сохранены.

```sh
mkdir -p tmp_bench
target/debug/golda build -O2 selfhost/driver/project_bundle_new.gld -o tmp_bench/project_bundle_new
# Stage/destination должны отсутствовать; staging directory — доверенный.
tmp_bench/project_bundle_new selfhost/r1/declarations/probe.gld \
  tmp_bench/project.stage tmp_bench/project.gld
# Повтор с тем же destination завершится -17, не заменяя project.gld.
```

Необходимы два явных пути: driver не угадывает временное имя и не удаляет чужой
stage при collision. В нормальном workflow использовать уникальный stage в
своём private directory, на том же filesystem, что и destination.

## Host primitives и совместимость

Новые prelude / `std.fs` intrinsics, только **Linux x86-64**:

### `host_create_new(path: str) -> int`

- `openat(AT_FDCWD, path, O_WRONLY|O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC, 0600)`.
- Success → fd; failure → raw `-errno`. Mode 0600 применяется с inherited umask.
- Существующий regular file, hardlink, symlink (включая dangling) или directory
  → EEXIST; existing data/inode не truncate и final symlink не follow.
- CLOEXEC относится к новому fd. Родительский fd остаётся обычным integer OS
  handle, **не** linear Golda owner; close должен выполнить caller.

### `host_rename_new(source: str, destination: str) -> int`

- `renameat2(AT_FDCWD, source, AT_FDCWD, destination, RENAME_NOREPLACE)`.
- Success →0; failure → raw `-errno`. Existing destination не перезаписывается,
  в том числе symlink, directory или hardlink к тому же inode.
- При конкуренции за одно отсутствующее имя один rename может занять его;
  остальные получают EEXIST. Нет check-then-rename userland window.
- **Нет copy/unlink/replace fallback.** EXDEV, ENOSYS и filesystem-not-supported
  остаются ошибками, а не переходом к менее сильной операции. No-replace rename
  не повторяется автоматически при неопределённой ошибке.

Для обоих primitives paths — checked byte strings: private NUL-terminated copies
не более4095 bytes, embedded NUL →-22, слишком длинный path →-36 **до lookup**.
UTF-8 не требуется; whitespace сохраняется. Intermediate components и symlink
parents разрешаются обычным OS lookup. Нет canonicalization, confinement или
sandbox guarantee. Trailing slash и invalid parent сохраняют обычные OS
semantics/errno; таблица EEXIST выше относится к обычному file-name spelling.

`host_open(path,0/1)` и `host_rename` **не меняли контракт**. В частности,
`host_open(path,2)` по-прежнему -22, а старый rename по-прежнему может replace.
Новые операции имеют отдельные имена; schema count обновлён с 180 до **182**.

Добавлены signature/arity, impure/runtime/target classification, body-derived
memory effects, scalar/no-path-loan provenance, explicit path reads в memory
replay и IRQ exclusion. Два syscall не сохраняют path views после возврата и не
выдают pointer authority вместе с fd/status. Неверные arity/types → compile error;
raw malformed SIR →E0901; unsupported targets →E0902. Pure/CTFE/IRQ вызовы
отвергаются. Existing verifier budgets/guards не ослаблены.

## Golda lifecycle и ошибки

`HostPublication { status: int, cleanup: int }` в `host_publication_finish` и
`project_publish_bundle` (внутренний attempt использует отдельное sign encoding):

- `status == 0, cleanup == 0`: publication завершена.
- `status < 0`: primary failure (load/create/write/close/rename).
- `cleanup < 0`: дополнительная ошибка удаления собственного stage после primary
  failure; primary status сохраняется. Orphan stage может остаться на диске.

`host_publication_finish(stage,destination,fd,work_status)` требует, чтобы caller
владел fd и только что созданным regular stage в **доверенном** каталоге:

1. Закрывает fd ровно один раз. Linux close(EINTR) не повторяется.
2. Work error имеет приоритет; иначе close error блокирует publication.
3. Только при отсутствии ошибок вызывает no-replace rename.
4. При ошибке пытается unlink stage, отдельно возвращая cleanup error.

При create failure эта функция **не вызывается**: существующий чужой stage не
close/unlink. Raw fd/path ownership пока является предусловием API, не доказанным
linear resource protocol. Нельзя использовать finish для произвольного чужого fd
или произвольного имени файла и считать, что runtime подтвердил владение.

Project entry point:
`project_publish_bundle(entry,stage,destination,initial,limits)`.
Capacities/policy/maxima те же, что у heap-backed stdout driver:
64 nodes /65536 paths /262144 source /4096 scratch initially;
4096 /1048576 /16777216 /65536 hard maxima. Valid policy проверяется до file access.

- При -7/-27/-36 graph retries освобождаются все шесть owners, capacity растёт
  в пределах policy, graph перечитывается. Atomic source snapshot **не обещан**.
- **Никакого stage create до полностью загруженного graph.** Если entry или
  dependency отсутствуют и их spelling совпадает со stage, driver возвращает
  load error, а не начинает читать собственный временный файл как source.
- После загрузки create/emit/close/rename errors терминальны, не graph retries.
  Ordinary returned failures возвращают heap mappings и fd; cleanup error
  явно виден. Descriptor views не переживают free/retry.
- Normalized Linux errno domain и sign-separated graph/publication status
  применены до освобождения owners, как в increment12. Отдельный cleanup errno
  также нормализуется; pointer/length payload не выдаётся за clean integer.
- Sink-specific allocation/retry entry points сейчас отдельные: graph/scanner и
  emitter общие, но owners должны оставаться в локальном lifetime scope.
  Shared growable owner/container abstraction остаётся работой R2, не скрыта
  через escaped views или nested-owner capability, которую B0 ещё не доказал.
- CLI argc !=4 →64; success →0, stdout/stderr пусты. Failure →1, primary errno
  на stderr. Если cleanup тоже failed — отдельные label/errno. Source в stdout
  этот CLI **никогда** не пишет.

## Ограничения atomicity и безопасности

Atomicity относится к **directory entry publication**, не к durability.
`fsync` file/directory отсутствуют; crash/power loss durability не заявляется.
Signals, fail-stop allocator/free error или crash могут оставить stage или уже
committed destination, даже если caller не увидел exit0. Allocation OOM остаётся
fail-stop103, не recoverable Result. Allocation происходит до stage create;
освобождение owners — после publication attempt.

Exclusive create и no-replace destination защищают от collisions/clobber, но
**не дают hostile-directory race protection**: другой writer с правом менять
staging directory может подменить/убрать stage name между syscalls. Произвольные
mutations parent directories также вне контракта. Helper не pin-ит имена через
trusted dirfd и не реализует fd-based publication. Использовать private trusted
staging directory; ошибки cleanup не скрываются. Predictable staging name сам
по себе не является ни атакой, ни обещанием безопасности в чужом каталоге.

## Независимые проверки

Новая suite — **8 tests**, native execution на **O0/O1/O2/O3**, в том числе
normal/diagnostic emitters:

- Existing regular/hardlink/symlink/dangling/directory collisions: EEXIST,
  original contents unchanged. Fresh fd проверяется через `/proc/PID/fdinfo` на
  CLOEXEC; file mode не имеет group/other или owner-execute permissions.
- Path bytes сначала копируются в heap byte view; syscall возвращает fd;
  owner path storage освобождается **до** использования fd. Нет fictitious
  path loan у handle. Проверены UTF-8/пробелы и non-UTF8 rename destination.
- Atomic no-replace race: **8 одновременных Golda processes** на каждый tier/mode,
  stdin barrier перед rename. Exactly one winner; destination равен payload
  победителя, все losers сохраняют свои source files. EEXIST проверен также
  для old==new и hardlink aliases. Старый replace rename проверен отдельно.
- 71-file project >262144 bytes: load capacity growth, byte-for-byte independent
  expected output file; existing destination/root source не заменяются,
  existing stage не удаляется. Missing entry/dependency, совпадающие со stage,
  не создают файл. Invalid destination parent возвращает ошибку с cleanup.
- Test-only emitted-image fault injection отдельно вызывает write ENOSYS,
  renameat2 ENOSYS и unlink ENOSYS. Никакого успешного результата или fallback;
  первые две ошибки убирают stage, cleanup failure сохраняет primary -17 и
  дополнительно -38, оставляя complete stage для восстановления.
  Close-invalid-fd failure блокирует rename и убирает собственный stage.
- 32 success/collision/missing цикла на каждый tier/mode в одном процессе:
  **768 project-publication calls**. Точные суммы `/proc/PID/maps` и fd counts
  одинаковы между handshake points до/после; stage/destination удалены.
- Signature/purity/CTFE/IRQ/target negatives, structurally valid SIR перед
  arity/type mutations. Tree/VM/memory oracles →**Unsupported**, не agreement.

Это не полный filesystem/kernel matrix; EXDEV/ENOSYS semantics остаются raw host
contract, не обязательством поддержать публикацию на любом filesystem. Native
ENOSYS path проверен injection; cross-filesystem fallback не добавлялся.

## Fresh regression

| Проверка | Результат |
|---|---|
| Cargo debug | **672 passed**, 0 failed, 0 ignored |
| Cargo release | **672 passed**, 0 failed, 0 ignored |
| Новая publication suite | **8/8**, входит в оба профиля |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **221 source hashes**, stable_sources=true |
| Golda runtime/project matrix | **64 source/tier records, 320 successful executions** |
| Уникальные Golda test blocks | **32**: 128 tier executions + 192 импортированных повтора |
| Inventory | **132 retirement rows / 35 R1 Golda assets** |

Первый full release прогон остановился в старом allocator test **до** reclamation
assertion: direct child spawn вернул sandbox `ETXTBSY`. В этом launcher добавлен
такой же bounded retry **только errno26**, какой уже был в остальных native
execution helpers. Memory assertions/counts не ослаблены. Allocator release
suite затем прошла 5/5, inventory обновлён и **весь** baseline запущен заново.
Failed-attempt evidence сохранено в ignored `tmp_bench/r1_publication_first_attempt/`.
Финальный receipt выше относится к новому полному прогону, не к склейке результатов.

`r0_verify.py` прошёл. Независимо сверены current source/compiler bytes,
raw→compact receipt SHA256 и source/compiler linkage Golda matrix с baseline.
11 receipt-harness и 3 benchmark-harness tests также прошли. Frozen R0/R1
capability expectations и verifier budgets не менялись.
Debug compiler SHA256:
`12fa4f3ceb256183076d1c514ad1d56de12571197930ac308f94f578008a563f`.
Raw receipt SHA256:
`3416217afe20a38efe9126a59786af1c89103c1f274505bed9815ce33f71ae13`.

Компактный receipt:
[GOLDA_R1_PUBLICATION_RECEIPT.json](GOLDA_R1_PUBLICATION_RECEIPT.json).
Raw evidence (ignored): `tmp_bench/r1_publication/receipt.json`,
`tmp_bench/r1_publication/golda_tests.json`, `tmp_bench/r1_publication_regression.log`.
Runner timestamp `created_utc` отражает реальный clock sandbox, расходящийся с
датой задачи выше; freshness установлена по hashes/stable_sources, не timestamp.

Отдельный fresh smoke: Golda publication declarations project → **отдельный B0
compile** опубликованного source → native execution, все три exit0.
`tmp_bench/r1_publication/pipeline_smoke.json` сохраняет source/binary hashes.
Это проверка consumer compatibility, **не** Golda executable compiler.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_publication \
  --summary docs/GOLDA_R1_PUBLICATION_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_publication/receipt.json
for tier in 0 1 2 3; do
  target/debug/golda test -O$tier runtime/host/linux_publication.gld
  target/debug/golda test -O$tier selfhost/driver/project_bundle_new.gld
done
```

Размер B0: **68 Rust compiler files / 69129 physical lines**, **39 Rust test
files / 10989 lines**. Это coverage/size ledger, не процент rewrite. Native
encoding/contracts, Rust tests и Python tooling подлежат соответствующим
Golda port/retirement gates; новый Golda runtime/driver сохраняется.

## Remaining R1

Полный acceptance остаётся в [rewrite plan](GOLDA_FULL_REWRITE_PLAN.md):
самостоятельный executable-producing Golda compiler/build driver, Windows host
parity и recoverable allocator OOM ещё не завершены. Это не self-hosting и не
завершение compiler format/backend phases R7.
