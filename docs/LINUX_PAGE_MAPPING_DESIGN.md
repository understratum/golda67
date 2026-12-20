# Linux page-mapping API — этап 3 design

**Статус: typed anonymous page-mapping API реализован для Linux x86-64, AArch64 и RISC-V64.** Native runtime suite исполняется на x86-64; AArch64/RISC-V64 проходят cross-target ELF generation на O0–O3, но не помечаются как native/emulated runtime-tested. API использует ABI-specific `mmap`/`mprotect`/`munmap`, opaque `MappedPages`, typed `PageAccess`, bounded byte access и tagged `PageUnmapResult`. Windows и bare-metal остаются gated. Наличие `mmap` внутри `OwnedBuf` и scheduler helper-ов по-прежнему не считается публичным page-mapping API. Generic raw syscall API не добавляется.

Связанные документы: [Linux host API inventory](LINUX_HOST_API_INVENTORY.md), [safe-wrapper rules](LINUX_SAFE_WRAPPER_RULES.md), [`std.os` roadmap](STD_OS_LINUX.md).

## 1. Граница этапа

Первый вариант — anonymous private memory mapping для Linux host programs на x86-64, AArch64 и RISC-V64 с отдельным syscall lowering для каждой ABI. Не включать file-backed mappings, fixed-address placement, arbitrary flags, executable memory, huge pages, shared mappings, user-provided integer addresses или syscall passthrough. Типизированный `advise_pages` предоставляется только для Linux x86-64 и только для трёх недеструктивных подсказок. Отдельные existing APIs не переиспользуются как притворная замена:

- `OwnedBuf` — линейный word-oriented владелец, используемый allocator API; его ABI/header и `buf_*` contract не равны произвольному page mapping.
- `SchedMmap` — внутренний Linux x86-64 scheduler primitive; он выдаёт integer address для runtime, не безопасный пользовательский owner.
- `std.os.SYS_MMAP` — compile-time number, не вызываемая функция.

## 2. Предлагаемая публичная Golda поверхность

Публичный API первого increment имеет следующий типизированный вид:

```golda
enum PageAccess { None, Read, ReadWrite }
enum PageAdvice { Normal, Random, Sequential }
fn advise_pages(mapping: MappedPages, advice: PageAdvice) -> int

fn map_pages(bytes: int, status: &mut [int]) -> MappedPages
fn protect_pages(mapping: MappedPages, access: PageAccess,
                 status: &mut [int]) -> MappedPages
enum PageUnmapResult {
    Unmapped,
    Failed(MappedPages, int),
}

fn unmap_pages(mapping: MappedPages,
               status: &mut [int]) -> PageUnmapResult
fn mapped_len(mapping: MappedPages) -> int
fn mapped_read(mapping: MappedPages, offset: int) -> int
fn mapped_write(mapping: MappedPages, offset: int, value: int) -> int
```

Текущая первая реализация упрощает `mapped_read`/`mapped_write` до `int` с disjoint encoding: read возвращает байт `0..255` или отрицательный errno; write возвращает `0` или отрицательный errno. Параметр `mapped_write` проверяет `0..255` runtime.

**Реализованный контракт:** `unmap_pages` возвращает tagged result: `Unmapped` при успехе (без owner) либо `Failed(MappedPages, errno)` при ошибке (с восстановленным owner). Линейный `MappedPages` допускается как payload только в этом системном tagged union; матчинг перемещает owner из активного варианта, а скрытый payload другого варианта проверяется как empty и потребляется внутренним `DropEmptyMappedPages`. Ветки с игнорированием owner (`_`) и повторным использованием moved result отклоняются.

Native tests проверяют успех `munmap` и ветвь ошибки через test-only ptrace injection: syscall пропускается, возвращается `-EIO`, owner восстанавливается и повторно освобождается. Это детерминированная имитация syscall error, не реальный kernel отказ.

`MappedPages` должен быть новый непрозрачный линейный тип языка, не `int`, не `OwnedBuf` и не обычный struct с копируемым адресом. Его physical representation и descriptor provenance контролируются compiler/runtime. На первой версии не выдавать raw pointer или slice из mapping; byte read/write helpers дают bounded access с учётом текущей защиты. Bulk views можно добавить отдельно после borrow/access-mode design.

