# R1 этап 5 — Windows directory iteration (шестой increment)

**Этап 5 — IN_PROGRESS. Actual Windows native — NOT_RUN.**
Продолжение [Windows paths/publication](GOLDA_R1_WINDOWS_PATH.md): каталоги теперь
читаются через обычные Windows HANDLE-запросы, а не через Linux `getdents64`.
Это ограниченный runtime increment, **не завершение R1, не directory/path parity
и не перенос компилятора на Golda**.

## Что реализовано

- [`windows_directory.gld`](../runtime/host/windows_directory.gld): `GWD1`
  one-record decoder, `Result` wrappers и проверенные hints для attributes.
  `.`/`..` не обрабатываются: caller должен их явно пропускать.
- [`directory_probe.gld`](../selfhost/r1/windows/directory_probe.gld): Unicode
  listing, смена 64 KiB-границы чтения, короткое буферное чтение без потери
  pending записи, кэширование EOF, запрет простых file API для directory fd и
  проверка закрытия.
- [`windows_directory_x86.s`](../runtime/host/windows_directory_x86.s): временный
  B0 encoding template; [`generator`](../selfhost/tools/generate_windows_directory.py)
  проверяет 3 helper-процедуры и 27 PC32 relocations. Generated
  [`Rust bytes`](../src/windows_directory_x86.rs) не требуют assembler при
  Cargo build или выполнении Golda binary. Template/generator/Rust encoder подлежат
  переносу в Golda на R7/R10, а не считаются Golda implementation.
- PE import table не расширяется: все directory-запросы используют уже добавленные
  для path 25 KERNEL32 imports (`CreateFileW`, `GetFileInformationByHandleEx`,
  `CloseHandle`, `VirtualAlloc`, `VirtualFree`).

## Контракты и ограничения

### Descriptor namespace и GWD1

`host_open_dir` публикует **отдельный namespace** descriptor `256..383`.
Обычные file descriptors остаются `3..255`; directory descriptor нельзя передать
в `host_read`, `host_write`, `host_seek` или `host_truncate` — это возвращает `-9`.
Указатель на descriptor table изолирован от ordinary-file table.

`host_open_dir(path)`:

- строгая counted UTF-8 path, непустая, без interior NUL;
- `CreateFileW(access=0x81, share=7, OPEN_EXISTING, flags=0x02200000)`;
- `FILE_FLAG_BACKUP_SEMANTICS`; не поднимается `FILE_FLAG_OPEN_REPARSE_POINT`,
  так как последний компонент должен быть реальным disk directory;
- parent components разрешаются ОС обычным образом; это **не sandbox**;
- descriptor slot публикуется только после успешной проверки; ошибка
  закрывает HANDLE и освобождает scratch; failure cleanup → ExitProcess(103).

`host_read_dir(fd, output)`:

- output `24..131092` bytes; directory fd обязателен;
- вызывает `GetFileInformationByHandleEx(FileFullDirectoryInfo)` с 65 536-byte
  scratch; NULL и другая поверхность 64 KiB — это аппаратный блок;
- Windows `FILE_FULL_DIR_INFO` раскладка по авторитетным WinSDK metadata:
  `NextEntryOffset=0`, `FileAttributes=56`, `FileNameLength=60`,
  `FileName=68`; `FileIndex` и timestamps остаются opaque;
- каждое вызов возвращает **ровно одну** validated GWD1-запись. Strict
  UTF-16→UTF-8 conversion (`flags=0x80`) отклоняет malformed/surrogates;
- record: 24-byte LE header + UTF-8 name.

