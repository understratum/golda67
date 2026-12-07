# R1 — borrowed byte strings и чтение source files

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Продолжение [explicit project declarations](GOLDA_R1_DECLARATIONS.md).

Исторический source I/O snapshot; последующие changes и актуальная регрессия
описаны в [Golda project loader increment](GOLDA_R1_PROJECT_LOADER.md). Hashes и
числа ниже относятся к завершённому source I/O snapshot, не к более новым bytes.

## Scope

Добавлен недостающий переход от caller-owned byte storage к `str`, затем на
Golda реализовано bounded чтение source files. Это подготовка входа будущего
Golda module loader, **не сам loader и не self-hosted compiler**.

| Файл | Назначение |
|---|---|
| `runtime/host/linux_source_io.gld` | Binary reader, source validation, source reader; embedded tests |
| `runtime/host/source_read_probe.gld` | CLI probe: точные source bytes либо явная ошибка |
| `runtime/host/utf8.gld` | Строгий Golda UTF-8 validator для dynamic `utf8_is_valid` |
| `tests/source_io_runtime_tests.rs` | Временный B0 negative/oracle/native OS-boundary driver, 8 tests |

## Primitive и lifetime contract

```golda
bytes_as_str(data: &[u8]) -> str
```

Принимаются также mutable u8 slices, но результат **только readonly**. Это
borrowed `(ptr, len)` view: без copy, allocation, decoder и terminator. Номинальное
кодирование обязано быть **unsigned 8-bit**: `i8`, `u7`, `u16`, `int`, `bool`
не reinterpret-cast'ятся. Сохраняются object identity, offset, generation и
extent; результат имеет Bytes encoding. Пустой view допустим. Все 256 byte
values, в том числе NUL и 255, сохраняются; **UTF-8 primitive не обещает**.

View удерживает shared freeze до последнего использования, в том числе при
возврате из helper и через `Result`/`Option`. Запись через исходный mutable alias
при живом view запрещена. Из readonly descriptor нельзя получить writable slice
через raw pointer/length repacking. Local-storage view не может уйти из функции.
Инициализация backing bytes проверяется; view не объявляет непрочитанный tail
инициализированным. Interprocedural replay сохраняет loan/shared facts; для calls
включается backward reference liveness, а не только для прямого borrow syntax.
Scalar string observers возвращают данные, не pointer/loan authority; их byte
read contracts проверяются отдельно. Conservative call fallback также удерживает
readonly freeze на typed string outputs; return/output checks отвергают локальные
backing objects. Numeric tags/counts, извлечённые из SRET, не считаются адресом
самого SRET backing; pointer descriptors, в том числе erased words, сохраняются.

Анализ всё ещё conservative: tag-only доступ к повторно используемому aggregate
в цикле может удерживать freeze всего backing. Descriptor-cleanup fixture
изолирует каждый temporary result в `readable` helper; он по-прежнему выполняет
все 128 повторов каждого пути на каждом tier. Field-level liveness refinement
не заявляется; verifier budgets и обязательные проверки не отключены.

B0 integration: intrinsic catalog/signature, nominal SIR typing, effects, regions,
lifetime, memory replay, x86 ABI и concrete memory oracle. Для Linux x86-64 —
native execution; для Windows x86-64 — PE image checks (не Windows execution).
ARM64/RV64 пока отвергают primitive с E0902. Новых syscalls нет.

## Golda API и ошибки

```golda
host_read_buffer(path: str, buffer: &mut [u8]) -> Result[int, int]
host_source_validate(buffer: &[u8], used: int) -> Result[str, int]
host_read_source(path: str, buffer: &mut [u8]) -> Result[str, int]
```

- Buffer предоставляет caller; весь переданный storage должен быть initialized.
- Reader открывает файл readonly и использует `defer` для close на success и
  error paths. Bulk read повторяется до EOF, не доверяя размеру из stat.
- При заполненной capacity отдельное чтение одного byte отличает exact EOF от
  overflow. Работает и для capacity zero. При overflow sentinel byte потреблён;
  error может оставить partial prefix. Это bounded snapshot, не resumable stream.
- `host_read_buffer` принимает любые binary bytes и возвращает их число.
- Validator проверяет bounds, строгий UTF-8, затем отсутствие embedded NUL.
  Valid UTF-8 возвращается byte-exact: без normalization, BOM removal и newline
  conversion. BOM разрешён; дальнейшая grammar policy не входит в reader.
- Source reader сначала выполняет binary read, затем validation. Overflow имеет
  приоритет над encoding errors за пределами capacity; UTF-8 error — над NUL.

| Результат | Значение |
|---|---|
| `Ok(used)` / `Ok(text)` | Полное чтение до EOF / borrowed source view |
| `Err(-27)` | Capacity недостаточна (EFBIG policy) |
| `Err(-84)` | Invalid, overlong, surrogate, out-of-range или truncated UTF-8 |
| `Err(-22)` | Invalid validation bounds либо embedded NUL в source |
| Другой negative status | Ошибка open/read из host layer |

Probe принимает ровно один path, capacity **262144 bytes** на caller stack.
При success печатает точные bytes без добавленного newline; при error печатает
`error:<negative>` и выходит с 1; неверный argc → 64. Это demo policy, не
универсальный лимит compiler inputs. Обычные special files/FIFOs могут блокировать;
таймаутов, cancellation и sandbox policy здесь нет. Close выполняется, но close
error не заменяет результат чтения; EINTR автоматически не повторяется.

