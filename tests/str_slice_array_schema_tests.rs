//! P1 slice 3: string / slice / array group schemas enforced by the SIR verifier.
//!
//! Every family in the group gets: arity rejection, per-operand type rejection,
//! a target-support decision (x86-64 native, cross-target lowered, or explicit E0902),
//! and a positive x86-64 execution case at -O0..-O3 (see `group_members_execute_on_x86_64`).

use golda::ast::{CompiledProgram, Interval, LocalSlot, OptTier, SirExpr, SirFunc, SirStmt, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::intrinsic_contracts::ArgKind;
use golda::stdlib::StdFn;

/// One representative per family (the ALL instance for parameterized members).
fn families() -> Vec<(&'static str, StdFn)> {
    use StdFn::*;
    vec![
        ("StrEq", StrEq),
        ("StrEqIgnoreCase", StrEqIgnoreCase),
        ("StrStartsWith", StrStartsWith),
        ("StrEndsWith", StrEndsWith),
        ("StrContains", StrContains),
        ("StrFind", StrFind),
        ("StrByteAt", StrByteAt),
        ("StrCountByte", StrCountByte),
        ("StrSlice", StrSlice),
        ("StrTrim", StrTrim),
        ("StrHash64", StrHash64),
        ("StrParseInt", StrParseInt),
        ("StrParseFloat", StrParseFloat),
        ("SliceFromBuf", SliceFromBuf),
        ("SliceFromArray", SliceFromArray),
        ("SliceGet", SliceGet { elem_size: 8, signed: true, bits: 64, is_f32: false }),
        ("SliceSet", SliceSet { elem_size: 8, is_f32: false }),
        ("SliceLen", SliceLen),
        ("SliceSum", SliceSum { elem_size: 8, signed: true, bits: 64 }),
        ("SliceSubslice", SliceSubslice { elem_size: 8 }),
        ("ArrayContains", ArrayContains),
        ("ArrayCount", ArrayCount),
        ("ArraySum", ArraySum),
        ("ArrayMin", ArrayMin),
        ("ArrayMax", ArrayMax),
        ("ArraySort", ArraySort),
        ("ArrayReverse", ArrayReverse),
        ("BinarySearch", BinarySearch),
        ("DotProduct", DotProduct),
    ]
}

/// Base program: string pool index 0 is "abc". `main` is replaced per probe.
fn base() -> CompiledProgram {
    golda::compile_to_sir_with_tier("fn main() -> int {\n    let s = \"abc\"\n    return 0\n}\n", OptTier::O0)
        .expect("base program compiles")
}

fn int_ty() -> Type {
    Type::Int(Interval::full_i64())
}

fn param_type_for(kind: ArgKind) -> Option<Type> {
    Some(match kind {
        ArgKind::Slice => Type::Slice { elem: Box::new(int_ty()), mutable: true },
        ArgKind::Array | ArgKind::ArrayOrSlice => Type::Array(Box::new(int_ty()), 3),
        ArgKind::Owned => Type::OwnedBuf,
        _ => return None,
    })
}

/// Builds `main` whose body is one statement `func(args)`. Typed operands are params
/// (initialized by definition), so no `Let` is needed and the local types are exact.
/// `override_at` replaces one operand position with an arbitrary expression.
fn probe(func: StdFn, kinds: &[ArgKind], override_at: Option<(usize, SirExpr)>) -> CompiledProgram {
    let mut p = base();
    let mut params = Vec::new();
    let mut locals = Vec::new();
    let mut args = Vec::new();
    for (i, kind) in kinds.iter().copied().enumerate() {
        if let Some((pos, expr)) = &override_at {
            if *pos == i {
                args.push(expr.clone());
                continue;
            }
        }
        match param_type_for(kind) {
            Some(ty) => {
                let slot = locals.len();
                locals.push(LocalSlot { name: format!("p{i}"), ty: ty.clone(), qword_count: qwords(&ty) });
                params.push((format!("p{i}"), ty, slot));
                args.push(SirExpr::Var(slot));
            }
            // SliceFromArray's extent must equal the array storage length (3 in `probe`).
            None if matches!(func, StdFn::SliceFromArray) => args.push(SirExpr::Int(3)),
            None => args.push(good_literal(kind)),
        }
    }
    p.funcs = vec![SirFunc {
        name: "main".into(),
        params,
        ret_ty: int_ty_ret(),
        is_pure: false,
        is_async: false,
        locals,
        body: vec![SirStmt::Expr(SirExpr::StdCall { func, args }), SirStmt::Return(Some(SirExpr::Int(0)))],
        span: Default::default(),
    }];
    p
}

/// Physical storage in 8-byte words: slice = (ptr, len), array = N elements of one word.
fn qwords(ty: &Type) -> usize {
    match ty {
        Type::Slice { .. } => 2,
        Type::Array(_, n) => *n,
        _ => 1,
    }
}

fn int_ty_ret() -> Type {
    Type::Int(Interval::full_i64())
}

/// A well-typed argument for `kind`. Typed kinds come from params (see `probe`).
fn good_literal(kind: ArgKind) -> SirExpr {
    match kind {
        ArgKind::Str => SirExpr::StrId(0),
        _ => SirExpr::Int(1),
    }
}

/// Well-typed call for the family: literals and params in schema order.
fn good_program(func: StdFn) -> CompiledProgram {
    let s = func.group_schema().expect("group member");
    probe(func, s.operands, None)
}

/// Sets the element type of the first slice param (param and local together).
fn set_slice_elem(p: &mut CompiledProgram, elem: Type) {
    let f = &mut p.funcs[0];
    for (_, ty, _) in f.params.iter_mut() {
        if let Type::Slice { elem: e, .. } = ty {
            **e = elem.clone();
        }
    }
    for l in f.locals.iter_mut() {
        if let Type::Slice { elem: e, .. } = &mut l.ty {
            **e = elem.clone();
        }
    }
}

fn verify(p: &CompiledProgram) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_program(p).map(|_| ())
}

