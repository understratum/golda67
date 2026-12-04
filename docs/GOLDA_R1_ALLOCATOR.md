# R1 — Linux OwnedBuf: OS-backed allocate/free и Golda resize

> Продолжение: [R1 этап 1 — recoverable allocation / grow](GOLDA_R1_RECOVERABLE.md). Ниже — исторический контракт и результаты этого increment.

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Предыдущие increments: [argv/byte I/O](GOLDA_R1_HOST_RUNTIME.md),
[bulk byte I/O](GOLDA_R1_BULK_IO.md).

> Следующий increment: [Linux synchronous child execution и capture](GOLDA_R1_PROCESS.md).
> Числа и source hashes ниже относятся к allocator increment; текущий regression
> receipt публикуется отдельно. Это не freshness certificate новых sources.

## Что изменилось

На **Linux x86-64** `alloc_buf` больше не выделяет OwnedBuf из общего
ограниченного BSS bump pool. Native lowering выполняет anonymous
`mmap(PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS)`; `free_buf` делает
`munmap`. Rust/C allocator и host-language runtime в собранной программе нет.

Это стратегия «один OS mapping на live OwnedBuf», а не быстрый small-object
allocator. Linux может переиспользовать возвращённые pages/virtual addresses;
**совпадение адресов не обещается**. Освобождённый mapping действительно исчезает
из адресного пространства процесса, а не остаётся с нулевым length header.
Длительная последовательность allocate/free не расходует общий монотонный pool.

Word ABI и language signatures сохранены:

| Операция | Контракт |
|---|---|
| `alloc_buf(words) -> OwnedBuf` | Linear owner; `words` — число 8-byte words; successful payload полностью zero-initialized |
| `buf_len(buffer) -> int` | Word count, не byte count |
| `free_buf(buffer) -> void` | Consumes owner; Linux возвращает mapping ОС |
| `owned_resize(buffer, words) -> OwnedBuf` | Golda allocate–copy–free; сохраняет `min(old,new)` words, новый хвост zero-initialized; consumes старый owner |

Последняя операция реализована **на Golda** в `runtime/host/owned_buffer.gld`,
не новым monolithic intrinsic. Размер имеет refinement
`int[1..9223372036854775807]`: source API, как и раньше, требует положительную
capacity. Успешно исполненный native allocator дополнительно требует
`words ≤ 0x0fff_ffff_ffff_fffe`, проверяя bound **до** `(words+1)*8` и записи header.
При меньших валидных размерах ОС всё равно может отказать.

`owned_resize` — relocating resize, не in-place realloc. На время копирования
одновременно нужны old и new mappings. Даже resize до меньшего положительного
размера сейчас делает новую allocation. Побайтовая упаковка, capacity/length
разделение и self-pointer fixups этой функцией не добавляются.

## Ошибки и lifetime

- Сохранена прежняя **fail-stop policy: exit 103** при недопустимом native
  размере или ошибке mmap. Error pointer не публикуется как owner; header
  записывается только после проверки raw syscall result на −errno.
- Ошибка munmap также fail-stop, без фиктивного успешного free.
- Recoverable `try_alloc`/`Result` API ещё нет. Linux overcommit и последующий
  OOM-kill при обращении к pages не превращены в якобы перехватываемый errno.
- Helpers сохраняют Golda live и scratch registers через syscalls.
- Ownership/generation/descriptor rules не ослаблены: перемещение owner и free
  инвалидируют старые loans независимо от физического совпадения адреса новой
  allocation. Доказательства не строятся на «адреса никогда не повторяются».
- Fresh allocation остаётся definite initialized; tail после grow валиден
  потому, что **новый mmap payload нулевой**, а не потому, что extent — это
  initialization certificate.
- Все mandatory verifiers и pre/post optimization gates включены. Текущие
  bounded proof budgets, nested ownership и changing-heap residuals не закрыты.

**Windows x86-64 и DMA** в этом increment не переводились на OS mappings:
остаются прежние bounded allocators. DMA alignment и MMIO separation не
подменяются требованиями обычного OwnedBuf. AArch64/RISC-V parity также не
заявляется. R1 allocator acceptance для всех hosts ещё не закрыт.

## Проверки и независимые наблюдения

`tests/allocator_runtime_tests.rs`: 5 новых tests:

1. Старый owner и старый slice не оживают после free/resize; нулевая capacity
   отклоняется source contract на O0–O3.
2. На каждом tier, normal/diagnostic emission: 32 allocate/write/free cycles по
   600000 words рядом с ещё одним live buffer; fresh words нулевые, live
   allocation не повреждается, integer/string parameters сохраняются.
3. Grow 4097 → 2097152 words и shrink до 17; prefix сверяется с независимо
   вычисляемой последовательностью, хвост — с нулями.
