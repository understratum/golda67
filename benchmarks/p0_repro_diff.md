# P0 — byte-diff of the two cyclic_vm variants

Source: `benchmarks/golda_06_futamura_cyclic_vm.gld`, compiled with
`./target/release/golda build <file> -o <tmp>` until both hashes from
`benchmarks/p0_repro_report.json` were observed. Both binaries saved at:

- variant A: `/tmp/p0_repro/cyclic_vm_variant_a.bin` — `78ebf9ad185d1d0c9ed051fd1ab591b37a5ed1cb08bc77aef0f40048a03bb52a`
- variant B: `/tmp/p0_repro/cyclic_vm_variant_b.bin` — `7ba975d8641fdde3486d68ab4de45d8f6305b01f2122bcd3da037b3ce756565f`

- Length A: 1048 bytes; length B: 1048 bytes (equal)
- Total differing bytes: **12** in **11** ranges
- First differing offset: **917** (0x395)
- Last differing offset: **989** (0x3dd)

## Difference ranges (all)

| # | Offset range | Len | A bytes | B bytes |
|---|---|---|---|---|
| 1 | 917..917 | 1 | `c0` | `c1` |
| 2 | 923..923 | 1 | `c1` | `c0` |
| 3 | 930..930 | 1 | `40` | `41` |
| 4 | 943..943 | 1 | `49` | `40` |
| 5 | 947..947 | 1 | `c0` | `c1` |
| 6 | 957..958 | 2 | `0440` | `0c49` |
| 7 | 961..961 | 1 | `40` | `49` |
| 8 | 970..970 | 1 | `c0` | `c8` |
| 9 | 977..977 | 1 | `c0` | `c1` |
| 10 | 985..985 | 1 | `c8` | `c0` |
| 11 | 989..989 | 1 | `c0` | `c8` |

## Context (+/-16 bytes, verbatim hexdump)

### Range 1: 917..917 (len 1)

variant A:

```
  000385  90 90 90 90 90 90 90 90 90 90 90 48 89 f8 49 89  |...........H..I.|
  000395  c0 48 89 f0 49 89 c1 90 90 90 90 49 8d 40 ff 48  |.H..I......I.@.H|
  0003a5  85 c0 0f 84 2a 00 00 00 4d 8d 49 01 41 f6 c0 01  |....*...M.I.A...|
```

variant B:

```
  000385  90 90 90 90 90 90 90 90 90 90 90 48 89 f8 49 89  |...........H..I.|
  000395  c1 48 89 f0 49 89 c0 90 90 90 90 49 8d 41 ff 48  |.H..I......I.A.H|
  0003a5  85 c0 0f 84 2a 00 00 00 4d 8d 40 01 41 f6 c1 01  |....*...M.@.A...|
```

### Range 2: 923..923 (len 1)

variant A:

```
  00038b  90 90 90 90 90 48 89 f8 49 89 c0 48 89 f0 49 89  |.....H..I..H..I.|
  00039b  c1 90 90 90 90 49 8d 40 ff 48 85 c0 0f 84 2a 00  |.....I.@.H....*.|
  0003ab  00 00 4d 8d 49 01 41 f6 c0 01 0f 84 0d 00 00 00  |..M.I.A.........|
```

variant B:

```
  00038b  90 90 90 90 90 48 89 f8 49 89 c1 48 89 f0 49 89  |.....H..I..H..I.|
  00039b  c0 90 90 90 90 49 8d 41 ff 48 85 c0 0f 84 2a 00  |.....I.A.H....*.|
  0003ab  00 00 4d 8d 40 01 41 f6 c1 01 0f 84 0d 00 00 00  |..M.@.A.........|
```

### Range 3: 930..930 (len 1)

variant A:

```
  000392  f8 49 89 c0 48 89 f0 49 89 c1 90 90 90 90 49 8d  |.I..H..I......I.|
  0003a2  40 ff 48 85 c0 0f 84 2a 00 00 00 4d 8d 49 01 41  |@.H....*...M.I.A|
  0003b2  f6 c0 01 0f 84 0d 00 00 00 4f 8d 04 40 4d 8d 40  |.........O..@M.@|
```

variant B:

```
  000392  f8 49 89 c1 48 89 f0 49 89 c0 90 90 90 90 49 8d  |.I..H..I......I.|
  0003a2  41 ff 48 85 c0 0f 84 2a 00 00 00 4d 8d 40 01 41  |A.H....*...M.@.A|
  0003b2  f6 c1 01 0f 84 0d 00 00 00 4f 8d 0c 49 4d 8d 49  |.........O..IM.I|
```

### Range 4: 943..943 (len 1)

variant A:

```
  00039f  90 49 8d 40 ff 48 85 c0 0f 84 2a 00 00 00 4d 8d  |.I.@.H....*...M.|
  0003af  49 01 41 f6 c0 01 0f 84 0d 00 00 00 4f 8d 04 40  |I.A.........O..@|
  0003bf  4d 8d 40 01 e9 d8 ff ff ff 4c 89 c0 48 c1 f8 01  |M.@......L..H...|
```

variant B:

```
  00039f  90 49 8d 41 ff 48 85 c0 0f 84 2a 00 00 00 4d 8d  |.I.A.H....*...M.|
  0003af  40 01 41 f6 c1 01 0f 84 0d 00 00 00 4f 8d 0c 49  |@.A.........O..I|
  0003bf  4d 8d 49 01 e9 d8 ff ff ff 4c 89 c8 48 c1 f8 01  |M.I......L..H...|
```

### Range 5: 947..947 (len 1)

variant A:

```
  0003a3  ff 48 85 c0 0f 84 2a 00 00 00 4d 8d 49 01 41 f6  |.H....*...M.I.A.|
  0003b3  c0 01 0f 84 0d 00 00 00 4f 8d 04 40 4d 8d 40 01  |........O..@M.@.|
  0003c3  e9 d8 ff ff ff 4c 89 c0 48 c1 f8 01 49 89 c0 e9  |.....L..H...I...|
```

variant B:

```
  0003a3  ff 48 85 c0 0f 84 2a 00 00 00 4d 8d 40 01 41 f6  |.H....*...M.@.A.|
  0003b3  c1 01 0f 84 0d 00 00 00 4f 8d 0c 49 4d 8d 49 01  |........O..IM.I.|
  0003c3  e9 d8 ff ff ff 4c 89 c8 48 c1 f8 01 49 89 c1 e9  |.....L..H...I...|
```

### Range 6: 957..958 (len 2)

variant A:

```
  0003ad  4d 8d 49 01 41 f6 c0 01 0f 84 0d 00 00 00 4f 8d  |M.I.A.........O.|
  0003bd  04 40 4d 8d 40 01 e9 d8 ff ff ff 4c 89 c0 48 c1  |.@M.@......L..H.|
  0003cd  f8 01 49 89 c0 e9 c9 ff ff ff 4c 89 c8 c3 4c 89  |..I.......L...L.|
```

variant B:

```
  0003ad  4d 8d 40 01 41 f6 c1 01 0f 84 0d 00 00 00 4f 8d  |M.@.A.........O.|
  0003bd  0c 49 4d 8d 49 01 e9 d8 ff ff ff 4c 89 c8 48 c1  |.IM.I......L..H.|
  0003cd  f8 01 49 89 c1 e9 c9 ff ff ff 4c 89 c0 c3 4c 89  |..I.......L...L.|
```

### Range 7: 961..961 (len 1)

variant A:

```
  0003b1  41 f6 c0 01 0f 84 0d 00 00 00 4f 8d 04 40 4d 8d  |A.........O..@M.|
  0003c1  40 01 e9 d8 ff ff ff 4c 89 c0 48 c1 f8 01 49 89  |@......L..H...I.|
  0003d1  c0 e9 c9 ff ff ff 4c 89 c8 c3 4c 89 c0 c3 00 5f  |......L...L...._|
```

variant B:

```
  0003b1  41 f6 c1 01 0f 84 0d 00 00 00 4f 8d 0c 49 4d 8d  |A.........O..IM.|
  0003c1  49 01 e9 d8 ff ff ff 4c 89 c8 48 c1 f8 01 49 89  |I......L..H...I.|
  0003d1  c1 e9 c9 ff ff ff 4c 89 c0 c3 4c 89 c8 c3 00 5f  |......L...L...._|
```

### Range 8: 970..970 (len 1)

variant A:

```
  0003ba  00 4f 8d 04 40 4d 8d 40 01 e9 d8 ff ff ff 4c 89  |.O..@M.@......L.|
  0003ca  c0 48 c1 f8 01 49 89 c0 e9 c9 ff ff ff 4c 89 c8  |.H...I.......L..|
  0003da  c3 4c 89 c0 c3 00 5f 5f 66 75 74 32 5f 63 6f 6d  |.L....__fut2_com|
```

variant B:

```
  0003ba  00 4f 8d 0c 49 4d 8d 49 01 e9 d8 ff ff ff 4c 89  |.O..IM.I......L.|
  0003ca  c8 48 c1 f8 01 49 89 c1 e9 c9 ff ff ff 4c 89 c0  |.H...I.......L..|
  0003da  c3 4c 89 c8 c3 00 5f 5f 66 75 74 32 5f 63 6f 6d  |.L....__fut2_com|
```

### Range 9: 977..977 (len 1)

variant A:

```
  0003c1  40 01 e9 d8 ff ff ff 4c 89 c0 48 c1 f8 01 49 89  |@......L..H...I.|
  0003d1  c0 e9 c9 ff ff ff 4c 89 c8 c3 4c 89 c0 c3 00 5f  |......L...L...._|
  0003e1  5f 66 75 74 32 5f 63 6f 6d 70 69 6c 65 72 5f 65  |_fut2_compiler_e|
```

variant B:

```
  0003c1  49 01 e9 d8 ff ff ff 4c 89 c8 48 c1 f8 01 49 89  |I......L..H...I.|
  0003d1  c1 e9 c9 ff ff ff 4c 89 c0 c3 4c 89 c8 c3 00 5f  |......L...L...._|
  0003e1  5f 66 75 74 32 5f 63 6f 6d 70 69 6c 65 72 5f 65  |_fut2_compiler_e|
```

### Range 10: 985..985 (len 1)

variant A:

```
  0003c9  89 c0 48 c1 f8 01 49 89 c0 e9 c9 ff ff ff 4c 89  |..H...I.......L.|
  0003d9  c8 c3 4c 89 c0 c3 00 5f 5f 66 75 74 32 5f 63 6f  |..L....__fut2_co|
  0003e9  6d 70 69 6c 65 72 5f 65 78 65 63 5f 72 65 67 5f  |mpiler_exec_reg_|
```

variant B:

```
  0003c9  89 c8 48 c1 f8 01 49 89 c1 e9 c9 ff ff ff 4c 89  |..H...I.......L.|
  0003d9  c0 c3 4c 89 c8 c3 00 5f 5f 66 75 74 32 5f 63 6f  |..L....__fut2_co|
  0003e9  6d 70 69 6c 65 72 5f 65 78 65 63 5f 72 65 67 5f  |mpiler_exec_reg_|
```

### Range 11: 989..989 (len 1)

variant A:

```
  0003cd  f8 01 49 89 c0 e9 c9 ff ff ff 4c 89 c8 c3 4c 89  |..I.......L...L.|
  0003dd  c0 c3 00 5f 5f 66 75 74 32 5f 63 6f 6d 70 69 6c  |...__fut2_compil|
  0003ed  65 72 5f 65 78 65 63 5f 72 65 67 5f 76 6d 23 30  |er_exec_reg_vm#0|
```

variant B:

```
  0003cd  f8 01 49 89 c1 e9 c9 ff ff ff 4c 89 c0 c3 4c 89  |..I.......L...L.|
  0003dd  c8 c3 00 5f 5f 66 75 74 32 5f 63 6f 6d 70 69 6c  |...__fut2_compil|
  0003ed  65 72 5f 65 78 65 63 5f 72 65 67 5f 76 6d 23 30  |er_exec_reg_vm#0|
```

## ELF layout (readelf, variant A)

```
ELF Header:
  Magic:   7f 45 4c 46 02 01 01 00 00 00 00 00 00 00 00 00 
  Class:                             ELF64
  Data:                              2's complement, little endian
  Version:                           1 (current)
  OS/ABI:                            UNIX - System V
  ABI Version:                       0
  Type:                              EXEC (Executable file)
  Machine:                           Advanced Micro Devices X86-64
  Version:                           0x1
  Entry point address:               0x400100
  Start of program headers:          64 (bytes into file)
  Start of section headers:          0 (bytes into file)
  Flags:                             0x0
  Size of this header:               64 (bytes)
  Size of program headers:           56 (bytes)
  Number of program headers:         2
  Size of section headers:           0 (bytes)
  Number of section headers:         0
  Section header string table index: 0
```

