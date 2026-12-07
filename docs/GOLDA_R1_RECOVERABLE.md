# R1 этап 1 — recoverable allocation / grow

Дата: 2026-11-28. Продолжение [increment 14](GOLDA_R1_PUBLICATION.md).
**Этап 1 реализован для Linux x86-64; полный R1 остаётся IN_PROGRESS.**
Это ownership + explicit allocate/free, **не GC**. Collector, tracing, автоматическое
освобождение недостижимых объектов и GC pauses не добавлены.

## Контракт

| API | Результат |
|---|---|
| `empty_buf() -> OwnedBuf` | Линейный пустой владелец; нет `mmap`, длина 0, можно явно освободить |
| `try_resize_buf(old, words, status) -> OwnedBuf` | Потребляет `old`; **всегда** возвращает единственного владельца. `status[0]` сообщает успех/ошибку |
| `owned_try_alloc(words, status) -> OwnedBuf` | Golda wrapper: `empty_buf` → transactional resize |
| `owned_try_resize(old, words, status) -> OwnedBuf` | Golda wrapper над тем же primitive |

Intrinsics доступны в prelude / `std.mem`; wrappers — в
[`runtime/host/try_owned_buffer.gld`](../runtime/host/try_owned_buffer.gld).
`status` — заранее инициализированный writable `&mut [int]`, длина не меньше 1,
не пересекающийся с потребляемым владельцем. Меняется **только первый** элемент.
`words` — количество 64-битных слов, не байт. Для byte-view B0 по-прежнему
резервирует слово на logical lane; packed byte allocator здесь не добавлен.

- `status[0] == 0`: новый размер равен `words`; сохраняется префикс
  `min(old_len, words)`, новая часть заполнена нулями; старый mapping освобождён.
- `status[0] < 0`: **прежняя длина и все прежние payload bytes сохранены**;
  пользоваться ими можно только через возвращённый owner. При failed first
  allocation возвращается корректный пустой owner, а не nullable/error pointer.
- `words <= 0` → `-22`; `words > 1152921504606846974` → `-75` до арифметики
  размера и syscall. Остальное — отрицательный Linux errno от `mmap`.
- Слишком короткий `status` → проверенный programmer-error trap **102**, до
  выделения/потребления physical mapping. Это не allocation error.
- Если после успешного `mmap` ОС отказала в `munmap(old)`, новый mapping
  откатывается, возвращаются старый owner и errno. Если ОС отказала **также**
  в rollback `munmap(new)`, срабатывает fail-stop **103**: успешный rollback
  не симулируется. `free_buf` по-прежнему fail-stop при отказе `munmap`.

```golda
import "runtime/host/try_owned_buffer.gld"

fn main() -> int {
    let mut status: [int; 1] = [0]
    let first = owned_try_alloc(black_box(16), &mut status)
    if status[0] < 0 {
        free_buf(first) // valid empty owner
        return 1
    }
    buf_write(first, 0, 97)
    let next = owned_try_resize(first, black_box(32), &mut status)
    // first consumed on BOTH outcomes; next owns either old or new storage.
    assert(buf_read(next, 0, -1) == 97)
    free_buf(next)
    return 0
}
```

Существующие `alloc_buf` / `owned_resize` сохранены с прежним fail-stop
контрактом. Recoverable поведение — явный выбор нового API, не молчаливая смена
семантики всех аллокаций.

## Почему не `Result[OwnedBuf, …]`

B0 запрещает linear fields в aggregates: field-level ownership tracking пока
не реализован. Этот запрет **не снят**. Новый API не упаковывает owner в `Result`,
не превращает pointer в `int` и не теряет owner на error-ветке. Возвращаемый
`OwnedBuf` остаётся линейным, с новым logical generation/borrow domain даже если
физически операция вернула старый mapping. Старые bindings/views не оживают.
Пустой owner представлен read-only нулевым header, совместимым с checked bounds;
это не скрытый heap block и не указатель-ошибка.

Frontend, intrinsic schemas (184), type/init/lifetime/memory/effect/region
contracts, hardware/target gates и x86 codegen обновлены совместно. Status нельзя
записывать через readonly/wrong-encoding/frozen/aliasing capability. Проверки
stored loan payloads не заменены очисткой provenance; перенос owner с локальными
stored loans консервативно отклоняется.

При передаче owner-параметра source binding потребляется, но initialized-byte
факты **payload** сохраняются до фактической retirement consuming operation.
Это необходимо, поскольку у owner-параметра binding place и allocation object
совпадают. Сам move не освобождает память; lifetime invalidation старых aliases
сохранена. Actual free/resize/callee retirement по-прежнему инвалидирует generation.

Отдельно исправлена memory barrier для SSA через subslice/repacked/returned view.
Speculative static-array driving не применяется через transactional resize/status
writes (как и через external reads): иначе O2/O3 могли подставлять старую константу
из массива статуса. Тест проверяет sentinel lanes и live ABI parameters на всех tiers.
Verifier budgets не повышались, обязательные проверки не отключались.

## Интеграция с загрузчиком

`project_heap_attempt` и `project_publish_attempt` теперь выделяют шесть owners
через `owned_try_alloc`. После любого отказа немедленно освобождаются текущий
возвращённый owner и все ранее успешно выделенные owners, в обратном порядке.
Возвращается errno; файлы проекта и stage ещё не открыты.

Adaptive retry по-прежнему работает для bounded graph capacity (`-7/-27/-36`),
но `-12` не маскируется повторными попытками на ещё большем размере. Graph-before-
stage publication и no-clobber semantics сохранены. Stdout/heap/timed/publication
entrypoints используют обновлённый heap layer. Это всё ещё **source bundler**,
не реализация source→executable компилятора на Golda.