4. Request на **4 EiB** арифметически допустим для helper, но за пределами
   x86-64 Linux user address space, включая five-level paging: checked exit 103,
   не segmentation fault/запись по errno pointer. Реальная RAM такого размера
   не резервируется и не трогается.
5. Отдельный живой child останавливается на stdin до и после free. Host harness
   суммирует `/proc/<pid>/maps`: освобождается **64 MiB + 4096 bytes** (payload,
   header и page rounding). Это внешнее наблюдение OS mapping, не согласие
   двух копий compiler allocator model.

Два встроенных Golda test blocks: prefix/grow/shrink и переход через старый
arena limit (16 → 32 MiB payload). Выполняются на O0–O3.
Старый `descriptor_byte_tests` сохраняет отрицательные/overflow tests; прежний
arena-limit case теперь различает Linux OwnedBuf success и DMA trap. Изменён
**ожидаемый контракт**, а не удалён failing regression.

Свежий полный запуск завершён успешно:

| Gate | Результат |
|---|---|
| Полный debug suite | **584 passed**, 0 failed, 0 ignored |
| Полный release suite | **584 passed**, 0 failed, 0 ignored |
| Новая allocator suite | **5/5** в каждом profile, включены в 584 |
| Golda runtime tests | (3 byte + 2 bulk + 2 allocator) × O0–O3 = **28 успешных исполнений** |
| Полный regression runner | **287 records**, 0 unexpected outcomes |
| Старый allocator reuse probe | **exit 0** на всех O0–O3; ожидание сверено с R1 manifest |
| Freshness | **181 source hashes**, stable inputs, checker прошёл |
| Остальной corpus | 17 O3 examples, LL(1), prove/fuzz/CLI/target matrix, 726 benchmark samples |
| Tooling | **11** receipt harness tests + 3 benchmark harness tests прошли |

Полный receipt: [GOLDA_R1_ALLOCATOR_RECEIPT.json](GOLDA_R1_ALLOCATOR_RECEIPT.json).
Raw logs: ignored `tmp_bench/r1_allocator/`; дополнительный execution receipt
Golda tests: `tmp_bench/r1_allocator/golda_tests.json`. Проверены raw SHA256
компактного receipt, hashes всех текущих sources и соответствие source/compiler
hashes отдельного Golda receipt полному запуску. Предыдущие 579/profile и 571/profile
сохранены как результаты прежних increments, не как проверка новых sources.

## Versioned capability expectations

Frozen `selfhost/r0/capabilities.json`, исходный allocator probe и исторические
receipts **не перезаписываются**. Для нового запуска создан
`selfhost/r1/capabilities.json`: из старых capability cases изменён только
`allocator_reuse`, его ожидаемый native exit теперь **0 вместо 103**.

Runner принимает `--capabilities` и записывает выбранный path в receipt.
Независимый checker проверяет не только совпадение фактического и записанного
exit, но и соответствие ожидаемого native exit выбранному capability manifest.
Новый negative test не разрешает объявить старый trap103 успешным reuse.
Одиннадцать Python harness tests остаются временными B0 checks до Golda port.

```sh
golda test -O2 runtime/host/owned_buffer.gld
cargo test --test allocator_runtime_tests
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_allocator \
  --summary docs/GOLDA_R1_ALLOCATOR_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_allocator/receipt.json
```

## Migration и оставшаяся работа

- B0 mmap/munmap encodings в `src/host_runtime_x86.rs` и backend dispatch →
  Golda native runtime/backend по существующему R1–R7 ledger.
- `runtime/host/owned_buffer.gld` сохраняется в G; это реальная runtime логика.
- Новая Rust suite → `selfhost/tests/allocator_runtime_tests.gld` и Golda driver;
  Python capability/receipt runner/checker → Golda tools в R10–R11.
- Manifest: 121 retirement rows и 6 R1 Golda assets; counts — coverage, не
  процент завершения rewrite.

**Не включён условный `reserve`, возвращающий прежний owner либо новый.** Проба
упёрлась в существующий interprocedural initialized-byte/returned-owner proof
limit. Не включён и обход через nested owner-derived size call. Проверки ради
этого не отключались: поддерживается проверяемый `owned_resize` с явным size.
Эти формы требуют улучшения проверяемой модели, не замены error на success.

R1 остаётся открытым: Windows host/allocator, recoverable allocation policy и
полноценные compiler byte collections, child launch/wait/status/stdout/stderr,
environment/directories/permissions, forward/mutual declarations и native
multi-file project driver. Small-allocation caching/size classes/coalescing,
in-place grow и thread-safe allocator пока не реализованы. Изменение числа
syscalls, allocator strategy или размеров buffer не доказывает ускорение rewrite.
