# std.heap: текущий этап расширения

Этот этап добавляет 36 функций каталога: `try_alloc` и 35 проверяемых вычислений размеров, диапазонов, выравнивания, страниц, слотов и bump-разметки. Это **не** 36 реализаций аллокаторов и не завершение цели примерно в 100 полезных функций. Имеющиеся `alloc`/`free` и новые имена `empty_buf`, `try_resize_buf`/`try_resize`, `buf_len`, `buf_read`, `buf_write`, `buf_slice`/`slice_from_buf`, `buf_copy`/`copy`, `buf_fill`/`fill` — имена уже существующих внутренних операций, а не новые алгоритмы.

## Выделение

`std.heap.try_alloc(words, status)` создаёт пустого владельца и передаёт его в `try_resize_buf`. `words` — количество 64-битных слов, не байтов. `status` — инициализированный изменяемый срез минимум из одного `int`, первый элемент заполняется кодом результата. `0` означает успех; невалидный размер — `-22`, переполнение — `-75`, ошибка выделения — отрицательный код платформы. Даже при ошибке возвращается линейный `OwnedBuf`, который требуется освободить. `try_resize` потребляет старого владельца; при ошибке возвращает его неизменным, поэтому всегда использовать только возвращённое значение. Старые заимствования после resize/освобождения недействительны. Подробнее о границах отказов — `runtime/host/try_owned_buffer.gld`.

Реализация `try_alloc`/`try_resize` поддерживается на Linux и Windows x86-64. Старый target verifier ошибочно разрешал `TryResizeBuf` на bare metal, хотя helper содержит Linux syscall. Теперь это отклоняется с E0902. Арифметика layout не выделяет память и доступна отдельно; наличие компиляции не подтверждает выполнение на физическом оборудовании. Другие операции и цели не объявляются поддержанными сверх существующих контрактов.

## Вычисления размера

`checked_add`, `checked_mul`, `checked_align_up`, `align_down`, `alignment_padding`, `checked_array_bytes`, `checked_stride`, `checked_layout_extend`, `checked_array_end`, `range_end`, `range_intersection_len`, `range_remaining`, `checked_page_count`, `checked_page_bytes`, `checked_page_round_up`, `page_offset`, `checked_bump_start`, `checked_bump_end`, `bump_remaining`, `checked_growth`, `checked_double_capacity`, `checked_word_bytes`, `checked_bytes_to_words`, `words_for_bytes`, `checked_word_offset`, `slot_offset`, `slot_index`, `slot_count` возвращают `-1` при неверном вводе или переполнении; для них ноль — корректный результат. Проверки `is_power_of_two`, `is_aligned`, `range_valid`, `range_contains`, `ranges_overlap`, `range_fits`, `bump_can_alloc` возвращают `false` при ошибочных аргументах. Диапазоны полуоткрытые; пустые диапазоны не пересекаются. Выравнивание — положительная степень двойки. Страницы в этих функциях — **фиксированные блоки 4096 байт**, а не определённый у ОС фактический размер страницы. Расчёт диапазона не доказывает, что указатель валиден и что память выделена.

Существующие `pages_needed`, `bump_next`, `slab_size_class`, `buddy_order` оставлены для совместимости; имена `checked_*` введены отдельно, не следует считать старые функции проверенными на переполнение.

## Проверка

`cargo test --test heap_std_tests -- --test-threads=1` проверяет каталог на O0–O3, Linux native, cross-target SIR, отказы при use-after-free и отказ bare-metal для `try_resize`; численные границы отдельно сверяются с Rust `i128`. Скрипт `tests/heap_layout_emulation.py` исполняет чистые операции на эмулированных bare-metal и Windows x86-64 (зависимость Unicorn); он запрещает syscall на bare metal. Физические машины этим не проверяются.

## Остаток

Цель пользователя примерно в 100 содержательных функций не выполнена. Требуются реальные стратегии и API аллокаторов/арен, обработка времени жизни, дополнительные операции над владельцами и исследование runtime/target-контрактов, а не добивание счётчика арифметическими синонимами. При добавлении новых операций отдельно проверять отказы выделения, сохранение владельца, заимствования, переполнение, O0–O3 и bare-metal.

На текущем дереве `cargo test --offline --no-fail-fast -- --test-threads=1`: 1726 passed / 9 failed; те же девять ошибок были и до этого этапа (см. `docs/OPTIMIZER_VALIDATION.md`). Новые четыре теста `heap_std_tests` прошли. `heap_layout_emulation.py`: 8 сочетаний Windows/bare-metal и O0–O3 прошли.

Позже добавлен отдельный фиксированный планировщик word-offset arena и передаваемая политика `std.mem.Allocator`; их ограничения и состояние реализации перечислены в `docs/STD_ALLOCATOR.md`.
