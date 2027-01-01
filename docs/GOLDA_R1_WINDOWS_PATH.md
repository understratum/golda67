# R1 этап 5 — Windows no-follow paths / publication (пятый increment)

**Этап 5 — IN_PROGRESS. Actual Windows native — NOT_RUN.**
Продолжение [descriptor metadata / random access](GOLDA_R1_WINDOWS_METADATA.md).
Добавлены `host_lstat`, `host_mkdir`, `host_remove`, `host_rename_new` для Windows
x86-64. Это ограниченный runtime increment, **не завершение R1 и не перенос
компилятора на Golda**.

## Что реализовано

- [`windows_path.gld`](../runtime/host/windows_path.gld): WindowsPathMetadata,
  checked GWP1 decoder, консервативная классификация reparse points,
  provider-scoped identity, Result wrappers и `windows_publication_finish`.
- [`path_probe.gld`](../selfhost/r1/windows/path_probe.gld): Unicode directory и
  staging/destination paths, binary data, close-before-publication, collision
  cleanup, work-error cleanup, identity до/после rename, живые GPR/FP значения.
- [`windows_path_x86.s`](../runtime/host/windows_path_x86.s): временный B0 encoding
  template; [`generator`](../selfhost/tools/generate_windows_path.py) проверяет
  4 helpers / 38 PC32 relocations. Generated
  [`Rust bytes`](../src/windows_path_x86.rs) не требуют assembler при Cargo build
  или выполнении Golda binary. Template/generator/Rust encoder подлежат переносу
  в Golda на R7/R10, а не считаются Golda implementation.
- PE import table расширена с 20 до 25 KERNEL32 imports, без внешнего linker для
  создаваемых `.exe`: CreateDirectoryW, DeleteFileW, RemoveDirectoryW, MoveFileExW,
  GetFileInformationByHandleEx. Независимый PE parser проверяет 208-byte IAT,
  terminators и непересечение таблиц. Import block по-прежнему 1024 bytes.

## Контракты и ограничения

### Metadata: GWP1, не Linux stat и не GWM1

`host_lstat(path, output)` возвращает **72** либо отрицательный normalized errno.
Output должен быть инициализированным mutable byte slice. Короткий output: -22.
Пишутся ровно 72 bytes; prefix/tail соседних slices не меняются. На обычной ошибке
caller output не меняется вообще: данные собираются в private stack record,
проверяются, временный HANDLE закрывается, UTF-16 allocation освобождается, и
только затем публикуется record.

| Offset | Поле | Представление |
|---:|---|---|
| 0 | magic | `GWP1` / LE u32 `0x31505747` |
| 4 | extent | u32 72 |
| 8 | attributes | u32 из FileAttributeTagInfo |
| 12 | volume serial | u32 |
| 16 | classic file index | u64, high/low DWORD объединены без потерь |
| 24 | size | nonnegative i64; overflow: -75 |
| 32 | links | u32 |
| 36 | object kind | u32 1: disk object, **включая directories/reparse**, не regular-file proof |
| 40, 48, 56 | creation/access/write time | raw u64 FILETIME, 100 ns с 1601 года |
| 64 | reparse tag | u32, неизвестные теги остаются opaque |
| 68 | policy version | u32 1: final-component no-follow policy |

Открытие: CreateFileW(FILE_READ_ATTRIBUTES, share read/write/delete,
OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).
GetFileType должен подтвердить disk object; затем читаются
GetFileInformationByHandle и GetFileInformationByHandleEx(FileAttributeTagInfo).
Не поддерживающий эти запросы provider возвращает ошибку, **не fallback с follow**.

`windows_path_is_regular` не принимает directory/device/reparse attributes и
любой ненулевой reparse tag. `windows_path_is_directory` также отвергает reparse.
Symlink, junction, cloud/provider-specific и неизвестные tags не превращаются
в обычный source file. Raw tag сохраняется без навязывания POSIX file mode.

**No-follow относится только к последнему компоненту обычного Windows path.**
Предыдущие компоненты разрешаются ОС; namespace/device/ADS aliases, Win32
normalization, регистр, sharing, ACL и provider behavior не эмулируются как POSIX.
Пустой path, interior NUL и завершающие `/` или `\\` отвергаются (-22), чтобы
trailing-separator traversal не выдавался за no-follow. В частности, metadata
корня с завершающим separator этим интерфейсом не поддерживается.
Это **не sandbox и не защита от TOCTOU**. Передача metadata не делает последующий
`host_open` атомарным no-follow открытием. Integrated Windows source loader ещё
не готов; связывать эти две операции как безопасный loader пока нельзя.

