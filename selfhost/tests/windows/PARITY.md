## A. corpus coverage (linux executed; windows pending native evidence)

| zone | case | emitted keys | invariants | data equal | data relaxed | child exit mask |
| --- | --- | --- | --- | --- | --- | --- |
| context | `context-argv-echo` | 9 | 3 | 5 | 1 | linux 0 / PENDING |
| context | `context-env-exact-key` | 11 | 5 | 5 | 1 | linux 0 / PENDING |
| context | `context-self-identity` | 7 | 3 | 1 | 3 | linux 0 / PENDING |
| directory | `directory-after-removal` | 22 | 7 | 2 | 13 | linux 0 / PENDING |
| directory | `directory-empty` | 14 | 5 | 2 | 7 | linux 0 / PENDING |
| directory | `directory-listing-aggregate` | 17 | 6 | 2 | 9 | linux 0 / PENDING |
| directory | `directory-namespace` | 14 | 8 | 0 | 6 | linux 0 / PENDING |
| endian | `endian-real-extent` | 11 | 6 | 0 | 5 | linux 0 / PENDING |
| endian | `endian-synthetic-records` | 35 | 12 | 22 | 1 | linux 0 / PENDING |
| endian | `endian-timestamp-shape` | 18 | 5 | 8 | 5 | linux 0 / PENDING |
| endian | `endian-word-roundtrip` | 16 | 8 | 7 | 1 | linux 0 / PENDING |
| file | `file-buffer-window` | 19 | 12 | 6 | 1 | linux 0 / PENDING |
| file | `file-descriptor-lifecycle` | 15 | 11 | 0 | 4 | linux 0 / PENDING |
| file | `file-empty-and-zero` | 21 | 9 | 8 | 4 | linux 0 / PENDING |
| file | `file-seek-beyond-eof` | 20 | 7 | 8 | 5 | linux 0 / PENDING |
| file | `file-seek-origins` | 24 | 14 | 8 | 2 | linux 0 / PENDING |
| file | `file-sequential` | 12 | 8 | 3 | 1 | linux 0 / PENDING |
| file | `file-transfer-cap` | 14 | 8 | 2 | 4 | linux 0 / PENDING |
| file | `file-truncate-cursor` | 22 | 8 | 8 | 6 | linux 0 / PENDING |
| endian | `form-fuzz-endian` | 9 | 4 | 4 | 1 | linux 0 / PENDING |
| path | `form-fuzz-paths` | 41 | 3 | 37 | 1 | linux 0 / PENDING |
| identity | `identity-directory-vs-file` | 35 | 8 | 14 | 13 | linux 0 / PENDING |
| identity | `identity-fd-vs-path` | 32 | 8 | 16 | 8 | linux 0 / PENDING |
| identity | `identity-hardlink` | 29 | 6 | 16 | 7 | linux 0 / PENDING |
| identity | `identity-rename` | 34 | 9 | 17 | 8 | linux 0 / PENDING |
| memory | `memory-owned-status` | 16 | 10 | 5 | 1 | linux 0 / PENDING |
| memory | `memory-zeroed-pages` | 11 | 10 | 0 | 1 | linux 0 / PENDING |
| path | `path-case-alias` | 18 | 4 | 8 | 6 | linux 0 / PENDING |
| path | `path-empty-and-nul` | 15 | 7 | 5 | 3 | linux 0 / PENDING |
| path | `path-missing` | 9 | 4 | 4 | 1 | linux 0 / PENDING |
| path | `path-remove-kind-matrix` | 19 | 15 | 1 | 3 | linux 0 / PENDING |
| path | `path-repeated-separators` | 21 | 7 | 8 | 6 | linux 0 / PENDING |
| path | `path-reserved-device` | 29 | 5 | 0 | 24 | linux 0 / PENDING |
| path | `path-stat-shape` | 44 | 6 | 26 | 12 | linux 0 / PENDING |
| path | `path-stream-suffix` | 20 | 4 | 8 | 8 | linux 0 / PENDING |
| path | `path-trailing-dot` | 20 | 4 | 8 | 8 | linux 0 / PENDING |
| process | `process-argv-contract` | 7 | 3 | 3 | 1 | linux 0 / PENDING |
| process | `process-missing-image` | 4 | 2 | 1 | 1 | linux 0 / PENDING |
| process | `process-not-an-image` | 8 | 5 | 0 | 3 | linux 0 / PENDING |