## Исправление UTF-8 validation

Native `utf8_is_valid` раньше безусловно возвращал true, полагаясь на literal-only
происхождение `str`. Dynamic byte views сделали это предположение недопустимым.
Теперь dynamic source call по требованию понижается в Golda функцию
`__golda_utf8_validate` из `runtime/host/utf8.gld`; literal CTFE остаётся отдельным
путём. Проверяются continuation bytes, shortest encoding, surrogate exclusion,
максимум U+10FFFF и truncated sequences. NUL — valid UTF-8, source policy отдельно
его запрещает. Непониженный raw `StdFn::Utf8IsValid` не поддерживается x86 target
gate: старый unconditional-success emitter удалён. Это не новая Rust runtime
зависимость и не делегирование OS decoder.

## Проверки и evidence

При preflight исправлены настоящий unconditional-success UTF-8 stub и
пропуск interprocedural shared freeze/aggregate local escape. Попытка расширить
memory replay всеми string observers активировала неполные legacy environment
summaries и дала E0901; расширение **отменено**, conservative unsupported fallback
сохранён. Добавлены отдельные typed-output shared/origin/escape проверки.
Первая полная попытка остановилась на этих environment regressions; её результаты
не используются как успешный baseline. После исправлений запущена fresh matrix. Отдельный valid raw-SIR probe
подтвердил: structural verifier принимает корректный `Utf8IsValid(str)`, но x86
target gate отвергает непониженный intrinsic с E0902 (не подмена type error).

Новая Rust suite содержит 8 tests:

1. Arity/nominal negatives, catalog/effect classification, Windows image и
   unsupported ARM64/RV64 diagnostics на O0–O3.
2. Local escape, interprocedural aggregate escape, direct/helper shared-freeze,
   readonly repack, uninitialized storage и malformed SIR negatives.
3. Независимый concrete memory oracle наблюдает **все 256 byte values** на
   unoptimized verified SIR. Scalar tree/VM возвращают Unsupported — это явно
   **не** засчитано как agreement.
4. Native `Result[Option[str], int]`, register/stack args, subslices, empty views и
   exact bytes на 4 tiers, normal и diagnostic emission.
5. Настоящие files сравниваются с **Rust `std::str::from_utf8`**: все singleton
   bytes, scalar boundaries, constrained second-byte boundaries, truncations,
   overlong/surrogate/out-of-range input, BOM/NUL, exact/oversize capacity.
   Path с non-UTF8 bytes, пробелом и newline не теряется.
6. Exact/zero capacity, binary mode, bounds и caller canaries.
7. Pipe с short chunk writes и нулевым stat size читается до EOF.
8. По 128 повторов success/encoding-error/overflow/open-error на каждом tier;
   следующий fd остаётся 3 — descriptor leaks не наблюдались.

Fresh полный baseline **завершён**:

| Проверка | Измеренный результат |
|---|---|
| Cargo debug | **642 passed**, 0 failed, 0 ignored |
| Cargo release | **642 passed**, 0 failed, 0 ignored |
| Новая source I/O suite | **8/8**, входит в оба профиля выше |
| Golda runtime/project executions | **96 успешных выполнений** на O0–O3 |
| Уникальные Golda test blocks | **22**: 88 tier executions + 8 повторов импортированных metadata tests |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **205 source hashes**, stable_sources=true; сверены с текущими bytes |
| Tooling | 11 receipt harness tests + 3 benchmark harness tests прошли |

Проверены SHA256 raw receipt, соответствие компактного receipt, все current source
и compiler hashes, linkage отдельной Golda matrix с полным запуском. Debug
compiler SHA256:
`71bf55d86589df7c6308c5e1f7d5ab257a1b9c0deae9e9f7906007da28854213`.
Дополнительные native probes на четырёх tiers приняли возврат validated borrowed
parameter через helper и отвергли запись в mutable parameter с живым returned
view. Они не включены в счётчик embedded Golda tests.

Полный receipt: [GOLDA_R1_SOURCE_IO_RECEIPT.json](GOLDA_R1_SOURCE_IO_RECEIPT.json).
Raw records/logs: ignored `tmp_bench/r1_source_io/`; отдельная Golda matrix:
`tmp_bench/r1_source_io/golda_tests.json`. Исторический declarations receipt не
является receipt этих source bytes. Frozen R0/R1 capability expectations и
verifier/oracle budgets не ослаблялись.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_source_io \
  --summary docs/GOLDA_R1_SOURCE_IO_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_source_io/receipt.json
```

## Migration и remaining

Retirement ledger: **128 rows / 23 R1 Golda assets**; 68 Rust compiler files /
69082 physical lines, 35 Rust test files / 10446 lines. Это размер B0, не процент
rewrite. Golda reader/validator/probe сохраняются в G; Rust intrinsic lowering,
verifier/backend changes и test driver подлежат переносу в соответствующие Golda
фазы. Python inventory/baseline/receipt harness остаются временной B0 orchestration.

**R1 IN_PROGRESS:** Windows host parity, recoverable allocation/collections,
оставшиеся host операции, Golda module loading и самостоятельный native multi-file
project driver. Reader не меняет canonical textual DFS bundler/flat namespace,
не добавляет export/namespaces/separate compilation и не снимает allocator
fail-stop/OOM limitation. Frontend refinement-LHS defect, bounded analysis и
P4 blocks 1/2 residuals остаются в R4/R6. Ускорение rewrite не заявляется.