Identity `(volume_serial, classic_64_bit_file_index)` filesystem/provider-scoped,
может переиспользоваться и не является глобальным ID или security capability.
FILETIME — не Unix nanoseconds. POSIX permissions/uid/gid здесь не обещаны.

### Directory / removal / publication

Все paths проходят counted UTF-8 validation, interior-NUL check и strict
MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS). На rename **оба** inputs
проверяются до allocation/mutation. Лимиты: 131068 input bytes, до 32766 UTF-16
units; фактические Windows path/provider limits могут быть строже.

- `host_mkdir(path, mode)` → CreateDirectoryW с default inherited DACL. Mode в
  пределах 0..511 принимается и **маскируется до нуля**: `dwFlagsAndAttributes` —
  attribute word, а не permission word, и передача 0o700 дала бы
  FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_ARCHIVE. Mode >511/отрицательный: -22
  (как Linux mkdir(2)). POSIX permissions на Windows не применяются и не
  эмулируются — каталог наследует DACL родителя; измеряется "создан и виден",
  не биты mode. `host_chmod` остаётся E0902.
- `host_remove(path, 0)` → DeleteFileW; flag 1 → RemoveDirectoryW; другие,
  включая high-bit значения, -22. Нет recursion, chmod/readonly обхода или
  принудительного удаления nonempty directories. Junction удаляется как junction,
  не как дерево назначения.
- `host_rename_new(source, destination)` → MoveFileExW **flags=0**. Нет
  REPLACE_EXISTING, COPY_ALLOWED, fallback copy/delete или legacy replace rename.
  Self-rename (источник и цель — одно имя, в любом регистре) отказывает **-17**
  до всякой мутации: `lstrcmpiW` по обоим сконвертированным wide-путям, тот же код,
  который возвращает Linux `renameat2(..., RENAME_NOREPLACE)`. Не покрыто: 8.3
  aliases и имена, отличающиеся trailing dot/space; лингвистическое сравнение
  lstrcmpiW может посчитать равными и некоторые Unicode-нормализации (отказ —
  fail closed).
  Collision: -17; cross-volume: -18; sharing violation: -16; прочие неизвестные
  ошибки: -5. Отдельные -2/-13/-20/-28/-36/-39/-84/-95 также нормализуются явно.
- `windows_publication_finish` закрывает staging fd **один раз**, затем делает
  no-replace rename; при ошибке удаляет только caller-owned staging name и
  возвращает primary status отдельно от cleanup error. При work error не делает
  rename. Требуются разные staging/destination names и private/trusted parents
  на одном volume. Self-rename / case aliases не являются способом проверить
  no-clobber. Нет hostile-directory race defense, fsync/durability, universal
  filesystem atomicity или crash-transaction guarantee.
- Временные memory/HANDLE resources освобождаются перед обычным return.
  Неуспешный CloseHandle/VirtualFree для private path resource → ExitProcess(103),
  без retry и ложного успешного return. Для metadata при этом output не
  публикуется. Для mutating calls это **не rollback**: операция ОС могла уже
  завершиться до fatal cleanup; оставшиеся resources освобождает teardown ОС.

`host_open_dir`, `host_read_dir`, legacy replacing `host_rename`, `host_run`,
`host_chmod` и clock по-прежнему не разблокированы для Windows. AArch64/RISC-V
host capability restrictions и обязательные type/init/effect verifiers сохранены.
Linux ABI, 144-byte stat, mkdir permissions и rename semantics не изменялись.

## Проверки и воспроизведение

[`windows_path_tests.rs`](../tests/windows_path_tests.rs) создаёт **224 images**:
28 cases × O0–O3 × normal/diagnostic. Из них **48 native-eligible**, остальные
176 — raw/fault scenarios только для инструментированного стенда. Два новых
случая — `self_rename` и `case_self_rename`: no-replace publication отказывает
`-17` на имени, которое указывает на тот же файл (тот же код или другой регистр),
и стенд проверяет, что до этого отказа не было ни одной мутации. `bounds`
добавил `host_mkdir(...,448)==0`, повтор `-17` и `host_mkdir(...,511)==0` с
последующим удалением, а стенд явно утверждает `dwFlagsAndAttributes == 0`.

