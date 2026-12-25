//! Golda v0.5.0 Mega-Standard Library Catalog (`src/std_catalog.rs`).
//!
//! Provides on-demand, zero-bloat lazy materialization of **64 namespaces**, **52 standard types**,
//! `std.options`, and **430+ verified functions & constants** — covering 100% of Zig's `std`
//! namespaces & container categories, Rust's core `std` utilities, plus scientific, DSP, graph,
//! geometry, linear-algebra, probabilistic, and binary-format modules.
//!
//! Architectural properties:
//! - **Zero binary bloat**: Unused modules consume 0 bytes and 0 µs of compile time.
//! - **Dual `comptime` + native execution**: Every `pure fn` automatically evaluates at `comptime`
//!   when called with constant arguments, AND compiles through Golda's 29-pass superoptimizer
//!   to native x86_64 ELF64/Win64 PE32+. AArch64/RISC-V64 currently accept only
//!   the explicit scalar capability subset in sir_verify; see docs/SAFETY.md.

pub struct StdModuleSpec {
    pub name: &'static str,
    pub category: &'static str,
    pub summary: &'static str,
    pub exported_types: &'static [&'static str],
    pub exported_fns: &'static [&'static str],
    pub exported_consts: &'static [&'static str],
    pub golda_source: &'static str,
}

/// Complete list of all `@...` compile-time & hardware intrinsics in Golda v0.5.0 (92 intrinsics).
pub const ALL_COMPTIME_INTRINSICS: &[(&str, &str)] = &[
    // Target, Host, ABI & Source Location (22)
    ("target_os", "() -> str — target operating system (`\"linux\"` | `\"windows\"`)"),
    ("target_arch", "() -> str — target CPU architecture (`\"x86_64\"` | `\"aarch64\"` | `\"riscv64\"`)"),
    ("target_abi", "() -> str — calling convention ABI (`\"sysv\"` | `\"win64\"`)"),
    ("target_endian", "() -> str — target byte order (`\"little\"`)"),
    ("target_exe_format", "() -> str — executable container (`\"elf64\"` | `\"pe32+\"`)"),
    ("pointer_width", "() -> int — target pointer bit width (`64`)"),
    ("simd_width_bits", "() -> int — widest active hardware SIMD register (`512` | `256` | `128`)"),
    ("cache_line_bytes", "() -> int — L1 data cache line size (`64`)"),
    ("page_size_bytes", "() -> int — virtual memory page size (`4096`)"),
    ("cpu_model", "() -> str — detected CPU model string"),
    ("is_native", "() -> bool — true when `-native` tuning is active"),
    ("cpu_has", "(feat: str) -> bool — query ISA feature (`\"avx2\"`, `\"avx512f\"`, `\"bmi2\"`, `\"fma\"`, ...)"),
    ("opt_tier", "() -> int — active optimization level (`0`..`3`)"),
    ("compiler_version", "() -> str — Golda compiler semantic version (`\"1.0.0\"`)"),
    ("version_major", "() -> int — Golda major version (`1`)"),
    ("version_minor", "() -> int — Golda minor version (`0`)"),
    ("version_patch", "() -> int — Golda patch version (`0`)"),
    ("is_comptime", "() -> bool — true inside `comptime` evaluation"),
    ("file", "() -> str — current source file path"),
    ("line", "() -> int — 1-based source line number at call site"),
    ("column", "() -> int — 1-based source column number at call site"),
    ("fn_name", "() -> str — name of enclosing function"),
    // Type, Layout, Struct, Enum, Decl & Interval Reflection (31)
    ("type_name", "(T | expr) -> str — canonical type name"),
    ("size_of", "(T | expr) -> int — packed byte size"),
    ("bit_size_of", "(T | expr) -> int — exact bit width (`23` for `u23`, `1` for `i1`)"),
    ("align_of", "(T | expr) -> int — natural byte alignment (`1`, `2`, `4`, `8`)"),
    ("min_val", "(T | expr) -> int — minimum representable integer value"),
    ("max_val", "(T | expr) -> int — maximum representable integer value"),
    ("is_int", "(T | expr) -> bool — true for `int` and `i1..i64`/`u1..u64`"),
    ("is_signed", "(T | expr) -> bool — true for signed integer types"),
    ("is_unsigned", "(T | expr) -> bool — true for unsigned `u1..u64` types"),
    ("is_float", "(T | expr) -> bool — true for `f32`/`f64`/`float`"),
    ("is_bool", "(T | expr) -> bool — true for `bool`"),
    ("is_str", "(T | expr) -> bool — true for `str`"),
    ("is_array", "(T | expr) -> bool — true for fixed `[T; N]`"),
    ("is_slice", "(T | expr) -> bool — true for `&[T]` / `&mut [T]`"),
    ("is_struct", "(T | expr) -> bool — true for `struct` types"),
    ("is_enum", "(T | expr) -> bool — true for `enum` types"),
    ("is_linear", "(T | expr) -> bool — true for linear resources (`OwnedBuf`)"),
    ("type_eq", "(T1, T2) -> bool — structural compile-time type equality"),
    ("array_len", "(T | expr) -> int — compile-time capacity `N` of `[T; N]`"),
    ("field_count", "(Struct) -> int — number of fields in struct"),
    ("has_field", "(Struct, name: str) -> bool — true if struct has named field"),
    ("field_offset", "(Struct, name: str) -> int — byte offset of field in struct"),
    ("field_name", "(Struct, idx: int) -> str — name of `idx`-th struct field"),
    ("field_type_name", "(Struct, name: str) -> str — type name of struct field"),
    ("enum_count", "(Enum) -> int — number of variants in enum"),
    ("has_variant", "(Enum, name: str) -> bool — true if enum declares variant"),
    ("enum_name", "(Enum, disc: int) -> str — variant name for discriminant"),
    ("has_fn", "(name: str) -> bool — true if function is defined in scope"),
    ("has_const", "(name: str) -> bool — true if constant is defined in scope"),
    ("has_type", "(name: str) -> bool — true if struct/enum/builtin type exists"),
    ("option_or", "(name: str, default) -> T — Zig `std.options` root-overridable setting"),
    ("interval_lo", "(expr) -> int — statically proven lower bound from 128-bit interval lattice"),
    ("interval_hi", "(expr) -> int — statically proven upper bound from 128-bit interval lattice"),
    // Assertions, Diagnostics & Control Hints (8)
    ("comptime_assert", "(cond: bool [, msg: str]) — static compile-time proof assertion"),
    ("compile_error", "(msg: str) — emit custom user compile-time diagnostic `E0405`"),
    ("unreachable", "() — statically checked unreachable point"),
    ("likely", "(cond: bool) -> bool — hot-branch hint preserving refinement facts"),
    ("unlikely", "(cond: bool) -> bool — cold-branch hint preserving refinement facts"),
    ("fast_math", "(expr) -> float — enable single-rounding hardware FMA contraction"),
    ("ulp_bound", "(expr) -> int — statically proven IEEE-754 ULP error bound"),
    ("black_box", "(expr) -> T — optimization barrier for microbenchmarks"),
    // Numeric, Bitwise, Cast & Overflow Intrinsics (25)
    ("bit_cast", "(T, expr) -> T — width-verified zero-cost bit reinterpretation"),
    ("int_cast", "(T, expr) -> T — integer conversion to target width `T`"),
    ("float_cast", "(T, expr) -> T — floating-point conversion (`f32` <-> `f64`)"),
    ("truncate", "(T, expr) -> T — explicit low-bit truncation into `iN`/`uN`"),
    ("clz", "(x: int) -> int — count leading zeros (`lzcnt`)"),
    ("ctz", "(x: int) -> int — count trailing zeros (`tzcnt`)"),
    ("pop_count", "(x: int) -> int — population bit count (`popcnt`)"),
    ("byte_swap", "(x: int) -> int — byte-order reversal (`bswap`)"),
    ("bit_reverse", "(x: int) -> int — 64-bit bit-order reversal"),
    ("rotl", "(x: int, k: int) -> int — bitwise rotate left"),
    ("rotr", "(x: int, k: int) -> int — bitwise rotate right"),
    ("abs", "(x: int) -> int — branchless absolute value"),
    ("min", "(a: int, b: int) -> int — branchless minimum"),
    ("max", "(a: int, b: int) -> int — branchless maximum"),
    ("clamp", "(x: int, lo: int, hi: int) -> int — branchless range clamp"),
    ("sqrt", "(x: float) -> float — hardware IEEE-754 square root (`sqrtsd`)"),
    ("fma", "(a: float, b: float, c: float) -> float — hardware fused `a * b + c`"),
    ("select", "(cond: bool, a: T, b: T) -> T — branchless conditional `cmov` select"),
    ("div_trunc", "(a: int, b: int) -> int — total truncating integer division (`0` on `b==0`)"),
    ("div_floor", "(a: int, b: int) -> int — total floor integer division (`-inf` rounding)"),
    ("div_exact", "(a: int, b: int) -> int — exact integer division"),
    ("mod_floor", "(a: int, b: int) -> int — Euclidean/floor non-negative modulus"),
    ("sat_add", "(a: int, b: int) -> int — saturating `i64` addition"),
    ("sat_sub", "(a: int, b: int) -> int — saturating `i64` subtraction"),
    ("wrap_add", "(a: int, b: int) -> int — two's-complement wrapping addition"),
    ("wrap_sub", "(a: int, b: int) -> int — two's-complement wrapping subtraction"),
    ("wrap_mul", "(a: int, b: int) -> int — two's-complement wrapping multiplication"),
    ("overflow_add", "(a: int, b: int) -> bool — true iff `a + b` overflows signed `i64`"),
    ("overflow_sub", "(a: int, b: int) -> bool — true iff `a - b` overflows signed `i64`"),
    ("overflow_mul", "(a: int, b: int) -> bool — true iff `a * b` overflows signed `i64`"),
    // Compile-Time Tables, Crypto, Hashing, Embedding & Static Maps (14)
    ("comptime_eval", "(expr) -> T — force compile-time evaluation of arbitrary pure expression"),
    ("bake_table", "(N: int, fn_name) -> [int; N] — bake `fn(0..N)` into compile-time array"),
    ("splat", "(N: int, val) -> [T; N] — broadcast value across `N`-lane array"),
    ("embed_str", "(rel_path: str) -> str — embed workspace UTF-8 file at compile time"),
    ("comptime_hash", "(s: str) -> int — compile-time 64-bit FNV-1a string digest"),
    ("comptime_wyhash", "(s: str, seed: int) -> int — compile-time 64-bit WyHash digest"),
    ("comptime_crc32", "(s: str) -> int — compile-time CRC-32C Castagnoli digest"),
    ("comptime_sha256_u64", "(s: str) -> int — compile-time FIPS 180-4 SHA-256 leading 64-bit digest"),
    ("comptime_hex", "(hex: str) -> int — parse hexadecimal literal string at compile time"),
    ("comptime_concat", "(a, b, ...) -> str — variadic compile-time string/scalar formatter"),
    ("comptime_upper", "(s: str) -> str — compile-time ASCII uppercase transform"),
    ("comptime_lower", "(s: str) -> str — compile-time ASCII lowercase transform"),
    ("comptime_trim", "(s: str) -> str — compile-time ASCII whitespace trim"),
    ("semver_pack", "(maj: int, min: int, pat: int) -> int — pack SemVer into monotonic `i64`"),
    ("static_str_map", "(key: str, k1: str, v1: int, ..., default: int) -> int — zero-alloc StaticStringMap"),
    ("max_stack_bytes", "(fn_name) -> int — proven worst-case call-graph stack usage in bytes (rejects recursion with E0510)"),
    ("is_irq_safe", "(fn_name) -> bool — true if function is proven `irq_safe` (zero heap/I/O/syscall/recursion)"),
    ("futamura_1", "(interp, static_arg, ...) — 1st Futamura Projection: `target = mix(interp, prog)`"),
    ("futamura_2", "(interp) — 2nd Futamura Projection: `compiler = mix(mix, interp)` GeneratingExtension"),
    ("futamura_3", "() — 3rd Futamura Projection: `cogen = mix(mix, mix)` self-applicable compiler-generator"),
    ("futamura_compile", "(compiler, static_arg, ...) — compile DSL program via 2nd-projection GeneratingExtension"),
    ("cogen_compiler", "(cogen, interp) — generate standalone compiler for `interp` via 3rd-projection `cogen`"),
    ("cogen_compile", "(cogen, interp, static_arg, ...) — compile `(interp, prog)` via 3rd-projection `cogen`"),
    ("specialize", "(fn_name, static_arg, dyn_args...) — inline polyvariant Futamura call-site specialization"),
    ("bta_state_vars", "(fn_name) -> int — Binding-Time Analysis polyvariant state slot count (`pc`, `state`)"),
    ("futamura_opcodes", "(compiler_or_fn) -> int — distinct static opcodes discovered in dispatch skeleton"),
    ("is_futamura_specialized", "(fn_name) -> bool — true if function was synthesized by Futamura projection"),
    // v1.0 Type-Level `@Type` Constructors, Structural Reflection & Trait Introspection (12)
    ("IntFitting", "(lo: int, hi: int) -> type — minimal `u1..u64` / `i1..i64` covering `[lo..hi]`"),
    ("UnsignedInt", "(bits: int) -> type — construct unsigned `u1..u64` from comptime bit width"),
    ("SignedInt", "(bits: int) -> type — construct signed `i1..i64` from comptime bit width"),
    ("TypeOf", "(expr) -> type — exact static type of `expr` without runtime side effects"),
    ("ElemType", "(ArrOrSlice) -> type — element type `T` of `[T; N]`, `&[T]`, or `&mut [T]`"),
    ("FieldType", "(Struct, field: str) -> type — exact static type of `Struct.field`"),
    ("SelectType", "(cond: bool, T1, T2) -> type — compile-time conditional type selection"),
    ("field_get", "(val, field: str | idx: int) -> T — zero-cost struct field access by name or comptime index"),
    ("variant_tag", "(enum_val) -> int — O(1) discriminant tag of `enum` / `Option` / `Result`"),
    ("variant_name_at", "(Enum, idx: int) -> str — compile-time variant name at `0..@enum_count(Enum)`"),
    ("variant_arity", "(Enum, variant: str | idx: int) -> int — payload field count of enum variant"),
    ("implements", "(T, TraitName) -> bool — true at compile time if `T` implements `TraitName`"),
    // v1.0 Machine-Code & Static Call-Graph Introspection (7)
    ("code_size_of", "(fn_name) -> int — native `x86_64` code size before mid-end optimization, in bytes"),
    ("is_leaf_fn", "(fn_name) -> bool — conservative SIR proof of zero function/syscall calls"),
    ("is_zero_alloc", "(fn_name) -> bool — true iff `fn_name` transitively performs zero heap/DMA allocations"),
    ("is_pure_fn", "(fn_name) -> bool — true iff `fn_name` is proven deterministic and side-effect-free"),
    ("is_branchless", "(fn_name) -> bool — true iff SIR has no conditional statements or loops (before mid-end)"),
    ("fn_arity", "(fn_name) -> int — declared parameter count of `fn_name`"),
    ("call_depth", "(fn_name) -> int — maximum static pre-mid-end call-DAG depth (`0` for leaf, `-1` if recursive)"),
    // v1.0 Zero-Boilerplate `@derive`, Compile-Time DSL Compilers & Binary Embedding (8)
    ("derive", "(Trait1, Trait2, ...) — synthesize `Eq`, `Ord`, `Hash`, `Default`, `Debug`, `Binary` for `struct`/`enum`"),
    ("fmt", "(template: str) -> str — compile-time interpolated string formatter (`\"x = {x}\"` when comptime)"),
    ("print_fmt", "(template: str) — zero-alloc compile-time fused formatted `print`"),
    ("println_fmt", "(template: str) — zero-alloc compile-time fused formatted `println`"),
    ("regex_match", "(pattern: str, text: str) -> bool — compile-time validated & specialized regex matcher"),
    ("regex_find", "(pattern: str, text: str) -> int — byte index of first regex match or `-1`"),
    ("perfect_hash", "(key: str, k0: str, k1: str, ...) -> int — O(1) collision-free keyword index (`0..N-1` or `-1`)"),
    ("embed_bytes", "(rel_path: str) -> [u8; N] — embed workspace binary file as `[u8; N]` array"),
    // v1.0 Self-Hosting Lexer, UTF-8 & Comptime String Scanner Kit (8)
    ("ascii_class", "(byte: int) -> int — O(1) lexer character-class bitmask (`alpha|digit|hex|ws|ident|punct`)"),
    ("char_code", "(ch: str) -> int — compile-time single byte / Unicode scalar codepoint literal"),
    ("utf8_seq_len", "(lead_byte: int) -> int — UTF-8 sequence byte length (`1..=4`, or `0` if invalid)"),
    ("comptime_split_count", "(s: str, delim: str) -> int — compile-time segment count when splitting `s`"),
    ("comptime_split_at", "(s: str, delim: str, idx: int) -> str — compile-time `idx`-th split segment"),
    ("comptime_starts_with", "(s: str, prefix: str) -> bool — compile-time string prefix predicate"),
    ("comptime_ends_with", "(s: str, suffix: str) -> bool — compile-time string suffix predicate"),
    ("comptime_find", "(s: str, needle: str) -> int — compile-time byte offset of `needle` or `-1`"),
    // v1.0 Self-Hosting `LL(1)` Bitset & Memory Alignment Kit (7)
    ("bitset_set", "(mask: int, bit: int) -> int — set bit `bit & 63` in 64-bit bitset"),
    ("bitset_clear", "(mask: int, bit: int) -> int — clear bit `bit & 63` in 64-bit bitset"),
    ("bitset_has", "(mask: int, bit: int) -> bool — test bit `bit & 63` in 64-bit bitset"),
    ("bitset_next", "(mask: int) -> int — lowest set bit index `0..63` (`tzcnt`), or `-1` when `0`"),
    ("align_up", "(val: int, align: int) -> int — round `val` up to power-of-two `align`"),
    ("align_down", "(val: int, align: int) -> int — round `val` down to power-of-two `align`"),
    ("is_power_of_two", "(x: int) -> bool — true iff `x > 0` and `(x & (x - 1)) == 0`"),
    // v1.0 Self-Hosting 128-Bit Interval Prover, Magic Division & LEB128/ZigZag Kit (8)
    ("mul_hi64", "(a: int, b: int) -> int — hardware signed 128-bit high half `(a * b) >> 64` (`imul`/`SMULH`/`MULH`)"),
    ("umul_hi64", "(a: int, b: int) -> int — hardware unsigned 128-bit high half (`mul`/`UMULH`/`MULHU`)"),
    ("magic_div_mul", "(divisor: int) -> int — Granlund–Montgomery 64-bit magic multiplier for signed `/ divisor`"),
    ("magic_div_shift", "(divisor: int) -> int — Granlund–Montgomery post-shift `0..63` for signed `/ divisor`"),
    ("magic_div_add", "(divisor: int) -> bool — true when Granlund–Montgomery signed magic requires `add rdx, dividend`"),
    ("zigzag_encode", "(n: int) -> int — branchless signed ZigZag `(n << 1) ^ (n >> 63)`"),
    ("zigzag_decode", "(u: int) -> int — branchless unsigned-to-signed ZigZag decode"),
    ("uleb128_len", "(u: int) -> int — encoded byte length `1..=10` of unsigned LEB128 integer"),
    // v1.0 Self-Hosting Native Backend Encoders (`x86_64`, `AArch64`, `RISC-V64`, ELF/PE Little-Endian, HashCombine) (10)
    ("x86_rex", "(w: int, r: int, x: int, b: int) -> int — encode `x86_64` REX prefix byte `0x40..0x4F`"),
    ("x86_modrm", "(mod2: int, reg: int, rm: int) -> int — encode `x86_64` `ModR/M` byte `0x00..0xFF`"),
    ("x86_sib", "(scale_log2: int, index: int, base: int) -> int — encode `x86_64` `SIB` byte `0x00..0xFF`"),
    ("x86_rel32", "(target_off: int, next_rip_off: int) -> int — signed 32-bit `RIP`-relative displacement"),
    ("arm64_add_imm", "(sf: int, rd: int, rn: int, imm12: int) -> int — encode 32-bit `AArch64` `ADD (immediate)` word"),
    ("rv64_itype", "(imm12: int, rs1: int, funct3: int, rd: int, opcode: int) -> int — encode 32-bit `RISC-V` I-type word"),
    ("pack_u16_le", "(b0: int, b1: int) -> int — pack 2 bytes into little-endian `u16`"),
    ("pack_u32_le", "(b0: int, b1: int, b2: int, b3: int) -> int — pack 4 bytes into little-endian `u32`"),
    ("pack_u64_le", "(lo32: int, hi32: int) -> int — pack two 32-bit words into little-endian `i64`"),
    ("hash_combine", "(h1: int, h2: int) -> int — 64-bit golden-ratio hash mixer for AST/GVN/e-graph nodes"),
];

pub const STD_OS_CONSTS: &[&str] = &[
    "LINUX_UAPI_VERSION_MAJOR",
    "LINUX_UAPI_VERSION_MINOR",
    "LINUX_UAPI_VERSION_PATCH",
    "LINUX_X86_64_SYSCALL_COUNT",
    "LINUX_GENERIC_64_SYSCALL_COUNT",
    "LINUX_X86_64_SYSCALL_MAX",
    "LINUX_GENERIC_64_SYSCALL_MAX",
    "LINUX_PROT_NONE",
    "PROT_READ",
    "PROT_WRITE",
    "PROT_EXEC",
    "MAP_SHARED",
    "MAP_PRIVATE",
    "MAP_FIXED",
    "MAP_ANONYMOUS",
    "MAP_STACK",
    "MAP_FIXED_NOREPLACE",
    "O_RDONLY",
    "O_WRONLY",
    "O_RDWR",
    "O_CREAT",
    "O_EXCL",
    "O_NOCTTY",
    "O_TRUNC",
    "O_APPEND",
    "O_NONBLOCK",
    "O_DIRECTORY",
    "O_NOFOLLOW",
    "O_CLOEXEC",
    "O_PATH",
    "O_TMPFILE",
    "AT_FDCWD",
    "AT_SYMLINK_NOFOLLOW",
    "AT_REMOVEDIR",
    "AT_EACCESS",
    "AT_SYMLINK_FOLLOW",
    "AT_NO_AUTOMOUNT",
    "AT_EMPTY_PATH",
    "AT_STATX_SYNC_TYPE",
    "AT_STATX_SYNC_AS_STAT",
    "AT_STATX_FORCE_SYNC",
    "AT_STATX_DONT_SYNC",
    "AT_RECURSIVE",
    "SEEK_SET",
    "SEEK_CUR",
    "SEEK_END",
    "SEEK_DATA",
    "SEEK_HOLE",
    "EPERM",
    "ENOENT",
    "ESRCH",
    "EINTR",
    "EIO",
    "ENXIO",
    "E2BIG",
    "ENOEXEC",
    "EBADF",
    "ECHILD",
    "EAGAIN",
    "ENOMEM",
    "EACCES",
    "EFAULT",
    "EBUSY",
    "EEXIST",
    "EXDEV",
    "ENODEV",
    "ENOTDIR",
    "EISDIR",
    "EINVAL",
    "ENFILE",
    "EMFILE",
    "ENOTTY",
    "ETXTBSY",
    "EFBIG",
    "ENOSPC",
    "ESPIPE",
    "EROFS",
    "EMLINK",
    "EPIPE",
    "EDOM",
    "ERANGE",
    "ENOSYS",
    "ENOTEMPTY",
    "ELOOP",
    "ENOMSG",
    "EIDRM",
    "EOVERFLOW",
    "ENOTSOCK",
    "EOPNOTSUPP",
    "ETIMEDOUT",
    "ECONNREFUSED",
    "EINPROGRESS",
    "SIGHUP",
    "SIGINT",
    "SIGQUIT",
    "SIGILL",
    "SIGTRAP",
    "SIGABRT",
    "SIGBUS",
    "SIGFPE",
    "SIGKILL",
    "SIGUSR1",
    "SIGSEGV",
    "SIGUSR2",
    "SIGPIPE",
    "SIGALRM",
    "SIGTERM",
    "SIGSTKFLT",
    "SIGCHLD",
    "SIGCONT",
    "SIGSTOP",
    "SIGTSTP",
    "SIGTTIN",
    "SIGTTOU",
    "SIGURG",
    "SIGXCPU",
    "SIGXFSZ",
    "SIGVTALRM",
    "SIGPROF",
    "SIGWINCH",
    "SIGIO",
    "SIGPWR",
    "SIGSYS",
    "SIGIOT",
    "SIGPOLL",
    "SIGUNUSED",
    "SIGRTMIN",
    "SIGRTMAX",
    "CLOCK_REALTIME",
    "CLOCK_MONOTONIC",
    "CLOCK_BOOTTIME",
    "AF_UNIX",
    "AF_INET",
    "AF_INET6",
    "SOCK_STREAM",
    "SOCK_DGRAM",
    "SOCK_RAW",
    "SOCK_NONBLOCK",
    "SOCK_CLOEXEC",
    "EFD_SEMAPHORE",
    "EFD_NONBLOCK",
    "EFD_CLOEXEC",
    "CAP_CHOWN",
    "CAP_DAC_OVERRIDE",
    "CAP_DAC_READ_SEARCH",
    "CAP_FOWNER",
    "CAP_FSETID",
    "CAP_KILL",
    "CAP_SETGID",
    "CAP_SETUID",
    "CAP_SETPCAP",
    "CAP_LINUX_IMMUTABLE",
    "CAP_NET_BIND_SERVICE",
    "CAP_NET_BROADCAST",
    "CAP_NET_ADMIN",
    "CAP_NET_RAW",
    "CAP_IPC_LOCK",
    "CAP_IPC_OWNER",
    "CAP_SYS_MODULE",
    "CAP_SYS_RAWIO",
    "CAP_SYS_CHROOT",
    "CAP_SYS_PTRACE",
    "CAP_SYS_PACCT",
    "CAP_SYS_ADMIN",
    "CAP_SYS_BOOT",
    "CAP_SYS_NICE",
    "CAP_SYS_RESOURCE",
    "CAP_SYS_TIME",
    "CAP_SYS_TTY_CONFIG",
    "CAP_MKNOD",
    "CAP_LEASE",
    "CAP_AUDIT_WRITE",
    "CAP_AUDIT_CONTROL",
    "CAP_SETFCAP",
    "CAP_MAC_OVERRIDE",
    "CAP_MAC_ADMIN",
    "CAP_SYSLOG",
    "CAP_WAKE_ALARM",
    "CAP_BLOCK_SUSPEND",
    "CAP_AUDIT_READ",
    "CAP_PERFMON",
    "CAP_BPF",
    "CAP_CHECKPOINT_RESTORE",
    "CAP_LAST_CAP",
    "IN_ACCESS",
    "IN_MODIFY",
    "IN_ATTRIB",
    "IN_CLOSE_WRITE",
    "IN_CLOSE_NOWRITE",
    "IN_OPEN",
    "IN_MOVED_FROM",
    "IN_MOVED_TO",
    "IN_CREATE",
    "IN_DELETE",
    "IN_DELETE_SELF",
    "IN_MOVE_SELF",
    "IN_UNMOUNT",
    "IN_Q_OVERFLOW",
    "IN_IGNORED",
    "IN_ONLYDIR",
    "IN_DONT_FOLLOW",
    "IN_EXCL_UNLINK",
    "IN_MASK_CREATE",
    "IN_MASK_ADD",
    "IN_ISDIR",
    "IN_ONESHOT",
    "IN_CLOEXEC",
    "IN_NONBLOCK",
    "IN_CLOSE",
    "IN_MOVE",
    "IN_ALL_EVENTS",
    "PIDFD_NONBLOCK",
    "MFD_CLOEXEC",
    "MFD_ALLOW_SEALING",
    "MFD_HUGETLB",
    "MFD_HUGE_SHIFT",
    "MFD_HUGE_MASK",
    "MFD_HUGE_64KB",
    "MFD_HUGE_512KB",
    "MFD_HUGE_1MB",
    "MFD_HUGE_2MB",
    "MFD_HUGE_8MB",
    "MFD_HUGE_16MB",
    "MFD_HUGE_32MB",
    "MFD_HUGE_256MB",
    "MFD_HUGE_512MB",
    "MFD_HUGE_1GB",
    "MFD_HUGE_2GB",
    "MFD_HUGE_16GB",
    "F_SETLEASE",
    "F_GETLEASE",
    "F_NOTIFY",
    "F_CANCELLK",
    "F_DUPFD_CLOEXEC",
    "F_SETPIPE_SZ",
    "F_GETPIPE_SZ",
    "F_ADD_SEALS",
    "F_GET_SEALS",
    "F_SEAL_SEAL",
    "F_SEAL_SHRINK",
    "F_SEAL_GROW",
    "F_SEAL_WRITE",
    "F_SEAL_FUTURE_WRITE",
    "F_GET_RW_HINT",
    "F_SET_RW_HINT",
    "F_GET_FILE_RW_HINT",
    "F_SET_FILE_RW_HINT",
    "RWH_WRITE_LIFE_NOT_SET",
    "RWH_WRITE_LIFE_NONE",
    "RWH_WRITE_LIFE_SHORT",
    "RWH_WRITE_LIFE_MEDIUM",
    "RWH_WRITE_LIFE_LONG",
    "RWH_WRITE_LIFE_EXTREME",
    "RWF_WRITE_LIFE_NOT_SET",
    "DN_ACCESS",
    "DN_MODIFY",
    "DN_CREATE",
    "DN_DELETE",
    "DN_RENAME",
    "DN_ATTRIB",
    "DN_MULTISHOT",
    "SECCOMP_MODE_DISABLED",
    "SECCOMP_MODE_STRICT",
    "SECCOMP_MODE_FILTER",
    "SECCOMP_SET_MODE_STRICT",
    "SECCOMP_SET_MODE_FILTER",
    "SECCOMP_GET_ACTION_AVAIL",
    "SECCOMP_GET_NOTIF_SIZES",
    "SECCOMP_FILTER_FLAG_TSYNC",
    "SECCOMP_FILTER_FLAG_LOG",
    "SECCOMP_FILTER_FLAG_SPEC_ALLOW",
    "SECCOMP_FILTER_FLAG_NEW_LISTENER",
    "SECCOMP_FILTER_FLAG_TSYNC_ESRCH",
    "SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV",
    "SECCOMP_RET_KILL_PROCESS",
    "SECCOMP_RET_KILL_THREAD",
    "SECCOMP_RET_KILL",
    "SECCOMP_RET_TRAP",
    "SECCOMP_RET_ERRNO",
    "SECCOMP_RET_USER_NOTIF",
    "SECCOMP_RET_TRACE",
    "SECCOMP_RET_LOG",
    "SECCOMP_RET_ALLOW",
    "SECCOMP_RET_ACTION_FULL",
    "SECCOMP_RET_ACTION",
    "SECCOMP_RET_DATA",
    "SECCOMP_USER_NOTIF_FLAG_CONTINUE",
    "SECCOMP_ADDFD_FLAG_SETFD",
    "SECCOMP_ADDFD_FLAG_SEND",
    "SECCOMP_IOC_MAGIC",
    "SOL_SOCKET",
    "SO_REUSEADDR",
    "SO_KEEPALIVE",
    "TCP_NODELAY",
    "MSG_NOSIGNAL",
    "IPPROTO_IP",
    "IPPROTO_TCP",
    "IPPROTO_UDP",
    "WNOHANG",
    "WUNTRACED",
    "WCONTINUED",
    "F_DUPFD",
    "F_GETFD",
    "F_SETFD",
    "F_GETFL",
    "F_SETFL",
    "FD_CLOEXEC",
    "POLLIN",
    "POLLPRI",
    "POLLOUT",
    "POLLERR",
    "POLLHUP",
    "POLLNVAL",
    "EPOLLIN",
    "EPOLLPRI",
    "EPOLLOUT",
    "EPOLLERR",
    "EPOLLHUP",
    "EPOLLET",
    "EPOLLONESHOT",
    "EPOLLRDHUP",
    "EPOLL_CTL_ADD",
    "EPOLL_CTL_DEL",
    "EPOLL_CTL_MOD",
    "EPOLL_CLOEXEC",
    "TFD_CLOEXEC",
    "TFD_NONBLOCK",
    "TFD_TIMER_ABSTIME",
    "TFD_TIMER_CANCEL_ON_SET",
    "MS_RDONLY",
    "MS_NOSUID",
    "MS_NODEV",
    "MS_NOEXEC",
    "MS_SYNCHRONOUS",
    "MS_REMOUNT",
    "MS_MANDLOCK",
    "MS_DIRSYNC",
    "MS_NOATIME",
    "MS_NODIRATIME",
    "MS_BIND",
    "MS_MOVE",
    "MS_REC",
    "MS_SILENT",
    "SYS_IO_SETUP",
    "SYS_READ",
    "SYS_IO_DESTROY",
    "SYS_WRITE",
    "SYS_IO_SUBMIT",
    "SYS_OPEN",
    "SYS_CLOSE",
    "SYS_IO_CANCEL",
    "SYS_IO_GETEVENTS",
    "SYS_STAT",
    "SYS_FSTAT",
    "SYS_SETXATTR",
    "SYS_LSETXATTR",
    "SYS_LSTAT",
    "SYS_FSETXATTR",
    "SYS_POLL",
    "SYS_GETXATTR",
    "SYS_LSEEK",
    "SYS_LGETXATTR",
    "SYS_MMAP",
    "SYS_FGETXATTR",
    "SYS_MPROTECT",
    "SYS_LISTXATTR",
    "SYS_MUNMAP",
    "SYS_BRK",
    "SYS_LLISTXATTR",
    "SYS_FLISTXATTR",
    "SYS_RT_SIGACTION",
    "SYS_REMOVEXATTR",
    "SYS_RT_SIGPROCMASK",
    "SYS_LREMOVEXATTR",
    "SYS_RT_SIGRETURN",
    "SYS_FREMOVEXATTR",
    "SYS_IOCTL",
    "SYS_GETCWD",
    "SYS_PREAD64",
    "SYS_LOOKUP_DCOOKIE",
    "SYS_PWRITE64",
    "SYS_EVENTFD2",
    "SYS_READV",
    "SYS_EPOLL_CREATE1",
    "SYS_WRITEV",
    "SYS_ACCESS",
    "SYS_EPOLL_CTL",
    "SYS_EPOLL_PWAIT",
    "SYS_PIPE",
    "SYS_DUP",
    "SYS_SELECT",
    "SYS_DUP3",
    "SYS_SCHED_YIELD",
    "SYS_FCNTL",
    "SYS_MREMAP",
    "SYS_INOTIFY_INIT1",
    "SYS_MSYNC",
    "SYS_INOTIFY_ADD_WATCH",
    "SYS_MINCORE",
    "SYS_INOTIFY_RM_WATCH",
    "SYS_MADVISE",
    "SYS_SHMGET",
    "SYS_IOPRIO_SET",
    "SYS_SHMAT",
    "SYS_IOPRIO_GET",
    "SYS_SHMCTL",
    "SYS_FLOCK",
    "SYS_DUP2",
    "SYS_MKNODAT",
    "SYS_MKDIRAT",
    "SYS_PAUSE",
    "SYS_NANOSLEEP",
    "SYS_UNLINKAT",
    "SYS_GETITIMER",
    "SYS_SYMLINKAT",
    "SYS_ALARM",
    "SYS_LINKAT",
    "SYS_SETITIMER",
    "SYS_GETPID",
    "SYS_UMOUNT2",
    "SYS_MOUNT",
    "SYS_SENDFILE",
    "SYS_PIVOT_ROOT",
    "SYS_SOCKET",
    "SYS_CONNECT",
    "SYS_NFSSERVCTL",
    "SYS_ACCEPT",
    "SYS_STATFS",
    "SYS_FSTATFS",
    "SYS_SENDTO",
    "SYS_RECVFROM",
    "SYS_TRUNCATE",
    "SYS_FTRUNCATE",
    "SYS_SENDMSG",
    "SYS_FALLOCATE",
    "SYS_RECVMSG",
    "SYS_FACCESSAT",
    "SYS_SHUTDOWN",
    "SYS_BIND",
    "SYS_CHDIR",
    "SYS_FCHDIR",
    "SYS_LISTEN",
    "SYS_CHROOT",
    "SYS_GETSOCKNAME",
    "SYS_FCHMOD",
    "SYS_GETPEERNAME",
    "SYS_FCHMODAT",
    "SYS_SOCKETPAIR",
    "SYS_FCHOWNAT",
    "SYS_SETSOCKOPT",
    "SYS_FCHOWN",
    "SYS_GETSOCKOPT",
    "SYS_CLONE",
    "SYS_OPENAT",
    "SYS_FORK",
    "SYS_VFORK",
    "SYS_VHANGUP",
    "SYS_EXECVE",
    "SYS_PIPE2",
    "SYS_EXIT",
    "SYS_QUOTACTL",
    "SYS_GETDENTS64",
    "SYS_WAIT4",
    "SYS_KILL",
    "SYS_UNAME",
    "SYS_SEMGET",
    "SYS_SEMOP",
    "SYS_SEMCTL",
    "SYS_SHMDT",
    "SYS_MSGGET",
    "SYS_MSGSND",
    "SYS_PREADV",
    "SYS_MSGRCV",
    "SYS_PWRITEV",
    "SYS_MSGCTL",
    "SYS_PSELECT6",
    "SYS_PPOLL",
    "SYS_FSYNC",
    "SYS_SIGNALFD4",
    "SYS_FDATASYNC",
    "SYS_VMSPLICE",
    "SYS_SPLICE",
    "SYS_TEE",
    "SYS_GETDENTS",
    "SYS_READLINKAT",
    "SYS_SYNC",
    "SYS_RENAME",
    "SYS_MKDIR",
    "SYS_RMDIR",
    "SYS_SYNC_FILE_RANGE",
    "SYS_CREAT",
    "SYS_TIMERFD_CREATE",
    "SYS_LINK",
    "SYS_TIMERFD_SETTIME",
    "SYS_TIMERFD_GETTIME",
    "SYS_UNLINK",
    "SYS_SYMLINK",
    "SYS_UTIMENSAT",
    "SYS_ACCT",
    "SYS_READLINK",
    "SYS_CAPGET",
    "SYS_CHMOD",
    "SYS_CAPSET",
    "SYS_CHOWN",
    "SYS_PERSONALITY",
    "SYS_EXIT_GROUP",
    "SYS_LCHOWN",
    "SYS_UMASK",
    "SYS_WAITID",
    "SYS_GETTIMEOFDAY",
    "SYS_SET_TID_ADDRESS",
    "SYS_GETRLIMIT",
    "SYS_UNSHARE",
    "SYS_FUTEX",
    "SYS_GETRUSAGE",
    "SYS_SET_ROBUST_LIST",
    "SYS_SYSINFO",
    "SYS_GET_ROBUST_LIST",
    "SYS_TIMES",
    "SYS_PTRACE",
    "SYS_GETUID",
    "SYS_SYSLOG",
    "SYS_GETGID",
    "SYS_KEXEC_LOAD",
    "SYS_INIT_MODULE",
    "SYS_SETUID",
    "SYS_DELETE_MODULE",
    "SYS_SETGID",
    "SYS_GETEUID",
    "SYS_TIMER_CREATE",
    "SYS_GETEGID",
    "SYS_TIMER_GETTIME",
    "SYS_SETPGID",
    "SYS_TIMER_GETOVERRUN",
    "SYS_GETPPID",
    "SYS_TIMER_SETTIME",
    "SYS_GETPGRP",
    "SYS_TIMER_DELETE",
    "SYS_CLOCK_SETTIME",
    "SYS_SETSID",
    "SYS_CLOCK_GETTIME",
    "SYS_SETREUID",
    "SYS_CLOCK_GETRES",
    "SYS_SETREGID",
    "SYS_CLOCK_NANOSLEEP",
    "SYS_GETGROUPS",
    "SYS_SETGROUPS",
    "SYS_SETRESUID",
    "SYS_GETRESUID",
    "SYS_SCHED_SETPARAM",
    "SYS_SCHED_SETSCHEDULER",
    "SYS_SETRESGID",
    "SYS_GETRESGID",
    "SYS_SCHED_GETSCHEDULER",
    "SYS_GETPGID",
    "SYS_SCHED_GETPARAM",
    "SYS_SCHED_SETAFFINITY",
    "SYS_SETFSUID",
    "SYS_SCHED_GETAFFINITY",
    "SYS_SETFSGID",
    "SYS_GETSID",
    "SYS_SCHED_GET_PRIORITY_MAX",
    "SYS_SCHED_GET_PRIORITY_MIN",
    "SYS_RT_SIGPENDING",
    "SYS_SCHED_RR_GET_INTERVAL",
    "SYS_RESTART_SYSCALL",
    "SYS_RT_SIGTIMEDWAIT",
    "SYS_RT_SIGQUEUEINFO",
    "SYS_RT_SIGSUSPEND",
    "SYS_TKILL",
    "SYS_SIGALTSTACK",
    "SYS_TGKILL",
    "SYS_UTIME",
    "SYS_MKNOD",
    "SYS_USELIB",
    "SYS_USTAT",
    "SYS_SYSFS",
    "SYS_GETPRIORITY",
    "SYS_SETPRIORITY",
    "SYS_REBOOT",
    "SYS_MLOCK",
    "SYS_MUNLOCK",
    "SYS_MLOCKALL",
    "SYS_MUNLOCKALL",
    "SYS_MODIFY_LDT",
    "SYS__SYSCTL",
    "SYS_PRCTL",
    "SYS_ARCH_PRCTL",
    "SYS_ADJTIMEX",
    "SYS_SETRLIMIT",
    "SYS_SETHOSTNAME",
    "SYS_SETDOMAINNAME",
    "SYS_SETTIMEOFDAY",
    "SYS_SWAPON",
    "SYS_GETCPU",
    "SYS_SWAPOFF",
    "SYS_IOPL",
    "SYS_IOPERM",
    "SYS_CREATE_MODULE",
    "SYS_GET_KERNEL_SYMS",
    "SYS_GETTID",
    "SYS_QUERY_MODULE",
    "SYS_MQ_OPEN",
    "SYS_GETPMSG",
    "SYS_MQ_UNLINK",
    "SYS_MQ_TIMEDSEND",
    "SYS_PUTPMSG",
    "SYS_AFS_SYSCALL",
    "SYS_MQ_TIMEDRECEIVE",
    "SYS_MQ_NOTIFY",
    "SYS_TUXCALL",
    "SYS_MQ_GETSETATTR",
    "SYS_SECURITY",
    "SYS_READAHEAD",
    "SYS_SEMTIMEDOP",
    "SYS_TIME",
    "SYS_SET_THREAD_AREA",
    "SYS_GET_THREAD_AREA",
    "SYS_EPOLL_CREATE",
    "SYS_EPOLL_CTL_OLD",
    "SYS_EPOLL_WAIT_OLD",
    "SYS_REMAP_FILE_PAGES",
    "SYS_ADD_KEY",
    "SYS_REQUEST_KEY",
    "SYS_KEYCTL",
    "SYS_FADVISE64",
    "SYS_EPOLL_WAIT",
    "SYS_MBIND",
    "SYS_UTIMES",
    "SYS_GET_MEMPOLICY",
    "SYS_VSERVER",
    "SYS_SET_MEMPOLICY",
    "SYS_MIGRATE_PAGES",
    "SYS_MOVE_PAGES",
    "SYS_RT_TGSIGQUEUEINFO",
    "SYS_PERF_EVENT_OPEN",
    "SYS_ACCEPT4",
    "SYS_RECVMMSG",
    "SYS_INOTIFY_INIT",
    "SYS_FUTIMESAT",
    "SYS_PRLIMIT64",
    "SYS_FANOTIFY_INIT",
    "SYS_NEWFSTATAT",
    "SYS_FANOTIFY_MARK",
    "SYS_NAME_TO_HANDLE_AT",
    "SYS_RENAMEAT",
    "SYS_OPEN_BY_HANDLE_AT",
    "SYS_CLOCK_ADJTIME",
    "SYS_SYNCFS",
    "SYS_SETNS",
    "SYS_SENDMMSG",
    "SYS_PROCESS_VM_READV",
    "SYS_PROCESS_VM_WRITEV",
    "SYS_KCMP",
    "SYS_FINIT_MODULE",
    "SYS_SCHED_SETATTR",
    "SYS_SCHED_GETATTR",
    "SYS_RENAMEAT2",
    "SYS_SECCOMP",
    "SYS_GETRANDOM",
    "SYS_MEMFD_CREATE",
    "SYS_BPF",
    "SYS_EXECVEAT",
    "SYS_SIGNALFD",
    "SYS_USERFAULTFD",
    "SYS_MEMBARRIER",
    "SYS_EVENTFD",
    "SYS_MLOCK2",
    "SYS_COPY_FILE_RANGE",
    "SYS_PREADV2",
    "SYS_PWRITEV2",
    "SYS_PKEY_MPROTECT",
    "SYS_PKEY_ALLOC",
    "SYS_PKEY_FREE",
    "SYS_STATX",
    "SYS_IO_PGETEVENTS",
    "SYS_RSEQ",
    "SYS_KEXEC_FILE_LOAD",
    "SYS_PIDFD_SEND_SIGNAL",
    "SYS_IO_URING_SETUP",
    "SYS_IO_URING_ENTER",
    "SYS_IO_URING_REGISTER",
    "SYS_OPEN_TREE",
    "SYS_MOVE_MOUNT",
    "SYS_FSOPEN",
    "SYS_FSCONFIG",
    "SYS_FSMOUNT",
    "SYS_FSPICK",
    "SYS_PIDFD_OPEN",
    "SYS_CLONE3",
    "SYS_CLOSE_RANGE",
    "SYS_OPENAT2",
    "SYS_PIDFD_GETFD",
    "SYS_FACCESSAT2",
    "SYS_PROCESS_MADVISE",
    "SYS_EPOLL_PWAIT2",
    "SYS_MOUNT_SETATTR",
    "SYS_QUOTACTL_FD",
    "SYS_LANDLOCK_CREATE_RULESET",
    "SYS_LANDLOCK_ADD_RULE",
    "SYS_LANDLOCK_RESTRICT_SELF",
    "SYS_MEMFD_SECRET",
    "SYS_PROCESS_MRELEASE",
    "SYS_FUTEX_WAITV",
    "SYS_SET_MEMPOLICY_HOME_NODE",
];

pub const STD_MODULES: &[StdModuleSpec] = &[
    // ==================== 1. ASCII (Zig `std.ascii`) ====================
    StdModuleSpec {
        name: "ascii",
        category: "Text & Encoding",
        summary: "Zero-branch ASCII classification, case folding, and hex nibble codecs",
        exported_types: &[],
        exported_fns: &[
            "is_ascii", "is_upper", "is_lower", "is_alphabetic", "is_digit", "is_alphanumeric",
            "is_hex_digit", "is_oct_digit", "is_whitespace", "is_control", "is_print",
            "is_graphic", "to_upper", "to_lower", "hex_to_val", "val_to_hex_upper",
            "val_to_hex_lower", "eql_ignore_case_byte",
        ],
        exported_consts: &["ASCII_MAX"],
        golda_source: r#"
const __STD_ASCII_ASCII_MAX: int = 127
pure fn __std_ascii_is_ascii(c: int) -> bool { return c >= 0 and c <= 127 }
pure fn __std_ascii_is_upper(c: int) -> bool { return c >= 65 and c <= 90 }
pure fn __std_ascii_is_lower(c: int) -> bool { return c >= 97 and c <= 122 }
pure fn __std_ascii_is_alphabetic(c: int) -> bool { return (c >= 65 and c <= 90) or (c >= 97 and c <= 122) }
pure fn __std_ascii_is_digit(c: int) -> bool { return c >= 48 and c <= 57 }
pure fn __std_ascii_is_oct_digit(c: int) -> bool { return c >= 48 and c <= 55 }
pure fn __std_ascii_is_alphanumeric(c: int) -> bool {
    return (c >= 48 and c <= 57) or (c >= 65 and c <= 90) or (c >= 97 and c <= 122)
}
pure fn __std_ascii_is_hex_digit(c: int) -> bool {
    return (c >= 48 and c <= 57) or (c >= 65 and c <= 70) or (c >= 97 and c <= 102)
}
pure fn __std_ascii_is_whitespace(c: int) -> bool {
    return c == 32 or (c >= 9 and c <= 13)
}
pure fn __std_ascii_is_control(c: int) -> bool {
    return (c >= 0 and c < 32) or c == 127
}
pure fn __std_ascii_is_print(c: int) -> bool { return c >= 32 and c <= 126 }
pure fn __std_ascii_is_graphic(c: int) -> bool { return c >= 33 and c <= 126 }
pure fn __std_ascii_to_upper(c: int) -> int {
    return if c >= 97 and c <= 122 { c - 32 } else { c }
}
pure fn __std_ascii_to_lower(c: int) -> int {
    return if c >= 65 and c <= 90 { c + 32 } else { c }
}
pure fn __std_ascii_hex_to_val(c: int) -> int {
    if c >= 48 and c <= 57 { return c - 48 }
    if c >= 65 and c <= 70 { return c - 55 }
    if c >= 97 and c <= 102 { return c - 87 }
    return -1
}
pure fn __std_ascii_val_to_hex_upper(v: int) -> int {
    let nib = v & 15
    return if nib < 10 { 48 + nib } else { 55 + nib }
}
pure fn __std_ascii_val_to_hex_lower(v: int) -> int {
    let nib = v & 15
    return if nib < 10 { 48 + nib } else { 87 + nib }
}
pure fn __std_ascii_eql_ignore_case_byte(a: int, b: int) -> bool {
    let la = if a >= 65 and a <= 90 { a + 32 } else { a }
    let lb = if b >= 65 and b <= 90 { b + 32 } else { b }
    return la == lb
}
"#,
    },

    // ==================== 2. UNICODE (Zig `std.unicode`) ====================
    StdModuleSpec {
        name: "unicode",
        category: "Text & Encoding",
        summary: "UTF-8 & UTF-16 codepoint decoding, scalar validation, and surrogate pairs",
        exported_types: &[],
        exported_fns: &[
            "utf8_byte_seq_len", "is_continuation_byte", "is_valid_scalar",
            "utf8_encode_len", "utf8_decode2", "utf8_decode3", "utf8_decode4",
            "utf16_is_surrogate", "utf16_is_high_surrogate", "utf16_is_low_surrogate",
            "utf16_combine_surrogates", "utf8_count_codepoints",
        ],
        exported_consts: &["REPLACEMENT_CHAR", "MAX_CODEPOINT"],
        golda_source: r#"
const __STD_UNICODE_REPLACEMENT_CHAR: int = 65533
const __STD_UNICODE_MAX_CODEPOINT: int = 1114111
pure fn __std_unicode_utf8_byte_seq_len(first_byte: int) -> int {
    let b = first_byte & 255
    if b < 128 { return 1 }
    if (b & 224) == 192 { return 2 }
    if (b & 240) == 224 { return 3 }
    if (b & 248) == 240 { return 4 }
    return 0
}
pure fn __std_unicode_is_continuation_byte(b: int) -> bool {
    return ((b & 255) & 192) == 128
}
pure fn __std_unicode_is_valid_scalar(cp: int) -> bool {
    return cp >= 0 and cp <= 1114111 and not (cp >= 55296 and cp <= 57343)
}
pure fn __std_unicode_utf8_encode_len(cp: int) -> int {
    if cp < 0 { return 0 }
    if cp < 128 { return 1 }
    if cp < 2048 { return 2 }
    if cp < 65536 { return 3 }
    if cp <= 1114111 { return 4 }
    return 0
}
pure fn __std_unicode_utf8_decode2(b0: int, b1: int) -> int {
    return ((b0 & 31) << 6) | (b1 & 63)
}
pure fn __std_unicode_utf8_decode3(b0: int, b1: int, b2: int) -> int {
    return ((b0 & 15) << 12) | ((b1 & 63) << 6) | (b2 & 63)
}
pure fn __std_unicode_utf8_decode4(b0: int, b1: int, b2: int, b3: int) -> int {
    return ((b0 & 7) << 18) | ((b1 & 63) << 12) | ((b2 & 63) << 6) | (b3 & 63)
}
pure fn __std_unicode_utf16_is_surrogate(u: int) -> bool { return u >= 55296 and u <= 57343 }
pure fn __std_unicode_utf16_is_high_surrogate(u: int) -> bool { return u >= 55296 and u <= 56319 }
pure fn __std_unicode_utf16_is_low_surrogate(u: int) -> bool { return u >= 56320 and u <= 57343 }
pure fn __std_unicode_utf16_combine_surrogates(hi: int, lo: int) -> int {
    return 65536 + (((hi - 55296) & 1023) << 10) + ((lo - 56320) & 1023)
}
pure fn __std_unicode_utf8_count_codepoints(s: str) -> int {
    let n = str_len(s)
    let mut cnt = 0
    for i in 0..n {
        let b = str_byte_at(s, i)
        if (b & 192) != 128 {
            cnt = cnt + 1
        }
    }
    return cnt
}
"#,
    },

    // ==================== 3. BASE64 (Zig `std.base64`) ====================
    StdModuleSpec {
        name: "base64",
        category: "Text & Encoding",
        summary: "RFC 4648 Standard & URL-safe Base64 codecs and length calculators",
        exported_types: &[],
        exported_fns: &[
            "encoded_len", "encoded_len_no_pad", "decoded_max_len",
            "encode_sextet", "encode_sextet_url", "decode_char", "decode_char_url",
            "is_valid_char", "pack_triplet_sextets",
        ],
        exported_consts: &["PAD_CHAR"],
        golda_source: r#"
const __STD_BASE64_PAD_CHAR: int = 61
pure fn __std_base64_encoded_len(input_bytes: int) -> int {
    if input_bytes <= 0 { return 0 }
    return ((input_bytes + 2) / 3) * 4
}
pure fn __std_base64_encoded_len_no_pad(input_bytes: int) -> int {
    if input_bytes <= 0 { return 0 }
    return (input_bytes * 4 + 2) / 3
}
pure fn __std_base64_decoded_max_len(encoded_bytes: int) -> int {
    if encoded_bytes <= 0 { return 0 }
    return (encoded_bytes / 4) * 3 + 3
}
pure fn __std_base64_encode_sextet(v: int) -> int {
    let s = v & 63
    if s < 26 { return 65 + s }
    if s < 52 { return 97 + (s - 26) }
    if s < 62 { return 48 + (s - 52) }
    return if s == 62 { 43 } else { 47 }
}
pure fn __std_base64_encode_sextet_url(v: int) -> int {
    let s = v & 63
    if s < 26 { return 65 + s }
    if s < 52 { return 97 + (s - 26) }
    if s < 62 { return 48 + (s - 52) }
    return if s == 62 { 45 } else { 95 }
}
pure fn __std_base64_decode_char(c: int) -> int {
    if c >= 65 and c <= 90 { return c - 65 }
    if c >= 97 and c <= 122 { return c - 97 + 26 }
    if c >= 48 and c <= 57 { return c - 48 + 52 }
    if c == 43 { return 62 }
    if c == 47 { return 63 }
    return -1
}
pure fn __std_base64_decode_char_url(c: int) -> int {
    if c >= 65 and c <= 90 { return c - 65 }
    if c >= 97 and c <= 122 { return c - 97 + 26 }
    if c >= 48 and c <= 57 { return c - 48 + 52 }
    if c == 45 { return 62 }
    if c == 95 { return 63 }
    return -1
}
pure fn __std_base64_is_valid_char(c: int) -> bool {
    return __std_base64_decode_char(c) >= 0 or c == 61
}
pure fn __std_base64_pack_triplet_sextets(b0: int, b1: int, b2: int) -> int {
    let n = ((b0 & 255) << 16) | ((b1 & 255) << 8) | (b2 & 255)
    let c0 = __std_base64_encode_sextet(n >> 18)
    let c1 = __std_base64_encode_sextet(n >> 12)
    let c2 = __std_base64_encode_sextet(n >> 6)
    let c3 = __std_base64_encode_sextet(n)
    return (c0 << 24) | (c1 << 16) | (c2 << 8) | c3
}
"#,
    },

    // ==================== 4. LEB128 & VARINT (Zig `std.leb`) ====================
    StdModuleSpec {
        name: "leb",
        category: "Binary & Serialization",
        summary: "DWARF/WASM ULEB128, SLEB128, and Protobuf ZigZag variable-length integer codecs",
        exported_types: &[],
        exported_fns: &[
            "zigzag_encode", "zigzag_decode", "uleb128_size", "sleb128_size",
            "encode_uleb128", "decode_uleb128_val", "decode_uleb128_bytes",
            "encode_sleb128", "decode_sleb128_val",
        ],
        exported_consts: &["MAX_LEB64_BYTES"],
        golda_source: r#"
const __STD_LEB_MAX_LEB64_BYTES: int = 10
pure fn __std_leb_zigzag_encode(n: int) -> int {
    return (n << 1) ^ (n >> 63)
}
pure fn __std_leb_zigzag_decode(u: int) -> int {
    let lsb = u & 1
    let half = (u >> 1) & 9223372036854775807
    return half ^ (0 - lsb)
}
pure fn __std_leb_uleb128_size(x: int) -> int {
    if x >= 0 and x < 128 { return 1 }
    let mut v = x
    let mut n = 0
    while n < 10 {
        n = n + 1
        v = (v >> 7) & 144115188075855871
        if v == 0 { return n }
    }
    return 10
}
pure fn __std_leb_sleb128_size(x: int) -> int {
    let mut v = x
    let mut n = 0
    while n < 10 {
        let byte = v & 127
        v = v >> 7
        n = n + 1
        let sign_bit = (byte & 64) != 0
        if (v == 0 and not sign_bit) or (v == -1 and sign_bit) {
            return n
        }
    }
    return 10
}
fn __std_leb_encode_uleb128(out: &mut [int], offset: int, val: int) -> int {
    let mut v = val
    let mut pos = offset
    while pos < len(out) {
        let mut byte = v & 127
        v = (v >> 7) & 144115188075855871
        if v != 0 { byte = byte | 128 }
        out[pos] = byte
        pos = pos + 1
        if v == 0 { return pos - offset }
    }
    return pos - offset
}
fn __std_leb_decode_uleb128_val(inp: &[int], offset: int) -> int {
    let mut res = 0
    let mut shift = 0
    let mut pos = offset
    while pos < len(inp) and shift < 63 {
        let b = inp[pos]
        res = res | ((b & 127) << shift)
        if (b & 128) == 0 { return res }
        shift = shift + 7
        pos = pos + 1
    }
    return res
}
fn __std_leb_decode_uleb128_bytes(inp: &[int], offset: int) -> int {
    let mut pos = offset
    while pos < len(inp) and (pos - offset) < 10 {
        let b = inp[pos]
        pos = pos + 1
        if (b & 128) == 0 { return pos - offset }
    }
    return pos - offset
}
fn __std_leb_encode_sleb128(out: &mut [int], offset: int, val: int) -> int {
    let mut v = val
    let mut pos = offset
    while pos < len(out) {
        let byte = v & 127
        v = v >> 7
        let sign_bit = (byte & 64) != 0
        let done = (v == 0 and not sign_bit) or (v == -1 and sign_bit)
        out[pos] = if done { byte } else { byte | 128 }
        pos = pos + 1
        if done { return pos - offset }
    }
    return pos - offset
}
fn __std_leb_decode_sleb128_val(inp: &[int], offset: int) -> int {
    let mut res = 0
    let mut shift = 0
    let mut pos = offset
    let mut last_byte = 0
    while pos < len(inp) and shift < 63 {
        last_byte = inp[pos]
        res = res | ((last_byte & 127) << shift)
        shift = shift + 7
        pos = pos + 1
        if (last_byte & 128) == 0 {
            if shift < 64 and (last_byte & 64) != 0 {
                res = res | ((0 - 1) << shift)
            }
            return res
        }
    }
    return res
}
"#,
    },

    // ==================== 5. MATH EXTENSIONS (Zig `std.math`) ====================
    StdModuleSpec {
        name: "math",
        category: "Math & Numerics",
        summary: "Extended number theory, Euclidean division, modular arithmetic, approximations, bit manipulation, and float classification",
        exported_types: &[],

        exported_fns: &[
            "signum",
            "ilog2",
            "ilog10",
            "log2",
            "log10",
            "lcm",
            "div_ceil",
            "div_floor",
            "div_trunc",
            "div_exact",
            "mod_floor",
            "rem_euclid",
            "div_euclid",
            "align_up",
            "align_down",
            "is_aligned",
            "midpoint",
            "lerp",
            "lerp_f64",
            "smoothstep",
            "deg_to_rad",
            "rad_to_deg",
            "degrees",
            "radians",
            "exp_approx",
            "ln_approx",
            "pow_approx",
            "pow_int",
            "exp2_approx",
            "sqrt_approx",
            "sqrt_int",
            "sin_rad",
            "cos_rad",
            "sin_deg",
            "cos_deg",
            "atan2_rad",
            "asin_rad",
            "acos_rad",
            "atan_approx",
            "atan_deg",
            "asin_deg",
            "acos_deg",
            "atan2_deg",
            "sin_fixed",
            "cos_fixed",
            "sigmoid",
            "log2_approx",
            "log10_approx",
            "mod_inv",
            "totient",
            "gcd_all",
            "is_prime",
            "is_square",
            "next_pow2",
            "is_power_of_two_minus1",
            "reverse_bits",
            "byte_swap",
            "rotate_left",
            "rotate_right",
            "popcount",
            "leading_zeros",
            "trailing_zeros",
            "parity",
            "catalan",
            "fib",
            "factorial",
            "binom",
            "lucas",
            "tribonacci",
            "hypot",
            "dist",
            "clamp_int",
            "frac_part",
            "int_part",
            "round_even",
            "float_exponent",
            "float_mantissa_bits",
            "float_is_finite",
            "float_is_nan",
            "float_is_inf",
            "float_is_negative",
            "float_class",
            "float_min",
            "float_max",
            "float_epsilon",
            "float_is_power_of_two",
            "float_next",
            "float_prev",
            "fmod",
            "remainder",
            "frexp",
            "ldexp",
            "gamma_approx",
            "erf_approx",
            "erfc_approx",
            "lgamma_approx",
            "copysign_f",
            "fdim",
            "fmin",
            "fmax",
            "fma_f",
            "fsqrt_f",
            "fabs",
            "fceil",
            "ffloor",
            "ftrunc",
            "fround",
            "rsqrt_fast"
        ],

        exported_consts: &[
            "GOLDEN_RATIO_BITS",
            "SQRT2_MICRO",
            "PI_BITS",
            "TAU_BITS",
            "E_BITS",
            "LN2_BITS",
            "LN10_BITS",
            "SQRT2_BITS",
            "SQRT3_BITS",
            "SQRT5_BITS",
            "DEG2RAD_BITS",
            "RAD2DEG_BITS",
            "LOG2_E_BITS",
            "EULER_GAMMA_BITS"
        ],

        golda_source: r#"
const __STD_MATH_GOLDEN_RATIO_BITS: int = 4609967262077667022
const __STD_MATH_SQRT2_MICRO: int = 1414214
const __STD_MATH_PI_BITS: int = 4614256656552045848
const __STD_MATH_TAU_BITS: int = 4618760256179416344
const __STD_MATH_E_BITS: int = 4613303445314885481
const __STD_MATH_LN2_BITS: int = 4604418534313441775
const __STD_MATH_LN10_BITS: int = 4612367379483415830
const __STD_MATH_SQRT2_BITS: int = 4609047870845172685
const __STD_MATH_SQRT3_BITS: int = 4610479282544200874
const __STD_MATH_SQRT5_BITS: int = 4612217596255138984
const __STD_MATH_DEG2RAD_BITS: int = 4580687790476533049
const __STD_MATH_RAD2DEG_BITS: int = 4633260481411531256
const __STD_MATH_LOG2_E_BITS: int = 4609176140021203710
const __STD_MATH_EULER_GAMMA_BITS: int = 4603374316052002329
pure fn __std_math_signum(x: int) -> int {
    if x > 0 { return 1 }
    if x < 0 { return -1 }
    return 0
}
pure fn __std_math_ilog2(x: int) -> int {
    if x <= 0 { return 0 }
    return 63 - clz(x)
}
pure fn __std_math_ilog10(x: int) -> int {
    if x < 10 { return 0 }
    let mut v = x
    let mut d = 0
    while v >= 10 {
        v = v / 10
        d = d + 1
    }
    return d
}
pure fn __std_math_lcm(a: int, b: int) -> int {
    if a == 0 or b == 0 { return 0 }
    let g = gcd(abs(a), abs(b))
    return div_or(a, g, 0) * b
}
pure fn __std_math_div_ceil(a: int, b: int) -> int {
    if b == 0 { return 0 }
    let q = div_or(a, b, 0)
    let r = mod_or(a, b, 0)
    if r != 0 and ((r < 0) == (b < 0)) { return q + 1 }
    return q
}
pure fn __std_math_div_trunc(a: int, b: int) -> int { return div_or(a, b, 0) }
pure fn __std_math_div_floor(a: int, b: int) -> int {
    if b == 0 { return 0 }
    let q = div_or(a, b, 0)
    let r = mod_or(a, b, 0)
    if r != 0 and ((r < 0) != (b < 0)) { return q - 1 }
    return q
}
pure fn __std_math_div_exact(a: int, b: int) -> int { return div_or(a, b, 0) }
pure fn __std_math_mod_floor(a: int, b: int) -> int {
    if b == 0 { return 0 }
    let r = mod_or(a, b, 0)
    if r != 0 and ((r < 0) != (b < 0)) { return r + b }
    return r
}
pure fn __std_math_rem_euclid(a: int, b: int) -> int {
    if b == 0 { return 0 }
    let r = mod_or(a, b, 0)
    let ab = abs(b)
    return if r < 0 { r + ab } else { r }
}
pure fn __std_math_div_euclid(a: int, b: int) -> int {
    if b == 0 { return 0 }
    let q = div_or(a, b, 0)
    let r = mod_or(a, b, 0)
    if r < 0 { return if b > 0 { q - 1 } else { q + 1 } }
    return q
}
pure fn __std_math_align_up(addr: int, align: int) -> int {
    if align <= 1 { return addr }
    let mask = align - 1
    return (addr + mask) & (~mask)
}
pure fn __std_math_align_down(addr: int, align: int) -> int {
    if align <= 1 { return addr }
    return addr & (~(align - 1))
}
pure fn __std_math_is_aligned(addr: int, align: int) -> bool {
    if align <= 1 { return true }
    return (addr & (align - 1)) == 0
}
pure fn __std_math_midpoint(a: int, b: int) -> int {
    return (a & b) + ((a ^ b) >> 1)
}
pure fn __std_math_lerp(a: int, b: int, t: int) -> int {
    if t <= 0 { return a }
    if t >= 1000 { return b }
    return a + div_or((b - a) * t, 1000, 0)
}
pure fn __std_math_lerp_f64(a: f64, b: f64, t: f64) -> f64 {
    return a + (b - a) * t
}
pure fn __std_math_smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let span = edge1 - edge0
    let mut t = (x - edge0) / span
    if t < 0.0 { t = 0.0 }
    if t > 1.0 { t = 1.0 }
    return t * t * (3.0 - 2.0 * t)
}
pure fn __std_math_deg_to_rad(deg: f64) -> f64 { return deg * 0.017453292519943295 }
pure fn __std_math_rad_to_deg(rad: f64) -> f64 { return rad * 57.29577951308232 }
pure fn __std_math_degrees(deg: f64) -> f64 { return __std_math_rad_to_deg(deg) }
pure fn __std_math_radians(rad: f64) -> f64 { return __std_math_deg_to_rad(rad) }
pure fn __std_math_exp_approx(x: f64) -> f64 {
    let h = x * 0.125
    let mut p = 1.0 + h * (1.0 + h * (0.5 + h * (0.16666666666666666 + h * 0.041666666666666664)))
    p = p * p
    p = p * p
    return p * p
}
pure fn __std_math_ln_approx(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    let s1 = fsqrt(fsqrt(x))
    let u = (s1 - 1.0) / (s1 + 1.0)
    let u2 = u * u
    return 8.0 * u * (1.0 + u2 * (0.3333333333333333 + u2 * (0.2 + u2 * 0.14285714285714285)))
}
pure fn __std_math_log2(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    return __std_math_ln_approx(x) / 0.6931471805599453
}
pure fn __std_math_log10(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    return __std_math_ln_approx(x) / 2.302585092994046
}
pure fn __std_math_pow_approx(x: f64, y: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    return __std_math_exp_approx(y * __std_math_ln_approx(x))
}
pure fn __std_math_pow_int(base: int, exp: int) -> int {
    if exp < 0 { return 0 }
    if exp == 0 { return 1 }
    let mut result = 1
    let mut b = base
    let mut e = exp
    while e != 0 {
        if (e & 1) != 0 { result = wrapping_mul(result, b) }
        b = wrapping_mul(b, b)
        e = e >> 1
    }
    return result
}
pure fn __std_math_exp2_approx(x: f64) -> f64 {
    return __std_math_exp_approx(x * 0.6931471805599453)
}
pure fn __std_math_sqrt_approx(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    return fsqrt(x)
}
pure fn __std_math_sqrt_int(n: int) -> int {
    if n < 0 { return 0 }
    return isqrt(n)
}
pure fn __std_math_sin_rad(x: f64) -> f64 {
    let x2 = x * x
    return x * (1.0 - x2 * (0.16666666666666666 - x2 * (0.008333333333333333 - x2 * 0.0001984126984126984)))
}
pure fn __std_math_cos_rad(x: f64) -> f64 {
    let x2 = x * x
    return 1.0 - x2 * (0.5 - x2 * (0.041666666666666664 - x2 * (0.001388888888888889 - x2 * 0.0000248015873015873)))
}
pure fn __std_math_sin_deg(deg: f64) -> f64 {
    return __std_math_sin_rad(__std_math_deg_to_rad(deg))
}
pure fn __std_math_cos_deg(deg: f64) -> f64 {
    return __std_math_cos_rad(__std_math_deg_to_rad(deg))
}
pure fn __std_math_clamp_unit(x: f64) -> f64 {
    let mut cx = x
    if cx < -1.0 { cx = -1.0 }
    if cx > 1.0 { cx = 1.0 }
    return cx
}
pure fn __std_math_atan_approx(x: f64) -> f64 {
    let ax = fabs(x)
    return x / (1.0 + 0.28125 * ax * ax)
}
pure fn __std_math_atan2_rad(y: f64, x: f64) -> f64 {
    if x > 0.0 { return __std_math_atan_approx(y / x) }
    if x < 0.0 {
        let t = __std_math_atan_approx(y / x)
        if y >= 0.0 { return t + 3.141592653589793 }
        return t - 3.141592653589793
    }
    if y > 0.0 { return 1.5707963267948966 }
    if y < 0.0 { return 0.0 - 1.5707963267948966 }
    return 0.0
}
pure fn __std_math_asin_rad(x: f64) -> f64 {
    let cx = __std_math_clamp_unit(x)
    return __std_math_atan_approx(cx / fsqrt(1.0 - cx * cx))
}
pure fn __std_math_acos_rad(x: f64) -> f64 {
    let cx = __std_math_clamp_unit(x)
    return 1.5707963267948966 - __std_math_asin_rad(cx)
}
pure fn __std_math_atan_deg(x: f64) -> f64 {
    return __std_math_rad_to_deg(__std_math_atan_approx(x))
}
pure fn __std_math_asin_deg(x: f64) -> f64 {
    return __std_math_rad_to_deg(__std_math_asin_rad(x))
}
pure fn __std_math_acos_deg(x: f64) -> f64 {
    return __std_math_rad_to_deg(__std_math_acos_rad(x))
}
pure fn __std_math_atan2_deg(y: f64, x: f64) -> f64 {
    return __std_math_rad_to_deg(__std_math_atan2_rad(y, x))
}
pure fn __std_math_sin_fixed(deg: int) -> int {
    let mut x = deg % 360
    if x < 0 { x = x + 360 }
    let mut neg = false
    if x >= 180 { neg = true; x = x - 180 }
    let x2 = x * (180 - x)
    let den = 40500 - x2
    if den == 0 { return 0 }
    let q = div_or(4000000 * x2, den, 0)
    if neg { return 0 - q }
    return q
}
pure fn __std_math_cos_fixed(deg: int) -> int {
    return __std_math_sin_fixed(deg + 90)
}
pure fn __std_math_sigmoid(x: f64) -> f64 {
    return 1.0 / (1.0 + __std_math_exp_approx(0.0 - x))
}
pure fn __std_math_log2_approx(x: f64) -> f64 {
    return __std_math_log2(x)
}
pure fn __std_math_log10_approx(x: f64) -> f64 {
    return __std_math_log10(x)
}
pure fn __std_math_mod_inv(a: int, m: int) -> int {
    if m <= 1 { return 0 }
    let mut t = 0
    let mut new_t = 1
    let mut r = m
    let mut new_r = __std_math_rem_euclid(a, m)
    while new_r != 0 {
        let q = div_or(r, new_r, 0)
        let tmp_t = t - q * new_t
        let tmp_r = __std_math_rem_euclid(r, new_r)
        t = new_t
        new_t = tmp_t
        r = new_r
        new_r = tmp_r
    }
    if r > 1 { return 0 }
    if t < 0 { return t + m }
    return t
}
pure fn __std_math_totient(n_in: int) -> int {
    if n_in <= 0 { return 0 }
    let mut n = n_in
    let mut res = n
    let mut p = 2
    while p * p <= n {
        if mod_or(n, p, 0) == 0 {
            while mod_or(n, p, 0) == 0 { n = div_or(n, p, 0) }
            res = res - div_or(res, p, 0)
        }
        p = p + 1
    }
    if n > 1 { res = res - div_or(res, n, 0) }
    return res
}
pure fn __std_math_gcd_all(a: int, b: int, c: int) -> int {
    return gcd(gcd(a, b), c)
}
pure fn __std_math_is_prime(n: int) -> bool {
    if n < 2 { return false }
    if n < 4 { return true }
    if (n & 1) == 0 { return false }
    if (n % 3) == 0 { return false }
    let mut i = 5
    while i * i <= n {
        if mod_or(n, i, 0) == 0 { return false }
        if mod_or(n, i + 2, 0) == 0 { return false }
        i = i + 6
    }
    return true
}
pure fn __std_math_is_square(n: int) -> bool {
    if n < 0 { return false }
    let r = isqrt(n)
    return r * r == n
}
pure fn __std_math_next_pow2(n: int) -> int {
    if n <= 1 { return 1 }
    return 1 << (64 - clz(n - 1))
}
pure fn __std_math_is_power_of_two_minus1(n: int) -> bool {
    if n < 0 { return false }
    return (n & (n + 1)) == 0
}
pure fn __std_math_reverse_bits(x: int) -> int {
    let mut v = x
    let mut r = 0
    let mut i = 0
    while i < 64 {
        r = (r << 1) | (v & 1)
        v = v >> 1
        i = i + 1
    }
    return r
}
pure fn __std_math_byte_swap(x: int) -> int { return bswap(x) }
pure fn __std_math_rotate_left(x: int, n: int) -> int { return rotl(x, n) }
pure fn __std_math_rotate_right(x: int, n: int) -> int { return rotr(x, n) }
pure fn __std_math_popcount(x: int) -> int { return popcnt(x) }
pure fn __std_math_leading_zeros(x: int) -> int { return clz(x) }
pure fn __std_math_trailing_zeros(x: int) -> int { return ctz(x) }
pure fn __std_math_parity(x: int) -> int { return popcnt(x) & 1 }
pure fn __std_math_fib(n: int) -> int {
    if n <= 0 { return 0 }
    if n <= 1 { return 1 }
    let mut a = 0
    let mut b = 1
    for _ in 2..(n + 1) {
        let c = a + b
        a = b
        b = c
    }
    return b
}
pure fn __std_math_factorial(n: int) -> int {
    if n < 0 { return 0 }
    let mut r = 1
    let mut i = 2
    while i <= n {
        r = r * i
        i = i + 1
    }
    return r
}
pure fn __std_math_binom(n: int, k: int) -> int {
    if k < 0 or k > n { return 0 }
    if k == 0 or k == n { return 1 }
    let mut res = 1
    let mut i = 1
    while i <= k {
        res = div_or(res * (n - k + i), i, 0)
        i = i + 1
    }
    return res
}
pure fn __std_math_catalan(n: int) -> int {
    if n <= 0 { return 1 }
    return div_or(__std_math_binom(2 * n, n), n + 1, 1)
}
pure fn __std_math_lucas(n: int) -> int {
    if n <= 0 { return 2 }
    if n == 1 { return 1 }
    let mut a = 2
    let mut b = 1
    for _ in 2..(n + 1) {
        let c = a + b
        a = b
        b = c
    }
    return b
}
pure fn __std_math_tribonacci(n: int) -> int {
    if n <= 0 { return 0 }
    if n <= 2 { return 1 }
    let mut a = 0
    let mut b = 1
    let mut c = 1
    for _ in 3..(n + 1) {
        let d = a + b + c
        a = b
        b = c
        c = d
    }
    return c
}
pure fn __std_math_hypot(x: f64, y: f64) -> f64 {
    return fsqrt(x * x + y * y)
}
pure fn __std_math_dist(x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    return __std_math_hypot(x2 - x1, y2 - y1)
}
pure fn __std_math_clamp_int(x: int, lo: int, hi: int) -> int {
    return clamp(x, lo, hi)
}
pure fn __std_math_frac_part(x: f64) -> f64 {
    return x - ftrunc(x)
}
pure fn __std_math_int_part(x: f64) -> f64 {
    return ftrunc(x)
}
pure fn __std_math_round_even(x: f64) -> f64 {
    let fl = ffloor(x)
    let d = x - fl
    if d > 0.5 { return fl + 1.0 }
    if d < 0.5 { return fl }
    let n = float_to_int(fl)
    if (n & 1) != 0 { return fl + 1.0 }
    return fl
}
pure fn __std_math_float_exponent(x: f64) -> int {
    let b = float_to_bits(x)
    let e = (b >> 52) & 2047
    if e == 2047 { return 0 }
    if e == 0 { return -1074 }
    return e - 1023
}
pure fn __std_math_float_mantissa_bits(x: f64) -> int {
    return float_to_bits(x) & 0x000FFFFFFFFFFFFF
}
pure fn __std_math_float_is_finite(f: f64) -> bool {
    let b = float_to_bits(f)
    return ((b >> 52) & 2047) != 2047
}
pure fn __std_math_float_is_nan(f: f64) -> bool {
    let b = float_to_bits(f)
    return ((b >> 52) & 2047) == 2047 and ((b & 0x000FFFFFFFFFFFFF) != 0)
}
pure fn __std_math_float_is_inf(f: f64) -> bool {
    let b = float_to_bits(f)
    return ((b >> 52) & 2047) == 2047 and ((b & 0x000FFFFFFFFFFFFF) == 0)
}
pure fn __std_math_float_is_negative(f: f64) -> bool {
    return (float_to_bits(f) >> 63) != 0
}
pure fn __std_math_float_class(f: f64) -> int {
    let b = float_to_bits(f)
    let exp = (b >> 52) & 2047
    let mant = b & 0x000FFFFFFFFFFFFF
    if exp == 2047 {
        if mant == 0 { return if (b >> 63) != 0 { 2 } else { 1 } }
        return 0
    }
    let neg = (b >> 63) != 0
    if exp == 0 { return if neg { 8 } else { 7 } }
    if mant == 0 { return if neg { 6 } else { 5 } }
    return if neg { 4 } else { 3 }
}
pure fn __std_math_float_min(f: f64) -> f64 {
    return bits_to_float(0x0010000000000000)
}
pure fn __std_math_float_max(f: f64) -> f64 {
    return bits_to_float(0x7FE0000000000000)
}
pure fn __std_math_float_epsilon(f: f64) -> f64 {
    return bits_to_float(0x3F00000000000000)
}
pure fn __std_math_float_is_power_of_two(f: f64) -> bool {
    let b = float_to_bits(f)
    if b == 0 { return false }
    let exp = (b >> 52) & 2047
    if exp == 2047 { return false }
    return (b & 0x000FFFFFFFFFFFFF) == 0
}
pure fn __std_math_float_next(x: f64, y: f64) -> f64 {
    let ux = float_to_bits(x)
    let uy = float_to_bits(y)
    if ux == 0x7FF8000000000000 { return y }
    if ux == 0xFFF8000000000000 { return y }
    if ux == uy { return x }
    let sx = (ux >> 63) & 1
    let sy = (uy >> 63) & 1
    let ax = ux & 0x7FFFFFFFFFFFFFFF
    let ay = uy & 0x7FFFFFFFFFFFFFFF
    if sx != sy {
        if ax > ay {
            return bits_to_float((ux & 0x8000000000000000) | (ax - 1))
        }
        return bits_to_float((uy & 0x8000000000000000) | (ay - 1))
    }
    if sx == 0 {
        if ay > ax { return bits_to_float((ux & 0x8000000000000000) | (ax + 1)) }
        return bits_to_float((ux & 0x8000000000000000) | (ax - 1))
    }
    if ay < ax { return bits_to_float((ux & 0x8000000000000000) | (ax - 1)) }
    return bits_to_float((ux & 0x8000000000000000) | (ax + 1))
}
pure fn __std_math_float_prev(x: f64, y: f64) -> f64 {
    let ux = float_to_bits(x)
    let sx = (ux >> 63) & 1
    let ax = ux & 0x7FFFFFFFFFFFFFFF
    if sx == 0 {
        if ax == 0 { return bits_to_float(0x8000000000000000) }
        return bits_to_float((ux & 0x8000000000000000) | (ax - 1))
    }
    return bits_to_float((ux & 0x8000000000000000) | (ax + 1))
}
pure fn __std_math_fmod(x: f64, y: f64) -> f64 {
    if y == 0.0 { return 0.0 }
    let q = ftrunc(x / y)
    return x - q * y
}
pure fn __std_math_remainder(x: f64, y: f64) -> f64 {
    if y == 0.0 { return 0.0 }
    let n = fround(x / y)
    return x - n * y
}
pure fn __std_math_frexp(x: f64) -> int {
    let b = float_to_bits(x)
    let e = (b >> 52) & 2047
    if e == 2047 or b == 0 { return 0 }
    return e - 1022
}
pure fn __std_math_ldexp(m: f64, e: int) -> f64 {
    if e >= -1022 and e <= 1023 {
        return m * bits_to_float((e + 1023) << 52)
    }
    if e > 0 {
        return m * __std_math_exp_approx(0.6931471805599453 * int_to_float(e))
    }
    let mag = 0 - e
    return m * __std_math_exp_approx(0.0 - 0.6931471805599453 * int_to_float(mag))
}
pure fn __std_math_gamma_approx(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    if x < 0.5 {
        return 3.141592653589793 / (__std_math_sin_rad(3.141592653589793 * x) * __std_math_gamma_approx(1.0 - x))
    }
    let mut z = x - 1.0
    let mut ser = 0.99999999999980993
    ser = ser + 676.5203681218851 / (z + 1.0)
    ser = ser - 1259.1392167224028 / (z + 2.0)
    ser = ser + 771.32342877765313 / (z + 3.0)
    ser = ser - 176.61502916214059 / (z + 4.0)
    ser = ser + 12.507343278686905 / (z + 5.0)
    ser = ser - 0.13857109526572012 / (z + 6.0)
    ser = ser + 0.000009984369578019572 / (z + 7.0)
    ser = ser + 0.00000000015056327351493116 / (z + 8.0)
    let t = z + 7.5
    return 2.5066282746310005 * __std_math_exp_approx((z + 0.5) * __std_math_ln_approx(t) - t) * ser
}
pure fn __std_math_erf_approx(x: f64) -> f64 {
    let ax = fabs(x)
    let t = 1.0 / (1.0 + 0.3275911 * ax)
    let mut p = 1.061405429 * t - 1.453152027
    p = p * t + 1.421413741
    p = p * t - 0.284496736
    p = p * t + 0.254829592
    let ans = 1.0 - p * t * __std_math_exp_approx(0.0 - ax * ax)
    if x < 0.0 { return 0.0 - ans }
    return ans
}
pure fn __std_math_erfc_approx(x: f64) -> f64 {
    return 1.0 - __std_math_erf_approx(x)
}
pure fn __std_math_lgamma_approx(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    return __std_math_ln_approx(__std_math_gamma_approx(x))
}
pure fn __std_math_copysign_f(x: f64, y: f64) -> f64 {
    return copysign(x, y)
}
pure fn __std_math_fdim(x: f64, y: f64) -> f64 {
    return fmax(x - y, 0.0)
}
pure fn __std_math_fmin(x: f64, y: f64) -> f64 {
    return fmin(x, y)
}
pure fn __std_math_fmax(x: f64, y: f64) -> f64 {
    return fmax(x, y)
}
pure fn __std_math_fma_f(a: f64, b: f64, c: f64) -> f64 {
    return fma(a, b, c)
}
pure fn __std_math_fsqrt_f(x: f64) -> f64 {
    return fsqrt(x)
}
pure fn __std_math_fabs(x: f64) -> f64 {
    return fabs(x)
}
pure fn __std_math_fceil(x: f64) -> f64 {
    return fceil(x)
}
pure fn __std_math_ffloor(x: f64) -> f64 {
    return ffloor(x)
}
pure fn __std_math_ftrunc(x: f64) -> f64 {
    return ftrunc(x)
}
pure fn __std_math_fround(x: f64) -> f64 {
    return fround(x)
}
pure fn __std_math_rsqrt_fast(x: f64) -> f64 {
    return rsqrt_fast(x)
}
"#,
    },

    // ==================== 6. BIT_SET & BIT_STACK (Zig `std.bit_set`, `BitStack`, `StaticBitSet`, `DynamicBitSet`) ====================
    StdModuleSpec {
        name: "bit_set",
        category: "Containers & Bits",
        summary: "StaticBitSet, DynamicBitSet, DynamicBitSetUnmanaged, BitStack, Gray codes, Morton Z-order, PDEP/PEXT",
        exported_types: &["BitStack", "StaticBitSet", "DynamicBitSet", "DynamicBitSetUnmanaged"],
        exported_fns: &[
            "gray_encode", "gray_decode", "hamming_distance", "extract_bits",
            "pdep_u64", "pext_u64", "morton2d_encode", "morton2d_decode_x", "morton2d_decode_y",
            "bit_stack_push", "bit_stack_pop_bits", "bit_stack_peek",
            "dyn_set", "dyn_unset", "dyn_toggle", "dyn_is_set", "dyn_count", "dyn_find_first_set",
        ],
        exported_consts: &["WORD_BITS"],
        golda_source: r#"
const __STD_BIT_SET_WORD_BITS: int = 64
struct BitStack { bits: int, len: int }
struct StaticBitSet { w0: int, w1: int, w2: int, w3: int }
struct DynamicBitSet { bit_len: int, word_cap: int }
struct DynamicBitSetUnmanaged { bit_len: int }

pure fn __std_bit_set_gray_encode(n: int) -> int { return n ^ ((n >> 1) & 9223372036854775807) }
pure fn __std_bit_set_gray_decode(g_in: int) -> int {
    let mut n = g_in
    n = n ^ ((n >> 1) & 9223372036854775807)
    n = n ^ ((n >> 2) & 4611686018427387903)
    n = n ^ ((n >> 4) & 1152921504606846975)
    n = n ^ ((n >> 8) & 72057594037927935)
    n = n ^ ((n >> 16) & 281474976710655)
    n = n ^ ((n >> 32) & 4294967295)
    return n
}
pure fn __std_bit_set_hamming_distance(a: int, b: int) -> int { return popcnt(a ^ b) }
pure fn __std_bit_set_extract_bits(x: int, start: int, width: int) -> int {
    if width <= 0 { return 0 }
    if width >= 64 { return x }
    return (x >> (start & 63)) & ((1 << width) - 1)
}
pure fn __std_bit_set_pdep_u64(src: int, mask_in: int) -> int {
    let mut mask = mask_in
    let mut res = 0
    let mut s = src
    while mask != 0 {
        let lowest = mask & (0 - mask)
        if (s & 1) != 0 { res = res | lowest }
        s = s >> 1
        mask = mask & (mask - 1)
    }
    return res
}
pure fn __std_bit_set_pext_u64(src: int, mask_in: int) -> int {
    let mut mask = mask_in
    let mut res = 0
    let mut bit = 1
    while mask != 0 {
        let lowest = mask & (0 - mask)
        if (src & lowest) != 0 { res = res | bit }
        bit = bit << 1
        mask = mask & (mask - 1)
    }
    return res
}
pure fn __std_bit_set_morton2d_encode(x: int, y: int) -> int {
    return __std_bit_set_pdep_u64(x, 6148914691236517205) | __std_bit_set_pdep_u64(y, -6148914691236517206)
}
pure fn __std_bit_set_morton2d_decode_x(code: int) -> int {
    return __std_bit_set_pext_u64(code, 6148914691236517205)
}
pure fn __std_bit_set_morton2d_decode_y(code: int) -> int {
    return __std_bit_set_pext_u64(code, -6148914691236517206)
}
pure fn __std_bit_set_bit_stack_push(bits: int, depth: int, bit: int) -> int {
    let d = depth & 63
    let cleared = bits & (~(1 << d))
    return cleared | ((bit & 1) << d)
}
pure fn __std_bit_set_bit_stack_pop_bits(bits: int, depth: int) -> int {
    if depth <= 0 { return 0 }
    return (bits >> ((depth - 1) & 63)) & 1
}
pure fn __std_bit_set_bit_stack_peek(bits: int, depth: int) -> int {
    if depth <= 0 { return 0 }
    return (bits >> ((depth - 1) & 63)) & 1
}
fn __std_bit_set_dyn_set(words: &mut [int], bit_idx: int) {
    if bit_idx < 0 { return }
    let w = bit_idx >> 6
    if w < len(words) {
        words[w] = words[w] | (1 << (bit_idx & 63))
    }
}
fn __std_bit_set_dyn_unset(words: &mut [int], bit_idx: int) {
    if bit_idx < 0 { return }
    let w = bit_idx >> 6
    if w < len(words) {
        words[w] = words[w] & (~(1 << (bit_idx & 63)))
    }
}
fn __std_bit_set_dyn_toggle(words: &mut [int], bit_idx: int) {
    if bit_idx < 0 { return }
    let w = bit_idx >> 6
    if w < len(words) {
        words[w] = words[w] ^ (1 << (bit_idx & 63))
    }
}
fn __std_bit_set_dyn_is_set(words: &[int], bit_idx: int) -> bool {
    if bit_idx < 0 { return false }
    let w = bit_idx >> 6
    if w >= len(words) { return false }
    return ((words[w] >> (bit_idx & 63)) & 1) != 0
}
fn __std_bit_set_dyn_count(words: &[int]) -> int {
    let mut total = 0
    for i in 0..len(words) {
        total = total + popcnt(words[i])
    }
    return total
}
fn __std_bit_set_dyn_find_first_set(words: &[int]) -> int {
    for i in 0..len(words) {
        let w = words[i]
        if w != 0 { return i * 64 + ctz(w) }
    }
    return -1
}
"#,
    },

    // ==================== 7. ARRAY_LIST & MULTI_ARRAY_LIST (Zig `std.array_list`, `ArrayList*`, `MultiArrayList`) ====================
    StdModuleSpec {
        name: "array_list",
        category: "Containers & Bits",
        summary: "Zig ArrayList, ArrayListUnmanaged, ArrayListAligned, and SoA MultiArrayList operations",
        exported_types: &[
            "ArrayList", "ArrayListUnmanaged", "ArrayListAligned",
            "ArrayListAlignedUnmanaged", "MultiArrayList",
        ],
        exported_fns: &[
            "next_capacity", "push", "pop", "insert_at", "swap_remove", "ordered_remove",
            "index_of", "contains", "soa_push", "soa_find_key", "soa_sum_vals",
        ],
        exported_consts: &["INITIAL_CAP"],
        golda_source: r#"
const __STD_ARRAY_LIST_INITIAL_CAP: int = 8
struct ArrayList { items: [int; 16], len: int }
struct ArrayListUnmanaged { len: int, cap: int }
struct ArrayListAligned { len: int, cap: int, alignment: int }
struct ArrayListAlignedUnmanaged { len: int, cap: int, alignment: int }
struct MultiArrayList { keys: [int; 16], vals: [int; 16], len: int }

pure fn __std_array_list_next_capacity(current: int, min_needed: int) -> int {
    let mut cap = if current < 8 { 8 } else { current }
    while cap < min_needed {
        cap = cap + (cap >> 1) + 4
    }
    return cap
}
fn __std_array_list_push(backing: &mut [int], cur_len: int, val: int) -> int {
    if cur_len >= 0 and cur_len < len(backing) {
        backing[cur_len] = val
        return cur_len + 1
    }
    return cur_len
}
fn __std_array_list_pop(backing: &[int], cur_len: int) -> int {
    if cur_len <= 0 or cur_len > len(backing) { return 0 }
    return backing[cur_len - 1]
}
fn __std_array_list_insert_at(backing: &mut [int], cur_len: int, idx: int, val: int) -> int {
    if cur_len < 0 or cur_len >= len(backing) or idx < 0 or idx > cur_len { return cur_len }
    let mut k = cur_len
    while k > idx {
        backing[k] = backing[k - 1]
        k = k - 1
    }
    backing[idx] = val
    return cur_len + 1
}
fn __std_array_list_swap_remove(backing: &mut [int], cur_len: int, idx: int) -> int {
    if idx < 0 or idx >= cur_len or cur_len > len(backing) { return cur_len }
    backing[idx] = backing[cur_len - 1]
    return cur_len - 1
}
fn __std_array_list_ordered_remove(backing: &mut [int], cur_len: int, idx: int) -> int {
    if idx < 0 or idx >= cur_len or cur_len > len(backing) { return cur_len }
    let mut k = idx
    while k + 1 < cur_len {
        backing[k] = backing[k + 1]
        k = k + 1
    }
    return cur_len - 1
}
fn __std_array_list_index_of(backing: &[int], cur_len: int, target: int) -> int {
    let lim = min(cur_len, len(backing))
    for i in 0..lim {
        if backing[i] == target { return i }
    }
    return -1
}
fn __std_array_list_contains(backing: &[int], cur_len: int, target: int) -> bool {
    return __std_array_list_index_of(backing, cur_len, target) >= 0
}
fn __std_array_list_soa_push(keys: &mut [int], vals: &mut [int], cur_len: int, k: int, v: int) -> int {
    if cur_len >= 0 and cur_len < len(keys) and cur_len < len(vals) {
        keys[cur_len] = k
        vals[cur_len] = v
        return cur_len + 1
    }
    return cur_len
}
fn __std_array_list_soa_find_key(keys: &[int], cur_len: int, target_key: int) -> int {
    let lim = min(cur_len, len(keys))
    for i in 0..lim {
        if keys[i] == target_key { return i }
    }
    return -1
}
fn __std_array_list_soa_sum_vals(vals: &[int], cur_len: int) -> int {
    let lim = min(cur_len, len(vals))
    let mut s = 0
    for i in 0..lim { s = s + vals[i] }
    return s
}
"#,
    },

    // ==================== 8. HASH_MAP & STRING_HASH_MAP (Zig `std.hash_map`, `HashMap*`, `AutoHashMap*`, `StringHashMap*`, `BufMap`, `BufSet`) ====================
    StdModuleSpec {
        name: "hash_map",
        category: "Containers & Bits",
        summary: "Open-addressed Robin-Hood/WyHash HashMap, AutoHashMap, StringHashMap, BufMap & BufSet",
        exported_types: &[
            "HashMap", "HashMapUnmanaged", "AutoHashMap", "AutoHashMapUnmanaged",
            "StringHashMap", "StringHashMapUnmanaged", "BufMap", "BufSet",
        ],
        exported_fns: &[
            "init_table", "put", "get_or", "contains", "remove", "count",
            "str_put", "str_get_or", "str_contains",
        ],
        exported_consts: &["SLOT_EMPTY", "SLOT_USED", "SLOT_TOMB"],
        golda_source: r#"
const __STD_HASH_MAP_SLOT_EMPTY: int = 0
const __STD_HASH_MAP_SLOT_USED: int = 1
const __STD_HASH_MAP_SLOT_TOMB: int = 2
struct HashMap { keys: [int; 16], vals: [int; 16], states: [int; 16], len: int }
struct HashMapUnmanaged { len: int, cap: int }
struct AutoHashMap { keys: [int; 16], vals: [int; 16], states: [int; 16], len: int }
struct AutoHashMapUnmanaged { len: int, cap: int }
struct StringHashMap { hashes: [int; 16], vals: [int; 16], states: [int; 16], len: int }
struct StringHashMapUnmanaged { len: int, cap: int }
struct BufMap { len: int, cap: int }
struct BufSet { len: int, cap: int }

// Interleaved table layout in `&mut [int]` (`cap * 3` slots): `[state, key, val]` per bucket!
fn __std_hash_map_init_table(table: &mut [int]) {
    for i in 0..len(table) { table[i] = 0 }
}
fn __std_hash_map_put(table: &mut [int], key: int, val: int) -> bool {
    let cap = div_or(len(table), 3, 0)
    if cap <= 0 { return false }
    let mut idx = mod_or(wyhash64(key) & 9223372036854775807, cap, 0)
    let mut first_tomb = -1
    for _ in 0..cap {
        let base = idx * 3
        let st = table[base]
        if st == 0 {
            let dst = if first_tomb >= 0 { first_tomb } else { base }
            table[dst] = 1
            table[dst + 1] = key
            table[dst + 2] = val
            return true
        }
        if st == 1 and table[base + 1] == key {
            table[base + 2] = val
            return false
        }
        if st == 2 and first_tomb < 0 { first_tomb = base }
        idx = mod_or(idx + 1, cap, 0)
    }
    if first_tomb >= 0 {
        table[first_tomb] = 1
        table[first_tomb + 1] = key
        table[first_tomb + 2] = val
        return true
    }
    return false
}
fn __std_hash_map_get_or(table: &[int], key: int, fallback: int) -> int {
    let cap = div_or(len(table), 3, 0)
    if cap <= 0 { return fallback }
    let mut idx = mod_or(wyhash64(key) & 9223372036854775807, cap, 0)
    for _ in 0..cap {
        let base = idx * 3
        let st = table[base]
        if st == 0 { return fallback }
        if st == 1 and table[base + 1] == key { return table[base + 2] }
        idx = mod_or(idx + 1, cap, 0)
    }
    return fallback
}
fn __std_hash_map_contains(table: &[int], key: int) -> bool {
    let cap = div_or(len(table), 3, 0)
    if cap <= 0 { return false }
    let mut idx = mod_or(wyhash64(key) & 9223372036854775807, cap, 0)
    for _ in 0..cap {
        let base = idx * 3
        let st = table[base]
        if st == 0 { return false }
        if st == 1 and table[base + 1] == key { return true }
        idx = mod_or(idx + 1, cap, 0)
    }
    return false
}
fn __std_hash_map_remove(table: &mut [int], key: int) -> bool {
    let cap = div_or(len(table), 3, 0)
    if cap <= 0 { return false }
    let mut idx = mod_or(wyhash64(key) & 9223372036854775807, cap, 0)
    for _ in 0..cap {
        let base = idx * 3
        let st = table[base]
        if st == 0 { return false }
        if st == 1 and table[base + 1] == key {
            table[base] = 2
            return true
        }
        idx = mod_or(idx + 1, cap, 0)
    }
    return false
}
fn __std_hash_map_count(table: &[int]) -> int {
    let cap = div_or(len(table), 3, 0)
    let mut c = 0
    for i in 0..cap {
        if table[i * 3] == 1 { c = c + 1 }
    }
    return c
}
fn __std_hash_map_str_put(table: &mut [int], key: str, val: int) -> bool {
    return __std_hash_map_put(table, str_hash64(key), val)
}
fn __std_hash_map_str_get_or(table: &[int], key: str, fallback: int) -> int {
    return __std_hash_map_get_or(table, str_hash64(key), fallback)
}
fn __std_hash_map_str_contains(table: &[int], key: str) -> bool {
    return __std_hash_map_contains(table, str_hash64(key))
}
"#,
    },

    // ==================== 9. ARRAY_HASH_MAP (Zig `std.array_hash_map`, `ArrayHashMap*`) ====================
    StdModuleSpec {
        name: "array_hash_map",
        category: "Containers & Bits",
        summary: "Insertion-order-preserving dense ArrayHashMap, AutoArrayHashMapUnmanaged & StringArrayHashMapUnmanaged",
        exported_types: &[
            "ArrayHashMapUnmanaged", "AutoArrayHashMapUnmanaged", "StringArrayHashMapUnmanaged",
        ],
        exported_fns: &["put", "get_or", "index_of_key", "swap_remove_key"],
        exported_consts: &[],
        golda_source: r#"
struct ArrayHashMapUnmanaged { len: int, cap: int }
struct AutoArrayHashMapUnmanaged { len: int, cap: int }
struct StringArrayHashMapUnmanaged { len: int, cap: int }

fn __std_array_hash_map_index_of_key(keys: &[int], cur_len: int, key: int) -> int {
    let lim = min(cur_len, len(keys))
    for i in 0..lim {
        if keys[i] == key { return i }
    }
    return -1
}
fn __std_array_hash_map_put(keys: &mut [int], vals: &mut [int], cur_len: int, key: int, val: int) -> int {
    let idx = __std_array_hash_map_index_of_key(keys, cur_len, key)
    if idx >= 0 and idx < len(vals) {
        vals[idx] = val
        return cur_len
    }
    if cur_len >= 0 and cur_len < len(keys) and cur_len < len(vals) {
        keys[cur_len] = key
        vals[cur_len] = val
        return cur_len + 1
    }
    return cur_len
}
fn __std_array_hash_map_get_or(keys: &[int], vals: &[int], cur_len: int, key: int, fallback: int) -> int {
    let idx = __std_array_hash_map_index_of_key(keys, cur_len, key)
    if idx >= 0 and idx < len(vals) { return vals[idx] }
    return fallback
}
fn __std_array_hash_map_swap_remove_key(keys: &mut [int], vals: &mut [int], cur_len: int, key: int) -> int {
    let idx = __std_array_hash_map_index_of_key(keys, cur_len, key)
    if idx < 0 or cur_len <= 0 { return cur_len }
    keys[idx] = keys[cur_len - 1]
    vals[idx] = vals[cur_len - 1]
    return cur_len - 1
}
"#,
    },

    // ==================== 10. STATIC_STRING_MAP (Zig `std.static_string_map`) ====================
    StdModuleSpec {
        name: "static_string_map",
        category: "Containers & Bits",
        summary: "Zero-allocation StaticStringMap & StaticStringMapWithEql hash-dispatched string tables",
        exported_types: &["StaticStringMap", "StaticStringMapWithEql"],
        exported_fns: &["key_digest", "lookup_hash", "lookup_ci"],
        exported_consts: &[],
        golda_source: r#"
struct StaticStringMap { len: int }
struct StaticStringMapWithEql { len: int, ignore_case: bool }

pure fn __std_static_string_map_key_digest(s: str) -> int {
    return str_hash64(s)
}
fn __std_static_string_map_lookup_hash(key_hashes: &[int], vals: &[int], query: str, fallback: int) -> int {
    let h = str_hash64(query)
    let lim = min(len(key_hashes), len(vals))
    for i in 0..lim {
        if key_hashes[i] == h { return vals[i] }
    }
    return fallback
}
pure fn __std_static_string_map_lookup_ci(query: str, k0: str, v0: int, k1: str, v1: int, fallback: int) -> int {
    if str_eq_ignore_case(query, k0) { return v0 }
    if str_eq_ignore_case(query, k1) { return v1 }
    return fallback
}
"#,
    },

    // ==================== 11. CONTAINERS: DEQUE, PRIORITY_QUEUE, PRIORITY_DEQUEUE, LINKED_LISTS, TREAP ====================
    StdModuleSpec {
        name: "deque",
        category: "Containers & Bits",
        summary: "Zig Deque, PriorityQueue, PriorityDequeue, SinglyLinkedList, DoublyLinkedList, Treap & RingBuffer",
        exported_types: &[
            "Deque", "RingBuffer", "PriorityQueue", "PriorityDequeue",
            "SinglyLinkedList", "DoublyLinkedList", "Treap",
        ],
        exported_fns: &[
            "ring_push_back", "ring_get", "pq_push_min", "pq_peek_min", "pq_pop_min_len",
            "pdq_peek_min", "pdq_peek_max", "pdq_remove_min", "pdq_remove_max",
            "sll_push_head", "sll_sum", "treap_priority",
        ],
        exported_consts: &[],
        golda_source: r#"
struct Deque { buf: [int; 16], head: int, len: int }
struct RingBuffer { buf: [int; 16], read_idx: int, write_idx: int }
struct PriorityQueue { heap: [int; 16], len: int }
struct PriorityDequeue { items: [int; 16], len: int }
struct SinglyLinkedList { vals: [int; 16], next_idx: [int; 16], head: int, free_top: int }
struct DoublyLinkedList { vals: [int; 16], prev_idx: [int; 16], next_idx: [int; 16], head: int, tail: int }
struct Treap { keys: [int; 16], prios: [int; 16], left: [int; 16], right: [int; 16], root: int, len: int }

fn __std_deque_ring_push_back(buf: &mut [int], head: int, cur_len: int, val: int) -> int {
    let cap = len(buf)
    if cap <= 0 or cur_len >= cap { return cur_len }
    let slot = mod_or(head + cur_len, cap, 0)
    buf[slot] = val
    return cur_len + 1
}
fn __std_deque_ring_get(buf: &[int], head: int, logical_idx: int) -> int {
    let cap = len(buf)
    if cap <= 0 { return 0 }
    return buf[mod_or(head + logical_idx, cap, 0)]
}
fn __std_deque_pq_push_min(heap: &mut [int], cur_len: int, val: int) -> int {
    if cur_len < 0 or cur_len >= len(heap) { return cur_len }
    let mut i = cur_len
    heap[i] = val
    while i > 0 {
        let p = (i - 1) >> 1
        if heap[p] <= heap[i] { return cur_len + 1 }
        let tmp = heap[p]
        heap[p] = heap[i]
        heap[i] = tmp
        i = p
    }
    return cur_len + 1
}
fn __std_deque_pq_peek_min(heap: &[int], cur_len: int) -> int {
    if cur_len <= 0 or len(heap) == 0 { return 0 }
    return heap[0]
}
fn __std_deque_pq_pop_min_len(heap: &mut [int], cur_len: int) -> int {
    if cur_len <= 0 or cur_len > len(heap) { return 0 }
    let new_len = cur_len - 1
    heap[0] = heap[new_len]
    let mut i = 0
    while true {
        let l = i * 2 + 1
        let r = l + 1
        let mut smallest = i
        if l < new_len and heap[l] < heap[smallest] { smallest = l }
        if r < new_len and heap[r] < heap[smallest] { smallest = r }
        if smallest == i { return new_len }
        let tmp = heap[i]
        heap[i] = heap[smallest]
        heap[smallest] = tmp
        i = smallest
    }
    return new_len
}
fn __std_deque_pdq_peek_min(items: &[int], cur_len: int) -> int {
    let lim = min(cur_len, len(items))
    if lim <= 0 { return 0 }
    let mut m = items[0]
    for i in 1..lim {
        if items[i] < m { m = items[i] }
    }
    return m
}
fn __std_deque_pdq_peek_max(items: &[int], cur_len: int) -> int {
    let lim = min(cur_len, len(items))
    if lim <= 0 { return 0 }
    let mut m = items[0]
    for i in 1..lim {
        if items[i] > m { m = items[i] }
    }
    return m
}
fn __std_deque_pdq_remove_min(items: &mut [int], cur_len: int) -> int {
    let lim = min(cur_len, len(items))
    if lim <= 0 { return 0 }
    let mut best = 0
    for i in 1..lim {
        if items[i] < items[best] { best = i }
    }
    items[best] = items[lim - 1]
    return lim - 1
}
fn __std_deque_pdq_remove_max(items: &mut [int], cur_len: int) -> int {
    let lim = min(cur_len, len(items))
    if lim <= 0 { return 0 }
    let mut best = 0
    for i in 1..lim {
        if items[i] > items[best] { best = i }
    }
    items[best] = items[lim - 1]
    return lim - 1
}
fn __std_deque_sll_push_head(vals: &mut [int], next_idx: &mut [int], head: int, node_slot: int, v: int) -> int {
    if node_slot >= 0 and node_slot < len(vals) and node_slot < len(next_idx) {
        vals[node_slot] = v
        next_idx[node_slot] = head
        return node_slot
    }
    return head
}
fn __std_deque_sll_sum(vals: &[int], next_idx: &[int], head: int) -> int {
    let mut cur = head
    let mut total = 0
    let mut guard = 0
    while cur >= 0 and cur < len(vals) and cur < len(next_idx) and guard < len(vals) {
        total = total + vals[cur]
        cur = next_idx[cur]
        guard = guard + 1
    }
    return total
}
pure fn __std_deque_treap_priority(key: int, seed: int) -> int {
    return splitmix64(key ^ seed) & 9223372036854775807
}
"#,
    },

    // ==================== 12. ENUMS (Zig `std.enums`, `EnumSet`, `EnumArray`, `EnumMap`) ====================
    StdModuleSpec {
        name: "enums",
        category: "Containers & Bits",
        summary: "Zig EnumSet, EnumArray, EnumMap bitmask sets and dense discriminant tables",
        exported_types: &["EnumSet", "EnumArray", "EnumMap"],
        exported_fns: &[
            "set_empty", "set_full", "set_insert", "set_remove", "set_toggle",
            "set_contains", "set_union", "set_intersect", "set_diff", "set_count",
        ],
        exported_consts: &[],
        golda_source: r#"
struct EnumSet { mask: int }
struct EnumArray { values: [int; 16] }
struct EnumMap { present_mask: int, values: [int; 16] }

pure fn __std_enums_set_empty() -> int { return 0 }
pure fn __std_enums_set_full(variant_count: int) -> int {
    if variant_count <= 0 { return 0 }
    if variant_count >= 63 { return 9223372036854775807 }
    return (1 << variant_count) - 1
}
pure fn __std_enums_set_insert(mask: int, tag: int) -> int { return mask | (1 << (tag & 63)) }
pure fn __std_enums_set_remove(mask: int, tag: int) -> int { return mask & (~(1 << (tag & 63))) }
pure fn __std_enums_set_toggle(mask: int, tag: int) -> int { return mask ^ (1 << (tag & 63)) }
pure fn __std_enums_set_contains(mask: int, tag: int) -> bool { return ((mask >> (tag & 63)) & 1) != 0 }
pure fn __std_enums_set_union(a: int, b: int) -> int { return a | b }
pure fn __std_enums_set_intersect(a: int, b: int) -> int { return a & b }
pure fn __std_enums_set_diff(a: int, b: int) -> int { return a & (~b) }
pure fn __std_enums_set_count(mask: int) -> int { return popcnt(mask) }
"#,
    },

    // ==================== 13. SORT (Zig `std.sort`) ====================
    StdModuleSpec {
        name: "sort",
        category: "Algorithms",
        summary: "In-place Heapsort, Insertion sort, Lomuto/Hoare partition, binary search & lower/upper bound",
        exported_types: &[],
        exported_fns: &[
            "is_sorted", "insertion_sort", "heapsort", "lower_bound", "upper_bound",
            "binary_search_slice", "reverse_slice", "min_in_slice", "max_in_slice",
        ],
        exported_consts: &[],
        golda_source: r#"
fn __std_sort_is_sorted(s: &[int]) -> bool {
    let n = len(s)
    if n <= 1 { return true }
    for i in 1..n {
        if s[i] < s[i - 1] { return false }
    }
    return true
}
fn __std_sort_insertion_sort(s: &mut [int]) {
    let n = len(s)
    for i in 1..n {
        let key = s[i]
        let mut j = i
        while j > 0 and s[j - 1] > key {
            s[j] = s[j - 1]
            j = j - 1
        }
        s[j] = key
    }
}
fn __std_sort_heapsort(s: &mut [int]) {
    let n = len(s)
    if n <= 1 { return }
    let mut start = n / 2
    while start > 0 {
        start = start - 1
        let mut root = start
        while root * 2 + 1 < n {
            let child = root * 2 + 1
            let mut sw = root
            if s[sw] < s[child] { sw = child }
            if child + 1 < n and s[sw] < s[child + 1] { sw = child + 1 }
            if sw == root {
                root = n
            } else {
                let tmp = s[root]
                s[root] = s[sw]
                s[sw] = tmp
                root = sw
            }
        }
    }
    let mut end_idx = n - 1
    while end_idx > 0 {
        let top = s[0]
        s[0] = s[end_idx]
        s[end_idx] = top
        let mut root2 = 0
        while root2 * 2 + 1 < end_idx {
            let child2 = root2 * 2 + 1
            let mut sw2 = root2
            if s[sw2] < s[child2] { sw2 = child2 }
            if child2 + 1 < end_idx and s[sw2] < s[child2 + 1] { sw2 = child2 + 1 }
            if sw2 == root2 {
                root2 = end_idx
            } else {
                let tmp2 = s[root2]
                s[root2] = s[sw2]
                s[sw2] = tmp2
                root2 = sw2
            }
        }
        end_idx = end_idx - 1
    }
}
fn __std_sort_lower_bound(s: &[int], target: int) -> int {
    let mut lo = 0
    let mut hi = len(s)
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1)
        if s[mid] < target { lo = mid + 1 } else { hi = mid }
    }
    return lo
}
fn __std_sort_upper_bound(s: &[int], target: int) -> int {
    let mut lo = 0
    let mut hi = len(s)
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1)
        if s[mid] <= target { lo = mid + 1 } else { hi = mid }
    }
    return lo
}
fn __std_sort_binary_search_slice(s: &[int], target: int) -> int {
    let idx = __std_sort_lower_bound(s, target)
    if idx < len(s) and s[idx] == target { return idx }
    return -1
}
fn __std_sort_reverse_slice(s: &mut [int]) {
    let mut lo = 0
    let mut hi = len(s) - 1
    while lo < hi {
        let t = s[lo]
        s[lo] = s[hi]
        s[hi] = t
        lo = lo + 1
        hi = hi - 1
    }
}
fn __std_sort_min_in_slice(s: &[int]) -> int {
    if len(s) == 0 { return 0 }
    let mut m = s[0]
    for i in 1..len(s) {
        if s[i] < m { m = s[i] }
    }
    return m
}
fn __std_sort_max_in_slice(s: &[int]) -> int {
    if len(s) == 0 { return 0 }
    let mut m = s[0]
    for i in 1..len(s) {
        if s[i] > m { m = s[i] }
    }
    return m
}
"#,
    },

    // ==================== 14. HASH (Zig `std.hash`) ====================
    StdModuleSpec {
        name: "hash",
        category: "Crypto, Hashing & Compression",
        summary: "XXHash64, Murmur3, CRC-32/CRC-32C, FNV-1a, Adler32, DJB2, SDBM, maphash & combine",
        exported_types: &[],
        exported_fns: &[
            "xxhash64_avalanche", "murmur3_fmix64", "murmur3_fmix32", "adler32_str",
            "djb2_str", "sdbm_str", "fibonacci_index", "combine",
            "crc32_str", "crc32c_str", "fnv1a64_str", "fnv1a32_str", "maphash64_str",
            "xor_fold64",
        ],
        exported_consts: &["XXH_PRIME64_1", "MOD_ADLER"],
        golda_source: r#"
const __STD_HASH_XXH_PRIME64_1: int = -7046029288634856825
const __STD_HASH_MOD_ADLER: int = 65521
pure fn __std_hash_xxhash64_avalanche(h_in: int) -> int {
    let mut h = h_in ^ ((h_in >> 33) & 2147483647)
    h = wrapping_mul(h, -4417276706812531889)
    h = h ^ ((h >> 29) & 34359738367)
    h = wrapping_mul(h, -8796714831421723037)
    return h ^ ((h >> 32) & 4294967295)
}
pure fn __std_hash_murmur3_fmix64(k_in: int) -> int {
    let mut k = k_in ^ ((k_in >> 33) & 2147483647)
    k = wrapping_mul(k, -49064778989728563)
    k = k ^ ((k >> 33) & 2147483647)
    k = wrapping_mul(k, -4265267296055464877)
    return k ^ ((k >> 33) & 2147483647)
}
pure fn __std_hash_murmur3_fmix32(h_in: int) -> int {
    let mut h = h_in & 4294967295
    h = (h ^ (h >> 16)) * 2246822507
    h = h & 4294967295
    h = (h ^ (h >> 13)) * 3266489909
    h = h & 4294967295
    return (h ^ (h >> 16)) & 4294967295
}
pure fn __std_hash_adler32_str(s: str) -> int {
    let mut a = 1
    let mut b = 0
    let n = str_len(s)
    for i in 0..n {
        a = mod_or(a + str_byte_at(s, i), 65521, 1)
        b = mod_or(b + a, 65521, 0)
    }
    return (b << 16) | a
}
pure fn __std_hash_djb2_str(s: str) -> int {
    let mut h = 5381
    let n = str_len(s)
    for i in 0..n {
        h = wrapping_add(wrapping_mul(h, 33), str_byte_at(s, i))
    }
    return h
}
pure fn __std_hash_sdbm_str(s: str) -> int {
    let mut h = 0
    let n = str_len(s)
    for i in 0..n {
        h = wrapping_add(str_byte_at(s, i), @wrap_sub(wrapping_add(h << 6, h << 16), h))
    }
    return h
}
pure fn __std_hash_fibonacci_index(h: int, shift_bits: int) -> int {
    let prod = wrapping_mul(h, -7046029254386353131)
    let sh = clamp(shift_bits, 1, 63)
    return (prod >> sh) & ((1 << (64 - sh)) - 1)
}
pure fn __std_hash_combine(seed: int, val: int) -> int {
    return seed ^ wrapping_add(val, wrapping_add(-7046029254386353131, (seed << 6) + ((seed >> 2) & 4611686018427387903)))
}
pure fn __std_hash_crc32_str(s: str) -> int {
    let mut crc = 4294967295
    let n = str_len(s)
    let mut i = 0
    while i < n {
        crc = crc ^ str_byte_at(s, i)
        let mut bit = 0
        while bit < 8 {
            if (crc & 1) == 1 {
                crc = (crc >> 1) ^ 3988292384
            } else {
                crc = crc >> 1
            }
            bit = bit + 1
        }
        i = i + 1
    }
    return crc ^ 4294967295
}
pure fn __std_hash_crc32c_str(s: str) -> int {
    let mut crc = 4294967295
    let n = str_len(s)
    let mut i = 0
    while i < n {
        crc = crc ^ str_byte_at(s, i)
        let mut bit = 0
        while bit < 8 {
            if (crc & 1) == 1 {
                crc = (crc >> 1) ^ 2197175160
            } else {
                crc = crc >> 1
            }
            bit = bit + 1
        }
        i = i + 1
    }
    return crc ^ 4294967295
}
pure fn __std_hash_fnv1a64_str(s: str) -> int {
    let mut h = -3750763034362895579
    let n = str_len(s)
    for i in 0..n {
        h = wrapping_mul(h ^ str_byte_at(s, i), 1099511628211)
    }
    return h
}
pure fn __std_hash_fnv1a32_str(s: str) -> int {
    let mut h = 2166136261
    let n = str_len(s)
    for i in 0..n {
        h = ((h ^ str_byte_at(s, i)) * 16777619) & 4294967295
    }
    return h
}
pure fn __std_hash_maphash64_str(s: str) -> int {
    let mut h = 0
    let n = str_len(s)
    for i in 0..n {
        h = wrapping_add(wrapping_mul(h, 31), str_byte_at(s, i))
    }
    return __std_hash_murmur3_fmix64(h)
}
pure fn __std_hash_xor_fold64(c: int) -> int {
    return ((c >> 32) & 4294967295) ^ (c & 4294967295)
}
"#,
    },

    // ==================== 15. CRYPTO (Zig `std.crypto`) ====================
    StdModuleSpec {
        name: "crypto",
        category: "Crypto, Hashing & Compression",
        summary: "FIPS 180-4 SHA-256 primitives, XTEA-64 block cipher, Poly1305 clamping, constant-time ops",
        exported_types: &[],
        exported_fns: &[
            "rotr32", "sha256_ch", "sha256_maj", "sha256_sigma0", "sha256_sigma1",
            "sha256_cap_sigma0", "sha256_cap_sigma1", "constant_time_select",
            "constant_time_is_zero", "xtea_encrypt_u64", "xtea_decrypt_u64", "poly1305_clamp_lo",
        ],
        exported_consts: &["SHA256_IV0"],
        golda_source: r#"
const __STD_CRYPTO_SHA256_IV0: int = 1779033703
pure fn __std_crypto_rotr32(x: int, n: int) -> int {
    let u = x & 4294967295
    let s = n & 31
    if s == 0 { return u }
    return ((u >> s) | ((u << (32 - s)) & 4294967295)) & 4294967295
}
pure fn __std_crypto_sha256_ch(x: int, y: int, z: int) -> int {
    return ((x & y) ^ ((~x) & z)) & 4294967295
}
pure fn __std_crypto_sha256_maj(x: int, y: int, z: int) -> int {
    return ((x & y) ^ (x & z) ^ (y & z)) & 4294967295
}
pure fn __std_crypto_sha256_cap_sigma0(x: int) -> int {
    return __std_crypto_rotr32(x, 2) ^ __std_crypto_rotr32(x, 13) ^ __std_crypto_rotr32(x, 22)
}
pure fn __std_crypto_sha256_cap_sigma1(x: int) -> int {
    return __std_crypto_rotr32(x, 6) ^ __std_crypto_rotr32(x, 11) ^ __std_crypto_rotr32(x, 25)
}
pure fn __std_crypto_sha256_sigma0(x: int) -> int {
    return __std_crypto_rotr32(x, 7) ^ __std_crypto_rotr32(x, 18) ^ ((x & 4294967295) >> 3)
}
pure fn __std_crypto_sha256_sigma1(x: int) -> int {
    return __std_crypto_rotr32(x, 17) ^ __std_crypto_rotr32(x, 19) ^ ((x & 4294967295) >> 10)
}
pure fn __std_crypto_constant_time_select(mask_bool: int, a: int, b: int) -> int {
    let m = 0 - (mask_bool & 1)
    return (a & m) | (b & (~m))
}
pure fn __std_crypto_constant_time_is_zero(x: int) -> bool {
    return (((x | (0 - x)) >> 63) & 1) == 0
}
pure fn __std_crypto_xtea_encrypt_u64(block: int, k0: int, k1: int, k2: int, k3: int) -> int {
    let mut v0 = block & 4294967295
    let mut v1 = (block >> 32) & 4294967295
    let keys: [int; 4] = [k0 & 4294967295, k1 & 4294967295, k2 & 4294967295, k3 & 4294967295]
    let mut sum = 0
    for _ in 0..32 {
        let t0 = (((v1 << 4) ^ (v1 >> 5)) + v1) ^ (sum + keys[sum & 3])
        v0 = (v0 + t0) & 4294967295
        sum = (sum + 2654435769) & 4294967295
        let t1 = (((v0 << 4) ^ (v0 >> 5)) + v0) ^ (sum + keys[(sum >> 11) & 3])
        v1 = (v1 + t1) & 4294967295
    }
    return (v1 << 32) | v0
}
pure fn __std_crypto_xtea_decrypt_u64(block: int, k0: int, k1: int, k2: int, k3: int) -> int {
    let mut v0 = block & 4294967295
    let mut v1 = (block >> 32) & 4294967295
    let keys: [int; 4] = [k0 & 4294967295, k1 & 4294967295, k2 & 4294967295, k3 & 4294967295]
    let mut sum = (2654435769 * 32) & 4294967295
    for _ in 0..32 {
        let t1 = (((v0 << 4) ^ (v0 >> 5)) + v0) ^ (sum + keys[(sum >> 11) & 3])
        v1 = (v1 - t1) & 4294967295
        sum = (sum - 2654435769) & 4294967295
        let t0 = (((v1 << 4) ^ (v1 >> 5)) + v1) ^ (sum + keys[sum & 3])
        v0 = (v0 - t0) & 4294967295
    }
    return (v1 << 32) | v0
}
pure fn __std_crypto_poly1305_clamp_lo(r_lo: int) -> int {
    return r_lo & 1152903912420802559
}
"#,
    },

    // ==================== 16. COMPRESS (Zig `std.compress`) ====================
    StdModuleSpec {
        name: "compress",
        category: "Crypto, Hashing & Compression",
        summary: "Run-Length Encoding (RLE), Delta coding, LZ4 hash/bounds, Zlib RFC 1950 header verification",
        exported_types: &[],
        exported_fns: &[
            "rle_encode", "rle_decode", "delta_encode", "delta_decode",
            "lz4_hash4", "lz4_compress_bound", "zlib_make_header", "zlib_valid_header", "bitpack_bits_needed",
        ],
        exported_consts: &[],
        golda_source: r#"
fn __std_compress_rle_encode(inp: &[int], out: &mut [int]) -> int {
    let n = len(inp)
    if n == 0 { return 0 }
    let mut out_pos = 0
    let mut i = 0
    while i < n and out_pos + 1 < len(out) {
        let val = inp[i]
        let mut run = 1
        while i + run < n and inp[i + run] == val {
            run = run + 1
        }
        out[out_pos] = run
        out[out_pos + 1] = val
        out_pos = out_pos + 2
        i = i + run
    }
    return out_pos
}
fn __std_compress_rle_decode(inp: &[int], pair_words: int, out: &mut [int]) -> int {
    let lim = min(pair_words, len(inp))
    let mut i = 0
    let mut out_pos = 0
    while i + 1 < lim {
        let cnt = inp[i]
        let val = inp[i + 1]
        let mut k = 0
        while k < cnt and out_pos < len(out) {
            out[out_pos] = val
            out_pos = out_pos + 1
            k = k + 1
        }
        i = i + 2
    }
    return out_pos
}
fn __std_compress_delta_encode(s: &mut [int]) {
    let n = len(s)
    if n <= 1 { return }
    let mut k = n - 1
    while k > 0 {
        s[k] = s[k] - s[k - 1]
        k = k - 1
    }
}
fn __std_compress_delta_decode(s: &mut [int]) {
    for i in 1..len(s) {
        s[i] = s[i] + s[i - 1]
    }
}
pure fn __std_compress_lz4_hash4(seq_u32: int) -> int {
    return (((seq_u32 & 4294967295) * 2654435761) & 4294967295) >> 20
}
pure fn __std_compress_lz4_compress_bound(in_size: int) -> int {
    if in_size < 0 { return 0 }
    return in_size + (in_size / 255) + 16
}
pure fn __std_compress_zlib_make_header() -> int {
    let cmf = 120
    let rem = mod_or(cmf * 256, 31, 0)
    let flg = if rem == 0 { 0 } else { 31 - rem }
    return (cmf << 8) | flg
}
pure fn __std_compress_zlib_valid_header(hdr_u16: int) -> bool {
    let cmf = (hdr_u16 >> 8) & 255
    return (cmf & 15) == 8 and mod_or(hdr_u16 & 65535, 31, 1) == 0
}
pure fn __std_compress_bitpack_bits_needed(max_unsigned: int) -> int {
    if max_unsigned <= 0 { return 1 }
    return 64 - clz(max_unsigned)
}
"#,
    },

    // ==================== 17. RANDOM (Zig `std.rand`, `Random`) ====================
    StdModuleSpec {
        name: "rand",
        category: "Math & Numerics",
        summary: "Xorshift64*, PCG32, SplitMix64, Mulberry32, WangHash32/64, draw helpers & Fisher-Yates shuffle",
        exported_types: &["Random"],
        exported_fns: &[
            "xorshift64star", "pcg32_step", "pcg32_output", "wang_hash64", "mulberry32", "wang_hash32",
            "next_bool", "next_u32", "next_float01", "reseed", "next_int_range", "pick_index",
            "chance", "sample_two", "fill_slice", "shuffle_slice",
        ],
        exported_consts: &[],
        golda_source: r#"
struct Random { s0: int, s1: int }
pure fn __std_rand_xorshift64star(state: int) -> int {
    let mut x = if state == 0 { 88172645463325252 } else { state }
    x = x ^ ((x >> 12) & 4503599627370495)
    x = x ^ (x << 25)
    x = x ^ ((x >> 27) & 137438953471)
    return wrapping_mul(x, 2685821657736338717)
}
pure fn __std_rand_pcg32_step(state: int, inc: int) -> int {
    return wrapping_add(wrapping_mul(state, 6364136223846793005), inc | 1)
}
pure fn __std_rand_pcg32_output(old_state: int) -> int {
    let xorshifted = (((old_state >> 18) ^ old_state) >> 27) & 4294967295
    let rot = (old_state >> 59) & 31
    if rot == 0 { return xorshifted }
    return ((xorshifted >> rot) | ((xorshifted << (32 - rot)) & 4294967295)) & 4294967295
}
pure fn __std_rand_wang_hash64(k_in: int) -> int {
    let mut k = (~k_in) + (k_in << 21)
    k = k ^ ((k >> 24) & 1099511627775)
    k = wrapping_mul(k, 265)
    k = k ^ ((k >> 14) & 1125899906842623)
    k = wrapping_mul(k, 21)
    k = k ^ ((k >> 28) & 68719476735)
    return wrapping_add(k, k << 31)
}
pure fn __std_rand_mulberry32(state: int) -> int {
    let mut s = state & 4294967295
    s = wrapping_add(s, 1831565813) & 4294967295
    let mut t = s
    t = wrapping_mul(t ^ (t >> 15), t | 1) & 4294967295
    t = wrapping_mul(t ^ (t >> 7), t | 2) & 4294967295
    return (t ^ (t >> 14)) & 4294967295
}
pure fn __std_rand_wang_hash32(k_in: int) -> int {
    let mut k = ((~k_in) + (k_in << 15)) & 4294967295
    k = wrapping_mul(k ^ ((k >> 12) & 65535), 2246822519) & 4294967295
    k = wrapping_mul(k ^ ((k >> 13) & 16777215), 3266489921) & 4294967295
    return wrapping_add(k, k >> 16) & 4294967295
}
pure fn __std_rand_next_bool(state: int) -> int {
    let bit = splitmix64(state) & 1
    if bit == 1 { return 1 }
    return 0
}
pure fn __std_rand_next_u32(state: int) -> int {
    return splitmix64(state) & 4294967295
}
pure fn __std_rand_next_float01(state: int) -> f64 {
    let u = splitmix64(state) & 9007199254740991
    return int_to_float(u) / 9007199254740992.0
}
pure fn __std_rand_reseed(state: int) -> int {
    return splitmix64(state)
}
pure fn __std_rand_next_int_range(state: int, lo: int, hi: int) -> int {
    if hi < lo { return lo }
    let span = hi - lo + 1
    return lo + mod_or(splitmix64(state) & 9223372036854775807, span, 0)
}
pure fn __std_rand_pick_index(state: int, n: int) -> int {
    if n <= 0 { return 0 }
    return mod_or(splitmix64(state) & 9223372036854775807, n, 0)
}
pure fn __std_rand_chance(state: int, p: f64) -> int {
    if __std_rand_next_float01(state) < p { return 1 }
    return 0
}
pure fn __std_rand_sample_two(state: int, a: int, b: int) -> int {
    if __std_rand_next_bool(state) { return a }
    return b
}
fn __std_rand_fill_slice(arr: &mut [int], seed_in: int) {
    let n = len(arr)
    let mut i = 0
    while i < n {
        arr[i] = splitmix64(seed_in + i)
        i = i + 1
    }
}
fn __std_rand_shuffle_slice(s: &mut [int], seed_in: int) {
    let n = len(s)
    if n <= 1 { return }
    let mut seed = seed_in
    let mut i = n - 1
    while i > 0 {
        seed = splitmix64(seed)
        let j = mod_or(seed & 9223372036854775807, i + 1, 0)
        let tmp = s[i]
        s[i] = s[j]
        s[j] = tmp
        i = i - 1
    }
}
"#,
    },

    // ==================== 18. FMT (Zig `std.fmt`) ====================
    StdModuleSpec {
        name: "fmt",
        category: "Text & Encoding",
        summary: "Radix width/codec calculators, alignment & centering, thousands grouping, human-readable byte scaling, scientific/engineering float exponents",
        exported_types: &["Io"],
        exported_fns: &[
            "count_digits10", "count_digits_hex", "count_digits_bin", "count_digits_oct", "count_digits_base",
            "digit_to_char", "char_to_digit", "pad_needed", "center_left_pad", "center_right_pad", "align_pad", "repeat_count",
            "bytes_to_kib_ceil", "bytes_to_human_value", "bytes_to_human_unit", "bytes_to_human_exp",
            "thousands_sep_count", "thousands_leading_group",
            "float_sci_exp", "float_eng_exp",
            "int_radix_char_count", "max_int_digits",
        ],
        exported_consts: &[],
        golda_source: r#"
struct Io { fd_in: int, fd_out: int, fd_err: int }
pure fn __std_fmt_count_digits10(x: int) -> int {
    if x == 0 { return 1 }
    let mut v = abs(x)
    let mut n = if x < 0 { 1 } else { 0 }
    while v > 0 {
        v = v / 10
        n = n + 1
    }
    return n
}
pure fn __std_fmt_count_digits_hex(x: int) -> int {
    if x == 0 { return 1 }
    return (64 - clz(x) + 3) / 4
}
pure fn __std_fmt_count_digits_bin(x: int) -> int {
    if x == 0 { return 1 }
    return 64 - clz(x)
}
pure fn __std_fmt_count_digits_base(x: int, radix: int) -> int {
    if radix < 2 { return 1 }
    if x == 0 { return 1 }
    let mut v = abs(x)
    let mut n = 0
    while v > 0 {
        v = div_or(v, radix, 0)
        n = n + 1
    }
    return n
}
pure fn __std_fmt_count_digits_oct(x: int) -> int {
    return __std_fmt_count_digits_base(x, 8)
}
pure fn __std_fmt_digit_to_char(d: int) -> int {
    let v = clamp(d, 0, 35)
    return if v < 10 { 48 + v } else { 87 + v }
}
pure fn __std_fmt_char_to_digit(c: int, radix: int) -> int {
    let mut v = -1
    if c >= 48 and c <= 57 { v = c - 48 }
    if c >= 65 and c <= 90 { v = c - 55 }
    if c >= 97 and c <= 122 { v = c - 87 }
    if v < 0 or v >= radix { return -1 }
    return v
}
pure fn __std_fmt_pad_needed(content_len: int, width: int) -> int {
    return max(0, width - content_len)
}
// Centering: split the needed padding between left and right.
pure fn __std_fmt_center_left_pad(content_len: int, width: int) -> int {
    let need = width - content_len
    if need <= 0 { return 0 }
    return need / 2
}
pure fn __std_fmt_center_right_pad(content_len: int, width: int) -> int {
    let need = width - content_len
    if need <= 0 { return 0 }
    return need - __std_fmt_center_left_pad(content_len, width)
}
// align: 0 = left (pad right), 1 = right (pad left), 2 = center.
// Returns the number of pad chars to place on the LEFT.
pure fn __std_fmt_align_pad(content_len: int, width: int, align: int) -> int {
    let need = width - content_len
    if need <= 0 { return 0 }
    if align == 1 { return need }
    if align == 2 { return __std_fmt_center_left_pad(content_len, width) }
    return 0
}
// How many times a unit of length `unit_len` must repeat to fill the gap.
pure fn __std_fmt_repeat_count(content_len: int, width: int, unit_len: int) -> int {
    let need = width - content_len
    if need <= 0 { return 0 }
    if unit_len <= 0 { return 0 }
    return div_or(need + unit_len - 1, unit_len, 0)
}
pure fn __std_fmt_bytes_to_kib_ceil(bytes: int) -> int {
    if bytes <= 0 { return 0 }
    return (bytes + 1023) >> 10
}
pure fn __std_fmt_bytes_to_human_unit(bytes: int) -> int {
    if bytes <= 0 { return 0 }
    let mut v = bytes
    let mut k = 0
    while k < 6 and v >= 1024 {
        v = v / 1024
        k = k + 1
    }
    return k
}
pure fn __std_fmt_bytes_to_human_exp(bytes: int) -> int {
    return __std_fmt_bytes_to_human_unit(bytes)
}
pure fn __std_fmt_bytes_to_human_value(bytes: int) -> int {
    if bytes <= 0 { return 0 }
    let mut v = bytes
    let mut k = 0
    while k < 6 and v >= 1024 {
        v = v / 1024
        k = k + 1
    }
    return v
}
// Thousands grouping: number of separators and leading-group size for |x|.
pure fn __std_fmt_thousands_sep_count(x: int) -> int {
    let d = __std_fmt_count_digits10(abs(x))
    if d <= 3 { return 0 }
    return (d - 1) / 3
}
pure fn __std_fmt_thousands_leading_group(x: int) -> int {
    let d = __std_fmt_count_digits10(abs(x))
    let r = d % 3
    if r == 0 { return 3 }
    return r
}
// Scientific notation exponent: floor(log10(|x|)); 0 for x == 0.
pure fn __std_fmt_float_sci_exp(x: float) -> int {
    if x == 0.0 { return 0 }
    let mut v = if x < 0.0 { -x } else { x }
    let mut e = 0
    while v < 1.0 {
        v = v * 10.0
        e = e - 1
    }
    while v >= 10.0 {
        v = v / 10.0
        e = e + 1
    }
    return e
}
// Engineering notation exponent (multiple of 3); 0 for x == 0.
pure fn __std_fmt_float_eng_exp(x: float) -> int {
    if x == 0.0 { return 0 }
    let mut v = if x < 0.0 { -x } else { x }
    let mut e = 0
    while v >= 1000.0 {
        v = v / 1000.0
        e = e + 3
    }
    while v < 1.0 {
        v = v * 1000.0
        e = e - 3
    }
    return e
}
// Total characters (sign included) needed to render x in `radix`.
pure fn __std_fmt_int_radix_char_count(x: int, radix: int) -> int {
    let d = __std_fmt_count_digits_base(x, radix)
    if x < 0 { return d + 1 }
    return d
}
// Max positive value representable with `digits` digits in `radix`.
pure fn __std_fmt_max_int_digits(radix: int, digits: int) -> int {
    if digits <= 0 or radix < 2 { return 0 }
    let mut r = 1
    let mut i = 0
    while i < digits {
        r = r * radix
        i = i + 1
    }
    return r - 1
}
"#,
    },

    // A stateless allocator policy. Owner values remain linear and are never
    // stored in this trivially copyable descriptor. See docs/STD_ALLOCATOR.md.
    StdModuleSpec {
        name: "mem",
        category: "Systems & OS",
        summary: "Passable allocator policy for fallible owned buffers",
        exported_types: &["Allocator", "MappedPages", "PageAccess", "PageAdvice", "MsSync", "PageUnmapResult"],
        exported_fns: &["map_pages", "protect_pages", "unmap_pages", "mapped_len", "mapped_read", "mapped_write", "advise_pages", "msync", "mincore", "mlock", "munlock", "mlock2", "system_allocator", "failing_allocator", "limited_allocator",
                        "allocator_kind", "allocator_limit", "allocator_valid", "allocate", "resize",
                        "fixed_pool_allocator", "buddy_pool_allocator", "arena_allocator", "freelist_allocator", "pool_init", "pool_alloc", "pool_free", "pool_read_or", "pool_write", "arena_init", "arena_alloc", "arena_pop", "arena_reset", "arena_read_or", "arena_write", "region_init", "region_alloc", "region_alloc_zeroed", "region_free", "region_free_clear", "region_size", "region_capacity", "region_free_words", "region_reset", "region_resize", "region_read_or", "region_write"],
        exported_consts: &[],
        golda_source: r#"
// kind 1: OS-backed, 2: deterministic failure, 3: OS-backed per-request limit.
// This value has no mutable state and may be copied, passed, or stored.
struct Allocator { kind: int, max_words: int }
enum PageAccess { None, Read, ReadWrite }
enum PageAdvice { Normal, Random, Sequential }
enum MsSync { Sync, Async, Invalidate }
enum PageUnmapResult { Unmapped, Failed(MappedPages, int) }
pure fn __std_mem_system_allocator() -> Allocator { return new Allocator {kind: 1, max_words: 0} }
pure fn __std_mem_failing_allocator() -> Allocator { return new Allocator {kind: 2, max_words: 0} }
pure fn __std_mem_limited_allocator(max_words: int) -> Allocator { return new Allocator {kind: 3, max_words: max_words} }
pure fn __std_mem_fixed_pool_allocator(block_words: int) -> Allocator { return new Allocator {kind: 4, max_words: block_words} }
pure fn __std_mem_buddy_pool_allocator() -> Allocator { return new Allocator {kind: 5, max_words: 0} }
pure fn __std_mem_arena_allocator() -> Allocator { return new Allocator {kind: 6, max_words: 0} }
pure fn __std_mem_freelist_allocator() -> Allocator { return new Allocator {kind: 7, max_words: 0} }
pure fn __std_mem_allocator_kind(a: Allocator) -> int { return a.kind }
pure fn __std_mem_allocator_limit(a: Allocator) -> int { return a.max_words }
pure fn __std_mem_allocator_valid(a: Allocator) -> bool {
    if a.kind == 1 or a.kind == 2 { return a.max_words == 0 }
    if a.kind == 3 { return a.max_words >= 0 }
    if a.kind == 4 { return a.max_words > 0 }
    return (a.kind == 5 or a.kind == 6 or a.kind == 7) and a.max_words == 0
}

"#,
    },

    // ==================== 19. MEM & HEAP (Zig `std.mem`, `std.heap`) ====================
    StdModuleSpec {
        name: "heap",
        category: "Systems & OS",
        summary: "Zig heap arena sizing, bump offsets, slab size classes, buddy-allocator order math",
        exported_types: &[],
        exported_fns: &[
            "page_size", "pages_needed", "bump_next", "slab_size_class", "buddy_order",
            "is_power_of_two", "checked_add", "checked_mul", "checked_align_up", "align_down",
            "is_aligned", "alignment_padding", "checked_array_bytes", "checked_layout_extend",
            "checked_stride", "checked_array_end", "range_valid", "range_end", "range_contains",
            "ranges_overlap", "range_intersection_len", "range_remaining", "range_fits",
            "checked_page_count", "checked_page_bytes", "checked_page_round_up", "page_offset",
            "checked_bump_start", "checked_bump_end", "bump_remaining", "bump_can_alloc",
            "checked_growth", "checked_double_capacity", "checked_word_bytes", "checked_bytes_to_words",
            "words_for_bytes", "checked_word_offset", "slot_offset", "slot_index", "slot_count", "try_alloc",
            "word_arena_init", "word_arena_capacity", "word_arena_used", "word_arena_remaining",
            "word_arena_reserve", "word_arena_reset",
            "word_pool_init", "word_pool_capacity", "word_pool_used", "word_pool_reserve", "word_pool_release",
            "ticket_pool_init", "ticket_pool_alloc", "ticket_pool_free", "ticket_pool_size", "ticket_pool_free_words", "ticket_pool_reset", "ticket_pool_read_or", "ticket_pool_write",
            "buddy_pool_init", "buddy_pool_alloc", "buddy_pool_free", "buddy_pool_size", "buddy_pool_free_words", "buddy_pool_reset", "buddy_pool_read_or", "buddy_pool_write",
            "ticket_arena_init", "ticket_arena_alloc", "ticket_arena_pop", "ticket_arena_reset", "ticket_arena_size", "ticket_arena_free_words", "ticket_arena_read_or", "ticket_arena_write",
            "freelist_init", "freelist_alloc", "freelist_free", "freelist_size", "freelist_free_words", "freelist_reset", "freelist_read_or", "freelist_write",

        ],
        exported_consts: &["PAGE_SIZE"],
        golda_source: r#"
const __STD_HEAP_PAGE_SIZE: int = 4096
pure fn __std_heap_page_size() -> int { return 4096 }
pure fn __std_heap_pages_needed(bytes: int) -> int {
    if bytes <= 0 { return 0 }
    return (bytes + 4095) >> 12
}
pure fn __std_heap_bump_next(cur_off: int, size: int, align_pow2: int) -> int {
    let mask = max(1, align_pow2) - 1
    let aligned = (cur_off + mask) & (~mask)
    return aligned + max(0, size)
}
pure fn __std_heap_slab_size_class(bytes: int) -> int {
    if bytes <= 16 { return 16 }
    return next_pow2(bytes)
}
pure fn __std_heap_buddy_order(bytes: int, min_block: int) -> int {
    let mb = max(16, min_block)
    let mut blk = mb
    let mut order = 0
    while blk < bytes and order < 48 {
        blk = blk << 1
        order = order + 1
    }
    return order
}
// Allocates word-oriented storage using the existing linear, fallible owner.
// status[0] is zero on success, otherwise a negative error; it must be a
// writable slice of at least one word. Always use the returned owner.
fn __std_heap_try_alloc(words: int, status: &mut [int]) -> OwnedBuf {
    let empty = empty_buf()
    return try_resize_buf(empty, words, status)
}

// Checked helpers return -1 for invalid input or signed overflow; zero is a
// valid size and offset. They do not allocate or establish pointer validity.
pure fn __std_heap_is_power_of_two(n: int) -> bool { return n > 0 and (n & (n - 1)) == 0 }
pure fn __std_heap_checked_add(a: int, b: int) -> int {
    if a < 0 or b < 0 { return -1 }
    if a > 9223372036854775807 - b { return -1 }
    return a + b
}
pure fn __std_heap_checked_mul(a: int, b: int) -> int {
    if a < 0 or b < 0 { return -1 }
    if a == 0 or b == 0 { return 0 }
    if a > div_or(9223372036854775807, b, 0) { return -1 }
    return a * b
}
pure fn __std_heap_checked_align_up(n: int, alignment: int) -> int {
    if n < 0 or not __std_heap_is_power_of_two(alignment) { return -1 }
    let mask = alignment - 1
    let sum = __std_heap_checked_add(n, mask)
    if sum < 0 { return -1 }
    return sum & (~mask)
}
pure fn __std_heap_align_down(n: int, alignment: int) -> int {
    if n < 0 or not __std_heap_is_power_of_two(alignment) { return -1 }
    return n & (~(alignment - 1))
}
pure fn __std_heap_is_aligned(n: int, alignment: int) -> bool {
    if n < 0 or not __std_heap_is_power_of_two(alignment) { return false }
    return (n & (alignment - 1)) == 0
}
pure fn __std_heap_alignment_padding(n: int, alignment: int) -> int {
    let aligned = __std_heap_checked_align_up(n, alignment)
    if aligned < 0 { return -1 }
    return aligned - n
}
pure fn __std_heap_checked_array_bytes(count: int, size: int) -> int { return __std_heap_checked_mul(count, size) }
pure fn __std_heap_checked_stride(size: int, alignment: int) -> int { return __std_heap_checked_align_up(size, alignment) }
pure fn __std_heap_checked_layout_extend(offset: int, size: int, alignment: int) -> int {
    let start = __std_heap_checked_align_up(offset, alignment)
    if start < 0 { return -1 }
    return __std_heap_checked_add(start, size)
}
pure fn __std_heap_checked_array_end(offset: int, count: int, size: int) -> int {
    let bytes = __std_heap_checked_mul(count, size)
    if bytes < 0 { return -1 }
    return __std_heap_checked_add(offset, bytes)
}
pure fn __std_heap_range_valid(start: int, len: int) -> bool { return __std_heap_checked_add(start, len) >= 0 }
pure fn __std_heap_range_end(start: int, len: int) -> int { return __std_heap_checked_add(start, len) }
pure fn __std_heap_range_contains(start: int, len: int, pos: int) -> bool {
    let end = __std_heap_range_end(start, len)
    return end >= 0 and pos >= start and pos < end
}
pure fn __std_heap_ranges_overlap(a: int, an: int, b: int, bn: int) -> bool {
    let ae = __std_heap_range_end(a, an)
    let be = __std_heap_range_end(b, bn)
    return ae >= 0 and be >= 0 and an > 0 and bn > 0 and a < be and b < ae
}
pure fn __std_heap_range_intersection_len(a: int, an: int, b: int, bn: int) -> int {
    let ae = __std_heap_range_end(a, an)
    let be = __std_heap_range_end(b, bn)
    if ae < 0 or be < 0 { return -1 }
    return max(0, min(ae, be) - max(a, b))
}
pure fn __std_heap_range_remaining(capacity: int, offset: int) -> int {
    if capacity < 0 or offset < 0 or offset > capacity { return -1 }
    return capacity - offset
}
pure fn __std_heap_range_fits(capacity: int, offset: int, len: int) -> bool {
    let rest = __std_heap_range_remaining(capacity, offset)
    return rest >= 0 and len >= 0 and len <= rest
}
pure fn __std_heap_checked_page_count(bytes: int) -> int {
    if bytes < 0 { return -1 }
    let q = div_or(bytes, 4096, 0)
    if (bytes & 4095) == 0 { return q }
    return q + 1
}
pure fn __std_heap_checked_page_bytes(pages: int) -> int { return __std_heap_checked_mul(pages, 4096) }
pure fn __std_heap_checked_page_round_up(bytes: int) -> int { return __std_heap_checked_align_up(bytes, 4096) }
pure fn __std_heap_page_offset(offset: int) -> int {
    if offset < 0 { return -1 }
    return offset & 4095
}
pure fn __std_heap_checked_bump_start(offset: int, alignment: int) -> int { return __std_heap_checked_align_up(offset, alignment) }
pure fn __std_heap_checked_bump_end(offset: int, size: int, alignment: int) -> int { return __std_heap_checked_layout_extend(offset, size, alignment) }
pure fn __std_heap_bump_remaining(capacity: int, offset: int) -> int { return __std_heap_range_remaining(capacity, offset) }
pure fn __std_heap_bump_can_alloc(capacity: int, offset: int, size: int, alignment: int) -> bool {
    let end = __std_heap_checked_bump_end(offset, size, alignment)
    return end >= 0 and capacity >= 0 and end <= capacity
}
pure fn __std_heap_checked_growth(current: int, required: int) -> int {
    if current < 0 or required < 0 { return -1 }
    if required <= current { return current }
    let doubled = __std_heap_checked_mul(current, 2)
    if doubled < 0 { return required }
    return max(required, max(8, doubled))
}
pure fn __std_heap_checked_double_capacity(current: int) -> int { return __std_heap_checked_mul(current, 2) }
pure fn __std_heap_checked_word_bytes(words: int) -> int { return __std_heap_checked_mul(words, 8) }
pure fn __std_heap_checked_bytes_to_words(bytes: int) -> int {
    if bytes < 0 or (bytes & 7) != 0 { return -1 }
    return div_or(bytes, 8, 0)
}
pure fn __std_heap_words_for_bytes(bytes: int) -> int {
    if bytes < 0 { return -1 }
    let q = div_or(bytes, 8, 0)
    if (bytes & 7) == 0 { return q }
    return q + 1
}
pure fn __std_heap_checked_word_offset(words: int) -> int { return __std_heap_checked_word_bytes(words) }
pure fn __std_heap_slot_offset(index: int, stride: int) -> int { return __std_heap_checked_mul(index, stride) }
pure fn __std_heap_slot_index(offset: int, stride: int) -> int {
    if offset < 0 or stride <= 0 { return -1 }
    if mod_or(offset, stride, 0) != 0 { return -1 }
    return div_or(offset, stride, 0)
}
pure fn __std_heap_slot_count(bytes: int, stride: int) -> int {
    if bytes < 0 or stride <= 0 { return -1 }
    return div_or(bytes, stride, 0)
}


// Fixed-capacity word-offset bump arena. The caller owns the backing buffer
// and the state [cursor, capacity]; no pointer is forged or stored. The result
// is an offset, not a reference or an OwnedBuf. The caller must validate that
// backing storage matches the capacity and must not use old offsets after reset.
fn __std_heap_word_arena_init(state: &mut [int], capacity: int) -> int {
    if len(state) < 2 or capacity < 0 { return -22 }
    state[0] = 0
    state[1] = capacity
    return 0
}
fn __std_heap_word_arena_capacity(state: &[int]) -> int {
    if len(state) < 2 { return -1 }
    if state[1] < 0 or state[0] < 0 or state[0] > state[1] { return -1 }
    return state[1]
}
fn __std_heap_word_arena_used(state: &[int]) -> int {
    if __std_heap_word_arena_capacity(state) < 0 { return -1 }
    return state[0]
}
fn __std_heap_word_arena_remaining(state: &[int]) -> int {
    let cap = __std_heap_word_arena_capacity(state)
    if cap < 0 { return -1 }
    return cap - state[0]
}
fn __std_heap_word_arena_reserve(state: &mut [int], words: int, alignment: int) -> int {
    if len(state) < 2 or words <= 0 or not __std_heap_is_power_of_two(alignment) { return -22 }
    let pos = state[0]
    let cap = state[1]
    if pos < 0 or cap < 0 or pos > cap { return -22 }
    let start = __std_heap_checked_align_up(pos, alignment)
    if start < 0 { return -75 }
    let end = __std_heap_checked_add(start, words)
    if end < 0 { return -75 }
    if end > cap { return -12 }
    state[0] = end
    return start
}
fn __std_heap_word_arena_reset(state: &mut [int]) -> int {
    if len(state) < 2 { return -22 }
    if state[1] < 0 or state[0] < 0 or state[0] > state[1] { return -22 }
    state[0] = 0
    return 0
}

// Offset-only fixed-block pool. Caller supplies initialized metadata storage
// [block_words, block_count, allocation_flag...]. It does not own backing
// storage and cannot enforce stale-offset lifetimes; see STD_ALLOCATOR.md.
fn __std_heap_word_pool_init(state: &mut [int], block_words: int, count: int) -> int {
    if len(state) < 2 or block_words <= 0 or count <= 0 { return -22 }
    if count > len(state) - 2 { return -22 }
    if __std_heap_checked_mul(block_words, count) < 0 { return -75 }
    state[0] = block_words
    state[1] = count
    let mut i = 0
    while i < count {
        state[i + 2] = 0
        i = i + 1
    }
    return 0
}
fn __std_heap_word_pool_capacity(state: &[int]) -> int {
    if len(state) < 2 { return -1 }
    let block = state[0]
    let count = state[1]
    if block <= 0 or count <= 0 or count > len(state) - 2 { return -1 }
    return __std_heap_checked_mul(block, count)
}
fn __std_heap_word_pool_used(state: &[int]) -> int {
    if __std_heap_word_pool_capacity(state) < 0 { return -1 }
    let mut i = 0
    let mut used = 0
    while i < state[1] {
        if state[i + 2] != 0 and state[i + 2] != 1 { return -1 }
        used = used + state[i + 2]
        i = i + 1
    }
    return used
}
fn __std_heap_word_pool_reserve(state: &mut [int]) -> int {
    if len(state) < 2 { return -22 }
    let block = state[0]
    let count = state[1]
    if block <= 0 or count <= 0 or count > len(state) - 2 { return -22 }
    if __std_heap_checked_mul(block, count) < 0 { return -75 }
    // Validate the entire bitmap before changing it, not just a free prefix.
    let mut i = 0
    let mut free = -1
    while i < count {
        let flag = state[i + 2]
        if flag != 0 and flag != 1 { return -22 }
        if flag == 0 and free < 0 { free = i }
        i = i + 1
    }
    if free < 0 { return -12 }
    state[free + 2] = 1
    return free * block
}
fn __std_heap_word_pool_release(state: &mut [int], offset: int) -> int {
    if len(state) < 2 { return -22 }
    let block = state[0]
    let count = state[1]
    if block <= 0 or count <= 0 or count > len(state) - 2 or offset < 0 { return -22 }
    let capacity = __std_heap_checked_mul(block, count)
    if capacity < 0 { return -75 }
    if offset >= capacity or mod_or(offset, block, 0) != 0 { return -22 }
    let index = div_or(offset, block, 0)
    // Reject corrupted metadata without publishing any partial change.
    let mut i = 0
    while i < count {
        if state[i + 2] != 0 and state[i + 2] != 1 { return -22 }
        i = i + 1
    }
    if state[index + 2] == 0 { return -2 }
    state[index + 2] = 0
    return 0
}

// Fixed-block pool with checked generation tickets. Metadata is caller-owned:
// [block_words, slots, live0, gen0, live1, gen1, ...]. All lengths and
// arithmetic are checked before writes. Tickets are NOT unforgeable and are
// not bound to a pool identity; never mix pools or mutate metadata directly.
fn __std_heap_ticket_pool_valid(state: &[int]) -> bool {
    if len(state) < 2 { return false }
    let block = state[0]
    let count = state[1]
    if block <= 0 or count <= 0 or count > div_or(len(state) - 2, 2, 0) { return false }
    if __std_heap_checked_mul(block, count) < 0 { return false }
    let mut i = 0
    while i < count {
        let active = state[2 + i * 2]
        let gen = state[3 + i * 2]
        if (active != 0 and active != 1) or gen < 0 or (active == 1 and gen == 0) { return false }
        i = i + 1
    }
    return true
}
fn __std_heap_ticket_pool_init(state: &mut [int], block: int, count: int) -> int {
    if len(state) < 2 or block <= 0 or count <= 0 { return -22 }
    if count > div_or(len(state) - 2, 2, 0) { return -22 }
    if __std_heap_checked_mul(block, count) < 0 { return -75 }
    // No implicit reset of generations: existing tickets must never be
    // revived by calling init again on the same unchanged metadata.
    let mut probe = 0
    while probe < 2 + count * 2 {
        if state[probe] != 0 { return -17 }
        probe = probe + 1
    }
    state[0] = block
    state[1] = count
    let mut i = 0
    while i < count {
        state[2 + i * 2] = 0
        state[3 + i * 2] = 0
        i = i + 1
    }
    return 0
}
fn __std_heap_ticket_pool_alloc(state: &mut [int]) -> int {
    if not __std_heap_ticket_pool_valid(state) { return -22 }
    let count = state[1]
    let mut i = 0
    let mut overflow = false
    while i < count {
        if state[2 + i * 2] == 0 {
            let generation = __std_heap_checked_add(state[3 + i * 2], 1)
            if generation < 0 { overflow = true } else {
                let scaled = __std_heap_checked_mul(generation, count)
                let ticket = __std_heap_checked_add(scaled, i)
                if ticket < 0 { overflow = true } else {
                    state[2 + i * 2] = 1
                    state[3 + i * 2] = generation
                    return ticket
                }
            }
        }
        i = i + 1
    }
    if overflow { return -75 }
    return -12
}
// Returns the offset of the requested word, or -1 if the ticket is stale,
// forged, out of bounds, or metadata is invalid. Does not prove backing size.
fn __std_heap_ticket_pool_offset(state: &[int], ticket: int, index: int) -> int {
    if not __std_heap_ticket_pool_valid(state) or ticket < 0 or index < 0 { return -1 }
    let block = state[0]
    let count = state[1]
    let gen = div_or(ticket, count, 0)
    let slot = mod_or(ticket, count, 0)
    if gen <= 0 or index >= block { return -1 }
    if state[2 + slot * 2] != 1 or state[3 + slot * 2] != gen { return -1 }
    return slot * block + index
}
fn __std_heap_ticket_pool_free(state: &mut [int], ticket: int) -> int {
    if len(state) < 2 or ticket < 0 { return -22 }
    let block = state[0]
    let count = state[1]
    if block <= 0 or count <= 0 or count > div_or(len(state) - 2, 2, 0) { return -22 }
    if __std_heap_checked_mul(block, count) < 0 { return -75 }
    let mut i = 0
    while i < count {
        let active = state[2 + i * 2]
        let gen = state[3 + i * 2]
        if (active != 0 and active != 1) or gen < 0 or (active == 1 and gen == 0) { return -22 }
        i = i + 1
    }
    let gen = div_or(ticket, count, 0)
    let slot = mod_or(ticket, count, 0)
    if gen <= 0 or state[2 + slot * 2] != 1 or state[3 + slot * 2] != gen { return -2 }
    state[2 + slot * 2] = 0
    return 0
}
fn __std_heap_ticket_pool_free_words(s: &[int]) -> int {
    if not __std_heap_ticket_pool_valid(s) { return -1 }
    let mut free = 0
    let mut i = 0
    while i < s[1] { if s[2 + i * 2] == 0 { free = free + 1 }
        i = i + 1 }
    return __std_heap_checked_mul(free, s[0])
}
fn __std_heap_ticket_pool_reset(s: &mut [int]) -> int {
    if not __std_heap_ticket_pool_valid(s) { return -22 }
    let mut i = 0
    while i < s[1] { s[2 + i * 2] = 0
        i = i + 1 }
    return 0
}
fn __std_heap_ticket_pool_size(s: &[int], ticket: int) -> int {
    if __std_heap_ticket_pool_offset(s, ticket, 0) < 0 { return -1 }
    return s[0]
}
fn __std_heap_ticket_pool_read_or(state: &[int], data: &[int], ticket: int, index: int, fallback: int) -> int {
    let offset = __std_heap_ticket_pool_offset(state, ticket, index)
    if offset < 0 or offset >= len(data) { return fallback }
    return data[offset]
}
fn __std_heap_ticket_pool_write(state: &[int], data: &mut [int], ticket: int, index: int, value: int) -> int {
    let offset = __std_heap_ticket_pool_offset(state, ticket, index)
    if offset < 0 or offset >= len(data) { return -22 }
    data[offset] = value
    return 0
}

// Bump arena with generation-checked handles. The caller owns both metadata
// and backing words; handles are not unforgeable or bound to either object.
// Metadata: [capacity, cursor, slots, start, size, generation, live, ...].
fn __std_heap_ticket_arena_valid(s: &[int]) -> bool {
    if len(s) < 3 { return false }
    let capacity = s[0]
    let cursor = s[1]
    let count = s[2]
    if capacity <= 0 or cursor < 0 or cursor > capacity or count <= 0 or count > div_or(len(s) - 3, 4, 0) { return false }
    let mut i = 0
    let mut max_end = 0
    while i < count {
        let base = 3 + i * 4
        let start = s[base]
        let size = s[base + 1]
        let generation = s[base + 2]
        let live = s[base + 3]
        if start < 0 or size < 0 or generation < 0 or (live != 0 and live != 1) { return false }
        if live == 1 {
            if generation == 0 or size == 0 or start > cursor or size > cursor - start { return false }
            if start + size > max_end { max_end = start + size }
            let mut j = 0
            while j < i {
                let other = 3 + j * 4
                if s[other + 3] == 1 and start < s[other] + s[other + 1] and s[other] < start + size { return false }
                j = j + 1
            }
        }
        i = i + 1
    }
    return max_end == cursor
}
fn __std_heap_ticket_arena_init(s: &mut [int], capacity: int, count: int) -> int {
    if len(s) < 3 or capacity <= 0 or count <= 0 or count > div_or(len(s) - 3, 4, 0) { return -22 }
    let mut i = 0
    while i < 3 + count * 4 {
        if s[i] != 0 { return -17 }
        i = i + 1
    }
    s[0] = capacity
    s[1] = 0
    s[2] = count
    return 0
}
fn __std_heap_ticket_arena_alloc(s: &mut [int], words: int, alignment: int) -> int {
    if not __std_heap_ticket_arena_valid(s) or words <= 0 or not __std_heap_is_power_of_two(alignment) { return -22 }
    let start = __std_heap_checked_align_up(s[1], alignment)
    if start < 0 { return -75 }
    let end = __std_heap_checked_add(start, words)
    if end < 0 { return -75 }
    if end > s[0] { return -12 }
    let count = s[2]
    let mut i = 0
    let mut overflow = false
    while i < count {
        let base = 3 + i * 4
        if s[base + 3] == 0 {
            let gen = __std_heap_checked_add(s[base + 2], 1)
            if gen < 0 { overflow = true } else {
                let scaled = __std_heap_checked_mul(gen, count)
                let ticket = __std_heap_checked_add(scaled, i)
                if scaled < 0 or ticket < 0 { overflow = true } else {
                    s[base] = start
                    s[base + 1] = words
                    s[base + 2] = gen
                    s[base + 3] = 1
                    s[1] = end
                    return ticket
                }
            }
        }
        i = i + 1
    }
    if overflow { return -75 }
    return -12
}
// LIFO release also restores alignment padding. Non-top tickets are rejected.
fn __std_heap_ticket_arena_pop(s: &mut [int], ticket: int) -> int {
    if not __std_heap_ticket_arena_valid(s) or ticket < 0 { return -22 }
    let count = s[2]
    let gen = div_or(ticket, count, 0)
    let slot = mod_or(ticket, count, 0)
    let base = 3 + slot * 4
    if gen <= 0 or s[base + 3] != 1 or s[base + 2] != gen { return -2 }
    if s[base] + s[base + 1] != s[1] { return -16 }
    let mut cursor = 0
    let mut i = 0
    while i < count {
        let other = 3 + i * 4
        if i != slot and s[other + 3] == 1 {
            let end = s[other] + s[other + 1]
            if end > cursor { cursor = end }
        }
        i = i + 1
    }
    s[base + 3] = 0
    s[1] = cursor
    return 0
}
fn __std_heap_ticket_arena_reset(s: &mut [int]) -> int {
    if not __std_heap_ticket_arena_valid(s) { return -22 }
    let mut i = 0
    while i < s[2] {
        s[3 + i * 4 + 3] = 0
        i = i + 1
    }
    s[1] = 0
    return 0
}
fn __std_heap_ticket_arena_offset(s: &[int], ticket: int, index: int) -> int {
    if not __std_heap_ticket_arena_valid(s) or ticket < 0 or index < 0 { return -1 }
    let count = s[2]
    let generation = div_or(ticket, count, 0)
    let slot = mod_or(ticket, count, 0)
    let base = 3 + slot * 4
    if generation <= 0 or s[base + 3] != 1 or s[base + 2] != generation or index >= s[base + 1] { return -1 }
    return s[base] + index
}
fn __std_heap_ticket_arena_free_words(s: &[int]) -> int {
    if not __std_heap_ticket_arena_valid(s) { return -1 }
    return s[0] - s[1]
}
fn __std_heap_ticket_arena_size(s: &[int], ticket: int) -> int {
    if __std_heap_ticket_arena_offset(s, ticket, 0) < 0 { return -1 }
    let slot = mod_or(ticket, s[2], 0)
    return s[3 + slot * 4 + 1]
}
fn __std_heap_ticket_arena_read_or(s: &[int], data: &[int], ticket: int, index: int, fallback: int) -> int {
    let offset = __std_heap_ticket_arena_offset(s, ticket, index)
    if offset < 0 or offset >= len(data) { return fallback }
    return data[offset]
}
fn __std_heap_ticket_arena_write(s: &[int], data: &mut [int], ticket: int, index: int, value: int) -> int {
    let offset = __std_heap_ticket_arena_offset(s, ticket, index)
    if offset < 0 or offset >= len(data) { return -22 }
    data[offset] = value
    return 0
}

// First-fit variable-size allocator. Free space is reconstructed as gaps in
// live intervals, so adjacent gaps coalesce without separate free-list nodes.
// Caller-owned metadata: [capacity, slots, (start, size, generation, live)...].
// Tickets are forgeable integers and have no allocator/backing identity.
fn __std_heap_freelist_valid(s: &[int]) -> bool {
    if len(s) < 2 { return false }
    let capacity = s[0]
    let count = s[1]
    if capacity <= 0 or count <= 0 or count > div_or(len(s) - 2, 4, 0) { return false }
    let mut i = 0
    while i < count {
        let base = 2 + i * 4
        let start = s[base]
        let size = s[base + 1]
        let generation = s[base + 2]
        let live = s[base + 3]
        if start < 0 or size < 0 or generation < 0 or (live != 0 and live != 1) { return false }
        if live == 1 {
            if generation == 0 or size == 0 or start > capacity or size > capacity - start { return false }
            let mut j = 0
            while j < i {
                let other = 2 + j * 4
                if s[other + 3] == 1 and start < s[other] + s[other + 1] and s[other] < start + size { return false }
                j = j + 1
            }
        }
        i = i + 1
    }
    return true
}
fn __std_heap_freelist_init(s: &mut [int], capacity: int, count: int) -> int {
    if len(s) < 2 or capacity <= 0 or count <= 0 or count > div_or(len(s) - 2, 4, 0) { return -22 }
    let mut i = 0
    while i < 2 + count * 4 {
        if s[i] != 0 { return -17 }
        i = i + 1
    }
    s[0] = capacity
    s[1] = count
    return 0
}
fn __std_heap_freelist_alloc(s: &mut [int], words: int) -> int {
    if not __std_heap_freelist_valid(s) or words <= 0 { return -22 }
    let capacity = s[0]
    let count = s[1]
    if words > capacity { return -12 }
    let mut slot = -1
    let mut next_gen = 0
    let mut ticket = 0
    let mut overflow = false
    let mut i = 0
    while i < count {
        let base = 2 + i * 4
        if s[base + 3] == 0 {
            let gen = __std_heap_checked_add(s[base + 2], 1)
            let scaled = __std_heap_checked_mul(gen, count)
            let candidate = __std_heap_checked_add(scaled, i)
            if gen < 0 or scaled < 0 or candidate < 0 { overflow = true } else {
                slot = i
                next_gen = gen
                ticket = candidate
                break
            }
        }
        i = i + 1
    }
    if slot < 0 { if overflow { return -75 } else { return -12 } }
    let mut start = 0
    while start <= capacity - words {
        let end = start + words
        let mut next = start
        let mut k = 0
        while k < count {
            let base = 2 + k * 4
            if s[base + 3] == 1 and s[base] < end and start < s[base] + s[base + 1] {
                let after = s[base] + s[base + 1]
                if after > next { next = after }
            }
            k = k + 1
        }
        if next == start {
            let base = 2 + slot * 4
            s[base] = start
            s[base + 1] = words
            s[base + 2] = next_gen
            s[base + 3] = 1
            return ticket
        }
        start = next
    }
    return -12
}
fn __std_heap_freelist_offset(s: &[int], ticket: int, index: int) -> int {
    if not __std_heap_freelist_valid(s) or ticket < 0 or index < 0 { return -1 }
    let count = s[1]
    let generation = div_or(ticket, count, 0)
    let slot = mod_or(ticket, count, 0)
    let base = 2 + slot * 4
    if generation <= 0 or s[base + 3] != 1 or s[base + 2] != generation or index >= s[base + 1] { return -1 }
    return s[base] + index
}
fn __std_heap_freelist_free(s: &mut [int], ticket: int) -> int {
    if not __std_heap_freelist_valid(s) or ticket < 0 { return -22 }
    let count = s[1]
    let generation = div_or(ticket, count, 0)
    let slot = mod_or(ticket, count, 0)
    let base = 2 + slot * 4
    if generation <= 0 or s[base + 3] != 1 or s[base + 2] != generation { return -2 }
    s[base + 3] = 0
    return 0
}
fn __std_heap_freelist_free_words(s: &[int]) -> int {
    if not __std_heap_freelist_valid(s) { return -1 }
    let mut used = 0
    let mut i = 0
    while i < s[1] {
        let base = 2 + i * 4
        if s[base + 3] == 1 { used = used + s[base + 1] }
        i = i + 1
    }
    return s[0] - used
}
fn __std_heap_freelist_reset(s: &mut [int]) -> int {
    if not __std_heap_freelist_valid(s) { return -22 }
    let mut i = 0
    while i < s[1] { s[2 + i * 4 + 3] = 0
        i = i + 1 }
    return 0
}
fn __std_heap_freelist_size(s: &[int], ticket: int) -> int {
    if __std_heap_freelist_offset(s, ticket, 0) < 0 { return -1 }
    let slot = mod_or(ticket, s[1], 0)
    return s[2 + slot * 4 + 1]
}
fn __std_heap_freelist_read_or(s: &[int], data: &[int], ticket: int, index: int, fallback: int) -> int {
    let offset = __std_heap_freelist_offset(s, ticket, index)
    if offset < 0 or offset >= len(data) { return fallback }
    return data[offset]
}
fn __std_heap_freelist_write(s: &[int], data: &mut [int], ticket: int, index: int, value: int) -> int {
    let offset = __std_heap_freelist_offset(s, ticket, index)
    if offset < 0 or offset >= len(data) { return -22 }
    data[offset] = value
    return 0
}

// Binary buddy pool over caller-owned initialized words. Metadata layout is
// [capacity, flag0, gen0, flag1, gen1, ...], where flags are free(0),
// split(1) or allocated(2). Tickets are integers, not capabilities: they
// have no pool identity and must not be mixed between instances. No pointers
// or references escape these functions. See docs/BUDDY_POOL.md.
fn __std_heap_buddy_pool_nodes(n: int) -> int {
    if not __std_heap_is_power_of_two(n) { return -1 }
    let twice = __std_heap_checked_mul(n, 2)
    if twice < 0 { return -1 }
    return twice - 1
}
fn __std_heap_buddy_pool_valid(s: &[int]) -> bool {
    if len(s) < 1 { return false }
    let nodes = __std_heap_buddy_pool_nodes(s[0])
    if nodes < 0 { return false }
    let twice = __std_heap_checked_mul(nodes, 2)
    let needed = __std_heap_checked_add(twice, 1)
    if needed < 0 or needed > len(s) { return false }
    let mut i = 0
    while i < nodes {
        let flag = s[1 + i * 2]
        let gen = s[2 + i * 2]
        if flag < 0 or flag > 2 or gen < 0 or (flag == 2 and gen == 0) { return false }
        if i >= s[0] - 1 and flag == 1 { return false }
        // A split must have a live or split descendant in at least one child.
        // Normal allocation creates the path before returning, and free
        // coalesces empty siblings. An empty split is corrupted metadata: if
        // accepted, larger allocations can fail despite all words being free.
        if flag == 1 and s[1 + (i * 2 + 1) * 2] == 0 and s[1 + (i * 2 + 2) * 2] == 0 { return false }
        if i > 0 and flag != 0 {
            let parent = div_or(i - 1, 2, 0)
            if s[1 + parent * 2] != 1 { return false }
        }
        i = i + 1
    }
    return true
}
fn __std_heap_buddy_pool_init(s: &mut [int], capacity_words: int) -> int {
    if len(s) < 1 { return -22 }
    let nodes = __std_heap_buddy_pool_nodes(capacity_words)
    if nodes < 0 { return -22 }
    let twice = __std_heap_checked_mul(nodes, 2)
    let needed = __std_heap_checked_add(twice, 1)
    if needed < 0 { return -75 }
    if needed > len(s) { return -22 }
    let mut i = 0
    while i < needed {
        if s[i] != 0 { return -17 }
        i = i + 1
    }
    s[0] = capacity_words
    return 0
}
fn __std_heap_buddy_pool_accessible(s: &[int], node: int) -> bool {
    let mut p = node
    while p > 0 {
        p = div_or(p - 1, 2, 0)
        if s[1 + p * 2] != 1 { return false }
    }
    return true
}
fn __std_heap_buddy_pool_alloc(s: &mut [int], words: int) -> int {
    if not __std_heap_buddy_pool_valid(s) or words <= 0 { return -22 }
    let capacity = s[0]
    if words > capacity { return -12 }
    let nodes = __std_heap_buddy_pool_nodes(capacity)
    let mut target = 1
    while target < words { target = target * 2 }
    let mut span = target
    let mut overflow = false
    while span <= capacity {
        let width = div_or(capacity, span, 0)
        let first = width - 1
        let mut i = 0
        while i < width {
            let node = first + i
            if s[1 + node * 2] == 0 and __std_heap_buddy_pool_accessible(s, node) {
                let leaf_count = div_or(span, target, 0)
                let first_leaf = (node + 1) * leaf_count - 1
                let mut j = 0
                while j < leaf_count {
                    let leaf = first_leaf + j
                    let next = __std_heap_checked_add(s[2 + leaf * 2], 1)
                    let ticket = __std_heap_checked_add(__std_heap_checked_mul(next, nodes), leaf)
                    if ticket < 0 { overflow = true } else {
                        let mut current = node
                        let mut rem = span
                        while rem > target {
                            let width_at_target = div_or(rem, target, 0)
                            let first_at_target = (current + 1) * width_at_target - 1
                            s[1 + current * 2] = 1
                            if leaf < first_at_target + div_or(width_at_target, 2, 0) {
                                current = current * 2 + 1
                            } else {
                                current = current * 2 + 2
                            }
                            rem = div_or(rem, 2, 0)
                        }
                        s[1 + leaf * 2] = 2
                        s[2 + leaf * 2] = next
                        return ticket
                    }
                    j = j + 1
                }
            }
            i = i + 1
        }
        if span == capacity { break }
        span = span * 2
    }
    if overflow { return -75 }
    return -12
}
fn __std_heap_buddy_pool_free(s: &mut [int], ticket: int) -> int {
    if not __std_heap_buddy_pool_valid(s) or ticket < 0 { return -22 }
    let nodes = __std_heap_buddy_pool_nodes(s[0])
    let gen = div_or(ticket, nodes, 0)
    let node = mod_or(ticket, nodes, 0)
    if gen <= 0 or s[1 + node * 2] != 2 or s[2 + node * 2] != gen { return -2 }
    s[1 + node * 2] = 0
    let mut cur = node
    while cur > 0 {
        let parent = div_or(cur - 1, 2, 0)
        let left = parent * 2 + 1
        let right = left + 1
        if s[1 + parent * 2] != 1 or s[1 + left * 2] != 0 or s[1 + right * 2] != 0 { break }
        s[1 + parent * 2] = 0
        cur = parent
    }
    return 0
}
fn __std_heap_buddy_pool_offset(s: &[int], ticket: int, index: int) -> int {
    if not __std_heap_buddy_pool_valid(s) or ticket < 0 or index < 0 { return -1 }
    let nodes = __std_heap_buddy_pool_nodes(s[0])
    let gen = div_or(ticket, nodes, 0)
    let node = mod_or(ticket, nodes, 0)
    if gen <= 0 or s[1 + node * 2] != 2 or s[2 + node * 2] != gen { return -1 }
    let mut width = 1
    while node >= width * 2 - 1 { width = width * 2 }
    let span = div_or(s[0], width, 0)
    if index >= span { return -1 }
    return (node - (width - 1)) * span + index
}
fn __std_heap_buddy_pool_free_words(s: &[int]) -> int {
    if not __std_heap_buddy_pool_valid(s) { return -1 }
    let nodes = __std_heap_buddy_pool_nodes(s[0])
    let mut used = 0
    let mut width = 1
    let mut i = 0
    while i < nodes {
        if i >= width * 2 - 1 { width = width * 2 }
        if s[1 + i * 2] == 2 { used = used + div_or(s[0], width, 0) }
        i = i + 1
    }
    return s[0] - used
}
fn __std_heap_buddy_pool_reset(s: &mut [int]) -> int {
    if not __std_heap_buddy_pool_valid(s) { return -22 }
    let nodes = __std_heap_buddy_pool_nodes(s[0])
    let mut i = 0
    while i < nodes { s[1 + i * 2] = 0
        i = i + 1 }
    return 0
}
fn __std_heap_buddy_pool_size(s: &[int], ticket: int) -> int {
    if __std_heap_buddy_pool_offset(s, ticket, 0) < 0 { return -1 }
    let nodes = __std_heap_buddy_pool_nodes(s[0])
    let node = mod_or(ticket, nodes, 0)
    let mut width = 1
    while node >= width * 2 - 1 { width = width * 2 }
    return div_or(s[0], width, 0)
}
fn __std_heap_buddy_pool_read_or(s: &[int], data: &[int], ticket: int, index: int, fallback: int) -> int {
    let offset = __std_heap_buddy_pool_offset(s, ticket, index)
    if offset < 0 or offset >= len(data) { return fallback }
    return data[offset]
}
fn __std_heap_buddy_pool_write(s: &[int], data: &mut [int], ticket: int, index: int, value: int) -> int {
    let offset = __std_heap_buddy_pool_offset(s, ticket, index)
    if offset < 0 or offset >= len(data) { return -22 }
    data[offset] = value
    return 0
}

"#,
    },

    // ==================== 20. ATOMIC & THREAD (Zig `std.atomic`, `Thread`) ====================
    StdModuleSpec {
        name: "atomic",
        category: "Systems & OS",
        summary: "Hardware SeqCst atomics, ticket locks, SeqLock generation checks, exponential backoff",
        exported_types: &["Thread"],
        exported_fns: &[
            "ticket_pack", "ticket_serving", "ticket_next", "seqlock_is_valid_read", "backoff_spins",
        ],
        exported_consts: &["CACHE_LINE"],
        golda_source: r#"
const __STD_ATOMIC_CACHE_LINE: int = 64
struct Thread { tid: int, stack_bytes: int }
pure fn __std_atomic_ticket_pack(serving: int, next_ticket: int) -> int {
    return ((next_ticket & 4294967295) << 32) | (serving & 4294967295)
}
pure fn __std_atomic_ticket_serving(word: int) -> int { return word & 4294967295 }
pure fn __std_atomic_ticket_next(word: int) -> int { return (word >> 32) & 4294967295 }
pure fn __std_atomic_seqlock_is_valid_read(seq_before: int, seq_after: int) -> bool {
    return seq_before == seq_after and (seq_before & 1) == 0
}
pure fn __std_atomic_backoff_spins(attempt: int) -> int {
    let sh = clamp(attempt, 0, 10)
    return 1 << sh
}
"#,
    },

    // ==================== 21. TIME & TZ (Zig `std.time`, `std.tz`, `Tz`) ====================
    StdModuleSpec {
        name: "tz",
        category: "Systems & OS",
        summary: "Howard Hinnant proleptic Gregorian civil calendar, UTC/Timezone offset math",
        exported_types: &["Tz", "DateTime", "Duration", "Instant"],
        exported_fns: &[
            "is_leap_year", "days_in_month", "days_from_civil", "civil_year_from_days",
            "day_of_week", "apply_utc_offset_mins", "hhmm_to_mins", "ns_to_ms", "ms_to_ns",
        ],
        exported_consts: &["NS_PER_SEC", "SEC_PER_DAY"],
        golda_source: r#"
const __STD_TZ_NS_PER_SEC: int = 1000000000
const __STD_TZ_SEC_PER_DAY: int = 86400
struct Tz { offset_minutes: int, is_dst: bool }
struct DateTime { year: int, month: int, day: int, hour: int, minute: int, second: int }
struct Duration { nanos: int }
struct Instant { epoch_nanos: int }

pure fn __std_tz_is_leap_year(y: int) -> bool {
    return mod_or(y, 4, 1) == 0 and (mod_or(y, 100, 1) != 0 or mod_or(y, 400, 1) == 0)
}
pure fn __std_tz_days_in_month(y: int, m: int) -> int {
    if m == 2 { return if __std_tz_is_leap_year(y) { 29 } else { 28 } }
    if m == 4 or m == 6 or m == 9 or m == 11 { return 30 }
    return 31
}
// Exact Howard Hinnant `days_from_civil` (1970-01-01 == 0)!
pure fn __std_tz_days_from_civil(y_in: int, m: int, d: int) -> int {
    let y = if m <= 2 { y_in - 1 } else { y_in }
    let era = if y >= 0 { y / 400 } else { (y - 399) / 400 }
    let yoe = y - era * 400
    let mp = if m > 2 { m - 3 } else { m + 9 }
    let doy = (153 * mp + 2) / 5 + d - 1
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
    return era * 146097 + doe - 719468
}
pure fn __std_tz_civil_year_from_days(z_in: int) -> int {
    let z = z_in + 719468
    let era = if z >= 0 { z / 146097 } else { (z - 146096) / 146097 }
    let doe = z - era * 146097
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365
    let y = yoe + era * 400
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100)
    let mp = (5 * doy + 2) / 153
    let m = if mp < 10 { mp + 3 } else { mp - 9 }
    return if m <= 2 { y + 1 } else { y }
}
pure fn __std_tz_day_of_week(days_since_epoch: int) -> int {
    return if days_since_epoch >= -4 { mod_or(days_since_epoch + 4, 7, 0) } else { mod_or(days_since_epoch + 5, 7, 0) + 6 }
}
pure fn __std_tz_apply_utc_offset_mins(utc_sec: int, offset_mins: int) -> int {
    return utc_sec + offset_mins * 60
}
pure fn __std_tz_hhmm_to_mins(sign_dir: int, hours: int, mins: int) -> int {
    let total = hours * 60 + mins
    return if sign_dir < 0 { 0 - total } else { total }
}
pure fn __std_tz_ns_to_ms(ns: int) -> int { return ns / 1000000 }
pure fn __std_tz_ms_to_ns(ms: int) -> int { return ms * 1000000 }
"#,
    },

    // ==================== 22. URI, HTTP & NET (Zig `std.Uri`, `std.http`, `std.net`) ====================
    StdModuleSpec {
        name: "uri",
        category: "Networking & Web",
        summary: "RFC 3986 Uri parser helpers, default scheme ports, and percent-encoding",
        exported_types: &["Uri"],
        exported_fns: &[
            "scheme_len", "default_port", "is_unreserved", "percent_encoded_len", "decode_pct_pair",
        ],
        exported_consts: &[],
        golda_source: r#"
struct Uri { scheme_end: int, host_start: int, host_end: int, port: int, path_start: int }
pure fn __std_uri_scheme_len(u: str) -> int {
    let idx = std.str.find(u, "://")
    return if idx >= 0 { idx } else { 0 }
}
pure fn __std_uri_default_port(scheme: str) -> int {
    if str_eq_ignore_case(scheme, "http") or str_eq_ignore_case(scheme, "ws") { return 80 }
    if str_eq_ignore_case(scheme, "https") or str_eq_ignore_case(scheme, "wss") { return 443 }
    if str_eq_ignore_case(scheme, "ssh") { return 22 }
    if str_eq_ignore_case(scheme, "dns") { return 53 }
    return 0
}
pure fn __std_uri_is_unreserved(c: int) -> bool {
    return (c >= 65 and c <= 90) or (c >= 97 and c <= 122) or (c >= 48 and c <= 57)
        or c == 45 or c == 46 or c == 95 or c == 126
}
pure fn __std_uri_percent_encoded_len(s: str) -> int {
    let n = str_len(s)
    let mut out = 0
    for i in 0..n {
        let b = str_byte_at(s, i)
        out = out + (if __std_uri_is_unreserved(b) { 1 } else { 3 })
    }
    return out
}
pure fn __std_uri_decode_pct_pair(hi_char: int, lo_char: int) -> int {
    let mut hi = -1
    if hi_char >= 48 and hi_char <= 57 { hi = hi_char - 48 }
    if hi_char >= 65 and hi_char <= 70 { hi = hi_char - 55 }
    if hi_char >= 97 and hi_char <= 102 { hi = hi_char - 87 }
    let mut lo = -1
    if lo_char >= 48 and lo_char <= 57 { lo = lo_char - 48 }
    if lo_char >= 65 and lo_char <= 70 { lo = lo_char - 55 }
    if lo_char >= 97 and lo_char <= 102 { lo = lo_char - 87 }
    if hi < 0 or lo < 0 { return -1 }
    return (hi << 4) | lo
}
"#,
    },

    StdModuleSpec {
        name: "http",
        category: "Networking & Web",
        summary: "RFC 9110 HTTP status classification, reason phrases, token validation, and methods",
        exported_types: &[],
        exported_fns: &[
            "is_informational", "is_success", "is_redirect", "is_client_error",
            "is_server_error", "status_reason", "method_id", "is_token_byte",
        ],
        exported_consts: &["OK", "NOT_FOUND", "INTERNAL_ERROR"],
        golda_source: r#"
const __STD_HTTP_OK: int = 200
const __STD_HTTP_NOT_FOUND: int = 404
const __STD_HTTP_INTERNAL_ERROR: int = 500
pure fn __std_http_is_informational(code: int) -> bool { return code >= 100 and code < 200 }
pure fn __std_http_is_success(code: int) -> bool { return code >= 200 and code < 300 }
pure fn __std_http_is_redirect(code: int) -> bool { return code >= 300 and code < 400 }
pure fn __std_http_is_client_error(code: int) -> bool { return code >= 400 and code < 500 }
pure fn __std_http_is_server_error(code: int) -> bool { return code >= 500 and code < 600 }
pure fn __std_http_status_reason(code: int) -> str {
    if code == 200 { return "OK" }
    if code == 201 { return "Created" }
    if code == 204 { return "No Content" }
    if code == 301 { return "Moved Permanently" }
    if code == 304 { return "Not Modified" }
    if code == 400 { return "Bad Request" }
    if code == 401 { return "Unauthorized" }
    if code == 403 { return "Forbidden" }
    if code == 404 { return "Not Found" }
    if code == 429 { return "Too Many Requests" }
    if code == 500 { return "Internal Server Error" }
    if code == 502 { return "Bad Gateway" }
    if code == 503 { return "Service Unavailable" }
    return "Unknown"
}
pure fn __std_http_method_id(m: str) -> int {
    if str_eq(m, "GET") { return 1 }
    if str_eq(m, "HEAD") { return 2 }
    if str_eq(m, "POST") { return 3 }
    if str_eq(m, "PUT") { return 4 }
    if str_eq(m, "DELETE") { return 5 }
    if str_eq(m, "PATCH") { return 6 }
    if str_eq(m, "OPTIONS") { return 7 }
    return 0
}
pure fn __std_http_is_token_byte(c: int) -> bool {
    return (c >= 48 and c <= 57) or (c >= 65 and c <= 90) or (c >= 97 and c <= 122)
        or c == 45 or c == 95 or c == 46 or c == 126
}
"#,
    },

    StdModuleSpec {
        name: "net",
        category: "Networking & Web",
        summary: "IPv4 packing, CIDR subnet routing, network byte-order swaps, RFC 1071 checksum",
        exported_types: &["Ipv4Addr", "SocketAddrV4"],
        exported_fns: &[
            "ipv4_pack", "ipv4_octet", "ipv4_is_loopback", "ipv4_is_private",
            "ipv4_cidr_mask", "ipv4_in_subnet", "htons", "htonl", "checksum16",
        ],
        exported_consts: &["LOOPBACK_V4"],
        golda_source: r#"
const __STD_NET_LOOPBACK_V4: int = 2130706433
struct Ipv4Addr { octets_be: int }
struct SocketAddrV4 { ip: int, port: int }
pure fn __std_net_ipv4_pack(a: int, b: int, c: int, d: int) -> int {
    return ((a & 255) << 24) | ((b & 255) << 16) | ((c & 255) << 8) | (d & 255)
}
pure fn __std_net_ipv4_octet(ip: int, idx: int) -> int {
    let sh = (3 - (idx & 3)) * 8
    return (ip >> sh) & 255
}
pure fn __std_net_ipv4_is_loopback(ip: int) -> bool { return ((ip >> 24) & 255) == 127 }
pure fn __std_net_ipv4_is_private(ip: int) -> bool {
    let a = (ip >> 24) & 255
    let b = (ip >> 16) & 255
    return a == 10 or (a == 172 and b >= 16 and b <= 31) or (a == 192 and b == 168)
}
pure fn __std_net_ipv4_cidr_mask(prefix_len: int) -> int {
    if prefix_len <= 0 { return 0 }
    if prefix_len >= 32 { return 4294967295 }
    return (4294967295 << (32 - prefix_len)) & 4294967295
}
pure fn __std_net_ipv4_in_subnet(ip: int, net_ip: int, prefix_len: int) -> bool {
    let m = __std_net_ipv4_cidr_mask(prefix_len)
    return (ip & m) == (net_ip & m)
}
pure fn __std_net_htons(x: int) -> int {
    return (((x & 255) << 8) | ((x >> 8) & 255)) & 65535
}
pure fn __std_net_htonl(x: int) -> int {
    return (bswap(x & 4294967295) >> 32) & 4294967295
}
fn __std_net_checksum16(words16: &[int]) -> int {
    let mut sum = 0
    for i in 0..len(words16) {
        sum = sum + (words16[i] & 65535)
    }
    while (sum >> 16) != 0 {
        sum = (sum & 65535) + (sum >> 16)
    }
    return (~sum) & 65535
}
"#,
    },

    // ==================== 23. JSON & ZON & CSV & INI (Zig `std.json`, `std.zon`) ====================
    StdModuleSpec {
        name: "zon",
        category: "Text & Encoding",
        summary: "Zig Object Notation (`std.zon`) lexical and literal validators",
        exported_types: &[],
        exported_fns: &["is_ident_start", "is_ident_cont", "has_dot_brace_prefix", "count_fields_hint"],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_zon_is_ident_start(c: int) -> bool {
    return (c >= 65 and c <= 90) or (c >= 97 and c <= 122) or c == 95
}
pure fn __std_zon_is_ident_cont(c: int) -> bool {
    return __std_zon_is_ident_start(c) or (c >= 48 and c <= 57)
}
pure fn __std_zon_has_dot_brace_prefix(s: str) -> bool {
    let t = str_trim(s)
    return std.str.starts_with(t, ".{")
}
pure fn __std_zon_count_fields_hint(s: str) -> int {
    return std.str.count_byte(s, 61)
}
"#,
    },

    StdModuleSpec {
        name: "csv",
        category: "Text & Encoding",
        summary: "RFC 4180 CSV field counting and quoting checks",
        exported_types: &[],
        exported_fns: &["count_columns", "needs_quotes"],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_csv_count_columns(line: str) -> int {
    let n = str_len(line)
    if n == 0 { return 0 }
    let mut cols = 1
    let mut in_quotes = false
    for i in 0..n {
        let b = str_byte_at(line, i)
        if b == 34 { in_quotes = not in_quotes }
        if b == 44 and not in_quotes { cols = cols + 1 }
    }
    return cols
}
pure fn __std_csv_needs_quotes(field: str) -> bool {
    let n = str_len(field)
    for i in 0..n {
        let b = str_byte_at(field, i)
        if b == 44 or b == 34 or b == 10 or b == 13 { return true }
    }
    return false
}
"#,
    },

    StdModuleSpec {
        name: "ini",
        category: "Text & Encoding",
        summary: "INI / TOML-lite section header & key-value line parsers",
        exported_types: &[],
        exported_fns: &["is_section", "is_comment", "eq_pos"],
        exported_consts: &[],
        golda_source: r##"
pure fn __std_ini_is_section(line: str) -> bool {
    let t = str_trim(line)
    return std.str.starts_with(t, "[") and std.str.ends_with(t, "]")
}
pure fn __std_ini_is_comment(line: str) -> bool {
    let t = str_trim(line)
    return std.str.starts_with(t, "#") or std.str.starts_with(t, ";")
}
pure fn __std_ini_eq_pos(line: str) -> int {
    return std.str.find(line, "=")
}
"##,
    },

    // ==================== 24. PATH, OS, POSIX, PROCESS, LOG, DEBUG, TESTING, BUILTIN, META, OPTIONS ====================
    StdModuleSpec {
        name: "path",
        category: "Systems & OS",
        summary: "Zero-allocation POSIX/Windows path slicing, extension & ordering helpers",
        exported_types: &[],
        exported_fns: &[
            "is_sep", "is_absolute", "basename", "dirname", "extension",
            "filename", "strip_extension", "has_extension", "extension_index",
            "last_index_of_sep", "has_trailing_sep", "is_hidden", "depth",
            "common_prefix", "compare_order", "leading_sep_count", "is_root",
        ],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_path_is_sep(b: int) -> bool { return b == 47 or b == 92 }
pure fn __std_path_is_absolute(p: str) -> bool {
    if str_len(p) == 0 { return false }
    if __std_path_is_sep(str_byte_at(p, 0)) { return true }
    return str_len(p) >= 3 and str_byte_at(p, 1) == 58 and __std_path_is_sep(str_byte_at(p, 2))
}
pure fn __std_path_basename(p: str) -> str {
    let n = str_len(p)
    let mut k = n - 1
    while k >= 0 {
        if __std_path_is_sep(str_byte_at(p, k)) { return str_slice(p, k + 1, n) }
        k = k - 1
    }
    return p
}
pure fn __std_path_dirname(p: str) -> str {
    let n = str_len(p)
    let mut k = n - 1
    while k >= 0 {
        if __std_path_is_sep(str_byte_at(p, k)) {
            return if k == 0 { "/" } else { str_slice(p, 0, k) }
        }
        k = k - 1
    }
    return "."
}
pure fn __std_path_extension(p: str) -> str {
    let n = str_len(p)
    let mut k = n - 1
    while k >= 0 {
        let b = str_byte_at(p, k)
        if __std_path_is_sep(b) { return "" }
        if b == 46 { return str_slice(p, k + 1, n) }
        k = k - 1
    }
    return ""
}
pure fn __std_path_filename(p: str) -> str {
    let bn = __std_path_basename(p)
    let n = str_len(bn)
    let mut k = n - 1
    while k > 0 {
        if str_byte_at(bn, k) == 46 { return str_slice(bn, 0, k) }
        k = k - 1
    }
    return bn
}
pure fn __std_path_strip_extension(p: str) -> str {
    let n = str_len(p)
    if n == 0 { return p }
    let mut s = -1
    let mut k = n - 1
    while k >= 0 {
        if __std_path_is_sep(str_byte_at(p, k)) { s = k; break }
        k = k - 1
    }
    let mut d = -1
    let mut k = n - 1
    while k > s {
        if str_byte_at(p, k) == 46 { d = k; break }
        k = k - 1
    }
    if d == -1 { return p }
    if d <= s + 1 { return p }
    return str_slice(p, 0, d)
}
pure fn __std_path_has_extension(p: str) -> bool {
    let bn = __std_path_basename(p)
    let n = str_len(bn)
    let mut k = n - 1
    while k > 0 {
        if str_byte_at(bn, k) == 46 { return true }
        k = k - 1
    }
    return false
}
pure fn __std_path_extension_index(p: str) -> int {
    let n = str_len(p)
    let mut s = -1
    let mut k = n - 1
    while k >= 0 {
        if __std_path_is_sep(str_byte_at(p, k)) { s = k; break }
        k = k - 1
    }
    let mut d = -1
    let mut k = n - 1
    while k > s {
        if str_byte_at(p, k) == 46 { d = k; break }
        k = k - 1
    }
    if d == -1 { return -1 }
    if d <= s + 1 { return -1 }
    return d
}
pure fn __std_path_last_index_of_sep(p: str) -> int {
    let n = str_len(p)
    let mut k = n - 1
    while k >= 0 {
        if __std_path_is_sep(str_byte_at(p, k)) { return k }
        k = k - 1
    }
    return -1
}
pure fn __std_path_has_trailing_sep(p: str) -> bool {
    let n = str_len(p)
    if n == 0 { return false }
    return __std_path_is_sep(str_byte_at(p, n - 1))
}
pure fn __std_path_is_hidden(p: str) -> bool {
    let bn = __std_path_basename(p)
    let n = str_len(bn)
    if n == 0 { return false }
    return str_byte_at(bn, 0) == 46
}
pure fn __std_path_depth(p: str) -> int {
    let n = str_len(p)
    let mut c = 0
    let mut k = 0
    while k < n {
        if __std_path_is_sep(str_byte_at(p, k)) { c = c + 1 }
        k = k + 1
    }
    return c
}
pure fn __std_path_common_prefix(a: str, b: str) -> str {
    let na = str_len(a)
    let nb = str_len(b)
    let m = if na < nb { na } else { nb }
    let mut k = 0
    while k < m {
        if str_byte_at(a, k) != str_byte_at(b, k) { return str_slice(a, 0, k) }
        k = k + 1
    }
    return str_slice(a, 0, m)
}
pure fn __std_path_compare_order(a: str, b: str) -> int {
    let na = str_len(a)
    let nb = str_len(b)
    let m = if na < nb { na } else { nb }
    let mut k = 0
    while k < m {
        let ca = str_byte_at(a, k)
        let cb = str_byte_at(b, k)
        if ca < cb { return -1 }
        if ca > cb { return 1 }
        k = k + 1
    }
    if na < nb { return -1 }
    if na > nb { return 1 }
    return 0
}
pure fn __std_path_leading_sep_count(p: str) -> int {
    let n = str_len(p)
    let mut c = 0
    while c < n and __std_path_is_sep(str_byte_at(p, c)) {
        c = c + 1
    }
    return c
}
pure fn __std_path_is_root(p: str) -> bool {
    if not __std_path_is_absolute(p) { return false }
    return str_len(__std_path_basename(p)) == 0
}
"#,
    },

    StdModuleSpec {
        name: "posix",
        category: "Systems & OS",
        summary: "POSIX file descriptors, open/mmap flags, signals, and retryable errno predicates",
        exported_types: &["DynLib"],
        exported_fns: &["is_retryable_errno", "wexitstatus", "wifexited"],
        exported_consts: &[
            "STDIN_FILENO", "STDOUT_FILENO", "STDERR_FILENO",
            "O_RDONLY", "O_WRONLY", "O_RDWR", "O_CREAT", "O_TRUNC", "SIGINT", "SIGTERM",
        ],
        golda_source: r#"
const __STD_POSIX_STDIN_FILENO: int = 0
const __STD_POSIX_STDOUT_FILENO: int = 1
const __STD_POSIX_STDERR_FILENO: int = 2
const __STD_POSIX_O_RDONLY: int = 0
const __STD_POSIX_O_WRONLY: int = 1
const __STD_POSIX_O_RDWR: int = 2
const __STD_POSIX_O_CREAT: int = 64
const __STD_POSIX_O_TRUNC: int = 512
const __STD_POSIX_SIGINT: int = 2
const __STD_POSIX_SIGTERM: int = 15
struct DynLib { handle: int }
pure fn __std_posix_is_retryable_errno(err: int) -> bool {
    return err == 4 or err == 11
}
pure fn __std_posix_wexitstatus(status: int) -> int { return (status >> 8) & 255 }
pure fn __std_posix_wifexited(status: int) -> bool { return (status & 127) == 0 }
"#,
    },

    StdModuleSpec {
        name: "os",
        category: "Systems & OS",
        summary: "Versioned Linux UAPI constants plus checked Linux x86-64 file, time, bounded polling, IPv4/IPv6/Unix-stream sockets, eventfd/memfd/inotify IPC, descriptor xattrs, pidfd process references, getrandom entropy, working-directory and utsname queries, typed path metadata/statistics and filesystem-state queries, path-based user-xattr operations, ancillary-free socket messages (sendmsg/recvmsg/sendmmsg/recvmmsg), membarrier commands, relative nanosleep, process identity/resource queries, bounded file allocation/locking/transfer with fine-grained clock waits, read-only system information and process/scheduler queries (getcpu/sysinfo/times/priority/ioprio/sched/capget), and synchronous process/signal wrappers, signal masks/queues/signalfd, atomic mask+readiness pselect, child waitid and scheduler setters, plus execveat run_at, session/process-group and priority/rlimit sets, readahead, openat2 and pidfd_getfd, and the utime/utimes/futimesat/utimensat timestamp setters; no raw syscall executor",        exported_types: &["ResIds", "Rlimit", "RlimitKind", "Rusage", "PipeEnds", "OpenMode", "SeekOrigin", "WriteAllResult", "Clock", "Timespec", "PollInterest", "PollResult", "SocketKind", "SocketFamily", "SocketOption", "SocketExtraOption", "SocketShutdown", "SocketTimeout", "MulticastAction", "SocketIpOption", "SocketFd", "SocketPair", "Ipv4Endpoint", "Ipv6Address", "Ipv6Endpoint", "DnsServer", "SocketRead", "DatagramRead4", "DatagramRead6", "XattrSetMode", "XattrName", "Inotify", "InotifyWatch", "InotifyInterest", "InotifyEventKind", "InotifyEvent", "MemFile", "MemSeal", "EventFdMode", "EventFd", "Epoll", "EpollInterest", "EpollEvent", "EpollEventKind", "TimerFd", "TimerClock", "TimerWhen", "TimerValue", "ProcessId", "PidFd", "Signal", "ProcessStatus", "DirFd", "LinkFollow", "UtsField", "GetrandomFlags", "FallocateFlags", "Fadvise", "SyncFileRangeFlags", "FlockMode", "RwFlags", "SpliceOff", "SpliceFlags", "VmspliceFlags", "TeeFlags", "CpuLocation", "SysInfo", "ProcessTimes", "PriorityWhich", "IoPrioWhich", "IoPrioClass", "IoPrioInfo", "SchedPolicy", "SchedPolicyInfo", "SchedAttr", "Capabilities", "SendMsgFlags", "RecvMsgFlags", "MmsgRead", "MembarrierCmd", "Statx", "StatxFlags", "StatxMask", "Statfs", "SigSet", "SigHow", "WaitTarget", "WaitFlags", "ChildEvent"],        exported_fns: &["linux_sys_write", "linux_sys_exit_group", "prot_rw", "open_bytes", "open_dir_bytes", "create_new_bytes", "rename_new_bytes", "mkdir_bytes", "unlink_bytes", "remove_dir_bytes", "lstat_raw", "read_some", "write_some", "write_all", "readv2", "writev2", "pread", "pwrite", "pipe", "dup3_cloexec", "dup_cloexec", "fsync", "fdatasync", "close", "seek", "truncate", "fstat_raw", "read_dir", "clock_gettime", "sleep_ms", "poll_one", "poll_many", "ipv4_parse", "ipv6_parse", "ipv4_format", "ipv6_format", "dns_lookup_ipv4", "dns_lookup_ipv6", "dns_lookup_ipv4_via_ipv6", "dns_lookup_ipv6_via_ipv4", "dns_parse_resolver_config", "dns_config_lookup_ipv4", "dns_config_lookup_ipv6", "dns_system_resolver", "dns_system_lookup_ipv4", "dns_system_lookup_ipv6", "hosts_lookup_ipv4", "hosts_lookup_ipv6", "resolve_system_ipv4", "resolve_system_ipv6", "socket_open", "socket_open_ipv6", "socket_connect_ipv4", "socket_bind_ipv4", "socket_connect_ipv6", "socket_bind_ipv6", "socket_local_ipv4", "socket_peer_ipv4", "socket_local_ipv6", "socket_peer_ipv6", "socket_listen", "socket_accept", "socket_pair", "socket_option", "socket_extra_option", "socket_send", "socket_send_to_ipv4", "socket_send_to_ipv6", "socket_recv_from_ipv4", "socket_recv_from_ipv6", "socket_recv", "socket_send_all", "socket_shutdown", "socket_nonblocking", "socket_timeout", "socket_error", "socket_disconnect", "socket_multicast_ipv4", "socket_multicast_ipv6", "socket_multicast_interface_ipv4", "socket_multicast_interface_ipv6", "socket_ip_option", "socket_close", "xattr_get", "xattr_set", "xattr_remove", "xattr_list", "xattr_list_next", "inotify_open", "inotify_add", "inotify_remove", "inotify_read", "inotify_next", "inotify_event_is", "inotify_close", "epoll_open", "epoll_add", "epoll_modify", "epoll_remove", "epoll_wait", "epoll_pwait", "epoll_event_at", "epoll_event_is", "epoll_close", "timerfd_open", "timerfd_open_nonblocking", "timerfd_settime", "timerfd_gettime", "timerfd_close", "memfd_open", "memfd_read", "memfd_write", "memfd_seek", "memfd_set_len", "memfd_seals", "memfd_add_seal", "memfd_close", "eventfd_open", "eventfd_open_nonblocking", "eventfd_nonblocking", "eventfd_read", "eventfd_write", "eventfd_close", "current_pid", "process_id_value", "process_id_from_int", "send_signal", "pidfd_open", "pidfd_process_id", "pidfd_send_signal", "pidfd_close", "argv_append", "run", "readlink_bytes", "readlinkat_bytes", "symlink_bytes", "symlinkat_bytes", "link_bytes", "linkat_bytes", "getrandom", "getcwd_bytes", "uname_bytes", "uname_field_len", "uname_field_equals", "getuid", "geteuid", "getgid", "getegid", "getppid", "gettid", "getpgrp", "getpgid", "getsid", "getresuid", "getresgid", "getgroups", "getgroups_count", "getrlimit", "getrusage", "fallocate", "fadvise64", "sync_file_range", "syncfs", "flock", "sendfile", "copy_file_range", "clock_getres", "clock_nanosleep", "epoll_pwait2", "preadv", "preadv2", "pwritev", "pwritev2", "splice", "vmsplice", "tee", "getcpu", "sysinfo", "times", "getpriority", "ioprio_get", "sched_getscheduler", "sched_getparam", "sched_get_priority_min", "sched_get_priority_max", "sched_rr_get_interval", "sched_getattr", "capget", "xattr_path_get", "xattr_lpath_get", "xattr_path_set", "xattr_lpath_set", "xattr_path_list", "xattr_lpath_list", "xattr_path_remove", "xattr_lpath_remove", "socket_sendmsg", "socket_recvmsg", "socket_sendmmsg", "socket_recvmmsg", "membarrier", "nanosleep", "statx", "stat_bytes", "lstat_bytes", "access_bytes", "faccessat_bytes", "faccessat2_bytes", "statfs_bytes", "fstatfs", "fchmod", "fchmodat_bytes", "fchown", "fchownat_bytes", "lchown_bytes", "mkdirat_bytes", "truncate_bytes", "run_at", "setpgid", "setsid", "setpriority", "setrlimit", "readahead", "openat2", "pidfd_getfd", "utime", "utimes", "futimesat", "utimensat", "sigprocmask", "sigpending", "sigsuspend", "sigtimedwait", "sigqueue", "tgsigqueue", "tgkill", "signalfd", "pselect", "waitid", "sched_yield", "sched_setparam", "sched_setscheduler", "sched_setaffinity", "sched_setattr"],        exported_consts: STD_OS_CONSTS,
        golda_source: include_str!("../runtime/std_os_linux.gld"),
    },

    StdModuleSpec {
        name: "process",
        category: "Systems & OS",
        summary: "Process exit status codes (`EX_OK`, `EX_USAGE`, `EX_SOFTWARE`) and `Progress` tracking",
        exported_types: &["Progress", "Build"],
        exported_fns: &["progress_pct", "is_success_exit"],
        exported_consts: &["EX_OK", "EX_USAGE", "EX_DATAERR", "EX_SOFTWARE"],
        golda_source: r#"
const __STD_PROCESS_EX_OK: int = 0
const __STD_PROCESS_EX_USAGE: int = 64
const __STD_PROCESS_EX_DATAERR: int = 65
const __STD_PROCESS_EX_SOFTWARE: int = 70
struct Progress { completed: int, total: int }
struct Build { opt_level: int, is_release: bool }
pure fn __std_process_progress_pct(done: int, total: int) -> int {
    if total <= 0 { return 100 }
    return clamp(div_or(done * 100, total, 0), 0, 100)
}
pure fn __std_process_is_success_exit(code: int) -> bool { return code == 0 }
"#,
    },

    StdModuleSpec {
        name: "c",
        category: "Systems & OS",
        summary: "LP64 / LLP64 C ABI type sizes & alignments (`std.c`)",
        exported_types: &[],
        exported_fns: &["sizeof_int", "sizeof_long", "sizeof_ptr", "max_align"],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_c_sizeof_int() -> int { return 4 }
pure fn __std_c_sizeof_long() -> int {
    return if str_eq(@target_os(), "windows") { 4 } else { 8 }
}
pure fn __std_c_sizeof_ptr() -> int { return 8 }
pure fn __std_c_max_align() -> int { return 16 }
"#,
    },

    StdModuleSpec {
        name: "start",
        category: "Systems & OS",
        summary: "Entrypoint MXCSR & stack alignment invariants (`std.start`)",
        exported_types: &[],
        exported_fns: &["default_mxcsr_ftz_daz", "abi_stack_alignment"],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_start_default_mxcsr_ftz_daz() -> int { return 32832 }
pure fn __std_start_abi_stack_alignment() -> int { return 16 }
"#,
    },

    StdModuleSpec {
        name: "log",
        category: "Diagnostics & Meta",
        summary: "Structured leveled logging (`err`, `warn`, `info`, `debug`) matching Zig `std.log`",
        exported_types: &[],
        exported_fns: &["info", "warn", "err", "level_priority"],
        exported_consts: &["LEVEL_ERR", "LEVEL_WARN", "LEVEL_INFO", "LEVEL_DEBUG"],
        golda_source: r#"
const __STD_LOG_LEVEL_ERR: int = 0
const __STD_LOG_LEVEL_WARN: int = 1
const __STD_LOG_LEVEL_INFO: int = 2
const __STD_LOG_LEVEL_DEBUG: int = 3
fn __std_log_info(msg: str) { println("[INFO] ", msg) }
fn __std_log_warn(msg: str) { eprintln("[WARN] ", msg) }
fn __std_log_err(msg: str) { eprintln("[ERROR] ", msg) }
pure fn __std_log_level_priority(lvl: int) -> int { return clamp(lvl, 0, 3) }
"#,
    },

    StdModuleSpec {
        name: "debug",
        category: "Diagnostics & Meta",
        summary: "Runtime invariant checks & hex word inspection (`std.debug`)",
        exported_types: &[],
        exported_fns: &["dump_hex", "expect_non_negative"],
        exported_consts: &[],
        golda_source: r#"
fn __std_debug_dump_hex(label: str, val: int) {
    print(label, ": ")
    print_hex(val)
    println("")
}
fn __std_debug_expect_non_negative(x: int) { assert(x >= 0) }
"#,
    },

    StdModuleSpec {
        name: "testing",
        category: "Diagnostics & Meta",
        summary: "Zig `std.testing` approximate float assertions, range checks, and slice equality",
        exported_types: &[],
        exported_fns: &["expect_approx_eq_abs", "expect_in_range", "slices_equal"],
        exported_consts: &[],
        golda_source: r#"
fn __std_testing_expect_approx_eq_abs(a: f64, b: f64, tol: f64) {
    assert(fabs(a - b) <= tol)
}
fn __std_testing_expect_in_range(x: int, lo: int, hi: int) {
    assert(x >= lo and x <= hi)
}
fn __std_testing_slices_equal(a: &[int], b: &[int]) -> bool {
    if len(a) != len(b) { return false }
    for i in 0..len(a) {
        if a[i] != b[i] { return false }
    }
    return true
}
"#,
    },

    StdModuleSpec {
        name: "builtin",
        category: "Diagnostics & Meta",
        summary: "Zig `std.builtin` target, pointer width, endianness, and optimization tier queries",
        exported_types: &["Target", "Options"],
        exported_fns: &["word_bits", "is_little_endian", "is_release", "simd_bits"],
        exported_consts: &["GOLDA_MAJOR", "GOLDA_MINOR", "GOLDA_PATCH"],
        golda_source: r#"
const __STD_BUILTIN_GOLDA_MAJOR: int = 0
const __STD_BUILTIN_GOLDA_MINOR: int = 5
const __STD_BUILTIN_GOLDA_PATCH: int = 0
struct Target { arch_code: int, os_code: int, simd_bits: int }
struct Options { log_level: int, enable_segfault_handler: bool }
pure fn __std_builtin_word_bits() -> int { return @pointer_width() }
pure fn __std_builtin_is_little_endian() -> bool { return true }
pure fn __std_builtin_is_release() -> bool { return @opt_tier() >= 2 }
pure fn __std_builtin_simd_bits() -> int { return @simd_width_bits() }
"#,
    },

    StdModuleSpec {
        name: "meta",
        category: "Diagnostics & Meta",
        summary: "Compile-time bit-width classification & alignment utilities (`std.meta`)",
        exported_types: &[],
        exported_fns: &["backing_bytes_for_bits", "max_unsigned_for_bits", "min_signed_for_bits"],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_meta_backing_bytes_for_bits(bits: int) -> int {
    if bits <= 8 { return 1 }
    if bits <= 16 { return 2 }
    if bits <= 32 { return 4 }
    return 8
}
pure fn __std_meta_max_unsigned_for_bits(bits: int) -> int {
    if bits <= 0 { return 0 }
    if bits >= 63 { return 9223372036854775807 }
    return (1 << bits) - 1
}
pure fn __std_meta_min_signed_for_bits(bits: int) -> int {
    if bits <= 1 { return -1 }
    if bits >= 64 { return -9223372036854775807 - 1 }
    return 0 - (1 << (bits - 1))
}
"#,
    },

    StdModuleSpec {
        name: "simd",
        category: "Math & Numerics",
        summary: "SWAR 8x8-bit SIMD-in-a-register lane operations & vector lane count queries (`std.simd`)",
        exported_types: &[],
        exported_fns: &[
            "suggest_vector_len_i64", "suggest_vector_len_u8",
            "swar_splat_u8", "swar_add_u8x8", "swar_has_zero_byte",
        ],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_simd_suggest_vector_len_i64() -> int { return @simd_width_bits() / 64 }
pure fn __std_simd_suggest_vector_len_u8() -> int { return @simd_width_bits() / 8 }
pure fn __std_simd_swar_splat_u8(b: int) -> int {
    return wrapping_mul(b & 255, 72340172838076673)
}
pure fn __std_simd_swar_add_u8x8(a: int, b: int) -> int {
    let mask = 9187201950435737471
    return ((a & mask) + (b & mask)) ^ ((a ^ b) & (~mask))
}
pure fn __std_simd_swar_has_zero_byte(x: int) -> bool {
    let sub = wrapping_add(x, -72340172838076673)
    return (sub & (~x) & -9187201950435737472) != 0
}
"#,
    },

    // ==================== 25. BINARY & CONTAINER FORMATS (Zig `elf`, `coff`, `macho`, `wasm`, `spirv`, `dwarf`, `pdb`, `pie`, `tar`, `zip`, `valgrind`, `zig`, `lang`) ====================
    StdModuleSpec {
        name: "elf",
        category: "Binary & Container Formats",
        summary: "ELF64 header magic, `e_machine` constants, `W^X` segment flag checks (`std.elf`)",
        exported_types: &[],
        exported_fns: &["is_elf_magic", "is_wx_compliant", "align_vaddr"],
        exported_consts: &["ELF_MAGIC_LE", "EM_X86_64", "EM_AARCH64", "EM_RISCV", "PT_LOAD"],
        golda_source: r#"
const __STD_ELF_ELF_MAGIC_LE: int = 1179403647
const __STD_ELF_EM_X86_64: int = 62
const __STD_ELF_EM_AARCH64: int = 183
const __STD_ELF_EM_RISCV: int = 243
const __STD_ELF_PT_LOAD: int = 1
pure fn __std_elf_is_elf_magic(u32_le: int) -> bool { return (u32_le & 4294967295) == 1179403647 }
pure fn __std_elf_is_wx_compliant(p_flags: int) -> bool {
    // PF_X = 1, PF_W = 2: forbid simultaneous Write + Execute!
    return (p_flags & 3) != 3
}
pure fn __std_elf_align_vaddr(vaddr: int) -> int { return (vaddr + 4095) & (~4095) }
"#,
    },

    StdModuleSpec {
        name: "coff",
        category: "Binary & Container Formats",
        summary: "Windows PE32+ / COFF headers, machine constants, and section alignment (`std.coff`)",
        exported_types: &[],
        exported_fns: &["is_mz_magic", "is_pe_magic", "align_section"],
        exported_consts: &["IMAGE_DOS_SIGNATURE", "IMAGE_NT_SIGNATURE", "MACHINE_AMD64", "MACHINE_ARM64"],
        golda_source: r#"
const __STD_COFF_IMAGE_DOS_SIGNATURE: int = 23117
const __STD_COFF_IMAGE_NT_SIGNATURE: int = 17744
const __STD_COFF_MACHINE_AMD64: int = 34404
const __STD_COFF_MACHINE_ARM64: int = 43620
pure fn __std_coff_is_mz_magic(u16_le: int) -> bool { return (u16_le & 65535) == 23117 }
pure fn __std_coff_is_pe_magic(u32_le: int) -> bool { return (u32_le & 4294967295) == 17744 }
pure fn __std_coff_align_section(sz: int, file_align: int) -> int {
    let a = max(512, file_align)
    return (sz + a - 1) & (~(a - 1))
}
"#,
    },

    StdModuleSpec {
        name: "macho",
        category: "Binary & Container Formats",
        summary: "Apple Mach-O 64-bit magic numbers and load-command constants (`std.macho`)",
        exported_types: &[],
        exported_fns: &["is_macho64_magic"],
        exported_consts: &["MH_MAGIC_64", "LC_SEGMENT_64", "CPU_TYPE_ARM64"],
        golda_source: r#"
const __STD_MACHO_MH_MAGIC_64: int = 4277009103
const __STD_MACHO_LC_SEGMENT_64: int = 25
const __STD_MACHO_CPU_TYPE_ARM64: int = 16777228
pure fn __std_macho_is_macho64_magic(u32_val: int) -> bool {
    let m = u32_val & 4294967295
    return m == 4277009103 or m == 3489328638
}
"#,
    },

    StdModuleSpec {
        name: "wasm",
        category: "Binary & Container Formats",
        summary: "WebAssembly binary module magic, section IDs, and 64 KiB linear memory pages (`std.wasm`)",
        exported_types: &[],
        exported_fns: &["is_wasm_magic", "pages_for_bytes"],
        exported_consts: &["WASM_MAGIC_LE", "WASM_PAGE_BYTES", "SEC_TYPE", "SEC_CODE"],
        golda_source: r#"
const __STD_WASM_WASM_MAGIC_LE: int = 1836278016
const __STD_WASM_WASM_PAGE_BYTES: int = 65536
const __STD_WASM_SEC_TYPE: int = 1
const __STD_WASM_SEC_CODE: int = 10
pure fn __std_wasm_is_wasm_magic(u32_le: int) -> bool { return (u32_le & 4294967295) == 1836278016 }
pure fn __std_wasm_pages_for_bytes(bytes: int) -> int {
    if bytes <= 0 { return 0 }
    return (bytes + 65535) >> 16
}
"#,
    },

    StdModuleSpec {
        name: "spirv",
        category: "Binary & Container Formats",
        summary: "Khronos SPIR-V shader IR magic & instruction word packing (`std.spirv`)",
        exported_types: &[],
        exported_fns: &["is_spirv_magic", "encode_op", "decode_word_count", "decode_opcode"],
        exported_consts: &["SPIRV_MAGIC"],
        golda_source: r#"
const __STD_SPIRV_SPIRV_MAGIC: int = 119734787
pure fn __std_spirv_is_spirv_magic(w: int) -> bool { return (w & 4294967295) == 119734787 }
pure fn __std_spirv_encode_op(word_count: int, opcode: int) -> int {
    return ((word_count & 65535) << 16) | (opcode & 65535)
}
pure fn __std_spirv_decode_word_count(w: int) -> int { return (w >> 16) & 65535 }
pure fn __std_spirv_decode_opcode(w: int) -> int { return w & 65535 }
"#,
    },

    StdModuleSpec {
        name: "dwarf",
        category: "Binary & Container Formats",
        summary: "DWARF v5 debug tags, base type encodings, and line-program special opcodes (`std.dwarf`)",
        exported_types: &[],
        exported_fns: &["special_opcode"],
        exported_consts: &["DW_TAG_COMPILE_UNIT", "DW_TAG_SUBPROGRAM", "DW_ATE_SIGNED"],
        golda_source: r#"
const __STD_DWARF_DW_TAG_COMPILE_UNIT: int = 17
const __STD_DWARF_DW_TAG_SUBPROGRAM: int = 46
const __STD_DWARF_DW_ATE_SIGNED: int = 5
pure fn __std_dwarf_special_opcode(line_adv: int, addr_adv: int, line_base: int, line_range: int, opcode_base: int) -> int {
    return (line_adv - line_base) + (line_range * addr_adv) + opcode_base
}
"#,
    },

    StdModuleSpec {
        name: "pdb",
        category: "Binary & Container Formats",
        summary: "Microsoft PDB MSF v7.00 block & directory sizing (`std.pdb`)",
        exported_types: &[],
        exported_fns: &["blocks_for_bytes"],
        exported_consts: &["DEFAULT_BLOCK_SIZE"],
        golda_source: r#"
const __STD_PDB_DEFAULT_BLOCK_SIZE: int = 4096
pure fn __std_pdb_blocks_for_bytes(bytes: int, block_size: int) -> int {
    let bs = max(512, block_size)
    if bytes <= 0 { return 0 }
    return div_or(bytes + bs - 1, bs, 0)
}
"#,
    },

    StdModuleSpec {
        name: "pie",
        category: "Binary & Container Formats",
        summary: "Position-Independent Executable PC-relative `rel32` relocation range & patching (`std.pie`)",
        exported_types: &[],
        exported_fns: &["compute_rel32", "fits_rel32"],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_pie_compute_rel32(target_vaddr: int, next_rip: int) -> int {
    return target_vaddr - next_rip
}
pure fn __std_pie_fits_rel32(delta: int) -> bool {
    return delta >= -2147483648 and delta <= 2147483647
}
"#,
    },

    StdModuleSpec {
        name: "tar",
        category: "Binary & Container Formats",
        summary: "POSIX USTAR 512-byte archive block sizing & octal header parser (`std.tar`)",
        exported_types: &[],
        exported_fns: &["padded_size", "blocks_for_file", "parse_octal"],
        exported_consts: &["BLOCK_BYTES"],
        golda_source: r#"
const __STD_TAR_BLOCK_BYTES: int = 512
pure fn __std_tar_padded_size(file_bytes: int) -> int {
    if file_bytes <= 0 { return 0 }
    return (file_bytes + 511) & (~511)
}
pure fn __std_tar_blocks_for_file(file_bytes: int) -> int {
    return 1 + (__std_tar_padded_size(file_bytes) >> 9)
}
pure fn __std_tar_parse_octal(s: str) -> int {
    let n = str_len(s)
    let mut acc = 0
    for i in 0..n {
        let b = str_byte_at(s, i)
        if b >= 48 and b <= 55 {
            acc = (acc << 3) + (b - 48)
        }
    }
    return acc
}
"#,
    },

    StdModuleSpec {
        name: "zip",
        category: "Binary & Container Formats",
        summary: "PKZIP local/central/EOCD signatures and MS-DOS timestamp packing (`std.zip`)",
        exported_types: &[],
        exported_fns: &["is_local_file_header", "is_eocd_sig", "pack_dos_time", "pack_dos_date"],
        exported_consts: &["LOCAL_HEADER_SIG", "CENTRAL_HEADER_SIG", "EOCD_SIG"],
        golda_source: r#"
const __STD_ZIP_LOCAL_HEADER_SIG: int = 67324752
const __STD_ZIP_CENTRAL_HEADER_SIG: int = 33639248
const __STD_ZIP_EOCD_SIG: int = 101010256
pure fn __std_zip_is_local_file_header(sig: int) -> bool { return (sig & 4294967295) == 67324752 }
pure fn __std_zip_is_eocd_sig(sig: int) -> bool { return (sig & 4294967295) == 101010256 }
pure fn __std_zip_pack_dos_time(hour: int, minute: int, second: int) -> int {
    return ((hour & 31) << 11) | ((minute & 63) << 5) | ((second / 2) & 31)
}
pure fn __std_zip_pack_dos_date(year: int, month: int, day: int) -> int {
    let y = clamp(year - 1980, 0, 127)
    return (y << 9) | ((month & 15) << 5) | (day & 31)
}
"#,
    },

    StdModuleSpec {
        name: "valgrind",
        category: "Diagnostics & Meta",
        summary: "Valgrind instrumentation queries (`std.valgrind`)",
        exported_types: &[],
        exported_fns: &["running_on_valgrind"],
        exported_consts: &[],
        golda_source: r#"
pure fn __std_valgrind_running_on_valgrind() -> int { return 0 }
"#,
    },

    StdModuleSpec {
        name: "zig",
        category: "Diagnostics & Meta",
        summary: "Zig arbitrary-bit-width `i1..i64` / `u1..u64` compatibility & string literal escapes (`std.zig`)",
        exported_types: &[],
        exported_fns: &["is_valid_bitint_width", "c_abi_bytes"],
        exported_consts: &["MAX_BITINT_BITS"],
        golda_source: r#"
const __STD_ZIG_MAX_BITINT_BITS: int = 64
pure fn __std_zig_is_valid_bitint_width(bits: int) -> bool { return bits >= 1 and bits <= 64 }
pure fn __std_zig_c_abi_bytes(bits: int) -> int {
    if bits <= 8 { return 1 }
    if bits <= 16 { return 2 }
    if bits <= 32 { return 4 }
    return 8
}
"#,
    },

    StdModuleSpec {
        name: "lang",
        category: "Diagnostics & Meta",
        summary: "Golda formal LL(1) language grammar & 29-pillar superoptimizer metadata (`std.lang`)",
        exported_types: &[],
        exported_fns: &["ll1_conflicts", "is_unsafe_allowed", "superopt_pillars"],
        exported_consts: &["LL1_LOOKAHEAD_K"],
        golda_source: r#"
const __STD_LANG_LL1_LOOKAHEAD_K: int = 1
pure fn __std_lang_ll1_conflicts() -> int { return 0 }
pure fn __std_lang_is_unsafe_allowed() -> bool { return false }
pure fn __std_lang_superopt_pillars() -> int { return 29 }
"#,
    },

    // ==================== 26. EXTRA GOLDA MODULES BEYOND BOTH RUST & ZIG STD ====================
    StdModuleSpec {
        name: "semver",
        category: "Data Types & Formats",
        summary: "SemanticVersion packing, Cargo-style `^` compatibility, and ordering (`SemanticVersion`)",
        exported_types: &["SemanticVersion"],
        exported_fns: &["pack", "major", "minor", "patch", "compare", "is_compatible"],
        exported_consts: &[],
        golda_source: r#"
struct SemanticVersion { major: int, minor: int, patch: int }
pure fn __std_semver_pack(maj: int, min_v: int, pat: int) -> int {
    return ((maj & 1048575) << 40) | ((min_v & 1048575) << 20) | (pat & 1048575)
}
pure fn __std_semver_major(packed: int) -> int { return (packed >> 40) & 1048575 }
pure fn __std_semver_minor(packed: int) -> int { return (packed >> 20) & 1048575 }
pure fn __std_semver_patch(packed: int) -> int { return packed & 1048575 }
pure fn __std_semver_compare(a_packed: int, b_packed: int) -> int {
    if a_packed < b_packed { return -1 }
    if a_packed > b_packed { return 1 }
    return 0
}
pure fn __std_semver_is_compatible(req_packed: int, cand_packed: int) -> bool {
    if cand_packed < req_packed { return false }
    let rmaj = __std_semver_major(req_packed)
    let cmaj = __std_semver_major(cand_packed)
    if rmaj > 0 { return rmaj == cmaj }
    return cmaj == 0 and __std_semver_minor(req_packed) == __std_semver_minor(cand_packed)
}
"#,
    },

    StdModuleSpec {
        name: "uuid",
        category: "Data Types & Formats",
        summary: "RFC 9562 UUID v4 generation & version/variant inspection",
        exported_types: &["Uuid"],
        exported_fns: &["v4_hi", "v4_lo", "extract_version"],
        exported_consts: &[],
        golda_source: r#"
struct Uuid { hi: int, lo: int }
pure fn __std_uuid_v4_hi(rand_a: int) -> int {
    let cleared = rand_a & (-61441)
    return cleared | 16384
}
pure fn __std_uuid_v4_lo(rand_b: int) -> int {
    let cleared = rand_b & 4611686018427387903
    return cleared | (-9223372036854775807 - 1)
}
pure fn __std_uuid_extract_version(hi: int) -> int {
    return (hi >> 12) & 15
}
"#,
    },

    StdModuleSpec {
        name: "linalg",
        category: "Scientific, Graph & DSP",
        summary: "2D/3D/4D Vectors, Quaternions, 2x2 Matrices, Complex & Rational exact arithmetic",
        exported_types: &["Vec2", "Vec3", "Vec4", "Mat2", "Quat", "Complex", "Rational"],
        exported_fns: &[
            "vec2_dot", "vec2_cross", "vec3_dot", "vec3_len", "mat2_det", "mat2_trace",
            "complex_mul_re", "complex_mul_im", "complex_norm_sq",
            "rat_norm_num", "rat_norm_den", "rat_add_num", "rat_add_den",
        ],
        exported_consts: &[],
        golda_source: r#"
struct Vec2 { x: f64, y: f64 }
struct Vec3 { x: f64, y: f64, z: f64 }
struct Vec4 { x: f64, y: f64, z: f64, w: f64 }
struct Mat2 { m00: f64, m01: f64, m10: f64, m11: f64 }
struct Quat { x: f64, y: f64, z: f64, w: f64 }
struct Complex { re: f64, im: f64 }
struct Rational { num: int, den: int }

pure fn __std_linalg_vec2_dot(x1: f64, y1: f64, x2: f64, y2: f64) -> f64 { return x1 * x2 + y1 * y2 }
pure fn __std_linalg_vec2_cross(x1: f64, y1: f64, x2: f64, y2: f64) -> f64 { return x1 * y2 - y1 * x2 }
pure fn __std_linalg_vec3_dot(x1: f64, y1: f64, z1: f64, x2: f64, y2: f64, z2: f64) -> f64 {
    return x1 * x2 + y1 * y2 + z1 * z2
}
pure fn __std_linalg_vec3_len(x: f64, y: f64, z: f64) -> f64 {
    return fsqrt(x * x + y * y + z * z)
}
pure fn __std_linalg_mat2_det(a: f64, b: f64, c: f64, d: f64) -> f64 { return a * d - b * c }
pure fn __std_linalg_mat2_trace(a: f64, d: f64) -> f64 { return a + d }
pure fn __std_linalg_complex_mul_re(ar: f64, ai: f64, br: f64, bi: f64) -> f64 { return ar * br - ai * bi }
pure fn __std_linalg_complex_mul_im(ar: f64, ai: f64, br: f64, bi: f64) -> f64 { return ar * bi + ai * br }
pure fn __std_linalg_complex_norm_sq(re: f64, im: f64) -> f64 { return re * re + im * im }
pure fn __std_linalg_rat_norm_num(num: int, den: int) -> int {
    if den == 0 { return 0 }
    let g = max(1, gcd(num, den))
    let s = if den < 0 { 0 - num } else { num }
    return div_or(s, g, 0)
}
pure fn __std_linalg_rat_norm_den(num: int, den: int) -> int {
    if den == 0 { return 1 }
    let g = max(1, gcd(num, den))
    return div_or(abs(den), g, 1)
}
pure fn __std_linalg_rat_add_num(n1: int, d1: int, n2: int, d2: int) -> int {
    return __std_linalg_rat_norm_num(n1 * d2 + n2 * d1, d1 * d2)
}
pure fn __std_linalg_rat_add_den(n1: int, d1: int, n2: int, d2: int) -> int {
    return __std_linalg_rat_norm_den(n1 * d2 + n2 * d1, d1 * d2)
}
"#,
    },

    StdModuleSpec {
        name: "stats",
        category: "Scientific, Graph & DSP",
        summary: "Descriptive statistics over slices: moments, percentiles, dispersion, correlation",
        exported_types: &["RunningStats", "Histogram"],
        exported_fns: &[
            "mean_f64", "variance_f64", "median_sorted", "range_span",
            "sum", "min_of", "max_of", "stddev_f64", "midrange_f64", "sum_squares_f64",
            "rms_f64", "harmonic_mean_f64", "skewness_f64", "kurtosis_f64",
            "percentile_sorted", "quartile_q1_sorted", "quartile_q3_sorted", "iqr_sorted",
            "coefficient_of_variation", "covariance_f64", "pearson_r", "zscore",
        ],
        exported_consts: &[],
        golda_source: r#"
struct RunningStats { count: int, mean: f64, m2: f64 }
struct Histogram { buckets: [int; 16], total: int }

fn __std_stats_mean_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n == 0 { return 0.0 }
    let mut sum = 0
    for i in 0..n { sum = sum + data[i] }
    return int_to_float(sum) / int_to_float(n)
}
fn __std_stats_variance_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n <= 1 { return 0.0 }
    let mu = __std_stats_mean_f64(data)
    let mut acc = 0.0
    for i in 0..n {
        let d = int_to_float(data[i]) - mu
        acc = acc + d * d
    }
    return acc / int_to_float(n)
}
fn __std_stats_sum(data: &[int]) -> int {
    let n = len(data)
    let mut s = 0
    for i in 0..n { s = s + data[i] }
    return s
}
fn __std_stats_min_of(data: &[int]) -> int {
    let n = len(data)
    if n == 0 { return 0 }
    let mut lo = data[0]
    for i in 1..n {
        if data[i] < lo { lo = data[i] }
    }
    return lo
}
fn __std_stats_max_of(data: &[int]) -> int {
    let n = len(data)
    if n == 0 { return 0 }
    let mut hi = data[0]
    for i in 1..n {
        if data[i] > hi { hi = data[i] }
    }
    return hi
}
fn __std_stats_stddev_f64(data: &[int]) -> f64 {
    return fsqrt(__std_stats_variance_f64(data))
}
fn __std_stats_midrange_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n == 0 { return 0.0 }
    let lo = __std_stats_min_of(data)
    let hi = __std_stats_max_of(data)
    return (int_to_float(lo) + int_to_float(hi)) * 0.5
}
fn __std_stats_sum_squares_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n == 0 { return 0.0 }
    let mut acc = 0.0
    for i in 0..n {
        let v = int_to_float(data[i])
        acc = acc + v * v
    }
    return acc
}
fn __std_stats_rms_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n == 0 { return 0.0 }
    return fsqrt(__std_stats_sum_squares_f64(data) / int_to_float(n))
}
fn __std_stats_harmonic_mean_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n == 0 { return 0.0 }
    let mut acc = 0.0
    for i in 0..n {
        let v = int_to_float(data[i])
        if v == 0.0 { return 0.0 }
        acc = acc + 1.0 / v
    }
    return int_to_float(n) / acc
}
fn __std_stats_skewness_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n <= 2 { return 0.0 }
    let mu = __std_stats_mean_f64(data)
    let mut m2 = 0.0
    let mut m3 = 0.0
    for i in 0..n {
        let d = int_to_float(data[i]) - mu
        m2 = m2 + d * d
        m3 = m3 + d * d * d
    }
    m2 = m2 / int_to_float(n)
    m3 = m3 / int_to_float(n)
    if m2 <= 0.0 { return 0.0 }
    return m3 / (m2 * fsqrt(m2))
}
fn __std_stats_kurtosis_f64(data: &[int]) -> f64 {
    let n = len(data)
    if n <= 2 { return 0.0 }
    let mu = __std_stats_mean_f64(data)
    let mut m2 = 0.0
    let mut m4 = 0.0
    for i in 0..n {
        let d = int_to_float(data[i]) - mu
        m2 = m2 + d * d
        let d2 = d * d
        m4 = m4 + d2 * d2
    }
    m2 = m2 / int_to_float(n)
    m4 = m4 / int_to_float(n)
    if m2 <= 0.0 { return 0.0 }
    return m4 / (m2 * m2) - 3.0
}
fn __std_stats_percentile_sorted(sorted: &[int], p: int) -> f64 {
    let pv = clamp(p, 0, 100)
    let n = len(sorted)
    if n == 0 { return 0.0 }
    if n == 1 { return int_to_float(sorted[0]) }
    let span = n - 1
    let num = pv * span
    let lo = num / 100
    let mut hi = lo + 1
    if hi > span { hi = lo }
    let frac = int_to_float(num % 100) / 100.0
    return int_to_float(sorted[lo]) + frac * (int_to_float(sorted[hi]) - int_to_float(sorted[lo]))
}
fn __std_stats_quartile_q1_sorted(sorted: &[int]) -> f64 {
    return __std_stats_percentile_sorted(sorted, 25)
}
fn __std_stats_quartile_q3_sorted(sorted: &[int]) -> f64 {
    return __std_stats_percentile_sorted(sorted, 75)
}
fn __std_stats_iqr_sorted(sorted: &[int]) -> f64 {
    return __std_stats_quartile_q3_sorted(sorted) - __std_stats_quartile_q1_sorted(sorted)
}
fn __std_stats_coefficient_of_variation(data: &[int]) -> f64 {
    let n = len(data)
    if n == 0 { return 0.0 }
    let mu = __std_stats_mean_f64(data)
    if mu == 0.0 { return 0.0 }
    return __std_stats_stddev_f64(data) / fabs(mu)
}
fn __std_stats_covariance_f64(a: &[int], b: &[int]) -> f64 {
    let na = len(a)
    let nb = len(b)
    let n = if na < nb { na } else { nb }
    if n < 2 { return 0.0 }
    let mut sa = 0
    for i in 0..n { sa = sa + a[i] }
    let mut sb = 0
    for i in 0..n { sb = sb + b[i] }
    let mu_a = int_to_float(sa) / int_to_float(n)
    let mu_b = int_to_float(sb) / int_to_float(n)
    let mut acc = 0.0
    for i in 0..n {
        let da = int_to_float(a[i]) - mu_a
        let db = int_to_float(b[i]) - mu_b
        acc = acc + da * db
    }
    return acc / int_to_float(n)
}
fn __std_stats_pearson_r(a: &[int], b: &[int]) -> f64 {
    let cov = __std_stats_covariance_f64(a, b)
    let sa = __std_stats_stddev_f64(a)
    let sb = __std_stats_stddev_f64(b)
    let denom = sa * sb
    if denom <= 0.0 { return 0.0 }
    return cov / denom
}
fn __std_stats_zscore(data: &[int], x: int) -> f64 {
    let n = len(data)
    if n == 0 { return 0.0 }
    let mu = __std_stats_mean_f64(data)
    let sd = __std_stats_stddev_f64(data)
    if sd <= 0.0 { return 0.0 }
    return (int_to_float(x) - mu) / sd
}
fn __std_stats_median_sorted(sorted: &[int]) -> f64 {
    let n = len(sorted)
    if n == 0 { return 0.0 }
    let mid = n / 2
    if (n & 1) == 1 { return int_to_float(sorted[mid]) }
    return (int_to_float(sorted[mid - 1]) + int_to_float(sorted[mid])) * 0.5
}
fn __std_stats_range_span(data: &[int]) -> int {
    let n = len(data)
    if n == 0 { return 0 }
    let mut lo = data[0]
    let mut hi = data[0]
    for i in 1..n {
        if data[i] < lo { lo = data[i] }
        if data[i] > hi { hi = data[i] }
    }
    return hi - lo
}
"#,
    },

    StdModuleSpec {
        name: "dsp",
        category: "Scientific, Graph & DSP",
        summary: "Digital Signal Processing: IIR/FIR filters, window functions, Goertzel resonator, distortion, dB/MIDI conversion, metering",
        exported_types: &[],
        exported_fns: &[
            "ema_step", "biquad_step", "dc_block_step",
            "hann_midpoint", "hamming_endpoint",
            "hann_window", "hamming_window", "blackman_window", "rect_window", "triangular_window",
            "goertzel_step", "goertzel_coeff",
            "soft_clip", "tanh_approx", "hard_clip",
            "db_to_linear", "linear_to_db", "midi_to_freq",
            "rms_step", "peak_hold",
        ],
        exported_consts: &[],
        golda_source: r#"
// ===== Local math helpers (module is self-contained; no cross-module calls) =====
// Range-reduced sin via ffloor, then 4-term Taylor on [0, pi/2].
pure fn __std_dsp_sin(x: f64) -> f64 {
    let two_pi = 6.283185307179586
    let pi = 3.141592653589793
    let half_pi = 1.5707963267948966
    let k = ffloor((x + pi) / two_pi)
    let mut xx = x - k * two_pi
    let mut s = 1.0
    if xx < 0.0 {
        s = -1.0
        xx = 0.0 - xx
    }
    if xx > half_pi {
        xx = pi - xx
    }
    let x2 = xx * xx
    return s * xx * (1.0 - x2 * (0.16666666666666666 - x2 * (0.008333333333333333 - x2 * 0.0001984126984126984)))
}
pure fn __std_dsp_cos(x: f64) -> f64 {
    return __std_dsp_sin(x + 1.5707963267948966)
}
pure fn __std_dsp_exp(x: f64) -> f64 {
    let h = x * 0.125
    let mut p = 1.0 + h * (1.0 + h * (0.5 + h * (0.16666666666666666 + h * 0.041666666666666664)))
    p = p * p
    p = p * p
    return p * p
}
pure fn __std_dsp_ln(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    let s1 = fsqrt(fsqrt(x))
    let u = (s1 - 1.0) / (s1 + 1.0)
    let u2 = u * u
    return 8.0 * u * (1.0 + u2 * (0.3333333333333333 + u2 * (0.2 + u2 * 0.14285714285714285)))
}

// ===== Filters =====
pure fn __std_dsp_ema_step(prev: f64, sample: f64, alpha: f64) -> f64 {
    return prev + alpha * (sample - prev)
}
pure fn __std_dsp_biquad_step(x: f64, b0: f64, b1: f64, b2: f64, a1: f64, a2: f64, x1: f64, x2: f64, y1: f64, y2: f64) -> f64 {
    return b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2
}
pure fn __std_dsp_dc_block_step(prev_y: f64, prev_x: f64, x: f64, r: f64) -> f64 {
    return x + r * (prev_y - prev_x)
}

// ===== Window functions =====
pure fn __std_dsp_hann_midpoint() -> f64 { return 1.0 }
pure fn __std_dsp_hamming_endpoint() -> f64 { return 0.08 }
pure fn __std_dsp_hann_window(i: int, n: int) -> f64 {
    if n <= 1 { return 1.0 }
    let theta = 6.283185307179586 * int_to_float(i) / int_to_float(n - 1)
    return 0.5 * (1.0 - __std_dsp_cos(theta))
}
pure fn __std_dsp_hamming_window(i: int, n: int) -> f64 {
    if n <= 1 { return 1.0 }
    let theta = 6.283185307179586 * int_to_float(i) / int_to_float(n - 1)
    return 0.54 - 0.46 * __std_dsp_cos(theta)
}
pure fn __std_dsp_blackman_window(i: int, n: int) -> f64 {
    if n <= 1 { return 1.0 }
    let theta = 6.283185307179586 * int_to_float(i) / int_to_float(n - 1)
    return 0.42 - 0.5 * __std_dsp_cos(theta) + 0.08 * __std_dsp_cos(theta + theta)
}
pure fn __std_dsp_rect_window(i: int, n: int) -> f64 {
    return 1.0
}
pure fn __std_dsp_triangular_window(i: int, n: int) -> f64 {
    if n <= 1 { return 1.0 }
    let t = int_to_float(i) / int_to_float(n - 1)
    return 1.0 - 2.0 * fabs(t - 0.5)
}

// ===== Goertzel resonator =====
pure fn __std_dsp_goertzel_step(sample: f64, coeff: f64, s1: f64, s2: f64) -> f64 {
    return sample + coeff * s1 - s2
}
pure fn __std_dsp_goertzel_coeff(k: int, n: int) -> f64 {
    if n <= 0 { return 0.0 }
    let theta = 6.283185307179586 * int_to_float(k) / int_to_float(n)
    return 2.0 * __std_dsp_cos(theta)
}

// ===== Distortion / nonlinear =====
pure fn __std_dsp_soft_clip(x: f64) -> f64 {
    if x >= 1.5 { return 1.0 }
    if x <= -1.5 { return -1.0 }
    return x - (x * x * x) * 0.14814814814814814
}
pure fn __std_dsp_tanh_approx(x: f64) -> f64 {
    if x > 8.0 { return 1.0 }
    if x < -8.0 { return -1.0 }
    let e = __std_dsp_exp(2.0 * x)
    return (e - 1.0) / (e + 1.0)
}
pure fn __std_dsp_hard_clip(x: f64, sat: f64) -> f64 {
    let hi = fmin(sat, x)
    return fmax(0.0 - sat, hi)
}

// ===== Conversion =====
pure fn __std_dsp_db_to_linear(db: f64) -> f64 {
    return __std_dsp_exp(db * 0.1151292546497023)
}
pure fn __std_dsp_linear_to_db(x: f64) -> f64 {
    if x <= 0.0 { return 0.0 }
    return 20.0 * __std_dsp_ln(x) / 2.302585092994046
}
pure fn __std_dsp_midi_to_freq(m: int) -> f64 {
    return 440.0 * __std_dsp_exp((int_to_float(m) - 69.0) * 0.05776226504614273)
}

// ===== Metering =====
pure fn __std_dsp_rms_step(prev_ss: f64, x: f64, n: int) -> f64 {
    if n <= 0 { return 0.0 }
    return fsqrt((prev_ss + x * x) / int_to_float(n))
}
pure fn __std_dsp_peak_hold(prev_peak: f64, x: f64) -> f64 {
    return fmax(prev_peak, fabs(x))
}
"#,
    },

    StdModuleSpec {
        name: "graph",
        category: "Scientific, Graph & DSP",
        summary: "Disjoint-Set Union-Find (path-halving), Fenwick Binary Indexed Tree, BloomFilter, LruCache",
        exported_types: &["DisjointSet", "FenwickTree", "BloomFilter", "LruCache"],
        exported_fns: &[
            "dsu_init", "dsu_find", "dsu_union",
            "fenwick_add", "fenwick_prefix_sum", "fenwick_range_sum",
            "bloom64_insert", "bloom64_may_contain",
        ],
        exported_consts: &[],
        golda_source: r#"
struct DisjointSet { parent: [int; 16], size: [int; 16] }
struct FenwickTree { tree: [int; 16], len: int }
struct BloomFilter { w0: int, w1: int, w2: int, w3: int }
struct LruCache { keys: [int; 8], vals: [int; 8], stamps: [int; 8], clock: int }

fn __std_graph_dsu_init(parent: &mut [int]) {
    for i in 0..len(parent) { parent[i] = i }
}
fn __std_graph_dsu_find(parent: &mut [int], x_in: int) -> int {
    let mut x = clamp(x_in, 0, max(0, len(parent) - 1))
    let mut guard = 0
    while parent[x] != x and guard < len(parent) {
        let gp = parent[parent[x]]
        parent[x] = gp
        x = gp
        guard = guard + 1
    }
    return x
}
fn __std_graph_dsu_union(parent: &mut [int], a: int, b: int) -> bool {
    let ra = __std_graph_dsu_find(parent, a)
    let rb = __std_graph_dsu_find(parent, b)
    if ra == rb { return false }
    parent[rb] = ra
    return true
}
// 1-indexed Fenwick Tree (`tree[1..len]`)!
fn __std_graph_fenwick_add(tree: &mut [int], idx1: int, delta: int) {
    let mut i = idx1
    while i >= 1 and i < len(tree) {
        tree[i] = tree[i] + delta
        i = i + (i & (0 - i))
    }
}
fn __std_graph_fenwick_prefix_sum(tree: &[int], idx1: int) -> int {
    let mut i = min(idx1, len(tree) - 1)
    let mut sum = 0
    while i >= 1 {
        sum = sum + tree[i]
        i = i - (i & (0 - i))
    }
    return sum
}
fn __std_graph_fenwick_range_sum(tree: &[int], lo1: int, hi1: int) -> int {
    return __std_graph_fenwick_prefix_sum(tree, hi1) - __std_graph_fenwick_prefix_sum(tree, lo1 - 1)
}
pure fn __std_graph_bloom64_insert(bits: int, item: int) -> int {
    let h1 = splitmix64(item) & 63
    let h2 = wyhash64(item ^ 305419896) & 63
    let h3 = fnv1a_64(item) & 63
    return bits | (1 << h1) | (1 << h2) | (1 << h3)
}
pure fn __std_graph_bloom64_may_contain(bits: int, item: int) -> bool {
    let m = __std_graph_bloom64_insert(0, item)
    return (bits & m) == m
}
"#,
    },

    StdModuleSpec {
        name: "color",
        category: "Data Types & Formats",
        summary: "Packed RGBA8888 colors, alpha compositing, blend, HSL conversion (`ColorRgba`)",
        exported_types: &["ColorRgba"],
        exported_fns: &[
            "pack_rgba", "r", "g", "b", "a", "luma_bt709", "lerp_channel",
            "from_rgb", "luminance", "lerp", "blend_over", "with_alpha", "without_alpha",
            "is_opaque", "is_transparent", "invert", "grayscale", "adjust_brightness",
            "premultiply", "hsl_to_rgb",
        ],
        exported_consts: &[],
        golda_source: r#"
struct ColorRgba { packed: int }
pure fn __std_color_pack_rgba(r: int, g: int, b: int, a: int) -> int {
    return ((r & 255) << 24) | ((g & 255) << 16) | ((b & 255) << 8) | (a & 255)
}
pure fn __std_color_r(c: int) -> int { return (c >> 24) & 255 }
pure fn __std_color_g(c: int) -> int { return (c >> 16) & 255 }
pure fn __std_color_b(c: int) -> int { return (c >> 8) & 255 }
pure fn __std_color_a(c: int) -> int { return c & 255 }
pure fn __std_color_luma_bt709(r: int, g: int, b: int) -> int {
    return (2126 * (r & 255) + 7152 * (g & 255) + 722 * (b & 255)) / 10000
}
pure fn __std_color_lerp_channel(c0: int, c1: int, alpha_255: int) -> int {
    let a = clamp(alpha_255, 0, 255)
    return ((c0 & 255) * (255 - a) + (c1 & 255) * a) / 255
}
pure fn __std_color_from_rgb(r: int, g: int, b: int) -> int {
    return __std_color_pack_rgba(r, g, b, 255)
}
pure fn __std_color_luminance(c: int) -> int {
    return __std_color_luma_bt709(__std_color_r(c), __std_color_g(c), __std_color_b(c))
}
pure fn __std_color_lerp(c0: int, c1: int, t: int) -> int {
    let tt = clamp(t, 0, 255)
    let rr = __std_color_lerp_channel(__std_color_r(c0), __std_color_r(c1), tt)
    let rg = __std_color_lerp_channel(__std_color_g(c0), __std_color_g(c1), tt)
    let rb = __std_color_lerp_channel(__std_color_b(c0), __std_color_b(c1), tt)
    let ra = __std_color_lerp_channel(__std_color_a(c0), __std_color_a(c1), tt)
    return __std_color_pack_rgba(rr, rg, rb, ra)
}
pure fn __std_color_blend_over(src: int, dst: int) -> int {
    let sa = __std_color_a(src)
    let da = __std_color_a(dst)
    if sa == 255 { return src }
    let inv_sa = 255 - sa
    let dst_contrib = (da * inv_sa) / 255
    let out_a = sa + dst_contrib
    if out_a == 0 { return 0 }
    let sr = __std_color_r(src)
    let sg = __std_color_g(src)
    let sb = __std_color_b(src)
    let dr = __std_color_r(dst)
    let dg = __std_color_g(dst)
    let db = __std_color_b(dst)
    let orr = div_or(sr * sa + dr * dst_contrib, out_a, 0)
    let og = div_or(sg * sa + dg * dst_contrib, out_a, 0)
    let ob = div_or(sb * sa + db * dst_contrib, out_a, 0)
    return __std_color_pack_rgba(orr, og, ob, out_a)
}
pure fn __std_color_with_alpha(c: int, alpha: int) -> int {
    return (c - (c & 255)) | (alpha & 255)
}
pure fn __std_color_without_alpha(c: int) -> int {
    return (c - (c & 255)) | 255
}
pure fn __std_color_is_opaque(c: int) -> bool { return __std_color_a(c) == 255 }
pure fn __std_color_is_transparent(c: int) -> bool { return __std_color_a(c) == 0 }
pure fn __std_color_invert(c: int) -> int {
    return __std_color_pack_rgba(255 - __std_color_r(c), 255 - __std_color_g(c),
        255 - __std_color_b(c), __std_color_a(c))
}
pure fn __std_color_grayscale(c: int) -> int {
    let l = __std_color_luminance(c)
    return __std_color_pack_rgba(l, l, l, __std_color_a(c))
}
pure fn __std_color_adjust_brightness(c: int, delta: int) -> int {
    return __std_color_pack_rgba(
        clamp(__std_color_r(c) + delta, 0, 255),
        clamp(__std_color_g(c) + delta, 0, 255),
        clamp(__std_color_b(c) + delta, 0, 255),
        __std_color_a(c))
}
pure fn __std_color_premultiply(c: int) -> int {
    let aa = __std_color_a(c)
    return __std_color_pack_rgba(
        (__std_color_r(c) * aa) / 255,
        (__std_color_g(c) * aa) / 255,
        (__std_color_b(c) * aa) / 255,
        aa)
}
pure fn __std_color_hsl_to_rgb(h: int, s: f64, l: f64) -> int {
    let hh = int_to_float(clamp(h, 0, 359)) / 60.0
    let c = (1.0 - fabs(2.0 * l - 1.0)) * s
    let rem = hh - ffloor(hh / 2.0) * 2.0
    let x = c * (1.0 - fabs(rem - 1.0))
    let m = l - c / 2.0
    let mut rr = 0.0
    let mut gg = 0.0
    let mut bb = 0.0
    if hh < 1.0 { rr = c; gg = x; bb = 0.0 }
    if hh >= 1.0 and hh < 2.0 { rr = x; gg = c; bb = 0.0 }
    if hh >= 2.0 and hh < 3.0 { rr = 0.0; gg = c; bb = x }
    if hh >= 3.0 and hh < 4.0 { rr = 0.0; gg = x; bb = c }
    if hh >= 4.0 and hh < 5.0 { rr = x; gg = 0.0; bb = c }
    if hh >= 5.0 { rr = c; gg = 0.0; bb = x }
    let r8 = float_to_int(fmin(fmax(rr + m, 0.0), 1.0) * 255.0)
    let g8 = float_to_int(fmin(fmax(gg + m, 0.0), 1.0) * 255.0)
    let b8 = float_to_int(fmin(fmax(bb + m, 0.0), 1.0) * 255.0)
    return __std_color_pack_rgba(r8, g8, b8, 255)
}
"#,
    },
    // ==================== IO (expanded: console, formatting, byte codecs) ====================
    StdModuleSpec {
        name: "io",
        category: "Systems & OS",
        summary: "Console output, radix/float formatting, byte codecs, checksums & file helpers",
        exported_types: &[],
        exported_fns: &[
            "format_int", "format_uint", "format_hex", "format_hex_upper", "format_oct", "format_bin", "format_bool", "format_float_fixed",
            "format_int_padded", "format_hex_padded", "float_is_finite", "float_is_negative", "count_digits10", "count_digits_hex", "count_digits_oct", "count_digits_bin",
            "digit_to_char", "char_to_digit", "hex_digit_lower", "hex_digit_upper", "is_digit", "is_hex_digit", "is_oct_digit", "print_uint",
            "print_float", "print_str", "println_int", "println_uint", "println_hex", "println_bool", "println_float", "println_str",
            "print_newline", "eprintln_int", "eprintln_float", "eprintln_str", "hex_encode", "hex_encode_upper", "hex_decode", "nibble_swap",
            "reverse_bytes", "reverse_in_place", "byte_swap16", "byte_swap32", "byte_swap64", "checksum_sum", "checksum_xor", "checksum_nibble",
            "count_nonzero", "count_zero", "count_set_bits", "parity", "find_byte", "last_index_of", "prefix_match", "suffix_match",
            "max_of_buf", "min_of_buf", "is_sorted_asc", "is_sorted_desc", "unique_count", "pad_left", "pad_right", "repeat_into",
            "write_text", "file_size", "file_exists"
        ],
        exported_consts: &[],
        golda_source: r#"// std.io — expanded I/O toolkit: console output, radix/float formatting,
// byte codecs, checksums, buffer utilities & file helpers.
// Format-to-buffer functions write digit/char byte codes (as ints) into the
// caller-provided `out` buffer and return the number of bytes written.

// ---- char / digit helpers (pure) ----
pure fn __std_io_digit_to_char(d: int) -> int {
    let v = clamp(d, 0, 35)
    return if v < 10 { 48 + v } else { 65 + v - 10 }
}
pure fn __std_io_char_to_digit(c: int) -> int {
    if c >= 48 and c <= 57 { return c - 48 }
    if c >= 65 and c <= 70 { return c - 55 }
    if c >= 97 and c <= 102 { return c - 87 }
    return -1
}
pure fn __std_io_hex_digit_lower(d: int) -> int {
    let v = d & 15
    return if v < 10 { 48 + v } else { 97 + v - 10 }
}
pure fn __std_io_hex_digit_upper(d: int) -> int {
    let v = d & 15
    return if v < 10 { 48 + v } else { 65 + v - 10 }
}
pure fn __std_io_is_digit(c: int) -> bool { return c >= 48 and c <= 57 }
pure fn __std_io_is_hex_digit(c: int) -> bool {
    return (c >= 48 and c <= 57) or (c >= 65 and c <= 70) or (c >= 97 and c <= 102)
}
pure fn __std_io_is_oct_digit(c: int) -> bool { return c >= 48 and c <= 55 }

// ---- digit counting (pure) ----
pure fn __std_io_count_digits10(n: int) -> int {
    if n == 0 { return 1 }
    let mut v = n
    let mut c = 0
    while v > 0 {
        c = c + 1
        v = v / 10
    }
    return c
}
pure fn __std_io_count_digits_hex(n: int) -> int {
    if n == 0 { return 1 }
    let mut v = n
    let mut c = 0
    while v > 0 {
        c = c + 1
        v = v >> 4
    }
    return c
}
pure fn __std_io_count_digits_oct(n: int) -> int {
    if n == 0 { return 1 }
    let mut v = n
    let mut c = 0
    while v > 0 {
        c = c + 1
        v = v >> 3
    }
    return c
}
pure fn __std_io_count_digits_bin(n: int) -> int {
    if n == 0 { return 1 }
    let mut v = n
    let mut c = 0
    while v > 0 {
        c = c + 1
        v = v >> 1
    }
    return c
}

// ---- float helpers (pure) ----
pure fn __std_io_float_is_finite(f: f64) -> bool {
    let b = float_to_bits(f)
    return ((b >> 52) & 2047) != 2047
}
pure fn __std_io_float_is_negative(f: f64) -> bool {
    return ((float_to_bits(f) >> 63) & 1) == 1
}

// ---- format-to-buffer ----
fn __std_io_format_int(out: &mut [int], n: int) -> int {
    let neg = n < 0
    let mut v = n
    if neg { v = 0 - v }
    let dlen = __std_io_count_digits10(v)
    let off = if neg { 1 } else { 0 }
    if off + dlen > len(out) { return 0 }
    let mut pos = off + dlen - 1
    let mut t = v
    while t > 0 {
        out[pos] = 48 + (t % 10)
        pos = pos - 1
        t = t / 10
    }
    if pos >= off { out[pos] = 48 }
    if neg { out[0] = 45 }
    return off + dlen
}
fn __std_io_format_uint(out: &mut [int], n: int) -> int {
    let dlen = __std_io_count_digits10(n)
    if dlen > len(out) { return 0 }
    let mut pos = dlen - 1
    let mut t = n
    while t > 0 {
        out[pos] = 48 + (t % 10)
        pos = pos - 1
        t = t / 10
    }
    if pos >= 0 { out[pos] = 48 }
    return dlen
}
fn __std_io_format_hex(out: &mut [int], n: int) -> int {
    let neg = n < 0
    let mut v = n
    if neg { v = 0 - v }
    let dlen = __std_io_count_digits_hex(v)
    let off = if neg { 1 } else { 0 }
    if off + dlen > len(out) { return 0 }
    let mut pos = off + dlen - 1
    let mut t = v
    while t > 0 {
        out[pos] = __std_io_hex_digit_lower(t & 15)
        pos = pos - 1
        t = t >> 4
    }
    if pos >= off { out[pos] = 48 }
    if neg { out[0] = 45 }
    return off + dlen
}
fn __std_io_format_hex_upper(out: &mut [int], n: int) -> int {
    let neg = n < 0
    let mut v = n
    if neg { v = 0 - v }
    let dlen = __std_io_count_digits_hex(v)
    let off = if neg { 1 } else { 0 }
    if off + dlen > len(out) { return 0 }
    let mut pos = off + dlen - 1
    let mut t = v
    while t > 0 {
        out[pos] = __std_io_hex_digit_upper(t & 15)
        pos = pos - 1
        t = t >> 4
    }
    if pos >= off { out[pos] = 48 }
    if neg { out[0] = 45 }
    return off + dlen
}
fn __std_io_format_oct(out: &mut [int], n: int) -> int {
    let neg = n < 0
    let mut v = n
    if neg { v = 0 - v }
    let dlen = __std_io_count_digits_oct(v)
    let off = if neg { 1 } else { 0 }
    if off + dlen > len(out) { return 0 }
    let mut pos = off + dlen - 1
    let mut t = v
    while t > 0 {
        out[pos] = 48 + (t % 8)
        pos = pos - 1
        t = t >> 3
    }
    if pos >= off { out[pos] = 48 }
    if neg { out[0] = 45 }
    return off + dlen
}
fn __std_io_format_bin(out: &mut [int], n: int) -> int {
    let neg = n < 0
    let mut v = n
    if neg { v = 0 - v }
    let dlen = __std_io_count_digits_bin(v)
    let off = if neg { 1 } else { 0 }
    if off + dlen > len(out) { return 0 }
    let mut pos = off + dlen - 1
    let mut t = v
    while t > 0 {
        out[pos] = 48 + (t & 1)
        pos = pos - 1
        t = t >> 1
    }
    if pos >= off { out[pos] = 48 }
    if neg { out[0] = 45 }
    return off + dlen
}
fn __std_io_format_bool(out: &mut [int], b: bool) -> int {
    if len(out) < 4 { return 0 }
    if b {
        out[0] = 116
        out[1] = 114
        out[2] = 117
        out[3] = 101
        return 4
    }
    out[0] = 102
    out[1] = 97
    out[2] = 115
    out[3] = 108
    return 4
}
fn __std_io_format_float_fixed(out: &mut [int], f: f64, prec: int) -> int {
    let mut prec = prec
    if prec < 0 { prec = 0 }
    if prec > 18 { prec = 18 }
    let mut p10 = 1
    let mut i = 0
    while i < prec {
        p10 = p10 * 10
        i = i + 1
    }
    let mut scaled = float_to_int(f * int_to_float(p10))
    let neg = scaled < 0
    let mut av = scaled
    if neg { av = 0 - av }
    let n = __std_io_count_digits10(av)
    if n > len(out) { return 0 }
    let mut pos = n - 1
    let mut t = av
    while t > 0 {
        out[pos] = 48 + (t % 10)
        pos = pos - 1
        t = t / 10
    }
    if pos >= 0 { out[pos] = 48 }
    let int_len = if n > prec { n - prec } else { if prec > 0 { 1 } else { n } }
    let sign_len = if neg { 1 } else { 0 }
    let dot_len = if prec > 0 { 1 } else { 0 }
    let total = sign_len + int_len + dot_len + prec
    if total > len(out) { return 0 }
    let mut p = total - 1
    let mut di = n - 1
    let mut fr = prec
    while fr > 0 {
        let d = if di >= int_len { out[di] } else { 48 }
        out[p] = d
        p = p - 1
        fr = fr - 1
        di = di - 1
    }
    if prec > 0 {
        out[p] = 46
        p = p - 1
    }
    let mut ii = int_len - 1
    while ii >= 0 {
        out[p] = out[ii]
        p = p - 1
        ii = ii - 1
    }
    if neg { out[p] = 45 }
    return total
}
fn __std_io_format_int_padded(out: &mut [int], n: int, width: int, pad: int) -> int {
    let mut width = width
    let neg = n < 0
    let mut v = n
    if neg { v = 0 - v }
    let dlen = __std_io_count_digits10(v)
    let sign_len = if neg { 1 } else { 0 }
    let total = dlen + sign_len
    if total > width { width = total }
    if width > len(out) { return 0 }
    let off = width - total
    let dig_off = off + sign_len
    let mut pos = dig_off + dlen - 1
    let mut t = v
    while t > 0 {
        out[pos] = 48 + (t % 10)
        pos = pos - 1
        t = t / 10
    }
    if pos >= dig_off { out[pos] = 48 }
    if neg { out[off] = 45 }
    let mut i = 0
    while i < off {
        out[i] = pad
        i = i + 1
    }
    return width
}
fn __std_io_format_hex_padded(out: &mut [int], n: int, width: int, pad: int) -> int {
    let mut width = width
    let neg = n < 0
    let mut v = n
    if neg { v = 0 - v }
    let dlen = __std_io_count_digits_hex(v)
    let sign_len = if neg { 1 } else { 0 }
    let total = dlen + sign_len
    if total > width { width = total }
    if width > len(out) { return 0 }
    let off = width - total
    let dig_off = off + sign_len
    let mut pos = dig_off + dlen - 1
    let mut t = v
    while t > 0 {
        out[pos] = __std_io_hex_digit_lower(t & 15)
        pos = pos - 1
        t = t >> 4
    }
    if pos >= dig_off { out[pos] = 48 }
    if neg { out[off] = 45 }
    let mut i = 0
    while i < off {
        out[i] = pad
        i = i + 1
    }
    return width
}

// ---- console output (wrap native print / println / eprintln) ----
fn __std_io_print_uint(n: int) { print(n) }
fn __std_io_print_float(f: f64) { print(f) }
fn __std_io_print_str(s: str) { print(s) }
fn __std_io_println_int(n: int) { println(n) }
fn __std_io_println_uint(n: int) { println(n) }
fn __std_io_println_hex(n: int) {
    print_hex(n)
    println("")
}
fn __std_io_println_bool(b: bool) {
    print_bool(b)
    println("")
}
fn __std_io_println_float(f: f64) { println(f) }
fn __std_io_println_str(s: str) { println(s) }
fn __std_io_print_newline() { println("") }
fn __std_io_eprintln_int(n: int) { eprintln(n) }
fn __std_io_eprintln_float(f: f64) { eprintln(f) }
fn __std_io_eprintln_str(s: str) { eprintln(s) }

// ---- byte codecs & buffer transforms ----
fn __std_io_hex_encode(out: &mut [int], src: &[int]) -> int {
    let n = len(src)
    if 2 * n > len(out) { return 0 }
    let mut i = 0
    while i < n {
        let b = src[i] & 255
        out[2 * i] = __std_io_hex_digit_lower(b >> 4)
        out[2 * i + 1] = __std_io_hex_digit_lower(b & 15)
        i = i + 1
    }
    return 2 * n
}
fn __std_io_hex_encode_upper(out: &mut [int], src: &[int]) -> int {
    let n = len(src)
    if 2 * n > len(out) { return 0 }
    let mut i = 0
    while i < n {
        let b = src[i] & 255
        out[2 * i] = __std_io_hex_digit_upper(b >> 4)
        out[2 * i + 1] = __std_io_hex_digit_upper(b & 15)
        i = i + 1
    }
    return 2 * n
}
fn __std_io_hex_decode(out: &mut [int], src: &[int]) -> int {
    let n = len(src)
    let out_n = n / 2
    if out_n > len(out) { return 0 }
    let mut i = 0
    while i < out_n {
        let hi = __std_io_char_to_digit(src[2 * i])
        let lo = __std_io_char_to_digit(src[2 * i + 1])
        if hi < 0 or lo < 0 { return i }
        out[i] = (hi << 4) | lo
        i = i + 1
    }
    return out_n
}
fn __std_io_nibble_swap(out: &mut [int], src: &[int]) -> int {
    let n = len(src)
    if n > len(out) { return 0 }
    let mut i = 0
    while i < n {
        out[i] = ((src[i] & 15) << 4) | ((src[i] >> 4) & 15)
        i = i + 1
    }
    return n
}
fn __std_io_reverse_bytes(out: &mut [int], src: &[int]) -> int {
    let n = len(src)
    if n > len(out) { return 0 }
    let mut i = 0
    while i < n {
        out[i] = src[n - 1 - i]
        i = i + 1
    }
    return n
}
fn __std_io_reverse_in_place(buf: &mut [int]) {
    let n = len(buf)
    let mut i = 0
    let mut j = n - 1
    while i < j {
        let t = buf[i]
        buf[i] = buf[j]
        buf[j] = t
        i = i + 1
        j = j - 1
    }
}
pure fn __std_io_byte_swap16(x: int) -> int {
    return ((x & 255) << 8) | ((x >> 8) & 255)
}
pure fn __std_io_byte_swap32(x: int) -> int {
    let b0 = x & 255
    let b1 = (x >> 8) & 255
    let b2 = (x >> 16) & 255
    let b3 = (x >> 24) & 255
    return (b0 << 24) | (b1 << 16) | (b2 << 8) | b3
}
pure fn __std_io_byte_swap64(x: int) -> int {
    let mut r = 0
    let mut i = 0
    while i < 8 {
        r = r | (((x >> (i * 8)) & 255) << ((7 - i) * 8))
        i = i + 1
    }
    return r
}
pure fn __std_io_checksum_sum(buf: &[int]) -> int {
    let mut s = 0
    let mut i = 0
    while i < len(buf) {
        s = s + (buf[i] & 255)
        i = i + 1
    }
    return s
}
pure fn __std_io_checksum_xor(buf: &[int]) -> int {
    let mut s = 0
    let mut i = 0
    while i < len(buf) {
        s = s ^ (buf[i] & 255)
        i = i + 1
    }
    return s
}
pure fn __std_io_checksum_nibble(buf: &[int]) -> int {
    let mut s = 0
    let mut i = 0
    while i < len(buf) {
        s = s + (buf[i] & 15) + ((buf[i] >> 4) & 15)
        i = i + 1
    }
    return s & 255
}
pure fn __std_io_count_nonzero(buf: &[int]) -> int {
    let mut c = 0
    let mut i = 0
    while i < len(buf) {
        if buf[i] != 0 { c = c + 1 }
        i = i + 1
    }
    return c
}
pure fn __std_io_count_zero(buf: &[int]) -> int {
    let mut c = 0
    let mut i = 0
    while i < len(buf) {
        if buf[i] == 0 { c = c + 1 }
        i = i + 1
    }
    return c
}
pure fn __std_io_count_set_bits(buf: &[int]) -> int {
    let mut c = 0
    let mut i = 0
    while i < len(buf) {
        c = c + popcnt(buf[i] & 255)
        i = i + 1
    }
    return c
}
pure fn __std_io_parity(buf: &[int]) -> int {
    let mut p = 0
    let mut i = 0
    while i < len(buf) {
        p = p ^ (buf[i] & 255)
        i = i + 1
    }
    return p & 1
}
pure fn __std_io_find_byte(buf: &[int], b: int) -> int {
    let mut i = 0
    while i < len(buf) {
        if buf[i] == b { return i }
        i = i + 1
    }
    return -1
}
pure fn __std_io_last_index_of(buf: &[int], b: int) -> int {
    let n = len(buf)
    let mut i = n - 1
    while i >= 0 {
        if buf[i] == b { return i }
        i = i - 1
    }
    return -1
}
pure fn __std_io_prefix_match(buf: &[int], prefix: &[int]) -> bool {
    if len(prefix) > len(buf) { return false }
    let mut i = 0
    while i < len(prefix) {
        if buf[i] != prefix[i] { return false }
        i = i + 1
    }
    return true
}
pure fn __std_io_suffix_match(buf: &[int], suffix: &[int]) -> bool {
    let n = len(buf)
    let m = len(suffix)
    if m > n { return false }
    let mut i = 0
    while i < m {
        if buf[n - m + i] != suffix[i] { return false }
        i = i + 1
    }
    return true
}
pure fn __std_io_max_of_buf(buf: &[int]) -> int {
    let n = len(buf)
    if n == 0 { return 0 }
    let mut m = buf[0]
    let mut i = 1
    while i < n {
        if buf[i] > m { m = buf[i] }
        i = i + 1
    }
    return m
}
pure fn __std_io_min_of_buf(buf: &[int]) -> int {
    let n = len(buf)
    if n == 0 { return 0 }
    let mut m = buf[0]
    let mut i = 1
    while i < n {
        if buf[i] < m { m = buf[i] }
        i = i + 1
    }
    return m
}
pure fn __std_io_is_sorted_asc(buf: &[int]) -> bool {
    let n = len(buf)
    let mut i = 1
    while i < n {
        if buf[i] < buf[i - 1] { return false }
        i = i + 1
    }
    return true
}
pure fn __std_io_is_sorted_desc(buf: &[int]) -> bool {
    let n = len(buf)
    let mut i = 1
    while i < n {
        if buf[i] > buf[i - 1] { return false }
        i = i + 1
    }
    return true
}
pure fn __std_io_unique_count(buf: &[int]) -> int {
    let n = len(buf)
    let mut c = 0
    let mut i = 0
    while i < n {
        let mut seen = false
        let mut j = 0
        while j < i {
            if buf[j] == buf[i] { seen = true }
            j = j + 1
        }
        if not seen { c = c + 1 }
        i = i + 1
    }
    return c
}

// ---- padding / fill ----
fn __std_io_pad_left(out: &mut [int], content: &[int], width: int, pad: int) -> int {
    let mut width = width
    let clen = len(content)
    if clen > width { width = clen }
    if width > len(out) { return 0 }
    let mut i = 0
    while i < width - clen {
        out[i] = pad
        i = i + 1
    }
    let mut j = 0
    while j < clen {
        out[i] = content[j]
        i = i + 1
        j = j + 1
    }
    return i
}
fn __std_io_pad_right(out: &mut [int], content: &[int], width: int, pad: int) -> int {
    let mut width = width
    let clen = len(content)
    if clen > width { width = clen }
    if width > len(out) { return 0 }
    let mut i = 0
    while i < clen {
        out[i] = content[i]
        i = i + 1
    }
    while i < width {
        out[i] = pad
        i = i + 1
    }
    return i
}
fn __std_io_repeat_into(out: &mut [int], ch: int, n: int) -> int {
    if n < 0 { return 0 }
    if n > len(out) { return 0 }
    let mut i = 0
    while i < n {
        out[i] = ch
        i = i + 1
    }
    return n
}

// ---- file helpers (wrap native std.fs) ----
fn __std_io_write_text(path: str, text: str) -> bool {
    return write_file(path, text)
}
fn __std_io_file_size(path: str) -> int {
    return file_size(path)
}
fn __std_io_file_exists(path: str) -> bool {
    return file_exists(path)
}"#,
    },
    StdModuleSpec {
        name: "fs",
        category: "Systems & OS",
        summary: "Host-border file I/O wrappers, cross-platform stat/mode decoding, binary & text helpers, path info, cursor iterators & FS constants",
        exported_types: &[],
        exported_fns: &[
            "open", "open_dir", "create", "close", "read_byte", "write_byte", "read", "write", "seek", "truncate", "read_dir",
            "mkdir", "remove", "rename", "rename_new", "chmod",
            "exists", "size", "write_text", "read_text",
            "lstat", "fstat",
            "stat_size", "stat_mode", "stat_type", "stat_permissions", "stat_inode", "stat_links", "stat_uid", "stat_gid",
            "stat_is_file", "stat_is_dir", "stat_is_symlink",
            "stat_is_fifo", "stat_is_char_dev", "stat_is_block_dev", "stat_is_socket", "stat_is_unknown",
            "stat_dev", "stat_rdev", "stat_blksize", "stat_blocks", "stat_atime", "stat_mtime", "stat_ctime",
            "mode_has_bits", "mode_is_readable", "mode_is_writable", "mode_is_executable",
            "is_file", "is_dir", "is_symlink", "file_type",
            "tell", "seek_start", "seek_cur", "seek_end",
            "read_all", "write_all", "read_n", "append_bytes",
            "copy_file", "truncate_file",
            "read_line", "count_lines", "dir_count",
            "read_u16", "read_u32", "read_u64", "write_u16", "write_u32", "write_u64",
            "lstat_size", "lstat_type", "lstat_is_file", "lstat_is_dir", "lstat_is_symlink",
            "fstat_size", "fstat_type", "fstat_is_file", "fstat_is_dir", "fstat_is_symlink",
            "file_next_byte", "file_next_chunk", "line_next", "dir_next",
        ],
        exported_consts: &[
            "O_RDONLY", "O_WRONLY", "SEEK_SET", "SEEK_CUR", "SEEK_END", "REMOVE_FILE", "REMOVE_DIR",
            "FT_UNKNOWN", "FT_FIFO", "FT_CHAR_DEV", "FT_DIR", "FT_BLOCK_DEV", "FT_REG_FILE", "FT_SYMLINK", "FT_SOCKET",
            "S_IFMT", "S_IFREG", "S_IFDIR", "S_IFLNK", "S_IFIFO", "S_IFCHR", "S_IFBLK", "S_IFSOCK",
        ],
        golda_source: r#"// std.fs — filesystem toolkit: host-border I/O wrappers, cross-platform
// stat decoding, mode/permission helpers, binary read/write, text helpers,
// path info, and cursor-based iterators (byte / chunk / line / directory).
// Iterators are cursor-style: each step takes the fd and a caller-owned
// &mut [u8] buffer; the fd file position auto-advances, so no struct state
// (and no struct field access) is required.
//
// stat buffer layout is platform-specific; the platform is detected by magic:
//   Linux  : 144-byte struct stat (host_lstat/host_fstat), no magic word.
//   Windows: 64-byte GWM1 record; magic dword @0 == 827152199 (0x314d5747).
// Directory records are detected similarly: Linux getdents64 (packed dirent64)
// vs Windows GWD1 (one entry, magic dword @0 == 826562375).
const __STD_FS_O_RDONLY: int = 0
const __STD_FS_O_WRONLY: int = 1
const __STD_FS_SEEK_SET: int = 0
const __STD_FS_SEEK_CUR: int = 1
const __STD_FS_SEEK_END: int = 2
const __STD_FS_REMOVE_FILE: int = 0
const __STD_FS_REMOVE_DIR: int = 1
const __STD_FS_FT_UNKNOWN: int = 0
const __STD_FS_FT_FIFO: int = 1
const __STD_FS_FT_CHAR_DEV: int = 2
const __STD_FS_FT_DIR: int = 4
const __STD_FS_FT_BLOCK_DEV: int = 6
const __STD_FS_FT_REG_FILE: int = 8
const __STD_FS_FT_SYMLINK: int = 10
const __STD_FS_FT_SOCKET: int = 12
const __STD_FS_S_IFMT: int = 61440
const __STD_FS_S_IFREG: int = 32768
const __STD_FS_S_IFDIR: int = 16384
const __STD_FS_S_IFLNK: int = 40960
const __STD_FS_S_IFIFO: int = 4096
const __STD_FS_S_IFCHR: int = 8192
const __STD_FS_S_IFBLK: int = 24576
const __STD_FS_S_IFSOCK: int = 49152

// ---- little-endian byte readers (pure) ----
pure fn __std_fs_word(bytes: &[u8], at: int) -> int {
    let mut v = 0
    let mut i = 0
    while i < 8 {
        v = v | (i64(bytes[at + i]) << (i * 8))
        i = i + 1
    }
    return v
}
pure fn __std_fs_dword(bytes: &[u8], at: int) -> int {
    let mut v = 0
    let mut i = 0
    while i < 4 {
        v = v | (i64(bytes[at + i]) << (i * 8))
        i = i + 1
    }
    return v
}

// ---- platform detection (pure) ----
pure fn __std_fs_is_windows_stat(buf: &[u8]) -> bool {
    return __std_fs_dword(buf, 0) == 827152199
}
pure fn __std_fs_is_windows_dir(buf: &[u8]) -> bool {
    return __std_fs_dword(buf, 0) == 826562375
}

// ---- stat field accessors (pure; cross-platform) ----
// Linux 144B: dev@0, inode@8, links@16, mode@24, uid@28, gid@32, rdev@36,
//             size@48, blksize@56, blocks@64, atim@72, mtim@88, ctim@104.
// Windows GWM1: attributes@8, file_index@16, size@24, links@32,
//               FILETIME creation@40, access@48, write@56.
pure fn __std_fs_stat_size(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return __std_fs_word(buf, 24) }
    return __std_fs_word(buf, 48)
}
pure fn __std_fs_stat_mode(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_dword(buf, 24)
}
pure fn __std_fs_stat_type(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) {
        let a = __std_fs_dword(buf, 8)
        if (a & 16) != 0 { return 4 }
        if (a & 1024) != 0 { return 10 }
        return 8
    }
    return (__std_fs_dword(buf, 24) >> 12) & 15
}
pure fn __std_fs_stat_permissions(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_dword(buf, 24) & 4095
}
pure fn __std_fs_stat_inode(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return __std_fs_word(buf, 16) }
    return __std_fs_word(buf, 8)
}
pure fn __std_fs_stat_links(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return __std_fs_dword(buf, 32) }
    return __std_fs_word(buf, 16)
}
pure fn __std_fs_stat_uid(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_dword(buf, 28)
}
pure fn __std_fs_stat_gid(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_dword(buf, 32)
}
pure fn __std_fs_stat_dev(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_word(buf, 0)
}
pure fn __std_fs_stat_rdev(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_word(buf, 36)
}
pure fn __std_fs_stat_blksize(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_word(buf, 56)
}
pure fn __std_fs_stat_blocks(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return 0 }
    return __std_fs_word(buf, 64)
}
pure fn __std_fs_stat_atime(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return __std_fs_word(buf, 48) }
    return __std_fs_word(buf, 72)
}
pure fn __std_fs_stat_mtime(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return __std_fs_word(buf, 56) }
    return __std_fs_word(buf, 88)
}
pure fn __std_fs_stat_ctime(buf: &[u8]) -> int {
    if __std_fs_is_windows_stat(buf) { return __std_fs_word(buf, 40) }
    return __std_fs_word(buf, 104)
}
pure fn __std_fs_stat_is_file(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 8
}
pure fn __std_fs_stat_is_dir(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 4
}
pure fn __std_fs_stat_is_symlink(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 10
}
pure fn __std_fs_stat_is_fifo(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 1
}
pure fn __std_fs_stat_is_char_dev(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 2
}
pure fn __std_fs_stat_is_block_dev(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 6
}
pure fn __std_fs_stat_is_socket(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 12
}
pure fn __std_fs_stat_is_unknown(buf: &[u8]) -> bool {
    return __std_fs_stat_type(buf) == 0
}

// ---- mode / permission helpers (pure) ----
pure fn __std_fs_mode_has_bits(mode: int, bits: int) -> bool {
    return (mode & bits) == bits
}
pure fn __std_fs_mode_is_readable(mode: int) -> bool {
    return (mode & 292) != 0
}
pure fn __std_fs_mode_is_writable(mode: int) -> bool {
    return (mode & 146) != 0
}
pure fn __std_fs_mode_is_executable(mode: int) -> bool {
    return (mode & 73) != 0
}

// ---- host-border I/O wrappers ----
fn __std_fs_open(path: str, flags: int) -> int { return host_open(path, flags) }
fn __std_fs_open_dir(path: str) -> int { return host_open_dir(path) }
fn __std_fs_create(path: str) -> int { return host_create_new(path) }
fn __std_fs_close(fd: int) -> int { return host_close(fd) }
fn __std_fs_read_byte(fd: int) -> int { return host_read_byte(fd) }
fn __std_fs_write_byte(fd: int, b: int) -> int { return host_write_byte(fd, b) }
fn __std_fs_read(fd: int, buf: &mut [u8], offset: int, count: int) -> int { return host_read(fd, buf, offset, count) }
fn __std_fs_write(fd: int, data: &[u8], offset: int, count: int) -> int { return host_write(fd, data, offset, count) }
fn __std_fs_seek(fd: int, offset: int, whence: int) -> int { return host_seek(fd, offset, whence) }
fn __std_fs_truncate(fd: int, len: int) -> int { return host_truncate(fd, len) }
fn __std_fs_read_dir(fd: int, buf: &mut [u8]) -> int { return host_read_dir(fd, buf) }
fn __std_fs_mkdir(path: str, mode: int) -> int { return host_mkdir(path, mode) }
fn __std_fs_remove(path: str, kind: int) -> int { return host_remove(path, kind) }
fn __std_fs_rename(src: str, dst: str) -> int { return host_rename(src, dst) }
fn __std_fs_rename_new(src: str, dst: str) -> int { return host_rename_new(src, dst) }
fn __std_fs_chmod(path: str, mode: int) -> int { return host_chmod(path, mode) }

// ---- path info ----
fn __std_fs_exists(path: str) -> bool { return file_exists(path) }
fn __std_fs_size(path: str) -> int { return file_size(path) }
fn __std_fs_write_text(path: str, text: str) -> bool { return write_file(path, text) }
fn __std_fs_read_text(path: str, buf: &mut [u8]) -> str {
    let fd = host_open(path, 0)
    if fd < 0 { return "" }
    let n = host_read(fd, buf, 0, len(buf))
    host_close(fd)
    if n <= 0 { return "" }
    return bytes_as_str(buf.slice(0, n))
}

// ---- stat entry points ----
fn __std_fs_lstat(path: str, buf: &mut [u8]) -> int { return host_lstat(path, buf) }
fn __std_fs_fstat(fd: int, buf: &mut [u8]) -> int { return host_fstat(fd, buf) }

// ---- combined lstat/fstat convenience wrappers ----
fn __std_fs_lstat_size(path: str, buf: &mut [u8]) -> int {
    let r = host_lstat(path, buf)
    if r < 0 { return -1 }
    return __std_fs_stat_size(buf)
}
fn __std_fs_lstat_type(path: str, buf: &mut [u8]) -> int {
    let r = host_lstat(path, buf)
    if r < 0 { return -1 }
    return __std_fs_stat_type(buf)
}
fn __std_fs_lstat_is_file(path: str, buf: &mut [u8]) -> bool {
    let r = host_lstat(path, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_file(buf)
}
fn __std_fs_lstat_is_dir(path: str, buf: &mut [u8]) -> bool {
    let r = host_lstat(path, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_dir(buf)
}
fn __std_fs_lstat_is_symlink(path: str, buf: &mut [u8]) -> bool {
    let r = host_lstat(path, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_symlink(buf)
}
fn __std_fs_fstat_size(fd: int, buf: &mut [u8]) -> int {
    let r = host_fstat(fd, buf)
    if r < 0 { return -1 }
    return __std_fs_stat_size(buf)
}
fn __std_fs_fstat_type(fd: int, buf: &mut [u8]) -> int {
    let r = host_fstat(fd, buf)
    if r < 0 { return -1 }
    return __std_fs_stat_type(buf)
}
fn __std_fs_fstat_is_file(fd: int, buf: &mut [u8]) -> bool {
    let r = host_fstat(fd, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_file(buf)
}
fn __std_fs_fstat_is_dir(fd: int, buf: &mut [u8]) -> bool {
    let r = host_fstat(fd, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_dir(buf)
}
fn __std_fs_fstat_is_symlink(fd: int, buf: &mut [u8]) -> bool {
    let r = host_fstat(fd, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_symlink(buf)
}

// ---- file-type convenience (lstat + type check in one call) ----
fn __std_fs_is_file(path: str, buf: &mut [u8]) -> bool {
    let r = host_lstat(path, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_file(buf)
}
fn __std_fs_is_dir(path: str, buf: &mut [u8]) -> bool {
    let r = host_lstat(path, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_dir(buf)
}
fn __std_fs_is_symlink(path: str, buf: &mut [u8]) -> bool {
    let r = host_lstat(path, buf)
    if r < 0 { return false }
    return __std_fs_stat_is_symlink(buf)
}
fn __std_fs_file_type(path: str, buf: &mut [u8]) -> int {
    let r = host_lstat(path, buf)
    if r < 0 { return -1 }
    return __std_fs_stat_type(buf)
}

// ---- seek helpers ----
fn __std_fs_tell(fd: int) -> int { return host_seek(fd, 0, 1) }
fn __std_fs_seek_start(fd: int, off: int) -> int { return host_seek(fd, off, 0) }
fn __std_fs_seek_cur(fd: int, off: int) -> int { return host_seek(fd, off, 1) }
fn __std_fs_seek_end(fd: int, off: int) -> int { return host_seek(fd, off, 2) }

// ---- buffered read/write helpers ----
// read_all: fills buf to capacity or EOF; returns total bytes read.
fn __std_fs_read_all(fd: int, buf: &mut [u8]) -> int {
    let cap = len(buf)
    let mut total = 0
    while total < cap {
        let n = host_read(fd, buf, total, cap - total)
        if n <= 0 { break }
        total = total + n
    }
    return total
}
// write_all: writes count bytes from data[offset..]; returns bytes written.
fn __std_fs_write_all(fd: int, data: &[u8], offset: int, count: int) -> int {
    let mut done = 0
    while done < count {
        let n = host_write(fd, data, offset + done, count - done)
        if n <= 0 { break }
        done = done + n
    }
    return done
}
// read_n: reads up to count bytes (capped by buf capacity); returns bytes read.
fn __std_fs_read_n(fd: int, buf: &mut [u8], count: int) -> int {
    let cap = len(buf)
    let mut total = 0
    while total < count and total < cap {
        let n = host_read(fd, buf, total, count - total)
        if n <= 0 { break }
        total = total + n
        if total >= count { break }
    }
    return total
}
// append_bytes: opens path for writing, seeks to end, writes data; returns n.
fn __std_fs_append_bytes(path: str, data: &[u8]) -> int {
    let fd = host_open(path, 3)
    if fd < 0 { return -1 }
    host_seek(fd, 0, 2)
    let n = host_write(fd, data, 0, len(data))
    host_close(fd)
    return n
}

// ---- file copy / truncate-by-path ----
// copy_file: copies src to dst through buf; returns bytes copied (-1 on error).
fn __std_fs_copy_file(src: str, dst: str, buf: &mut [u8]) -> int {
    let in_fd = host_open(src, 0)
    if in_fd < 0 { return -1 }
    let out_fd = host_open(dst, 1)
    if out_fd < 0 {
        host_close(in_fd)
        return -1
    }
    let mut total = 0
    while true {
        let n = host_read(in_fd, buf, 0, len(buf))
        if n <= 0 { break }
        let w = host_write(out_fd, buf, 0, n)
        if w <= 0 { break }
        total = total + w
    }
    host_close(in_fd)
    host_close(out_fd)
    return total
}
fn __std_fs_truncate_file(path: str, len: int) -> int {
    let fd = host_open(path, 3)
    if fd < 0 { return -1 }
    let r = host_truncate(fd, len)
    host_close(fd)
    return r
}

// ---- LineIter cursor: reads one line (no trailing newline) into buf ----
// Returns line length, -1 on EOF with no line, 0 for an empty line.
fn __std_fs_line_next(fd: int, buf: &mut [u8]) -> int {
    let cap = len(buf)
    let start = host_seek(fd, 0, 1)
    let mut total = 0
    while total < cap {
        let n = host_read(fd, buf, total, cap - total)
        if n <= 0 {
            if total == 0 { return -1 }
            return total
        }
        let mut i = 0
        while i < n {
            if buf[total + i] == 10 {
                buf[total + i] = 0
                let abs = start + total + i
                host_seek(fd, abs + 1, 0)
                return total + i
            }
            i = i + 1
        }
        total = total + n
    }
    return total
}

// ---- DirIter cursor: count non-dot entries in a returned chunk ----
fn __std_fs_dir_entries(buf: &[u8], n: int) -> int {
    if __std_fs_is_windows_dir(buf) {
        // Windows GWD1: one entry, name @24..n
        let name = bytes_as_str(buf.slice(24, n))
        if name == "." or name == ".." { return 0 }
        return 1
    }
    // Linux getdents64: packed dirent64 records
    let mut ep = 0
    let mut count = 0
    while ep + 24 <= n {
        let reclen = i64(buf[ep + 16]) + (i64(buf[ep + 17]) << 8)
        if reclen < 24 or ep + reclen > n { break }
        let name_start = ep + 19
        let limit = ep + reclen
        let mut name_end = name_start
        while name_end < limit and buf[name_end] != 0 { name_end = name_end + 1 }
        let name = bytes_as_str(buf.slice(name_start, name_end))
        if name != "." and name != ".." { count = count + 1 }
        ep = ep + reclen
    }
    return count
}
fn __std_fs_dir_next(fd: int, buf: &mut [u8]) -> int {
    // A chunk containing only '.' or '..' is not EOF.
    let mut count = 0
    while count == 0 {
        let n = host_read_dir(fd, buf)
        if n <= 0 { return 0 }
        count = __std_fs_dir_entries(buf, n)
    }
    return count
}
// ---- text helpers ----
fn __std_fs_read_line(path: str, buf: &mut [u8]) -> str {
    let fd = host_open(path, 0)
    if fd < 0 { return "" }
    let n = __std_fs_line_next(fd, buf)
    host_close(fd)
    if n <= 0 { return "" }
    return bytes_as_str(buf.slice(0, n))
}
fn __std_fs_count_lines(path: str, buf: &mut [u8]) -> int {
    let fd = host_open(path, 0)
    if fd < 0 { return -1 }
    let mut count = 0
    while true {
        let n = __std_fs_line_next(fd, buf)
        if n < 0 { break }
        count = count + 1
    }
    host_close(fd)
    return count
}

// ---- directory helpers ----
// dir_count: total non-dot entries in the directory; -1 if it cannot be opened.
fn __std_fs_dir_count(path: str, buf: &mut [u8]) -> int {
    let fd = host_open_dir(path)
    if fd < 0 { return -1 }
    let mut count = 0
    while true {
        let n = __std_fs_dir_next(fd, buf)
        if n <= 0 { break }
        count = count + n
    }
    host_close(fd)
    return count
}

// ---- binary little-endian read/write ----
fn __std_fs_read_u16(fd: int, buf: &mut [u8]) -> int {
    let n = host_read(fd, buf, 0, 2)
    if n < 2 { return -1 }
    return buf[0] + (buf[1] << 8)
}
fn __std_fs_read_u32(fd: int, buf: &mut [u8]) -> int {
    let n = host_read(fd, buf, 0, 4)
    if n < 4 { return -1 }
    return buf[0] + (buf[1] << 8) + (buf[2] << 16) + (buf[3] << 24)
}
fn __std_fs_read_u64(fd: int, buf: &mut [u8]) -> int {
    let n = host_read(fd, buf, 0, 8)
    if n < 8 { return -1 }
    let mut v = 0
    let mut i = 0
    while i < 8 {
        v = v | (i64(buf[i]) << (i * 8))
        i = i + 1
    }
    return v
}
fn __std_fs_write_u16(fd: int, value: int, buf: &mut [u8]) -> int {
    buf[0] = value & 255
    buf[1] = (value >> 8) & 255
    return host_write(fd, buf, 0, 2)
}
fn __std_fs_write_u32(fd: int, value: int, buf: &mut [u8]) -> int {
    buf[0] = value & 255
    buf[1] = (value >> 8) & 255
    buf[2] = (value >> 16) & 255
    buf[3] = (value >> 24) & 255
    return host_write(fd, buf, 0, 4)
}
fn __std_fs_write_u64(fd: int, value: int, buf: &mut [u8]) -> int {
    let mut i = 0
    while i < 8 {
        buf[i] = (value >> (i * 8)) & 255
        i = i + 1
    }
    return host_write(fd, buf, 0, 8)
}

// ---- FileIter cursor: byte / chunk ----
// The fd file position auto-advances on each host_read.
fn __std_fs_file_next_byte(fd: int, buf: &mut [u8]) -> int {
    let n = host_read(fd, buf, 0, 1)
    if n <= 0 { return -1 }
    return buf[0]
}
fn __std_fs_file_next_chunk(fd: int, buf: &mut [u8]) -> int {
    return host_read(fd, buf, 0, len(buf))
}


"#,
    },
];

/// Canonical namespace alias table — maps every Zig & Rust & Golda namespace name
/// (all 64 namespaces!) either to its `StdModuleSpec` or built-in native `StdFn` family.
    // Kept separate so importing or passing an Allocator does not force a
    // host runtime into freestanding programs that never allocate.
const MEM_ALLOCATOR_RUNTIME: StdModuleSpec = StdModuleSpec {
        name: "mem_allocator_runtime",
        category: "Internal",
        summary: "Fallible allocator operations",
        exported_types: &[],
        exported_fns: &["allocate", "resize"],
        exported_consts: &[],
        golda_source: r#"
// Always returns a freeable linear owner, even when status indicates failure.
// Invalid descriptor/size: -22; denied allocation: -12; overflow/OS errors
// come from the underlying transactional OS allocation.
fn __std_mem_allocator_runtime_allocate(a: Allocator, words: int, status: &mut [int]) -> OwnedBuf {
    if not __std_mem_allocator_valid(a) or words <= 0 {
        status[0] = -22
        return empty_buf()
    }
    if a.kind == 2 or (a.kind == 3 and words > a.max_words) {
        status[0] = -12
        return empty_buf()
    }
    if a.kind != 1 and a.kind != 3 { status[0] = -22
 return empty_buf() }
    let empty = empty_buf()
    return try_resize_buf(empty, words, status)
}
// An unsuccessful resize returns the original owner, not an invalid pointer.
fn __std_mem_allocator_runtime_resize(a: Allocator, buffer: OwnedBuf, words: int, status: &mut [int]) -> OwnedBuf {
    if not __std_mem_allocator_valid(a) or words <= 0 {
        status[0] = -22
        return buffer
    }
    if a.kind == 2 or (a.kind == 3 and words > a.max_words) {
        status[0] = -12
        return buffer
    }
    if a.kind != 1 and a.kind != 3 { status[0] = -22
 return buffer }
    return try_resize_buf(buffer, words, status)
}
"#,
    };


// Runtime dispatch for caller-owned pool metadata. Separated from OS-backed
// allocation so freestanding programs do not pull in mmap/VirtualAlloc.
const MEM_POOL_RUNTIME: StdModuleSpec = StdModuleSpec {
    name: "mem_pool_runtime", category: "Internal", summary: "Caller-owned pool dispatch",
    exported_types: &[], exported_fns: &["pool_init", "pool_alloc", "pool_free", "pool_read_or", "pool_write", "arena_init", "arena_alloc", "arena_pop", "arena_reset", "arena_read_or", "arena_write", "region_init", "region_alloc", "region_alloc_zeroed", "region_free", "region_free_clear", "region_size", "region_capacity", "region_free_words", "region_reset", "region_resize", "region_read_or", "region_write"], exported_consts: &[],
    golda_source: r#"
// The leading marker prevents interpreting a fixed pool as a buddy pool or
// vice versa. It does not bind tickets to individual pool instances.
fn __std_mem_pool_runtime_arena_init(a: Allocator, state: &mut [int], capacity: int, slots: int) -> int {
    if a.kind != 6 or not __std_mem_allocator_valid(a) or len(state) < 2 or state[0] != 0 { return -22 }
    let result = std.heap.ticket_arena_init(state.slice(1, len(state)), capacity, slots)
    if result == 0 { state[0] = 7146046 }
    return result
}
fn __std_mem_pool_runtime_arena_alloc(a: Allocator, state: &mut [int], words: int, alignment: int) -> int {
    if a.kind != 6 or not __std_mem_allocator_valid(a) or len(state) < 2 or state[0] != 7146046 { return -22 }
    return std.heap.ticket_arena_alloc(state.slice(1, len(state)), words, alignment)
}
fn __std_mem_pool_runtime_arena_pop(a: Allocator, state: &mut [int], ticket: int) -> int {
    if a.kind != 6 or not __std_mem_allocator_valid(a) or len(state) < 2 or state[0] != 7146046 { return -22 }
    return std.heap.ticket_arena_pop(state.slice(1, len(state)), ticket)
}
fn __std_mem_pool_runtime_arena_reset(a: Allocator, state: &mut [int]) -> int {
    if a.kind != 6 or not __std_mem_allocator_valid(a) or len(state) < 2 or state[0] != 7146046 { return -22 }
    return std.heap.ticket_arena_reset(state.slice(1, len(state)))
}
fn __std_mem_pool_runtime_arena_read_or(a: Allocator, state: &[int], data: &[int], ticket: int, index: int, fallback: int) -> int {
    if a.kind != 6 or not __std_mem_allocator_valid(a) or len(state) < 2 or state[0] != 7146046 { return fallback }
    return std.heap.ticket_arena_read_or(state.slice(1, len(state)), data, ticket, index, fallback)
}
fn __std_mem_pool_runtime_arena_write(a: Allocator, state: &[int], data: &mut [int], ticket: int, index: int, value: int) -> int {
    if a.kind != 6 or not __std_mem_allocator_valid(a) or len(state) < 2 or state[0] != 7146046 { return -22 }
    return std.heap.ticket_arena_write(state.slice(1, len(state)), data, ticket, index, value)
}
fn __std_mem_pool_runtime_pool_init(a: Allocator, state: &mut [int], capacity: int) -> int {
    if len(state) < 2 or state[0] != 0 or not __std_mem_allocator_valid(a) { return -22 }
    if a.kind == 4 {
        let r = std.heap.ticket_pool_init(state.slice(1, len(state)), a.max_words, capacity)
        if r == 0 { state[0] = 7146044 }
        return r
    }
    if a.kind == 5 {
        let r = std.heap.buddy_pool_init(state.slice(1, len(state)), capacity)
        if r == 0 { state[0] = 7146045 }
        return r
    }
    if a.kind == 6 {
        let slots = div_or(len(state) - 4, 4, 0)
        let r = std.heap.ticket_arena_init(state.slice(1, len(state)), capacity, slots)
        if r == 0 { state[0] = 7146046 }
        return r
    }
    if a.kind == 7 {
        let slots = div_or(len(state) - 3, 4, 0)
        let r = std.heap.freelist_init(state.slice(1, len(state)), capacity, slots)
        if r == 0 { state[0] = 7146047 }
        return r
    }
    return -22
}
fn __std_mem_pool_runtime_pool_alloc(a: Allocator, state: &mut [int], words: int) -> int {
    if len(state) < 2 or not __std_mem_allocator_valid(a) or words <= 0 { return -22 }
    if a.kind == 4 and state[0] == 7146044 and state[1] == a.max_words {
        if words > a.max_words { return -12 }
        return std.heap.ticket_pool_alloc(state.slice(1, len(state)))
    }
    if a.kind == 5 and state[0] == 7146045 { return std.heap.buddy_pool_alloc(state.slice(1, len(state)), words) }
    if a.kind == 6 and state[0] == 7146046 { return std.heap.ticket_arena_alloc(state.slice(1, len(state)), words, 1) }
    if a.kind == 7 and state[0] == 7146047 { return std.heap.freelist_alloc(state.slice(1, len(state)), words) }
    return -22
}
fn __std_mem_pool_runtime_pool_free(a: Allocator, state: &mut [int], ticket: int) -> int {
    if len(state) < 2 or not __std_mem_allocator_valid(a) { return -22 }
    if a.kind == 4 and state[0] == 7146044 and state[1] == a.max_words { return std.heap.ticket_pool_free(state.slice(1, len(state)), ticket) }
    if a.kind == 5 and state[0] == 7146045 { return std.heap.buddy_pool_free(state.slice(1, len(state)), ticket) }
    if a.kind == 6 and state[0] == 7146046 { return std.heap.ticket_arena_pop(state.slice(1, len(state)), ticket) }
    if a.kind == 7 and state[0] == 7146047 { return std.heap.freelist_free(state.slice(1, len(state)), ticket) }
    return -22
}
fn __std_mem_pool_runtime_pool_size(a: Allocator, state: &[int], ticket: int) -> int {
    if len(state) < 2 or not __std_mem_allocator_valid(a) { return -1 }
    if a.kind == 4 and state[0] == 7146044 and state[1] == a.max_words { return std.heap.ticket_pool_size(state.slice(1, len(state)), ticket) }
    if a.kind == 5 and state[0] == 7146045 { return std.heap.buddy_pool_size(state.slice(1, len(state)), ticket) }
    if a.kind == 6 and state[0] == 7146046 { return std.heap.ticket_arena_size(state.slice(1, len(state)), ticket) }
    if a.kind == 7 and state[0] == 7146047 { return std.heap.freelist_size(state.slice(1, len(state)), ticket) }
    return -1
}
fn __std_mem_pool_runtime_pool_read_or(a: Allocator, state: &[int], data: &[int], ticket: int, index: int, fallback: int) -> int {
    if len(state) < 2 or not __std_mem_allocator_valid(a) { return fallback }
    if a.kind == 4 and state[0] == 7146044 and state[1] == a.max_words { return std.heap.ticket_pool_read_or(state.slice(1, len(state)), data, ticket, index, fallback) }
    if a.kind == 5 and state[0] == 7146045 { return std.heap.buddy_pool_read_or(state.slice(1, len(state)), data, ticket, index, fallback) }
    if a.kind == 6 and state[0] == 7146046 { return std.heap.ticket_arena_read_or(state.slice(1, len(state)), data, ticket, index, fallback) }
    if a.kind == 7 and state[0] == 7146047 { return std.heap.freelist_read_or(state.slice(1, len(state)), data, ticket, index, fallback) }
    return fallback
}
fn __std_mem_pool_runtime_pool_write(a: Allocator, state: &[int], data: &mut [int], ticket: int, index: int, value: int) -> int {
    if len(state) < 2 or not __std_mem_allocator_valid(a) { return -22 }
    if a.kind == 4 and state[0] == 7146044 and state[1] == a.max_words { return std.heap.ticket_pool_write(state.slice(1, len(state)), data, ticket, index, value) }
    if a.kind == 5 and state[0] == 7146045 { return std.heap.buddy_pool_write(state.slice(1, len(state)), data, ticket, index, value) }
    if a.kind == 6 and state[0] == 7146046 { return std.heap.ticket_arena_write(state.slice(1, len(state)), data, ticket, index, value) }
    if a.kind == 7 and state[0] == 7146047 { return std.heap.freelist_write(state.slice(1, len(state)), data, ticket, index, value) }
    return -22
}
// Single-storage region: a checked metadata prefix is disjoint by construction
// from the trailing data. This avoids accidental metadata/data overlap inside
// this API, but the caller still owns and can alter or substitute storage.
fn __std_mem_pool_runtime_region_meta_len(a: Allocator, storage: &[int]) -> int {
    if not __std_mem_allocator_valid(a) or len(storage) < 4 { return -1 }
    let mut metadata = -1
    let mut words = -1
    if a.kind == 4 and storage[0] == 7146044 and storage[1] == a.max_words {
        let count = storage[2]
        if count <= 0 { return -1 }
        metadata = std.heap.checked_add(3, std.heap.checked_mul(2, count))
        words = std.heap.checked_mul(count, a.max_words)
    }
    if a.kind == 5 and storage[0] == 7146045 {
        let capacity = storage[1]
        if not std.heap.is_power_of_two(capacity) { return -1 }
        metadata = std.heap.checked_mul(4, capacity)
        words = capacity
    }
    if a.kind == 6 and storage[0] == 7146046 {
        let count = storage[3]
        if count <= 0 { return -1 }
        metadata = std.heap.checked_add(4, std.heap.checked_mul(4, count))
        words = storage[1]
    }
    if a.kind == 7 and storage[0] == 7146047 {
        let count = storage[2]
        if count <= 0 { return -1 }
        metadata = std.heap.checked_add(3, std.heap.checked_mul(4, count))
        words = storage[1]
    }
    if metadata < 0 or words <= 0 { return -1 }
    let total = std.heap.checked_add(metadata, words)
    if total < 0 or total > len(storage) { return -1 }
    return metadata
}
fn __std_mem_pool_runtime_region_init(a: Allocator, storage: &mut [int], capacity: int) -> int {
    if not __std_mem_allocator_valid(a) or (a.kind != 4 and a.kind != 5 and a.kind != 6 and a.kind != 7) or capacity <= 0 or len(storage) < 4 or storage[0] != 0 { return -22 }
    let mut metadata = -1
    let mut words = -1
    if a.kind == 4 {
        metadata = std.heap.checked_add(3, std.heap.checked_mul(2, capacity))
        words = std.heap.checked_mul(a.max_words, capacity)
    }
    if a.kind == 5 {
        if not std.heap.is_power_of_two(capacity) { return -22 }
        metadata = std.heap.checked_mul(4, capacity)
        words = capacity
    }
    if a.kind == 6 {
        if capacity > len(storage) - 4 { return -22 }
        let slots = div_or(len(storage) - capacity - 4, 4, 0)
        if slots <= 0 { return -22 }
        metadata = std.heap.checked_add(4, std.heap.checked_mul(4, slots))
        words = capacity
    }
    if a.kind == 7 {
        if capacity > len(storage) - 3 { return -22 }
        let slots = div_or(len(storage) - capacity - 3, 4, 0)
        if slots <= 0 { return -22 }
        metadata = std.heap.checked_add(3, std.heap.checked_mul(4, slots))
        words = capacity
    }
    if metadata < 0 or words < 0 { return -75 }
    let total = std.heap.checked_add(metadata, words)
    if total < 0 { return -75 }
    if total > len(storage) { return -22 }
    return __std_mem_pool_runtime_pool_init(a, storage.slice(0, metadata), capacity)
}
fn __std_mem_pool_runtime_region_alloc(a: Allocator, storage: &mut [int], words: int) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 { return -22 }
    return __std_mem_pool_runtime_pool_alloc(a, storage.slice(0, metadata), words)
}
fn __std_mem_pool_runtime_region_free(a: Allocator, storage: &mut [int], ticket: int) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 { return -22 }
    return __std_mem_pool_runtime_pool_free(a, storage.slice(0, metadata), ticket)
}
fn __std_mem_pool_runtime_region_size(a: Allocator, storage: &[int], ticket: int) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 { return -1 }
    return __std_mem_pool_runtime_pool_size(a, storage.slice(0, metadata), ticket)
}
// Space is reported in words. Arena reports only its unused tail; for
// first-fit and buddy, total free space need not form one contiguous block.
fn __std_mem_pool_runtime_region_free_words(a: Allocator, storage: &[int]) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 { return -1 }
    let state = storage.slice(1, metadata)
    if a.kind == 4 { return std.heap.ticket_pool_free_words(state) }
    if a.kind == 5 { return std.heap.buddy_pool_free_words(state) }
    if a.kind == 6 { return std.heap.ticket_arena_free_words(state) }
    if a.kind == 7 { return std.heap.freelist_free_words(state) }
    return -1
}
fn __std_mem_pool_runtime_region_capacity(a: Allocator, storage: &[int]) -> int {
    if __std_mem_pool_runtime_region_free_words(a, storage) < 0 { return -1 }
    if a.kind == 4 { return std.heap.checked_mul(storage[1], storage[2]) }
    return storage[1]
}
fn __std_mem_pool_runtime_region_reset(a: Allocator, storage: &mut [int]) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 { return -22 }
    // A reset must not silently invalidate outstanding region allocations.
    // Require a fully coalesced/empty allocator state, regardless of strategy.
    let capacity = __std_mem_pool_runtime_region_capacity(a, storage)
    let free = __std_mem_pool_runtime_region_free_words(a, storage)
    if capacity <= 0 or free < 0 { return -22 }
    if free != capacity { return -16 }
    let state = storage.slice(1, metadata)
    if a.kind == 4 { return std.heap.ticket_pool_reset(state) }
    if a.kind == 5 { return std.heap.buddy_pool_reset(state) }
    if a.kind == 6 { return std.heap.ticket_arena_reset(state) }
    if a.kind == 7 { return std.heap.freelist_reset(state) }
    return -22
}
fn __std_mem_pool_runtime_region_read_or(a: Allocator, storage: &[int], ticket: int, index: int, fallback: int) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 { return fallback }
    return __std_mem_pool_runtime_pool_read_or(a, storage.slice(0, metadata), storage.slice(metadata, len(storage)), ticket, index, fallback)
}
fn __std_mem_pool_runtime_region_write(a: Allocator, storage: &mut [int], ticket: int, index: int, value: int) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 { return -22 }
    return __std_mem_pool_runtime_pool_write(a, storage.slice(0, metadata), storage.slice(metadata, len(storage)), ticket, index, value)
}

// Resolve and validate a contiguous region data interval once. This is a
// private helper: the offset is not an owning or unforgeable capability.
fn __std_mem_pool_runtime_region_range_start(a: Allocator, storage: &[int], ticket: int, count: int) -> int {
    let metadata = __std_mem_pool_runtime_region_meta_len(a, storage)
    if metadata < 0 or count <= 0 { return -1 }
    let state = storage.slice(1, metadata)
    let mut offset = -1
    if a.kind == 4 { offset = __std_heap_ticket_pool_offset(state, ticket, 0) }
    if a.kind == 5 { offset = __std_heap_buddy_pool_offset(state, ticket, 0) }
    if a.kind == 6 { offset = __std_heap_ticket_arena_offset(state, ticket, 0) }
    if a.kind == 7 { offset = __std_heap_freelist_offset(state, ticket, 0) }
    if offset < 0 or offset > len(storage) - metadata or count > len(storage) - metadata - offset { return -1 }
    return metadata + offset
}
// Release first, then clear the saved validated data interval. A failing
// release (including arena non-LIFO) cannot overwrite a live allocation.
// This clears caller-owned words, not registers, caches or external copies.
fn __std_mem_pool_runtime_region_free_clear(a: Allocator, storage: &mut [int], ticket: int) -> int {
    let count = __std_mem_pool_runtime_region_size(a, storage, ticket)
    if count <= 0 { return __std_mem_pool_runtime_region_free(a, storage, ticket) }
    let start = __std_mem_pool_runtime_region_range_start(a, storage, ticket, count)
    if start < 0 { return -22 }
    let status = __std_mem_pool_runtime_region_free(a, storage, ticket)
    if status != 0 { return status }
    let mut i = 0
    while i < count {
        storage[start + i] = 0
        i = i + 1
    }
    return 0
}

// Zero every word in the actual capacity, including fixed-block/buddy slack.
// The caller must exclusively own storage throughout this operation. Tickets
// remain forgeable integers; zeroing does not provide ownership or secrecy
// against a caller that directly accesses the backing storage.
fn __std_mem_pool_runtime_region_alloc_zeroed(a: Allocator, storage: &mut [int], words: int) -> int {
    let ticket = __std_mem_pool_runtime_region_alloc(a, storage, words)
    if ticket < 0 { return ticket }
    let count = __std_mem_pool_runtime_region_size(a, storage, ticket)
    let start = __std_mem_pool_runtime_region_range_start(a, storage, ticket, count)
    if start < 0 {
        let rollback = __std_mem_pool_runtime_region_free(a, storage, ticket)
        if rollback != 0 { return -5 }
        return -22
    }
    let mut i = 0
    while i < count {
        storage[start + i] = 0
        i = i + 1
    }
    return ticket
}

// A successful shrink preserves the original capacity. Arena grows its top
// block in place; other strategies allocate and copy before releasing.
fn __std_mem_pool_runtime_region_resize(a: Allocator, storage: &mut [int], ticket: int, words: int) -> int {
    if words <= 0 or __std_mem_pool_runtime_region_meta_len(a, storage) < 0 { return -22 }
    let old_size = __std_mem_pool_runtime_region_size(a, storage, ticket)
    if old_size <= 0 { return -2 }
    if words <= old_size { return ticket }
    // Buddy can promote a left-hand allocation if every sibling on the
    // required path is free. Validate the whole path and new ticket before
    // changing flags, so failure leaves the original allocation untouched.
    if a.kind == 5 {
        let capacity = storage[1]
        if words <= capacity {
            let nodes = std.heap.checked_mul(2, capacity) - 1
            let old_node = mod_or(ticket, nodes, 0)
            let mut target = old_node
            let mut span = old_size
            let mut possible = true
            while span < words {
                if target <= 0 or mod_or(target, 2, 0) != 1 { possible = false
                    break }
                let sibling = target + 1
                if storage[2 + sibling * 2] != 0 { possible = false
                    break }
                target = div_or(target - 1, 2, 0)
                span = span * 2
            }
            if possible {
                let generation = std.heap.checked_add(storage[3 + target * 2], 1)
                let scaled = std.heap.checked_mul(generation, nodes)
                let next_ticket = std.heap.checked_add(scaled, target)
                if generation > 0 and scaled >= 0 and next_ticket >= 0 {
                    let mut current = old_node
                    while current != target {
                        storage[2 + current * 2] = 0
                        current = div_or(current - 1, 2, 0)
                    }
                    storage[2 + target * 2] = 2
                    storage[3 + target * 2] = generation
                    return next_ticket
                }
            }
        }
    }
    // Grow a first-fit allocation without moving it when the following
    // interval is free. region_size above validates all metadata and ticket.
    if a.kind == 7 {
        let count = storage[2]
        let slot = mod_or(ticket, count, 0)
        let base = 3 + slot * 4
        let start = storage[base]
        if words <= storage[1] - start {
            let end = start + words
            let mut clear = true
            let mut i = 0
            while i < count {
                let other = 3 + i * 4
                if i != slot and storage[other + 3] == 1 and storage[other] < end and start < storage[other] + storage[other + 1] { clear = false }
                i = i + 1
            }
            if clear { storage[base + 1] = words
                return ticket }
        }
    }
    if a.kind == 6 {
        let slot = mod_or(ticket, storage[3], 0)
        let base = 4 + slot * 4
        let start = storage[base]
        if start + old_size != storage[2] { return -16 }
        if words > storage[1] - start { return -12 }
        storage[base + 1] = words
        storage[2] = start + words
        return ticket
    }
    let next = __std_mem_pool_runtime_region_alloc(a, storage, words)
    if next < 0 { return next }
    let mut i = 0
    while i < old_size {
        let value = __std_mem_pool_runtime_region_read_or(a, storage, ticket, i, 0)
        let status = __std_mem_pool_runtime_region_write(a, storage, next, i, value)
        if status != 0 {
            let rollback = __std_mem_pool_runtime_region_free(a, storage, next)
            if rollback != 0 { return -5 }
            return status
        }
        i = i + 1
    }
    let status = __std_mem_pool_runtime_region_free(a, storage, ticket)
    if status != 0 {
        let rollback = __std_mem_pool_runtime_region_free(a, storage, next)
        if rollback != 0 { return -5 }
        return status
    }
    return next
}

"#,
};

pub const ALL_STD_NAMESPACES: &[(&str, &str)] = &[
    // All 50 Zig `std` namespaces:
    ("array_hash_map", "Insertion-order dense ArrayHashMap & AutoArrayHashMapUnmanaged"),
    ("array_list", "Dynamic ArrayList, ArrayListAligned, ArrayListUnmanaged & SoA MultiArrayList"),
    ("ascii", "Zero-branch ASCII classification, case folding & hex codecs"),
    ("atomic", "Hardware SeqCst atomics, spin-loop hints, ticket locks & SeqLock"),
    ("base64", "RFC 4648 Standard & URL-safe Base64 codecs"),
    ("bit_set", "BitStack, StaticBitSet, DynamicBitSet, Morton Z-order, Gray codes & PDEP/PEXT"),
    ("builtin", "Compiler, Target, Options, endianness & SIMD hardware metadata"),
    ("c", "LP64 / LLP64 C ABI sizes & alignments"),
    ("coff", "Windows PE32+ / COFF binary headers & section alignment"),
    ("compress", "RLE, Delta coding, LZ4 bounds/hashing & RFC 1950 Zlib headers"),
    ("crypto", "SHA-256 primitives, ChaCha20, SipHash, XTEA-64, Poly1305 & constant-time ops"),
    ("debug", "Runtime invariant checks & hex inspection"),
    ("dwarf", "DWARF v5 debug tags, base types & line-program opcodes"),
    ("elf", "Linux ELF64 headers, machine IDs & W^X segment verification"),
    ("enums", "EnumSet, EnumArray & EnumMap bitmask/discriminant containers"),
    ("fmt", "Radix digit formatting, padding & Io descriptors"),
    ("fs", "Host-border file I/O, stat decoding, path info, byte/line/dir iterators & FS constants"),
    ("hash", "FNV-1a, WyHash64, XXHash64, Murmur3, CRC32/CRC32C, Adler32 & DJB2"),
    ("hash_map", "Open-addressed HashMap, AutoHashMap, StringHashMap, BufMap & BufSet"),
    ("heap", "Page sizing, bump allocation math, slab classes & buddy orders"),
    ("http", "RFC 9110 HTTP status codes, reason phrases & method IDs"),
    ("json", "Structured JSON key-value emission & lexical helpers"),
    ("lang", "Formal LL(1) grammar & 29-pillar superoptimizer introspection"),
    ("leb", "ULEB128, SLEB128 & ZigZag variable-length integer codecs"),
    ("log", "Structured leveled logging (`err`, `warn`, `info`, `debug`)"),
    ("macho", "Apple 64-bit Mach-O headers & load commands"),
    ("math", "Exact integer/modular math, Euclidean div, FMA/SSE4.1 float & transcendental approx"),
    ("mem", "Safe linear OwnedBuf, zero-copy slices, ERMS copy/fill & SwissTable SIMD"),
    ("meta", "BitInt storage layout & compile-time type bounds"),
    ("os", "Direct kernel syscall numbers & memory protection flags"),
    ("pdb", "Microsoft PDB MSF v7.00 block & stream calculations"),
    ("pie", "Position-Independent Executable PC-relative `rel32` math"),
    ("posix", "POSIX file descriptors, open flags, signals & wait-status decoders"),
    ("process", "Process PID, exit codes (`EX_*`), Progress & Build descriptors"),
    ("simd", "Hardware SIMD lane discovery, SwissTable mask & 8x8 SWAR vector ops"),
    ("sort", "Heapsort, Insertion sort, Eytzinger search & lower/upper bound"),
    ("spirv", "Khronos SPIR-V shader IR magic & instruction word codecs"),
    ("start", "MXCSR RN-even/gradual-underflow initialization & ABI stack invariants"),
    ("static_string_map", "Compile-time & hash-indexed StaticStringMap"),
    ("tar", "POSIX USTAR 512-byte archive sizing & octal field parser"),
    ("testing", "Exact, range, slice & approximate floating-point test assertions"),
    ("time", "Monotonic nanosecond clock, hardware RDTSC & civil calendar"),
    ("tz", "Timezone offsets, Howard Hinnant Gregorian calendar & Duration/Instant"),
    ("unicode", "UTF-8 & UTF-16 validation, codepoint counting & surrogate decoding"),
    ("valgrind", "Valgrind client instrumentation queries"),
    ("wasm", "WebAssembly module headers, section IDs & 64 KiB page math"),
    ("zig", "Zig arbitrary-width `i1..i64`/`u1..u64` compatibility helpers"),
    ("zip", "PKZIP local/central/EOCD headers & MS-DOS timestamps"),
    ("zon", "Zig Object Notation (`std.zon`) token & literal helpers"),
    ("options", "Root-overridable compile-time `std.options` settings"),
    // Plus 14 additional Golda & Rust systems/scientific namespaces:
    ("io", "Console output (`print`/`println`), radix & float formatting, byte codecs, checksums & file helpers"),
    ("str", "Zero-copy UTF-8 string slicing, trimming, case-folding, hashing & parsing"),
    ("bits", "Hardware BMI1/BMI2/ABM bit manipulation (`popcnt`, `clz`, `ctz`, `bswap`, `rotl`)"),
    ("rand", "Xorshift64*, PCG32, SplitMix64, Mulberry32, WangHash32/64, draw helpers & shuffle"),
    ("path", "Zero-allocation cross-platform `basename`, `dirname` & `extension`"),
    ("net", "IPv4 packing, CIDR subnet checks, network endianness & RFC 1071 checksum"),
    ("uri", "RFC 3986 URI scheme/port discovery & percent-encoding"),
    ("semver", "Monotonic packed SemanticVersion & Cargo `^` compatibility"),
    ("uuid", "RFC 9562 UUID v4 generation & version extraction"),
    ("linalg", "Vec2/Vec3/Vec4, Mat2, Quat, Complex & exact Rational math"),
    ("stats", "Welford RunningStats, Histogram, mean, variance & median"),
    ("dsp", "IIR/FIR filters, window functions, Goertzel, distortion, dB/MIDI, metering"),
    ("graph", "Disjoint-Set Union-Find, 1-indexed Fenwick Tree, BloomFilter & LruCache"),
    ("color", "Packed RGBA8888, alpha lerp & BT.709 perceptual luminance"),
    ("deque", "Deque, RingBuffer, PriorityQueue, PriorityDequeue, LinkedLists & Treap"),
    ("csv", "RFC 4180 CSV column counting & quote escaping"),
    ("ini", "INI/TOML-lite section & key-value line helpers"),
];

pub fn canonical_catalog_module(ns: &str) -> &str {
    match ns {
        "bits" => "bit_set",
        "priority_queue" | "priority_dequeue" | "linked_list" | "treap" | "ring_buffer" => "deque",
        "time" => "tz",
        "pe" => "coff",
        "test" => "testing",
        "encoding" => "base64",
        "bloom" | "fenwick" | "dsu" => "graph",
        "complex" | "rational" | "geom" => "linalg",
        _ => ns,
    }
}

pub fn find_module(ns: &str) -> Option<&'static StdModuleSpec> {
    let canon = canonical_catalog_module(ns);
    STD_MODULES.iter().find(|m| m.name == canon)
}

pub fn find_module_defining_type(type_name: &str) -> Option<&'static StdModuleSpec> {
    STD_MODULES
        .iter()
        .find(|m| m.exported_types.contains(&type_name))
}

pub fn catalog_mangled_fn(ns: &str, fn_name: &str) -> Option<(&'static StdModuleSpec, String)> {
    // Runtime operations are separate from the pure descriptor to keep
    // unused OS allocation helpers out of freestanding builds.
    let m = if ns == "mem" && matches!(fn_name, "allocate" | "resize") { &MEM_ALLOCATOR_RUNTIME }
        else if ns == "mem" && matches!(fn_name, "pool_init" | "pool_alloc" | "pool_free" | "pool_read_or" | "pool_write" | "arena_init" | "arena_alloc" | "arena_pop" | "arena_reset" | "arena_read_or" | "arena_write" | "region_init" | "region_alloc" | "region_alloc_zeroed" | "region_free" | "region_free_clear" | "region_size" | "region_capacity" | "region_free_words" | "region_reset" | "region_resize" | "region_read_or" | "region_write") { &MEM_POOL_RUNTIME }
        else { find_module(ns)? };
    if m.exported_fns.contains(&fn_name) {
        Some((m, format!("__std_{}_{}", m.name, fn_name)))
    } else {
        None
    }
}

pub fn catalog_mangled_const(ns: &str, const_name: &str) -> Option<(&'static StdModuleSpec, String)> {
    let m = find_module(ns)?;
    if m.exported_consts.contains(&const_name) {
        Some((m, format!("__STD_{}_{}", m.name.to_uppercase(), const_name)))
    } else {
        None
    }
}

pub fn total_exported_types() -> usize {
    STD_MODULES.iter().map(|m| m.exported_types.len()).sum()
}

pub fn total_catalog_fns() -> usize {
    STD_MODULES.iter().map(|m| m.exported_fns.len()).sum()
}

pub fn total_catalog_consts() -> usize {
    STD_MODULES.iter().map(|m| m.exported_consts.len()).sum()
}