`PageAccess` — закрытая typed policy. Набор значений: `None`, `Read`, `ReadWrite`. `Write` без `Read` не экспортируется; `Execute` и W+X не экспортируются. `PageAdvice` содержит только `Normal`, `Random`, `Sequential`; другие значения и числовые policy не принимаются. `std.os.SYS_MADVISE` остаётся только номером; syscall executor не экспортируется.

## 3. Ownership и ошибки

- `map_pages` принимает **логический byte length** `bytes > 0`. `status[0]` — `0` при успехе или отрицательный Linux errno. Остальные элементы status не трогаются. `status` должен быть инициализированным writable `&mut [int]` длиной не менее 1; неверный status — проверяемая ошибка программы.
- Успешный map возвращает ровно одного живого `MappedPages`. При неуспехе возвращается нулевой/empty owner, который безопасно можно передать `unmap_pages`; он не владеет mapping. Для ошибки округления размера возвращается `-EOVERFLOW`; неверный `bytes` — `-EINVAL`; реальная ошибка ОС сохраняется как `-errno`.
- `protect_pages` **потребляет** старый owner и возвращает новый owner даже при ошибке. При успешном syscall metadata permission state меняется, `status[0] = 0`; при ошибке permission state и mapping остаются прежними, в status — исходный `-errno`. Всегда использовать только возвращённый owner. Старые views (когда они появятся) инвалидируются переходом.
- `advise_pages` заимствует owner без передачи владения; возвращает 0 или исходный отрицательный errno, empty owner даёт `-EINVAL`. Подсказка применяется ко всему округлённому payload, не к metadata; она не меняет права или содержимое. Kernel вправе игнорировать hint. Syscall не повторяется автоматически. `DONTNEED`, `FREE` и прочие виды advice не доступны.
- `unmap_pages` потребляет owner. При успехе возвращает `PageUnmapResult::Unmapped` без owner; при ошибке — `PageUnmapResult::Failed(owner, -errno)`. Cleanup error не должен маскироваться, а восстановленный owner можно повторно передать допустимому cleanup пути.
- Нельзя runtime сделать «double free» безопасным просто проверкой байтов в уже unmapped memory. Защиту даёт линейная проверка: повторное использование перемещённого owner отклоняется verifier-ом; empty owner — единственное освобождаемое отсутствие mapping. Negative compiler test обязателен.
- Результат `mapped_read` имеет раздельные byte/error варианты: EOF к mapping access не относится; все значения `0..255` остаются данными. Offset вне logical length → `Err(-EINVAL)`, read без `Read` capability → `Err(-EACCES)`.
- `mapped_write` проверяет `0 <= offset < logical_length`, `0 <= value <= 255`, и access `ReadWrite`; invalid range/value → `Err(-EINVAL)`, недоступная запись → `Err(-EACCES)`, успешная запись → `Ok(0)`.

Поскольку `MappedPages` линейный, защитный transition и unmap не могут конкурировать с легальным borrow. Это не синхронизирует mapping с отдельными потоками/процессами, signal handlers или alias-ами, созданными вне safe API. Такие виды sharing не включены в первую версию.

## 4. Layout и page semantics

Implementation должна отделить runtime metadata (логическая длина, округлённый extent, текущее право доступа и provenance) от пользовательских bytes так, чтобы `mprotect` не делал недоступным owner header, используемый при чтении metadata/unmap. Ни metadata pointer, ни OS address не публикуются пользователю.

- Ядро выбирает адрес; использовать anonymous private mapping, не `MAP_FIXED`.
- `bytes` — логическая доступная длина. Внутренний payload extent округляется вверх по фактическому размеру Linux page; padding за logical length не доступен API.
- Проверять positive length, переполнение `round_up`, переполнение суммарного внутреннего extent и границы address/size до syscall. Не вычислять потенциально переполняющееся `offset + count` вместо `count <= len - offset`.
- x86-64 использует Linux base-page granularity 4096 bytes. AArch64 и RISC-V64 читают `AT_PAGESZ` с исходного Linux entry stack и используют фактический power-of-two размер страницы при округлении, `mprotect` и bounded access; неизвестное/невалидное значение fail-closed как `-EINVAL`. `std.heap.checked_page_*` не используется как источник OS page size.
- Protection применяется только к payload pages, принадлежащим owner-у; header/neighbor mapping не затрагиваются. При изменении прав на payload нельзя сделать его writable+executable.
- Ровно принадлежащий owner extent передаётся `munmap`; приложение не предоставляет длину/адрес повторно. `munmap` implementation и rollback paths не могут silently игнорировать ошибки.
- Mapping первоначально доступен `ReadWrite` и zero-filled по Linux anonymous mmap semantics. Начальный `None`/`Read` задаётся отдельным `protect_pages` transition; это упрощает metadata setup без временной публикации недоступного header.

