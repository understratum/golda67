# R1 — checked monotonic / boottime timing

Дата: 2026-11-28. **Increment 13 реализован; R1 остаётся IN_PROGRESS.**
Продолжение [adaptive project storage](GOLDA_R1_PROJECT_HEAP.md).

Исторический receipt increment13 сохранён. Новая cumulative regression —
[no-clobber artifact publication, increment14](GOLDA_R1_PUBLICATION.md).

## Что добавлено

Golda driver может измерять время через checked Linux clock boundary без libc,
vDSO wrapper, Rust/Python/C runtime helper или дочернего процесса.

| Файл | Назначение |
|---|---|
| `runtime/host/clock_decode.gld` | Timespec byte decoder, overflow-safe ns conversion, checked elapsed |
| `runtime/host/linux_clock.gld` | `HostClock` и `host_clock_now` с `Result` |
| `selfhost/driver/project_bundle_timed.gld` | Adaptive native bundler с elapsed ns отдельно на stderr |
| `tests/clock_runtime_tests.rs` | Временный B0 independent/native harness, 8 tests |
| `src/host_runtime_x86.rs` | Временная B0 syscall encoding; подлежит переносу в Golda backend/runtime |

Новый timed bundler сохраняет source stdout существующего heap-backed driver.
На success stderr содержит две строки: `project elapsed ns` и десятичное число.
Измерение включает graph retries и emission, но **не B0 build, parse/typecheck или
компиляцию полученного bundle**. Это не обещание скорости, deadline или timeout.

```sh
mkdir -p tmp_bench
target/debug/golda build -O2 selfhost/driver/project_bundle_timed.gld -o tmp_bench/project_bundle_timed
# Самостоятельный Golda process; B0 на этом шаге не запускается:
tmp_bench/project_bundle_timed selfhost/r1/declarations/probe.gld > tmp_bench/project.gld
```

## Raw host contract

`host_clock_read(clock_id: int, storage: &mut [u8]) -> int` доступен в prelude и
как intrinsic `std.time.host_clock_read`. Native implementation — только
**Linux x86-64**. Сигнатура, arity, impure classification, byte mutability,
initialization/descriptor contracts, target seal и IRQ exclusion добавлены в B0.

- Допустимы **0 / CLOCK_REALTIME**, **1 / CLOCK_MONOTONIC** и **7 / CLOCK_BOOTTIME**.
  Process/thread CPU clocks, negative, unknown и wide/truncating ids
  возвращают **-22 до syscall**. Это намеренная ограниченная policy.
- Storage должен быть **полностью initialized mutable u8 slice**, длина ≥16.
  Short slice → **-22**, без записи. `&[u8]`, `&mut [int]` и другие lane types
  не получают write authority через этот intrinsic.
- `clock_gettime` (Linux x86-64 syscall 228) пишет в **private 16-byte timespec**.
  Только при status 0 копируются первые 16 bytes в caller storage.
  Bytes после offset 16 не меняются. При syscall error buffer не публикуется,
  private uninitialized bytes не читаются, возвращается raw **-errno**.
  EINTR повторяется. Нет чтения или записи через переданный path/string.
- Success → **16**, не timestamp. Record: signed little-endian int64 seconds
  по offset 0, signed int64 nanoseconds по offset 8, Linux x86-64 timespec ABI.
  Это не универсальный serialized clock format.
- Верификатор требует initialization **до** вызова; ни success, ни partial/error
  не создают initialization grant. На write caller object не должен быть frozen.
  Raw status не заимствует output buffer, не создаёт pointer/length provenance.
- Intrinsic impure, не CTFE operation, запрещён в `pure fn` и `irq_safe fn`.
  Unsupported targets → **E0902**, не успешный stub/нулевой timestamp.

## Golda API и numeric domain

`HostClock::{Monotonic, Boottime}` выбирает clock policy:

- **Monotonic** не считает suspended time. Не wall time и не CPU cycles.
- **Boottime** включает suspended time. Не wall time и не Unix epoch.
- Epoch обоих clocks unspecified; нельзя смешивать разные clocks, процессы в
  разных time namespaces или timestamp с wall-clock значением.

`host_clock_now(clock) -> Result[int,int]` выделяет initialized local 16-byte
buffer, вызывает boundary и передаёт record в Golda decoder.

`host_clock_combine(seconds, nanoseconds)` и `host_clock_decode(bytes, used)`:

- Used ровно16, storage≥16; seconds≥0 и `0 <= nanoseconds < 1_000_000_000`.
  Неверный record/domain → **-22**.
- Timestamp должен помещаться в nonnegative signed int64 ns. Maximum:
  `9223372036 seconds + 854775807 ns == 9223372036854775807`.
  Большее значение → **-75 / EOVERFLOW** **до multiplication/addition**.
- `host_clock_elapsed(start,end)` требует `0 <= start <= end`; иначе -22.
  Разность не может overflow в этом domain. Равные samples дают **0**:
  strict increase/resolution 1 ns не обещаются.
- Decoder/conversion — обычный Golda code, PE compilation проверена отдельно.
  Это **не Windows clock implementation**.

Timed CLI сначала получает start sample; при ошибке source load не начинается.
После успешной загрузки/emission берётся end sample. Ошибка второго sample или
elapsed conversion даёт exit1 и stderr diagnostics, но уже опубликованный source
не откатывается. Load/output ошибки также exit1, без success timing footer.
Usage error →64. Diagnostic output сам по себе остаётся best effort.

## Совместимость и границы

Старый `clock_ns()` **не заменён**: test harness/существующие приложения сохраняют
прежний ABI и поведение. Его Linux path не проверяет clock_gettime status перед
чтением private stack record; Windows path предполагает фиксированный QPC scale.
Новый R1 API не наследует эти предположения. Это не заявление, что legacy API
или все clocks всех платформ теперь hardened. Backend error injection ниже
направлена именно на **новый** helper.

Clock sample не означает неизменность source files, atomic filesystem snapshot,
защиту от time namespace changes или гарантию отсутствия ошибок следующего syscall.
`std.os.sleep_ms` теперь реализует отдельное относительное ожидание (см. `STD_OS_LINUX.md`); timer scheduling, cancellation и child execution timeout отсутствуют.

## Проверки

Новая suite: **8 tests**, native execution на **O0/O1/O2/O3**, normal и diagnostic
emitter modes в OS/data cases.

1. Signature/name resolution, wrong arity/lane/mutability, impure/pure и IRQ
   boundaries; Linux-only target gate. Portable decoder отдельно генерирует PE.
2. Структурно valid frontend SIR проверяется до mutation. Удалённая initialization,
   malformed raw arguments и замена readonly `host_write` на clock write дают
   **E0901**; nominal/target seals сохраняются. Никаких nonexistent source
   raw-pointer intrinsics как подмены negative test.
3. Tree evaluator, VM и concrete memory oracle сообщают **Unsupported** для OS
   clock call. Это **не oracle agreement**, не timing proof.
4. Независимый Rust **i128** reference для boundaries, invalid signed seconds/ns,
   exact max и первого overflow; отдельные little-endian byte vectors проходят
   Golda record decoder. Некорректный used count также отвергается.
5. Native `CLOCK_BOOTTIME` sample находится между независимыми чтениями
   `/proc/uptime` с учётом его сотых секунды. Monotonic/boottime samples
   неотрицательны; 1000 последовательных syscall calls сохраняют live parameters
   и sentinel bytes до/после 16-byte output range, включая larger backing view.
6. Через stdin/stdout handshake Golda sample interval охватывает parent wait;
   elapsed ns попадает в bracket независимого `std::time::Instant`. Проверяется
   размерность и timing across blocking wait, не platform throughput.