Независимый [`CPU/WinAPI стенд`](../tests/support/windows_path_emulate.py) проверяет
high HANDLE/volume/index/FILETIME bits, >4 GiB metadata size без большой allocation,
UTF-16 lengths/terminators, Win64 stack/home space, poisoning volatile GPR/SIMD,
отсутствие Linux syscall, неизменность назначения/источников при fault, освобождение
resources, no-clobber flags, partial private API writes и publication-after-cleanup.
Fatal cleanup cases ожидают exit 103, untouched output и ресурсы до OS teardown,
а не ложное «нулевых leaks» при невозможном cleanup.

Native fixtures автоматически создаются Rust B0 test harness: binary/hardlink
identity, Unicode publication/collision, directory lifecycle, **junction и dangling
junction** через `cmd /D /C mklink /J` (без запроса symlink privilege). Junction
rename/removal не должен затронуть target contents. Symlink-specific native
fixture и arbitrary provider tags этим gate не аттестованы: unknown-tag policy
проверяется decoder/shim cases. Никаких ручных сверок всех файлов не требуется.

На actual Windows x86-64 из корня checkout:

```powershell
python selfhost/tools/windows_path_native_gate.py
```

Нужны Python, Rust/Cargo и Windows linker для временного B0 test runner, **не**
для Golda executable в production. Gate требует 3 прошедших Rust tests, ровно
208 manifest records, 48 уникальных native markers, правильные case/exit/path
contracts и неизменившиеся source hashes. Linux gate отказывает с exit 2
`NATIVE_WINDOWS_REQUIRED`, а не засчитывает cross-compile как native PASS.
Выход: `tmp_bench/windows_path/native.json`, stdout/stderr и manifest/image hashes.
Workflow [windows-memory.yml](../.github/workflows/windows-memory.yml) дополнен
пятым native gate и сбором evidence даже при failure. CI не запускался.

Локально на Linux:

```sh
python3 selfhost/tools/generate_windows_path.py --check
cargo test --test windows_path_tests
PYTHONPATH=.local/windows-test-deps python3 tests/support/windows_path_emulate.py
python3 -m unittest discover -s selfhost/tools -p 'test_*.py'
```

Unicorn 2.1.4 нужен только для временного CPU стенда. Ни Python, ни assembler,
ни Unicorn не вызываются production Golda executable.

## Evidence этого increment

- [Свежий regression receipt](GOLDA_R1_WINDOWS_PATH_RECEIPT.json) и
  [сохранённый path CPU/WinAPI receipt](GOLDA_R1_WINDOWS_PATH_EMULATION.json)
  описывают этот increment; receipts прошлых increments оставлены историческими.
- Полная Linux Rust регрессия: **719 debug + 719 release PASS**,
  **0 failed / 0 ignored** в обоих profiles. Свежий baseline: **287 records /
  282 source hashes**, stable sources и независимый receipt verifier PASS.
- Golda matrix: **164 records / 41 entrypoints / 1404 test executions PASS**
  на O0–O3. Raw evidence: `tmp_bench/r1_windows_path/golda_tests.json`.
- Python tooling: **82 PASS**, включая negative native-gate validation.
- CPU/WinAPI: path **208/208**, descriptor metadata **112/112**, context
  **176/176 + 128 quoting executions**, file **160/160**, memory **56/56 PASS**.
  Это **не actual Windows execution**.
- Rewrite ledger: **173 rows**, **56 Golda R1 assets**. По сравнению с предыдущим
  metadata snapshot изменены только существующие compiler files
  `src/{lib,codegen_x86_64,pe64,stdlib}.rs` и добавлен `src/windows_path_x86.rs`;
  frontend/verifiers/optimizers не ослаблялись и не менялись ради тестов.
- Generated encodings `--check`, ledger `--check`, source/image hashes и
  output/target guard tests проверяются отдельно от native acceptance.

## Незавершённое

Actual Windows native results для всех пяти increments по-прежнему **NOT_RUN**.
Этап 5 и full R1 остаются открыты: directory iteration, безопасное связывание
source path policy с открытием/identity, process launch/wait/capture, integrated
Windows project driver, large packed-byte OS-backed storage/stack probing,
large-input/resource-exhaustion и integrated Linux+Windows acceptance. Готовность
runtime не означает self-hosting; source→executable compiler переносится на R4–R7.