```
Elf file type is EXEC (Executable file)
Entry point 0x400100
There are 2 program headers, starting at offset 64

Program Headers:
  Type           Offset             VirtAddr           PhysAddr
                 FileSiz            MemSiz              Flags  Align
  LOAD           0x0000000000000000 0x0000000000400000 0x0000000000400000
                 0x0000000000000418 0x0000000000000418  R E    0x1000
  LOAD           0x0000000000000418 0x0000000000800000 0x0000000000800000
                 0x0000000000000000 0x0000000001030000  RW     0x1000
```

No section headers (`readelf -S`: "There are no sections in this file").
The whole file is one R-E LOAD segment (vaddr 0x400000, filesz 0x418 =
1048 bytes): ELF header 0..64, program headers 64..176, then machine
code, then symbol-name strings (e.g. `__fut2_compiler_exec_reg_vm#0`
at file offset ~993), then a small trailer.

## Region classification

All differing offsets (917..989) lie inside the R-E LOAD segment, in
**machine code** (the `.text` equivalent of this section-less ELF) —
not the ELF header, not program headers, not symbol strings. The
differing window is the body of one function starting at file offset
912 (vaddr 0x400390), immediately followed by its symbol-name string
`__fut2_compiler_exec_reg_vm#0` at offset ~993.

## Disassembly of the differing function (objdump, both variants)

variant A:

```
/tmp/p0_repro/cyclic_vm_variant_a.bin:     file format binary


Disassembly of section .data:

0000000000400380 <.data+0x380>:
  400380:	41 5c                	pop    %r12
  400382:	5d                   	pop    %rbp
  400383:	c3                   	ret
  400384:	90                   	nop
  400385:	90                   	nop
  400386:	90                   	nop
  400387:	90                   	nop
  400388:	90                   	nop
  400389:	90                   	nop
  40038a:	90                   	nop
  40038b:	90                   	nop
  40038c:	90                   	nop
  40038d:	90                   	nop
  40038e:	90                   	nop
  40038f:	90                   	nop
  400390:	48 89 f8             	mov    %rdi,%rax
  400393:	49 89 c0             	mov    %rax,%r8
  400396:	48 89 f0             	mov    %rsi,%rax
  400399:	49 89 c1             	mov    %rax,%r9
  40039c:	90                   	nop
  40039d:	90                   	nop
  40039e:	90                   	nop
  40039f:	90                   	nop
  4003a0:	49 8d 40 ff          	lea    -0x1(%r8),%rax
  4003a4:	48 85 c0             	test   %rax,%rax
  4003a7:	0f 84 2a 00 00 00    	je     0x4003d7
  4003ad:	4d 8d 49 01          	lea    0x1(%r9),%r9
  4003b1:	41 f6 c0 01          	test   $0x1,%r8b
  4003b5:	0f 84 0d 00 00 00    	je     0x4003c8
  4003bb:	4f 8d 04 40          	lea    (%r8,%r8,2),%r8
  4003bf:	4d 8d 40 01          	lea    0x1(%r8),%r8
  4003c3:	e9 d8 ff ff ff       	jmp    0x4003a0
  4003c8:	4c 89 c0             	mov    %r8,%rax
  4003cb:	48 c1 f8 01          	sar    $0x1,%rax
  4003cf:	49 89 c0             	mov    %rax,%r8
  4003d2:	e9 c9 ff ff ff       	jmp    0x4003a0
  4003d7:	4c 89 c8             	mov    %r9,%rax
  4003da:	c3                   	ret
  4003db:	4c 89 c0             	mov    %r8,%rax
  4003de:	c3                   	ret
  4003df:	00 5f 5f             	add    %bl,0x5f(%rdi)
  4003e2:	66 75 74             	data16 jne 0x400459
  4003e5:	32 5f 63             	xor    0x63(%rdi),%bl
  4003e8:	6f                   	outsl  %ds:(%rsi),(%dx)
  4003e9:	6d                   	insl   (%dx),%es:(%rdi)
  4003ea:	70 69                	jo     0x400455
  4003ec:	6c                   	insb   (%dx),%es:(%rdi)
  4003ed:	65 72 5f             	gs jb  0x40044f
```