## 5. Реализация syscall и target matrix

Каждый backend реализует только typed helpers, а не public syscall dispatch. Linux syscall numbers выбираются по ABI; ошибки детектируются в Linux error range `-4095..=-1` (см. [safe-wrapper rules](LINUX_SAFE_WRAPPER_RULES.md)).

| Target | Статус для нового page API | Правило |
|---|---|---|
| Linux x86-64 | Реализован; native runtime suite | Linux syscall ABI x86-64, checked runtime helpers и actual native execution tests. |
| Linux AArch64 | Реализован; cross-target compiled O0–O3 | Собственный `x8`/`SVC #0` path, runtime `AT_PAGESZ`; cross compilation не является native/emulated execution evidence. |
| Linux RISC-V64 | Реализован; cross-target compiled O0–O3 | Собственный `a7`/`ECALL` path, runtime `AT_PAGESZ`; cross compilation не является native/emulated execution evidence. |
| Windows, bare metal, иные targets | Вне scope | E0902; отдельный Windows design, никаких stubs с фальшивым success. |

Все три Linux ABI используют общий typed/ownership контракт, но ABI-specific syscall registers, syscall numbers и runtime helpers. Native execution подтверждена только для x86-64; AArch64/RISC-V64 остаются cross-compiled, not native-tested.

## 6. Обязательная проверка для реализации

### Runtime-positive cases

- Создать mapping для 1 byte, page boundary и размера на page boundary + 1; длина API равна запрошенной логической длине.
- Anonymous bytes первоначально zero; write/read сохраняют значения `0`, `127`, `255`; read/write на последнем допустимом byte.
- `ReadWrite → Read → ReadWrite → None → ReadWrite` transitions; metadata owner остаётся доступен, доступ bytes следует текущей защите.
- `None`/`Read` не позволяют write; `None` не позволяет read. API возвращает `EACCES`, не вызывает fault.
- Успешный unmap; empty map после неуспешного map безопасно проходит cleanup.
- Borrow/lifetime: protect и unmap потребляют owner; действующий borrow блокирует transition.

### Invalid input / OS failure

- `bytes == 0`, negative length, `INT64_MAX`, rounding overflow, bad status slice, некорректная permission value.
- Отрицательный offset, offset `== logical_length`, максимальный offset; offset near integer max не переполняет bounds check.
- OS-level map refusal под реальным memory limit (например, `RLIMIT_AS`) и test-only deterministic syscall failure injection; проверка сохранения `-errno` и отсутствия leaked/invalid owner.
- Invalid `mprotect`/`munmap` path через test instrumentation; protect failure обязан вернуть прежний owner и прежние права.
- Двойное использование перемещённого owner должно завершаться compile/verifier diagnostic, а не вторым syscall.
- После успешного unmap попытка использовать owner — compile/verifier rejection; тест не должен делать реальный dereference unmapped memory.

### Target and tooling

- Положительный native runtime suite для Linux x86-64; AArch64/RISC-V64 compile-to-ELF regression на O0–O3 проверяет ELF machine ID и inclusion ABI-specific helper text.
- Windows и bare-metal target tests ожидают E0902. Native execution отдельно от cross-compilation: AArch64/RISC-V нельзя помечать native-tested на основании созданного ELF или SIR verify.
- `cargo test` для compiler/verifier/contracts, Golda runtime tests для ABI path, `golda check/run` smoke, `git diff --check`.

## 7. Оставшаяся работа

AArch64/RISC-V64 остаются экспериментальными: cross-compiled, не native-tested; `advise_pages` на них не поддерживается (E0902). File-backed/shared/fixed/executable mappings и произвольный syscall интерфейс остаются вне публичного API.