## Проверки

Временный B0 harness:
[`tests/recoverable_allocator_tests.rs`](../tests/recoverable_allocator_tests.rs).
Нативные проверки выполняются O0–O3, normal + diagnostic codegen:

1. Allocation/growth/shrink с независимым reference sequence, zero tail,
   sentinel status lanes, live scalar/string ABI parameters.
2. Реальный `mmap` отказ под **RLIMIT_AS 128 MiB**, без injected errno: запрос
   256 MiB возвращает `-12`, пустой owner корректно освобождается.
3. 32 failed grows на запуск: проверяется каждый старый word и точное равенство
   `/proc/<pid>/maps` bytes и fd counts до/после batch.
4. Отказ `munmap(old)` с успешным rollback нового mapping; двойной отказ → 103.
5. Отказ на каждом из **6** выделений проекта; для каждого — 16 stdout attempts
   + 16 publication attempts на запуск. Всего **1536 failed project attempts**
   по native tier/mode matrix; ни mappings/fds leak, ни stage/destination creation.
6. Short status trap до первого mmap. Wrong target, impurity, IRQ, signatures,
   stale owners/views, leaks, aliased/readonly/uninitialized status, raw stored
   self-loan и malformed SIR — fail-closed negatives.

[`tests/support/linux_syscall_fault.py`](../tests/support/linux_syscall_fault.py)
— **только test instrumentation**: ptrace прямого ребёнка, syscall errno injection
и счётчики, плюс независимый RLIMIT_AS. Production binaries не патчатся и не
содержат fault flags. Python/Rust не вызываются самой Golda-программой; временные
B0 harnesses внесены в retirement ledger, не выдаются за Golda-only test pipeline.
OS availability не считается oracle agreement: scalar/VM/memory oracles явно
возвращают `Unsupported` для этого OS-boundary сценария. Отдельный raw-SIR native
тест проверяет, что `AllocBuf(0)` не создаёт mapped zero-count header: invalid size
отсекается trap 103 **до** mmap, а нулевой header остаётся unmapped empty owner.

Дополнительный native CLI smoke на O0–O3: source 600 KB, paths с пробелами/UTF-8,
реальный **RLIMIT_AS 24 MiB**. После двух capacity retries каждое исполнение
завершилось кодом 1 и диагностикой `project publication failed / -12`, не 103.
Счётчики каждого запуска: 14 mmap calls, 1 отказ, **13 munmap**, 0 injections;
source не изменён, stage/destination отсутствуют. Evidence:
`tmp_bench/r1_recoverable/cli_exhaustion.json`. Tracer печатает свой `pid` в
harness stream; сама Golda CLI не выводит source bytes/stdout.

Golda built-in test matrix: **68 records / 400 test executions**, O0–O3,
все PASS. Включены прежние R1 suites и 5 новых tests `try_owned_buffer.gld`;
их включение через imports увеличило также coverage heap/publication entrypoints.

### Итоговая регрессия

| Проверка | Результат |
|---|---|
| Полный debug `cargo test` | **682 passed, 0 failed, 0 ignored** |
| Полный release `cargo test --release` | **682 passed, 0 failed, 0 ignored** |
| Новый Rust native/negative suite | **10 passed** в обоих профилях |
| Frozen R1 baseline / CLI / capabilities / harnesses / benchmark | **287 records, 0 unexpected**, 224 source hashes |
| Golda source matrix O0–O3 | **68 records / 400 executions, все PASS** |
| Real-limit publication CLI | **4 tiers PASS**, errno -12 и полный partial rollback |
| Retirement inventory | **134 rows / 36 Golda R1 assets**, hash checks PASS |

Результаты полной регрессии и SHA256: [compact receipt](GOLDA_R1_RECOVERABLE_RECEIPT.json).
Подробные измерения сохранены в ignored `tmp_bench/r1_recoverable/`:
`receipt.json`, `golda_tests.json`, `cli_exhaustion.json`. Receipt независимо проверен
`selfhost/tools/r0_verify.py`; source/binary hashes и linkage дополнительного
Golda/CLI evidence сверены с текущим workspace. Capability expectations не менялись.

- Debug compiler SHA256: `4176454361f0f3c3cfbccb5ec2070efe7f5e2ae72ca862ee0d2d63b06dd385bf`.
- Raw receipt SHA256: `5647b71feaf8f3499c9635bcbda37484ad2a3caec2126983f8615956f1465ef3`.

Первый черновой прогон был остановлен до добавления raw-zero hardening и не
используется как итоговое подтверждение; он сохранён отдельно в ignored
`tmp_bench/r1_recoverable_interrupted/`. Таблица выше относится к свежему полному
прогону после всех изменений. Временные локальные toolchains/build artifacts
не внесены в исходники.

## Границы гарантий

- Linux может принять anonymous mapping по overcommit, а позднее убить процесс
  при page fault. **OOM-kill/SIGKILL не превращаются в Result.** Allocation success
  не является резервированием всей физической RAM. Тесты не исчерпывают RAM хоста.
- Grow временно требует old + new mappings; in-place/mremap, allocation speed и
  конкретный virtual address не обещаются.
- Нет unwind/recovery после произвольного сигнала, сбоя процесса или двойного
  отказа cleanup syscall. Explicit cleanup покрывает обычные возвращённые ошибки.
- Native Windows parity — отдельный этап 5; новые intrinsics на Windows,
  AArch64 и RISC-V fail closed. Полный Linux driver, executable artifact и project
  input/source mapping contract — следующие этапы 2–4, не закрываются этим изменением.
- R1 целиком не завершён; compiler end-to-end/self-hosting зависят также от R4–R7.