variant B:

```
/tmp/p0_repro/cyclic_vm_variant_b.bin:     file format binary


Disassembly of section .data:

0000000000400380 <.data+0x380>:
  400380:	41 5c                	pop    %r12
  400382:	5d                   	pop    %rbp
  400383:	c3                   	ret
  400384:	90                   	nop
  400385:	90                   	nop
  400386:	90                   	nop
  400387:	90                   	nop
  400388:	90                   	nop
  400389:	90                   	nop
  40038a:	90                   	nop
  40038b:	90                   	nop
  40038c:	90                   	nop
  40038d:	90                   	nop
  40038e:	90                   	nop
  40038f:	90                   	nop
  400390:	48 89 f8             	mov    %rdi,%rax
  400393:	49 89 c1             	mov    %rax,%r9
  400396:	48 89 f0             	mov    %rsi,%rax
  400399:	49 89 c0             	mov    %rax,%r8
  40039c:	90                   	nop
  40039d:	90                   	nop
  40039e:	90                   	nop
  40039f:	90                   	nop
  4003a0:	49 8d 41 ff          	lea    -0x1(%r9),%rax
  4003a4:	48 85 c0             	test   %rax,%rax
  4003a7:	0f 84 2a 00 00 00    	je     0x4003d7
  4003ad:	4d 8d 40 01          	lea    0x1(%r8),%r8
  4003b1:	41 f6 c1 01          	test   $0x1,%r9b
  4003b5:	0f 84 0d 00 00 00    	je     0x4003c8
  4003bb:	4f 8d 0c 49          	lea    (%r9,%r9,2),%r9
  4003bf:	4d 8d 49 01          	lea    0x1(%r9),%r9
  4003c3:	e9 d8 ff ff ff       	jmp    0x4003a0
  4003c8:	4c 89 c8             	mov    %r9,%rax
  4003cb:	48 c1 f8 01          	sar    $0x1,%rax
  4003cf:	49 89 c1             	mov    %rax,%r9
  4003d2:	e9 c9 ff ff ff       	jmp    0x4003a0
  4003d7:	4c 89 c0             	mov    %r8,%rax
  4003da:	c3                   	ret
  4003db:	4c 89 c8             	mov    %r9,%rax
  4003de:	c3                   	ret
  4003df:	00 5f 5f             	add    %bl,0x5f(%rdi)
  4003e2:	66 75 74             	data16 jne 0x400459
  4003e5:	32 5f 63             	xor    0x63(%rdi),%bl
  4003e8:	6f                   	outsl  %ds:(%rsi),(%dx)
  4003e9:	6d                   	insl   (%dx),%es:(%rdi)
  4003ea:	70 69                	jo     0x400455
  4003ec:	6c                   	insb   (%dx),%es:(%rdi)
  4003ed:	65 72 5f             	gs jb  0x40044f
```

## Reading of the difference

The function takes two arguments (`%rdi`, `%rsi`) and runs a loop:
decrement-and-test a counter, increment an accumulator, test the
counter's low bit, then either `x = 3*x + 1` or `x = x >> 1`
(Collatz-style), returning the accumulator.

- variant A: arg1 (`%rdi`) -> `%r8` (counter), arg2 (`%rsi`) -> `%r9` (accumulator)
- variant B: arg1 (`%rdi`) -> `%r9` (counter), arg2 (`%rsi`) -> `%r8` (accumulator)

Every differing byte is a ModRM register-field flip between `%r8` and
`%r9` (`c0`/`40`/`49` vs `c1`/`41`/`40`, etc.). The two variants are
semantically identical machine code; only the physical-register
assignment of the two interchangeable virtual registers is swapped.

## Hypothesis

The register allocator (or the cyclic-VM/futamura specialization pass
feeding it) assigns physical registers to virtual registers in an
order derived from iterating a `HashMap`/`HashSet` with the default
per-process random `SipHash` seed. The counter and accumulator vregs
are interchangeable in allocation order, so the tie is broken by hash
iteration order, which varies from process to process — hence the
5/5 split across runs and the identical size. Fix direction for the
fifth agent: make the allocation order deterministic (sort vregs by
id before allocation, or use a deterministic hasher / `BTreeMap` in
the relevant pass). `src/` was not touched for this localization.