fn verify_target(p: &CompiledProgram, t: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    golda::sir_verify::verify_target(p, t)
}

#[test]
fn well_typed_calls_verify_for_every_family() {
    for (name, func) in families() {
        // SliceFromBuf consumes a linear buffer; its well-typed path is executed in
        // `group_members_execute_on_x86_64` (the SIR probe has no owner to free).
        if matches!(func, StdFn::SliceFromBuf) {
            continue;
        }
        verify(&good_program(func)).unwrap_or_else(|e| panic!("{name}: well-typed call rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn wrong_arity_is_rejected_for_every_family() {
    for (name, func) in families() {
        let schema = func.group_schema().unwrap();
        let good: Vec<SirExpr> = schema.operands.iter().map(|&k| good_literal(k)).collect();
        for n in [0usize, schema.operands.len() + 1] {
            if matches!(schema.arity, golda::intrinsic_contracts::Arity::OneOf(a, b) if n == a || n == b) {
                continue;
            }
            let mut args = good.clone();
            args.truncate(n);
            while args.len() < n {
                args.push(SirExpr::Int(1));
            }
            let p = {
                let mut p = base();
                p.funcs[0].body.insert(0, SirStmt::Expr(SirExpr::StdCall { func, args }));
                p
            };
            let e = verify(&p).expect_err(&format!("{name} with {n} args must be rejected"));
            assert_eq!(e.code, "E0901", "{name}/{n}");
            assert!(e.title.contains("arity"), "{name}/{n}: {}", e.title);
        }
    }
}

#[test]
fn wrong_operand_type_is_rejected_for_every_family_and_position() {
    for (name, func) in families() {
        let schema = func.group_schema().unwrap();
        for pos in 0..schema.operands.len() {
            let kind = schema.operands[pos];
            // `Any` and `Word` accept Bool by design; the other kinds must reject it.
            if matches!(kind, ArgKind::Any | ArgKind::Word) {
                continue;
            }
            let p = probe(func, schema.operands, Some((pos, SirExpr::Bool(true))));
            let e = verify(&p).expect_err(&format!("{name} arg {pos} ({kind:?}) must reject Bool"));
            assert_eq!(e.code, "E0901", "{name} arg {pos}");
        }
    }
}

#[test]
fn slice_lane_widths_outside_int64_shapes_are_rejected() {
    for (func, label) in [
        (StdFn::SliceGet { elem_size: 3, signed: false, bits: 24, is_f32: false }, "SliceGet 3-byte"),
        (StdFn::SliceGet { elem_size: 8, signed: true, bits: 0, is_f32: false }, "SliceGet zero width"),
        (StdFn::SliceGet { elem_size: 4, signed: false, bits: 33, is_f32: false }, "SliceGet bits wider than lane"),
        (StdFn::SliceGet { elem_size: 8, signed: true, bits: 64, is_f32: true }, "SliceGet f32 8-byte"),
        (StdFn::SliceSet { elem_size: 16, is_f32: false }, "SliceSet 16-byte"),
        (StdFn::SliceSum { elem_size: 5, signed: false, bits: 40 }, "SliceSum 5-byte"),
    ] {
        let schema = func.group_schema().unwrap();
        let p = probe(func, schema.operands, None);
        // Either the shape gate or the typed-descriptor gate rejects first; both are E0901.
        let e = verify(&p).expect_err(label);
        assert_eq!(e.code, "E0901", "{label}: {}", e.title);
    }
}

#[test]
fn slice_lane_widths_inside_int64_shapes_verify() {
    let bitint = |signed, bits| Type::BitInt { signed, bits };
    for (func, elem) in [
        (StdFn::SliceGet { elem_size: 1, signed: false, bits: 8, is_f32: false }, bitint(false, 8)),
        (StdFn::SliceGet { elem_size: 2, signed: true, bits: 16, is_f32: false }, bitint(true, 16)),
        (StdFn::SliceGet { elem_size: 4, signed: false, bits: 32, is_f32: true }, Type::F32),
        (StdFn::SliceSet { elem_size: 1, is_f32: false }, bitint(false, 8)),
        (StdFn::SliceSum { elem_size: 4, signed: true, bits: 32 }, bitint(true, 32)),
        // u23 in a 4-byte lane: the regression case `test_v04_fat_pointer_slices_array_and_ownedbuf_interop`.
        (StdFn::SliceSum { elem_size: 4, signed: false, bits: 23 }, bitint(false, 23)),
    ] {
        let schema = func.group_schema().unwrap();
        let mut p = probe(func, schema.operands, None);
        set_slice_elem(&mut p, elem);
        verify(&p).unwrap_or_else(|e| panic!("{func:?} rejected: {} ({})", e.title, e.code));
    }
}

#[test]
fn writing_through_immutable_slice_is_rejected() {
    let func = StdFn::SliceSet { elem_size: 8, is_f32: false };
    let schema = func.group_schema().unwrap();
    let mut p = probe(func, schema.operands, None);
    // Turn the slice param immutable (param and local together).
    for (_, ty, _) in p.funcs[0].params.iter_mut() {
        if let Type::Slice { mutable, .. } = ty { *mutable = false; }
    }
    for l in p.funcs[0].locals.iter_mut() {
        if let Type::Slice { mutable, .. } = &mut l.ty { *mutable = false; }
    }
    let e = verify(&p).expect_err("write through &[T] must be rejected");
    assert_eq!(e.code, "E0901");
    assert!(e.title.contains("immutable slice"), "{}", e.title);
}

#[test]
fn x86_native_gaps_are_explicit_e0902_not_silent() {
    for (name, func) in families() {
        let schema = func.group_schema().unwrap();
        if schema.x86_native {
            continue;
        }
        let p = good_program(func);
        let e = verify_target(&p, TargetOs::LinuxX86_64).expect_err(&format!("{name} must be explicit E0902 on x86-64"));
        assert_eq!(e.code, "E0902", "{name}");
        assert!(e.title.contains("is not implemented") && e.title.contains(&format!("{func:?}")), "{name}: {}", e.title);
    }
}

#[test]
fn cross_target_members_outside_lowering_are_explicit_e0902() {
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for (name, func) in families() {
            let schema = func.group_schema().unwrap();
            if schema.cross_target {
                continue;
            }
            // Literal args only, no locals: cross verification reads no operand types here,
            // and a `Str` local in the base program would fail the page-ABI gate first.
            let mut p = base();
            p.funcs[0].locals.clear();
            p.funcs[0].body.insert(
                0,
                SirStmt::Expr(SirExpr::StdCall { func, args: schema.operands.iter().map(|&k| good_literal(k)).collect() }),
            );
            let e = verify_target(&p, target).expect_err(&format!("{name} on {target:?} must be E0902"));
            assert_eq!(e.code, "E0902", "{name} on {target:?}");
            assert!(e.title.contains("is not implemented"), "{name} on {target:?}: {}", e.title);
        }
    }
}

/// Members with a cross-target lowering must pass the member gate (no named
/// "is not implemented" E0902). Source-level slice functions on cross targets are
/// still blocked by the function-level page-ABI gate; that is reported separately.
#[test]
fn cross_target_lowered_members_pass_the_member_gate() {
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for func in [StdFn::SliceFromArray, StdFn::SliceGet { elem_size: 8, signed: true, bits: 64, is_f32: false }] {
            let mut p = base();
            p.funcs[0].locals.clear();
            p.funcs[0].body.insert(0, SirStmt::Expr(SirExpr::StdCall { func, args: vec![SirExpr::Int(1), SirExpr::Int(3)] }));
            if let Err(e) = verify_target(&p, target) {
                assert!(!e.title.contains("is not implemented"), "{func:?} on {target:?}: {}", e.title);
            }
        }
    }
}

/// Source-level positive cases, executed on x86-64 at every tier. Each program
/// returns a small exit code that is checked against the expected value.
const EXEC: &[(&str, &str, i32)] = &[
    ("StrEq", "fn main() -> int { let s = \"abc\"\n if std.str.eq(s, \"abc\") { return 1 }\n return 0 }", 1),
    ("StrEqIgnoreCase", "fn main() -> int { let s = \"ABC\"\n if std.ascii.eql_ignore_case(s, \"abc\") { return 1 }\n return 0 }", 1),
    ("StrStartsWith", "fn main() -> int { let s = \"hello\"\n if std.str.starts_with(s, \"he\") { return 1 }\n return 0 }", 1),
    ("StrEndsWith", "fn main() -> int { let s = \"hello\"\n if std.str.ends_with(s, \"lo\") { return 1 }\n return 0 }", 1),
    ("StrContains", "fn main() -> int { let s = \"hello\"\n if std.str.contains(s, \"ell\") { return 1 }\n return 0 }", 1),
    ("StrFind", "fn main() -> int { let s = \"hello\"\n return std.str.find(s, \"ll\") }", 2),
    ("StrByteAt", "fn main() -> int { let s = \"hello\"\n return std.str.byte_at(s, 1) - 100 }", 1),
    ("StrCountByte", "fn main() -> int { let s = \"banana\"\n return std.str.count_byte(s, 97) }", 3),
    ("StrTrim", "fn main() -> int { let s = \"  ab  \"\n return std.str.trim(s).len() }", 2),
    ("StrHash64", "fn main() -> int { let s = \"abc\"\n if std.str.str_hash64(s) == std.str.str_hash64(\"abc\") { return 1 }\n return 0 }", 1),
    ("StrParseInt", "fn main() -> int { let s = \"42\"\n return std.str.parse_int(s) }", 42),
    ("StrParseFloat", "fn main() -> int { let s = \"2.5\"\n if std.str.parse_float(s) > 2.0 { return 1 }\n return 0 }", 1),
    ("SliceFromBuf", "fn main() -> int {\n let b = std.mem.alloc(8)\n let s: &[u8] = std.mem.buf_slice(b, 8)\n let n = s.len()\n std.mem.free_buf(b)\n return n\n}", 8),
    ("SliceLen", "fn main() -> int { let a = [1, 2, 3, 4]\n let s: &[int] = (&a).slice(0, 4)\n return s.len() }", 4),
    ("SliceGet", "fn main() -> int { let a = [5, 6, 7]\n let s: &[int] = (&a).slice(0, 3)\n return s[1] }", 6),
    ("SliceSet", "fn main() -> int { let mut a = [5, 6, 7]\n let s: &mut [int] = (&mut a).slice(0, 3)\n s[1] = 9\n return s[1] }", 9),
    ("SliceSum", "fn main() -> int { let a = [5, 6, 7]\n let s: &[int] = (&a).slice(0, 3)\n return std.mem.slice_sum(s) }", 18),
    ("StrSlice", "fn main() -> int { let s = \"hello\"\n return std.str.slice(s, 1, 3).len() }", 2),
    ("SliceSum", "fn main() -> int { let a = [5, 6, 7]\n let s: &[int] = (&a).slice(0, 3)\n return s.sum() }", 18),
    ("SliceSubslice", "fn main() -> int { let a = [5, 6, 7, 8]\n let s: &[int] = (&a).slice(0, 4)\n return s.slice(1, 3).len() }", 2),
    ("SliceFromArray", "fn main() -> int { let a = [5, 6, 7]\n let s: &[int] = (&a).slice(0, 3)\n return s.len() }", 3),
    ("ArraySum", "fn main() -> int { let a = [5, 6, 7]\n return std.mem.slice_sum(a) }", 18),
    ("ArrayMin", "fn main() -> int { let a = [5, 2, 7]\n return std.mem.min_slice(a) }", 2),
    ("ArrayMax", "fn main() -> int { let a = [5, 2, 7]\n return std.mem.max_slice(a) }", 7),
    ("DotProduct", "fn main() -> int { let a = [1, 2, 3]\n let b = [4, 5, 6]\n return std.mem.dot_product(a, b) }", 32),
];

#[test]
fn group_members_execute_on_x86_64() {
    let dir = std::env::temp_dir().join(format!("golda_p3_exec_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, src, want) in EXEC {
        for tier in [OptTier::O0, OptTier::O2, OptTier::O3] {
            let bin = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None)
                .unwrap_or_else(|e| panic!("{name} at {tier:?} failed to compile: {e:?}"));
            let path = dir.join(format!("{name}_{tier:?}.bin"));
            std::fs::write(&path, &bin.bytes).unwrap();
            make_executable(&path);
            let code = run_with_retry(&path);
            assert_eq!(code, *want, "{name} at {tier:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Source-level explicit E0902 for the x86-64 gaps.
#[test]
fn x86_native_gaps_are_explicit_e0902_at_source_level() {
    for src in [
        "fn main() -> int { let a = [5, 2, 7]\n if std.mem.contains(a, 7) { return 1 }\n return 0 }",
        "fn main() -> int { let a = [5, 2, 5]\n return std.mem.count(a, 5) }",
        "fn main() -> int { let mut a = [5, 2, 7]\n std.mem.sort(a)\n return a[0] }",
        "fn main() -> int { let mut a = [5, 2, 7]\n std.mem.reverse(a)\n return a[0] }",
        "fn main() -> int { let a = [1, 3, 5, 7]\n return std.mem.binary_search(a, 5) }",
    ] {
        let e = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O0, None)
            .err()
            .unwrap_or_else(|| panic!("expected E0902 for: {src}"));
        assert!(format!("{e:?}").contains("E0902"), "{src}: {e:?}");
    }
}

fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// ETXTBSY: a concurrent test thread can fork while this binary is still open for
/// writing. Retry briefly; a failure to spawn is not a codegen result.
fn run_with_retry(path: &std::path::Path) -> i32 {
    for attempt in 0..50 {
        match std::process::Command::new(path).status() {
            Ok(s) => return s.code().expect("terminated by signal"),
            Err(e) if e.raw_os_error() == Some(26) && attempt < 49 => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => panic!("spawn {path:?}: {e}"),
        }
    }
    unreachable!()
}