7. В **test-only emitted image** syscall number нового helper заменяется на
   гарантированно unknown Linux syscall. Получается **-38 / ENOSYS**, caller
   sentinels не меняются. Production bytes этой mutation не содержат.
8. Timed native bundler выдаёт точный independently expected source stream;
   paths с UTF-8/пробелами, argc64, missing dependency и `/dev/full` errors.
   Fault-injected clock failure возвращает clock -38 **до** missing-file lookup,
   stdout пуст. Ошибка timing не masquerades как successful load.

## Fresh regression

Golda runtime/project matrix уже прошла: **56 source/tier records, 260 successful
test executions** на O0–O3. Это **30 уникальных blocks** (120 tier executions)
и 140 импортированных повторов. Raw matrix:
`tmp_bench/r1_clock/golda_tests.json`.

При первом полном прогоне отдельный schema unit test обнаружил забытое обновление
точного количества intrinsics: новый `HostClockRead` увеличил `ALL` с 179 до 180.
Исправлен именно count assertion; schema/arity coverage не удалена. Четыре
intrinsic-contract unit tests затем прошли. Failed-attempt evidence сохранено в
ignored `tmp_bench/r1_clock_first_attempt/`; окончательный fresh runner запущен
заново после source/inventory refresh. Frozen R0/R1 capability expectations и
verifier budgets не изменялись.

Окончательный fresh runner завершился успешно:

| Проверка | Результат |
|---|---|
| Cargo debug | **664 passed**, 0 failed, 0 ignored |
| Cargo release | **664 passed**, 0 failed, 0 ignored |
| Новая clock suite | **8/8**, входит в оба профиля |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **217 source hashes**, stable_sources=true |
| Golda matrix | **56 source/tier records, 260 executions**, все passed |
| Inventory | **131 retirement rows / 32 R1 Golda assets** |

`r0_verify.py` прошёл. Независимо сверены current source/compiler bytes,
raw→compact receipt SHA256 и Golda source/compiler linkage с baseline.
11 receipt-harness tests и 3 benchmark-harness tests также прошли.
Debug compiler SHA256:
`f7318bf68506b7cb5380eb99dde1d8fa0c1a90dfc57513bb9d0f44595c82611e`.
Raw receipt SHA256:
`91bb10bd089df8bb90f82502ac97f6745fa3a9516767dc73bfcb982947e27c4b`.

Компактный receipt: [GOLDA_R1_CLOCK_RECEIPT.json](GOLDA_R1_CLOCK_RECEIPT.json).
Raw logs/records (ignored): `tmp_bench/r1_clock/receipt.json`,
`tmp_bench/r1_clock/golda_tests.json`, `tmp_bench/r1_clock_regression.log`.
Timestamp `created_utc` сохраняет реальный clock sandbox, расходящийся с датой
задачи выше; freshness установлена по SHA256 и stable_sources, не по timestamp.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_clock \
  --summary docs/GOLDA_R1_CLOCK_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_clock/receipt.json
for tier in 0 1 2 3; do
  target/debug/golda test -O$tier runtime/host/linux_clock.gld
  target/debug/golda test -O$tier selfhost/driver/project_bundle_timed.gld
done
```

Размер B0: **68 Rust compiler files / 69111 physical lines**, **38 Rust test
files / 10860 lines**. Это coverage/size ledger, не процент rewrite. Golda API,
decoder и driver сохраняются; Rust encoding/contracts/tests и Python runner
должны быть перенесены/retired на соответствующих gates.

## Remaining R1

По-прежнему нет самостоятельного executable-producing Golda compiler/build
pipeline, Windows host parity и recoverable allocator OOM. Project buffers растут
через allocate/free/reload в явных maxima; parse/typecheck/optimization/backend
по-прежнему выполняет B0. Полный acceptance — в
[rewrite plan](GOLDA_FULL_REWRITE_PLAN.md). Этот increment не self-hosting.
