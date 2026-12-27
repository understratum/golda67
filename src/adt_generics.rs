//! Golda v0.8.0 Algebraic Data Types (Tagged Unions), Monomorphized Generics,
//! Hindley–Milner-lite Call-Site Type Unification, and Scoped `defer` / `errdefer`.

use std::collections::HashMap;

use crate::ast::{ComptimeVal, Interval, StructDef, Type};
use crate::diag::Diagnostic;
use crate::span::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitBound {
    pub trait_name: String,
    pub args: Vec<TypePat>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenericParam {
    TypeParam {
        name: String,
        bounds: Vec<TraitBound>,
    },
    ConstParam {
        name: String,
        ty: Type,
    },
}

impl GenericParam {
    pub fn unbounded(name: impl Into<String>) -> Self {
        GenericParam::TypeParam {
            name: name.into(),
            bounds: Vec::new(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            GenericParam::TypeParam { name: n, .. }
            | GenericParam::ConstParam { name: n, .. } => n,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GenericArg {
    TypeArg(Type),
    ConstArg { ty: Type, val: ComptimeVal },
}

pub fn mangle_type(ty: &Type) -> String {
    match ty {
        Type::Int(iv) => {
            if iv.lo == Interval::MIN_I64 && iv.hi == Interval::MAX_I64 {
                "int".to_string()
            } else {
                let lo_s = if iv.lo < 0 {
                    format!("m{}", iv.lo.unsigned_abs())
                } else {
                    format!("{}", iv.lo)
                };
                let hi_s = if iv.hi < 0 {
                    format!("m{}", iv.hi.unsigned_abs())
                } else {
                    format!("{}", iv.hi)
                };
                format!("int_{lo_s}_{hi_s}")
            }
        }
        Type::BitInt { signed, bits } => {
            format!("{}{bits}", if *signed { 'i' } else { 'u' })
        }
        Type::Float(_) => "f64".to_string(),
        Type::F32 => "f32".to_string(),
        Type::I64x4 => "i64x4".to_string(),
        Type::F64x4 => "f64x4".to_string(),
        Type::Bool => "bool".to_string(),
        Type::Str => "str".to_string(),
        Type::Ref(t)=>format!("Ref_{}",mangle_type(t)),
        Type::Void => "void".to_string(),
        Type::OwnedBuf => "OwnedBuf".to_string(),
        Type::MappedPages => "MappedPages".to_string(),
        Type::ScopedFutexWord => "InternalScopedFutexWord".to_string(),
        Type::ScopedFutexParticipant => "InternalScopedFutexParticipant".to_string(),
        Type::DmaBuf => "DmaBuf".to_string(),
        Type::DmaInFlight => "DmaInFlight".to_string(),
        Type::DeviceCap(d) => format!("Dev_{d}"),
        Type::IrqCap(i) => format!("Irq_{i}"),
        Type::Array(elem, len) => format!("Arr_{len}_{}", mangle_type(elem)),
        Type::Slice { elem, mutable } => {
            format!(
                "{}_{}",
                if *mutable { "MutSlice" } else { "Slice" },
                mangle_type(elem)
            )
        }
        Type::AbiWord {view,lane}=>format!("__lane_{lane}_{}",view.display()),
        Type::Sret(s)=>format!("__out_{s}"),
        Type::Future(inner, _)=>format!("Fut_{}", mangle_type(inner)),
        Type::Chan(inner, ph)=>format!("Chan_{}{}", match ph { crate::ast::ChanPhase::Open => "O", crate::ast::ChanPhase::Closed => "C" }, mangle_type(inner)),
        Type::Struct(s) | Type::Enum(s) => s.clone(),
    }
}

pub fn mangle_generic_name(base: &str, args: &[GenericArg]) -> String {
    let mut out = String::from(base);
    for a in args {
        out.push_str("__");
        match a {
            GenericArg::TypeArg(t) => out.push_str(&mangle_type(t)),
            GenericArg::ConstArg { val, .. } => match val {
                ComptimeVal::Int(v) => {
                    if *v < 0 {
                        out.push_str(&format!("cm{}", v.unsigned_abs()));
                    } else {
                        out.push_str(&format!("c{v}"));
                    }
                }
                ComptimeVal::Bool(b) => out.push_str(if *b { "ctrue" } else { "cfalse" }),
                _ => out.push_str("cval"),
            },
        }
    }
    out
}

pub fn display_generic_name(base: &str, args: &[GenericArg]) -> String {
    let parts: Vec<String> = args
        .iter()
        .map(|a| match a {
            GenericArg::TypeArg(t) => t.display(),
            GenericArg::ConstArg { val, .. } => match val {
                ComptimeVal::Int(v) => format!("{v}"),
                ComptimeVal::Bool(b) => format!("{b}"),
                _ => "const".to_string(),
            },
        })
        .collect();
    format!("{base}[{}]", parts.join(", "))
}

#[derive(Debug, Clone)]
pub struct GenericStructTemplate {
    pub name: String,
    pub params: Vec<GenericParam>,
    /// Source slice starting at `{` through matching `}`
    pub body_src: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct GenericEnumTemplate {
    pub name: String,
    pub params: Vec<GenericParam>,
    /// Source slice starting at `{` through matching `}`
    pub body_src: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrayLenPat {
    ConstVal(usize),
    ConstParam(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypePat {
    Param(String),
    Concrete(Type),
    /// Deferred type-level @fn; evaluated after generic bindings are installed.
    Computed(String),
    Ref(Box<TypePat>),
    Array(Box<TypePat>, ArrayLenPat),
    Slice { elem: Box<TypePat>, mutable: bool },
    App { base: String, args: Vec<TypePat> },
}

#[derive(Debug, Clone)]
pub struct GenericFnTemplate {
    pub name: String,
    pub params: Vec<GenericParam>,
    pub param_pats: Vec<(String, TypePat, bool)>, // `(pname, pat, is_comptime)`
    pub ret_pat: Option<TypePat>,
    /// Source slice starting at `(` of parameter list through closing `}` of function body!
    pub fn_tail_src: String,
    pub is_pure_kw: bool,
    pub is_irq_safe_kw: bool,
    pub is_async_kw: bool,
    pub fn_span: Span,
    pub name_span: Span,
}

/// Unifies a generic `TypePat` with an actual `Type`, populating `inferred`!
pub fn unify_type_pat(
    pat: &TypePat,
    actual: &Type,
    param_kinds: &[GenericParam],
    inst_origins: &HashMap<String, (String, Vec<GenericArg>)>,
    inferred: &mut HashMap<String, GenericArg>,
) {
    match pat {
        TypePat::Param(pname) => {
            if param_kinds
                .iter()
                .any(|p| matches!(p, GenericParam::TypeParam { name: n, .. } if n == pname))
            {
                // Widen singleton integer literal refinements (`int[42..42]` -> `int`) during generic inference!
                let widened = match actual {
                    Type::Int(_) => Type::int(),
                    other => other.clone(),
                };
                inferred
                    .entry(pname.clone())
                    .or_insert(GenericArg::TypeArg(widened));
            }
        }
        TypePat::Concrete(_) | TypePat::Computed(_) => {}
        TypePat::Array(elem_pat, len_pat) => {
            if let Type::Array(act_elem, act_len) = actual {
                unify_type_pat(elem_pat, act_elem, param_kinds, inst_origins, inferred);
                if let ArrayLenPat::ConstParam(cname) = len_pat {
                    inferred.entry(cname.clone()).or_insert(GenericArg::ConstArg {
                        ty: Type::int(),
                        val: ComptimeVal::Int(*act_len as i64),
                    });
                }
            }
        }
        TypePat::Ref(elem)=>{if let Type::Ref(actual)=actual {unify_type_pat(elem,actual,param_kinds,inst_origins,inferred);}},
        TypePat::Slice { elem, .. } => {
            if let Type::Slice { elem: act_elem, .. } = actual {
                unify_type_pat(elem, act_elem, param_kinds, inst_origins, inferred);
            } else if let Type::Array(act_elem, _) = actual {
                unify_type_pat(elem, act_elem, param_kinds, inst_origins, inferred);
            }
        }
        TypePat::App { base, args } => {
            let sname_opt = match actual {
                Type::Struct(s) | Type::Enum(s) => Some(s),
                _ => None,
            };
            if let Some(sname) = sname_opt {
                if let Some((orig_base, orig_args)) = inst_origins.get(sname) {
                    if orig_base == base && orig_args.len() == args.len() {
                        for (sub_pat, orig_arg) in args.iter().zip(orig_args.iter()) {
                            match (sub_pat, orig_arg) {
                                (TypePat::Param(pname), GenericArg::ConstArg { ty, val }) => {
                                    inferred.entry(pname.clone()).or_insert(
                                        GenericArg::ConstArg {
                                            ty: ty.clone(),
                                            val: val.clone(),
                                        },
                                    );
                                }
                                (_, GenericArg::TypeArg(sub_ty)) => {
                                    unify_type_pat(
                                        sub_pat,
                                        sub_ty,
                                        param_kinds,
                                        inst_origins,
                                        inferred,
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogicalField {
    pub name: String,
    pub ty: Type,
    pub qword_offset: usize,
    pub qword_len: usize,
}

#[derive(Debug, Clone)]
pub struct LogicalStructDef {
    pub name: String,
    pub logical_fields: Vec<LogicalField>,
}

#[derive(Debug, Clone)]
pub enum AdtKind {
    User,
    Option { some_ty: Type },
    Result { ok_ty: Type, err_ty: Type },
}

#[derive(Debug, Clone)]
pub struct AdtVariant {
    pub name: String,
    pub tag: i64,
    pub payload_tys: Vec<Type>,
    /// For each payload `j` in `0..payload_tys.len()`, the flat 1-qword field indices inside `StructDef`!
    pub payload_field_indices: Vec<Vec<usize>>,
}

#[derive(Debug, Clone)]
pub struct AdtDef {
    pub name: String,
    pub display_name: String,
    pub kind: AdtKind,
    pub variants: Vec<AdtVariant>,
}

/// Flattens any value `Type` (`int`, `bool`, `float`, `BitInt`, `Enum`, `OwnedBuf`, or nested `Type::Struct`)
/// into 1-qword leaf scalar types for zero-overhead `StructDef` / `AdtDef` SROA scalarization!
fn contains_linear_type(ty:&Type,structs:&[StructDef])->bool {
    let mut pending=vec![ty];let mut seen=std::collections::HashSet::new();
    while let Some(ty)=pending.pop(){
        if ty.is_linear(){return true;}
        match ty {
            Type::Struct(name)=>if seen.insert(name.as_str()){
                if let Some(def)=structs.iter().find(|s|s.name==*name){pending.extend(def.fields.iter().map(|(_,field)|field));}
            },
            Type::Array(elem,_)|Type::Slice {elem,..}=>pending.push(elem),
            _=>{}
        }
    }
    false
}

pub fn flatten_value_type_to_scalars(
    ty: &Type,
    structs: &[StructDef],
    span: Span,
    ctx_name: &str,
) -> Result<Vec<Type>, Diagnostic> {
    match ty {
        Type::Int(_)
        | Type::BitInt { .. }
        | Type::Float(_)
        | Type::F32
        | Type::Bool
        | Type::Enum(_)
        | Type::OwnedBuf
        | Type::MappedPages
        | Type::ScopedFutexWord
        | Type::ScopedFutexParticipant
        | Type::DmaBuf
        | Type::DmaInFlight
        | Type::DeviceCap(_)
        | Type::IrqCap(_) => Ok(vec![ty.clone()]),
        // v0.9 Zero-Copy Fat Pointers (`str` & immutable `&[T]`): decompose into 2 scalar qwords `(ptr, len)`
        // so `Option[str]`, `Result[str, E]`, `Option[&[T]]`, and structs containing slices scalarize into CPU registers!
        Type::Str | Type::Ref(_) | Type::Slice { mutable: false, .. } => Ok(vec![Type::AbiWord {view:Box::new(ty.clone()),lane:0},Type::AbiWord {view:Box::new(ty.clone()),lane:1}]),
        Type::Slice {
            elem,
            mutable: true,
        } => Err(Diagnostic::error(
            "E0601",
            format!(
                "mutable slice `&mut [{}]` cannot be stored inside `{ctx_name}` (zero-aliasing safety permits immutable `str` and `&[T]` views in structs/ADTs, not `&mut [T]`)",
                elem.display()
            ),
            span,
            "mutable slice disallowed in aggregate",
        )
        .with_fix(format!(
            "use an immutable zero-copy slice `&[{}]` inside `{ctx_name}`, or pass `&mut [{}]` directly as a function parameter",
            elem.display(),
            elem.display()
        ))),
        Type::Array(elem, len) if *len <= 64 => {
            if contains_linear_type(elem,structs){return Err(Diagnostic::error("E0601",format!("array field containing a linear resource cannot be stored inside `{ctx_name}` yet"),span,"per-element ownership tracking is not implemented"));}
            let sub = flatten_value_type_to_scalars(elem, structs, span, ctx_name)?;
            let mut out = Vec::with_capacity(sub.len() * (*len));
            for _ in 0..*len {
                out.extend(sub.iter().cloned());
            }
            Ok(out)
        }
        Type::Struct(sname) => {
            let Some(sdef) = structs.iter().find(|s| s.name == *sname) else {
                return Err(Diagnostic::error(
                    "E0012",
                    format!("unknown struct or ADT `{sname}` in `{ctx_name}`"),
                    span,
                    "type not found",
                ));
            };
            Ok(sdef.fields.iter().map(|(_, ft)| ft.clone()).collect())
        }
        other => Err(Diagnostic::error(
            "E0601",
            format!(
                "type `{}` cannot be stored by value inside `{ctx_name}` (value structs & ADTs require fixed scalar/ADT fields)",
                other.display()
            ),
            span,
            "non-scalar fat/void type in value aggregate",
        )
        .with_fix("store scalar integers, floats, booleans, enums, structs, or nested ADTs (`Option`/`Result`)")),
    }
}

fn scalar_slot_compat(slot_ty: &Type, leaf_ty: &Type) -> bool {
    if slot_ty.is_linear() || leaf_ty.is_linear() {
        return false;
    }
    match (slot_ty, leaf_ty) {
        (
            Type::Int(_),
            Type::Int(_) | Type::Bool | Type::Enum(_) | Type::BitInt { .. },
        ) => true,
        (Type::Float(_), Type::Float(_) | Type::F32) => true,
        _ => false,
    }
}

fn canonical_slot_ty(leaf_ty: &Type) -> Type {
    match leaf_ty {
        Type::Int(_) | Type::Bool | Type::Enum(_) | Type::BitInt { .. } => Type::int(),
        Type::Float(_) | Type::F32 => Type::float(),
        other => other.clone(),
    }
}

/// Builds a compact tagged-union `StructDef` + `AdtDef` from parsed `(variant_name, payload_tys)`!
/// Field `0` is ALWAYS `("__tag", int[0..K-1])`, and payload scalar qwords are reused across
/// disjoint variants so `Option[int]` and `Result[int, int]` are both just 2 qwords (`16 bytes`)!
pub fn build_adt_and_struct(
    name: String,
    display_name: String,
    kind: AdtKind,
    raw_variants: Vec<(String, Vec<Type>)>,
    structs: &[StructDef],
    span: Span,
) -> Result<(StructDef, AdtDef), Diagnostic> {
    let k = raw_variants.len().max(1);
    let tag_ty = Type::Int(Interval::range(0, (k as i128) - 1));
    let mut struct_fields: Vec<(String, Type)> = vec![("__tag".to_string(), tag_ty)];
    let mut adt_variants = Vec::with_capacity(raw_variants.len());

    for (v_idx, (vname, payload_tys)) in raw_variants.into_iter().enumerate() {
        let mut used_in_this_variant = vec![false; struct_fields.len()];
        used_in_this_variant[0] = true; // `__tag`
        let mut payload_field_indices = Vec::with_capacity(payload_tys.len());

        for pty in &payload_tys {
            if contains_linear_type(pty, structs) && !matches!(pty, Type::MappedPages) {
                return Err(Diagnostic::error("E0601", format!("linear resource payloads are not supported inside tagged union `{display_name}::{vname}`"), span, "inactive variants require conditional ownership tracking"));
            }
            let leaves =
                flatten_value_type_to_scalars(pty, structs, span, &format!("{display_name}::{vname}"))?;
            let mut indices_for_payload = Vec::with_capacity(leaves.len());
            for leaf in &leaves {
                let mut reused = None;
                for f_idx in 1..struct_fields.len() {
                    if !used_in_this_variant[f_idx]
                        && scalar_slot_compat(&struct_fields[f_idx].1, leaf)
                    {
                        reused = Some(f_idx);
                        break;
                    }
                }
                let chosen = if let Some(idx) = reused {
                    used_in_this_variant[idx] = true;
                    idx
                } else {
                    let idx = struct_fields.len();
                    struct_fields.push((format!("__v{idx}"), canonical_slot_ty(leaf)));
                    used_in_this_variant.push(true);
                    idx
                };
                indices_for_payload.push(chosen);
            }
            payload_field_indices.push(indices_for_payload);
        }

        adt_variants.push(AdtVariant {
            name: vname,
            tag: v_idx as i64,
            payload_tys,
            payload_field_indices,
        });
    }

    let sdef = StructDef {
        name: name.clone(),
        fields: struct_fields,
        span,
    };
    let adt = AdtDef {
        name,
        display_name,
        kind,
        variants: adt_variants,
    };
    Ok((sdef, adt))
}

pub fn default_zero_sir_for_scalar(ty: &Type) -> crate::ast::SirExpr {
    match ty {
        Type::Float(_) | Type::F32 => crate::ast::SirExpr::FloatBits(0),
        Type::Bool => crate::ast::SirExpr::Bool(false),
        Type::Str | Type::Ref(_) | Type::Slice { .. } => crate::ast::SirExpr::StdCall {
            func: crate::stdlib::StdFn::FatPtrMake,
            args: vec![crate::ast::SirExpr::Int(0), crate::ast::SirExpr::Int(0)],
        },
        _ => crate::ast::SirExpr::Int(0),
    }
}

#[derive(Debug, Clone)]
pub struct DeferEntry {
    pub scope_depth: usize,
    pub is_errdefer: bool,
    pub body_src: String,
    pub span: Span,
    // Offset of body_src within the source being parsed; used for diagnostics.
    pub body_start: u32,
}