## B. keys that are deliberately not equal across hosts

| zone | case | key | Linux value | Windows value | rule | documented reason |
| --- | --- | --- | --- | --- | --- | --- |
| context | `context-env-exact-key` | `mask.total` | `0` | PENDING | free |  |
| context | `context-self-identity` | `arg0.len` | `85` | PENDING | free | descriptor numbering |
| context | `context-self-identity` | `arg0.separators` | `8` | PENDING | free | descriptor numbering |
| context | `context-self-identity` | `mask.total` | `0` | PENDING | free | descriptor numbering |
| directory | `directory-after-removal` | `after.calls` | `1` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `after.dots` | `2` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `after.entries` | `4` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `after.kinds` | `24` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `after.name_bytes` | `1786` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `after.name_length` | `20` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `before.calls` | `1` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `before.dots` | `2` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `before.entries` | `5` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `before.kinds` | `32` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `before.name_bytes` | `2660` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `before.name_length` | `29` | PENDING | free | directory listing aggregate |
| directory | `directory-after-removal` | `mask.total` | `0` | PENDING | free | directory listing aggregate |
| directory | `directory-empty` | `mask.total` | `0` | PENDING | free | empty directory; directory listing aggregate |
| directory | `directory-empty` | `vacant.calls` | `1` | PENDING | free | empty directory; directory listing aggregate |
| directory | `directory-empty` | `vacant.dots` | `2` | PENDING | free | empty directory; directory listing aggregate |
| directory | `directory-empty` | `vacant.entries` | `2` | PENDING | free | empty directory; directory listing aggregate |
| directory | `directory-empty` | `vacant.kinds` | `8` | PENDING | free | empty directory; directory listing aggregate |
| directory | `directory-empty` | `vacant.name_bytes` | `138` | PENDING | free | empty directory; directory listing aggregate |
| directory | `directory-empty` | `vacant.name_length` | `3` | PENDING | free | empty directory; directory listing aggregate |
| directory | `directory-listing-aggregate` | `close.twice` | `-9` | PENDING | polarity | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `listing.calls` | `1` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `listing.dots` | `2` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `listing.entries` | `6` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `listing.kinds` | `36` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `listing.name_bytes` | `3680` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `listing.name_length` | `39` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `mask.total` | `0` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-listing-aggregate` | `open` | `3` | PENDING | free | directory listing aggregate; descriptor numbering; errno mapping |
| directory | `directory-namespace` | `close.dir-twice` | `-9` | PENDING | polarity | descriptor numbering; errno mapping |
| directory | `directory-namespace` | `dir` | `5` | PENDING | free | descriptor numbering; errno mapping |
| directory | `directory-namespace` | `dir-on-file` | `-20` | PENDING | polarity | descriptor numbering; errno mapping |
| directory | `directory-namespace` | `file` | `3` | PENDING | free | descriptor numbering; errno mapping |
| directory | `directory-namespace` | `mask.total` | `0` | PENDING | free | descriptor numbering; errno mapping |
| directory | `directory-namespace` | `offset` | `2` | PENDING | free | descriptor numbering; errno mapping |
| endian | `endian-real-extent` | `extent.descriptor` | `144` | PENDING | documented set {'linux': [144], 'windows': [64]} | record extent |
| endian | `endian-real-extent` | `extent.value` | `144` | PENDING | documented set {'linux': [144], 'windows': [72]} | record extent |
| endian | `endian-real-extent` | `fstat.used` | `144` | PENDING | documented set {'linux': [144], 'windows': [64]} | record extent |
| endian | `endian-real-extent` | `lstat.used` | `144` | PENDING | documented set {'linux': [144], 'windows': [72]} | record extent |
| endian | `endian-real-extent` | `mask.total` | `0` | PENDING | free | record extent |
| endian | `endian-synthetic-records` | `mask.total` | `0` | PENDING | free |  |
| endian | `endian-timestamp-shape` | `clock.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| endian | `endian-timestamp-shape` | `clock.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker |
| endian | `endian-timestamp-shape` | `clock.raw` | `384` | PENDING | free | record extent; raw type word; publication policy marker |
| endian | `endian-timestamp-shape` | `mask.total` | `0` | PENDING | free | record extent; raw type word; publication policy marker |
| endian | `endian-timestamp-shape` | `used` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| endian | `endian-word-roundtrip` | `mask.total` | `0` | PENDING | free |  |
| file | `file-buffer-window` | `mask.total` | `0` | PENDING | free |  |
| file | `file-descriptor-lifecycle` | `fd` | `3` | PENDING | free | descriptor numbering; errno mapping |
| file | `file-descriptor-lifecycle` | `mask.total` | `0` | PENDING | free | descriptor numbering; errno mapping |
| file | `file-descriptor-lifecycle` | `open.bad-mode` | `-22` | PENDING | polarity | descriptor numbering; errno mapping |
| file | `file-descriptor-lifecycle` | `reopened` | `3` | PENDING | free | descriptor numbering; errno mapping |
| file | `file-empty-and-zero` | `empty.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| file | `file-empty-and-zero` | `empty.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker |
| file | `file-empty-and-zero` | `empty.raw` | `384` | PENDING | free | record extent; raw type word; publication policy marker |
| file | `file-empty-and-zero` | `mask.total` | `0` | PENDING | free | record extent; raw type word; publication policy marker |
| file | `file-seek-beyond-eof` | `after.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker; errno mapping |
| file | `file-seek-beyond-eof` | `after.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker; errno mapping |
| file | `file-seek-beyond-eof` | `after.raw` | `384` | PENDING | free | record extent; raw type word; publication policy marker; errno mapping |
| file | `file-seek-beyond-eof` | `mask.total` | `0` | PENDING | free | record extent; raw type word; publication policy marker; errno mapping |
| file | `file-seek-beyond-eof` | `read.past` | `-9` | PENDING | polarity | record extent; raw type word; publication policy marker; errno mapping |
| file | `file-seek-origins` | `bad-whence` | `-22` | PENDING | polarity | errno mapping |
| file | `file-seek-origins` | `mask.total` | `0` | PENDING | free | errno mapping |
| file | `file-sequential` | `mask.total` | `0` | PENDING | free |  |
| file | `file-transfer-cap` | `mask.total` | `0` | PENDING | free | transfer cap |
| file | `file-transfer-cap` | `read.calls` | `1` | PENDING | documented set {'linux': [1], 'windows': [1, 2]} | transfer cap |
| file | `file-transfer-cap` | `write.calls` | `1` | PENDING | documented set {'linux': [1], 'windows': [1, 2]} | transfer cap |
| file | `file-transfer-cap` | `write.single` | `70000` | PENDING | documented set {'linux': [70000], 'windows': [1, 65536]} | transfer cap |
| file | `file-truncate-cursor` | `mask.total` | `0` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| file | `file-truncate-cursor` | `read.past-eof` | `-9` | PENDING | polarity | errno mapping; record extent; raw type word; publication policy marker |
| file | `file-truncate-cursor` | `truncate.negative` | `-22` | PENDING | polarity | errno mapping; record extent; raw type word; publication policy marker |
| file | `file-truncate-cursor` | `truncated.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | errno mapping; record extent; raw type word; publication policy marker |
| file | `file-truncate-cursor` | `truncated.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | errno mapping; record extent; raw type word; publication policy marker |
| file | `file-truncate-cursor` | `truncated.raw` | `384` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| endian | `form-fuzz-endian` | `mask.total` | `0` | PENDING | free |  |
| path | `form-fuzz-paths` | `mask.total` | `0` | PENDING | free | errno mapping |
| identity | `identity-directory-vs-file` | `dir.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [4, 64, 72]} | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `dir.links` | `2` | PENDING | free | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `dir.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `dir.raw` | `493` | PENDING | free | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `dir.size` | `60` | PENDING | free | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `file.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `file.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `file.raw` | `384` | PENDING | free | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `mask.total` | `0` | PENDING | free | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `open.on-dir` | `3` | PENDING | free | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `open.on-dir.close` | `0` | PENDING | one_sided | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `open.on-dir.read` | `-21` | PENDING | one_sided | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-directory-vs-file` | `open_dir.on-file` | `-20` | PENDING | polarity | open() on a directory; directory listing aggregate; record extent; raw type word; publication policy marker; errno mapping |
| identity | `identity-fd-vs-path` | `fstat.closed` | `-9` | PENDING | polarity | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-fd-vs-path` | `fstat.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-fd-vs-path` | `fstat.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-fd-vs-path` | `fstat.raw` | `384` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-fd-vs-path` | `lstat.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-fd-vs-path` | `lstat.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-fd-vs-path` | `lstat.raw` | `384` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-fd-vs-path` | `mask.total` | `0` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-hardlink` | `a.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| identity | `identity-hardlink` | `a.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker |
| identity | `identity-hardlink` | `a.raw` | `420` | PENDING | free | record extent; raw type word; publication policy marker |
| identity | `identity-hardlink` | `b.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| identity | `identity-hardlink` | `b.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker |
| identity | `identity-hardlink` | `b.raw` | `420` | PENDING | free | record extent; raw type word; publication policy marker |
| identity | `identity-hardlink` | `mask.total` | `0` | PENDING | free | record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `mask.total` | `0` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `moved.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `moved.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `moved.raw` | `384` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `origin.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `origin.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `origin.raw` | `384` | PENDING | free | errno mapping; record extent; raw type word; publication policy marker |
| identity | `identity-rename` | `rename.conflict` | `-17` | PENDING | polarity | errno mapping; record extent; raw type word; publication policy marker |
| memory | `memory-owned-status` | `mask.total` | `0` | PENDING | free |  |
| memory | `memory-zeroed-pages` | `mask.total` | `0` | PENDING | free |  |
| path | `path-case-alias` | `alias.invalid` | `-84` | PENDING | one_sided | case-insensitive alias; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-case-alias` | `alias.status` | `-2` | PENDING | documented set {'linux': [-2], 'windows': [64, 72]} | case-insensitive alias; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-case-alias` | `base.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | case-insensitive alias; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-case-alias` | `base.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | case-insensitive alias; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-case-alias` | `base.raw` | `384` | PENDING | free | case-insensitive alias; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-case-alias` | `mask.total` | `0` | PENDING | free | case-insensitive alias; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-empty-and-nul` | `lstat.empty` | `-2` | PENDING | polarity | errno mapping |
| path | `path-empty-and-nul` | `mask.total` | `0` | PENDING | free | errno mapping |
| path | `path-empty-and-nul` | `mkdir.nul` | `-22` | PENDING | polarity | errno mapping |
| path | `path-missing` | `mask.total` | `0` | PENDING | free |  |
| path | `path-remove-kind-matrix` | `mask.total` | `0` | PENDING | free | errno mapping |
| path | `path-remove-kind-matrix` | `remove.dir-as-file` | `-21` | PENDING | polarity | errno mapping |
| path | `path-remove-kind-matrix` | `remove.file-as-dir` | `-20` | PENDING | polarity | errno mapping |
| path | `path-repeated-separators` | `base.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; publication policy marker; raw type word |
| path | `path-repeated-separators` | `base.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; publication policy marker; raw type word |
| path | `path-repeated-separators` | `base.raw` | `384` | PENDING | free | record extent; publication policy marker; raw type word |
| path | `path-repeated-separators` | `dotted.status` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; publication policy marker; raw type word |
| path | `path-repeated-separators` | `escaped.status` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; publication policy marker; raw type word |
| path | `path-repeated-separators` | `mask.total` | `0` | PENDING | free | record extent; publication policy marker; raw type word |
| path | `path-reserved-device` | `cleanup` | `0` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `cleanup.nul` | `-2` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `close` | `0` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `close2` | `0` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `create` | `3` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `lstat` | `144` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `mask.total` | `0` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.epoch` | `1` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.extent` | `144` | PENDING | one_sided | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.identity` | `1` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.kind` | `8` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.links` | `1` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.ok` | `0` | PENDING | one_sided | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.policy` | `0` | PENDING | one_sided | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.raw` | `384` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.rdev` | `0` | PENDING | one_sided | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.size` | `4` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `nul.tag` | `0` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `open` | `3` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `read` | `4` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `rename` | `0` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `rename.source` | `-2` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `rename.target` | `144` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-reserved-device` | `write` | `4` | PENDING | free | reserved device name; record extent; publication policy marker; raw type word; reserved device records |
| path | `path-stat-shape` | `fstat.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `fstat.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `fstat.raw` | `384` | PENDING | free | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `fstat.used` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `fstat.value.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `fstat.value.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `fstat.value.raw` | `384` | PENDING | free | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `lstat.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `lstat.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `lstat.raw` | `384` | PENDING | free | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `lstat.used` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | record extent; raw type word; publication policy marker |
| path | `path-stat-shape` | `mask.total` | `0` | PENDING | free | record extent; raw type word; publication policy marker |
| path | `path-stream-suffix` | `base.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-stream-suffix` | `base.policy` | `0` | PENDING | documented set {'linux': [0], 'windows': [1]} | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-stream-suffix` | `base.raw` | `384` | PENDING | free | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-stream-suffix` | `mask.total` | `0` | PENDING | free | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-stream-suffix` | `stream.close` | `0` | PENDING | one_sided | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-stream-suffix` | `stream.create` | `3` | PENDING | polarity | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-stream-suffix` | `stream.status` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-stream-suffix` | `stream.write` | `2` | PENDING | one_sided | alternate data stream; raw type word; publication policy marker; record extent |
| path | `path-trailing-dot` | `base.extent` | `144` | PENDING | documented set {'linux': [144], 'windows': [64, 72]} | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-trailing-dot` | `base.policy` | `0` | PENDING | free | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-trailing-dot` | `base.raw` | `384` | PENDING | free | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-trailing-dot` | `dotted.invalid` | `-84` | PENDING | one_sided | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-trailing-dot` | `dotted.status` | `-2` | PENDING | documented set {'linux': [-2], 'windows': [64, 72]} | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-trailing-dot` | `mask.total` | `0` | PENDING | free | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-trailing-dot` | `spaced.invalid` | `-84` | PENDING | one_sided | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| path | `path-trailing-dot` | `spaced.status` | `-2` | PENDING | documented set {'linux': [-2], 'windows': [64, 72]} | trailing dot and space; raw type word; publication policy marker; record extent; Win32 name normalization |
| process | `process-argv-contract` | `mask.total` | `0` | PENDING | free |  |
| process | `process-missing-image` | `mask.total` | `0` | PENDING | free |  |
| process | `process-not-an-image` | `mask.total` | `0` | PENDING | free | errno mapping |
| process | `process-not-an-image` | `run` | `-13` | PENDING | polarity | errno mapping |
| process | `process-not-an-image` | `run.empty-path` | `-2` | PENDING | polarity | errno mapping |


## C. primitives and normalized status codes

| boundary | primitive | Linux | Windows | relation |
| --- | --- | --- | --- | --- |
| unresolved final component | `host_lstat / host_open / host_create_new` | -2 | -2 (pending native) | identical |
| invalid path text: empty, embedded NUL, out-of-range flags | `host_open / host_lstat / host_mkdir / host_remove / host_rename_new` | -22 | -22 (pending native) | identical |
| descriptor is closed or never existed | `host_read / host_write / host_close / host_seek / host_fstat / host_truncate` | -9 | -9 (pending native) | identical |
| directory requested where path component is a file | `host_open_dir` | -20 | -20 (pending native) | identical |
| no-replace rename onto an existing name | `host_rename_new` | -17 | -17 (pending native) | identical |
| file removed with the directory flag (and vice versa) | `host_remove` | -20 / -21 | negative, code unmeasured (pending native) | sign-only |
| seek before the start of file / invalid whence | `host_seek` | -22 | negative, code unmeasured (pending native) | sign-only |
| host_run target is not an image | `host_run` | -13 | negative, code unmeasured (pending native) | sign-only |
| host_run argument block rejected before the OS call | `host_run` | -22 | -22 (pending native) | identical |
| missing image for host_run | `host_run` | -2 | -2 (pending native) | identical |
| owned buffer: allocation refused for exhaustion | `owned_try_resize` | -12 | -12 (pending native) | identical |
| owned buffer: invalid requested size | `owned_try_resize` | -22 | -22 (pending native) | identical |
| metadata record extent | `host_lstat / host_fstat` | 144 | 64 (GWM1) or 72 (GWP1) (pending native) | shape |
| raw type word in the metadata record | `parity_stat().raw` | 384 / 448 / 420 | 0 / 16 / 32 (pending native) | shape |
| publication policy marker | `parity_stat().policy` | 0 | 1 (pending native) | shape |
| directory descriptor numbering | `host_open_dir` | 4 or 5 (process fd table) | 256..383 (pending native) | shape |
| single transfer size | `host_write / host_read` | 70000 bytes in one call | <= 65536 per call, short count returned (pending native) | shape |
| directory iteration granularity and dot filtering | `host_read_dir` | one getdents batch per call, '.' and '..' retained (calls=1, entries=6, dots=2) | one GWD1 record per call, dots pre-filtered (dots=0) (pending native) | shape |
| open() on a directory | `host_open` | succeeds (fd 3); host_read then fails -21 EISDIR | refused before the handle is created (pending native) | shape |
| fatal cleanup inside a Windows provider | `any Windows host call` | n/a (raw -errno, caller recovers) | ExitProcess(102) / ExitProcess(103) (pending native) | shape |
| no-replace rename where source and target name the same file (identical or case-variant name) | `host_rename_new` | -17 | -17 (pending native) | identical |
| mkdir with a POSIX mode: 0..511 accepted, above 511 or negative invalid | `host_mkdir` | 0 / -22 | 0 / -22 (pending native) | same sign; mode bits are not portable |


## D. documented divergence reasons

- **record extent**: Linux copies the full 144-byte struct stat through __rt_host_fstat/lstat; the Windows providers publish their own records: GWM1 (64 bytes, descriptor) and GWP1 (72 bytes, path). The parity decoder derives `extent` from the record header, so this row is a contract fact, not a defect.
- **raw type word**: Linux st_mode & 07777 (permissions + file type bits, e.g. 384 = 0o600) versus Windows dwFileAttributes (32 = ARCHIVE, 16 = DIRECTORY, 0 = NONE). Same field slot, different meaning: normalized `kind` is the comparable quantity.
- **publication policy marker**: GWM1/GWP1 carry a policy dword (1 = published name); Linux has no such field and the decoder reports 0.
- **descriptor numbering**: Linux fds continue the process table from 3; the Windows runtime owns a private table (files 3..255, directories 256..383), so the numeric value and the file/dir offset are host properties. Only the disjointness and reuse invariants are cross-host.
- **trailing dot and space**: Win32 path handling strips trailing dots/spaces from the final component, POSIX does not. On Windows the alias therefore resolves (status 144) and the identity invariant in check.dotted.identity / check.spaced.identity is what must hold; on Linux the name is absent (status -2).
- **case-insensitive alias**: Windows resolves 'case.bin' to 'CaSe.Bin' (one record, one identity); Linux reports ENOENT. check.alias.identity guards the alias quality when it does resolve.
- **alternate data stream**: ':' starts a stream on NTFS and is an ordinary byte on ext4. The base file must be unaffected on both hosts (check.base.size), which is the cross-host invariant.
- **reserved device name**: 'NUL' is a Win32 device namespace entry and an ordinary filename on POSIX; which of create/lstat/open/read/rename keys appear is host-determined. The invariants are check.size-consistent (a device write must never publish a 4-byte file), check.read.bounded and the rename pair check.rename.vacated/check.rename.published.
- **directory listing aggregate**: Linux getdents returns a whole batch (one call for six records) and keeps '.' and '..'; the Windows GWD1 provider returns exactly one record per call with '.' and '..' already filtered. counts, name digests and kinds therefore cannot match; the cross-host invariants are check.status, check.entries, check.name-length, check.kinds and the shrinkage pair in directory-after-removal.
- **empty directory**: Windows yields zero records for an empty directory, Linux yields exactly the two dot records. check.only-dots proves nothing unlisted survived on either host.
- **open() on a directory**: POSIX open() succeeds on a directory (fd 3) and only the subsequent read fails with EISDIR (-21); CreateFileW refuses without backup semantics, so the Windows leg takes the check.dir-not-openable branch. Both branches assert the same guarantee: directory bytes are never readable as file contents.
- **transfer cap**: The Windows templates cap one WriteFile/ReadFile at 65536 bytes and report a short transfer; Linux forwards the request (70000 in one call, measured). check.write.loop-completes / check.read.loop-completes are the parity claim: a caller loop reaches the true total on both hosts.
- **errno mapping**: Windows status codes are normalized to negative errno through MAP_ERROR (2/3 -> -2, 5 -> -13, 6 -> -9, 123 -> -22, 267 -> -20, 80/183 -> -17, default -5); Linux returns raw -errno. Codes therefore agree where Windows has an equivalent condition and differ (but never become positive) elsewhere.
- **form polarity triple**: The probe collapses each step's host code to -1/0/+1 and packs the triple, so the cross-host claim is about the accepted/rejected shape of a name form, not about which errno came back. 42 = created+known+removed, 0 = all three refused, 3 = a descriptor that would not close.
- **committed stack without probe**: Golda enters a frame with one `sub rsp, imm` and emits no __chkstk/guard-page probe, so an image may only touch stack the loader already committed: the emitted PE sets SizeOfStackCommit equal to SizeOfStackReserve (2 MiB) instead of a 64 KiB commit. A frame deeper than the reservation is still STATUS_ACCESS_VIOLATION, and the process loses its buffered stdout with it - this is why the file-transfer-cap registry entry reported 'no emitted values for O0' rather than a probe mask.
- **one buffer per record provider**: Each stat-like provider writes its own record shape (Linux struct stat 144, GWM1 64, GWP1 72). The invariant is read by decoding each record from the buffer that provider filled, and by requiring the decoded header extent to equal the byte count the provider returned. Reusing one buffer for two providers makes the second write destroy the first record, which reads as a provider defect (extent=0) while the record was valid; identity-fd-vs-path decodes inside the call for exactly that reason.