| Offset | Поле | Представление |
|---:|---|---|
| 0 | magic | `GWD1` / LE u32 `0x31445747` |
| 4 | extent | u32, равно использованному output |
| 8 | attributes | u32 hint из `FILE_FULL_DIR_INFO` |
| 12 | name length | u32 `extent - 24` |
| 16 | kind | u32 1: directory record |
| 20 | policy | u32 1: handle-based directory iteration |
| 24 | name | strict UTF-8, без NUL, `/`, `\` |

- EOF: `0`; ошибка API/decoder: отрицательный normalized errno.
- при EOF/terminal ошибке output не трогается; ошибка **latched** до close,
  чтобы caller не пропускал записи.
- `-34` (`ENOBUFS`) означает, что в output не уместилась pending запись: запись
  сохраняется, output не меняется, caller может повторить чтение большим буфером.
- records не guaranteed order и не snapshot; names/attributes — hints для
  classification, **не certificate** для безопасного последующего open.

Attributes:

- `windows_directory_entry_is_directory`: `FILE_ATTRIBUTE_DIRECTORY`;
- `windows_directory_entry_is_regular`: без `FILE_ATTRIBUTE_DIRECTORY`,
  `FILE_ATTRIBUTE_REPARSE_POINT` и других non-regular flags;
- `windows_directory_entry_is_reparse`: `FILE_ATTRIBUTE_REPARSE_POINT`.

Unknown provider tags/identity не эмулируются как POSIX. Reparse tags не
превращаются в directory/regular proof.

`host_close(fd)`:

- descriptor retired до `CloseHandle`; `VirtualFree` scratch;
- если retire/cleanup fails → ExitProcess(103), без ложного успешного return;
- после close descriptor становится `-9`; ordinal HANDLE может существовать до
  OS teardown, если `CloseHandle` failed.

## Проверки и воспроизведение

[`windows_directory_tests.rs`](../tests/windows_directory_tests.rs) создаёт **272
images**: 34 cases × O0–O3 × normal/diagnostic. Из них **56 native-eligible**
(`listing`, `bounds`, `open_policy`, `empty`, `many`, `reuse`, `slots`), остальные
216 — raw/fault scenarios для инструментированного стенда. Native test
автоматически сравнивает 900 unique names, attributes, supplementary Unicode,
junction rejection и descriptor reuse; ручная сверка файлов не нужна.

Независимый [`CPU/WinAPI стенд`](../tests/support/windows_directory_emulate.py)
сворачивает неупорядоченные 64 KiB-пакеты `FILE_FULL_DIR_INFO`, проверяет
ownership, Win64 ABI, volatile clobbering, cleanup/latching/EOF, malformed record
и conversion faults. Fatal cleanup cases ожидают exit 103 и оставляют ресурсы
до OS teardown, а не ложно заявляют о zero leak.

На actual Windows x86-64 из корня checkout:

```powershell
python selfhost/tools/windows_directory_native_gate.py
```

Gate проверяет 3 прошедших Rust tests, ровно 272 manifest records, 56 уникальных
native markers, case/exit/path contracts и неизменившиеся source hashes. Linux gate
отказывается exit 2 `NATIVE_WINDOWS_REQUIRED` и не засчитывает cross-compile.
Выход: `tmp_bench/windows_directory/native.json`. Workflow
[windows-memory.yml](../.github/workflows/windows-memory.yml) дополнен шестым
native gate и сбором evidence даже при failure. CI не запускался.

Локально на Linux:

```sh
python3 selfhost/tools/generate_windows_directory.py --check
cargo test --test windows_directory_tests
PYTHONPATH=.local/windows-test-deps python3 tests/support/windows_directory_emulate.py
python3 -m unittest discover -s selfhost/tools -p 'test_*.py'
```

Unicorn, Python и Cargo нужны только для временного B0 test runner. Production
Golda executable не зависит от них.

## Evidence этого increment

- [Свежий regression receipt](GOLDA_R1_WINDOWS_DIRECTORY_RECEIPT.json) и
  [CPU/WinAPI directory receipt](GOLDA_R1_WINDOWS_DIRECTORY_EMULATION.json)
  описывают этот increment; receipts прошлых increments оставлены историческими.
- Полная Linux Rust регрессия: **721 debug + 721 release PASS**,
  **0 failed / 0 ignored** в обоих profiles. Свежий baseline: **287 records /
  291 source hashes**, stable sources и независимый receipt verifier PASS.
- Golda matrix: **172 records / 1420 test executions PASS** на O0–O3. Raw evidence:
  `tmp_bench/r1_windows_directory/golda_tests.json`.
- Python tooling: 99 PASS, включая negative native-gate validation.
- CPU/WinAPI: directory **272/272**, path 208/208, metadata 112/112, context
  176/176 + 128 quoting executions, file 160/160, memory 56/56 PASS. Это
  **не actual Windows execution**.
- Rewrite ledger обновлён: **180 rows**, **58 Golda R1 assets**; включая directory template/generator/Rust,
  runtime contract, probe, Rust image harness и CPU-wall. Frontend/verifiers/
  optimizers не ослаблялись и не менялись ради тестов.

## Незавершённое

Actual Windows native results для всех шести increments по-прежнему **NOT_RUN**.
Этап 5 и full R1 остаются открыты: process launch/wait/capture, integrated
Windows project driver, связывание path/identity policy с открытием, large packed
byte storage/stack probing, large-input/resource-exhaustion и integrated
Linux+Windows acceptance. Готовность runtime не означает self-hosting;
source→executable compiler переносится на R4–R7.
