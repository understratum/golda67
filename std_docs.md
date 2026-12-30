# Справочник стандартной библиотеки `std` компилятора Golda

> Сгенерировано из источника: `src/stdlib.rs` (native intrinsics), `src/std_catalog.rs`
> (lazy catalog), `src/frontend.rs` (materialization), `src/main.rs` (CLI `golda std`).
> Соответствует HEAD branch `arena/71fcdfe9-golda67`.

---

## 1. Общая архитектура: std = два слоя

Стандартная библиотека Golda состоит из **двух непересекающихся слоёв**:

### Слой A — Нативные интринсики (`src/stdlib.rs`, enum `StdFn`, ~211 вариантов)

Компилятор знает эти функции **напрямую** — каждая из них имеет:
- фиксированную **сигнатуру и коджет** в `src/codegen_x86_64.rs` (или эквивалентном backend'е),
- статус **pure / non-pure** (`StdFn::is_pure`),
- **comptime-вычисление** (`StdFn::eval_comptime`) — если все аргументы константы, функция
  оценивается в процессорcompile-time (superoptimizer  fold-ает),
- **статический интервал результата** (`StdFn::result_interval`) для 128-битной lattice,
- таблицу разрешения имён `StdFn::resolve(module, name)`.

Интринсики сгруппированы по namespace. Восемь **core native namespaces** не имеют
`StdModuleSpec` в каталоге — они живут только в `StdFn`:

| Namespace | Что внутри |
|---|---|
| `std.io` | Консольный вывод: `print`, `println`, `eprintln`, `print_int`, `print_hex`, `print_bool` |
| `std.mem` | Линейные буферы `OwnedBuf`, безопасные `&[T]`/`&mut [T]`, копировка/заполнение, SwissTable SWAR |
| `std.str` | Zero-copy строки: слить/trim/case/parse/hash, UTF-8 проверка |
| `std.bits` | Hardware-битовые операции: `popcnt`, `clz`, `ctz`, `bswap`, `rotl/rotr`, PDEP/PEXT, Gray, Morton |
| `std.time` | Монотонный `clock_ns`, `rdtsc`, `host_clock_read` |
| `std.fs` | Прямой доступ к файловой системе (без libc): open/read/write/seek/stat/chmod/rename/readdir |
| `std.json` | `print_json_kv_int`, `print_json_kv_str` — структурный JSON-вывод |
| `std.options` | Root-overridable компиляторные настройки (Zig-style) |

### Слой B — Lazy catalog (`src/std_catalog.rs`, 61 модуль `StdModuleSpec`)

Каталог Zig-style `std`-модулей. Каждый модуль хранит:
- `name`, `category`, `summary`,
- `exported_types`, `exported_fns`, `exported_consts`,
- **`golda_source`** — целостный исходник Golda (функции/константы/типы), который
  компилятор **материализует лениво** только при первом обращении (`ensure_std_module_loaded`
  в `frontend.rs`). Неиспользуемые модули — **0 байт в бинарнике, 0 мс на компиляцию**.

**50 namespaces — полный охват Zig `std`** (containers, encoding, crypto, binary formats,
systems), **+ 17 Golda/Rust-модулей** (linalg, stats, dsp, graph, color, semver, uuid,
net, uri, csv, ini, path, lang, builtin, meta, valgrind, zig, deque, zon...).

### Вся библиотека в цифрах (точные, из исходника)

| Показатель | Значение |
|---|---|
| Namespaces (`ALL_STD_NAMESPACES`) | **67** (61 catalog + 6 core native) |
| Нативных интринсиков (`StdFn`) | **~211** вариантов enum, **149** имён в `all_names()` |
| Catalog-функций (`total_catalog_fns`) | **653** |
| Catalog-констант (`total_catalog_consts`) | **101** (+ ~10 нативных) |
| Exported-типов (`total_exported_types`) | **66** zero-overhead структур/контейнеров |
| `@comptime` intrinsics (`ALL_COMPTIME_INTRINSICS`) | **180** |

> Примечание: старый заголовок в `std_catalog.rs` гласит «92 intrinsics, 52 types, 430+ fns» —
> **устаревший**. Настоящие цифры — выше.

---

## 2. Как инспектировать std из CLI

```bash
golda std                    # полный список 67 namespaces + статистика
golda std math               # детали модуля: категории, типы, константы, функции
golda std types              # все 63 exported-типа по модулям
golda std @intrinsics        # все 180 @comptime intrinsics со сигнатурами
golda std std.array_list     # тоже, что и `golda std array_list`
```

**Мантинг** (mangled names) catalog-символов:
- функция: `__std_{ns}_{name}` (например `__std_math_gcd`),
- константа: `__STD_{NS}_{NAME}` (например `__STD_MATH_GOLDEN_RATIO_BITS`).

**Альтернативные алиасы** каноничных модулей (`canonical_catalog_module`):
`bits→bit_set`, `time→tz`, `pe→coff`, `test→testing`, `encoding→base64`,
`bloom/fenwick/dsu→graph`, `complex/rational/geom→linalg`,
`priority_queue/priority_dequeue/linked_list/treap/ring_buffer→deque`.

**Импорт** в коде: `import std.math;` (или `import std.*;` для всех модулей сразу).

---

## 3. Слой A — нативные интринсики (`StdFn`), сгруппированные

Полный список вариантов enum `StdFn` (src/stdlib.rs). Краткие пояснения в скобках.

### 3.1 Ref-capabilities (внутренние, не для пользователя)
`SretBorrow`, `SretStore{field}`, `SharedBorrow`, `SharedRead{kind}` —
адрес хранилища структуры / проверенное чтение shared-скаляра.

### 3.2 `std.io` — I/O & форматирование
`Print`, `Println`, `Eprintln`, `PrintInt`, `PrintHex`, `PrintBool`
(+ JSON: `PrintJsonKvInt`, `PrintJsonKvStr` — см. `std.json`).

### 3.3 `std.math` — математика
`Abs`, `Min`, `Max`, `Clamp`, `Pow`, `Isqrt` (`math.sqrt`), `Gcd`, `Lcm`,
`DivOr` (деление с fallback при `b==0`), `ModOr`, `DivCeil`, `ModPow`, `Fib` (fast doubling),
`Factorial`, `Binom`, `IsPrime`, `SinFixed` / `CosFixed` (фиксированная точка ×1_000_000,
детерминированные полиномы Bhaskara), `Lerp` (тысянные доли),
`WrappingAdd`, `WrappingMul`, `SaturatingAdd`, `SaturatingSub`.

**Comptime-foldable**: все перечисленные выше числовые функции (см. `eval_comptime`),
включая `Fib` (fast doubling с wrapping-semantics), `IsPrime` (проверка с бюджетом),
`SinFixed/CosFixed`, `MulHi64/UMulHi64`.

### 3.4 `std.bits` — битовые операции и hardware intrinsics
`Popcnt`, `Clz`, `Ctz`, `Bswap`, `Rotl`, `Rotr`, `BitGet`, `BitSet`, `BitClear`,
`BitToggle`, `ReverseBits`, `Parity`, `IsPowerOfTwo`, `NextPow2`, `PackU32`,
`UnpackLo`, `UnpackHi`.

### 3.5 `std.mem` — память, безопасные линейные буферы, массивы
- Безопасные линейные буферы: `EmptyBuf`, `TryResizeBuf` (возвращает новый или старый буфер,
  status[0]=0/-errno), `AllocBuf`, `BufWrite`, `BufRead`, `BufLen`, `FreeBuf`.
- `BufCopy`, `BufFill` (ERMS-ускоренные).
- Zero-copy слайсы: `SliceFromArray` (`(&arr, len)` → `(ptr,len)`), `SliceFromBuf`
  (borrow без consumption), `SliceLen`, `SliceGet{elem_size,signed,bits,is_f32}`,
  `SliceSet{elem_size,is_f32}`, `SliceSum{elem_size,signed,bits}`,
  `SliceSubslice{elem_size}` (v0.9 fat-pointer).
- Фат-указатели (v0.9): `FatPtrRawPtr`, `FatPtrRawLen`, `FatPtrMake`.
- Slice-алгоритмы: `Len`, `GetOr`, `ArraySum` (`sum`/`array_sum`/`slice_sum`),
  `ArrayMin` (`min_slice`), `ArrayMax` (`max_slice`), `DotProduct`,
  `ArrayContains` (`contains`), `ArrayCount` (`count`), `ArraySort` (`sort`),
  `BinarySearch` (`binary_search`), `ArrayReverse` (`reverse`).

### 3.6 `std.str` — zero-copy строки
`StrLen`, `StrEq`, `StrStartsWith`, `StrEndsWith`, `StrContains`, `StrFind`,
`StrByteAt`, `StrParseInt`, `StrCountByte`, `StrIsAscii`,
`BytesAsStr` (readonly borrow byte-string, без UTF-8-декодирования),
`StrSlice`, `StrTrim`, `StrEqIgnoreCase`, `StrHash64` (FNV-1a).

### 3.7 `std.crypto` — крипто & хэширование
`Fnv1a64`, `Wyhash64`, `Splitmix64` (детерминированный rand-шаг),
`SiphashRound`, `Crc32Int`, `Crc32c` (Castagnoli), `ChaChaQuarter`,
`ConstantTimeEq`, `XorCipher64`.

### 3.8 `std.rand` — детерминированная случайность
`RandNext` (SplitMix64-шаг), `RandRange` (seed, lo, hi — равномерно по диапазону).

### 3.9 `std.encoding` — кодировки
`HexNibble`, `Base64EncodedLen` (длина Base64 без учёта паддингов).

### 3.10 `std.time` / `std.sys` — таймеры, системные
`ClockNs`, `Rdtsc`, `BlackBox` (барьер constant-folding для benchmark'ов, сохраняет значение),
`Exit`, `GetPid`, `Fence`, `SpinLoopHint`, `AtomicLoad`, `AtomicStore`,
`AtomicFetchAdd`, `AtomicCas`.

### 3.11 `std.process` / `std.fs` — host-border (R1, проверенные bounded)
- Переменные/аргументы процесса: `HostEnvCount`, `HostEnvAt`, `HostArgCount`, `HostArgAt`.
- Файловая система: `HostOpen`, `HostReadByte`, `HostWriteByte`, `HostClose`,
  `HostMkdir`, `HostRemove` (kind 0=unlink, 1=удаление пустой директории),
  `HostRename`, `HostOpenDir`, `HostReadDir`, `HostChmod`, `HostRead`, `HostWrite`,
  `HostSeek`, `HostTruncate`, `HostFstat`, `HostLstat` (144-byte stat),
  `HostCreateNew` (exclusive 0600, без symlink-follow),
  `HostRenameNew` (atomic `renameat2(RENAME_NOREPLACE)`), `HostClockRead`.
- Утилита: `WriteFile`, `FileExists`, `FileSize`.
- `HostRun` — выполнение процесса (wait status / -errno).
- **Также есть catalog-layer** `std.fs` (§4.7): 86 пользовательских обёрток, кроссплатформенные
  stat-декодеры, курсорные итераторы, бинарный/текстовый I/O и константы — над этими же интринсиками.

### 3.12 `std.test` — тестирование
`Assert`, `AssertEq`, `AssertNe`.

### 3.13 v0.3 числовое SIMD & сериализация
`Fma` (hardware `vfmadd213sd`), `Fsqrt` (`sqrtsd`), `RsqrtFast`,
`FloatToBits` / `BitsToFloat` (zero-cost bitcast), `IntToFloat` (`cvtsi2sd`),
`FloatToInt` (`cvttsd2si`), `SwissMatchMask` (SWAR SwissTable control-byte mask),
`EytzingerSearch` (branchless `cmov` + prefetch бинарный поиск),
`Utf8IsValid` (SWAR/SIMD), `StrParseFloat` (Eisel-Lemire).

### 3.14 v0.5 hardware IEEE-754 и atomics
`Fabs`, `Ffloor`, `Fceil`, `Ftrunc`, `Fround`, `Fmin`, `Fmax`, `Copysign`,
`AtomicLoad/Store/FetchAdd/Cas`, `SpinLoopHint`, `Fence`, `GetPid`.

### 3.15 v1.0 128-bit high-half умножение
`MulHi64` (signed `(a*b)>>64` via `imul`), `UMulHi64` (unsigned via `mul`).

### 3.16 MMIO / DMA / IRQ (bare metal, phase-typed)
- Device-capabilities: `DeviceClaim`, `DeviceRelease`.
- MMIO: `MmioRead`, `MmioWrite`.
- Phase-typed linear DMA: `DmaAlloc`, `DmaRead`, `DmaWrite`, `DmaSubmit`,
  `DmaComplete`, `DmaFree`.
- Interrupt controller: `IrqClaim`, `IrqRelease`, `IrqEnable`, `IrqDisable`,
  `IrqAck`, `IrqPending`.

### 3.17 `std.async` — детерминированный cooperative scheduler
- Futures: `SchedSpawn` (spawn(ready_after, value) → Future[int]),
  `SchedPoll`, `SchedValue`, `SchedYield`, `SchedSelect2`, `SchedSelect3`,
  `SchedRun`, `SchedFree`, `SchedCancel` (phase-3 cancellation).
- **Phase-4 реальный async I/O**: `IoFuture` (future bound to fd, resolved via `poll(2)`),
  `IrqFuture` (future bound to IRQ pending-register), `SchedIoPoll` (drives all bound
  futures to readiness — Linux `poll(2)` / Windows `WaitForMultipleObjects` driver).

### 3.18 `std.sched` — детерминированный multi-core (phase-6)
`SchedMmap` (shared anonymous mmap), `SchedFork` (fork), `SchedWait` (waitpid),
`SchedLoad`, `SchedStore` (raw qword shared-memory), `SchedWorkers` (online CPU count).
`SchedWait` остаётся permanent public compatibility: его lowering к any-child
`wait4(-1)` не удаляется. Worker/join lowering compiler-emitted `par_reduce` и
`par_for` этот helper не использует — они join'ят записанные PID через
`__rt_scope_wait_exact`. Явные source-вызовы `std.sched.wait`, включая cached
bounds, сохраняют публичное поведение.
→ Index-partitioned chunks + fixed-order combine = детерминированный результат
независимо от числа workers (см. `src/par_threads_x86.rs`).

### 3.19 `std.chan` — phase-typed channels (phase-3)
`ChanCreate`, `ChanSend`, `ChanReceive`, `ChanClose` (Open→Closed), `ChanFree`.
Linear `Chan[T]` handles, single-slot rendezvous table.

---

## 4. Слой B — Catalog-модули (61), по категориям

Категории: **Text & Encoding**, **Binary & Serialization**, **Math & Numerics**,
**Containers & Bits**, **Algorithms**, **Crypto, Hashing & Compression**, **Systems & OS**,
**Networking & Web**, **Diagnostics & Meta**, **Binary & Container Formats**,
**Data Types & Formats**, **Scientific, Graph & DSP**.

### 4.1 Text & Encoding (9 модулей)

**`std.ascii`** — 18 функций, 1 константа (`ASCII_MAX`)
`is_ascii, is_upper, is_lower, is_alphabetic, is_digit, is_alphanumeric, is_hex_digit,
is_oct_digit, is_whitespace, is_control, is_print, is_graphic, to_upper, to_lower,
hex_to_val, val_to_hex_upper, val_to_hex_lower, eql_ignore_case_byte`

**`std.unicode`** — 12 функций, 2 константы (`REPLACEMENT_CHAR=65533`, `MAX_CODEPOINT=1114111`)
`utf8_byte_seq_len, is_continuation_byte, is_valid_scalar, utf8_encode_len, utf8_decode2,
utf8_decode3, utf8_decode4, utf16_is_surrogate, utf16_is_high_surrogate,
utf16_is_low_surrogate, utf16_combine_surrogates, utf8_count_codepoints`

**`std.base64`** — 9 функций, 1 константа (`PAD_CHAR`)
RFC 4648 Standard & URL-safe: `encoded_len, encoded_len_no_pad, decoded_max_len,
encode_sextet, encode_sextet_url, decode_char, decode_char_url, is_valid_char,
pack_triplet_sextets`

**`std.fmt`** — 1 тип (`Io`), 22 функции
`count_digits10, count_digits_hex, count_digits_bin, count_digits_oct, count_digits_base,
digit_to_char, char_to_digit, pad_needed, center_left_pad, center_right_pad, align_pad, repeat_count,
bytes_to_kib_ceil, bytes_to_human_unit, bytes_to_human_exp, bytes_to_human_value,
thousands_sep_count, thousands_leading_group, float_sci_exp, float_eng_exp,
int_radix_char_count, max_int_digits`

**`std.zon`** — 4 функции (Zig Object Notation валидаторы)
`is_ident_start, is_ident_cont, has_dot_brace_prefix, count_fields_hint`

**`std.csv`** — 2 функции (RFC 4180)
`count_columns, needs_quotes`

**`std.ini`** — 3 функции
`is_section, is_comment, eq_pos`

### 4.2 Binary & Serialization (1 модуль)

**`std.leb`** — 9 функций, 1 константа (`MAX_LEB64_BYTES`)
ULEB128/SLEB128/ZigZag: `zigzag_encode, zigzag_decode, uleb128_size, sleb128_size,
encode_uleb128, decode_uleb128_val, decode_uleb128_bytes, encode_sleb128,
decode_sleb128_val`

### 4.3 Math & Numerics (3 модуля)

**`std.math`** — 29 функций, 2 константы (`GOLDEN_RATIO_BITS`, `SQRT2_MICRO`)
`signum, ilog2, ilog10, div_floor, div_trunc, div_exact, mod_floor, rem_euclid,
div_euclid, align_up, align_down, is_aligned, midpoint, lerp_f64, smoothstep,
deg_to_rad, rad_to_deg, exp_approx, ln_approx, sin_rad, cos_rad, atan_approx,
sigmoid, mod_inv, totient, is_square, catalan, lucas, tribonacci`
(+ native-часть в §3.3: `abs, min, max, clamp, pow, isqrt, gcd, lcm, ...`)

**`std.rand`** — 1 тип (`Random`), 16 функций
`xorshift64star, pcg32_step, pcg32_output, wang_hash64, mulberry32, wang_hash32,
next_bool, next_u32, next_float01, reseed, next_int_range, pick_index,
chance, sample_two, fill_slice, shuffle_slice`

**`std.simd`** — 5 функций (SWAR 8x8-bit)
`suggest_vector_len_i64, suggest_vector_len_u8, swar_splat_u8, swar_add_u8x8,
swar_has_zero_byte`

### 4.4 Containers & Bits (7 модулей)

**`std.bit_set`** — 4 типа (`BitStack, StaticBitSet, DynamicBitSet, DynamicBitSetUnmanaged`),
18 функций, 1 константа (`WORD_BITS`)
`gray_encode, gray_decode, hamming_distance, extract_bits, pdep_u64, pext_u64,
morton2d_encode, morton2d_decode_x, morton2d_decode_y, bit_stack_push,
bit_stack_pop_bits, bit_stack_peek, dyn_set, dyn_unset, dyn_toggle, dyn_is_set,
dyn_count, dyn_find_first_set`

**`std.array_list`** — 5 типов (`ArrayList, ArrayListUnmanaged, ArrayListAligned,
ArrayListAlignedUnmanaged, MultiArrayList`), 11 функций, 1 константа (`INITIAL_CAP`)
`next_capacity, push, pop, insert_at, swap_remove, ordered_remove, index_of,
contains, soa_push, soa_find_key, soa_sum_vals`

**`std.hash_map`** — 8 типов (`HashMap, HashMapUnmanaged, AutoHashMap,
AutoHashMapUnmanaged, StringHashMap, StringHashMapUnmanaged, BufMap, BufSet`),
9 функций, 3 константы (`SLOT_EMPTY, SLOT_USED, SLOT_TOMB`)
`init_table, put, get_or, contains, remove, count, str_put, str_get_or, str_contains`

**`std.array_hash_map`** — 3 типа (`ArrayHashMapUnmanaged,
AutoArrayHashMapUnmanaged, StringArrayHashMapUnmanaged`), 4 функции
`put, get_or, index_of_key, swap_remove_key`

**`std.static_string_map`** — 2 типа (`StaticStringMap, StaticStringMapWithEql`), 3 функции
`key_digest, lookup_hash, lookup_ci`

**`std.deque`** — 7 типов (`Deque, RingBuffer, PriorityQueue, PriorityDequeue,
SinglyLinkedList, DoublyLinkedList, Treap`), 12 функций
`ring_push_back, ring_get, pq_push_min, pq_peek_min, pq_pop_min_len, pdq_peek_min,
pdq_peek_max, pdq_remove_min, pdq_remove_max, sll_push_head, sll_sum, treap_priority`

**`std.enums`** — 3 типа (`EnumSet, EnumArray, EnumMap`), 10 функций
`set_empty, set_full, set_insert, set_remove, set_toggle, set_contains, set_union,
set_intersect, set_diff, set_count`

### 4.5 Algorithms (1 модуль)

**`std.sort`** — 9 функций
`is_sorted, insertion_sort, heapsort, lower_bound, upper_bound, binary_search_slice,
reverse_slice, min_in_slice, max_in_slice`

### 4.6 Crypto, Hashing & Compression (3 модуля)

**`std.hash`** — 14 функций, 2 константы (`XXH_PRIME64_1`, `MOD_ADLER`)
`xxhash64_avalanche, murmur3_fmix64, murmur3_fmix32, adler32_str, djb2_str, sdbm_str,
fibonacci_index, combine, crc32_str, crc32c_str, fnv1a64_str, fnv1a32_str, maphash64_str,
xor_fold64`

**`std.crypto`** — 12 функций, 1 константа (`SHA256_IV0`)
`rotr32, sha256_ch, sha256_maj, sha256_sigma0, sha256_sigma1, sha256_cap_sigma0,
sha256_cap_sigma1, constant_time_select, constant_time_is_zero, xtea_encrypt_u64,
xtea_decrypt_u64, poly1305_clamp_lo`

**`std.compress`** — 9 функций
`rle_encode, rle_decode, delta_encode, delta_decode, lz4_hash4, lz4_compress_bound,
zlib_make_header, zlib_valid_header, bitpack_bits_needed`

### 4.7 Systems & OS (8 модулей)

**`std.heap`** — 5 функций, 1 константа (`PAGE_SIZE`)
`page_size, pages_needed, bump_next, slab_size_class, buddy_order`

**`std.atomic`** — 1 тип (`Thread`), 5 функций, 1 константа (`CACHE_LINE`)
`ticket_pack, ticket_serving, ticket_next, seqlock_is_valid_read, backoff_spins`

**`std.tz`** — 4 типа (`Tz, DateTime, Duration, Instant`), 9 функций, 2 константы
(`NS_PER_SEC`, `SEC_PER_DAY`)
`is_leap_year, days_in_month, days_from_civil, civil_year_from_days, day_of_week,
apply_utc_offset_mins, hhmm_to_mins, ns_to_ms, ms_to_ns`
(Howard Hinnant proleptic Gregorian calendar)

**`std.path`** — 17 функций (zero-allocation)
`is_sep, is_absolute, basename, dirname, extension, filename, strip_extension, has_extension,
extension_index, last_index_of_sep, has_trailing_sep, is_hidden, depth, common_prefix,
compare_order, leading_sep_count, is_root`

**`std.posix`** — 1 тип (`DynLib`), 3 функции, 10 констант
`is_retryable_errno, wexitstatus, wifexited`
`STDIN_FILENO, STDOUT_FILENO, STDERR_FILENO, O_RDONLY, O_WRONLY, O_RDWR, O_CREAT,
O_TRUNC, SIGINT, SIGTERM`

**`std.os`** — 3 функции, 3 константы
`linux_sys_write, linux_sys_exit_group, prot_rw`
`PROT_READ, PROT_WRITE, PROT_EXEC`

**`std.process`** — 2 типа (`Progress, Build`), 2 функции, 4 константы
`progress_pct, is_success_exit`
`EX_OK, EX_USAGE, EX_DATAERR, EX_SOFTWARE`

**`std.c`** — 4 функции (LP64/LLP64 C ABI)
`sizeof_int, sizeof_long, sizeof_ptr, max_align`

**`std.start`** — 2 функции
`default_mxcsr_ftz_daz` (инит MXCSR: FTZ+DAZ, RN), `abi_stack_alignment`

**`std.fs`** — 86 функций, 23 константы (кроссплатформенный: Linux + Windows)
Host-border-обёртки над интринсиками `std.fs` (§3.11): `open, open_dir, create, close,
read_byte, write_byte, read, write, seek, truncate, read_dir, mkdir, remove, rename,
rename_new, chmod`. Информация о путях: `exists, size, write_text, read_text`.
Декодирование stat — **кроссплатформенное** (платформа определяется по magic-слову в
буфере): Linux — 144-byte `struct stat` (dev@0, inode@8, links@16, mode@24, uid@28,
gid@32, rdev@36, size@48, blksize@56, blocks@64, atim@72, mtim@88, ctim@104);
Windows — 64-byte GWM1-рекорд (attributes@8, file_index@16, size@24, links@32,
FILETIME creation@40 / access@48 / write@56).
Поля stat: `stat_size, stat_mode, stat_type, stat_permissions, stat_inode, stat_links,
stat_uid, stat_gid, stat_dev, stat_rdev, stat_blksize, stat_blocks, stat_atime,
stat_mtime, stat_ctime`. Проверки типа: `stat_is_file, stat_is_dir, stat_is_symlink,
stat_is_fifo, stat_is_char_dev, stat_is_block_dev, stat_is_socket, stat_is_unknown`.
Утилиты режима (pure): `mode_has_bits, mode_is_readable, mode_is_writable,
mode_is_executable` (биты 0o444/0o222/0o111 по всем трём группам).
Утилиты типа пути (lstat + проверка): `is_file, is_dir, is_symlink, file_type`.
Унифицированные lstat/fstat-обёртки: `lstat_size, lstat_type, lstat_is_file,
lstat_is_dir, lstat_is_symlink, fstat_size, fstat_type, fstat_is_file, fstat_is_dir,
fstat_is_symlink`.
Seek: `tell, seek_start, seek_cur, seek_end`.
Буферизованный I/O: `read_all` (заполняет буфер до капа/EOF), `write_all` (пишет
count байт с учётом частичных записей), `read_n` (до count байт), `append_bytes`
(открывает, seek-END, пишет).
Файлы: `copy_file` (копирует через буфер, возвращает биты), `truncate_file`.
Текст: `read_line` (первая строка файла), `count_lines` (кол-во строк).
Директории: `dir_count` (общее кол-во non-dot entries).
Бинарный little-endian: `read_u16, read_u32, read_u64, write_u16, write_u32, write_u64`.
Итераторы — **курсорные** (fd + буфер `&mut [u8]` от caller; позиция fd авто-продвигается,
структур-состояния нет): `file_next_byte` (байт или -1 EOF), `file_next_chunk` (кол-во
байт, 0 = EOF), `line_next` (длина строки без `\n`, -1 = EOF), `dir_next` (кол-во
non-dot entries в чанке, 0 = EOF; Linux getdents64 / Windows GWD1, `.`/`..` пропускаются).
Константы: `O_RDONLY, O_WRONLY, SEEK_SET, SEEK_CUR, SEEK_END, REMOVE_FILE, REMOVE_DIR,
FT_UNKNOWN, FT_FIFO, FT_CHAR_DEV, FT_DIR, FT_BLOCK_DEV, FT_REG_FILE, FT_SYMLINK, FT_SOCKET,
S_IFMT, S_IFREG, S_IFDIR, S_IFLNK, S_IFIFO, S_IFCHR, S_IFBLK, S_IFSOCK`.
(+ native-часть в §3.11: `HostOpen, HostRead, HostWrite, ...`)

### 4.8 Networking & Web (3 модуля)

**`std.uri`** — 1 тип (`Uri`), 5 функций (RFC 3986)
`scheme_len, default_port, is_unreserved, percent_encoded_len, decode_pct_pair`

**`std.http`** — 8 функций, 3 константы (`OK, NOT_FOUND, INTERNAL_ERROR`)
`is_informational, is_success, is_redirect, is_client_error, is_server_error,
status_reason, method_id, is_token_byte`

**`std.net`** — 2 типа (`Ipv4Addr, SocketAddrV4`), 9 функций, 1 константа (`LOOPBACK_V4`)
`ipv4_pack, ipv4_octet, ipv4_is_loopback, ipv4_is_private, ipv4_cidr_mask,
ipv4_in_subnet, htons, htonl, checksum16` (RFC 1071)

### 4.9 Diagnostics & Meta (10 модулей)

**`std.log`** — 4 функции, 4 константы
`info, warn, err, level_priority`; `LEVEL_ERR, LEVEL_WARN, LEVEL_INFO, LEVEL_DEBUG`

**`std.debug`** — 2 функции
`dump_hex, expect_non_negative`

**`std.testing`** — 3 функции
`expect_approx_eq_abs, expect_in_range, slices_equal`

**`std.builtin`** — 2 типа (`Target, Options`), 4 функции, 3 константы
`word_bits, is_little_endian, is_release, simd_bits`; `GOLDA_MAJOR, GOLDA_MINOR, GOLDA_PATCH`

**`std.meta`** — 3 функции
`backing_bytes_for_bits, max_unsigned_for_bits, min_signed_for_bits`

**`std.valgrind`** — 1 функция
`running_on_valgrind`

**`std.zig`** — 2 функции, 1 константа (`MAX_BITINT_BITS`)
`is_valid_bitint_width, c_abi_bytes`

**`std.lang`** — 3 функции, 1 константа (`LL1_LOOKAHEAD_K`)
`ll1_conflicts, is_unsafe_allowed, superopt_pillars`

### 4.10 Binary & Container Formats (10 модулей)

**`std.elf`** — 3 функции, 5 констант (`ELF_MAGIC_LE, EM_X86_64, EM_AARCH64, EM_RISCV, PT_LOAD`)
`is_elf_magic, is_wx_compliant, align_vaddr`

**`std.coff`** — 3 функции, 4 константы (`IMAGE_DOS_SIGNATURE, IMAGE_NT_SIGNATURE,
MACHINE_AMD64, MACHINE_ARM64`)
`is_mz_magic, is_pe_magic, align_section`

**`std.macho`** — 1 функция, 3 константы (`MH_MAGIC_64, LC_SEGMENT_64, CPU_TYPE_ARM64`)
`is_macho64_magic`

**`std.wasm`** — 2 функции, 4 константы (`WASM_MAGIC_LE, WASM_PAGE_BYTES, SEC_TYPE, SEC_CODE`)
`is_wasm_magic, pages_for_bytes`

**`std.spirv`** — 4 функции, 1 константа (`SPIRV_MAGIC`)
`is_spirv_magic, encode_op, decode_word_count, decode_opcode`

**`std.dwarf`** — 1 функция, 3 константы (`DW_TAG_COMPILE_UNIT, DW_TAG_SUBPROGRAM, DW_ATE_SIGNED`)
`special_opcode`

**`std.pdb`** — 1 функция, 1 константа (`DEFAULT_BLOCK_SIZE`)
`blocks_for_bytes`

**`std.pie`** — 2 функции
`compute_rel32, fits_rel32`

**`std.tar`** — 3 функции, 1 константа (`BLOCK_BYTES`)
`padded_size, blocks_for_file, parse_octal`

**`std.zip`** — 4 функции, 3 константы (`LOCAL_HEADER_SIG, CENTRAL_HEADER_SIG, EOCD_SIG`)
`is_local_file_header, is_eocd_sig, pack_dos_time, pack_dos_date`

### 4.11 Data Types & Formats (3 модуля)

**`std.semver`** — 1 тип (`SemanticVersion`), 6 функций
`pack, major, minor, patch, compare, is_compatible` (Cargo `^`-compatibility)

**`std.uuid`** — 1 тип (`Uuid`), 3 функции (RFC 9562)
`v4_hi, v4_lo, extract_version`

**`std.color`** — 1 тип (`ColorRgba`), 20 функций
`pack_rgba, r, g, b, a, luma_bt709, lerp_channel, from_rgb, luminance, lerp, blend_over,
with_alpha, without_alpha, is_opaque, is_transparent, invert, grayscale, adjust_brightness,
premultiply, hsl_to_rgb`

### 4.12 Scientific, Graph & DSP (4 модуля)

**`std.linalg`** — 7 типов (`Vec2, Vec3, Vec4, Mat2, Quat, Complex, Rational`), 13 функций
`vec2_dot, vec2_cross, vec3_dot, vec3_len, mat2_det, mat2_trace, complex_mul_re,
complex_mul_im, complex_norm_sq, rat_norm_num, rat_norm_den, rat_add_num, rat_add_den`

**`std.stats`** — 2 типа (`RunningStats, Histogram`), 22 функции
`mean_f64, variance_f64, median_sorted, range_span, sum, min_of, max_of, stddev_f64, midrange_f64,
sum_squares_f64, rms_f64, harmonic_mean_f64, skewness_f64, kurtosis_f64, percentile_sorted,
quartile_q1_sorted, quartile_q3_sorted, iqr_sorted, coefficient_of_variation, covariance_f64,
pearson_r, zscore`

**`std.dsp`** — 20 функций
`ema_step, biquad_step, dc_block_step, hann_midpoint, hamming_endpoint, hann_window,
hamming_window, blackman_window, rect_window, triangular_window, goertzel_step,
goertzel_coeff, soft_clip, tanh_approx, hard_clip, db_to_linear, linear_to_db,
midi_to_freq, rms_step, peak_hold`

**`std.graph`** — 4 типа (`DisjointSet, FenwickTree, BloomFilter, LruCache`), 8 функций
`dsu_init, dsu_find, dsu_union, fenwick_add, fenwick_prefix_sum, fenwick_range_sum,
bloom64_insert, bloom64_may_contain`

---

## 5. `@comptime` intrinsics (180) — compile-time билты

Все перечислены в `ALL_COMPTIME_INTRINSICS` (`src/std_catalog.rs`). Используются как
`@name`. Сгруппировано по назначению:

### 5.1 Target, Host, ABI & Source Location (22)
`target_os`, `target_arch`, `target_abi`, `target_endian`, `target_exe_format`,
`pointer_width`, `simd_width_bits`, `cache_line_bytes`, `page_size_bytes`, `cpu_model`,
`is_native`, `cpu_has` (`avx2`, `avx512f`, `bmi2`, `fma`...), `opt_tier`,
`compiler_version`, `version_major/minor/patch`, `is_comptime`, `file`, `line`,
`column`, `fn_name`

### 5.2 Type, Layout, Struct, Enum & Interval Reflection (31)
`type_name`, `size_of`, `bit_size_of`, `align_of`, `min_val`, `max_val`, `is_int`,
`is_signed`, `is_unsigned`, `is_float`, `is_bool`, `is_str`, `is_array`, `is_slice`,
`is_struct`, `is_enum`, `is_linear`, `type_eq`, `array_len`, `field_count`, `has_field`,
`field_offset`, `field_name`, `field_type_name`, `enum_count`, `has_variant`,
`enum_name`, `has_fn`, `has_const`, `has_type`, `option_or`, `interval_lo`, `interval_hi`

### 5.3 Assertions, Diagnostics & Control Hints (8)
`comptime_assert`, `compile_error` (E0405), `unreachable`, `likely`, `unlikely`,
`fast_math`, `ulp_bound`, `black_box`

### 5.4 Numeric, Bitwise, Cast & Overflow Intrinsics (25)
`bit_cast`, `int_cast`, `float_cast`, `truncate`, `clz`, `ctz`, `pop_count`,
`byte_swap`, `bit_reverse`, `rotl`, `rotr`, `abs`, `min`, `max`, `clamp`, `sqrt`,
`fma`, `select` (cmov), `div_trunc`, `div_floor`, `div_exact`, `mod_floor`,
`sat_add`, `sat_sub`, `wrap_add`, `wrap_sub`, `wrap_mul`, `overflow_add`,
`overflow_sub`, `overflow_mul`

### 5.5 Compile-Time Tables, Crypto, Hashing & Static Maps (14)
`comptime_eval`, `bake_table`, `splat`, `embed_str`, `comptime_hash`,
`comptime_wyhash`, `comptime_crc32`, `comptime_sha256_u64`, `comptime_hex`,
`comptime_concat`, `comptime_upper`, `comptime_lower`, `comptime_trim`, `semver_pack`,
`static_str_map`, `max_stack_bytes` (E0510 на рекурсии), `is_irq_safe`

### 5.6 Futamura Projections (6)
`futamura_1`, `futamura_2`, `futamura_3`, `futamura_compile`, `cogen_compiler`,
`cogen_compile`

### 5.7 Binding-Time Analysis & Specialization (4)
`specialize`, `bta_state_vars`, `futamura_opcodes`, `is_futamura_specialized`

### 5.8 Type-Level `@Type` Constructors, Structural Reflection & Traits (12)
`IntFitting`, `UnsignedInt`, `SignedInt`, `TypeOf`, `ElemType`, `FieldType`,
`SelectType`, `field_get`, `variant_tag`, `variant_name_at`, `variant_arity`,
`implements`

### 5.9 Machine-Code & Static Call-Graph Introspection (7)
`code_size_of`, `is_leaf_fn`, `is_zero_alloc`, `is_pure_fn`, `is_branchless`,
`fn_arity`, `call_depth`

### 5.10 Zero-Boilerplate `@derive`, Compile-Time DSL & Binary Embedding (8)
`derive` (Eq, Ord, Hash, Default, Debug, Binary), `fmt`, `print_fmt`, `println_fmt`,
`regex_match`, `regex_find`, `perfect_hash`, `embed_bytes`

### 5.11 Self-Hosting Lexer, UTF-8 & Comptime String Scanner Kit (8)
`ascii_class`, `char_code`, `utf8_seq_len`, `comptime_split_count`, `comptime_split_at`,
`comptime_starts_with`, `comptime_ends_with`, `comptime_find`

### 5.12 Self-Hosting LL(1) Bitset & Memory Alignment Kit (7)
`bitset_set`, `bitset_clear`, `bitset_has`, `bitset_next`, `align_up`, `align_down`,
`is_power_of_two`

### 5.13 Self-Hosting 128-Bit Interval Prover, Magic Division & LEB128/ZigZag Kit (8)
`mul_hi64`, `umul_hi64`, `magic_div_mul`, `magic_div_shift`, `magic_div_add`,
`zigzag_encode`, `zigzag_decode`, `uleb128_len`

### 5.14 Self-Hosting Native Backend Encoders (10)
`x86_rex`, `x86_modrm`, `x86_sib`, `x86_rel32`, `arm64_add_imm`, `rv64_itype`,
`pack_u16_le`, `pack_u32_le`, `pack_u64_le`, `hash_combine`

---

## 6. Подробности реализации

### 6.1 Zero-bloat lazy materialization
- При `import std.math;` frontend кладёт модуль в `loaded_std_modules` и парсит его
  `golda_source` (обычный парсер Golda) — функция `ensure_std_module_loaded`.
- При `import std.*` материализуются **все** модули каталога.
- Типы: при упоминании имени типа `find_module_defining_type` ищет модуль и
  грузит его (`ensure_std_type_loaded`).
- Функции/константы мантятся как `__std_{ns}_{fn}` / `__STD_{NS}_{CONST}`
  (`catalog_mangled_fn` / `catalog_mangled_const`).

### 6.2 Dual execution: comptime + native
- Каждая `pure fn` в `golda_source` либо **оценивается в comptime** при константных аргументах
  (`eval_comptime` в stdlib.rs для нативных, comptime-engine для catalog), либо
  **компилируется в нативный x86-64** через 29-pass superoptimizer (tiers O0–O3).
- Нативные интринсики имеют `is_pure()` — статус сторонних эффектов для
  constant-folding / CSE / copy-propagation.
- `result_interval()` даёт static proof диапазона результата (128-битная интервальная решётка),
  что использует оптимизатор (например, для доказательства `lo>=0` в Div/Rem).

### 6.3 Purity-разделение
Non-pure (и поэтому не fold-аемые): все `Host*` (I/O процесса), `Print*`, `ClockNs`,
`Rdtsc`, `BlackBox`, `Exit`, `GetPid`, `WriteFile`, `FileExists/Size`, `Fence`,
`SpinLoopHint`, atomics, `EmptyBuf/TryResizeBuf/AllocBuf/BufWrite/BufCopy/BufFill/FreeBuf`,
MMIO/DMA/IRQ, scheduler, channels.

### 6.4 Bounded comptime-ввод
`bounded_comptime_inputs` ограничивает folding: ≤100_000 узлов, ≤1 MiB строк,
глубина вложенности ≤64. Предотвращает DoS при компиляции.

### 6.5 Кроссплатформенность
- Нативные host-интринсики: Linux x86-64 (primary), Windows x86-64 (Win64 driver для
  async I/O, `HostRun` B0-encoding).
- Catalog-модули — чистые функциональные, платформонезависимы.
- AArch64/RISC-V64: только явный scalar-subset через `sir_verify` (см. `docs/SAFETY.md`).

---

## 7. Что «висит» в std как потенциальный пласт для оптимизации / доработки

На основе этого справочника, в качестве candidates для будущих работ (не сделано):

1. **Покрытие оптимизаций деления** — нативный magic-деление работает для `for`-циклов с
   `lo>=0`; `while`-циклы пропускают (нужен refinement-type проход). Catalog-модуль `std.math`
   (`div_floor`, `mod_floor`, `rem_euclid`...) делает это через обычный вызов — интересно
   проверить, fold-аются ли они при константных аргументах.
2. **`std.sort` / `std.sort`-подобные алгоритмы** — сейчас `heapsort`/`insertion_sort`
   в каталоге; если есть SIMD-массивные оптимизации, можно добавить introsort/quicksort.
3. **`std.compress`** — RLE/Delta нативны, но `lz4_hash4`/`bitpack_bits_needed` — утилиты;
   можно дополнить реальным LZ4-компрессором.
4. **`std.graph`** — LruCache/BloomFilter только обёртки; можно расширить API.
5. **`@comptime` strings** — есть scanner kit; можно добавлять `@comptime` regex-компиляцию
   (regex_match уже есть).
6. **async** — `io_poll` driver есть; можно добавлять `epoll`/`kqueue`-оптимизированные paths.
7. **Каталог** — `std_catalog.rs` header устаревший (92 vs 180 intrinsics); стоит
   **обновить заголовок и подсчитать статистику на лету** (`total_catalog_fns()` etc. уже есть).

---

*Документ сгенерирован автоматически из исходников на HEAD `bbb3f41` (branch
`arena/71fcdfe9-golda67`). Если нужны уточнения по конкретной функции — смотри
`src/stdlib.rs` (нативные) и `src/std_catalog.rs` (`golda_source` каждой модуля).*
