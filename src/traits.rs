//! Golda v0.9.0 Type Methods (`impl`), Zero-Vtable Static Interfaces (`trait`),
//! Prelude Trait Hierarchy (`Eq`, `Ord`, `Hash`, `Default`), and Bounded Generics.

use std::collections::HashMap;

use crate::adt_generics::{ArrayLenPat, GenericArg, GenericParam, TypePat};
use crate::ast::{ComptimeVal, Type};
use crate::span::Span;

#[derive(Debug, Clone)]
pub struct TraitMethodSpec {
    pub name: String,
    pub has_self: bool,
    pub fn_params: Vec<GenericParam>,
    pub param_pats: Vec<(String, TypePat, bool)>,
    pub ret_pat: Option<TypePat>,
    /// Optional default implementation starting at `(` of parameter list through closing `}`!
    pub default_fn_tail_src: Option<String>,
    pub is_pure_kw: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TraitDef {
    pub name: String,
    pub params: Vec<GenericParam>,
    pub methods: Vec<TraitMethodSpec>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImplMethodTemplate {
    pub name: String,
    pub has_self: bool,
    pub fn_params: Vec<GenericParam>,
    pub param_pats: Vec<(String, TypePat, bool)>,
    pub ret_pat: Option<TypePat>,
    /// Source slice starting at `(` of parameter list through closing `}` of method body!
    pub fn_tail_src: String,
    pub is_pure_kw: bool,
    pub is_irq_safe_kw: bool,
    pub is_comptime_kw: bool,
    pub is_async_kw: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImplBlockRecord {
    pub impl_id: usize,
    pub impl_params: Vec<GenericParam>,
    /// `None` = inherent `impl Type { ... }`, `Some((trait_name, trait_args))` = `impl Trait for Type { ... }`
    pub trait_ref: Option<(String, Vec<TypePat>)>,
    pub target_pat: TypePat,
    pub methods: Vec<ImplMethodTemplate>,
    pub span: Span,
}

/// Normalizes singleton refinement intervals (`int[42..42]` -> `int`) so methods on `int` / `float`
/// resolve uniformly regardless of abstract-interpretation interval refinements!
pub fn canonicalize_receiver_type(ty: &Type) -> Type {
    match ty {
        Type::Int(_) => Type::int(),
        Type::Float(_) => Type::float(),
        Type::Array(elem, len) => {
            Type::Array(Box::new(canonicalize_receiver_type(elem)), *len)
        }
        Type::Slice { elem, mutable } => Type::Slice {
            elem: Box::new(canonicalize_receiver_type(elem)),
            mutable: *mutable,
        },
        other => other.clone(),
    }
}

fn parse_zig_bitint_name(name: &str) -> Option<Type> {
    let (signed, digits) = if let Some(d) = name.strip_prefix('i') {
        (true, d)
    } else if let Some(d) = name.strip_prefix('u') {
        (false, d)
    } else {
        return None;
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let bits: u8 = digits.parse().ok()?;
    if (1..=64).contains(&bits) {
        Some(Type::BitInt { signed, bits })
    } else {
        None
    }
}

/// Strictly matches an `impl` target `TypePat` against a concrete `Type`, enforcing consistency
/// when a type parameter appears multiple times (e.g. `impl[T] Pair[T, T]` matches `Pair[int, int]`
/// and rejects `Pair[int, str]`)!
pub fn try_match_type_pat_strict(
    pat: &TypePat,
    actual: &Type,
    impl_params: &[GenericParam],
    inst_origins: &HashMap<String, (String, Vec<GenericArg>)>,
    bindings: &mut HashMap<String, GenericArg>,
) -> bool {
    let canon_actual = canonicalize_receiver_type(actual);
    match pat {
        TypePat::Concrete(cty) => canonicalize_receiver_type(cty) == canon_actual,
        // Computed type constructors are checked after explicit generic substitution;
        // their inverse need not exist, so they do not drive inference.
        TypePat::Computed(_) => false,
        TypePat::Param(pname) => {
            if impl_params
                .iter()
                .any(|p| matches!(p, GenericParam::TypeParam { name, .. } if name == pname))
            {
                let arg = GenericArg::TypeArg(canon_actual);
                if let Some(existing) = bindings.get(pname) {
                    return existing == &arg;
                }
                bindings.insert(pname.clone(), arg);
                return true;
            }
            if pname == "f32" {
                return matches!(canon_actual, Type::F32);
            }
            if pname == "f64" {
                return matches!(canon_actual, Type::Float(_));
            }
            if let Some(bty) = parse_zig_bitint_name(pname) {
                return canon_actual == bty;
            }
            match &canon_actual {
                Type::Struct(s) | Type::Enum(s) => s == pname,
                _ => false,
            }
        }
        TypePat::Array(elem_pat, len_pat) => {
            let Type::Array(act_elem, act_len) = &canon_actual else {
                return false;
            };
            match len_pat {
                ArrayLenPat::ConstVal(n) => {
                    if *n != *act_len {
                        return false;
                    }
                }
                ArrayLenPat::ConstParam(cname) => {
                    let carg = GenericArg::ConstArg {
                        ty: Type::int(),
                        val: ComptimeVal::Int(*act_len as i64),
                    };
                    if let Some(existing) = bindings.get(cname) {
                        if existing != &carg {
                            return false;
                        }
                    } else {
                        bindings.insert(cname.clone(), carg);
                    }
                }
            }
            try_match_type_pat_strict(elem_pat, act_elem, impl_params, inst_origins, bindings)
        }
        TypePat::Ref(elem)=>{let Type::Ref(actual)=&canon_actual else{return false;};try_match_type_pat_strict(elem,actual,impl_params,inst_origins,bindings)},
        TypePat::Slice { elem, mutable } => {
            let Type::Slice {
                elem: act_elem,
                mutable: act_mut,
            } = &canon_actual
            else {
                return false;
            };
            // Immutable `&[T]` impls apply to both `&[T]` and `&mut [T]`; `&mut [T]` impls require `&mut [T]`!
            if *mutable && !*act_mut {
                return false;
            }
            try_match_type_pat_strict(elem, act_elem, impl_params, inst_origins, bindings)
        }
        TypePat::App { base, args } => {
            let sname = match &canon_actual {
                Type::Struct(s) | Type::Enum(s) => s,
                _ => return false,
            };
            let Some((orig_base, orig_args)) = inst_origins.get(sname) else {
                return false;
            };
            if orig_base != base || orig_args.len() != args.len() {
                return false;
            }
            for (sub_pat, orig_arg) in args.iter().zip(orig_args.iter()) {
                match (sub_pat, orig_arg) {
                    (TypePat::Param(pname), GenericArg::ConstArg { ty, val })
                        if impl_params.iter().any(
                            |p| matches!(p, GenericParam::ConstParam { name, .. } if name == pname),
                        ) =>
                    {
                        let carg = GenericArg::ConstArg {
                            ty: ty.clone(),
                            val: val.clone(),
                        };
                        if let Some(existing) = bindings.get(pname) {
                            if existing != &carg {
                                return false;
                            }
                        } else {
                            bindings.insert(pname.clone(), carg);
                        }
                    }
                    (_, GenericArg::TypeArg(sub_ty)) => {
                        if !try_match_type_pat_strict(
                            sub_pat,
                            sub_ty,
                            impl_params,
                            inst_origins,
                            bindings,
                        ) {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
            true
        }
    }
}

/// Evaluates a `TypePat` into a concrete `Type` given `type_env` and `const_env` (used for generic trait bounds)!
pub fn resolve_type_pat_in_env(
    pat: &TypePat,
    type_env: &HashMap<String, Type>,
) -> Option<Type> {
    match pat {
        TypePat::Concrete(t) => Some(t.clone()),
        TypePat::Param(n) => {
            if let Some(t) = type_env.get(n) {
                return Some(t.clone());
            }
            if n == "f32" {
                return Some(Type::F32);
            }
            if n == "f64" {
                return Some(Type::float());
            }
            if let Some(bty) = parse_zig_bitint_name(n) {
                return Some(bty);
            }
            Some(Type::Struct(n.clone()))
        }
        TypePat::Ref(elem)=>Some(Type::Ref(Box::new(resolve_type_pat_in_env(elem,type_env)?))),
        TypePat::Slice { elem, mutable } => Some(Type::Slice {
            elem: Box::new(resolve_type_pat_in_env(elem, type_env)?),
            mutable: *mutable,
        }),
        TypePat::Array(elem, ArrayLenPat::ConstVal(n)) => {
            Some(Type::Array(Box::new(resolve_type_pat_in_env(elem, type_env)?), *n))
        }
        _ => None,
    }
}

/// Seeds the zero-vtable Golda `v0.9.0` Prelude Traits (`Eq`, `Ord`, `Hash`, `Default`).
pub fn build_prelude_traits() -> HashMap<String, TraitDef> {
    let sp = Span::new(0, 0);
    let self_pat = TypePat::Param("Self".to_string());
    let mut out = HashMap::new();

    // 1. `trait Eq`
    out.insert(
        "Eq".to_string(),
        TraitDef {
            name: "Eq".to_string(),
            params: Vec::new(),
            methods: vec![
                TraitMethodSpec {
                    name: "eq".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(TypePat::Concrete(Type::Bool)),
                    default_fn_tail_src: None,
                    is_pure_kw: false,
                    span: sp,
                },
                TraitMethodSpec {
                    name: "ne".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(TypePat::Concrete(Type::Bool)),
                    default_fn_tail_src: Some(
                        "(self: Self, other: Self) -> bool { return not self.eq(other) }"
                            .to_string(),
                    ),
                    is_pure_kw: false,
                    span: sp,
                },
            ],
            span: sp,
        },
    );

    // 2. `trait Ord` (`cmp` returns `< 0`, `0`, or `> 0`; provides default `lt`, `le`, `gt`, `ge`, `min_val`, `max_val`!)
    out.insert(
        "Ord".to_string(),
        TraitDef {
            name: "Ord".to_string(),
            params: Vec::new(),
            methods: vec![
                TraitMethodSpec {
                    name: "cmp".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(TypePat::Concrete(Type::int())),
                    default_fn_tail_src: None,
                    is_pure_kw: false,
                    span: sp,
                },
                TraitMethodSpec {
                    name: "lt".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(TypePat::Concrete(Type::Bool)),
                    default_fn_tail_src: Some(
                        "(self: Self, other: Self) -> bool { return self.cmp(other) < 0 }"
                            .to_string(),
                    ),
                    is_pure_kw: false,
                    span: sp,
                },
                TraitMethodSpec {
                    name: "le".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(TypePat::Concrete(Type::Bool)),
                    default_fn_tail_src: Some(
                        "(self: Self, other: Self) -> bool { return self.cmp(other) <= 0 }"
                            .to_string(),
                    ),
                    is_pure_kw: false,
                    span: sp,
                },
                TraitMethodSpec {
                    name: "gt".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(TypePat::Concrete(Type::Bool)),
                    default_fn_tail_src: Some(
                        "(self: Self, other: Self) -> bool { return self.cmp(other) > 0 }"
                            .to_string(),
                    ),
                    is_pure_kw: false,
                    span: sp,
                },
                TraitMethodSpec {
                    name: "ge".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(TypePat::Concrete(Type::Bool)),
                    default_fn_tail_src: Some(
                        "(self: Self, other: Self) -> bool { return self.cmp(other) >= 0 }"
                            .to_string(),
                    ),
                    is_pure_kw: false,
                    span: sp,
                },
                TraitMethodSpec {
                    name: "min_val".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(self_pat.clone()),
                    default_fn_tail_src: Some(
                        "(self: Self, other: Self) -> Self { if self.cmp(other) <= 0 { return self } return other }"
                            .to_string(),
                    ),
                    is_pure_kw: false,
                    span: sp,
                },
                TraitMethodSpec {
                    name: "max_val".to_string(),
                    has_self: true,
                    fn_params: Vec::new(),
                    param_pats: vec![
                        ("self".to_string(), self_pat.clone(), false),
                        ("other".to_string(), self_pat.clone(), false),
                    ],
                    ret_pat: Some(self_pat.clone()),
                    default_fn_tail_src: Some(
                        "(self: Self, other: Self) -> Self { if self.cmp(other) >= 0 { return self } return other }"
                            .to_string(),
                    ),
                    is_pure_kw: false,
                    span: sp,
                },
            ],
            span: sp,
        },
    );

    // 3. `trait Hash`
    out.insert(
        "Hash".to_string(),
        TraitDef {
            name: "Hash".to_string(),
            params: Vec::new(),
            methods: vec![TraitMethodSpec {
                name: "hash".to_string(),
                has_self: true,
                fn_params: Vec::new(),
                param_pats: vec![("self".to_string(), self_pat.clone(), false)],
                ret_pat: Some(TypePat::Concrete(Type::int())),
                default_fn_tail_src: None,
                is_pure_kw: false,
                span: sp,
            }],
            span: sp,
        },
    );

    // 4. `trait Default` (associated constructor `T::default() -> Self`!)
    out.insert(
        "Default".to_string(),
        TraitDef {
            name: "Default".to_string(),
            params: Vec::new(),
            methods: vec![TraitMethodSpec {
                name: "default".to_string(),
                has_self: false,
                fn_params: Vec::new(),
                param_pats: Vec::new(),
                ret_pat: Some(self_pat),
                default_fn_tail_src: None,
                is_pure_kw: false,
                span: sp,
            }],
            span: sp,
        },
    );

    // Structural derives expose ordinary statically dispatched interfaces.
    let method = |name: &str, has_self: bool, extra: Vec<(String, TypePat, bool)>, ret: Type| {
        let mut ps = if has_self { vec![("self".into(), TypePat::Param("Self".into()), false)] } else { Vec::new() };
        ps.extend(extra);
        TraitMethodSpec { name: name.into(), has_self, fn_params: Vec::new(), param_pats: ps,
            ret_pat: Some(TypePat::Concrete(ret)), default_fn_tail_src: None, is_pure_kw: false, span: sp }
    };
    out.insert("Debug".into(), TraitDef { name: "Debug".into(), params: Vec::new(), span: sp, methods: vec![
        method("debug_name", true, vec![], Type::Str),
        method("print_debug", true, vec![], Type::Void),
    ] });
    out.insert("Binary".into(), TraitDef { name: "Binary".into(), params: Vec::new(), span: sp, methods: vec![
        method("wire_size", false, vec![], Type::int()),
        method("wire_checksum", true, vec![], Type::int()),
        method("binary_len", true, vec![], Type::int()),
        method("write_binary", true, vec![("out".into(), TypePat::Slice {
            elem: Box::new(TypePat::Concrete(Type::BitInt { signed: false, bits: 8 })), mutable: true }, false)], Type::int()),
    ] });

    out
}

/// Checks whether a built-in primitive or unit enum automatically implements a prelude trait (`Eq`, `Ord`, `Hash`, `Default`).
pub fn builtin_type_satisfies_prelude_trait(ty: &Type, trait_name: &str) -> bool {
    match trait_name {
        "Eq" | "Ord" | "Hash" => matches!(
            ty,
            Type::Int(_)
                | Type::BitInt { .. }
                | Type::Float(_)
                | Type::F32
                | Type::Bool
                | Type::Str
                | Type::Enum(_)
        ),
        "Default" => matches!(
            ty,
            Type::Int(_) | Type::BitInt { .. } | Type::Float(_) | Type::F32 | Type::Bool | Type::Str
        ),
        _ => false,
    }
}

/// Synthesizes the zero-cost monomorphized method tail `(params) -> Ret { ... }` for prelude traits on primitives!
pub fn builtin_prelude_method_tail_src(ty: &Type, method_name: &str) -> Option<(bool, String)> {
    let canon = canonicalize_receiver_type(ty);
    match (&canon, method_name) {
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_),
            "eq",
        ) => Some((
            true,
            "(self: Self, other: Self) -> bool { return self == other }".to_string(),
        )),
        (Type::Str, "eq") => Some((
            true,
            "(self: Self, other: Self) -> bool { return str_eq(self, other) }".to_string(),
        )),
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_)
            | Type::Str,
            "ne",
        ) => Some((
            true,
            "(self: Self, other: Self) -> bool { return not self.eq(other) }".to_string(),
        )),
        (Type::Int(_) | Type::BitInt { .. } | Type::Float(_) | Type::F32 | Type::Enum(_), "cmp") => {
            Some((
                true,
                "(self: Self, other: Self) -> int { if self < other { return -1 } if self > other { return 1 } return 0 }".to_string(),
            ))
        }
        (Type::Bool, "cmp") => Some((
            true,
            "(self: Self, other: Self) -> int { if self == other { return 0 } if self { return 1 } return -1 }".to_string(),
        )),
        (Type::Str, "cmp") => Some((
            true,
            "(self: Self, other: Self) -> int { let la = str_len(self); let lb = str_len(other); let mut n = la; if lb < n { n = lb } let mut i = 0; while i < n { let ba = str_byte_at(self, i); let bb = str_byte_at(other, i); if ba < bb { return -1 } if ba > bb { return 1 } i += 1 } if la < lb { return -1 } if la > lb { return 1 } return 0 }".to_string(),
        )),
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_)
            | Type::Str,
            "lt",
        ) => Some((
            true,
            "(self: Self, other: Self) -> bool { return self.cmp(other) < 0 }".to_string(),
        )),
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_)
            | Type::Str,
            "le",
        ) => Some((
            true,
            "(self: Self, other: Self) -> bool { return self.cmp(other) <= 0 }".to_string(),
        )),
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_)
            | Type::Str,
            "gt",
        ) => Some((
            true,
            "(self: Self, other: Self) -> bool { return self.cmp(other) > 0 }".to_string(),
        )),
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_)
            | Type::Str,
            "ge",
        ) => Some((
            true,
            "(self: Self, other: Self) -> bool { return self.cmp(other) >= 0 }".to_string(),
        )),
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_)
            | Type::Str,
            "min_val",
        ) => Some((
            true,
            "(self: Self, other: Self) -> Self { if self.cmp(other) <= 0 { return self } return other }"
                .to_string(),
        )),
        (
            Type::Int(_)
            | Type::BitInt { .. }
            | Type::Float(_)
            | Type::F32
            | Type::Bool
            | Type::Enum(_)
            | Type::Str,
            "max_val",
        ) => Some((
            true,
            "(self: Self, other: Self) -> Self { if self.cmp(other) >= 0 { return self } return other }"
                .to_string(),
        )),
        (Type::Int(_), "hash") => Some((
            true,
            "(self: Self) -> int { return splitmix64(self) }".to_string(),
        )),
        (Type::BitInt { .. } | Type::Enum(_), "hash") => Some((
            true,
            "(self: Self) -> int { return splitmix64(int(self)) }".to_string(),
        )),
        (Type::Bool, "hash") => Some((
            true,
            "(self: Self) -> int { if self { return splitmix64(1) } return splitmix64(0) }"
                .to_string(),
        )),
        (Type::Float(_), "hash") => Some((
            true,
            "(self: Self) -> int { return splitmix64(float_to_bits(self)) }".to_string(),
        )),
        (Type::F32, "hash") => Some((
            true,
            "(self: Self) -> int { return splitmix64(float_to_bits(float(self))) }".to_string(),
        )),
        (Type::Str, "hash") => Some((
            true,
            "(self: Self) -> int { return str_hash64(self) }".to_string(),
        )),
        (Type::Int(_), "default") => Some((false, "() -> Self { return 0 }".to_string())),
        (Type::BitInt { .. }, "default") => {
            Some((false, "() -> Self { return Self(0) }".to_string()))
        }
        (Type::Float(_), "default") => Some((false, "() -> Self { return 0.0 }".to_string())),
        (Type::F32, "default") => Some((false, "() -> Self { return f32(0.0) }".to_string())),
        (Type::Bool, "default") => Some((false, "() -> Self { return false }".to_string())),
        (Type::Str, "default") => Some((false, "() -> Self { return \"\" }".to_string())),
        _ => None,
    }
}
