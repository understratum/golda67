use std::collections::{HashMap, HashSet};
use std::time::Instant;

use crate::ast::{
    BinOp, CompiledProgram, ComptimeVal, EnumDef, Interval, LocalSlot, OptTier, ReduceOp,
    SirCfgTerm, SirExpr, SirFunc, SirStmt, StructDef, SuperoptReport, TargetOs, Type, UnaryOp,
};
use crate::cpu::CpuFeatures;
use crate::diag::{suggest_closest, Diagnostic};
use crate::hw_safety::{self, ContractClause, DeviceDef, IrqControllerDef, RegDef, RegMode, Truth};
use crate::lexer::{Lexer, Token, TokenKind};
use crate::span::Span;
use crate::stdlib::StdFn;

thread_local! { static CTFE_CALL_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
struct CtfeCallGuard;
impl CtfeCallGuard {
    fn enter(span:Span)->Result<Self,Diagnostic> {
        CTFE_CALL_DEPTH.with(|d| {
            if d.get()>=32 {
                Err(Diagnostic::error("E0903","comptime SIR call depth exceeds 32",span,"bounded evaluator recursion")
                    .with_fix("rewrite recursive comptime evaluation as a bounded loop"))
            } else { d.set(d.get()+1); Ok(Self) }
        })
    }
}
impl Drop for CtfeCallGuard {
    fn drop(&mut self) { CTFE_CALL_DEPTH.with(|d|d.set(d.get()-1)); }
}

#[derive(Debug, Clone)]
enum Ownership {
    Copyable,
    Alive { created_at: Span },
    Moved { moved_at: Span },
    /// A value aggregate owns each listed qword independently. This supports
    /// field moves without making sibling scalar fields linear.
    Fields(Vec<(usize, Ownership)>),
}

#[derive(Debug, Clone)]
struct VarBinding {
    name: String,
    slot: usize,
    ty: Type,
    declared_ty: Type,
    mutable: bool,
    is_loop_induction: bool,
    ownership: Ownership,
    scope_depth: usize,
    comptime_val: Option<ComptimeVal>,
}

#[derive(Debug, Clone)]
struct FnSig {
    #[allow(dead_code)]
    name: String,
    params: Vec<(String, Type)>,
    comptime_params: Vec<bool>,
    ret_ty: Type,
    is_pure: bool,
    is_irq_safe: bool,
    is_futamura_specialized: bool,
    requires: Vec<ContractClause>,
    ensures: Vec<ContractClause>,
}

// Temporary B0 declaration ledger. Retire into Golda semantic/symbol phases.
// Generic bodies may refer to bindings from an enclosing specialization.
// Sorted snapshots make hash/equality independent of HashMap iteration order.

#[derive(Clone, PartialEq, Eq, Hash)]
struct GenericFnContext {
    const_context: u128,
    type_bindings: Vec<(String, Type)>,
    const_bindings: Vec<(String, ComptimeVal)>,
}

// Bindings to already-generated monomorphizations, not cached analysis results.
type DeferredGenericBindings = HashMap<(String, Vec<crate::adt_generics::GenericArg>), String>;

#[derive(Clone)]
struct FunctionDeclaration {
    signature: FnSig,
    declared_pure: bool,
    defined: bool,
    span: Span,
}
impl FnSig {
    fn declaration_matches(&self, other: &Self) -> bool {
        // Alpha-equivalence of contract parameter names; exact expression trees,
        // not a theorem proving/reordering pass. Ignore spans/source formatting.
        fn contracts(sig: &FnSig, clauses: &[ContractClause], post: bool) -> Vec<Vec<String>> {
            use hw_safety::ContractExpr as C;
            clauses.iter().map(|clause| {
                let mut key=Vec::new(); let mut stack=vec![&clause.expr];
                while let Some(e)=stack.pop() {match e {
                    C::Int(n)=>key.push(format!("i:{n}")),
                    C::Bool(b)=>key.push(format!("b:{b}")),
                    C::Var(name)=>key.push(if post && name=="result" && !matches!(sig.ret_ty,Type::Void) {"return".to_string()}else if let Some(i)=sig.params.iter().position(|(p,_)|p==name){format!("p:{i}")}else{format!("v:{name}")}),
                    C::Unary {op,expr}=>{key.push(format!("u:{op:?}"));stack.push(expr);},
                    C::Binary {op,lhs,rhs}=>{key.push(format!("o:{op:?}"));stack.push(rhs);stack.push(lhs);},
                }} key
            }).collect()
        }
        self.params.len()==other.params.len()
            && self.params.iter().zip(&other.params).all(|((_,a),(_,b))|a==b)
            && self.comptime_params==other.comptime_params && self.ret_ty==other.ret_ty
            && self.is_irq_safe==other.is_irq_safe
            && contracts(self,&self.requires,false)==contracts(other,&other.requires,false)
            && contracts(self,&self.ensures,true)==contracts(other,&other.ensures,true)
    }
}

#[derive(Debug, Clone)]
struct MacroDef {
    params: Vec<String>,
    body_src: String,
    is_expr: bool,
}

#[derive(Debug, Clone)]
struct ExprOut {
    sir: SirExpr,
    ty: Type,
    comptime: Option<ComptimeVal>,
    refine_facts_true: Vec<RefineFact>,
    refine_facts_false: Vec<RefineFact>,
}

impl ExprOut {
    fn simple(sir: SirExpr, ty: Type, comptime: Option<ComptimeVal>) -> Self {
        Self {
            sir,
            ty,
            comptime,
            refine_facts_true: Vec::new(),
            refine_facts_false: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RefineFact {
    slot: usize,
    min_lo: Option<i128>,
    max_hi: Option<i128>,
    exact: Option<i128>,
    not_equal: Option<i128>,
}

#[derive(Debug, Clone)]
enum UserAtFnDef {
    /// Untyped hygienic template `@fn name(p1, p2) => expr` or `@fn name(p1) { ... }` (usable in expressions, statements, and type positions!)
    Template {
        params: Vec<String>,
        body_src: String,
        is_expr: bool,
    },
    /// Typed `@fn name(p1: T1, ...) -> Ret { ... }` or `comptime fn @name(...) -> Ret { ... }`
    /// Evaluates body at compile time with parameter bindings when args are constant (mapping `@comptime_assert`/`@compile_error` to caller span!)
    /// and falls back to a cached ordinary `SirFunc` when called on runtime values.
    Typed {
        params: Vec<(String, String, bool)>, // (name, type_src, is_comptime_kw)
        ret_type_src: Option<String>,
        tail_src: String, // `(p1: T1, ...) -> Ret { ... }` for lazy runtime instantiation
        body_src: String, // `{ ... }` for direct comptime specialization
        force_comptime: bool,
        runtime_fn_cache: Option<String>,
    },
}

thread_local! {
    // Recursive template/projection preflight is speculative. Limit re-entry
    // independently per compiler thread and restore it on every return.
    static FUTAMURA_PREFLIGHT_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct FutamuraPreflightGuard;
impl FutamuraPreflightGuard {
    fn enter() -> Option<Self> {
        FUTAMURA_PREFLIGHT_DEPTH.with(|depth| {
            if depth.get() >= 16 { None } else { depth.set(depth.get() + 1); Some(Self) }
        })
    }
}
impl Drop for FutamuraPreflightGuard {
    fn drop(&mut self) {
        FUTAMURA_PREFLIGHT_DEPTH.with(|depth| depth.set(depth.get() - 1));
    }
}

struct DeferredDeclContext {
    impl_blocks: Vec<crate::traits::ImplBlockRecord>,
    functions: HashSet<String>,
    constants: HashMap<String, ComptimeVal>,
    types: HashSet<String>,
}

struct DeferredScalarFunction {
    lexer: Lexer,
    fn_span: Span,
    name_span: Span,
    is_pure: bool,
    is_async: bool,
    // At declaration these names resolved to ordinary functions, not macros.
    called_functions: HashSet<String>,
    generic_bindings: DeferredGenericBindings,
    std_calls: HashSet<String>,
    constants: HashMap<String, ComptimeVal>,
    type_bindings: HashMap<String, Type>,
    value_query_names: HashSet<String>,
    decl_context: Option<DeferredDeclContext>,
    may_use_hygiene: bool,
    may_use_futamura: bool,
    declaration_order: u64,
}

struct StatementTemplateScan {
    stack: Vec<String>,
    budget: usize,
    statements: usize,
    synthetic_names: HashSet<String>,
    next_synthetic: usize,
}

struct TypedWrapperScan {
    stack: Vec<String>,
    token_budget: usize,
    byte_budget: usize,
    statements: usize,
}

struct DeferredScalarRefs {
    calls: HashSet<String>,
    constants: HashMap<String, ComptimeVal>,
    local_types: HashMap<String, Type>,
    value_query_names: HashSet<String>,
    needs_decl_context: bool,
}

pub struct SinglePassCompiler {
    dependent: crate::dependent::Kernel,
    dependent_defs: HashMap<String,crate::dependent::Checked>,
    lexer: Lexer,
    root_lexer: Lexer,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    fast_math_depth: usize,
    structs: Vec<StructDef>,
    // O(1) index of struct names for `ensure_std_type_loaded` / duplicate checks,
    // avoiding O(n) linear scans over `structs` on every type reference.
    struct_names: std::collections::HashSet<String>,
    enums: Vec<EnumDef>,
    consts: HashMap<String, ComptimeVal>,
    // Unique context IDs change whenever compile-time bindings change. Scoped
    // @fn evaluation restores the previous ID along with the bindings.
    const_context: u128,
    next_const_context: u128,
    macros: HashMap<String, MacroDef>,
    user_at_fns: HashMap<String, UserAtFnDef>,
    user_at_depth: usize,
    pending_derives: Vec<(String, Span)>,
    deferred_type_derives: HashMap<String, Vec<(String, Span)>>,
    fn_sigs: HashMap<String, FnSig>,
    function_declarations: HashMap<String, FunctionDeclaration>,
    deferred_scalar_functions: HashMap<String, DeferredScalarFunction>,
    next_deferred_order: u64,
    current_materialization_order: Option<u64>,
    deferred_constants: Option<HashMap<String, ComptimeVal>>,
    deferred_std_calls: Option<HashSet<String>>,
    deferred_generic_bindings: Option<DeferredGenericBindings>,
    deferred_value_query_names: Option<HashSet<String>>,
    deferred_decl_context: Option<DeferredDeclContext>,
    // Functions present before the current materialization are not necessarily
    // visible in its declaration-time context; newly generated functions are.
    materialization_fn_start: Option<HashSet<String>>,
    referenced_functions: HashSet<String>,
    funcs: Vec<SirFunc>,
    strings: Vec<String>,
    string_dedup: HashMap<String, usize>,
    report: SuperoptReport,
    macro_hygiene_counter: usize,
    loaded_std_modules: HashSet<&'static str>,
    imported_std_namespaces: Vec<String>,
    devices: Vec<DeviceDef>,
    claimed_devices: HashSet<String>,
    irq_controllers: Vec<IrqControllerDef>,
    claimed_irq_controllers: HashSet<String>,
    irq_safe_fns: HashSet<String>,
    futamura_cache: HashMap<String, String>,
    futamura_compilers: HashMap<String, crate::futamura::GeneratingExtension>,
    futamura_cogens: HashMap<String, crate::futamura::CogenEngine>,
    adts: HashMap<String, crate::adt_generics::AdtDef>,
    logical_structs: HashMap<String, crate::adt_generics::LogicalStructDef>,
    generic_structs: HashMap<String, crate::adt_generics::GenericStructTemplate>,
    generic_enums: HashMap<String, crate::adt_generics::GenericEnumTemplate>,
    generic_fns: HashMap<String, crate::adt_generics::GenericFnTemplate>,
    // Mangled names are symbols, not cache keys: distinct types may mangle alike.
    generic_fn_instances: HashMap<(String, Vec<crate::adt_generics::GenericArg>, GenericFnContext), String>,
    generic_fn_in_progress: HashMap<(String, Vec<crate::adt_generics::GenericArg>), String>,
    generic_fn_symbols: HashSet<String>,
    generic_inst_origins: HashMap<String, (String, Vec<crate::adt_generics::GenericArg>)>,
    traits: HashMap<String, crate::traits::TraitDef>,
    impl_blocks: Vec<crate::traits::ImplBlockRecord>,
    next_impl_id: usize,
    type_param_env: HashMap<String, Type>,
    const_param_env: HashMap<String, ComptimeVal>,

    // Active function state
    locals: Vec<LocalSlot>,
    scopes: Vec<VarBinding>,
    scope_depth: usize,
    current_ret_ty: Type,
    current_fn_pure: bool,
    current_fn_irq_safe: bool,
    current_ensures: Vec<ContractClause>,
    current_fn_name: String,
    current_sret_slot: Option<usize>,
    expected_ty_hint: Option<Type>,
    pending_stmts: Vec<SirStmt>,
    defers: Vec<crate::adt_generics::DeferEntry>,
    in_defer_depth: usize,
    in_comptime_eval: bool,
    in_parallel_depth: usize,
    parallel_outer_scope_cutoff: usize,
    in_loop_depth: usize,
    local_slice_tainted_slots: HashSet<usize>,
    test_mode: bool,
    test_filter: Option<String>,
    in_test_block: bool,
    parsed_tests: Vec<(String, String)>,
    profile_items: bool,
}

impl SinglePassCompiler {
    pub fn new(src: &str, target: TargetOs) -> Self {
        Self::with_cpu(src, target, CpuFeatures::baseline())
    }

    pub fn with_cpu(src: &str, target: TargetOs, cpu: CpuFeatures) -> Self {
        Self::with_cpu_and_tier(src, target, cpu, OptTier::O2)
    }

    pub fn with_cpu_and_tier(src: &str, target: TargetOs, cpu: CpuFeatures, tier: OptTier) -> Self {
        let mut consts = HashMap::new();
        consts.insert("MAX_I64".to_string(), ComptimeVal::Int(i64::MAX));
        consts.insert("MIN_I64".to_string(), ComptimeVal::Int(i64::MIN));
        consts.insert("PI_MICRO".to_string(), ComptimeVal::Int(3_141_593));
        consts.insert("E_MICRO".to_string(), ComptimeVal::Int(2_718_282));
        consts.insert("PI".to_string(), ComptimeVal::FloatBits(std::f64::consts::PI.to_bits()));
        consts.insert("TAU".to_string(), ComptimeVal::FloatBits(std::f64::consts::TAU.to_bits()));
        consts.insert("E".to_string(), ComptimeVal::FloatBits(std::f64::consts::E.to_bits()));
        consts.insert("SQRT2".to_string(), ComptimeVal::FloatBits(std::f64::consts::SQRT_2.to_bits()));
        consts.insert("LN2".to_string(), ComptimeVal::FloatBits(std::f64::consts::LN_2.to_bits()));
        consts.insert("LN10".to_string(), ComptimeVal::FloatBits(std::f64::consts::LN_10.to_bits()));

        let mut generic_enums = HashMap::new();
        generic_enums.insert(
            "Option".to_string(),
            crate::adt_generics::GenericEnumTemplate {
                name: "Option".to_string(),
                params: vec![crate::adt_generics::GenericParam::unbounded("T")],
                body_src: "{ None, Some(T) }".to_string(),
                span: Span::new(0, 0),
            },
        );
        generic_enums.insert(
            "Result".to_string(),
            crate::adt_generics::GenericEnumTemplate {
                name: "Result".to_string(),
                params: vec![
                    crate::adt_generics::GenericParam::unbounded("T"),
                    crate::adt_generics::GenericParam::unbounded("E"),
                ],
                body_src: "{ Ok(T), Err(E) }".to_string(),
                span: Span::new(0, 0),
            },
        );

        let lexer = Lexer::new(src);
        Self {
            dependent:crate::dependent::Kernel::default(),dependent_defs:HashMap::new(),
            root_lexer: lexer.clone(),
            lexer,
            target,
            cpu,
            tier,
            fast_math_depth: 0,
            structs: Vec::new(),
            struct_names: std::collections::HashSet::new(),
            enums: Vec::new(),
            consts,
            const_context: 0,
            next_const_context: 0,
            macros: HashMap::new(),
            user_at_fns: HashMap::new(),
            user_at_depth: 0,
            pending_derives: Vec::new(),
            deferred_type_derives: HashMap::new(),
            fn_sigs: HashMap::new(),
            function_declarations: HashMap::new(),
            deferred_scalar_functions: HashMap::new(),
            next_deferred_order: 0,
            current_materialization_order: None,
            deferred_constants: None,
            deferred_std_calls: None,
            deferred_generic_bindings: None,
            deferred_value_query_names: None,
            deferred_decl_context: None,
            materialization_fn_start: None,
            referenced_functions: HashSet::new(),
            funcs: Vec::new(),
            strings: Vec::new(),
            string_dedup: HashMap::new(),
            report: SuperoptReport::default(),
            macro_hygiene_counter: 0,
            loaded_std_modules: HashSet::new(),
            imported_std_namespaces: Vec::new(),
            devices: Vec::new(),
            claimed_devices: HashSet::new(),
            irq_controllers: Vec::new(),
            claimed_irq_controllers: HashSet::new(),
            irq_safe_fns: HashSet::new(),
            futamura_cache: HashMap::new(),
            futamura_compilers: HashMap::new(),
            futamura_cogens: HashMap::new(),
            adts: HashMap::new(),
            logical_structs: HashMap::new(),
            generic_structs: HashMap::new(),
            generic_enums,
            generic_fns: HashMap::new(),
            generic_fn_instances: HashMap::new(),
            generic_fn_in_progress: HashMap::new(),
            generic_fn_symbols: HashSet::new(),
            generic_inst_origins: HashMap::new(),
            traits: crate::traits::build_prelude_traits(),
            impl_blocks: Vec::new(),
            next_impl_id: 0,
            type_param_env: HashMap::new(),
            const_param_env: HashMap::new(),
            locals: Vec::new(),
            scopes: Vec::new(),
            scope_depth: 0,
            current_ret_ty: Type::Void,
            current_fn_pure: false,
            current_fn_irq_safe: false,
            current_ensures: Vec::new(),
            current_fn_name: "<top-level>".to_string(),
            current_sret_slot: None,
            expected_ty_hint: None,
            pending_stmts: Vec::new(),
            defers: Vec::new(),
            in_defer_depth: 0,
            in_comptime_eval: false,
            in_parallel_depth: 0,
            parallel_outer_scope_cutoff: 0,
            in_loop_depth: 0,
            local_slice_tainted_slots: HashSet::new(),
            test_mode: false,
            test_filter: None,
            in_test_block: false,
            parsed_tests: Vec::new(),
            profile_items: std::env::var_os("GOLDA_FRONTEND_ITEM_TIMINGS").is_some(),
        }
    }

    pub fn with_test_mode(mut self, filter: Option<String>) -> Self {
        self.test_mode = true;
        self.test_filter = filter;
        self
    }

    fn with_saved_fn_state<T>(
        &mut self,
        new_src: &str,
        f: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        let saved_lexer = std::mem::replace(&mut self.lexer, Lexer::new(new_src));
        let saved_locals = std::mem::take(&mut self.locals);
        let saved_scopes = std::mem::take(&mut self.scopes);
        let saved_scope_depth = std::mem::replace(&mut self.scope_depth, 0);
        let saved_ret_ty = std::mem::replace(&mut self.current_ret_ty, Type::Void);
        let saved_sret = self.current_sret_slot.take();
        let saved_hint = self.expected_ty_hint.take();
        let saved_pending = std::mem::take(&mut self.pending_stmts);
        let saved_defers = std::mem::take(&mut self.defers);
        let saved_defer_depth = std::mem::replace(&mut self.in_defer_depth, 0);
        let saved_in_test = std::mem::replace(&mut self.in_test_block, false);
        let saved_fn_pure = std::mem::replace(&mut self.current_fn_pure, false);
        let saved_fn_irq = std::mem::replace(&mut self.current_fn_irq_safe, false);
        let saved_ensures = std::mem::take(&mut self.current_ensures);
        let saved_fn_name =
            std::mem::replace(&mut self.current_fn_name, "<subparse>".to_string());
        let saved_in_ct = std::mem::replace(&mut self.in_comptime_eval, false);
        let saved_par_depth = std::mem::replace(&mut self.in_parallel_depth, 0);
        let saved_par_cutoff = std::mem::replace(&mut self.parallel_outer_scope_cutoff, 0);
        let saved_loop_depth = std::mem::replace(&mut self.in_loop_depth, 0);
        let saved_fast_math = std::mem::replace(&mut self.fast_math_depth, 0);
        let saved_tainted = std::mem::take(&mut self.local_slice_tainted_slots);

        let res = f(self);

        self.lexer = saved_lexer;
        self.locals = saved_locals;
        self.scopes = saved_scopes;
        self.scope_depth = saved_scope_depth;
        self.current_ret_ty = saved_ret_ty;
        self.current_sret_slot = saved_sret;
        self.expected_ty_hint = saved_hint;
        self.pending_stmts = saved_pending;
        self.defers = saved_defers;
        self.in_defer_depth = saved_defer_depth;
        self.in_test_block = saved_in_test;
        self.current_fn_pure = saved_fn_pure;
        self.current_fn_irq_safe = saved_fn_irq;
        self.current_ensures = saved_ensures;
        self.current_fn_name = saved_fn_name;
        self.in_comptime_eval = saved_in_ct;
        self.in_parallel_depth = saved_par_depth;
        self.parallel_outer_scope_cutoff = saved_par_cutoff;
        self.in_loop_depth = saved_loop_depth;
        self.fast_math_depth = saved_fast_math;
        self.local_slice_tainted_slots = saved_tainted;

        res
    }

    fn ensure_std_module_loaded(
        &mut self,
        spec: &'static crate::std_catalog::StdModuleSpec,
    ) -> Result<(), Diagnostic> {
        if !self.loaded_std_modules.insert(spec.name) {
            return Ok(());
        }
        self.with_saved_fn_state(spec.golda_source, |this| {
            while this.lexer.peek()?.kind != TokenKind::Eof {
                this.parse_top_level()?;
            }
            Ok(())
        })
    }

    fn ensure_std_type_loaded(&mut self, type_name: &str) -> Result<(), Diagnostic> {
        if self.struct_names.contains(type_name) {
            return Ok(());
        }
        if let Some(spec) = crate::std_catalog::find_module_defining_type(type_name) {
            self.ensure_std_module_loaded(spec)?;
        }
        Ok(())
    }

    fn sha256_u64_bytes(msg: &[u8]) -> i64 {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut h: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
            0x5be0cd19,
        ];
        let bit_len = (msg.len() as u64).wrapping_mul(8);
        let mut padded = msg.to_vec();
        padded.push(0x80);
        while (padded.len() % 64) != 56 {
            padded.push(0);
        }
        padded.extend_from_slice(&bit_len.to_be_bytes());
        for chunk in padded.chunks_exact(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    chunk[i * 4],
                    chunk[i * 4 + 1],
                    chunk[i * 4 + 2],
                    chunk[i * 4 + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }
            let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
                (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);
                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }
            h[0] = h[0].wrapping_add(a);
            h[1] = h[1].wrapping_add(b);
            h[2] = h[2].wrapping_add(c);
            h[3] = h[3].wrapping_add(d);
            h[4] = h[4].wrapping_add(e);
            h[5] = h[5].wrapping_add(f);
            h[6] = h[6].wrapping_add(g);
            h[7] = h[7].wrapping_add(hh);
        }
        (((h[0] as u64) << 32) | (h[1] as u64)) as i64
    }

    fn wyhash64_bytes(msg: &[u8], seed: u64) -> i64 {
        let mut h = seed ^ (msg.len() as u64).wrapping_mul(0xa0761d6478bd642f);
        for &b in msg {
            h ^= u64::from(b).wrapping_add(0xe7037ed1a0b428db);
            let full = u128::from(h) * 0x8ebc6af09c88c6e3u128;
            h = (full as u64) ^ ((full >> 64) as u64);
        }
        let full = u128::from(h ^ 0xa0761d6478bd642f) * u128::from(h ^ 0xe7037ed1a0b428db);
        ((full as u64) ^ ((full >> 64) as u64)) as i64
    }

    pub fn compile(self) -> Result<CompiledProgram, Diagnostic> {
        let cpu = self.cpu.clone();
        let tier = self.tier;
        let mut prog = self.compile_unoptimized()?;
        let _ = crate::tiers::optimize_program_with_tier(&mut prog, tier, &cpu, None)?;
        Ok(prog)
    }

    pub fn compile_unoptimized(mut self) -> Result<CompiledProgram, Diagnostic> {
        while self.lexer.peek()?.kind != TokenKind::Eof {
            if self.profile_items {
                let token = self.lexer.peek()?.clone();
                let label = self.lexer.source_slice(token.span.start, token.span.end).to_owned();
                let start = Instant::now();
                self.parse_top_level()?;
                eprintln!(
                    "frontend-item,{},{},{}",
                    token.span.start,
                    label,
                    start.elapsed().as_nanos()
                );
            } else {
                self.parse_top_level()?;
            }
        }
        if let Some((name, declaration))=self.function_declarations.iter()
            .filter(|(_,d)|!d.defined).min_by_key(|(name,d)|(d.span.start,name.as_str())) {
            return Err(Diagnostic::error("E0113",format!("function `{name}` is declared but has no definition"),declaration.span,"missing Golda function body")
                .with_fix("provide exactly one matching definition; declarations are not external linkage"));
        }
        if let Some((_, dspan)) = self.pending_derives.first().cloned() {
            return Err(Diagnostic::error(
                "E0802",
                "`@derive(...)` at end of file has no target `struct` or `enum`",
                dspan,
                "missing target `struct` or `enum`",
            )
            .with_fix("place `@derive(...)` directly above a `struct` or `enum` declaration"));
        }

        if self.test_mode {
            // Remove any existing `main` so `golda test` runs the synthesized native test runner!
            self.funcs.retain(|f| f.name != "main");
            self.fn_sigs.remove("main");
            self.function_declarations.remove("main");
            let total = self.parsed_tests.len();
            let mut harness = String::new();
            harness.push_str("fn main() -> int {\n");
            harness.push_str(&format!("    println(\"running {total} tests\")\n"));
            harness.push_str("    let t_suite = clock_ns()\n");
            for (idx, (label, fn_name)) in self.parsed_tests.clone().iter().enumerate() {
                let escaped: String = label
                    .chars()
                    .map(|c| match c {
                        '"' => '\'',
                        '\\' => '/',
                        '\n' | '\r' => ' ',
                        other => other,
                    })
                    .collect();
                harness.push_str(&format!("    let __t0_{idx} = clock_ns()\n"));
                harness.push_str(&format!("    {fn_name}()\n"));
                harness.push_str(&format!(
                    "    let __dt_us_{idx} = (clock_ns() - __t0_{idx}) / 1000\n"
                ));
                harness.push_str(&format!("    print(\"  [PASS] {escaped} (\")\n"));
                harness.push_str(&format!("    print(__dt_us_{idx})\n"));
                harness.push_str("    println(\" us)\")\n");
            }
            harness.push_str("    let __suite_us = (clock_ns() - t_suite) / 1000\n");
            harness.push_str(&format!(
                "    print(\"test result: ok. {total} passed; 0 failed (\")\n"
            ));
            harness.push_str("    print(__suite_us)\n");
            harness.push_str("    println(\" us)\")\n");
            harness.push_str("    return 0\n}\n");
            self.with_saved_fn_state(&harness, |this| this.parse_top_level())?;
        } else if !self.fn_sigs.contains_key("main") {
            return Err(Diagnostic::error(
                "E0010",
                "missing entry point `fn main() -> int`",
                Span::new(0, 0),
                "program has no `main` function",
            )
            .with_why("every executable Golda program starts deterministically at `fn main()`")
            .with_fix("add an entry function:\nfn main() -> int {\n    println(\"Hello, Golda!\")\n    return 0\n}"));
        }

        hw_safety::verify_all_irq_safe_functions(&self.funcs, &self.irq_safe_fns)?;

        Ok(CompiledProgram {
            funcs: self.funcs,
            strings: self.strings,
            structs: self.structs,
            enums: self.enums,
            report: self.report,
        })
    }

    fn intern_string(&mut self, s: String) -> usize {
        if let Some(&id) = self.string_dedup.get(&s) {
            return id;
        }
        let id = self.strings.len();
        self.string_dedup.insert(s.clone(), id);
        self.strings.push(s);
        id
    }

    fn eat_optional_semi(&mut self) -> Result<(), Diagnostic> {
        let peek = self.lexer.peek()?;
        if peek.kind == TokenKind::Semi {
            while self.lexer.peek()?.kind == TokenKind::Semi {
                self.lexer.next_token()?;
            }
            return Ok(());
        }
        if peek.had_newline
            || peek.kind == TokenKind::Comma
            || peek.kind == TokenKind::RBrace
            || peek.kind == TokenKind::Eof
        {
            return Ok(());
        }
        Err(Diagnostic::error(
            "E0016",
            "expected `;` or newline at end of statement (strict LL(1) statement boundary)",
            peek.span,
            "unexpected token on same line without `;`",
        )
        .with_fix("separate statements on the same line with `;`, or place the next statement on a new line"))
    }

    fn expect(&mut self, expected: &TokenKind, desc: &str) -> Result<Token, Diagnostic> {
        let tok = self.lexer.next_token()?;
        if &tok.kind == expected {
            Ok(tok)
        } else {
            Err(Diagnostic::error(
                "E0009",
                format!("expected {desc}, found `{}`", Self::token_desc(&tok.kind)),
                tok.span,
                format!("expected {desc} here"),
            )
            .with_fix(format!("insert {desc} before `{}`", Self::token_desc(&tok.kind))))
        }
    }

    fn expect_ident(&mut self, role: &str) -> Result<(String, Span), Diagnostic> {
        let tok = self.lexer.next_token()?;
        match tok.kind {
            TokenKind::Ident(s) => Ok((s, tok.span)),
            TokenKind::Unsafe => Err(Self::unsafe_forbidden_diag(tok.span)),
            other => Err(Diagnostic::error(
                "E0009",
                format!("expected {role} name, found `{}`", Self::token_desc(&other)),
                tok.span,
                format!("expected {role} identifier"),
            )),
        }
    }

    fn unsafe_forbidden_diag(span: Span) -> Diagnostic {
        Diagnostic::error(
            "E0001",
            "`unsafe` is forbidden in Golda (100% safe language)",
            span,
            "Golda has no `unsafe` escape hatch",
        )
        .with_why("Memory, bounds, division, linear resource, and concurrency safety are proven globally at compile time without `unsafe`.")
        .with_fix("remove `unsafe` and use refinement ranges (`int[lo..hi]`), `comptime`, or safe `std.mem` operations")
    }

    fn token_desc(k: &TokenKind) -> String {
        match k {
            TokenKind::Int(v) => v.to_string(),
            TokenKind::Str(s) => format!("\"{s}\""),
            TokenKind::Ident(s) => s.clone(),
            TokenKind::Intrinsic(s) => format!("@{s}"),
            TokenKind::Fn => "fn".into(),
            TokenKind::Dependent => "dependent".into(),
            TokenKind::Pure => "pure".into(),
            TokenKind::Let => "let".into(),
            TokenKind::Mut => "mut".into(),
            TokenKind::Const => "const".into(),
            TokenKind::Comptime => "comptime".into(),
            TokenKind::Macro => "macro".into(),
            TokenKind::Struct => "struct".into(),
            TokenKind::New => "new".into(),
            TokenKind::Enum => "enum".into(),
            TokenKind::If => "if".into(),
            TokenKind::Else => "else".into(),
            TokenKind::While => "while".into(),
            TokenKind::For => "for".into(),
            TokenKind::In => "in".into(),
            TokenKind::ParFor => "par_for".into(),
            TokenKind::ParReduce => "par_reduce".into(),
            TokenKind::ParMap => "par_map".into(),
            TokenKind::Match => "match".into(),
            TokenKind::Return => "return".into(),
            TokenKind::Device => "device".into(),
            TokenKind::IrqController => "irq_controller".into(),
            TokenKind::IrqSafe => "irq_safe".into(),
            TokenKind::Requires => "requires".into(),
            TokenKind::Ensures => "ensures".into(),
            TokenKind::Defer => "defer".into(),
            TokenKind::ErrDefer => "errdefer".into(),
            TokenKind::Test => "test".into(),
            TokenKind::Trait => "trait".into(),
            TokenKind::Impl => "impl".into(),
            TokenKind::Question => "?".into(),
            TokenKind::TyDmaBuf => "DmaBuf".into(),
            TokenKind::TyDmaInFlight => "DmaInFlight".into(),
            TokenKind::At => "@".into(),
            TokenKind::Unsafe => "unsafe".into(),
            TokenKind::LParen => "(".into(),
            TokenKind::RParen => ")".into(),
            TokenKind::LBrace => "{".into(),
            TokenKind::RBrace => "}".into(),
            TokenKind::LBracket => "[".into(),
            TokenKind::RBracket => "]".into(),
            TokenKind::Eof => "end of file".into(),
            other => format!("{other:?}"),
        }
    }

    /// Wraps an integer/float `SirExpr` to match a Zig arbitrary-bitwidth `BitInt` (`i1..i64`, `u1..u64`) or `f32`.
    fn wrap_sir_to_type(expr: SirExpr, target_ty: &Type) -> SirExpr {
        match target_ty {
            Type::BitInt {
                signed: false,
                bits,
            } if *bits < 64 => {
                let mask = ((1u64 << *bits) - 1) as i64;
                if let SirExpr::Int(v) = expr {
                    SirExpr::Int(v & mask)
                } else {
                    if let SirExpr::Binary {
                        op: BinOp::BitAnd,
                        rhs: ref prev_rhs,
                        ..
                    } = expr
                    {
                        if let SirExpr::Int(prev_m) = prev_rhs.as_ref() {
                            if *prev_m >= 0 && (*prev_m & !mask) == 0 {
                                return expr;
                            }
                        }
                    }
                    SirExpr::Binary {
                        op: BinOp::BitAnd,
                        lhs: Box::new(expr),
                        rhs: Box::new(SirExpr::Int(mask)),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::exact(mask),
                    }
                }
            }
            Type::BitInt { signed: true, bits } if *bits < 64 => {
                let sh = (64 - *bits) as i64;
                if let SirExpr::Int(v) = expr {
                    SirExpr::Int((v << sh) >> sh)
                } else {
                    SirExpr::Binary {
                        op: BinOp::Shr,
                        lhs: Box::new(SirExpr::Binary {
                            op: BinOp::Shl,
                            lhs: Box::new(expr),
                            rhs: Box::new(SirExpr::Int(sh)),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::exact(sh),
                        }),
                        rhs: Box::new(SirExpr::Int(sh)),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::exact(sh),
                    }
                }
            }
            _ => expr,
        }
    }

    fn verify_type_compat(
        &self,
        expected: &Type,
        actual: &Type,
        span: Span,
        context_name: &str,
    ) -> Result<(), Diagnostic> {
        // Disallow `&[T] -> &mut [T]` mutability escalation!
        if let (
            Type::Slice {
                mutable: true,
                elem: ee,
            },
            Type::Slice {
                mutable: false,
                elem: ae,
            },
        ) = (expected, actual)
        {
            return Err(Diagnostic::error(
                "E0109",
                format!(
                    "cannot pass immutable slice `&[{}]` where `&mut [{}]` is required for `{context_name}`",
                    ae.display(),
                    ee.display()
                ),
                span,
                "slice is immutable",
            )
            .with_fix("take a mutable slice `&mut arr` from a `let mut` array"));
        }

        if !expected.same_base(actual) {
            return Err(Diagnostic::error(
                "E0100",
                format!(
                    "type mismatch for `{context_name}`: expected `{}`, found `{}`",
                    expected.display(),
                    actual.display()
                ),
                span,
                format!("has type `{}`, expected `{}`", actual.display(), expected.display()),
            )
            .with_fix(format!(
                "convert the expression to `{}` or change the declared type of `{context_name}`",
                expected.display()
            )));
        }

        // Zig-style compile-time constant range check for arbitrary-bitwidth `i<W>` / `u<W>` (`W < 64`)!
        if let (Type::BitInt { bits, .. }, Type::Int(act_iv)) = (expected, actual) {
            if *bits < 64 && act_iv.lo == act_iv.hi {
                let bounds = expected.interval();
                if act_iv.lo < bounds.lo || act_iv.hi > bounds.hi {
                    return Err(Diagnostic::error(
                        "E0103",
                        format!(
                            "integer value `{}` overflows `{}` (valid range {}..={})",
                            act_iv.lo,
                            expected.display(),
                            bounds.lo,
                            bounds.hi
                        ),
                        span,
                        format!("outside `{}` range `{}..={}`", expected.display(), bounds.lo, bounds.hi),
                    )
                    .with_fix(format!(
                        "use a value in `{}..={}` or explicit wrapping cast `{}(...)`",
                        bounds.lo,
                        bounds.hi,
                        expected.display()
                    )));
                }
            }
        }

        // Refinement range check when expected is a refined integer `int[lo..hi]`!
        if let (Type::Int(exp_iv), Type::Int(act_iv)) = (expected, actual) {
            let is_constrained = exp_iv.lo > Interval::MIN_I64 || exp_iv.hi < Interval::MAX_I64;
            if is_constrained && (act_iv.lo < exp_iv.lo || act_iv.hi > exp_iv.hi) {
                return Err(Diagnostic::error(
                    "E0103",
                    format!(
                        "refinement constraint `{}` is not proven for `{context_name}`",
                        expected.display()
                    ),
                    span,
                    format!(
                        "expression has range {}, which may fall outside [{}..{}]",
                        act_iv.display(),
                        exp_iv.lo,
                        exp_iv.hi
                    ),
                )
                .with_why("Golda verifies refinement bounds statically so invalid values never exist at runtime.")
                .with_fix(format!(
                    "guard with `if val >= {} and val <= {} {{ ... }}` or clamp with `clamp(val, {}, {})`",
                    exp_iv.lo, exp_iv.hi, exp_iv.lo, exp_iv.hi
                )));
            }
        }
        Ok(())
    }

    fn is_linear_type(&self,ty:&Type)->bool {
        let mut pending=vec![ty];let mut seen=HashSet::new();
        while let Some(ty)=pending.pop(){
            if ty.is_linear(){return true;}
            match ty {
                Type::Struct(name)=>if seen.insert(name.as_str()){
                    if let Some(def)=self.structs.iter().find(|s|s.name==*name){pending.extend(def.fields.iter().map(|(_,field)|field));}
                },
                Type::Array(elem,_)|Type::Slice {elem,..}=>pending.push(elem),
                _=>{}
            }
        }
        false
    }
    fn linear_leaf_offsets(&self,ty:&Type)->Vec<usize>{
        let mut out=Vec::new();let mut pending=vec![(ty,0usize)];let mut seen=HashSet::new();
        while let Some((ty,base))=pending.pop(){match ty{
            Type::Struct(name)=>if seen.insert((name.as_str(),base)){
                if let Some(def)=self.structs.iter().find(|s|s.name==*name){
                    for (index,(_,field)) in def.fields.iter().enumerate().rev(){pending.push((field,base.saturating_add(index)));}
                }
            },
            Type::Array(elem,count)=>{
                if self.is_linear_type(elem){for index in (0..*count).rev(){pending.push((elem,base.saturating_add(index)));}}
            }
            _ if ty.is_linear()=>out.push(base),
            _=>{}
        }}
        out.sort_unstable();out.dedup();out
    }
    fn ownership_for_type(&self,ty:&Type,created_at:Span)->Ownership {
        if ty.is_linear(){return Ownership::Alive {created_at};}
        let offsets=self.linear_leaf_offsets(ty);
        if offsets.is_empty(){Ownership::Copyable}else{Ownership::Fields(offsets.into_iter().map(|offset|(offset,Ownership::Alive {created_at})).collect())}
    }
    fn consume_linear_expr(
        &mut self,
        expr: &SirExpr,
        ty: &Type,
        use_span: Span,
    ) -> Result<(), Diagnostic> {
        if !self.is_linear_type(ty) {
            return Ok(());
        }
        match expr {
            SirExpr::Var(slot) => self.consume_linear_slot(*slot, use_span),
            SirExpr::FieldLoad {
                base_slot,
                offset_slots,
            } => {
                for offset in self.linear_leaf_offsets(ty) {
                    self.consume_linear_field(
                        *base_slot,
                        (*offset_slots).saturating_add(offset),
                        use_span,
                    )?;
                }
                Ok(())
            }
            SirExpr::StructLit { slot, fields } => {
                let field_types = match self.locals.get(*slot).map(|local| &local.ty) {
                    Some(Type::Struct(name)) => self
                        .structs
                        .iter()
                        .find(|def| def.name == *name)
                        .map(|def| def.fields.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>())
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                for (field, field_ty) in fields.iter().zip(field_types) {
                    if self.is_linear_type(&field_ty) {
                        self.consume_linear_expr(field, &field_ty, use_span)?;
                    }
                }
                Ok(())
            }
            SirExpr::Select {
                then_val,
                else_val,
                ..
            } => {
                self.consume_linear_expr(then_val, ty, use_span)?;
                self.consume_linear_expr(else_val, ty, use_span)
            }
            SirExpr::StdCall {
                func: StdFn::BlackBox,
                args,
            } => self.consume_linear_expr(&args[0], ty, use_span),
            _ => Ok(()),
        }
    }
    fn consume_linear_field(&mut self,slot:usize,offset:usize,use_span:Span)->Result<(),Diagnostic>{
        let Some(binding)=self.scopes.iter_mut().rev().find(|binding|binding.slot==slot) else{return Ok(());};
        let Ownership::Fields(fields)=&mut binding.ownership else{return Ok(());};
        let Some((_,ownership))=fields.iter_mut().find(|(field,_)|*field==offset) else{return Ok(());};
        match ownership {
            Ownership::Alive {..}=>{*ownership=Ownership::Moved {moved_at:use_span};Ok(())}
            Ownership::Moved {..}=>Err(Diagnostic::error("E0201",format!("use of already moved linear field in `{}`",binding.name),use_span,"linear field was already consumed")),
            _=>Ok(()),
        }
    }
    fn check_linear_field_alive(
        &self,
        slot: usize,
        offset: usize,
        use_span: Span,
    ) -> Result<(), Diagnostic> {
        let Some(binding) = self.scopes.iter().rev().find(|binding| binding.slot == slot) else {
            return Ok(());
        };
        let state = match &binding.ownership {
            Ownership::Moved { .. } => Some(true),
            Ownership::Fields(fields) => fields
                .iter()
                .find(|(field, _)| *field == offset)
                .map(|(_, ownership)| matches!(ownership, Ownership::Moved { .. })),
            _ => None,
        };
        if state == Some(true) {
            return Err(Diagnostic::error(
                "E0201",
                format!("use of already moved linear field in `{}`", binding.name),
                use_span,
                "linear field was already consumed",
            ));
        }
        Ok(())
    }

    fn reinitialize_linear_field(
        &mut self,
        slot: usize,
        offset: usize,
        ty: &Type,
        use_span: Span,
    ) -> Result<(), Diagnostic> {
        let offsets = self
            .linear_leaf_offsets(ty)
            .into_iter()
            .map(|leaf| {
                offset.checked_add(leaf).ok_or_else(|| {
                    Diagnostic::error(
                        "E0901",
                        "linear field offset overflow",
                        use_span,
                        "invalid flattened field layout",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let Some(binding) = self.scopes.iter_mut().rev().find(|binding| binding.slot == slot)
        else {
            return Ok(());
        };
        let Ownership::Fields(fields) = &mut binding.ownership else {
            return Ok(());
        };

        for field in &offsets {
            if let Some((_, Ownership::Alive { .. })) =
                fields.iter().find(|(candidate, _)| candidate == field)
            {
                return Err(Diagnostic::error(
                    "E0202",
                    format!("cannot overwrite live linear field in `{}`", binding.name),
                    use_span,
                    "the current owner must be consumed before replacement",
                ));
            }
        }
        for field in offsets {
            if let Some((_, ownership)) = fields.iter_mut().find(|(candidate, _)| *candidate == field)
            {
                *ownership = Ownership::Alive {
                    created_at: use_span,
                };
            }
        }
        Ok(())
    }
    fn reinitialize_linear_slot(&mut self,slot:usize,ty:&Type,use_span:Span)->Result<(),Diagnostic>{
        let Some(index)=self.scopes.iter().rposition(|binding|binding.slot==slot) else{return Ok(());};
        let name=self.scopes[index].name.clone();
        let reusable=match &self.scopes[index].ownership{
            Ownership::Copyable|Ownership::Moved {..}=>true,
            Ownership::Alive {..}=>false,
            Ownership::Fields(fields)=>fields.iter().all(|(_,state)|matches!(state,Ownership::Moved {..})),
        };
        if !reusable{return Err(Diagnostic::error("E0202",format!("cannot replace `{name}` while it still owns a live resource"),use_span,"consume all current linear fields before reinitializing the aggregate"));}
        let ownership=self.ownership_for_type(ty,use_span);self.scopes[index].ownership=ownership;Ok(())
    }
    fn consume_linear_slot(&mut self, slot: usize, use_span: Span) -> Result<(), Diagnostic> {
        for b in self.scopes.iter_mut().rev() {
            if b.slot == slot {
                match &mut b.ownership {
                    Ownership::Copyable => return Ok(()),
                    Ownership::Alive { .. } => {
                        b.ownership = Ownership::Moved { moved_at: use_span };
                        return Ok(());
                    }
                    Ownership::Fields(fields) => {
                        if fields.iter().any(|(_,state)|matches!(state,Ownership::Moved {..})){
                            return Err(Diagnostic::error("E0201",format!("cannot move partially-consumed linear aggregate `{}`",b.name),use_span,"one or more linear fields were already moved"));
                        }
                        for (_,state) in fields{*state=Ownership::Moved {moved_at:use_span};}
                        return Ok(());
                    }
                    Ownership::Moved { .. } => {
                        return Err(Diagnostic::error(
                            "E0201",
                            format!("use of already moved/freed linear resource `{}`", b.name),
                            use_span,
                            format!("`{}` was already consumed earlier", b.name),
                        )
                        .with_why("Linear resources can only be moved or freed once, eliminating use-after-free and double-free without a GC.")
                        .with_fix(format!(
                            "perform all reads/writes on `{}` before calling `free_buf({})` or moving it",
                            b.name, b.name
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn check_linear_alive(&self, slot: usize, use_span: Span) -> Result<(), Diagnostic> {
        for b in self.scopes.iter().rev() {
            if b.slot == slot {
                if let Ownership::Moved { .. } = b.ownership {
                    return Err(Diagnostic::error(
                        "E0201",
                        format!("use of moved/freed linear resource `{}`", b.name),
                        use_span,
                        format!("`{}` is no longer valid here", b.name),
                    )
                    .with_why("Accessing memory after `free_buf` or move is rejected at compile time.")
                    .with_fix(format!(
                        "move `free_buf({})` after this operation",
                        b.name
                    )));
                }
                break;
            }
        }
        Ok(())
    }

    fn join_ownership(
        &self,
        left: &Ownership,
        right: &Ownership,
        name: &str,
        span: Span,
    ) -> Result<Ownership, Diagnostic> {
        let mismatch = || {
            Diagnostic::error(
                "E0203",
                format!("linear resource or field in `{name}` is consumed in only one branch of `if`"),
                span,
                "inconsistent linear ownership across branches",
            )
            .with_fix(format!(
                "consume or reinitialize the same linear owner in both branches, or after the `if`"
            ))
        };
        match (left, right) {
            (Ownership::Copyable, Ownership::Copyable) => Ok(Ownership::Copyable),
            (Ownership::Alive { created_at }, Ownership::Alive { .. }) => {
                Ok(Ownership::Alive { created_at: *created_at })
            }
            (Ownership::Moved { moved_at }, Ownership::Moved { .. }) => {
                Ok(Ownership::Moved { moved_at: *moved_at })
            }
            (Ownership::Fields(left), Ownership::Fields(right)) if left.len() == right.len() => {
                let mut fields = Vec::with_capacity(left.len());
                for ((left_offset, left_state), (right_offset, right_state)) in
                    left.iter().zip(right)
                {
                    if left_offset != right_offset {
                        return Err(mismatch());
                    }
                    fields.push((
                        *left_offset,
                        self.join_ownership(left_state, right_state, name, span)?,
                    ));
                }
                Ok(Ownership::Fields(fields))
            }
            _ => Err(mismatch()),
        }
    }

    fn check_effect_allowed(&self, op_name: &str, span: Span) -> Result<(), Diagnostic> {
        if self.in_parallel_depth > 0 {
            return Err(Diagnostic::error(
                "E0303",
                format!("non-deterministic / I/O operation `{op_name}` inside parallel block"),
                span,
                "impure operation breaks parallel determinism",
            )
            .with_why("Golda guarantees that parallel blocks (`par_for`, `par_reduce`) produce identical results regardless of thread scheduling.")
            .with_fix(format!(
                "compute values deterministically with `par_reduce(...)` and call `{op_name}` after the parallel block"
            )));
        }
        if self.current_fn_pure {
            return Err(Diagnostic::error(
                "E0301",
                format!("impure operation `{op_name}` called inside `pure fn`"),
                span,
                "`pure fn` cannot perform I/O or side effects",
            )
            .with_why("`pure fn` functions are mathematically deterministic and executable at `comptime` and inside `par_reduce`.")
            .with_fix(format!(
                "remove `{op_name}` from this function or remove the `pure` modifier"
            )));
        }
        Ok(())
    }

    fn parse_top_level(&mut self) -> Result<(), Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        if !self.pending_derives.is_empty()
            && !matches!(peek.kind, TokenKind::Struct | TokenKind::Enum | TokenKind::Semi)
            && !matches!(&peek.kind, TokenKind::Intrinsic(s) if s == "derive")
        {
            let (_, dspan) = self.pending_derives[0];
            return Err(Diagnostic::error(
                "E0802",
                "`@derive(...)` must immediately precede a `struct` or `enum` declaration",
                dspan,
                "expected `struct` or `enum` after `@derive`",
            )
            .with_fix(
                "place `@derive(Eq, Ord, ...)` directly above `struct Name { ... }` or `enum Name { ... }`",
            ));
        }
        match peek.kind {
            TokenKind::Unsafe => {
                self.lexer.next_token()?;
                Err(Self::unsafe_forbidden_diag(peek.span))
            }
            TokenKind::Import => {
                self.lexer.next_token()?;
                let mut parts: Vec<String> = Vec::new();
                while matches!(
                    self.lexer.peek()?.kind,
                    TokenKind::Ident(_)
                        | TokenKind::Test
                        | TokenKind::TyStr
                        | TokenKind::TyInt
                        | TokenKind::TyBool
                        | TokenKind::Dot
                        | TokenKind::Star
                        | TokenKind::ColonColon
                ) {
                    if self.lexer.peek()?.had_newline {
                        break;
                    }
                    let tok = self.lexer.next_token()?;
                    match tok.kind {
                        TokenKind::Ident(s) => parts.push(s),
                        TokenKind::Test => parts.push("test".to_string()),
                        TokenKind::TyStr => parts.push("str".to_string()),
                        TokenKind::TyInt => parts.push("int".to_string()),
                        TokenKind::TyBool => parts.push("bool".to_string()),
                        TokenKind::Star => parts.push("*".to_string()),
                        _ => {}
                    }
                }
                if parts.first().map(|s| s.as_str()) == Some("std") {
                    if parts.get(1).map(|s| s.as_str()) == Some("*") {
                        for spec in crate::std_catalog::STD_MODULES {
                            self.ensure_std_module_loaded(spec)?;
                        }
                        for (ns, _) in crate::std_catalog::ALL_STD_NAMESPACES {
                            if !self.imported_std_namespaces.iter().any(|x| x == ns) {
                                self.imported_std_namespaces.push((*ns).to_string());
                            }
                        }
                    } else if let Some(ns) = parts.get(1) {
                        if let Some(spec) = crate::std_catalog::find_module(ns) {
                            self.ensure_std_module_loaded(spec)?;
                        }
                        if !self.imported_std_namespaces.iter().any(|x| x == ns) {
                            self.imported_std_namespaces.push(ns.clone());
                        }
                    }
                }
                self.eat_optional_semi()
            }
            TokenKind::Device => self.parse_device_def(),
            TokenKind::IrqController => self.parse_irq_controller_def(),
            TokenKind::Struct => self.parse_struct_def(),
            TokenKind::Enum => self.parse_enum_def(),
            TokenKind::Const => self.parse_top_const(false),
            TokenKind::Comptime => {
                self.lexer.next_token()?;
                if self.lexer.peek()?.kind == TokenKind::LBrace {
                    self.expect(&TokenKind::LBrace, "`{`")?;
                    while self.lexer.peek()?.kind != TokenKind::RBrace {
                        self.parse_top_comptime_stmt()?;
                    }
                    self.expect(&TokenKind::RBrace, "`}`")?;
                    Ok(())
                } else if self.lexer.peek()?.kind == TokenKind::Fn {
                    self.parse_comptime_fn_or_futamura_decl()
                } else {
                    self.parse_top_const(true)
                }
            }
            TokenKind::Macro => self.parse_macro_def(),
            TokenKind::IrqSafe => {
                self.lexer.next_token()?;
                if self.lexer.peek()?.kind == TokenKind::Pure {
                    self.lexer.next_token()?;
                    self.parse_fn_def(true, true, false)
                } else {
                    self.parse_fn_def(false, true, false)
                }
            }
            TokenKind::Pure => {
                self.lexer.next_token()?;
                self.parse_fn_def(true, false, false)
            }
            TokenKind::Dependent=>self.parse_dependent_declaration(),
            TokenKind::Async => {
                self.lexer.next_token()?;
                self.parse_fn_def(false, false, true)
            }
            TokenKind::Fn => self.parse_fn_def(false, false, false),
            TokenKind::Trait => self.parse_trait_def(),
            TokenKind::Impl => self.parse_impl_def(),
            TokenKind::Test => self.parse_test_block(),
            TokenKind::Intrinsic(ref name) if name == "fn" => self.parse_user_at_fn_top(),
            TokenKind::Intrinsic(ref name) if name == "derive" => self.parse_top_derive_attr(),
            TokenKind::Intrinsic(_) => {
                let _ = self.parse_expr()?;
                self.eat_optional_semi()
            }
            TokenKind::Semi => {
                self.lexer.next_token()?;
                Ok(())
            }
            _ => Err(Diagnostic::error(
                "E0011",
                format!(
                    "unexpected `{}` at top level",
                    Self::token_desc(&peek.kind)
                ),
                peek.span,
                "expected `fn`, `@fn`, `pure fn`, `struct`, `enum`, `trait`, `impl`, `const`, `comptime`, `macro`, or `import`",
            )
            .with_fix("place executable statements inside `fn main() -> int { ... }`")),
        }
    }

    fn parse_top_comptime_stmt(&mut self) -> Result<(), Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        match peek.kind {
            TokenKind::Fn => self.parse_comptime_fn_or_futamura_decl(),
            TokenKind::Const | TokenKind::Let => {
                self.lexer.next_token()?;
                self.parse_top_const(true)
            }
            TokenKind::Intrinsic(ref name) if name == "fn" => self.parse_user_at_fn_top(),
            TokenKind::Intrinsic(ref name) if name == "derive" => self.parse_top_derive_attr(),
            TokenKind::Intrinsic(_) => {
                let _ = self.parse_expr()?;
                self.eat_optional_semi()
            }
            _ => self.parse_top_const(true),
        }
    }

    fn parse_comptime_fn_or_futamura_decl(&mut self) -> Result<(), Diagnostic> {
        let fn_tok = self.expect(&TokenKind::Fn, "`fn`")?;
        if let TokenKind::Intrinsic(at_name) = self.lexer.peek()?.kind.clone() {
            let at_tok = self.lexer.next_token()?;
            return self.parse_user_at_fn_after_name(at_name, fn_tok.span.merge(at_tok.span), true);
        }
        let (name, name_span) = self.expect_ident("function")?;
        if name.starts_with("__fut") || name.starts_with("__autofut_") { self.materialize_prior_futamura_users()?; }
        // A comptime declaration may replace either a generic template or a
        // generated symbol. Preserve earlier deferred bindings before either
        // definition changes, including when a projection chooses that name.
        let mut users: Vec<_> = self.deferred_scalar_functions.iter()
            .filter(|(n, def)| (def.called_functions.contains(&name)
                    || def.generic_bindings.values().any(|symbol| symbol == &name))
                && self.current_materialization_order.is_none_or(|order| def.declaration_order < order)
                && self.deferred_decl_context.as_ref().is_none_or(|ctx| ctx.functions.contains(*n)))
            .map(|(n, def)| (def.declaration_order, n.clone())).collect();
        users.sort_unstable();
        for (_, user) in users { self.materialize_scalar_function(&user)?; }
        // Generic `comptime fn name<T, const N: int>(...) -> Ret { ... }`:
        // store a monomorphizable template (is_pure_kw = true). Each type
        // instantiation becomes its own comptime-evaluable SirFunc, so the
        // same body can be folded at compile time for many element types.
        if self.lexer.peek()?.kind == TokenKind::LBracket {
            let gparams = self.parse_opt_generic_params()?;
            let tail_start = self.lexer.peek()?.span.start;
            let (_, param_pats) = self.parse_method_param_pats(&gparams, false)?;
            let ret_pat = if self.lexer.peek()?.kind == TokenKind::Arrow {
                self.lexer.next_token()?;
                Some(self.parse_type_pat(&gparams)?)
            } else {
                None
            };
            while self.lexer.peek()?.kind != TokenKind::LBrace
                && self.lexer.peek()?.kind != TokenKind::Eof
            {
                if self.lexer.peek()?.kind == TokenKind::Semi {
                    return Err(Diagnostic::error(
                        "E0112",
                        "generic function prototypes are not supported",
                        name_span,
                        "provide the generic template body before instantiation",
                    ));
                }
                self.lexer.next_token()?;
            }
            let (_, body_span) = self.capture_braced_source_slice()?;
            let fn_tail_src = self
                .lexer
                .source_slice(tail_start, body_span.end)
                .to_string();
            self.generic_fns.insert(
                name.clone(),
                crate::adt_generics::GenericFnTemplate {
                    name,
                    params: gparams,
                    param_pats,
                    ret_pat,
                    fn_tail_src,
                    is_pure_kw: true,
                    is_irq_safe_kw: false,
                    is_async_kw: false,
                    fn_span: fn_tok.span,
                    name_span,
                },
            );
            return Ok(());
        }
        if self.lexer.peek()?.kind != TokenKind::Eq {
            return self.parse_fn_def_after_name(true, false, false, fn_tok.span, name, name_span);
        }
        self.expect(&TokenKind::Eq, "`=`")?;
        let intr_tok = self.lexer.next_token()?;
        let TokenKind::Intrinsic(intr_name) = intr_tok.kind else {
            return Err(Diagnostic::error(
                "E0404",
                format!(
                    "expected `@futamura_1(...)`, `@futamura_compile(...)`, or `@cogen_compile(...)` after `comptime fn {name} =`",
                ),
                intr_tok.span,
                "expected Futamura projection intrinsic",
            )
            .with_fix(format!(
                "write `comptime fn {name} = @futamura_1(interp_fn, &PROGRAM)`"
            )));
        };
        if matches!(intr_name.as_str(), "futamura_1" | "specialize" | "futamura_compile" | "cogen_compile") {
            self.materialize_prior_futamura_users()?;
        }
        self.expect(&TokenKind::LParen, "`(`")?;

        match intr_name.as_str() {
            "futamura_1" | "specialize" => {
                let (interp_name, ispan) = self.expect_ident("interpreter function")?;
                let mut static_vals = Vec::new();
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::RParen {
                        break;
                    }
                    let arg = self.parse_expr()?;
                    let sv = Self::extract_static_val_or_err(&arg, ispan, &interp_name)?;
                    static_vals.push(sv);
                }
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                if static_vals.is_empty() {
                    return Err(Diagnostic::error(
                        "E0404",
                        format!("`@{intr_name}` requires at least 1 compile-time static argument"),
                        intr_tok.span.merge(end.span),
                        "missing static program argument",
                    )
                    .with_fix(format!(
                        "pass a static bytecode/pattern argument, e.g. `@{intr_name}({interp_name}, &BYTECODE)`"
                    )));
                }
                let (interp_func, orig_sig, static_mask) = self.resolve_interp_and_mask(
                    &interp_name,
                    static_vals.len(),
                    ispan.merge(end.span),
                )?;
                let target_func = crate::futamura::futamura_project_1(
                    &interp_func,
                    &static_mask,
                    name,
                    &static_vals,
                    &mut self.strings,
                    &mut self.report,
                );
                self.register_futamura_target(target_func, &orig_sig, &static_mask);
            }
            "futamura_compile" => {
                let comp_expr = self.parse_expr()?;
                let Some(ComptimeVal::Str(comp_key)) = comp_expr.comptime else {
                    return Err(Diagnostic::error(
                        "E0405",
                        "`@futamura_compile` first argument must be a 2nd-Projection compiler created by `@futamura_2(interp)` or `@cogen_compiler(cogen, interp)`",
                        intr_tok.span,
                        "expected `GeneratingExtension` compiler handle",
                    )
                    .with_fix("declare `comptime my_compiler = @futamura_2(interp_fn)` first"));
                };
                let gen_ext = self
                    .futamura_compilers
                    .get(&comp_key)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0405",
                            format!("unknown Futamura compiler handle `{comp_key}`"),
                            intr_tok.span,
                            "compiler handle not found",
                        )
                        .with_fix("declare `comptime my_compiler = @futamura_2(interp_fn)`")
                    })?;
                let mut static_vals = Vec::new();
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::RParen {
                        break;
                    }
                    let arg = self.parse_expr()?;
                    let sv = Self::extract_static_val_or_err(
                        &arg,
                        intr_tok.span,
                        &gen_ext.interp_func.name,
                    )?;
                    static_vals.push(sv);
                }
                self.expect(&TokenKind::RParen, "`)`")?;
                let orig_sig = self
                    .fn_sigs
                    .get(&gen_ext.interp_func.name)
                    .cloned()
                    .unwrap();
                let static_mask: Vec<bool> = (0..orig_sig.params.len())
                    .map(|i| gen_ext.bta.static_param_indices.contains(&i))
                    .collect();
                let target_func = gen_ext.compile_program(
                    name,
                    &static_vals,
                    &mut self.strings,
                    &mut self.report,
                );
                self.register_futamura_target(target_func, &orig_sig, &static_mask);
            }
            "cogen_compile" => {
                let cogen_expr = self.parse_expr()?;
                let Some(ComptimeVal::Str(cogen_key)) = cogen_expr.comptime else {
                    return Err(Diagnostic::error(
                        "E0406",
                        "`@cogen_compile` first argument must be a 3rd-Projection cogen engine created by `@futamura_3()`",
                        intr_tok.span,
                        "expected `CogenEngine` handle",
                    )
                    .with_fix("declare `comptime cogen = @futamura_3()` first"));
                };
                self.expect(&TokenKind::Comma, "`,`")?;
                let (interp_name, ispan) = self.expect_ident("interpreter function")?;
                let mut static_vals = Vec::new();
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::RParen {
                        break;
                    }
                    let arg = self.parse_expr()?;
                    let sv = Self::extract_static_val_or_err(&arg, ispan, &interp_name)?;
                    static_vals.push(sv);
                }
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let (interp_func, orig_sig, static_mask) = self.resolve_interp_and_mask(
                    &interp_name,
                    static_vals.len(),
                    ispan.merge(end.span),
                )?;
                let mut cogen = self
                    .futamura_cogens
                    .get(&cogen_key)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0406",
                            format!("unknown 3rd-Projection cogen handle `{cogen_key}`"),
                            intr_tok.span,
                            "cogen handle not found",
                        )
                        .with_fix("declare `comptime cogen = @futamura_3()` first")
                    })?;
                let gen_ext =
                    cogen.generate_compiler(&interp_func, &static_mask, &mut self.report);
                self.futamura_cogens.insert(cogen_key, cogen);
                let target_func = gen_ext.compile_program(
                    name,
                    &static_vals,
                    &mut self.strings,
                    &mut self.report,
                );
                self.register_futamura_target(target_func, &orig_sig, &static_mask);
            }
            other => {
                return Err(Diagnostic::error(
                    "E0404",
                    format!(
                        "unsupported intrinsic `@{other}` in `comptime fn {name} = ...` (expected `@futamura_1`, `@futamura_compile`, or `@cogen_compile`)"
                    ),
                    intr_tok.span,
                    "not a function-producing Futamura projection",
                )
                .with_fix(format!(
                    "use `comptime fn {name} = @futamura_1(interp_fn, &PROGRAM)`"
                )));
            }
        }

        self.eat_optional_semi()
    }

    fn comptime_to_static_val(cv: &ComptimeVal) -> Option<crate::futamura::StaticVal> {
        use crate::futamura::StaticVal;
        match cv {
            ComptimeVal::Int(v) => Some(StaticVal::Int(*v)),
            ComptimeVal::Bool(b) => Some(StaticVal::Bool(*b)),
            ComptimeVal::Str(s) => Some(StaticVal::Str(s.clone())),
            ComptimeVal::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        ComptimeVal::Int(v) => out.push(*v),
                        ComptimeVal::Bool(b) => out.push(i64::from(*b)),
                        _ => return None,
                    }
                }
                Some(StaticVal::IntArray(out))
            }
            _ => None,
        }
    }

    fn extract_static_val_or_err(
        arg: &ExprOut,
        span: Span,
        fn_name: &str,
    ) -> Result<crate::futamura::StaticVal, Diagnostic> {
        let Some(ref cv) = arg.comptime else {
            return Err(Diagnostic::error(
                "E0403",
                format!(
                    "static argument to Futamura specialization of `{fn_name}` must be known at compile time"
                ),
                span,
                "not a compile-time constant",
            )
            .with_fix("pass a `const` / `comptime` array slice `&BYTECODE`, string literal, or integer constant"));
        };
        Self::comptime_to_static_val(cv).ok_or_else(|| {
            Diagnostic::error(
                "E0403",
                format!(
                    "unsupported static value type `{}` for Futamura specialization of `{fn_name}`",
                    arg.ty.display()
                ),
                span,
                "expected `int`, `bool`, `str`, `[int; N]`, or `&[int]`",
            )
            .with_fix("encode the static DSL program as `[int; N]`, `&[int]`, `str`, or `int`")
        })
    }

    fn resolve_interp_and_mask(
        &mut self,
        interp_name: &str,
        num_static_supplied: usize,
        span: Span,
    ) -> Result<(SirFunc, FnSig, Vec<bool>), Diagnostic> {
        self.materialize_scalar_function(interp_name)?;
        let orig_sig = self.fn_sigs.get(interp_name).cloned().ok_or_else(|| {
            Diagnostic::error(
                "E0013",
                format!("unknown interpreter function `{interp_name}`"),
                span,
                "function not found",
            )
            .with_fix(format!("define `fn {interp_name}(...)` above this Futamura projection"))
        })?;
        let interp_func = self
            .funcs
            .iter()
            .find(|f| f.name == interp_name)
            .cloned()
            .ok_or_else(|| {
                Diagnostic::error(
                    "E0013",
                    format!("interpreter function `{interp_name}` has no body available for specialization"),
                    span,
                    "missing function body",
                )
                .with_fix(format!("define the body of `{interp_name}` before specializing it"))
            })?;
        if num_static_supplied > orig_sig.params.len() {
            return Err(Diagnostic::error(
                "E0104",
                format!(
                    "`{interp_name}` has {} parameter(s), but {} static argument(s) were supplied",
                    orig_sig.params.len(),
                    num_static_supplied
                ),
                span,
                "too many static arguments",
            )
            .with_fix(format!(
                "pass at most {} static argument(s) to specialize `{interp_name}`",
                orig_sig.params.len()
            )));
        }
        let decl_ct_count = orig_sig.comptime_params.iter().filter(|&&c| c).count();
        let static_mask = if decl_ct_count == num_static_supplied && decl_ct_count > 0 {
            orig_sig.comptime_params.clone()
        } else {
            (0..orig_sig.params.len())
                .map(|i| i < num_static_supplied)
                .collect()
        };
        Ok((interp_func, orig_sig, static_mask))
    }

    fn register_futamura_target(
        &mut self,
        target_func: SirFunc,
        orig_sig: &FnSig,
        static_mask: &[bool],
    ) {
        let mut dyn_params = Vec::new();
        for (i, p) in orig_sig.params.iter().enumerate() {
            if !static_mask.get(i).copied().unwrap_or(false) {
                dyn_params.push(p.clone());
            }
        }
        let dyn_len = dyn_params.len();
        if orig_sig.is_irq_safe {
            self.irq_safe_fns.insert(target_func.name.clone());
        }
        self.fn_sigs.insert(
            target_func.name.clone(),
            FnSig {
                name: target_func.name.clone(),
                params: dyn_params,
                comptime_params: vec![false; dyn_len],
                ret_ty: target_func.ret_ty.clone(),
                is_pure: target_func.is_pure,
                is_irq_safe: orig_sig.is_irq_safe,
                is_futamura_specialized: true,
                requires: Vec::new(),
                ensures: Vec::new(),
            },
        );
        self.funcs.push(target_func);
    }

    fn get_or_create_futamura_1_target(
        &mut self,
        interp_name: &str,
        static_mask: &[bool],
        static_vals: &[crate::futamura::StaticVal],
        span: Span,
    ) -> Result<String, Diagnostic> {
        self.materialize_prior_futamura_users()?;
        let hash = crate::futamura::StaticVal::fnv1a_hash_slice(static_vals);
        let cache_key = format!("{interp_name}:{static_mask:?}:{hash:016x}");
        if let Some(existing) = self.futamura_cache.get(&cache_key) {
            return Ok(existing.clone());
        }
        let (interp_func, orig_sig, _) =
            self.resolve_interp_and_mask(interp_name, static_vals.len(), span)?;
        let target_name = format!("__fut1_{interp_name}_{hash:016x}");
        let target_func = crate::futamura::futamura_project_1(
            &interp_func,
            static_mask,
            target_name.clone(),
            static_vals,
            &mut self.strings,
            &mut self.report,
        );
        self.register_futamura_target(target_func, &orig_sig, static_mask);
        self.futamura_cache.insert(cache_key, target_name.clone());
        Ok(target_name)
    }

    fn try_auto_futamura_target(
        &mut self,
        interp_name: &str,
        static_mask: &[bool],
        static_vals: &[crate::futamura::StaticVal],
    ) -> Option<String> {
        let hash = crate::futamura::StaticVal::fnv1a_hash_slice(static_vals);
        let cache_key = format!("auto:{interp_name}:{static_mask:?}:{hash:016x}");
        if let Some(existing) = self.futamura_cache.get(&cache_key) {
            return Some(existing.clone());
        }
        let orig_sig = self.fn_sigs.get(interp_name)?.clone();
        let interp_func = self.funcs.iter().find(|f| f.name == interp_name)?.clone();
        if !crate::futamura::stmts_contain_while(&interp_func.body) {
            return None;
        }
        let comp_key = format!("__auto_cogen:{interp_name}:{static_mask:?}");
        let mut tmp_rep = SuperoptReport::default();
        let gen_ext = if let Some(c) = self.futamura_compilers.get(&comp_key) {
            c.clone()
        } else {
            let mut cogen = crate::futamura::CogenEngine::new();
            let c = cogen.generate_compiler(&interp_func, static_mask, &mut tmp_rep);
            if c.bta.state_slots.is_empty() {
                return None;
            }
            self.futamura_compilers.insert(comp_key, c.clone());
            c
        };
        let target_name = format!("__autofut_{interp_name}_{hash:016x}");
        let spec_fn = gen_ext.compile_program(
            target_name.clone(),
            static_vals,
            &mut self.strings,
            &mut tmp_rep,
        );
        if crate::futamura::stmts_contain_while(&spec_fn.body) {
            return None;
        }
        self.report.futamura_1st_specializations += 1;
        self.report.futamura_2nd_compilers += tmp_rep.futamura_2nd_compilers;
        self.report.futamura_3rd_cogens += tmp_rep.futamura_3rd_cogens;
        self.report.futamura_direct_cfg_states += tmp_rep.futamura_direct_cfg_states;
        self.report.supercomp_futamura_projections += 1;
        self.report.notes.extend(tmp_rep.notes);
        self.register_futamura_target(spec_fn, &orig_sig, static_mask);
        self.futamura_cache.insert(cache_key, target_name.clone());
        Some(target_name)
    }

    fn set_compile_const(&mut self, name: String, val: ComptimeVal) {
        if self.consts.get(&name) != Some(&val) {
            self.next_const_context = self.next_const_context.checked_add(1)
                .expect("compile-time constant context counter exhausted");
            self.const_context = self.next_const_context;
        }
        self.consts.insert(name, val);
    }

    fn parse_top_const(&mut self, already_ate_kw: bool) -> Result<(), Diagnostic> {
        if !already_ate_kw {
            self.lexer.next_token()?;
        }
        let (name, span) = self.expect_ident("constant")?;
        let explicit_ty = if self.lexer.peek()?.kind == TokenKind::Colon {
            self.lexer.next_token()?;
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Eq, "`=`")?;
        let expr = self.parse_expr()?;
        let val = expr.comptime.ok_or_else(|| {
            Diagnostic::error(
                "E0402",
                format!("constant `{name}` initializer is not known at compile time"),
                span,
                "must be evaluable at compile time",
            )
            .with_why("top-level `const` and `comptime` bindings are evaluated during compilation with zero runtime cost")
            .with_fix("use only pure functions, literals, or other `comptime` values here")
        })?;
        if let Some(decl_ty) = explicit_ty {
            self.verify_type_compat(&decl_ty, &expr.ty, span, &name)?;
        }
        self.set_compile_const(name, val);
        self.report.comptime_folds += 1;
        self.eat_optional_semi()
    }

    fn parse_opt_generic_params(
        &mut self,
    ) -> Result<Vec<crate::adt_generics::GenericParam>, Diagnostic> {
        if self.lexer.peek()?.kind != TokenKind::LBracket {
            return Ok(Vec::new());
        }
        self.lexer.next_token()?;
        let mut out = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBracket {
            if self.lexer.peek()?.kind == TokenKind::Const {
                self.lexer.next_token()?;
                let (cname, _) = self.expect_ident("const generic parameter")?;
                self.expect(&TokenKind::Colon, "`:` after const generic parameter")?;
                let cty = self.parse_type()?;
                out.push(crate::adt_generics::GenericParam::ConstParam {
                    name: cname,
                    ty: cty,
                });
            } else {
                let (tname, _) = self.expect_ident("type parameter")?;
                let mut bounds = Vec::new();
                if self.lexer.peek()?.kind == TokenKind::Colon {
                    self.lexer.next_token()?;
                    loop {
                        let (bname, bspan) = self.expect_ident("trait bound")?;
                        let Some(tdef_arity) =
                            self.traits.get(&bname).map(|td| td.params.len())
                        else {
                            return Err(Diagnostic::error(
                                "E0701",
                                format!("unknown trait `{bname}` in generic bound `{tname}: {bname}`"),
                                bspan,
                                "trait not found",
                            )
                            .with_fix(format!(
                                "declare `trait {bname} {{ ... }}` first, or use a prelude trait (`Eq`, `Ord`, `Hash`, `Default`)"
                            )));
                        };
                        let mut bargs = Vec::new();
                        if self.lexer.peek()?.kind == TokenKind::LBracket {
                            self.lexer.next_token()?;
                            while self.lexer.peek()?.kind != TokenKind::RBracket {
                                bargs.push(self.parse_type_pat(&out)?);
                                if self.lexer.peek()?.kind == TokenKind::Comma {
                                    self.lexer.next_token()?;
                                } else {
                                    break;
                                }
                            }
                            self.expect(&TokenKind::RBracket, "`]` closing trait bound arguments")?;
                        }
                        if bargs.len() != tdef_arity {
                            return Err(Diagnostic::error(
                                "E0604",
                                format!(
                                    "trait `{bname}` expects {tdef_arity} generic argument(s), found {}",
                                    bargs.len()
                                ),
                                bspan,
                                "trait generic argument count mismatch",
                            )
                            .with_fix(format!("pass {tdef_arity} type argument(s) to `{bname}`")));
                        }
                        bounds.push(crate::adt_generics::TraitBound {
                            trait_name: bname,
                            args: bargs,
                        });
                        if self.lexer.peek()?.kind == TokenKind::Plus {
                            self.lexer.next_token()?;
                        } else {
                            break;
                        }
                    }
                }
                out.push(crate::adt_generics::GenericParam::TypeParam {
                    name: tname,
                    bounds,
                });
            }
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            } else {
                break;
            }
        }
        self.expect(&TokenKind::RBracket, "`]` closing generic parameters")?;
        Ok(out)
    }

    fn capture_braced_source_slice(&mut self) -> Result<(String, Span), Diagnostic> {
        let open = self.expect(&TokenKind::LBrace, "`{`")?;
        let mut depth = 1usize;
        let mut end_span = open.span;
        while depth > 0 {
            let tok = self.lexer.next_token()?;
            match tok.kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    depth -= 1;
                    end_span = tok.span;
                }
                TokenKind::Eof => {
                    return Err(Diagnostic::error(
                        "E0009",
                        "unclosed `{` in generic or deferred body",
                        open.span,
                        "missing closing `}`",
                    ));
                }
                _ => {}
            }
        }
        let slice = self
            .lexer
            .source_slice(open.span.start, end_span.end)
            .to_string();
        Ok((slice, open.span.merge(end_span)))
    }

    fn parse_generic_args_for_params(
        &mut self,
        gparams: &[crate::adt_generics::GenericParam],
        base_name: &str,
        span: Span,
    ) -> Result<Vec<crate::adt_generics::GenericArg>, Diagnostic> {
        self.expect(&TokenKind::LBracket, "`[` in generic instantiation")?;
        let mut args = Vec::new();
        let mut idx = 0usize;
        while self.lexer.peek()?.kind != TokenKind::RBracket {
            let expect_const = matches!(
                gparams.get(idx),
                Some(crate::adt_generics::GenericParam::ConstParam { .. })
            );
            if expect_const {
                let Some(crate::adt_generics::GenericParam::ConstParam { ty: expected_ty, .. }) =
                    gparams.get(idx).cloned()
                else {
                    unreachable!()
                };
                let prev_ct = std::mem::replace(&mut self.in_comptime_eval, true);
                let e_res = self.parse_expr();
                self.in_comptime_eval = prev_ct;
                let expr = e_res?;
                self.verify_type_compat(&expected_ty, &expr.ty, span, base_name)?;
                let Some(cval) = expr.comptime else {
                    return Err(Diagnostic::error(
                        "E0604",
                        format!("const generic argument to `{base_name}` must be a compile-time constant"),
                        span,
                        "expected compile-time constant",
                    ));
                };
                args.push(crate::adt_generics::GenericArg::ConstArg {
                    ty: expected_ty,
                    val: cval,
                });
            } else {
                let ty = self.parse_type()?;
                args.push(crate::adt_generics::GenericArg::TypeArg(ty));
            }
            idx += 1;
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            } else {
                break;
            }
        }
        let close = self.expect(&TokenKind::RBracket, "`]`")?;
        if args.len() != gparams.len() {
            return Err(Diagnostic::error(
                "E0604",
                format!(
                    "`{base_name}` expects {} generic argument(s), found {}",
                    gparams.len(),
                    args.len()
                ),
                span.merge(close.span),
                "generic argument count mismatch",
            ));
        }
        Ok(args)
    }

    fn instantiate_generic_type(
        &mut self,
        base_name: &str,
        gargs: Vec<crate::adt_generics::GenericArg>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let mangled = crate::adt_generics::mangle_generic_name(base_name, &gargs);
        if self.structs.iter().any(|s| s.name == mangled) {
            return Ok(Type::Struct(mangled));
        }
        if self.enums.iter().any(|e| e.name == mangled) {
            return Ok(Type::Enum(mangled));
        }
        let disp = crate::adt_generics::display_generic_name(base_name, &gargs);
        self.generic_inst_origins
            .insert(mangled.clone(), (base_name.to_string(), gargs.clone()));

        if let Some(stpl) = self.generic_structs.get(base_name).cloned() {
            if gargs.len() != stpl.params.len() {
                return Err(Diagnostic::error(
                    "E0604",
                    format!(
                        "generic struct `{base_name}` expects {} argument(s), found {}",
                        stpl.params.len(),
                        gargs.len()
                    ),
                    span,
                    "arity mismatch",
                ));
            }
            self.verify_generic_param_bounds(&stpl.params, &gargs, base_name, span)?;
            let saved_t = self.type_param_env.clone();
            let saved_c = self.const_param_env.clone();
            for (gp, ga) in stpl.params.iter().zip(gargs.iter()) {
                match (gp, ga) {
                    (
                        crate::adt_generics::GenericParam::TypeParam { name: n, .. },
                        crate::adt_generics::GenericArg::TypeArg(t),
                    ) => {
                        self.type_param_env.insert(n.clone(), t.clone());
                    }
                    (
                        crate::adt_generics::GenericParam::ConstParam { name: n, .. },
                        crate::adt_generics::GenericArg::ConstArg { val, .. },
                    ) => {
                        self.const_param_env.insert(n.clone(), val.clone());
                    }
                    _ => {}
                }
            }
            let m_clone = mangled.clone();
            let res = self.with_saved_fn_state(&stpl.body_src, |this| {
                this.parse_concrete_struct_body(m_clone, stpl.span)
            });
            self.type_param_env = saved_t;
            self.const_param_env = saved_c;
            res?;
            if let Some(ds) = self.deferred_type_derives.get(base_name).cloned() {
                self.apply_derives_to_struct(&mangled, &[], &ds)?;
            }
            return Ok(Type::Struct(mangled));
        }

        if let Some(etpl) = self.generic_enums.get(base_name).cloned() {
            if gargs.len() != etpl.params.len() {
                return Err(Diagnostic::error(
                    "E0604",
                    format!(
                        "generic enum `{base_name}` expects {} argument(s), found {}",
                        etpl.params.len(),
                        gargs.len()
                    ),
                    span,
                    "arity mismatch",
                ));
            }
            self.verify_generic_param_bounds(&etpl.params, &gargs, base_name, span)?;
            let kind = if base_name == "Option" {
                let crate::adt_generics::GenericArg::TypeArg(ref st) = gargs[0] else {
                    unreachable!()
                };
                crate::adt_generics::AdtKind::Option {
                    some_ty: st.clone(),
                }
            } else if base_name == "Result" {
                let crate::adt_generics::GenericArg::TypeArg(ref ot) = gargs[0] else {
                    unreachable!()
                };
                let crate::adt_generics::GenericArg::TypeArg(ref et) = gargs[1] else {
                    unreachable!()
                };
                crate::adt_generics::AdtKind::Result {
                    ok_ty: ot.clone(),
                    err_ty: et.clone(),
                }
            } else {
                crate::adt_generics::AdtKind::User
            };
            let saved_t = self.type_param_env.clone();
            let saved_c = self.const_param_env.clone();
            for (gp, ga) in etpl.params.iter().zip(gargs.iter()) {
                match (gp, ga) {
                    (
                        crate::adt_generics::GenericParam::TypeParam { name: n, .. },
                        crate::adt_generics::GenericArg::TypeArg(t),
                    ) => {
                        self.type_param_env.insert(n.clone(), t.clone());
                    }
                    (
                        crate::adt_generics::GenericParam::ConstParam { name: n, .. },
                        crate::adt_generics::GenericArg::ConstArg { val, .. },
                    ) => {
                        self.const_param_env.insert(n.clone(), val.clone());
                    }
                    _ => {}
                }
            }
            let m_clone = mangled.clone();
            let res = self.with_saved_fn_state(&etpl.body_src, |this| {
                this.parse_concrete_enum_body(m_clone, disp, kind, etpl.span)
            });
            self.type_param_env = saved_t;
            self.const_param_env = saved_c;
            res?;
            if let Some(ds) = self.deferred_type_derives.get(base_name).cloned() {
                self.apply_derives_to_enum(&mangled, &ds)?;
            }
            if self.adts.contains_key(&mangled) {
                return Ok(Type::Struct(mangled));
            } else {
                return Ok(Type::Enum(mangled));
            }
        }

        Err(Diagnostic::error(
            "E0012",
            format!("unknown generic type `{base_name}`"),
            span,
            "generic type not found",
        ))
    }

    fn parse_concrete_struct_body(
        &mut self,
        name: String,
        head_span: Span,
    ) -> Result<(), Diagnostic> {
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut flat_fields = Vec::new();
        let mut logical_fields = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let (fname, fspan) = self.expect_ident("field")?;
            self.expect(&TokenKind::Colon, "`:`")?;
            let fty = self.parse_type()?;
            let leaves =
                crate::adt_generics::flatten_value_type_to_scalars(&fty, &self.structs, fspan, &name)?;
            let qword_offset = flat_fields.len();
            let qword_len = leaves.len();
            if qword_len == 1 && !matches!(fty, Type::Struct(_) | Type::Array(_, _)) {
                flat_fields.push((fname.clone(), fty.clone()));
            } else {
                for (k, lty) in leaves.into_iter().enumerate() {
                    flat_fields.push((format!("{fname}${k}"), lty));
                }
            }
            logical_fields.push(crate::adt_generics::LogicalField {
                name: fname,
                ty: fty,
                qword_offset,
                qword_len,
            });
            if self.lexer.peek()?.kind == TokenKind::Comma
                || self.lexer.peek()?.kind == TokenKind::Semi
            {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        self.logical_structs.insert(
            name.clone(),
            crate::adt_generics::LogicalStructDef {
                name: name.clone(),
                logical_fields,
            },
        );
        self.struct_names.insert(name.clone());
        self.structs.push(StructDef {
            name,
            fields: flat_fields,
            span: head_span.merge(end.span),
        });
        Ok(())
    }

    fn parse_struct_def(&mut self) -> Result<(), Diagnostic> {
        let derives = std::mem::take(&mut self.pending_derives);
        let kw = self.lexer.next_token()?;
        let (name, name_span) = self.expect_ident("struct")?;
        let gparams = self.parse_opt_generic_params()?;
        if !gparams.is_empty() {
            let (body_src, bspan) = self.capture_braced_source_slice()?;
            self.generic_structs.insert(
                name.clone(),
                crate::adt_generics::GenericStructTemplate {
                    name: name.clone(),
                    params: gparams.clone(),
                    body_src,
                    span: kw.span.merge(name_span).merge(bspan),
                },
            );
            if !derives.is_empty() {
                self.apply_derives_to_struct(&name, &gparams, &derives)?;
            }
            return Ok(());
        }
        self.parse_concrete_struct_body(name.clone(), kw.span.merge(name_span))?;
        if !derives.is_empty() {
            self.apply_derives_to_struct(&name, &[], &derives)?;
        }
        Ok(())
    }

    fn parse_concrete_enum_body(
        &mut self,
        name: String,
        display_name: String,
        kind: crate::adt_generics::AdtKind,
        head_span: Span,
    ) -> Result<(), Diagnostic> {
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut unit_variants = Vec::new();
        let mut adt_raw_variants: Vec<(String, Vec<Type>)> = Vec::new();
        let mut has_payload = !matches!(kind, crate::adt_generics::AdtKind::User);
        let mut next_val = 0i64;

        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let (vname, _) = self.expect_ident("enum variant")?;
            if self.lexer.peek()?.kind == TokenKind::LParen {
                has_payload = true;
                self.lexer.next_token()?;
                let mut ptys = Vec::new();
                while self.lexer.peek()?.kind != TokenKind::RParen {
                    ptys.push(self.parse_type()?);
                    if self.lexer.peek()?.kind == TokenKind::Comma {
                        self.lexer.next_token()?;
                    } else {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen, "`)` in ADT variant payload")?;
                adt_raw_variants.push((vname.clone(), ptys));
                unit_variants.push((vname, next_val));
            } else if self.lexer.peek()?.kind == TokenKind::Eq {
                self.lexer.next_token()?;
                let vexpr = self.parse_expr()?;
                if let Some(ComptimeVal::Int(v)) = vexpr.comptime {
                    next_val = v;
                }
                adt_raw_variants.push((vname.clone(), Vec::new()));
                unit_variants.push((vname, next_val));
            } else {
                adt_raw_variants.push((vname.clone(), Vec::new()));
                unit_variants.push((vname, next_val));
            }
            next_val += 1;
            if self.lexer.peek()?.kind == TokenKind::Comma
                || self.lexer.peek()?.kind == TokenKind::Semi
            {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        let full_span = head_span.merge(end.span);

        if has_payload {
            let (sdef, adt) = crate::adt_generics::build_adt_and_struct(
                name.clone(),
                display_name,
                kind,
                adt_raw_variants,
                &self.structs,
                full_span,
            )?;
            self.struct_names.insert(sdef.name.clone());
            self.structs.push(sdef);
            self.adts.insert(name, adt);
        } else {
            for (vname, val) in &unit_variants {
                self.set_compile_const(format!("{name}::{vname}"), ComptimeVal::Int(*val));
            }
            self.enums.push(EnumDef {
                name,
                variants: unit_variants,
                span: full_span,
            });
        }
        Ok(())
    }

    fn parse_enum_def(&mut self) -> Result<(), Diagnostic> {
        let derives = std::mem::take(&mut self.pending_derives);
        let kw = self.lexer.next_token()?;
        let (name, name_span) = self.expect_ident("enum")?;
        let gparams = self.parse_opt_generic_params()?;
        if !gparams.is_empty() {
            self.deferred_type_derives.insert(name.clone(), derives);
            let (body_src, bspan) = self.capture_braced_source_slice()?;
            self.generic_enums.insert(
                name.clone(),
                crate::adt_generics::GenericEnumTemplate {
                    name,
                    params: gparams,
                    body_src,
                    span: kw.span.merge(name_span).merge(bspan),
                },
            );
            return Ok(());
        }
        let disp = name.clone();
        self.parse_concrete_enum_body(
            name.clone(),
            disp,
            crate::adt_generics::AdtKind::User,
            kw.span.merge(name_span),
        )?;
        if !derives.is_empty() {
            self.apply_derives_to_enum(&name, &derives)?;
        }
        Ok(())
    }

    fn parse_test_block(&mut self) -> Result<(), Diagnostic> {
        let t_tok = self.expect(&TokenKind::Test, "`test`")?;
        let name_tok = self.lexer.next_token()?;
        let label = match name_tok.kind {
            TokenKind::Str(s) => s,
            other => {
                return Err(Diagnostic::error(
                    "E0009",
                    format!(
                        "expected string literal name after `test`, found `{}`",
                        Self::token_desc(&other)
                    ),
                    name_tok.span,
                    "expected `test \"description\" { ... }`",
                ));
            }
        };
        let idx = self.parsed_tests.len();
        let fn_name = format!("__golda_test_{idx}");

        // Always typecheck and ownership-verify `test "..." { ... }`!
        self.locals.clear();
        self.scopes.clear();
        self.local_slice_tainted_slots.clear();
        self.pending_stmts.clear();
        self.defers.clear();
        self.in_defer_depth = 0;
        self.scope_depth = 1;
        self.in_parallel_depth = 0;
        self.in_loop_depth = 0;
        self.current_ret_ty = Type::Void;
        self.current_sret_slot = None;
        self.current_fn_pure = false;
        self.current_fn_irq_safe = false;
        self.current_ensures.clear();
        self.current_fn_name = fn_name.clone();
        self.in_test_block = true;

        let mut body = self.parse_block(false)?;
        self.in_test_block = false;

        if !Self::stmts_definitely_diverge(&body) {
            self.emit_scope_defers(1, 1, false, &mut body)?;
            self.check_unfreed_linear_in_scope(1, t_tok.span)?;
        }
        self.defers.clear();

        let locals = std::mem::take(&mut self.locals);
        let matches_filter = self
            .test_filter
            .as_ref()
            .is_none_or(|pat| label.contains(pat.as_str()));

        if self.test_mode && matches_filter {
            self.fn_sigs.insert(
                fn_name.clone(),
                FnSig {
                    name: fn_name.clone(),
                    params: Vec::new(),
                    comptime_params: Vec::new(),
                    ret_ty: Type::Void,
                    is_pure: false,
                    is_irq_safe: false,
                    is_futamura_specialized: false,
                    requires: Vec::new(),
                    ensures: Vec::new(),
                },
            );
            self.funcs.push(SirFunc {
                name: fn_name.clone(),
                params: Vec::new(),
                ret_ty: Type::Void,
                is_pure: false,
                is_async: false,
                locals,
                body,
                span: t_tok.span.merge(name_tok.span),
            });
            self.parsed_tests.push((label, fn_name));
        }
        Ok(())
    }

    fn parse_macro_def(&mut self) -> Result<(), Diagnostic> {
        self.lexer.next_token()?; // `macro`
        let (name, _) = self.expect_ident("macro")?;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let (p, _) = self.expect_ident("macro parameter")?;
            params.push(p);
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        self.expect(&TokenKind::RParen, "`)`")?;

        if self.lexer.peek()?.kind == TokenKind::FatArrow {
            self.lexer.next_token()?;
            let mut toks = Vec::new();
            let mut depth = 0usize;
            loop {
                let p = self.lexer.peek()?;
                if p.kind == TokenKind::Eof
                    || (depth == 0 && (p.had_newline || p.kind == TokenKind::Semi))
                {
                    break;
                }
                let t = self.lexer.next_token()?;
                match t.kind {
                    TokenKind::LParen | TokenKind::LBrace | TokenKind::LBracket => depth += 1,
                    TokenKind::RParen | TokenKind::RBrace | TokenKind::RBracket => {
                        depth = depth.saturating_sub(1);
                    }
                    _ => {}
                }
                toks.push(Self::token_to_source(&t.kind));
            }
            self.eat_optional_semi()?;
            self.macros.insert(
                name,
                MacroDef {
                    params,
                    body_src: toks.join(" "),
                    is_expr: true,
                },
            );
        } else {
            let body_src = self.capture_brace_block_source()?;
            self.macros.insert(
                name,
                MacroDef {
                    params,
                    body_src,
                    is_expr: false,
                },
            );
        }
        Ok(())
    }

    fn token_to_source(k: &TokenKind) -> String {
        match k {
            TokenKind::Int(v) => v.to_string(),
            TokenKind::FloatBits(b) => crate::lexer::dragonbox_format_f64(*b),
            TokenKind::Str(s) => format!(
                "\"{}\"",
                s.replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
            ),
            TokenKind::Ident(s) => s.clone(),
            TokenKind::Intrinsic(s) => format!("@{s}"),
            TokenKind::Fn => "fn".into(),
            TokenKind::Dependent => "dependent".into(),
            TokenKind::Pure => "pure".into(),
            TokenKind::Let => "let".into(),
            TokenKind::Mut => "mut".into(),
            TokenKind::Const => "const".into(),
            TokenKind::Comptime => "comptime".into(),
            TokenKind::If => "if".into(),
            TokenKind::Else => "else".into(),
            TokenKind::While => "while".into(),
            TokenKind::For => "for".into(),
            TokenKind::In => "in".into(),
            TokenKind::Return => "return".into(),
            TokenKind::True => "true".into(),
            TokenKind::False => "false".into(),
            TokenKind::And => "and".into(),
            TokenKind::Or => "or".into(),
            TokenKind::Not => "not".into(),
            TokenKind::TyInt => "int".into(),
            TokenKind::TyBool => "bool".into(),
            TokenKind::TyStr => "str".into(),
            TokenKind::TyVoid => "void".into(),
            TokenKind::TyOwnedBuf => "OwnedBuf".into(),
            TokenKind::Plus => "+".into(),
            TokenKind::Minus => "-".into(),
            TokenKind::Star => "*".into(),
            TokenKind::Slash => "/".into(),
            TokenKind::SafeDiv => "/?".into(),
            TokenKind::Percent => "%".into(),
            TokenKind::Amp => "&".into(),
            TokenKind::Pipe => "|".into(),
            TokenKind::Caret => "^".into(),
            TokenKind::Tilde => "~".into(),
            TokenKind::Shl => "<<".into(),
            TokenKind::Shr => ">>".into(),
            TokenKind::Eq => "=".into(),
            TokenKind::PlusEq => "+=".into(),
            TokenKind::MinusEq => "-=".into(),
            TokenKind::StarEq => "*=".into(),
            TokenKind::CaretEq => "^=".into(),
            TokenKind::AmpEq => "&=".into(),
            TokenKind::PipeEq => "|=".into(),
            TokenKind::EqEq => "==".into(),
            TokenKind::NotEq => "!=".into(),
            TokenKind::Lt => "<".into(),
            TokenKind::Le => "<=".into(),
            TokenKind::Gt => ">".into(),
            TokenKind::Ge => ">=".into(),
            TokenKind::DotDot => "..".into(),
            TokenKind::DotDotEq => "..=".into(),
            TokenKind::Arrow => "->".into(),
            TokenKind::FatArrow => "=>".into(),
            TokenKind::Dot => ".".into(),
            TokenKind::Comma => ",".into(),
            TokenKind::Colon => ":".into(),
            TokenKind::ColonColon => "::".into(),
            TokenKind::Semi => ";".into(),
            TokenKind::LParen => "(".into(),
            TokenKind::RParen => ")".into(),
            TokenKind::LBrace => "{".into(),
            TokenKind::RBrace => "}".into(),
            TokenKind::LBracket => "[".into(),
            TokenKind::RBracket => "]".into(),
            other => Self::token_desc(other),
        }
    }

    fn expand_hygienic_macro(&mut self, mdef: &MacroDef, args_src: &[String]) -> Result<String, Diagnostic> {
        self.materialize_prior_hygiene_users()?;
        self.macro_hygiene_counter += 1;
        let hyg_id = self.macro_hygiene_counter;
        let mut sub_lex = Lexer::new(&mdef.body_src);

        // First scan: collect internal `let [mut] <name>` bindings for hygiene!
        let mut local_renames: HashMap<String, String> = HashMap::new();
        let mut raw_tokens = Vec::new();
        while sub_lex.peek()?.kind != TokenKind::Eof {
            raw_tokens.push(sub_lex.next_token()?);
        }
        for i in 0..raw_tokens.len() {
            if raw_tokens[i].kind == TokenKind::Let {
                let ident_idx = if raw_tokens.get(i + 1).is_some_and(|t| t.kind == TokenKind::Mut) {
                    i + 2
                } else {
                    i + 1
                };
                if let Some(Token {
                    kind: TokenKind::Ident(vname),
                    ..
                }) = raw_tokens.get(ident_idx)
                {
                    if !mdef.params.contains(vname) {
                        local_renames.insert(vname.clone(), format!("__hyg_{hyg_id}_{vname}"));
                    }
                }
            }
        }

        let mut out_parts = Vec::with_capacity(raw_tokens.len() + 4);
        for tok in &raw_tokens {
            if tok.had_newline {
                out_parts.push("\n".to_string());
            }
            if let TokenKind::Ident(ref id) = tok.kind {
                if let Some(pos) = mdef.params.iter().position(|p| p == id) {
                    if mdef.is_expr {
                        out_parts.push(format!("({})", args_src[pos]));
                    } else {
                        out_parts.push(args_src[pos].clone());
                    }
                    continue;
                }
                if let Some(hyg_name) = local_renames.get(id) {
                    out_parts.push(hyg_name.clone());
                    continue;
                }
            }
            out_parts.push(Self::token_to_source(&tok.kind));
        }
        Ok(out_parts.join(" "))
    }

    fn capture_macro_call_args(&mut self, expected_arity: usize, call_span: Span, mname: &str) -> Result<Vec<String>, Diagnostic> {
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut args = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let mut arg_toks = Vec::new();
            let mut depth = 0usize;
            loop {
                let p = self.lexer.peek()?;
                if p.kind == TokenKind::Eof {
                    break;
                }
                if depth == 0 && (p.kind == TokenKind::Comma || p.kind == TokenKind::RParen) {
                    break;
                }
                let t = self.lexer.next_token()?;
                match t.kind {
                    TokenKind::LParen | TokenKind::LBrace | TokenKind::LBracket => depth += 1,
                    TokenKind::RParen | TokenKind::RBrace | TokenKind::RBracket => {
                        depth = depth.saturating_sub(1);
                    }
                    _ => {}
                }
                arg_toks.push(Self::token_to_source(&t.kind));
            }
            args.push(arg_toks.join(" "));
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RParen, "`)`")?;
        if args.len() != expected_arity {
            return Err(Diagnostic::error(
                "E0403",
                format!(
                    "macro `{mname}` expects {expected_arity} argument(s), got {}",
                    args.len()
                ),
                call_span.merge(end.span),
                "wrong number of macro arguments",
            ));
        }
        Ok(args)
    }

    fn splice_and_parse_stmts(
        &mut self,
        spliced: &str,
        out: &mut Vec<SirStmt>,
    ) -> Result<(), Diagnostic> {
        let saved = std::mem::replace(&mut self.lexer, Lexer::new(spliced));
        let res = (|| -> Result<(), Diagnostic> {
            while self.lexer.peek()?.kind != TokenKind::Eof {
                self.parse_stmt(out)?;
            }
            Ok(())
        })();
        self.lexer = saved;
        res
    }

    fn splice_and_parse_expr(&mut self, spliced: &str) -> Result<ExprOut, Diagnostic> {
        let saved = std::mem::replace(&mut self.lexer, Lexer::new(spliced));
        let res = self.parse_expr();
        self.lexer = saved;
        res
    }

    fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        let tok = self.lexer.next_token()?;
        match tok.kind {
            TokenKind::TyInt => {
                if self.lexer.peek()?.kind == TokenKind::LBracket {
                    self.lexer.next_token()?;
                    let lo_expr = self.parse_expr()?;
                    if self.lexer.peek()?.kind == TokenKind::DotDotEq {
                        self.lexer.next_token()?;
                    } else {
                        self.expect(&TokenKind::DotDot, "`..` in refinement range `int[lo..hi]`")?;
                    }
                    let hi_expr = self.parse_expr()?;
                    let end = self.expect(&TokenKind::RBracket, "`]`")?;
                    let lo = match lo_expr.comptime {
                        Some(ComptimeVal::Int(v)) => v as i128,
                        _ => {
                            return Err(Diagnostic::error(
                                "E0106",
                                "refinement lower bound must be a compile-time integer",
                                tok.span.merge(end.span),
                                "not a compile-time constant",
                            )
                            .with_fix("use integer literals or `const`/`comptime` bounds, e.g. `int[1..1000]`"));
                        }
                    };
                    let hi = match hi_expr.comptime {
                        Some(ComptimeVal::Int(v)) => v as i128,
                        _ => {
                            return Err(Diagnostic::error(
                                "E0106",
                                "refinement upper bound must be a compile-time integer",
                                tok.span.merge(end.span),
                                "not a compile-time constant",
                            )
                            .with_fix("use integer literals or `const`/`comptime` bounds, e.g. `int[1..1000]`"));
                        }
                    };
                    if lo > hi {
                        return Err(Diagnostic::error(
                            "E0106",
                            format!("empty refinement range `int[{lo}..{hi}]` (`lo > hi`)"),
                            tok.span.merge(end.span),
                            "lower bound exceeds upper bound",
                        )
                        .with_fix(format!("swap bounds to `int[{hi}..{lo}]`")));
                    }
                    Ok(Type::Int(Interval::range(lo, hi)))
                } else {
                    Ok(Type::int())
                }
            }
            TokenKind::TyFloat => Ok(Type::float()),
            TokenKind::TyI64x4 => Ok(Type::I64x4),
            TokenKind::TyF64x4 => Ok(Type::F64x4),
            TokenKind::TyBool => Ok(Type::Bool),
            TokenKind::TyStr => Ok(Type::Str),
            TokenKind::TyVoid => Ok(Type::Void),
            TokenKind::TyOwnedBuf => Ok(Type::OwnedBuf),
            TokenKind::TyDmaBuf => Ok(Type::DmaBuf),
            TokenKind::TyDmaInFlight => Ok(Type::DmaInFlight),
            TokenKind::LBracket => {
                let elem_ty = self.parse_type()?;
                self.expect(&TokenKind::Semi, "`;` in array type `[T; N]`")?;
                let len_expr = self.parse_expr()?;
                let end = self.expect(&TokenKind::RBracket, "`]`")?;
                let len = match len_expr.comptime {
                    Some(ComptimeVal::Int(n)) if n > 0 => n as usize,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0107",
                            "array length must be a positive compile-time integer",
                            tok.span.merge(end.span),
                            "invalid array size",
                        )
                        .with_fix("write `[int; 16]` or `[int; MY_CONST]` where `MY_CONST > 0`"));
                    }
                };
                Ok(Type::Array(Box::new(elem_ty), len))
            }
            TokenKind::Amp => {
                let mutable = if self.lexer.peek()?.kind == TokenKind::Mut {
                    self.lexer.next_token()?;
                    true
                } else {
                    false
                };
                if self.lexer.peek()?.kind!=TokenKind::LBracket {
                    if mutable {return Err(Diagnostic::error("E0114","mutable scalar references are not supported",tok.span,"use a shared `&T`"));}
                    let inner=self.parse_type()?;
                    if matches!(&inner,Type::Int(iv) if *iv!=Interval::full_i64()){return Err(Diagnostic::error("E0114","refined reference types require a dependent runtime contract",tok.span,"use `&int` and check the read value"));}
                    if !(inner.is_int()||inner.is_float()||matches!(inner,Type::Bool)) {return Err(Diagnostic::error("E0114","shared references currently require a scalar referent",tok.span,"unsupported reference layout"));}
                    return Ok(Type::Ref(Box::new(inner)));
                }
                self.expect(&TokenKind::LBracket, "`[` in slice type `&[T]`")?;
                let elem_ty = self.parse_type()?;
                self.expect(&TokenKind::RBracket, "`]` in slice type `&[T]`")?;
                Ok(Type::Slice {
                    elem: Box::new(elem_ty),
                    mutable,
                })
            }
            TokenKind::Intrinsic(name) => self.parse_type_intrinsic(&name, tok.span),
            TokenKind::Ident(mut name) => {
                // Support qualified `std.<Type>` and `std.<ns>.<Type>` paths in strict LL(1) `TypeQualTail`!
                while self.lexer.peek()?.kind == TokenKind::Dot {
                    self.lexer.next_token()?;
                    let step = self.lexer.next_token()?;
                    if let TokenKind::Ident(seg) = step.kind {
                        name = seg;
                    } else {
                        return Err(Diagnostic::error(
                            "E0001",
                            "expected type identifier after `.`",
                            step.span,
                            "expected type identifier",
                        ));
                    }
                }
                if let Some(bound_ty) = self.type_param_env.get(&name).cloned() {
                    return Ok(bound_ty);
                }
                if self.lexer.peek()?.kind == TokenKind::LBracket {
                    let gparams_opt = self
                        .generic_structs
                        .get(&name)
                        .map(|g| g.params.clone())
                        .or_else(|| self.generic_enums.get(&name).map(|g| g.params.clone()));
                    if let Some(gparams) = gparams_opt {
                        let gargs = self.parse_generic_args_for_params(&gparams, &name, tok.span)?;
                        return self.instantiate_generic_type(&name, gargs, tok.span);
                    }
                }
                self.ensure_std_type_loaded(&name)?;
                if self.structs.iter().any(|s| s.name == name) {
                    Ok(Type::Struct(name))
                } else if self.enums.iter().any(|e| e.name == name) {
                    Ok(Type::Enum(name))
                } else if self.devices.iter().any(|d| d.name == name) {
                    Ok(Type::DeviceCap(name))
                } else {
                    match Type::parse_zig_width_type(&name) {
                        Ok(Some(zig_ty)) => return Ok(zig_ty),
                        Err(bad_w) => {
                            return Err(Diagnostic::error(
                                "E0012",
                                format!(
                                    "unsupported bit-width `{bad_w}` in `{name}` (supported Zig arbitrary widths: `i1..i64` and `u1..u64`)"
                                ),
                                tok.span,
                                "bit-width must be in 1..=64",
                            )
                            .with_fix("use any bit-width from 1 to 64, e.g. `i1`, `u8`, `u23`, `i32`, `u64`"));
                        }
                        Ok(None) => {}
                    }
                    let mut cands: Vec<&str> =
                        vec!["int", "float", "f32", "f64", "u8", "u16", "u32", "i32", "u64", "bool", "str", "void", "OwnedBuf"];
                    for s in &self.structs {
                        cands.push(&s.name);
                    }
                    for e in &self.enums {
                        cands.push(&e.name);
                    }
                    let mut diag = Diagnostic::error(
                        "E0012",
                        format!("unknown type `{name}`"),
                        tok.span,
                        "type not found",
                    );
                    if let Some(sug) = suggest_closest(&name, cands) {
                        diag = diag.with_fix(format!("did you mean `{sug}`?"));
                    } else {
                        diag = diag.with_fix(
                            "use a built-in/Zig-width type (`int`, `i1..i64`, `u1..u64`, `f32`, `f64`, `bool`, `str`, `[T; N]`, `&[T]`, `OwnedBuf`) or declare `struct` first",
                        );
                    }
                    Err(diag)
                }
            }
            TokenKind::Unsafe => Err(Self::unsafe_forbidden_diag(tok.span)),
            other => Err(Diagnostic::error(
                "E0009",
                format!("expected type, found `{}`", Self::token_desc(&other)),
                tok.span,
                "expected type annotation",
            )),
        }
    }

    fn alloc_local(&mut self, name: String, ty: Type) -> usize {
        let qwords = match &ty {
            Type::Void => 1,
            Type::Str | Type::Ref(_) | Type::Slice { .. } => 2,
            Type::I64x4 | Type::F64x4 => 4,
            Type::Array(elem, len) => {
                let total_bytes = elem.byte_size(&self.structs) * len;
                ((total_bytes + 7) / 8).max(1)
            }
            Type::Struct(sname) => self
                .structs
                .iter()
                .find(|s| s.name == *sname)
                .map(|s| s.fields.len().max(1))
                .unwrap_or(1),
            _ => 1,
        };
        let idx = self.locals.len();
        self.locals.push(LocalSlot {
            name,
            ty,
            qword_count: qwords,
        });
        idx
    }

    fn parse_device_def(&mut self) -> Result<(), Diagnostic> {
        let dev_tok = self.expect(&TokenKind::Device, "`device`")?;
        let (dev_name, name_span) = self.expect_ident("device")?;
        self.expect(&TokenKind::At, "`@` before physical MMIO address range")?;
        let base_tok = self.lexer.next_token()?;
        let base_addr = match base_tok.kind {
            TokenKind::Int(v) if v >= 0 => v as u64,
            _ => {
                return Err(Diagnostic::error(
                    "E0501",
                    format!("expected non-negative physical MMIO base address on device `{dev_name}`"),
                    base_tok.span,
                    "expected physical base address literal (e.g. `0x4000_0000`)",
                ));
            }
        };
        self.expect(&TokenKind::DotDot, "`..` in physical MMIO range `BASE..END`")?;
        let end_tok = self.lexer.next_token()?;
        let end_addr = match end_tok.kind {
            TokenKind::Int(v) if v >= 0 => v as u64,
            _ => {
                return Err(Diagnostic::error(
                    "E0501",
                    format!("expected non-negative physical MMIO end address on device `{dev_name}`"),
                    end_tok.span,
                    "expected physical end address literal (e.g. `0x4000_0100`)",
                ));
            }
        };
        self.expect(&TokenKind::LBrace, "`{`")?;

        let mut regs = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let (kw, kw_span) = self.expect_ident("`reg`")?;
            if kw != "reg" {
                return Err(Diagnostic::error(
                    "E0502",
                    format!("expected `reg` declaration inside `device {dev_name}`, found `{kw}`"),
                    kw_span,
                    "expected `reg <NAME> @ <OFFSET>: rw|ro|wo <TYPE>`",
                ));
            }
            let (rname, rspan) = self.expect_ident("register")?;
            self.expect(&TokenKind::At, "`@` before register byte offset")?;
            let off_tok = self.lexer.next_token()?;
            let offset = match off_tok.kind {
                TokenKind::Int(v) if v >= 0 => v as u64,
                _ => {
                    return Err(Diagnostic::error(
                        "E0502",
                        format!("register `{dev_name}.{rname}` offset must be a non-negative integer"),
                        off_tok.span,
                        "invalid register offset",
                    ));
                }
            };
            self.expect(&TokenKind::Colon, "`:`")?;
            let (mode_str, mode_span) = self.expect_ident("register access mode (`rw`, `ro`, or `wo`)")?;
            let mode = match mode_str.as_str() {
                "rw" => RegMode::ReadWrite,
                "ro" => RegMode::ReadOnly,
                "wo" => RegMode::WriteOnly,
                _ => {
                    return Err(Diagnostic::error(
                        "E0504",
                        format!(
                            "invalid register access mode `{mode_str}` on `{dev_name}.{rname}` (expected `rw`, `ro`, or `wo`)"
                        ),
                        mode_span,
                        "expected `rw`, `ro`, or `wo`",
                    ));
                }
            };
            let rty = self.parse_type()?;
            let Some((byte_width, is_signed)) = hw_safety::hw_reg_scalar_layout(&rty) else {
                return Err(Diagnostic::error(
                    "E0502",
                    format!(
                        "unsupported hardware register type `{}` on `{dev_name}.{rname}` (must be `u8`, `u16`, `u32`, `u64`, `i8`, `i16`, `i32`, `i64`, or `int`)",
                        rty.display()
                    ),
                    rspan,
                    "expected 8/16/32/64-bit hardware scalar register type",
                ));
            };

            let write_mask = if self.lexer.peek()?.kind == TokenKind::Amp {
                self.lexer.next_token()?;
                let m_tok = self.lexer.next_token()?;
                match m_tok.kind {
                    TokenKind::Int(mv) => Some(mv as u64),
                    _ => {
                        return Err(Diagnostic::error(
                            "E0505",
                            format!("expected integer bitmask literal after `&` on `{dev_name}.{rname}`"),
                            m_tok.span,
                            "expected bitmask literal (e.g. `& 0x0000_FFFF`)",
                        ));
                    }
                }
            } else {
                None
            };

            regs.push(RegDef {
                name: rname,
                offset,
                mode,
                ty: rty,
                byte_width,
                is_signed,
                write_mask,
                span: kw_span.merge(rspan),
            });

            if matches!(self.lexer.peek()?.kind, TokenKind::Comma | TokenKind::Semi) {
                self.lexer.next_token()?;
            }
        }
        let close_tok = self.expect(&TokenKind::RBrace, "`}`")?;

        let dev = DeviceDef {
            name: dev_name,
            base_addr,
            end_addr,
            regs,
            span: dev_tok.span.merge(name_span).merge(close_tok.span),
        };
        hw_safety::validate_device_decl(&self.devices, &dev)?;
        self.devices.push(dev);
        Ok(())
    }

    fn parse_irq_controller_def(&mut self) -> Result<(), Diagnostic> {
        let ctrl_tok = self.expect(&TokenKind::IrqController, "`irq_controller`")?;
        let (ctrl_name, name_span) = self.expect_ident("irq_controller")?;
        self.expect(&TokenKind::At, "`@` before physical IRQ controller address range")?;
        let base_tok = self.lexer.next_token()?;
        let base_addr = match base_tok.kind {
            TokenKind::Int(v) if v >= 0 => v as u64,
            _ => {
                return Err(Diagnostic::error(
                    "E0511",
                    format!("expected non-negative physical base address on irq_controller `{ctrl_name}`"),
                    base_tok.span,
                    "expected physical base address literal (e.g. `0x4000_2000`)",
                ));
            }
        };
        self.expect(&TokenKind::DotDot, "`..` in physical IRQ controller range `BASE..END`")?;
        let end_tok = self.lexer.next_token()?;
        let end_addr = match end_tok.kind {
            TokenKind::Int(v) if v >= 0 => v as u64,
            _ => {
                return Err(Diagnostic::error(
                    "E0511",
                    format!("expected non-negative physical end address on irq_controller `{ctrl_name}`"),
                    end_tok.span,
                    "expected physical end address literal (e.g. `0x4000_2100`)",
                ));
            }
        };
        self.expect(&TokenKind::LBrace, "`{`")?;

        // Expect a single `vectors N` field.
        let (kw, kw_span) = self.expect_ident("`vectors`")?;
        if kw != "vectors" {
            return Err(Diagnostic::error(
                "E0511",
                format!("expected `vectors N` inside `irq_controller {ctrl_name}`, found `{kw}`"),
                kw_span,
                "expected `vectors <N>`",
            ));
        }
        let vtok = self.lexer.next_token()?;
        let num_vectors = match vtok.kind {
            TokenKind::Int(v) if v >= 1 => v as u64,
            TokenKind::Int(0) => {
                return Err(Diagnostic::error(
                    "E0511",
                    format!("interrupt controller `{ctrl_name}` declares zero vectors"),
                    vtok.span,
                    "expected `vectors N` with `N >= 1`",
                )
                .with_fix(format!(
                    "declare at least one vector, e.g. `vectors 16` on `irq_controller {ctrl_name}`"
                )));
            }
            _ => {
                return Err(Diagnostic::error(
                    "E0511",
                    format!("expected a positive integer vector count on `irq_controller {ctrl_name}`"),
                    vtok.span,
                    "expected `vectors <N>`",
                ));
            }
        };
        let close_tok = self.expect(&TokenKind::RBrace, "`}`")?;

        let ctrl = IrqControllerDef {
            name: ctrl_name,
            base_addr,
            end_addr,
            num_vectors,
            span: ctrl_tok.span.merge(name_span).merge(close_tok.span),
        };
        hw_safety::validate_irq_controller_decl(&self.irq_controllers, &ctrl)?;
        self.irq_controllers.push(ctrl);
        Ok(())
    }

    fn parse_type_pat(
        &mut self,
        gparams: &[crate::adt_generics::GenericParam],
    ) -> Result<crate::adt_generics::TypePat, Diagnostic> {
        let tok = self.lexer.next_token()?;
        match tok.kind {
            TokenKind::TyInt => {
                if self.lexer.peek()?.kind == TokenKind::LBracket {
                    self.lexer.next_token()?;
                    while self.lexer.peek()?.kind != TokenKind::RBracket
                        && self.lexer.peek()?.kind != TokenKind::Eof
                    {
                        self.lexer.next_token()?;
                    }
                    self.expect(&TokenKind::RBracket, "`]`")?;
                }
                Ok(crate::adt_generics::TypePat::Concrete(Type::int()))
            }
            TokenKind::TyFloat => Ok(crate::adt_generics::TypePat::Concrete(Type::float())),
            TokenKind::TyBool => Ok(crate::adt_generics::TypePat::Concrete(Type::Bool)),
            TokenKind::TyStr => Ok(crate::adt_generics::TypePat::Concrete(Type::Str)),
            TokenKind::TyVoid => Ok(crate::adt_generics::TypePat::Concrete(Type::Void)),
            TokenKind::TyOwnedBuf => Ok(crate::adt_generics::TypePat::Concrete(Type::OwnedBuf)),
            TokenKind::TyDmaBuf => Ok(crate::adt_generics::TypePat::Concrete(Type::DmaBuf)),
            TokenKind::TyDmaInFlight => {
                Ok(crate::adt_generics::TypePat::Concrete(Type::DmaInFlight))
            }
            TokenKind::TyI64x4 => Ok(crate::adt_generics::TypePat::Concrete(Type::I64x4)),
            TokenKind::TyF64x4 => Ok(crate::adt_generics::TypePat::Concrete(Type::F64x4)),
            TokenKind::Amp => {
                let mutable = if self.lexer.peek()?.kind == TokenKind::Mut {
                    self.lexer.next_token()?;
                    true
                } else {
                    false
                };
                if self.lexer.peek()?.kind!=TokenKind::LBracket {
                    if mutable{return Err(Diagnostic::error("E0114","mutable scalar references are not supported",tok.span,"use `&T`"));}
                    return Ok(crate::adt_generics::TypePat::Ref(Box::new(self.parse_type_pat(gparams)?)));
                }
                self.expect(&TokenKind::LBracket, "`[`")?;
                let elem = self.parse_type_pat(gparams)?;
                self.expect(&TokenKind::RBracket, "`]`")?;
                Ok(crate::adt_generics::TypePat::Slice {
                    elem: Box::new(elem),
                    mutable,
                })
            }
            TokenKind::LBracket => {
                let elem = self.parse_type_pat(gparams)?;
                self.expect(&TokenKind::Semi, "`;`")?;
                let len_tok = self.lexer.next_token()?;
                let len_pat = match len_tok.kind {
                    TokenKind::Ident(ref s)
                        if gparams.iter().any(|p| p.name() == s.as_str()) =>
                    {
                        crate::adt_generics::ArrayLenPat::ConstParam(s.clone())
                    }
                    TokenKind::Int(n) if n > 0 => {
                        crate::adt_generics::ArrayLenPat::ConstVal(n as usize)
                    }
                    _ => crate::adt_generics::ArrayLenPat::ConstVal(1),
                };
                while self.lexer.peek()?.kind != TokenKind::RBracket
                    && self.lexer.peek()?.kind != TokenKind::Eof
                {
                    self.lexer.next_token()?;
                }
                self.expect(&TokenKind::RBracket, "`]`")?;
                Ok(crate::adt_generics::TypePat::Array(Box::new(elem), len_pat))
            }
            TokenKind::Intrinsic(name) => {
                if gparams.is_empty() {
                    Ok(crate::adt_generics::TypePat::Concrete(self.parse_type_intrinsic(&name, tok.span)?))
                } else {
                    self.expect(&TokenKind::LParen, "`(`")?;
                    let mut depth = 1usize;
                    let mut end = tok.span.end;
                    while depth > 0 {
                        let t = self.lexer.next_token()?;
                        match t.kind {
                            TokenKind::LParen => depth += 1,
                            TokenKind::RParen => depth -= 1,
                            TokenKind::Eof => return Err(Self::mega_error("E0805", "unterminated computed type", tok.span)),
                            _ => {}
                        }
                        end = t.span.end;
                    }
                    Ok(crate::adt_generics::TypePat::Computed(self.lexer.source_slice(tok.span.start, end).to_string()))
                }
            }
            TokenKind::Ident(mut id) => {
                while self.lexer.peek()?.kind == TokenKind::Dot {
                    self.lexer.next_token()?;
                    if let TokenKind::Ident(seg) = self.lexer.next_token()?.kind {
                        id = seg;
                    }
                }
                if gparams.iter().any(|p| p.name() == id.as_str()) {
                    return Ok(crate::adt_generics::TypePat::Param(id));
                }
                if self.lexer.peek()?.kind == TokenKind::LBracket {
                    self.lexer.next_token()?;
                    let mut args = Vec::new();
                    while self.lexer.peek()?.kind != TokenKind::RBracket {
                        args.push(self.parse_type_pat(gparams)?);
                        if self.lexer.peek()?.kind == TokenKind::Comma {
                            self.lexer.next_token()?;
                        } else {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RBracket, "`]`")?;
                    return Ok(crate::adt_generics::TypePat::App { base: id, args });
                }
                if let Ok(Some(zt)) = Type::parse_zig_width_type(&id) {
                    return Ok(crate::adt_generics::TypePat::Concrete(zt));
                }
                if self.structs.iter().any(|s| s.name == id) {
                    return Ok(crate::adt_generics::TypePat::Concrete(Type::Struct(id)));
                }
                if self.enums.iter().any(|e| e.name == id) {
                    return Ok(crate::adt_generics::TypePat::Concrete(Type::Enum(id)));
                }
                Ok(crate::adt_generics::TypePat::Param(id))
            }
            TokenKind::Int(_) => Ok(crate::adt_generics::TypePat::Concrete(Type::int())),
            other => Err(Diagnostic::error(
                "E0009",
                format!(
                    "expected type in generic signature, found `{}`",
                    Self::token_desc(&other)
                ),
                tok.span,
                "invalid generic parameter type",
            )),
        }
    }

    fn verify_generic_param_bounds(
        &mut self,
        gparams: &[crate::adt_generics::GenericParam],
        gargs: &[crate::adt_generics::GenericArg],
        item_name: &str,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let mut bound_type_env = self.type_param_env.clone();
        for (gp, ga) in gparams.iter().zip(gargs.iter()) {
            if let (
                crate::adt_generics::GenericParam::TypeParam { name, .. },
                crate::adt_generics::GenericArg::TypeArg(t),
            ) = (gp, ga)
            {
                bound_type_env.insert(name.clone(), t.clone());
            }
        }
        for (gp, ga) in gparams.iter().zip(gargs.iter()) {
            if let (
                crate::adt_generics::GenericParam::TypeParam { name, bounds },
                crate::adt_generics::GenericArg::TypeArg(concrete_ty),
            ) = (gp, ga)
            {
                for bound in bounds {
                    let resolved_args: Vec<Type> = bound
                        .args
                        .iter()
                        .filter_map(|ap| self.resolve_type_pat_for_impl(ap, &bound_type_env, span).ok())
                        .collect();
                    if resolved_args.len() != bound.args.len()
                        || !self.type_satisfies_trait_with_args(
                            concrete_ty,
                            &bound.trait_name,
                            &resolved_args,
                            span,
                        )
                    {
                        let disp_ty = self.pretty_type_display(concrete_ty);
                        let bound_disp = if resolved_args.is_empty() {
                            bound.trait_name.clone()
                        } else {
                            let ps: Vec<String> =
                                resolved_args.iter().map(|t| self.pretty_type_display(t)).collect();
                            format!("{}[{}]", bound.trait_name, ps.join(", "))
                        };
                        return Err(Diagnostic::error(
                            "E0703",
                            format!(
                                "type `{disp_ty}` does not satisfy trait bound `{name}: {bound_disp}` required by `{item_name}`"
                            ),
                            span,
                            format!("`{disp_ty}` does not implement `{bound_disp}`"),
                        )
                        .with_fix(format!(
                            "add `impl {bound_disp} for {disp_ty} {{ ... }}` before calling `{item_name}`"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn pretty_type_display(&self, ty: &Type) -> String {
        match ty {
            Type::Struct(sn) | Type::Enum(sn) => {
                if let Some((base, gargs)) = self.generic_inst_origins.get(sn) {
                    crate::adt_generics::display_generic_name(base, gargs)
                } else {
                    sn.clone()
                }
            }
            other => crate::traits::canonicalize_receiver_type(other).display(),
        }
    }

    fn resolve_type_pat_for_impl(
        &mut self,
        pat: &crate::adt_generics::TypePat,
        type_env: &HashMap<String, Type>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        match pat {
            crate::adt_generics::TypePat::Concrete(t) => Ok(t.clone()),
            crate::adt_generics::TypePat::Computed(src) => {
                let saved = self.type_param_env.clone();
                self.type_param_env.extend(type_env.clone());
                let r = self.with_saved_fn_state(src, |this| this.parse_type());
                self.type_param_env = saved;
                r
            }
            crate::adt_generics::TypePat::Param(n) => {
                if let Some(t) = type_env.get(n) {
                    return Ok(t.clone());
                }
                if let Ok(Some(zt)) = Type::parse_zig_width_type(n) {
                    return Ok(zt);
                }
                if n == "f32" {
                    return Ok(Type::F32);
                }
                if n == "f64" {
                    return Ok(Type::float());
                }
                if self.structs.iter().any(|s| s.name == *n) {
                    return Ok(Type::Struct(n.clone()));
                }
                if self.enums.iter().any(|e| e.name == *n) {
                    return Ok(Type::Enum(n.clone()));
                }
                Err(Diagnostic::error(
                    "E0012",
                    format!("unknown type `{n}` in `impl` header"),
                    span,
                    "type not found",
                )
                .with_fix(format!("declare `struct {n}` or `enum {n}` before `impl`")))
            }
            crate::adt_generics::TypePat::Ref(elem)=>Ok(Type::Ref(Box::new(self.resolve_type_pat_for_impl(elem,type_env,span)?))),
            crate::adt_generics::TypePat::Slice { elem, mutable } => Ok(Type::Slice {
                elem: Box::new(self.resolve_type_pat_for_impl(elem, type_env, span)?),
                mutable: *mutable,
            }),
            crate::adt_generics::TypePat::Array(elem, crate::adt_generics::ArrayLenPat::ConstVal(n)) => {
                Ok(Type::Array(
                    Box::new(self.resolve_type_pat_for_impl(elem, type_env, span)?),
                    *n,
                ))
            }
            crate::adt_generics::TypePat::App { base, args } => {
                let mut gargs = Vec::with_capacity(args.len());
                for a in args {
                    gargs.push(crate::adt_generics::GenericArg::TypeArg(
                        self.resolve_type_pat_for_impl(a, type_env, span)?,
                    ));
                }
                self.instantiate_generic_type(base, gargs, span)
            }
            _ => Err(Diagnostic::error(
                "E0012",
                "unsupported type pattern in concrete context",
                span,
                "cannot resolve concrete type",
            )
            .with_fix("use a concrete type or declare generic parameters on `impl[...]`")),
        }
    }

    fn type_satisfies_trait_with_args(
        &mut self,
        concrete_ty: &Type,
        trait_name: &str,
        trait_args: &[Type],
        span: Span,
    ) -> bool {
        let canon_ty = crate::traits::canonicalize_receiver_type(concrete_ty);
        let blocks = self.impl_blocks.clone();
        for ib in &blocks {
            let Some((ref tr_name, ref tr_arg_pats)) = ib.trait_ref else {
                continue;
            };
            if tr_name != trait_name || tr_arg_pats.len() != trait_args.len() {
                continue;
            }
            let mut bindings = HashMap::new();
            if !crate::traits::try_match_type_pat_strict(
                &ib.target_pat,
                &canon_ty,
                &ib.impl_params,
                &self.generic_inst_origins,
                &mut bindings,
            ) {
                continue;
            }
            let mut args_match = true;
            for (tpat, tact) in tr_arg_pats.iter().zip(trait_args.iter()) {
                if !crate::traits::try_match_type_pat_strict(
                    tpat,
                    tact,
                    &ib.impl_params,
                    &self.generic_inst_origins,
                    &mut bindings,
                ) {
                    args_match = false;
                    break;
                }
            }
            if !args_match {
                continue;
            }
            // Verify conditional bounds on `impl[T: Bound]`!
            let mut sub_type_env = HashMap::new();
            sub_type_env.insert("Self".to_string(), canon_ty.clone());
            let mut all_bound = true;
            for gp in &ib.impl_params {
                if let Some(crate::adt_generics::GenericArg::TypeArg(t)) = bindings.get(gp.name()) {
                    sub_type_env.insert(gp.name().to_string(), t.clone());
                } else if bindings.get(gp.name()).is_none() {
                    all_bound = false;
                    break;
                }
            }
            if !all_bound {
                continue;
            }
            let mut bounds_ok = true;
            for gp in &ib.impl_params {
                if let crate::adt_generics::GenericParam::TypeParam { name, bounds } = gp {
                    let Some(crate::adt_generics::GenericArg::TypeArg(sub_ty)) =
                        bindings.get(name).cloned()
                    else {
                        bounds_ok = false;
                        break;
                    };
                    for b in bounds {
                        let sub_args: Vec<Type> = b
                            .args
                            .iter()
                            .filter_map(|ap| {
                                self.resolve_type_pat_for_impl(ap, &sub_type_env, span).ok()
                            })
                            .collect();
                        if sub_args.len() != b.args.len()
                            || !self.type_satisfies_trait_with_args(
                                &sub_ty,
                                &b.trait_name,
                                &sub_args,
                                span,
                            )
                        {
                            bounds_ok = false;
                            break;
                        }
                    }
                    if !bounds_ok {
                        break;
                    }
                }
            }
            if bounds_ok {
                return true;
            }
        }
        trait_args.is_empty()
            && crate::traits::builtin_type_satisfies_prelude_trait(&canon_ty, trait_name)
    }

    fn parse_method_param_pats(
        &mut self,
        scope_gparams: &[crate::adt_generics::GenericParam],
        allow_bare_self: bool,
    ) -> Result<(bool, Vec<(String, crate::adt_generics::TypePat, bool)>), Diagnostic> {
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut param_pats = Vec::new();
        let mut idx = 0usize;
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let is_ct = if self.lexer.peek()?.kind == TokenKind::Comptime {
                self.lexer.next_token()?;
                true
            } else {
                false
            };
            let (pname, pspan) = self.expect_ident("parameter")?;
            let pat = if self.lexer.peek()?.kind == TokenKind::Colon {
                self.lexer.next_token()?;
                self.parse_type_pat(scope_gparams)?
            } else if allow_bare_self && idx == 0 && pname == "self" {
                crate::adt_generics::TypePat::Param("Self".to_string())
            } else {
                return Err(Diagnostic::error(
                    "E0009",
                    format!("parameter `{pname}` requires a `: <type>` annotation"),
                    pspan,
                    "missing parameter type",
                )
                .with_fix(format!("annotate the parameter as `{pname}: int` (only receiver `self` inside `trait`/`impl` may omit `: Self`)")));
            };
            param_pats.push((pname, pat, is_ct));
            idx += 1;
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        self.expect(&TokenKind::RParen, "`)`")?;
        let has_self = param_pats.first().is_some_and(|(n, _, _)| n == "self");
        Ok((has_self, param_pats))
    }

    fn parse_trait_def(&mut self) -> Result<(), Diagnostic> {
        let kw = self.expect(&TokenKind::Trait, "`trait`")?;
        let (tname, name_span) = self.expect_ident("trait")?;
        let tparams = self.parse_opt_generic_params()?;
        self.expect(&TokenKind::LBrace, "`{` opening trait body")?;
        let mut methods = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let is_pure_kw = if self.lexer.peek()?.kind == TokenKind::Pure {
                self.lexer.next_token()?;
                true
            } else {
                false
            };
            let fn_tok = self.expect(&TokenKind::Fn, "`fn` in trait declaration")?;
            let (mname, mspan) = self.expect_ident("trait method")?;
            let fn_params = self.parse_opt_generic_params()?;
            let mut scope_gp = vec![crate::adt_generics::GenericParam::unbounded("Self")];
            scope_gp.extend(tparams.iter().cloned());
            scope_gp.extend(fn_params.iter().cloned());

            let tail_start = self.lexer.peek()?.span.start;
            let (has_self, param_pats) = self.parse_method_param_pats(&scope_gp, true)?;
            let ret_pat = if self.lexer.peek()?.kind == TokenKind::Arrow {
                self.lexer.next_token()?;
                Some(self.parse_type_pat(&scope_gp)?)
            } else {
                None
            };
            while matches!(
                self.lexer.peek()?.kind,
                TokenKind::Requires | TokenKind::Ensures
            ) {
                self.lexer.next_token()?;
                let _ = self.parse_expr()?;
            }
            let default_fn_tail_src = if self.lexer.peek()?.kind == TokenKind::LBrace {
                let (_, bspan) = self.capture_braced_source_slice()?;
                Some(
                    self.lexer
                        .source_slice(tail_start, bspan.end)
                        .to_string(),
                )
            } else {
                if self.lexer.peek()?.kind == TokenKind::Semi {
                    self.lexer.next_token()?;
                }
                None
            };
            methods.push(crate::traits::TraitMethodSpec {
                name: mname,
                has_self,
                fn_params,
                param_pats,
                ret_pat,
                default_fn_tail_src,
                is_pure_kw,
                span: fn_tok.span.merge(mspan),
            });
        }
        let close = self.expect(&TokenKind::RBrace, "`}` closing trait body")?;
        self.traits.insert(
            tname.clone(),
            crate::traits::TraitDef {
                name: tname,
                params: tparams,
                methods,
                span: kw.span.merge(name_span).merge(close.span),
            },
        );
        Ok(())
    }

    fn parse_impl_head_pat(
        &mut self,
        impl_params: &[crate::adt_generics::GenericParam],
    ) -> Result<(crate::adt_generics::TypePat, Span), Diagnostic> {
        let start = self.lexer.peek()?.span;
        if self.lexer.peek()?.kind == TokenKind::LBracket {
            return Err(Diagnostic::error(
                "E0009",
                "fixed-size array `[T; N]` after `impl` is ambiguous with `impl[T]` in strict LL(1); implement on `&[T]` or a wrapper `struct`",
                start,
                "disallowed `[` after `impl`",
            )
            .with_fix("write `impl[T] &[T] { ... }` or wrap `[T; N]` in a nominal `struct`"));
        }
        let pat = self.parse_type_pat(impl_params)?;
        let end_pos = self.lexer.peek()?.span.start.max(start.end);
        Ok((pat, Span::new(start.start, end_pos)))
    }

    fn parse_impl_def(&mut self) -> Result<(), Diagnostic> {
        let kw = self.expect(&TokenKind::Impl, "`impl`")?;
        let impl_params = self.parse_opt_generic_params()?;
        let (head_pat, head_span) = self.parse_impl_head_pat(&impl_params)?;

        let (trait_ref, target_pat, target_span) = if self.lexer.peek()?.kind == TokenKind::For {
            self.lexer.next_token()?;
            let (tr_name, tr_args) = match head_pat {
                crate::adt_generics::TypePat::Param(tn) => (tn, Vec::new()),
                crate::adt_generics::TypePat::Concrete(Type::Struct(tn) | Type::Enum(tn)) => {
                    (tn, Vec::new())
                }
                crate::adt_generics::TypePat::App { base, args } => (base, args),
                _ => {
                    return Err(Diagnostic::error(
                        "E0701",
                        "expected trait name before `for` in `impl Trait for Type`",
                        head_span,
                        "not a trait name",
                    )
                    .with_fix("write `impl TraitName for TargetType { ... }`"));
                }
            };
            let Some(tdef_arity) = self.traits.get(&tr_name).map(|td| td.params.len()) else {
                return Err(Diagnostic::error(
                    "E0701",
                    format!("unknown trait `{tr_name}` in `impl {tr_name} for ...`"),
                    head_span,
                    "trait not found",
                )
                .with_fix(format!("declare `trait {tr_name} {{ ... }}` before implementing it")));
            };
            if tr_args.len() != tdef_arity {
                return Err(Diagnostic::error(
                    "E0604",
                    format!(
                        "trait `{tr_name}` expects {tdef_arity} generic argument(s), found {}",
                        tr_args.len()
                    ),
                    head_span,
                    "trait generic arity mismatch",
                )
                .with_fix(format!("pass {tdef_arity} generic argument(s) to `{tr_name}`")));
            }
            let tstart = self.lexer.peek()?.span;
            let tpat = self.parse_type_pat(&impl_params)?;
            let tend = self.lexer.peek()?.span.start.max(tstart.end);
            (
                Some((tr_name, tr_args)),
                tpat,
                Span::new(tstart.start, tend),
            )
        } else {
            (None, head_pat, head_span)
        };

        // If `impl` has no generic parameters, eagerly instantiate any concrete generic target
        // (e.g. `impl Pair[int, str]`) so `generic_inst_origins` knows about it immediately!
        let concrete_self_ty_opt = if impl_params.is_empty() {
            Some(self.resolve_type_pat_for_impl(&target_pat, &HashMap::new(), target_span)?)
        } else {
            None
        };

        self.expect(&TokenKind::LBrace, "`{` opening `impl` body")?;
        let mut methods = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let mut is_comptime_kw = false;
            let mut is_irq_safe_kw = false;
            let mut is_pure_kw = false;
            let mut is_async_kw = false;
            if self.lexer.peek()?.kind == TokenKind::Comptime {
                self.lexer.next_token()?;
                is_comptime_kw = true;
                is_pure_kw = true;
            } else if self.lexer.peek()?.kind == TokenKind::IrqSafe {
                self.lexer.next_token()?;
                is_irq_safe_kw = true;
                if self.lexer.peek()?.kind == TokenKind::Pure {
                    self.lexer.next_token()?;
                    is_pure_kw = true;
                }
            } else if self.lexer.peek()?.kind == TokenKind::Pure {
                self.lexer.next_token()?;
                is_pure_kw = true;
            } else if self.lexer.peek()?.kind == TokenKind::Async {
                self.lexer.next_token()?;
                is_async_kw = true;
            }
            let fn_tok = self.expect(&TokenKind::Fn, "`fn` inside `impl` block")?;
            let (mname, mspan) = self.expect_ident("method")?;
            let fn_params = self.parse_opt_generic_params()?;

            let mut scope_gp = vec![crate::adt_generics::GenericParam::unbounded("Self")];
            scope_gp.extend(impl_params.iter().cloned());
            scope_gp.extend(fn_params.iter().cloned());

            let tail_start = self.lexer.peek()?.span.start;
            let (has_self, param_pats) = self.parse_method_param_pats(&scope_gp, true)?;
            let ret_pat = if self.lexer.peek()?.kind == TokenKind::Arrow {
                self.lexer.next_token()?;
                Some(self.parse_type_pat(&scope_gp)?)
            } else {
                None
            };
            while self.lexer.peek()?.kind != TokenKind::LBrace
                && self.lexer.peek()?.kind != TokenKind::Eof
            {
                self.lexer.next_token()?;
            }
            let (_, body_span) = self.capture_braced_source_slice()?;
            let fn_tail_src = self
                .lexer
                .source_slice(tail_start, body_span.end)
                .to_string();
            methods.push(crate::traits::ImplMethodTemplate {
                name: mname,
                has_self,
                fn_params,
                param_pats,
                ret_pat,
                fn_tail_src,
                is_pure_kw,
                is_irq_safe_kw,
                is_comptime_kw,
                is_async_kw,
                span: fn_tok.span.merge(mspan),
            });
        }
        let close = self.expect(&TokenKind::RBrace, "`}` closing `impl` body")?;
        let full_span = kw.span.merge(close.span);

        // Validate `impl Trait for Type` completeness, method signatures & inherit default trait methods!
        if let Some((ref tr_name, ref tr_args)) = trait_ref {
            let tdef = self.traits[tr_name].clone();
            let mut tr_subst: HashMap<String, crate::adt_generics::TypePat> = HashMap::new();
            for (gp, arg_pat) in tdef.params.iter().zip(tr_args.iter()) {
                tr_subst.insert(gp.name().to_string(), arg_pat.clone());
            }
            for im in &methods {
                let Some(tm) = tdef.methods.iter().find(|tm| tm.name == im.name) else {
                    let cands: Vec<&str> = tdef.methods.iter().map(|m| m.name.as_str()).collect();
                    let fix_msg = if let Some(sug) = suggest_closest(&im.name, cands) {
                        format!("rename to `{sug}` or move `{}` into an inherent `impl` block", im.name)
                    } else {
                        format!("move `{}` into an inherent `impl` block or add it to `trait {tr_name}`", im.name)
                    };
                    return Err(Diagnostic::error(
                        "E0702",
                        format!("method `{}` is not declared in trait `{tr_name}`", im.name),
                        im.span,
                        "method not part of trait",
                    )
                    .with_fix(fix_msg));
                };
                if tm.has_self != im.has_self
                    || tm.param_pats.len() != im.param_pats.len()
                    || tm.fn_params.len() != im.fn_params.len()
                {
                    return Err(Diagnostic::error(
                        "E0702",
                        format!(
                            "method `{}` in `impl {tr_name}` expects {} parameter(s) (has_self={}), found {} (has_self={})",
                            im.name,
                            tm.param_pats.len(),
                            tm.has_self,
                            im.param_pats.len(),
                            im.has_self
                        ),
                        im.span,
                        "incompatible trait method signature",
                    )
                    .with_fix(format!(
                        "match the parameter list declared on `fn {}` in `trait {tr_name}`",
                        im.name
                    )));
                }
                let mut fn_param_subst = tr_subst.clone();
                for (t_fp, i_fp) in tm.fn_params.iter().zip(im.fn_params.iter()) {
                    fn_param_subst.insert(
                        t_fp.name().to_string(),
                        crate::adt_generics::TypePat::Param(i_fp.name().to_string()),
                    );
                }
                for ((_, tp_pat, _), (_, ip_pat, _)) in
                    tm.param_pats.iter().zip(im.param_pats.iter())
                {
                    let exp_pat = Self::subst_and_canon_trait_pat(tp_pat, &target_pat, &fn_param_subst);
                    let got_pat = Self::subst_and_canon_trait_pat(ip_pat, &target_pat, &HashMap::new());
                    if exp_pat != got_pat {
                        return Err(Diagnostic::error(
                            "E0702",
                            format!(
                                "parameter type mismatch in `fn {}` of `impl {tr_name}`",
                                im.name
                            ),
                            im.span,
                            "parameter type does not match trait declaration",
                        )
                        .with_fix(format!(
                            "update parameter types of `fn {}` to match `trait {tr_name}`",
                            im.name
                        )));
                    }
                }
                let exp_ret = tm
                    .ret_pat
                    .as_ref()
                    .map(|p| Self::subst_and_canon_trait_pat(p, &target_pat, &fn_param_subst))
                    .unwrap_or(crate::adt_generics::TypePat::Concrete(Type::Void));
                let got_ret = im
                    .ret_pat
                    .as_ref()
                    .map(|p| Self::subst_and_canon_trait_pat(p, &target_pat, &HashMap::new()))
                    .unwrap_or(crate::adt_generics::TypePat::Concrete(Type::Void));
                if exp_ret != got_ret {
                    return Err(Diagnostic::error(
                        "E0702",
                        format!(
                            "return type mismatch in `fn {}` of `impl {tr_name}`",
                            im.name
                        ),
                        im.span,
                        "return type does not match trait declaration",
                    )
                    .with_fix(format!(
                        "change the return type of `fn {}` to match `trait {tr_name}`",
                        im.name
                    )));
                }
            }
            for tm in &tdef.methods {
                if methods.iter().all(|im| im.name != tm.name) {
                    if let Some(ref def_src) = tm.default_fn_tail_src {
                        methods.push(crate::traits::ImplMethodTemplate {
                            name: tm.name.clone(),
                            has_self: tm.has_self,
                            fn_params: tm.fn_params.clone(),
                            param_pats: tm.param_pats.clone(),
                            ret_pat: tm.ret_pat.clone(),
                            fn_tail_src: def_src.clone(),
                            is_pure_kw: tm.is_pure_kw,
                            is_irq_safe_kw: false,
                            is_comptime_kw: false,
                            is_async_kw: false,
                            span: full_span,
                        });
                    } else {
                        return Err(Diagnostic::error(
                            "E0702",
                            format!(
                                "not all trait items implemented: missing required method `{}` in `impl {tr_name}`",
                                tm.name
                            ),
                            full_span,
                            format!("missing `fn {}(...)`", tm.name),
                        )
                        .with_fix(format!(
                            "implement `fn {}(...)` inside this `impl {tr_name}` block",
                            tm.name
                        )));
                    }
                }
            }
        }

        let impl_id = self.next_impl_id;
        self.next_impl_id += 1;
        let record = crate::traits::ImplBlockRecord {
            impl_id,
            impl_params,
            trait_ref,
            target_pat,
            methods,
            span: full_span,
        };
        self.impl_blocks.push(record.clone());

        // Eagerly compile concrete non-generic `impl` methods so body type errors are caught immediately!
        if let Some(concrete_self) = concrete_self_ty_opt {
            for im in &record.methods {
                if im.fn_params.is_empty() {
                    let _ = self.instantiate_impl_method(
                        &record,
                        im,
                        &concrete_self,
                        &HashMap::new(),
                        &[],
                        im.span,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn subst_and_canon_trait_pat(
        pat: &crate::adt_generics::TypePat,
        self_pat: &crate::adt_generics::TypePat,
        subst: &HashMap<String, crate::adt_generics::TypePat>,
    ) -> crate::adt_generics::TypePat {
        use crate::adt_generics::TypePat;
        match pat {
            TypePat::Param(p) if p == "Self" => {
                Self::subst_and_canon_trait_pat(self_pat, self_pat, &HashMap::new())
            }
            TypePat::Param(p) => {
                if let Some(rep) = subst.get(p) {
                    Self::subst_and_canon_trait_pat(rep, self_pat, &HashMap::new())
                } else {
                    TypePat::Param(p.clone())
                }
            }
            TypePat::Computed(src) => TypePat::Computed(src.clone()),
            TypePat::Concrete(t) => match t {
                Type::Struct(s) | Type::Enum(s) => TypePat::App {
                    base: s.clone(),
                    args: Vec::new(),
                },
                Type::Int(_) => TypePat::Concrete(Type::int()),
                Type::Float(_) => TypePat::Concrete(Type::float()),
                other => TypePat::Concrete(other.clone()),
            },
            TypePat::Array(elem, len) => TypePat::Array(
                Box::new(Self::subst_and_canon_trait_pat(elem, self_pat, subst)),
                len.clone(),
            ),
            TypePat::Ref(elem)=>TypePat::Ref(Box::new(Self::subst_and_canon_trait_pat(elem,self_pat,subst))),
            TypePat::Slice { elem, mutable } => TypePat::Slice {
                elem: Box::new(Self::subst_and_canon_trait_pat(elem, self_pat, subst)),
                mutable: *mutable,
            },
            TypePat::App { base, args } => TypePat::App {
                base: base.clone(),
                args: args
                    .iter()
                    .map(|a| Self::subst_and_canon_trait_pat(a, self_pat, subst))
                    .collect(),
            },
        }
    }

    fn instantiate_impl_method(
        &mut self,
        ib: &crate::traits::ImplBlockRecord,
        im: &crate::traits::ImplMethodTemplate,
        self_ty: &Type,
        impl_bindings: &HashMap<String, crate::adt_generics::GenericArg>,
        fn_gargs: &[crate::adt_generics::GenericArg],
        span: Span,
    ) -> Result<FnSig, Diagnostic> {
        let canon_self = crate::traits::canonicalize_receiver_type(self_ty);
        let self_mangled = crate::adt_generics::mangle_type(&canon_self);
        let kind_tag = match &ib.trait_ref {
            None => format!("inh_{}", ib.impl_id),
            Some((tn, _)) => format!("tr_{tn}_{}", ib.impl_id),
        };
        let base_sym = format!("__impl__{kind_tag}__{self_mangled}__{}", im.name);
        let mangled = if fn_gargs.is_empty() {
            base_sym
        } else {
            crate::adt_generics::mangle_generic_name(&base_sym, fn_gargs)
        };
        if let Some(sig) = self.fn_sigs.get(&mangled).cloned() {
            return Ok(sig);
        }

        // Verify bounds on `impl[T: Bound]` and `fn m[U: Bound]`!
        if !ib.impl_params.is_empty() {
            let mut impl_arg_vec = Vec::with_capacity(ib.impl_params.len());
            for gp in &ib.impl_params {
                let Some(ga) = impl_bindings.get(gp.name()).cloned() else {
                    return Err(Diagnostic::error(
                        "E0604",
                        format!("could not infer `impl` generic parameter `{}`", gp.name()),
                        span,
                        "unresolved `impl` parameter",
                    )
                    .with_fix("annotate receiver or generic arguments explicitly"));
                };
                impl_arg_vec.push(ga);
            }
            self.verify_generic_param_bounds(&ib.impl_params, &impl_arg_vec, &im.name, span)?;
        }
        if !im.fn_params.is_empty() {
            self.verify_generic_param_bounds(&im.fn_params, fn_gargs, &im.name, span)?;
        }

        let saved_t = self.type_param_env.clone();
        let saved_c = self.const_param_env.clone();
        self.type_param_env
            .insert("Self".to_string(), canon_self.clone());
        for gp in &ib.impl_params {
            match (gp, impl_bindings.get(gp.name())) {
                (
                    crate::adt_generics::GenericParam::TypeParam { name, .. },
                    Some(crate::adt_generics::GenericArg::TypeArg(t)),
                ) => {
                    self.type_param_env.insert(name.clone(), t.clone());
                }
                (
                    crate::adt_generics::GenericParam::ConstParam { name, .. },
                    Some(crate::adt_generics::GenericArg::ConstArg { val, .. }),
                ) => {
                    self.const_param_env.insert(name.clone(), val.clone());
                }
                _ => {}
            }
        }
        if let Some((_, ref tr_arg_pats)) = ib.trait_ref {
            // Also bind trait type parameters if default method references them!
            if let Some(ref tr_name) = ib.trait_ref.as_ref().map(|(n, _)| n.clone()) {
                if let Some(tdef) = self.traits.get(tr_name).cloned() {
                    let cur_tenv = self.type_param_env.clone();
                    for (tp, tpat) in tdef.params.iter().zip(tr_arg_pats.iter()) {
                        if let Ok(resolved) = self.resolve_type_pat_for_impl(tpat, &cur_tenv, span) {
                            self.type_param_env.insert(tp.name().to_string(), resolved);
                        }
                    }
                }
            }
        }
        for (gp, ga) in im.fn_params.iter().zip(fn_gargs.iter()) {
            match (gp, ga) {
                (
                    crate::adt_generics::GenericParam::TypeParam { name, .. },
                    crate::adt_generics::GenericArg::TypeArg(t),
                ) => {
                    self.type_param_env.insert(name.clone(), t.clone());
                }
                (
                    crate::adt_generics::GenericParam::ConstParam { name, .. },
                    crate::adt_generics::GenericArg::ConstArg { val, .. },
                ) => {
                    self.const_param_env.insert(name.clone(), val.clone());
                }
                _ => {}
            }
        }

        let m_clone = mangled.clone();
        let res = self.with_saved_fn_state(&im.fn_tail_src, |this| {
            this.parse_fn_def_after_name(
                im.is_pure_kw,
                im.is_irq_safe_kw,
                im.is_async_kw,
                im.span,
                m_clone,
                im.span,
            )
        });
        self.type_param_env = saved_t;
        self.const_param_env = saved_c;
        res?;
        Ok(self.fn_sigs[&mangled].clone())
    }

    fn instantiate_prelude_method(
        &mut self,
        self_ty: &Type,
        method_name: &str,
        tail_src: &str,
        span: Span,
    ) -> Result<FnSig, Diagnostic> {
        let canon_self = crate::traits::canonicalize_receiver_type(self_ty);
        let mangled = format!(
            "__impl__pre__{}__{method_name}",
            crate::adt_generics::mangle_type(&canon_self)
        );
        if let Some(sig) = self.fn_sigs.get(&mangled).cloned() {
            return Ok(sig);
        }
        let saved_t = self.type_param_env.clone();
        self.type_param_env
            .insert("Self".to_string(), canon_self.clone());
        let m_clone = mangled.clone();
        let res = self.with_saved_fn_state(tail_src, |this| {
            this.parse_fn_def_after_name(true, false, false, span, m_clone, span)
        });
        self.type_param_env = saved_t;
        res?;
        Ok(self.fn_sigs[&mangled].clone())
    }

    /// Resolves and dispatches `recv.method(arg0, ...)` across inherent `impl`, user `trait` `impl`,
    /// and prelude `Eq`/`Ord`/`Hash` traits (`0` vtables, 100% static monomorphization)!
    fn try_dispatch_instance_method(
        &mut self,
        recv: ExprOut,
        method_name: &str,
        span: Span,
    ) -> Result<Option<ExprOut>, Diagnostic> {
        let canon_recv = crate::traits::canonicalize_receiver_type(&recv.ty);
        let blocks = self.impl_blocks.clone();

        // Search inherent impls (`pass == 0`) before trait impls (`pass == 1`)!
        let mut matched_candidate: Option<(
            crate::traits::ImplBlockRecord,
            crate::traits::ImplMethodTemplate,
            HashMap<String, crate::adt_generics::GenericArg>,
        )> = None;

        'search: for pass in 0..2 {
            for ib in &blocks {
                if (pass == 0) != ib.trait_ref.is_none() {
                    continue;
                }
                let Some(im) = ib
                    .methods
                    .iter()
                    .find(|m| m.has_self && m.name == method_name)
                else {
                    continue;
                };
                let mut bindings = HashMap::new();
                if crate::traits::try_match_type_pat_strict(
                    &ib.target_pat,
                    &canon_recv,
                    &ib.impl_params,
                    &self.generic_inst_origins,
                    &mut bindings,
                ) {
                    matched_candidate = Some((ib.clone(), im.clone(), bindings));
                    break 'search;
                }
            }
        }

        if let Some((ib, im, bindings)) = matched_candidate {
            let outer_ret_hint = self.expected_ty_hint.clone();
            self.expect(&TokenKind::LParen, "`(`")?;
            let mut call_args = vec![recv];
            while self.lexer.peek()?.kind != TokenKind::RParen {
                let saved_h = self.expected_ty_hint.clone();
                self.expected_ty_hint = None;
                let argument_start=self.pending_stmts.len();                let a_res = self.parse_expr();
                self.expected_ty_hint = saved_h;
                let argument=a_res?;
                self.sequence_pending_operands(&mut call_args,argument_start);
                call_args.push(argument);
                if self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                }
            }
            let end = self.expect(&TokenKind::RParen, "`)`")?;
            if call_args.len() != im.param_pats.len() {
                return Err(Diagnostic::error(
                    "E0113",
                    format!(
                        "method `{method_name}` expects {} argument(s), got {}",
                        im.param_pats.len().saturating_sub(1),
                        call_args.len().saturating_sub(1)
                    ),
                    span.merge(end.span),
                    "wrong method argument count",
                )
                .with_fix(format!(
                    "pass {} argument(s) to `.{method_name}(...)`",
                    im.param_pats.len().saturating_sub(1)
                )));
            }
            let mut fn_gargs = Vec::new();
            if !im.fn_params.is_empty() {
                let mut fn_inferred = HashMap::new();
                for ((_, pat, _), arg) in im.param_pats.iter().zip(call_args.iter()) {
                    crate::adt_generics::unify_type_pat(
                        pat,
                        &arg.ty,
                        &im.fn_params,
                        &self.generic_inst_origins,
                        &mut fn_inferred,
                    );
                }
                if let (Some(rpat), Some(rhint)) = (&im.ret_pat, &outer_ret_hint) {
                    crate::adt_generics::unify_type_pat(
                        rpat,
                        rhint,
                        &im.fn_params,
                        &self.generic_inst_origins,
                        &mut fn_inferred,
                    );
                }
                for gp in &im.fn_params {
                    let Some(ga) = fn_inferred.remove(gp.name()) else {
                        return Err(Diagnostic::error(
                            "E0604",
                            format!(
                                "cannot infer method generic parameter `{}` on `.{method_name}(...)`",
                                gp.name()
                            ),
                            span.merge(end.span),
                            "unresolved method type parameter",
                        )
                        .with_fix("annotate the destination binding so return-type inference resolves it"));
                    };
                    fn_gargs.push(ga);
                }
            }
            let sig = self.instantiate_impl_method(
                &ib,
                &im,
                &canon_recv,
                &bindings,
                &fn_gargs,
                span.merge(end.span),
            )?;
            return Ok(Some(self.finish_user_fn_call_with_args(
                sig,
                call_args,
                span,
                end.span,
            )?));
        }

        // Built-in prelude trait method (`Eq`, `Ord`, `Hash`) on primitive / unit enum!
        if let Some((true, tail_src)) =
            crate::traits::builtin_prelude_method_tail_src(&canon_recv, method_name)
        {
            let sig = self.instantiate_prelude_method(&canon_recv, method_name, &tail_src, span)?;
            self.expect(&TokenKind::LParen, "`(`")?;
            let mut call_args = vec![recv];
            let mut idx = 1usize;
            while self.lexer.peek()?.kind != TokenKind::RParen {
                let saved_h = self.expected_ty_hint.clone();
                self.expected_ty_hint = sig.params.get(idx).map(|(_, t)| t.clone());
                let argument_start=self.pending_stmts.len();                let a_res = self.parse_expr();
                self.expected_ty_hint = saved_h;
                let argument=a_res?;
                self.sequence_pending_operands(&mut call_args,argument_start);
                call_args.push(argument);
                idx += 1;
                if self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                }
            }
            let end = self.expect(&TokenKind::RParen, "`)`")?;
            return Ok(Some(self.finish_user_fn_call_with_args(
                sig,
                call_args,
                span,
                end.span,
            )?));
        }

        Ok(None)
    }

    /// Resolves `Type::method(args...)` / `T::method(args...)` / `int::default()` associated calls (and UFCS)!
    fn parse_assoc_method_call(
        &mut self,
        target_ty: Type,
        method_name: &str,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        let canon_ty = crate::traits::canonicalize_receiver_type(&target_ty);
        let blocks = self.impl_blocks.clone();
        let mut matched: Option<(
            crate::traits::ImplBlockRecord,
            crate::traits::ImplMethodTemplate,
            HashMap<String, crate::adt_generics::GenericArg>,
        )> = None;

        'search: for pass in 0..2 {
            for ib in &blocks {
                if (pass == 0) != ib.trait_ref.is_none() {
                    continue;
                }
                let Some(im) = ib.methods.iter().find(|m| m.name == method_name) else {
                    continue;
                };
                let mut bindings = HashMap::new();
                if crate::traits::try_match_type_pat_strict(
                    &ib.target_pat,
                    &canon_ty,
                    &ib.impl_params,
                    &self.generic_inst_origins,
                    &mut bindings,
                ) {
                    matched = Some((ib.clone(), im.clone(), bindings));
                    break 'search;
                }
            }
        }

        if let Some((ib, im, bindings)) = matched {
            let outer_ret_hint = self.expected_ty_hint.clone();
            self.expect(&TokenKind::LParen, "`(`")?;
            let mut call_args = Vec::new();
            while self.lexer.peek()?.kind != TokenKind::RParen {
                let saved_h = self.expected_ty_hint.clone();
                self.expected_ty_hint = None;
                let argument_start=self.pending_stmts.len();                let a_res = self.parse_expr();
                self.expected_ty_hint = saved_h;
                let argument=a_res?;
                self.sequence_pending_operands(&mut call_args,argument_start);
                call_args.push(argument);
                if self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                }
            }
            let end = self.expect(&TokenKind::RParen, "`)`")?;
            if call_args.len() != im.param_pats.len() {
                return Err(Diagnostic::error(
                    "E0113",
                    format!(
                        "associated function `{}::{method_name}` expects {} argument(s), got {}",
                        self.pretty_type_display(&canon_ty),
                        im.param_pats.len(),
                        call_args.len()
                    ),
                    span.merge(end.span),
                    "wrong argument count",
                )
                .with_fix(format!(
                    "pass {} argument(s) to `{method_name}(...)`",
                    im.param_pats.len()
                )));
            }
            let mut fn_gargs = Vec::new();
            if !im.fn_params.is_empty() {
                let mut fn_inferred = HashMap::new();
                for ((_, pat, _), arg) in im.param_pats.iter().zip(call_args.iter()) {
                    crate::adt_generics::unify_type_pat(
                        pat,
                        &arg.ty,
                        &im.fn_params,
                        &self.generic_inst_origins,
                        &mut fn_inferred,
                    );
                }
                if let (Some(rpat), Some(rhint)) = (&im.ret_pat, &outer_ret_hint) {
                    crate::adt_generics::unify_type_pat(
                        rpat,
                        rhint,
                        &im.fn_params,
                        &self.generic_inst_origins,
                        &mut fn_inferred,
                    );
                }
                for gp in &im.fn_params {
                    let Some(ga) = fn_inferred.remove(gp.name()) else {
                        return Err(Diagnostic::error(
                            "E0604",
                            format!("cannot infer generic parameter `{}`", gp.name()),
                            span.merge(end.span),
                            "unresolved type parameter",
                        )
                        .with_fix("annotate destination type explicitly"));
                    };
                    fn_gargs.push(ga);
                }
            }
            let sig = self.instantiate_impl_method(
                &ib,
                &im,
                &canon_ty,
                &bindings,
                &fn_gargs,
                span.merge(end.span),
            )?;
            return self.finish_user_fn_call_with_args(sig, call_args, span, end.span);
        }

        if let Some((_, tail_src)) =
            crate::traits::builtin_prelude_method_tail_src(&canon_ty, method_name)
        {
            let sig = self.instantiate_prelude_method(&canon_ty, method_name, &tail_src, span)?;
            return self.parse_user_fn_call(sig, span);
        }

        let disp = self.pretty_type_display(&canon_ty);
        Err(Diagnostic::error(
            "E0012",
            format!("no associated function or variant `{method_name}` found on `{disp}`"),
            span,
            "unknown associated item",
        )
        .with_fix(format!(
            "define `fn {method_name}(...)` inside `impl {disp} {{ ... }}`"
        )))
    }

    /// HM-lite inference for unquantified generic struct/enum associated calls like `Pair::new(10, "hi")`!
    fn parse_generic_type_assoc_call(
        &mut self,
        base_name: &str,
        method_name: &str,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        let blocks = self.impl_blocks.clone();
        let mut candidate: Option<(
            crate::traits::ImplBlockRecord,
            crate::traits::ImplMethodTemplate,
        )> = None;
        'search: for pass in 0..2 {
            for ib in &blocks {
                if (pass == 0) != ib.trait_ref.is_none() {
                    continue;
                }
                let matches_base = matches!(
                    &ib.target_pat,
                    crate::adt_generics::TypePat::App { base, .. } if base == base_name
                );
                if !matches_base {
                    continue;
                }
                if let Some(im) = ib.methods.iter().find(|m| m.name == method_name) {
                    candidate = Some((ib.clone(), im.clone()));
                    break 'search;
                }
            }
        }
        let Some((ib, im)) = candidate else {
            return Err(Diagnostic::error(
                "E0012",
                format!("generic type `{base_name}` has no associated function or variant `{method_name}`"),
                span,
                "unknown associated item",
            )
            .with_fix(format!(
                "write `{base_name}::[TypeArgs]::{method_name}(...)` or define `fn {method_name}` inside `impl[...] {base_name}[...]`"
            )));
        };

        let outer_ret_hint = self.expected_ty_hint.clone();
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut call_args = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let saved_h = self.expected_ty_hint.clone();
            self.expected_ty_hint = None;
            let argument_start=self.pending_stmts.len();            let a_res = self.parse_expr();
            self.expected_ty_hint = saved_h;
            let argument=a_res?;
            self.sequence_pending_operands(&mut call_args,argument_start);
            call_args.push(argument);
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RParen, "`)`")?;
        if call_args.len() != im.param_pats.len() {
            return Err(Diagnostic::error(
                "E0113",
                format!(
                    "`{base_name}::{method_name}` expects {} argument(s), got {}",
                    im.param_pats.len(),
                    call_args.len()
                ),
                span.merge(end.span),
                "wrong argument count",
            )
            .with_fix(format!("pass {} argument(s)", im.param_pats.len())));
        }

        let mut all_params = ib.impl_params.clone();
        all_params.extend(im.fn_params.iter().cloned());
        let mut inferred = HashMap::new();
        for ((_, pat, _), arg) in im.param_pats.iter().zip(call_args.iter()) {
            crate::adt_generics::unify_type_pat(
                pat,
                &arg.ty,
                &all_params,
                &self.generic_inst_origins,
                &mut inferred,
            );
        }
        if let Some(rhint) = &outer_ret_hint {
            if let Some(rpat) = &im.ret_pat {
                let effective_rpat = match rpat {
                    crate::adt_generics::TypePat::Param(s) if s == "Self" => &ib.target_pat,
                    other => other,
                };
                crate::adt_generics::unify_type_pat(
                    effective_rpat,
                    rhint,
                    &all_params,
                    &self.generic_inst_origins,
                    &mut inferred,
                );
            }
        }

        let mut tenv = HashMap::new();
        let mut impl_bindings = HashMap::new();
        for gp in &ib.impl_params {
            let Some(ga) = inferred.get(gp.name()).cloned() else {
                return Err(Diagnostic::error(
                    "E0604",
                    format!(
                        "cannot infer `{}` for `{base_name}::{method_name}` without explicit type arguments",
                        gp.name()
                    ),
                    span.merge(end.span),
                    "type parameter cannot be inferred from arguments",
                )
                .with_fix(format!(
                    "specify type arguments explicitly with `{base_name}::[...]:: {method_name}(...)`"
                )));
            };
            if let crate::adt_generics::GenericArg::TypeArg(ref t) = ga {
                tenv.insert(gp.name().to_string(), t.clone());
            }
            impl_bindings.insert(gp.name().to_string(), ga);
        }
        let concrete_self =
            self.resolve_type_pat_for_impl(&ib.target_pat, &tenv, span.merge(end.span))?;

        let mut fn_gargs = Vec::new();
        for gp in &im.fn_params {
            let Some(ga) = inferred.get(gp.name()).cloned() else {
                return Err(Diagnostic::error(
                    "E0604",
                    format!("cannot infer method generic parameter `{}`", gp.name()),
                    span.merge(end.span),
                    "unresolved method generic parameter",
                )
                .with_fix("annotate destination binding explicitly"));
            };
            fn_gargs.push(ga);
        }

        let sig = self.instantiate_impl_method(
            &ib,
            &im,
            &concrete_self,
            &impl_bindings,
            &fn_gargs,
            span.merge(end.span),
        )?;
        self.finish_user_fn_call_with_args(sig, call_args, span, end.span)
    }

    fn instantiate_generic_fn(
        &mut self,
        base_name: &str,
        gargs: Vec<crate::adt_generics::GenericArg>,
        span: Span,
    ) -> Result<FnSig, Diagnostic> {
        let active_key = (base_name.to_owned(), gargs.clone());
        if let Some(symbol) = self.generic_fn_in_progress.get(&active_key) {
            return self.fn_sigs.get(symbol).cloned().ok_or_else(|| {
                Diagnostic::error("E0903", "recursive generic signature is not available yet", span,
                    "specialization is still being declared")
            });
        }
        if let Some(symbol) = self.deferred_generic_bindings.as_ref()
            .and_then(|bindings| bindings.get(&(base_name.to_owned(), gargs.clone()))) {
            if let Some(sig) = self.fn_sigs.get(symbol) { return Ok(sig.clone()); }
        }
        let mut type_bindings: Vec<_> = self.type_param_env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut const_bindings: Vec<_> = self.const_param_env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        type_bindings.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        const_bindings.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let context = GenericFnContext { const_context: self.const_context, type_bindings, const_bindings };
        let key = (base_name.to_owned(), gargs.clone(), context);
        if let Some(symbol) = self.generic_fn_instances.get(&key) {
            return Ok(self.fn_sigs[symbol].clone());
        }
        let Some(tpl) = self.generic_fns.get(base_name).cloned() else {
            return Err(Diagnostic::error(
                "E0012",
                format!("unknown generic function `{base_name}`"),
                span,
                "generic function not found",
            ));
        };
        if gargs.len() != tpl.params.len() {
            return Err(Diagnostic::error(
                "E0604",
                format!(
                    "generic function `{base_name}` expects {} generic argument(s), found {}",
                    tpl.params.len(),
                    gargs.len()
                ),
                span,
                "generic argument count mismatch",
            ));
        }
        self.verify_generic_param_bounds(&tpl.params, &gargs, base_name, span)?;
        let base_symbol = crate::adt_generics::mangle_generic_name(base_name, &gargs);
        let mut mangled = base_symbol.clone();
        let mut suffix = 0usize;
        while self.fn_sigs.contains_key(&mangled) || self.generic_fn_symbols.contains(&mangled)
            || self.generic_fns.contains_key(&mangled) {
            suffix += 1;
            mangled = format!("{base_symbol}__spec{suffix}");
        }
        // Register before compiling the body so recursion with the same arguments
        // can resolve the signature once parse_fn_def_after_name installs it.
        self.generic_fn_in_progress.insert(active_key.clone(), mangled.clone());
        self.generic_fn_symbols.insert(mangled.clone());
        let saved_t = self.type_param_env.clone();
        let saved_c = self.const_param_env.clone();
        for (gp, ga) in tpl.params.iter().zip(gargs.iter()) {
            match (gp, ga) {
                (
                    crate::adt_generics::GenericParam::TypeParam { name: n, .. },
                    crate::adt_generics::GenericArg::TypeArg(t),
                ) => {
                    self.type_param_env.insert(n.clone(), t.clone());
                }
                (
                    crate::adt_generics::GenericParam::ConstParam { name: n, .. },
                    crate::adt_generics::GenericArg::ConstArg { val, .. },
                ) => {
                    self.const_param_env.insert(n.clone(), val.clone());
                }
                _ => {}
            }
        }
        let m_clone = mangled.clone();
        let res = self.with_saved_fn_state(&tpl.fn_tail_src, |this| {
            this.parse_fn_def_after_name(
                tpl.is_pure_kw,
                tpl.is_irq_safe_kw,
                tpl.is_async_kw,
                tpl.fn_span,
                m_clone,
                tpl.name_span,
            )
        });
        self.type_param_env = saved_t;
        self.const_param_env = saved_c;
        self.generic_fn_in_progress.remove(&active_key);
        if let Err(err) = res {
            self.generic_fn_symbols.remove(&mangled);
            return Err(err);
        }
        self.generic_fn_instances.insert(key, mangled.clone());
        Ok(self.fn_sigs[&mangled].clone())
    }

    fn is_deferred_simple_type(ty: &Type) -> bool {
        *ty == Type::int() || *ty == Type::float() || matches!(ty, Type::Bool | Type::F32 | Type::Str | Type::BitInt { .. })
    }

    // Limit aggregate signatures to already defined, plain scalar-field
    // structs. Resources, slices, ADTs, and generic instances remain eager.
    fn is_deferred_signature_type(&self, ty: &Type) -> bool {
        if Self::is_deferred_simple_type(ty) || matches!(ty, Type::Void | Type::OwnedBuf) { return true; }
        if let Type::Array(elem, len) = ty { return *len > 0 && Self::is_deferred_simple_type(elem); }
        if let Type::Slice { elem, .. } | Type::Ref(elem) = ty { return Self::is_deferred_simple_type(elem) && !matches!(elem.as_ref(), Type::Str); }
        if let Type::Enum(name) = ty {
            return !self.adts.contains_key(name) && !self.generic_inst_origins.contains_key(name)
                && self.enums.iter().any(|e| &e.name == name);
        }
        let Type::Struct(name) = ty else { return false; };
        !self.adts.contains_key(name) && !self.generic_inst_origins.contains_key(name)
            && self.structs.iter().find(|s| &s.name == name)
                .is_some_and(|s| s.fields.iter().all(|(_, t)| Self::is_deferred_simple_type(t)))
    }

    // Capture named signature type bindings so caller generic parameters and
    // later declarations cannot change the signature on materialization.
    fn scalar_signature_types(&self, mut lexer: Lexer, params: &[(String, Type, usize)]) -> Option<HashMap<String, Type>> {
        let mut types = HashMap::new();
        let mut expects_type = false;
        let mut in_contract = false;
        loop {
            if expects_type {
                if !self.skip_deferred_type(&mut lexer, &mut types, 0) { return None; }
                expects_type = false;
                continue;
            }
            match lexer.next_token().ok()?.kind {
                TokenKind::LBrace => return Some(types),
                TokenKind::Requires | TokenKind::Ensures => in_contract = true,
                TokenKind::Ident(ref name) if (params.iter().any(|(p, _, _)| p == name)
                    || (in_contract && name == "result"))
                    && (!in_contract || lexer.peek().ok()?.kind != TokenKind::LParen) => {},
                TokenKind::Colon | TokenKind::Arrow if !in_contract => expects_type = true,
                TokenKind::LParen | TokenKind::RParen | TokenKind::Comma if !in_contract => {},
                // Contracts have already been parsed and checked at declaration.
                // Limit replay to expressions without external binding or effects.
                ref kind if in_contract && Self::scalar_expression_token(kind) => {},
                _ => return None,
            }
        }
    }

    fn scalar_expression_token(kind: &TokenKind) -> bool {
        matches!(kind, TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False | TokenKind::Plus
            | TokenKind::Minus | TokenKind::Star | TokenKind::Slash | TokenKind::SafeDiv
            | TokenKind::Percent | TokenKind::Pipe | TokenKind::Caret | TokenKind::Tilde
            | TokenKind::Shl | TokenKind::Shr | TokenKind::LParen | TokenKind::RParen
            | TokenKind::And | TokenKind::Or | TokenKind::Not | TokenKind::EqEq
            | TokenKind::NotEq | TokenKind::Lt | TokenKind::Le | TokenKind::Gt | TokenKind::Ge)
    }

    // Supported scalar-expression argument counts. Some intrinsics create
    // observable helpers on first use; is_deferred_scalar_intrinsic separately
    // checks that such a helper has already been materialized.
    fn deferred_scalar_intrinsic_parameters(name: &str) -> Option<(usize, usize)> {
        match name {
            "target_os" | "target_arch" | "target_abi" | "target_endian" | "target_exe_format"
            | "pointer_width" | "simd_width_bits" | "cache_line_bytes" | "page_size_bytes"
            | "cpu_model" | "is_native" | "opt_tier" | "compiler_version" | "version_major"
            | "version_minor" | "version_patch" | "file" | "line" | "column" | "fn_name"
            | "is_comptime" | "unreachable" | "futamura_3" => Some((0, 0)),
            "abs" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse"
            | "likely" | "unlikely" | "sqrt" | "fast_math" | "ulp_bound" | "black_box" | "cpu_has"
            | "comptime_hash" | "comptime_crc32" | "comptime_sha256_u64" | "comptime_hex"
            | "comptime_upper" | "comptime_lower" | "comptime_trim" | "comptime_eval" | "compile_error"
            | "has_fn" | "has_const" | "has_type" | "embed_str" | "embed_bytes" | "char_code" | "magic_div_mul"
            | "magic_div_shift" | "magic_div_add" | "ascii_class" | "utf8_seq_len" | "bitset_next"
            | "is_power_of_two" | "zigzag_encode" | "zigzag_decode" | "uleb128_len" => Some((1, 1)),
            "comptime_wyhash" | "comptime_assert" => Some((1, 2)),
            // The lexer lookahead has a 1024-token budget; longer calls use
            // the normal eager parser instead of imposing a language limit.
            "comptime_concat" => Some((0, 1024)),
            "perfect_hash" => Some((1, 1024)),
            "static_str_map" => Some((2, 1024)),
            "min" | "max" | "rotl" | "rotr" | "sat_add" | "sat_sub"
            | "wrap_add" | "wrap_sub" | "wrap_mul" | "overflow_add" | "overflow_sub"
            | "overflow_mul" | "div_trunc" | "div_floor" | "div_exact" | "mod_floor" | "option_or"
            | "comptime_split_count" | "comptime_starts_with" | "comptime_ends_with" | "comptime_find"
            | "regex_match" | "regex_find" | "mul_hi64" | "umul_hi64" | "bitset_set" | "bitset_clear" | "bitset_has"
            | "align_up" | "align_down" | "splat" | "x86_rel32" | "pack_u16_le" | "pack_u64_le" | "hash_combine" => Some((2, 2)),
            "clamp" | "select" | "fma" | "semver_pack" | "comptime_split_at" | "x86_modrm" | "x86_sib" => Some((3, 3)),
            "x86_rex" | "arm64_add_imm" | "pack_u32_le" => Some((4, 4)),
            "rv64_itype" => Some((5, 5)),
            _ => None,
        }
    }

    fn is_generated_scalar_helper_intrinsic(name: &str) -> bool {
        matches!(name, "ascii_class" | "utf8_seq_len" | "bitset_set" | "bitset_clear" | "bitset_has" | "bitset_next"
            | "align_up" | "align_down" | "is_power_of_two" | "zigzag_encode" | "zigzag_decode" | "uleb128_len"
            | "x86_rex" | "x86_modrm" | "x86_sib" | "x86_rel32" | "arm64_add_imm" | "rv64_itype"
            | "pack_u16_le" | "pack_u32_le" | "pack_u64_le" | "hash_combine")
    }

    fn is_deferred_scalar_intrinsic(&self, name: &str) -> bool {
        // These v10 intrinsics synthesize a globally visible helper on first
        // use. A previously materialized helper has already fixed its
        // declaration context and visibility, so later calls may be delayed.
        // Keep first use eager, including user-defined collisions/prototypes.
        if Self::is_generated_scalar_helper_intrinsic(name) {
            let helper = format!("__golda_mega_{name}");
            if !self.funcs.iter().any(|f| f.name == helper) || !self.is_deferred_scalar_call(&helper) { return false; }
        }
        let internal_names: &[&str] = match name {
            "regex_match" | "regex_find" => &["str_len", "str_byte_at"],
            "perfect_hash" => &["str_len", "str_byte_at", "str_eq"],
            _ => &[],
        };
        // Generated DSL helpers resolve these as ordinary calls. Existing
        // shadowing keeps the body eager; later shadowing is isolated.
        if internal_names.iter().any(|n| self.macros.contains_key(*n)
            || self.fn_sigs.contains_key(*n) || self.generic_fns.contains_key(*n)) { return false; }
        Self::deferred_scalar_intrinsic_parameters(name).is_some() && !self.user_at_fns.contains_key(name)
    }

    // Expression templates are expanded in the caller's scope. Capture free
    // scalar values and known function calls at that point, not at @fn's own
    // declaration. Nested templates are inspected with the same caller scope;
    // their parameters belong to their own expansion, not the outer template.
    fn capture_user_template(&self, name: &str, scopes: &[HashSet<String>]) -> Option<(usize, HashMap<String, ComptimeVal>, HashSet<String>, HashMap<String, Type>, HashSet<String>, bool)> {
        self.capture_user_template_inner(name, scopes, &mut Vec::new(), &mut 4096)
    }

    fn capture_user_template_inner(&self, name: &str, scopes: &[HashSet<String>], stack: &mut Vec<String>, budget: &mut usize) -> Option<(usize, HashMap<String, ComptimeVal>, HashSet<String>, HashMap<String, Type>, HashSet<String>, bool)> {
        // The ordinary expander rejects recursion and depth >= 16. Fallback
        // eagerly rather than changing the timing of those diagnostics.
        if stack.len() >= 16 || stack.iter().any(|n| n == name) { return None; }
        stack.push(name.to_owned());
        let result = self.capture_user_template_body(name, scopes, stack, budget);
        stack.pop();
        result
    }

    fn capture_user_template_body(&self, name: &str, scopes: &[HashSet<String>], stack: &mut Vec<String>, budget: &mut usize) -> Option<(usize, HashMap<String, ComptimeVal>, HashSet<String>, HashMap<String, Type>, HashSet<String>, bool)> {
        let UserAtFnDef::Template { params, body_src, is_expr: true } = self.user_at_fns.get(name)? else { return None; };
        if body_src.len() > 8192 || params.len() > 128 { return None; }
        let mut syntax = crate::lazy_syntax::expression_end(Lexer::new(body_src))?;
        if !matches!(syntax.peek(), Ok(t) if t.kind == TokenKind::Eof) { return None; }
        let mut lexer = Lexer::new(body_src);
        let mut constants = HashMap::new();
        let mut calls = HashSet::new();
        let mut types = HashMap::new();
        let mut value_queries = HashSet::new();
        let mut needs_decl_context = false;
        for _ in 0..1024 {
            *budget = budget.checked_sub(1)?;
            let token = lexer.next_token().ok()?;
            match token.kind {
                TokenKind::Eof => return Some((params.len(), constants, calls, types, value_queries, needs_decl_context)),
                TokenKind::Intrinsic(ref n) if matches!(n.as_str(),
                    "abs" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse" | "likely" | "unlikely"
                    | "min" | "max" | "rotl" | "rotr" | "sat_add" | "sat_sub" | "wrap_add" | "wrap_sub" | "wrap_mul"
                    | "overflow_add" | "overflow_sub" | "overflow_mul" | "div_trunc" | "div_floor" | "div_exact" | "mod_floor"
                    | "sqrt" | "fma" | "clamp" | "select" | "fast_math" | "ulp_bound" | "black_box"
                    | "target_os" | "target_arch" | "target_abi" | "target_endian" | "target_exe_format"
                    | "pointer_width" | "simd_width_bits" | "cache_line_bytes" | "page_size_bytes"
                    | "cpu_model" | "is_native" | "opt_tier" | "compiler_version" | "version_major"
                    | "version_minor" | "version_patch" | "file" | "line" | "column" | "fn_name"
                    | "is_comptime" | "cpu_has" | "unreachable" | "futamura_3"
                    | "comptime_hash" | "comptime_crc32" | "comptime_sha256_u64" | "comptime_hex"
                    | "comptime_upper" | "comptime_lower" | "comptime_trim" | "comptime_wyhash"
                    | "comptime_concat" | "comptime_split_count" | "comptime_starts_with"
                    | "comptime_ends_with" | "comptime_find" | "comptime_split_at"
                    | "char_code" | "magic_div_mul" | "magic_div_shift" | "magic_div_add"
                    | "mul_hi64" | "umul_hi64" | "semver_pack" | "splat" | "static_str_map"
                    | "comptime_eval" | "comptime_assert" | "compile_error" | "embed_str" | "embed_bytes"
                    | "has_fn" | "has_const" | "has_type" | "option_or") => {
                    let bounds = Self::deferred_scalar_intrinsic_parameters(n)?;
                    if matches!(n.as_str(), "has_fn" | "has_const" | "has_type" | "option_or") { needs_decl_context = true; }
                    if !self.is_deferred_scalar_intrinsic(n) || !Self::scalar_intrinsic_arity(n, lexer.clone(), bounds) { return None; }
                }
                TokenKind::Intrinsic(ref n) if Self::is_generated_scalar_helper_intrinsic(n) => {
                    let bounds = Self::deferred_scalar_intrinsic_parameters(n)?;
                    if !self.is_deferred_scalar_intrinsic(n) || !Self::scalar_intrinsic_arity(n, lexer.clone(), bounds) { return None; }
                }
                TokenKind::Intrinsic(ref n) if matches!(n.as_str(), "interval_lo" | "interval_hi") => {
                    if self.user_at_fns.contains_key(n) || !Self::scalar_intrinsic_arity(n, lexer.clone(), (1, 1)) { return None; }
                }
                TokenKind::Intrinsic(ref n) if self.skip_template_literal_dsl(n, &mut lexer, params, scopes, &mut constants, &mut calls) => {},
                TokenKind::Intrinsic(ref n) if matches!(n.as_str(), "regex_match" | "regex_find" | "perfect_hash") => {
                    let bounds = Self::deferred_scalar_intrinsic_parameters(n)?;
                    if !self.is_deferred_scalar_intrinsic(n) || !Self::scalar_intrinsic_arity(n, lexer.clone(), bounds) { return None; }
                }
                TokenKind::Intrinsic(ref n) if self.skip_deferred_futamura_generator(n, &mut lexer, params, scopes, &mut constants, &mut calls, &mut types, &mut value_queries, &mut needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_cached_second_projection(n, &mut lexer, params, scopes, &mut constants) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_cached_projection(n, &mut lexer, params, scopes) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_local_meta(n, &mut lexer, params, scopes) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_special_intrinsic(n, &mut lexer, params, &mut calls, &mut types, &mut needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_template_reflection(n, &mut lexer, params, &mut types) => {},
                TokenKind::Intrinsic(ref n) if self.skip_template_type_query(n, &mut lexer, params, scopes, &mut types, &mut constants, &mut value_queries) => {},
                TokenKind::Intrinsic(ref n) if self.skip_scalar_expression_type_query(n, &mut lexer, params, scopes, &mut constants, &mut calls, &mut types, &mut value_queries, &mut needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_template_cast_prefix(n, &mut lexer, params, &mut types) => {},
                TokenKind::Intrinsic(ref n) => {
                    let (arity, nested_constants, nested_calls, nested_types, nested_value_queries, nested_needs_context) = self.capture_user_template_inner(n, scopes, stack, budget)?;
                    if !Self::scalar_intrinsic_arity(n, lexer.clone(), (arity, arity)) { return None; }
                    constants.extend(nested_constants);
                    calls.extend(nested_calls);
                    types.extend(nested_types);
                    value_queries.extend(nested_value_queries);
                    needs_decl_context |= nested_needs_context;
                }
                TokenKind::Ident(ref n) if !params.contains(n) && self.skip_deferred_qualified_std(n, &mut lexer) => {},
                TokenKind::Ident(ref n) if !params.contains(n) && self.skip_deferred_known_generic_call(n, &mut lexer, &mut calls) => {},
                TokenKind::Ident(ref n) if !params.contains(n) && self.skip_deferred_known_inferred_generic_call(n, &mut lexer, &mut calls) => {},
                TokenKind::Ident(ref n) if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::LParen) => {
                    if params.contains(n) || (!self.is_deferred_scalar_call(n) && !self.is_deferred_std_call(n, lexer.clone())) { return None; }
                    calls.insert(n.clone());
                }
                TokenKind::Ident(ref n) if params.contains(n) || scopes.iter().rev().any(|scope| scope.contains(n)) => {},
                TokenKind::Ident(ref n) if self.capture_scalar_constant(n, &mut constants) => {},
                TokenKind::Amp | TokenKind::Comma => {},
                ref kind if Self::scalar_expression_token(kind) => {},
                _ => return None,
            }
        }
        None
    }

    fn accepts_deferred_intrinsic(&self, name: &str, scan: Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        if self.is_deferred_scalar_intrinsic(name) {
            return Self::deferred_scalar_intrinsic_parameters(name).is_some_and(|bounds| Self::scalar_intrinsic_arity(name, scan, bounds));
        }
        let Some((arity, captured, captured_calls, captured_types, captured_value_queries, captured_needs_context)) = self.capture_user_template(name, scopes) else { return false; };
        if !Self::scalar_intrinsic_arity(name, scan, (arity, arity)) { return false; }
        constants.extend(captured);
        calls.extend(captured_calls);
        types.extend(captured_types);
        value_queries.extend(captured_value_queries);
        *needs_decl_context |= captured_needs_context;
        true
    }

    // Validate only intrinsic argument boundaries here; the normal parser still
    // checks each expression and all types when the function is materialized.
    fn scalar_intrinsic_arity(name: &str, mut scan: Lexer, (min_arity, max_arity): (usize, usize)) -> bool {
        if scan.next_token().ok().map(|t| t.kind) != Some(TokenKind::LParen) { return false; }
        if matches!(scan.peek(), Ok(t) if t.kind == TokenKind::RParen) {
            return min_arity == 0;
        }
        if max_arity == 0 { return false; }
        let mut depth = 1;
        let mut args = 1;
        let mut last_can_end = false;
        // Lookahead is repeated for nested intrinsics; bound it to avoid
        // quadratic work on very large expressions. Falling back is safe:
        // the normal parser performs the full validation eagerly.
        let mut budget = 1024usize;
        loop {
            if budget == 0 { return false; }
            budget -= 1;
            let Some(token) = scan.next_token().ok() else { return false; };
            match token.kind {
                TokenKind::LParen => { depth += 1; last_can_end = false; }
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return last_can_end && (min_arity..=max_arity).contains(&args)
                            && (name != "static_str_map" || args % 2 == 0);
                    }
                    last_can_end = true;
                }
                TokenKind::Comma if depth == 1 => {
                    if !last_can_end { return false; }
                    args += 1;
                    last_can_end = false;
                }
                TokenKind::Eof | TokenKind::LBrace | TokenKind::RBrace | TokenKind::Semi => return false,
                TokenKind::Ident(_) | TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False => last_can_end = true,
                _ => last_can_end = false,
            }
        }
    }

    // A baked generator must not acquire new call targets or CTFE dependencies
    // between declaration and materialization. Keep this first subset to one
    // pure return of arithmetic over parameters and literals.
    fn stable_bake_expr(expr: &SirExpr, budget: &mut usize) -> bool {
        let Some(left) = budget.checked_sub(1) else { return false; };
        *budget = left;
        match expr {
            SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::Var(_) => true,
            SirExpr::Unary { expr, .. } => Self::stable_bake_expr(expr, budget),
            SirExpr::Binary { lhs, rhs, .. } => Self::stable_bake_expr(lhs, budget) && Self::stable_bake_expr(rhs, budget),
            _ => false,
        }
    }

    // Existing first-projection specializations are stable, visible already,
    // and require no new helper or CTFE work at the call site. Deferring a
    // *first* specialization would change @has_fn and generation order, so
    // only recognize literal static values whose exact cache entry exists.
    fn skip_deferred_cached_projection(&self, name: &str, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>]) -> bool {
        if self.user_at_fns.contains_key(name) || !matches!(name, "futamura_1" | "specialize") { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let Ok(tok) = look.next_token() else { return false; };
        let TokenKind::Ident(interp) = tok.kind else { return false; };
        if params.contains(&interp) { return false; }
        let Some(sig) = self.fn_sigs.get(&interp) else { return false; };
        if sig.params.is_empty() || sig.params.len() > 128 || !self.function_declarations.get(&interp).is_some_and(|d| d.defined) { return false; }
        let declared = sig.comptime_params.iter().any(|v| *v);
        let mask: Vec<bool> = if declared { sig.comptime_params.clone() } else { (0..sig.params.len()).map(|i| i == 0).collect() };
        if mask.len() != sig.params.len() || !mask[0] || mask.iter().skip(1).any(|v| *v) { return false; }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
        use crate::futamura::StaticVal;
        let static_value = match look.next_token() {
            Ok(t) => match t.kind {
                TokenKind::Int(n) => StaticVal::Int(n),
                TokenKind::True => StaticVal::Bool(true),
                TokenKind::False => StaticVal::Bool(false),
                TokenKind::Str(s) => StaticVal::Str(s),
                _ => return false,
            },
            Err(_) => return false,
        };
        for _ in 1..sig.params.len() {
            if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
            let Ok(arg) = look.next_token() else { return false; };
            if !matches!(&arg.kind, TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False)
                && !matches!(&arg.kind, TokenKind::Ident(n) if params.contains(n) || scopes.iter().rev().any(|s| s.contains(n))) { return false; }
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        let hash = StaticVal::fnv1a_hash_slice(&[static_value]);
        let key = format!("{interp}:{mask:?}:{hash:016x}");
        let Some(target) = self.futamura_cache.get(&key) else { return false; };
        if !self.fn_sigs.contains_key(target) || !self.funcs.iter().any(|f| f.name == *target) { return false; }
        scan.restore_cursor(look.save_cursor());
        true
    }

    // The second projection also reuses an existing target by name. Capture
    // its compiler-handle constant at definition; first generation remains
    // eager because it creates an observable function.
    fn skip_deferred_cached_second_projection(&self, name: &str, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>) -> bool {
        if name != "futamura_compile" || self.user_at_fns.contains_key(name) { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let Ok(token) = look.next_token() else { return false; };
        let mut captured = HashMap::new();
        let key = match token.kind {
            TokenKind::Str(s) => s,
            TokenKind::Ident(n) if !params.contains(&n) && !scopes.iter().rev().any(|s| s.contains(&n)) => {
                if !self.capture_scalar_constant(&n, &mut captured) { return false; }
                let Some(ComptimeVal::Str(s)) = captured.get(&n) else { return false; };
                s.clone()
            }
            _ => return false,
        };
        let Some(generator) = self.futamura_compilers.get(&key) else { return false; };
        let Some(sig) = self.fn_sigs.get(&generator.interp_func.name) else { return false; };
        if sig.params.is_empty() || sig.params.len() > 128
            || generator.bta.static_param_indices.as_slice() != [0] { return false; }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
        use crate::futamura::StaticVal;
        let static_value = match look.next_token() {
            Ok(t) => match t.kind {
                TokenKind::Int(n) => StaticVal::Int(n),
                TokenKind::True => StaticVal::Bool(true),
                TokenKind::False => StaticVal::Bool(false),
                TokenKind::Str(s) => StaticVal::Str(s),
                _ => return false,
            },
            Err(_) => return false,
        };
        for _ in 1..sig.params.len() {
            if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
            let Ok(arg) = look.next_token() else { return false; };
            if !matches!(&arg.kind, TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False)
                && !matches!(&arg.kind, TokenKind::Ident(n) if params.contains(n) || scopes.iter().rev().any(|s| s.contains(n))) { return false; }
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        let hash = StaticVal::fnv1a_hash_slice(&[static_value]);
        let target = format!("__fut2_{}_{hash:016x}", sig.name);
        if !self.fn_sigs.contains_key(&target) { return false; }
        constants.extend(captured);
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Capture a bounded projection argument without evaluating it. The fast
    // path handles scalar expressions and constant arrays; the fallback uses
    // the established conservative expression-capture rules.
    fn skip_deferred_futamura_value(&self, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        let Ok(first) = scan.peek().cloned() else { return false; };
        let Some(mut end) = crate::lazy_syntax::expression_end(scan.clone()) else { return false; };
        let Ok(boundary) = end.peek().cloned() else { return false; };
        if !matches!(boundary.kind, TokenKind::Comma | TokenKind::RParen) { return false; }
        let source = end.source_slice(first.span.start, boundary.span.start);
        if source.len() > 8192 { return false; }
        let mut lex = Lexer::new(source);
        let mut captured = HashMap::new();
        for _ in 0..1024 {
            let Ok(t) = lex.next_token() else { return false; };
            match t.kind {
                TokenKind::Eof => {
                    constants.extend(captured);
                    scan.restore_cursor(end.save_cursor());
                    return true;
                }
                TokenKind::Ident(ref n) if !matches!(lex.peek(), Ok(t) if t.kind == TokenKind::LParen)
                    && (params.contains(n) || scopes.iter().rev().any(|s| s.contains(n))) => {},
                TokenKind::Ident(ref n) if !matches!(lex.peek(), Ok(t) if t.kind == TokenKind::LParen)
                    && self.capture_scalar_constant(n, &mut captured) => {},
                TokenKind::Ident(ref n) if !matches!(lex.peek(), Ok(t) if t.kind == TokenKind::LParen)
                    && n != "None" && matches!(self.consts.get(n), Some(ComptimeVal::Array(_) | ComptimeVal::Struct(..))) => {
                    captured.insert(n.clone(), self.consts[n].clone());
                }
                TokenKind::Amp => {},
                ref k if Self::scalar_expression_token(k) => {},
                _ => break,
            }
        }
        // Reuse the ordinary expression capture for supported calls,
        // intrinsics and aggregate expressions. Nested projections share the
        // re-entry guard held by skip_deferred_futamura_generator.
        let mut visible = scopes.to_vec();
        visible.push(params.iter().cloned().collect());
        let mut c = HashMap::new();
        let mut f = HashSet::new();
        let mut t = HashMap::new();
        let mut v = HashSet::new();
        let mut context = false;
        if !self.capture_assignment_template_expr_inner(source, &visible, &mut c, &mut f, &mut t, &mut v, &mut context, true) { return false; }
        constants.extend(c);
        calls.extend(f);
        types.extend(t);
        value_queries.extend(v);
        *needs_decl_context |= context;
        scan.restore_cursor(end.save_cursor());
        true
    }

    // Recognize projection inputs without creating the compiler or residual.
    // Global handles and interpreter names must already be bound; ordinary
    // expressions and ownership checks still run at materialization.
    fn skip_deferred_futamura_generator(&self, name: &str, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        if self.user_at_fns.contains_key(name) || !matches!(name, "futamura_2" | "cogen_compiler" | "cogen_compile") { return false; }
        let Some(_guard) = FutamuraPreflightGuard::enter() else { return false; };
        let mut look = scan.clone();
        let mut captured = HashMap::new();
        let mut captured_calls = HashSet::new();
        let mut captured_types = HashMap::new();
        let mut captured_queries = HashSet::new();
        let mut captured_context = false;
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        if name != "futamura_2" {
            if !self.skip_deferred_futamura_value(&mut look, params, scopes, &mut captured, &mut captured_calls, &mut captured_types, &mut captured_queries, &mut captured_context)
                || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
        }
        let Ok(tok) = look.next_token() else { return false; };
        let TokenKind::Ident(interp) = tok.kind else { return false; };
        // Named generated functions have a signature and body but no ordinary
        // function declaration record. They are valid interpreters too.
        let available_body = self.function_declarations.get(&interp).is_some_and(|d| d.defined)
            || self.funcs.iter().any(|f| f.name == interp);
        if params.contains(&interp) || !available_body { return false; }
        let Some(sig) = self.fn_sigs.get(&interp) else { return false; };
        if sig.params.is_empty() { return false; }
        if name == "futamura_2" && matches!(look.peek(), Ok(t) if t.kind == TokenKind::Comma) {
            if look.next_token().is_err() { return false; }
            if !self.skip_deferred_futamura_value(&mut look, params, scopes, &mut captured, &mut captured_calls, &mut captured_types, &mut captured_queries, &mut captured_context) { return false; }
        } else if name == "cogen_compile" {
            for _ in 0..sig.params.len() {
                if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma)
                    || !self.skip_deferred_futamura_value(&mut look, params, scopes, &mut captured, &mut captured_calls, &mut captured_types, &mut captured_queries, &mut captured_context) { return false; }
            }
        }
        // The ordinary cogen_compile parser accepts a trailing comma after
        // its supplied interpreter arguments; the other two parsers do not.
        if name == "cogen_compile" && matches!(look.peek(), Ok(t) if t.kind == TokenKind::Comma) {
            if look.next_token().is_err() { return false; }
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        constants.extend(captured);
        calls.extend(captured_calls);
        types.extend(captured_types);
        value_queries.extend(captured_queries);
        *needs_decl_context |= captured_context;
        scan.restore_cursor(look.save_cursor());
        true
    }

    // A local identifier has an already fixed lexical binding. Capturing the
    // identifier rather than its inferred type lets the ordinary parser perform
    // the aggregate/type/ownership checks when the enclosing function is used.
    // A template parameter is also safe: the expander parenthesizes the
    // substituted value, which is parsed normally at materialization.
    fn skip_deferred_local_meta(&self, name: &str, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>]) -> bool {
        if self.user_at_fns.contains_key(name) || !matches!(name, "field_get" | "variant_tag") { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let Ok(t) = look.next_token() else { return false; };
        let TokenKind::Ident(local) = t.kind else { return false; };
        if !params.contains(&local) && !scopes.iter().rev().any(|s| s.contains(&local)) { return false; }
        if name == "field_get" && (!matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma)
            || !matches!(look.next_token(), Ok(t) if matches!(t.kind, TokenKind::Int(_) | TokenKind::Str(_)))) { return false; }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Special value intrinsics whose arguments contain names or aggregate
    // values instead of only ordinary scalar expressions. The restrictions
    // preserve definition-time resolution; unsupported shapes stay eager.
    fn skip_deferred_special_intrinsic(&self, name: &str, scan: &mut Lexer, params: &[String], calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, needs_decl_context: &mut bool) -> bool {
        if self.user_at_fns.contains_key(name) || !matches!(name, "variant_tag" | "field_get" | "bake_table" | "implements" | "futamura_opcodes") { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let mut captured_call = None;
        let mut captured_type = None;
        match name {
            "variant_tag" => {
                let Ok(t) = look.next_token() else { return false; };
                let TokenKind::Ident(en) = t.kind else { return false; };
                if params.contains(&en) || self.type_param_env.contains_key(&en) || !self.enums.iter().any(|e| e.name == en) { return false; }
                if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::ColonColon) { return false; }
                let Ok(t) = look.next_token() else { return false; };
                let TokenKind::Ident(v) = t.kind else { return false; };
                if !self.enums.iter().any(|e| e.name == en && e.variants.iter().any(|(n, _)| n == &v)) { return false; }
                captured_type = Some((en.clone(), Type::Enum(en)));
            }
            "field_get" => {
                let Ok(t) = look.next_token() else { return false; };
                let TokenKind::Ident(f) = t.kind else { return false; };
                if params.contains(&f) { return false; }
                let Some(sig) = self.fn_sigs.get(&f) else { return false; };
                if StdFn::resolve(None, &f).is_some() || self.macros.contains_key(&f)
                    || !self.function_declarations.get(&f).is_some_and(|d| d.defined)
                    || !sig.params.is_empty() || !matches!(sig.ret_ty, Type::Struct(_))
                    || sig.is_irq_safe || sig.is_futamura_specialized || !sig.requires.is_empty() || !sig.ensures.is_empty()
                    || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen)
                    || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen)
                    || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma)
                    || !matches!(look.next_token(), Ok(t) if matches!(t.kind, TokenKind::Str(_) | TokenKind::Int(_))) { return false; }
                captured_call = Some(f);
            }
            "bake_table" => {
                if !matches!(look.next_token(), Ok(t) if matches!(t.kind, TokenKind::Int(_)))
                    || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
                let Ok(t) = look.next_token() else { return false; };
                let TokenKind::Ident(f) = t.kind else { return false; };
                if params.contains(&f) || StdFn::resolve(None, &f).is_some() || !self.funcs.iter().any(|v| v.name == f && v.is_pure
                    && matches!(v.body.as_slice(), [SirStmt::Return(Some(e))] if Self::stable_bake_expr(e, &mut 256)))
                    || !self.function_declarations.get(&f).is_some_and(|d| d.defined) { return false; }
                captured_call = Some(f);
            }
            "futamura_opcodes" => {
                let Ok(t) = look.next_token() else { return false; };
                let f = match t.kind {
                    TokenKind::Ident(n) if !params.contains(&n) => n,
                    TokenKind::Str(n) => n,
                    _ => return false,
                };
                // Existing compiler handles are immutable; unknown handles
                // could be created later and therefore stay eager. Snapshot
                // the constant lookup that selects a handle over a function.
                let handle = match self.consts.get(&f) {
                    Some(ComptimeVal::Str(key)) => Some(key),
                    _ if self.futamura_compilers.contains_key(&f) => Some(&f),
                    _ => None,
                };
                if let Some(key) = handle {
                    if !self.futamura_compilers.contains_key(key) { return false; }
                } else {
                    if !self.fn_sigs.contains_key(&f)
                        || !self.function_declarations.get(&f).is_some_and(|d| d.defined) { return false; }
                    captured_call = Some(f);
                }
            }
            "implements" => {
                let Ok(t) = look.next_token() else { return false; };
                if !matches!(t.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr) { return false; }
                if !self.impl_blocks.iter().all(|b| b.impl_params.is_empty())
                    || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma)
                    || !matches!(look.next_token(), Ok(t) if matches!(t.kind, TokenKind::Ident(ref n) if !params.contains(n))) { return false; }
            }
            _ => unreachable!(),
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        if let Some(f) = captured_call { calls.insert(f); }
        if let Some((n, ty)) = captured_type { types.insert(n, ty); }
        if matches!(name, "implements" | "futamura_opcodes") { *needs_decl_context = true; }
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Expression-template parameters are parenthesized at expansion, hence a
    // bare parameter in a type query is always parsed as a value. Other
    // arguments may use locals, scalar constants, builtin keywords, scalar
    // literals or unambiguous width types. Capture both values and whether a
    // name resolved as a value rather than a type.
    fn skip_template_type_query(&self, name: &str, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>], types: &mut HashMap<String, Type>, constants: &mut HashMap<String, ComptimeVal>, value_queries: &mut HashSet<String>) -> bool {
        if self.user_at_fns.contains_key(name) { return false; }
        let arity = match name {
            "type_name" | "size_of" | "bit_size_of" | "align_of" | "min_val" | "max_val" | "array_len"
            | "is_int" | "is_signed" | "is_unsigned" | "is_float" | "is_bool" | "is_str"
            | "is_array" | "is_slice" | "is_struct" | "is_enum" | "is_linear" => 1,
            "type_eq" => 2,
            _ => return false,
        };
        let mut look = scan.clone();
        let mut captured_types = HashMap::new();
        let mut captured_constants = HashMap::new();
        let mut captured_value_queries = HashSet::new();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        for index in 0..arity {
            if index > 0 && !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
            if matches!(look.peek(), Ok(t) if matches!(t.kind, TokenKind::Intrinsic(_))) {
                let mut trial = look.clone();
                let mut trial_types = captured_types.clone();
                if self.skip_deferred_type(&mut trial, &mut trial_types, 0) && !params.iter().any(|p| trial_types.contains_key(p)) {
                    look = trial;
                    captured_types = trial_types;
                    continue;
                }
            }
            let mut parens = 0;
            while matches!(look.peek(), Ok(t) if t.kind == TokenKind::LParen) {
                if parens == 64 || look.next_token().is_err() { return false; }
                parens += 1;
            }
            let mut prefixes = 0;
            while matches!(look.peek(), Ok(t) if matches!(t.kind, TokenKind::Minus | TokenKind::Not | TokenKind::Tilde)) {
                if prefixes == 64 || look.next_token().is_err() { return false; }
                prefixes += 1;
            }
            match look.next_token() {
                Ok(t) if parens == 0 && prefixes == 0 && matches!(t.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::TyVoid) => {},
                Ok(t) if matches!(t.kind, TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False) => {},
                Ok(t) if matches!(&t.kind, TokenKind::Ident(n) if params.contains(n) || scopes.iter().rev().any(|scope| scope.contains(n))) => {},
                Ok(t) if matches!(&t.kind, TokenKind::Ident(n) if (parens > 0 || prefixes > 0) && self.capture_scalar_constant(n, &mut captured_constants)) => {},
                Ok(t) if parens == 0 && prefixes == 0 && matches!(&t.kind, TokenKind::Ident(n) if self.capture_local_width_type(n, &mut captured_types)) => {},
                Ok(t) if parens == 0 && prefixes == 0 && matches!(&t.kind, TokenKind::Ident(n)
                    if !self.struct_names.contains(n) && !self.enums.iter().any(|e| e.name == *n)
                    && !self.devices.iter().any(|d| d.name == *n) && !self.type_param_env.contains_key(n)
                    && crate::std_catalog::find_module_defining_type(n).is_none()
                    && !matches!(Type::parse_zig_width_type(n), Ok(Some(_)))
                    && self.capture_scalar_constant(n, &mut captured_constants)) => {
                        if let TokenKind::Ident(n) = t.kind { captured_value_queries.insert(n); }
                    }
                _ => return false,
            }
            for _ in 0..parens {
                if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
            }
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        types.extend(captured_types);
        constants.extend(captured_constants);
        value_queries.extend(captured_value_queries);
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Accept richer scalar expressions only when the first token is known to
    // be a value. For a bare global, preserve that value-versus-type decision
    // against later shadowing. Capture bindings and calls without evaluating.
    fn skip_scalar_expression_type_query(&self, name: &str, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        if self.user_at_fns.contains_key(name) { return false; }
        let arity = match name {
            "type_name" | "size_of" | "bit_size_of" | "align_of" | "min_val" | "max_val" | "array_len"
            | "is_int" | "is_signed" | "is_unsigned" | "is_float" | "is_bool" | "is_str"
            | "is_array" | "is_slice" | "is_struct" | "is_enum" | "is_linear" => 1,
            "type_eq" => 2,
            _ => return false,
        };
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let mut captured_constants = HashMap::new();
        let mut captured_calls = HashSet::new();
        let mut captured_types = HashMap::new();
        let mut captured_value_queries = HashSet::new();
        let mut captured_context = false;
        for index in 0..arity {
            if index > 0 && !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
            let Ok(first) = look.peek().cloned() else { return false; };
            if matches!(first.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::TyVoid) {
                if look.next_token().is_err() { return false; }
                continue;
            }
            let unambiguous = match &first.kind {
                TokenKind::LParen | TokenKind::Minus | TokenKind::Not | TokenKind::Tilde
                | TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False => true,
                TokenKind::Intrinsic(n) => self.scalar_type_query_value_intrinsic_arity(n).is_some()
                    || matches!(n.as_str(), "futamura_2" | "cogen_compiler" | "cogen_compile"),
                TokenKind::Ident(n) if params.contains(n) || scopes.iter().rev().any(|scope| scope.contains(n)) => true,
                TokenKind::Ident(n) if !self.struct_names.contains(n) && !self.enums.iter().any(|e| e.name == *n)
                    && !self.devices.iter().any(|d| d.name == *n) && !self.type_param_env.contains_key(n)
                    && crate::std_catalog::find_module_defining_type(n).is_none()
                    && !matches!(Type::parse_zig_width_type(n), Ok(Some(_)))
                    && self.capture_scalar_constant(n, &mut captured_constants) => {
                        captured_value_queries.insert(n.clone());
                        true
                    }
                _ => false,
            };
            if !unambiguous { return false; }
            let Some(mut end) = crate::lazy_syntax::expression_end(look.clone()) else { return false; };
            let Ok(boundary) = end.peek().cloned() else { return false; };
            if !matches!(boundary.kind, TokenKind::Comma | TokenKind::RParen) { return false; }
            let expr = end.source_slice(first.span.start, boundary.span.start);
            if !self.capture_type_query_value_expr(expr, params, scopes, &mut captured_constants, &mut captured_calls, &mut captured_types, &mut captured_value_queries, &mut captured_context) { return false; }
            look = end;
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        constants.extend(captured_constants);
        calls.extend(captured_calls);
        types.extend(captured_types);
        value_queries.extend(captured_value_queries);
        *needs_decl_context |= captured_context;
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Restricted builtin value intrinsics. Generated DSL declarations use the
    // same binding and hygiene safeguards as ordinary deferred expressions.
    // Declaration queries and file access retain the deferred-context policy.
    fn scalar_type_query_value_intrinsic_arity(&self, name: &str) -> Option<(usize, usize)> {
        if self.user_at_fns.contains_key(name) { return None; }
        match name {
            "regex_match" | "regex_find" | "perfect_hash" | "ascii_class" | "utf8_seq_len" | "bitset_set" | "bitset_clear" | "bitset_has" | "bitset_next"
            | "align_up" | "align_down" | "is_power_of_two" | "zigzag_encode" | "zigzag_decode" | "uleb128_len"
            | "x86_rex" | "x86_modrm" | "x86_sib" | "x86_rel32" | "arm64_add_imm" | "rv64_itype"
            | "pack_u16_le" | "pack_u32_le" | "pack_u64_le" | "hash_combine" if self.is_deferred_scalar_intrinsic(name) => Self::deferred_scalar_intrinsic_parameters(name),
            "interval_lo" | "interval_hi" => Some((1, 1)),
            "abs" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse" | "likely" | "unlikely"
            | "min" | "max" | "rotl" | "rotr" | "sat_add" | "sat_sub" | "wrap_add" | "wrap_sub" | "wrap_mul"
            | "overflow_add" | "overflow_sub" | "overflow_mul" | "div_trunc" | "div_floor" | "div_exact" | "mod_floor"
            | "sqrt" | "fma" | "clamp" | "select" | "fast_math" | "ulp_bound" | "black_box"
            | "target_os" | "target_arch" | "target_abi" | "target_endian" | "target_exe_format"
            | "pointer_width" | "simd_width_bits" | "cache_line_bytes" | "page_size_bytes"
            | "cpu_model" | "is_native" | "opt_tier" | "compiler_version" | "version_major"
            | "version_minor" | "version_patch" | "file" | "line" | "column" | "fn_name" | "is_comptime" | "cpu_has" | "futamura_3"
            | "comptime_hash" | "comptime_crc32" | "comptime_sha256_u64" | "comptime_hex"
            | "comptime_upper" | "comptime_lower" | "comptime_trim" | "comptime_wyhash" | "comptime_concat"
            | "comptime_split_count" | "comptime_starts_with" | "comptime_ends_with" | "comptime_find" | "comptime_split_at"
            | "char_code" | "magic_div_mul" | "magic_div_shift" | "magic_div_add" | "mul_hi64" | "umul_hi64" | "semver_pack" | "splat" | "static_str_map"
            | "has_fn" | "has_const" | "has_type" | "option_or" | "comptime_eval" | "comptime_assert" | "compile_error" | "embed_str" | "embed_bytes" => {
                Self::deferred_scalar_intrinsic_parameters(name)
            }
            _ => None,
        }
    }

    // A leaf template cannot re-enter the graph scanner through another user
    // template. Its builtin queries/casts are checked separately by capture.
    fn is_type_query_leaf_template(&self, name: &str) -> bool {
        let Some(UserAtFnDef::Template { params, body_src, is_expr: true }) = self.user_at_fns.get(name) else { return false; };
        if body_src.len() > 8192 { return false; }
        let mut lexer = Lexer::new(body_src);
        for _ in 0..1024 {
            let Ok(t) = lexer.next_token() else { return false; };
            match t.kind {
                TokenKind::Eof => return true,
                TokenKind::Intrinsic(ref n) if self.skip_template_reflection(n, &mut lexer, params, &mut HashMap::new()) => {},
                TokenKind::Intrinsic(ref n) if self.scalar_type_query_value_intrinsic_arity(n).is_none() => {
                    if self.user_at_fns.contains_key(n) || !matches!(n.as_str(),
                        "type_name" | "size_of" | "bit_size_of" | "align_of" | "min_val" | "max_val" | "array_len"
                        | "is_int" | "is_signed" | "is_unsigned" | "is_float" | "is_bool" | "is_str"
                        | "is_array" | "is_slice" | "is_struct" | "is_enum" | "is_linear" | "type_eq"
                        | "int_cast" | "float_cast" | "truncate" | "bit_cast") { return false; }
                }
                _ => {}
            }
        }
        false
    }

    // Only builtin values and non-recursive leaf templates may re-enter the
    // richer scanner, which uses an independent template-capture stack.
    fn type_query_arguments_are_reentry_safe(&self, mut lexer: Lexer) -> bool {
        if !matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let mut depth = 1usize;
        for _ in 0..1024 {
            let Ok(t) = lexer.next_token() else { return false; };
            match t.kind {
                TokenKind::Eof => return false,
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 { return true; }
                }
                TokenKind::Intrinsic(ref n) if self.skip_template_reflection(n, &mut lexer, &[], &mut HashMap::new()) => {},
                TokenKind::Intrinsic(ref n) if self.scalar_type_query_value_intrinsic_arity(n).is_none()
                    && !self.is_type_query_leaf_template(n) => return false,
                _ => {}
            }
        }
        false
    }

    // Preflight the template graph before capture. Re-entry through a nested
    // query is limited to leaf templates, because the query scanner has an
    // independent capture stack and otherwise could miss a cycle.
    fn preflight_type_query_template(&self, name: &str, scopes: &[HashSet<String>], stack: &mut Vec<String>, budget: &mut usize) -> Option<()> {
        if stack.len() >= 16 || stack.iter().any(|n| n == name) { return None; }
        let UserAtFnDef::Template { params, body_src, is_expr: true } = self.user_at_fns.get(name)? else { return None; };
        if body_src.len() > 8192 { return None; }
        stack.push(name.to_owned());
        let result = (|| {
            let mut lexer = Lexer::new(body_src);
            for _ in 0..1024 {
                *budget = budget.checked_sub(1)?;
                match lexer.next_token().ok()?.kind {
                    TokenKind::Eof => return Some(()),
                    TokenKind::Intrinsic(ref n) if self.scalar_type_query_value_intrinsic_arity(n).is_none() => {
                        let mut types = HashMap::new();
                        let mut constants = HashMap::new();
                        let mut values = HashSet::new();
                        let mut calls = HashSet::new();
                        let mut context = false;
                        if !self.skip_deferred_futamura_generator(n, &mut lexer, params, scopes, &mut constants, &mut calls, &mut types, &mut values, &mut context)
                            && !self.skip_template_literal_dsl(n, &mut lexer, params, scopes, &mut constants, &mut calls)
                            && !self.skip_template_reflection(n, &mut lexer, params, &mut types)
                            && !self.skip_template_type_query(n, &mut lexer, params, scopes, &mut types, &mut constants, &mut values)
                            && !self.skip_template_cast_prefix(n, &mut lexer, params, &mut types)
                            && !(self.type_query_arguments_are_reentry_safe(lexer.clone())
                                && self.skip_scalar_expression_type_query(n, &mut lexer, params, scopes, &mut constants, &mut calls, &mut types, &mut values, &mut context)) {
                            self.preflight_type_query_template(n, scopes, stack, budget)?;
                        }
                    }
                    _ => {}
                }
            }
            None
        })();
        stack.pop();
        result
    }

    fn capture_type_query_value_expr(&self, source: &str, params: &[String], scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        if source.len() > 8192 { return false; }
        let Some(mut syntax) = crate::lazy_syntax::expression_end(Lexer::new(source)) else { return false; };
        if !matches!(syntax.peek(), Ok(t) if t.kind == TokenKind::Eof) { return false; }
        let mut lexer = Lexer::new(source);
        for _ in 0..1024 {
            let Ok(token) = lexer.next_token() else { return false; };
            match token.kind {
                TokenKind::Eof => return true,
                TokenKind::Intrinsic(ref n) if self.skip_deferred_futamura_generator(n, &mut lexer, params, scopes, constants, calls, types, value_queries, needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_template_literal_dsl(n, &mut lexer, params, scopes, constants, calls) => {},
                TokenKind::Intrinsic(ref n) if self.skip_template_reflection(n, &mut lexer, params, types) => {},
                TokenKind::Intrinsic(ref n) => {
                    if let Some(arity) = self.scalar_type_query_value_intrinsic_arity(n) {
                        if !Self::scalar_intrinsic_arity(n, lexer.clone(), arity) { return false; }
                        if matches!(n.as_str(), "has_fn" | "has_const" | "has_type" | "option_or") { *needs_decl_context = true; }
                    } else {
                        if self.preflight_type_query_template(n, scopes, &mut Vec::new(), &mut 4096).is_none() { return false; }
                        let Some((arity, inner_constants, inner_calls, inner_types, inner_values, inner_context)) = self.capture_user_template(n, scopes) else { return false; };
                        if !Self::scalar_intrinsic_arity(n, lexer.clone(), (arity, arity)) { return false; }
                        constants.extend(inner_constants);
                        calls.extend(inner_calls);
                        types.extend(inner_types);
                        value_queries.extend(inner_values);
                        *needs_decl_context |= inner_context;
                    }
                }
                TokenKind::Ident(ref n) if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::LParen) => {
                    if params.contains(n) || !self.is_deferred_scalar_call(n) { return false; }
                    calls.insert(n.clone());
                }
                TokenKind::Ident(ref n) if params.contains(n) || scopes.iter().rev().any(|scope| scope.contains(n)) => {},
                TokenKind::Ident(ref n) if self.capture_scalar_constant(n, constants) => {},
                TokenKind::Amp | TokenKind::Comma => {},
                ref kind if Self::scalar_expression_token(kind) => {},
                _ => return false,
            }
        }
        false
    }

    // Capture keyword and unambiguous width destination types. Template
    // parameters cannot be used as types because their substitution is textual.
    fn skip_template_cast_prefix(&self, name: &str, scan: &mut Lexer, params: &[String], types: &mut HashMap<String, Type>) -> bool {
        if self.user_at_fns.contains_key(name) || !matches!(name, "int_cast" | "float_cast" | "truncate" | "bit_cast") { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let mut captured_types = HashMap::new();
        match look.next_token() {
            Ok(t) if matches!(t.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::TyVoid) => {},
            Ok(t) if matches!(&t.kind, TokenKind::Ident(n) if !params.contains(n) && self.capture_local_width_type(n, &mut captured_types)) => {},
            _ => return false,
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
        let Some(mut end) = crate::lazy_syntax::expression_end(look.clone()) else { return false; };
        if !matches!(end.peek(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        types.extend(captured_types);
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Syntax-only bounded computed types. Never evaluates user code or loads
    // types: only already-known bindings and literal scalar expressions are
    // accepted. On any uncertainty the normal eager parser remains in charge.
    fn skip_deferred_literal_expr(scan: &mut Lexer) -> bool {
        let mut tokens = scan.clone();
        let Some(mut end) = crate::lazy_syntax::expression_end(scan.clone()) else { return false; };
        let Ok(boundary) = end.peek().cloned() else { return false; };
        if !matches!(boundary.kind, TokenKind::Comma | TokenKind::RParen | TokenKind::RBracket) { return false; }
        for _ in 0..128 {
            let Ok(t) = tokens.next_token() else { return false; };
            if t.span.start >= boundary.span.start { *scan = end; return true; }
            if !Self::scalar_expression_token(&t.kind) && t.kind != TokenKind::Amp { return false; }
        }
        false
    }

    fn skip_deferred_type(&self, scan: &mut Lexer, types: &mut HashMap<String, Type>, depth: usize) -> bool {
        if depth >= 16 { return false; }
        let Ok(tok) = scan.next_token() else { return false; };
        match tok.kind {
            TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::TyVoid | TokenKind::TyOwnedBuf => true,
            TokenKind::Ident(n) => {
                if self.capture_local_width_type(&n, types) { return true; }
                if self.type_param_env.contains_key(&n) || crate::std_catalog::find_module_defining_type(&n).is_some() { return false; }
                let ty = if self.structs.iter().any(|s| s.name == n) { Type::Struct(n.clone()) }
                    else if self.enums.iter().any(|e| e.name == n) { Type::Enum(n.clone()) }
                    else { return false; };
                types.insert(n, ty);
                true
            }
            TokenKind::Amp => {
                let mutable = matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Mut);
                if mutable && scan.next_token().is_err() { return false; }
                let slice = matches!(scan.peek(), Ok(t) if t.kind == TokenKind::LBracket);
                if !slice && mutable { return false; }
                if slice && scan.next_token().is_err() { return false; }
                let Ok(t) = scan.next_token() else { return false; };
                let scalar = match t.kind {
                    TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool => true,
                    TokenKind::Ident(n) => self.capture_local_width_type(&n, types),
                    _ => false,
                };
                scalar && (!slice || matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RBracket))
            }
            TokenKind::LBracket => {
                self.skip_deferred_type(scan, types, depth + 1)
                    && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Semi)
                    && matches!(scan.next_token(), Ok(t) if matches!(t.kind, TokenKind::Int(_)))
                    && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RBracket)
            }
            TokenKind::Intrinsic(n) if !self.user_at_fns.contains_key(&n) => {
                if !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
                let ok = match n.as_str() {
                    "UnsignedInt" | "SignedInt" | "TypeOf" => Self::skip_deferred_literal_expr(scan),
                    "IntFitting" => Self::skip_deferred_literal_expr(scan)
                        && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Comma)
                        && Self::skip_deferred_literal_expr(scan),
                    "ElemType" => self.skip_deferred_type(scan, types, depth + 1),
                    "FieldType" => self.skip_deferred_type(scan, types, depth + 1)
                        && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Comma)
                        && matches!(scan.next_token(), Ok(t) if matches!(t.kind, TokenKind::Str(_))),
                    "SelectType" => Self::skip_deferred_literal_expr(scan)
                        && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Comma)
                        && self.skip_deferred_type(scan, types, depth + 1)
                        && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Comma)
                        && self.skip_deferred_type(scan, types, depth + 1),
                    _ => false,
                };
                ok && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RParen)
            }
            _ => false,
        }
    }

    // Recognize simple types and values while preserving whether each bare
    // global was resolved as a value rather than a type at definition time.
    fn skip_simple_type_query(&self, name: &str, scan: &mut Lexer, scopes: &[HashSet<String>], types: &mut HashMap<String, Type>, constants: &mut HashMap<String, ComptimeVal>, value_queries: &mut HashSet<String>) -> bool {
        let expression_only = matches!(name, "interval_lo" | "interval_hi");
        let arity = match name {
            "type_name" | "size_of" | "bit_size_of" | "align_of" | "min_val" | "max_val" | "array_len"
            | "is_int" | "is_signed" | "is_unsigned" | "is_float" | "is_bool" | "is_str"
            | "is_array" | "is_slice" | "is_struct" | "is_enum" | "is_linear"
            | "interval_lo" | "interval_hi" => 1,
            "type_eq" => 2,
            _ => return false,
        };
        let mut look = scan.clone();
        let mut captured_types = HashMap::new();
        let mut captured_constants = HashMap::new();
        let mut captured_value_queries = HashSet::new();
        if look.next_token().ok().map(|t| t.kind) != Some(TokenKind::LParen) { return false; }
        for index in 0..arity {
            if index > 0 && look.next_token().ok().map(|t| t.kind) != Some(TokenKind::Comma) { return false; }
            if matches!(look.peek(), Ok(t) if matches!(t.kind, TokenKind::Intrinsic(_))) {
                let mut trial = look.clone();
                let mut trial_types = captured_types.clone();
                if self.skip_deferred_type(&mut trial, &mut trial_types, 0) {
                    look = trial;
                    captured_types = trial_types;
                    continue;
                }
            }
            let mut parens = 0;
            while matches!(look.peek(), Ok(t) if t.kind == TokenKind::LParen) {
                if parens == 64 { return false; }
                if look.next_token().is_err() { return false; }
                parens += 1;
            }
            let mut prefixes = 0;
            while matches!(look.peek(), Ok(t) if matches!(t.kind, TokenKind::Minus | TokenKind::Not | TokenKind::Tilde)) {
                if prefixes == 64 { return false; }
                if look.next_token().is_err() { return false; }
                prefixes += 1;
            }
            match look.next_token().ok().map(|t| t.kind) {
                Some(TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::TyVoid) if !expression_only && parens == 0 && prefixes == 0 => {},
                Some(TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False) => {},
                Some(TokenKind::Ident(ref n)) if scopes.iter().rev().any(|scope| scope.contains(n)) => {},
                Some(TokenKind::Ident(ref n)) if (expression_only || parens > 0 || prefixes > 0) && self.capture_scalar_constant(n, &mut captured_constants) => {},
                Some(TokenKind::Ident(ref n)) if !expression_only && parens == 0 && prefixes == 0 && self.capture_local_width_type(n, &mut captured_types) => {},
                Some(TokenKind::Ident(ref n)) if !expression_only && parens == 0 && prefixes == 0
                    && !self.struct_names.contains(n) && !self.enums.iter().any(|e| e.name == *n)
                    && !self.devices.iter().any(|d| d.name == *n) && !self.type_param_env.contains_key(n)
                    && crate::std_catalog::find_module_defining_type(n).is_none()
                    && !matches!(Type::parse_zig_width_type(n), Ok(Some(_)))
                    && self.capture_scalar_constant(n, &mut captured_constants) => { captured_value_queries.insert(n.clone()); },
                _ => return false,
            }
            for _ in 0..parens {
                if look.next_token().ok().map(|t| t.kind) != Some(TokenKind::RParen) { return false; }
            }
        }
        if look.next_token().ok().map(|t| t.kind) != Some(TokenKind::RParen) { return false; }
        types.extend(captured_types);
        constants.extend(captured_constants);
        value_queries.extend(captured_value_queries);
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Consume the opening parenthesis, simple type and comma of a cast;
    // its expression argument is still scanned normally for bindings/calls.
    fn skip_scalar_cast_prefix(&self, name: &str, scan: &mut Lexer, types: &mut HashMap<String, Type>) -> bool {
        if !matches!(name, "int_cast" | "float_cast" | "truncate" | "bit_cast") { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let mut captured = HashMap::new();
        if !self.skip_deferred_type(&mut look, &mut captured, 0) { return false; }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
        let Some(mut end) = crate::lazy_syntax::expression_end(look.clone()) else { return false; };
        if !matches!(end.peek(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        types.extend(captured);
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Validate a format interpolation without evaluating it. Only expressions
    // with ordinary scalar bindings and direct known calls are supported; any
    // richer form falls back to the ordinary frontend.
    fn capture_format_expr(&self, source: &str, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>) -> bool {
        if source.len() > 8192 { return false; }
        let mut syntax = match crate::lazy_syntax::expression_end(Lexer::new(source)) { Some(s) => s, None => return false };
        if !matches!(syntax.peek(), Ok(t) if t.kind == TokenKind::Eof) { return false; }
        let mut lexer = Lexer::new(source);
        for _ in 0..1024 {
            let token = match lexer.next_token() { Ok(t) => t, Err(_) => return false };
            match token.kind {
                TokenKind::Eof => return true,
                TokenKind::Ident(ref n) if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::LParen) => {
                    if !self.is_deferred_scalar_call(n) { return false; }
                    calls.insert(n.clone());
                }
                TokenKind::Ident(ref n) if scopes.iter().rev().any(|scope| scope.contains(n)) => {},
                TokenKind::Ident(ref n) if self.capture_scalar_constant(n, constants) => {},
                TokenKind::Amp | TokenKind::Comma => {},
                ref kind if Self::scalar_expression_token(kind) => {},
                _ => return false,
            }
        }
        false
    }

    // Literal and captured-constant DSL inputs avoid generated helper code.
    // Supported format interpolations have their bindings captured separately.
    fn skip_literal_dsl(&self, name: &str, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>) -> bool {
        let (min, max) = match name {
            "regex_match" | "regex_find" => (2, 2),
            "perfect_hash" => (1, 512),
            "fmt" | "print_fmt" | "println_fmt" => (1, 1),
            _ => return false,
        };
        if self.user_at_fns.contains_key(name) { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let mut count = 0;
        let mut captured = HashMap::new();
        let mut captured_calls = HashSet::new();
        loop {
            let text = match look.next_token() {
                Ok(t) => match t.kind {
                    TokenKind::Str(s) => s,
                    TokenKind::Ident(n) if !scopes.iter().rev().any(|scope| scope.contains(&n)) => {
                        if !self.capture_scalar_constant(&n, &mut captured) { return false; }
                        match captured.get(&n) { Some(ComptimeVal::Str(s)) => s.clone(), _ => return false }
                    }
                    _ => return false,
                },
                Err(_) => return false,
            };
            if matches!(name, "fmt" | "print_fmt" | "println_fmt") {
                let pieces = match crate::comptime_mega::parse_fmt_template(&text) { Ok(p) => p, Err(_) => return false };
                for piece in pieces {
                    if let crate::comptime_mega::FmtPiece::Expr(src) = piece {
                        if !self.capture_format_expr(&src, scopes, &mut captured, &mut captured_calls) { return false; }
                    }
                }
            }
            count += 1;
            if count > max { return false; }
            match look.next_token() {
                Ok(t) if t.kind == TokenKind::RParen => break,
                Ok(t) if t.kind == TokenKind::Comma => {},
                _ => return false,
            }
        }
        if count < min { return false; }
        constants.extend(captured);
        calls.extend(captured_calls);
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Parameters are textually substituted before parsing and must not be
    // mistaken for existing string constants. Format interpolations, however,
    // are inside string tokens and resolve in the caller's actual scope.
    fn skip_template_literal_dsl(&self, name: &str, scan: &mut Lexer, params: &[String], scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>) -> bool {
        if !matches!(name, "fmt" | "print_fmt" | "println_fmt" | "regex_match" | "regex_find" | "perfect_hash") { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        for _ in 0..1024 {
            match look.next_token() {
                Ok(t) if t.kind == TokenKind::RParen => return self.skip_literal_dsl(name, scan, scopes, constants, calls),
                Ok(t) if matches!(t.kind, TokenKind::Ident(ref n) if params.contains(n)) => return false,
                Ok(t) if matches!(t.kind, TokenKind::Ident(_) | TokenKind::Str(_) | TokenKind::Comma) => {},
                _ => return false,
            }
        }
        false
    }

    // Reflection arguments are names, not value expressions. Restrict this
    // path to already-existing definitions and literal selector arguments, so
    // later declarations cannot change resolution.
    fn skip_simple_reflection(&self, name: &str, scan: &mut Lexer, types: &mut HashMap<String, Type>) -> bool {
        if self.user_at_fns.contains_key(name) { return false; }
        let variant_query = matches!(name, "variant_name_at" | "variant_arity");
        let function_query = matches!(name, "max_stack_bytes" | "is_irq_safe" | "code_size_of" | "is_leaf_fn"
            | "is_zero_alloc" | "is_pure_fn" | "is_branchless" | "fn_arity" | "call_depth" | "bta_state_vars" | "is_futamura_specialized");
        let struct_query = matches!(name, "field_count" | "has_field" | "field_offset" | "field_name" | "field_type_name");
        let enum_query = matches!(name, "enum_count" | "has_variant" | "enum_name");
        if !function_query && !struct_query && !enum_query && !variant_query { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let target = match look.next_token() {
            Ok(t) => match t.kind {
                TokenKind::Ident(n) => n,
                TokenKind::Str(n) if matches!(name, "max_stack_bytes" | "is_irq_safe" | "bta_state_vars" | "is_futamura_specialized") => n,
                _ => return false,
            },
            Err(_) => return false,
        };
        if function_query && !self.funcs.iter().any(|f| f.name == target)
            && !self.deferred_scalar_functions.contains_key(&target) { return false; }
        // For a defined function, its specialization status is fixed. Unknown
        // names remain eager: a later projected function could change the answer.
        if name == "is_futamura_specialized" && !self.fn_sigs.contains_key(&target) { return false; }
        if struct_query && !self.structs.iter().any(|s| s.name == target) { return false; }
        if enum_query && !self.enums.iter().any(|e| e.name == target) { return false; }
        // ADT and enum definitions must already exist. Avoid ambiguous type
        // names: parse_type resolves generic bindings and catalog types first.
        if variant_query && (!self.enums.iter().any(|e| e.name == target) && !self.adts.contains_key(&target)
            || self.type_param_env.contains_key(&target) || crate::std_catalog::find_module_defining_type(&target).is_some()) { return false; }
        if variant_query || matches!(name, "has_field" | "field_offset" | "field_name" | "field_type_name" | "has_variant" | "enum_name") {
            if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
            // Literal-only selector expressions have no environment bindings
            // or generated declarations. Validate their complete syntax before
            // deferring; unknown names and nested calls retain the eager path.
            let mut tokens = look.clone();
            let Some(mut end) = crate::lazy_syntax::expression_end(look.clone()) else { return false; };
            let Ok(boundary) = end.peek().cloned() else { return false; };
            if boundary.kind != TokenKind::RParen { return false; }
            let mut budget = 128usize;
            loop {
                if budget == 0 { return false; }
                budget -= 1;
                let Ok(tok) = tokens.next_token() else { return false; };
                if tok.span.start >= boundary.span.start { break; }
                if !Self::scalar_expression_token(&tok.kind) && tok.kind != TokenKind::Amp { return false; }
            }
            look = end;
        }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        if variant_query {
            let ty = if self.structs.iter().any(|s| s.name == target) { Type::Struct(target.clone()) } else { Type::Enum(target.clone()) };
            types.insert(target, ty);
        }
        scan.restore_cursor(look.save_cursor());
        true
    }

    // An expression template substitutes parameters textually, including in
    // name positions. Do not resolve a parameter to an unrelated declaration
    // with the same spelling at the template's call site.
    fn skip_template_reflection(&self, name: &str, scan: &mut Lexer, params: &[String], types: &mut HashMap<String, Type>) -> bool {
        if self.user_at_fns.contains_key(name) { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let Ok(target) = look.next_token() else { return false; };
        if matches!(&target.kind, TokenKind::Ident(n) if params.contains(n)) { return false; }
        self.skip_simple_reflection(name, scan, types)
    }

    // Conservatively recognize bounded statement templates, including nested
    // calls. Speculative expansion uses fresh names and never changes the real
    // hygiene counter; recursion and total scanning work are bounded.
    fn skip_assignment_user_template(&self, name: &str, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        let mut state = StatementTemplateScan { stack: Vec::new(), budget: 4096, statements: 0, synthetic_names: HashSet::new(), next_synthetic: 0 };
        self.skip_statement_template_inner(name, scan, scopes, constants, calls, types, value_queries, needs_decl_context, &mut state)
    }

    fn skip_statement_template_inner(&self, name: &str, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool, state: &mut StatementTemplateScan) -> bool {
        if state.stack.len() >= 16 || state.stack.iter().any(|n| n == name) { return false; }
        state.stack.push(name.to_owned());
        let result = self.skip_statement_template_body(name, scan, scopes, constants, calls, types, value_queries, needs_decl_context, state);
        state.stack.pop();
        result
    }

    fn skip_statement_template_body(&self, name: &str, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool, state: &mut StatementTemplateScan) -> bool {
        let Some(UserAtFnDef::Template { params, body_src, is_expr: false }) = self.user_at_fns.get(name) else { return false; };
        if body_src.len() > 8192 || params.len() > 128 { return false; }
        let mut call = scan.clone();
        if !matches!(call.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let mut args = Vec::new();
        let mut budget = 1024usize;
        while !matches!(call.peek(), Ok(t) if t.kind == TokenKind::RParen) {
            let mut pieces = Vec::new();
            let mut depth = 0usize;
            loop {
                let Ok(next) = call.peek() else { return false; };
                if next.kind == TokenKind::Eof { return false; }
                if depth == 0 && matches!(next.kind, TokenKind::Comma | TokenKind::RParen) { break; }
                let Some(remaining) = budget.checked_sub(1) else { return false; };
                budget = remaining;
                let Some(remaining) = state.budget.checked_sub(1) else { return false; };
                state.budget = remaining;
                let Ok(token) = call.next_token() else { return false; };
                match token.kind {
                    TokenKind::LParen => depth += 1,
                    TokenKind::RParen if depth > 0 => depth -= 1,
                    TokenKind::LBrace | TokenKind::RBrace | TokenKind::LBracket | TokenKind::RBracket => return false,
                    _ => {},
                }
                pieces.push(Self::token_to_source(&token.kind));
            }
            if pieces.is_empty() { return false; }
            args.push(pieces.join(" "));
            if matches!(call.peek(), Ok(t) if t.kind == TokenKind::Comma) { if call.next_token().is_err() { return false; } }
            else { break; }
        }
        if args.len() != params.len() || !matches!(call.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        let Ok(boundary) = call.peek() else { return false; };
        if !boundary.had_newline && !matches!(boundary.kind, TokenKind::Semi | TokenKind::RBrace) { return false; }
        let mut body = Lexer::new(body_src);
        let mut raw = Vec::new();
        let mut closed = false;
        for _ in 0..1024 {
            let Some(remaining) = state.budget.checked_sub(1) else { return false; };
            state.budget = remaining;
            let Ok(token) = body.next_token() else { return false; };
            if token.kind == TokenKind::Eof { closed = true; break; }
            raw.push(token);
        }
        if !closed { return false; }
        let mut renamed = HashMap::new();
        for (i, tok) in raw.iter().enumerate() {
            if tok.kind != TokenKind::Let { continue; }
            let mut index = i + 1;
            if raw.get(index).is_some_and(|t| t.kind == TokenKind::Mut) { index += 1; }
            let Some(Token { kind: TokenKind::Ident(n), .. }) = raw.get(index) else { return false; };
            if params.contains(n) || renamed.contains_key(n) { return false; }
            // Imported or generated declarations can exist outside the
            // current lexer source. Do not let a speculative local accidentally
            // resolve to one of those declarations before its initializer.
            let mut synthetic = None;
            for _ in 0..4096 {
                let candidate = format!("__hyg_lazy_local_{}", state.next_synthetic);
                state.next_synthetic += 1;
                if !self.consts.contains_key(&candidate) && !self.fn_sigs.contains_key(&candidate)
                    && !self.macros.contains_key(&candidate) && !self.generic_fns.contains_key(&candidate)
                    && !self.struct_names.contains(&candidate) && !self.type_param_env.contains_key(&candidate)
                    && !self.enums.iter().any(|e| e.name == candidate) && !self.devices.iter().any(|d| d.name == candidate)
                    && !scopes.iter().any(|s| s.contains(&candidate)) {
                    synthetic = Some(candidate);
                    break;
                }
            }
            let Some(synthetic) = synthetic else { return false; };
            state.synthetic_names.insert(synthetic.clone());
            renamed.insert(n.clone(), synthetic);
        }
        if !renamed.is_empty() {
            // Real hygiene names depend on expansion order. Avoid observing or
            // colliding with them; our synthetic names only exist in this scan.
            if self.lexer.source_slice(0, u32::MAX).contains("__hyg_")
                || scopes.iter().any(|s| s.iter().any(|n| n.starts_with("__hyg_") && !state.synthetic_names.contains(n)))
                || self.user_at_fns.values().any(|f| match f {
                    UserAtFnDef::Template { body_src, .. } | UserAtFnDef::Typed { body_src, .. } => body_src.contains("__hyg_"),
                })
                || self.macros.values().any(|m| m.body_src.contains("__hyg_")) { return false; }
        }
        let mut pieces = Vec::new();
        let mut expanded_bytes = 0usize;
        for token in raw {
            if token.had_newline { pieces.push("\n".to_owned()); }
            let piece = match token.kind {
                TokenKind::Ident(ref n) if params.contains(n) => args[params.iter().position(|p| p == n).unwrap()].clone(),
                TokenKind::Ident(ref n) if renamed.contains_key(n) => renamed[n].clone(),
                other => Self::token_to_source(&other),
            };
            expanded_bytes = match expanded_bytes.checked_add(piece.len() + 2) { Some(n) if n <= 32768 => n, _ => return false };
            pieces.push(piece);
        }
        let expanded = pieces.join(" ");
        let Some(mut syntax) = crate::lazy_syntax::body_end(Lexer::new(&expanded)) else { return false; };
        if !matches!(syntax.peek(), Ok(t) if t.kind == TokenKind::Eof) { return false; }
        let mut lexer = Lexer::new(&expanded);
        let mut template_scopes = scopes.to_vec();
        let mut refs = DeferredScalarRefs {
            calls: HashSet::new(), constants: HashMap::new(), local_types: HashMap::new(),
            value_query_names: HashSet::new(), needs_decl_context: false,
        };
        if !self.capture_statement_template_block(&mut lexer, &mut template_scopes, &renamed, &mut refs, state, 0)
            || !matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::Eof) { return false; }
        constants.extend(refs.constants);
        calls.extend(refs.calls);
        types.extend(refs.local_types);
        value_queries.extend(refs.value_query_names);
        *needs_decl_context |= refs.needs_decl_context;
        scan.restore_cursor(call.save_cursor());
        true
    }

    // Syntax was independently checked before this bounded semantic capture.
    // Each nested block gets its own hygienic local scope, just like lowering.
    fn capture_statement_template_block(&self, lexer: &mut Lexer, scopes: &mut Vec<HashSet<String>>, renamed: &HashMap<String, String>, refs: &mut DeferredScalarRefs, state: &mut StatementTemplateScan, depth: usize) -> bool {
        if depth.saturating_add(state.stack.len()) >= 32 || !matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::LBrace) { return false; }
        scopes.push(HashSet::new());
        loop {
            state.statements += 1;
            if state.statements > 128 { return false; }
            let Ok(token) = lexer.peek().cloned() else { return false; };
            match token.kind {
                TokenKind::RBrace => { if lexer.next_token().is_err() { return false; } scopes.pop(); return true; }
                TokenKind::Semi => { if lexer.next_token().is_err() { return false; } }
                TokenKind::Return => {
                    if lexer.next_token().is_err() { return false; }
                    let Ok(first) = lexer.peek().cloned() else { return false; };
                    if !first.had_newline && !matches!(first.kind, TokenKind::Semi | TokenKind::RBrace | TokenKind::Eof) {
                        let Some(mut end) = crate::lazy_syntax::expression_end(lexer.clone()) else { return false; };
                        let Ok(boundary) = end.peek().cloned() else { return false; };
                        let value = end.source_slice(first.span.start, boundary.span.start);
                        if !self.capture_assignment_template_expr(value, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return false; }
                        *lexer = end;
                    }
                }
                TokenKind::LBrace => {
                    if !self.capture_statement_template_block(lexer, scopes, renamed, refs, state, depth + 1) { return false; }
                }
                TokenKind::If | TokenKind::While => {
                    if !self.capture_statement_template_control(lexer, scopes, renamed, refs, state, depth + 1) { return false; }
                }
                TokenKind::For => {
                    if !self.capture_statement_template_for(lexer, scopes, renamed, refs, state, depth + 1) { return false; }
                }
                TokenKind::Intrinsic(ref name) => {
                    if matches!(self.user_at_fns.get(name), Some(UserAtFnDef::Template { is_expr: false, .. })) {
                        if lexer.next_token().is_err() { return false; }
                        if !self.skip_statement_template_inner(name, lexer, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context, state) { return false; }
                    } else {
                        let start = token.span.start;
                        let Some(mut end) = crate::lazy_syntax::expression_end(lexer.clone()) else { return false; };
                        let Ok(boundary) = end.peek().cloned() else { return false; };
                        let expression = end.source_slice(start, boundary.span.start);
                        if !self.capture_assignment_template_expr(expression, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return false; }
                        *lexer = end;
                    }
                }
                TokenKind::Ident(ref name) if {
                    let mut look = lexer.clone();
                    matches!(look.next_token(), Ok(_)) && matches!(look.peek(), Ok(t) if t.kind == TokenKind::LParen)
                        && self.is_deferred_scalar_call(name)
                } => {
                    let start = token.span.start;
                    let Some(mut end) = crate::lazy_syntax::expression_end(lexer.clone()) else { return false; };
                    let Ok(boundary) = end.peek().cloned() else { return false; };
                    let expression = end.source_slice(start, boundary.span.start);
                    if !self.capture_assignment_template_expr(expression, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return false; }
                    *lexer = end;
                }
                TokenKind::Const => {
                    if lexer.next_token().is_err() { return false; }
                    let Ok(name) = lexer.next_token() else { return false; };
                    let TokenKind::Ident(name) = name.kind else { return false; };
                    // Unlike `let`, the real expander does not hygienically
                    // rename const bindings. Reject collisions rather than
                    // speculate about substituted names or hidden captures.
                    if scopes.iter().any(|scope| scope.contains(&name))
                        || self.consts.contains_key(&name) || self.fn_sigs.contains_key(&name)
                        || self.generic_fns.contains_key(&name) || self.macros.contains_key(&name)
                        || self.struct_names.contains(&name) || self.type_param_env.contains_key(&name)
                        || self.enums.iter().any(|e| e.name == name) || self.devices.iter().any(|d| d.name == name)
                        || Type::parse_zig_width_type(&name).ok().flatten().is_some()
                        || crate::std_catalog::find_module_defining_type(&name).is_some() { return false; }
                    if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::Colon) {
                        if lexer.next_token().is_err() { return false; }
                        match lexer.next_token() {
                            Ok(t) if matches!(t.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr) => {},
                            Ok(t) if matches!(&t.kind, TokenKind::Ident(n) if self.capture_local_width_type(n, &mut refs.local_types)) => {},
                            _ => return false,
                        }
                    }
                    if !matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::Eq) { return false; }
                    let Ok(first) = lexer.peek() else { return false; };
                    let start = first.span.start;
                    let Some(mut end) = crate::lazy_syntax::expression_end(lexer.clone()) else { return false; };
                    let Ok(boundary) = end.peek().cloned() else { return false; };
                    let init = end.source_slice(start, boundary.span.start);
                    if !self.capture_assignment_template_expr(init, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return false; }
                    scopes.last_mut().unwrap().insert(name);
                    *lexer = end;
                }
                TokenKind::Let | TokenKind::Ident(_) => {
                    let Ok(lhs) = lexer.next_token() else { return false; };
                    let new_local = if lhs.kind == TokenKind::Let {
                        if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::Mut) && lexer.next_token().is_err() { return false; }
                        let Ok(name) = lexer.next_token() else { return false; };
                        let TokenKind::Ident(name) = name.kind else { return false; };
                        if !renamed.values().any(|n| n == &name) { return false; }
                        if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::Colon) {
                            if lexer.next_token().is_err() { return false; }
                            match lexer.next_token() {
                                Ok(t) if matches!(t.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr) => {},
                                Ok(t) if matches!(&t.kind, TokenKind::Ident(n) if self.capture_local_width_type(n, &mut refs.local_types)) => {},
                                _ => return false,
                            }
                        }
                        if !matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::Eq) { return false; }
                        Some(name)
                    } else {
                        let TokenKind::Ident(lhs) = lhs.kind else { return false; };
                        if !scopes.iter().rev().any(|scope| scope.contains(&lhs)) { return false; }
                        if !matches!(lexer.next_token(), Ok(t) if matches!(t.kind, TokenKind::Eq | TokenKind::PlusEq | TokenKind::MinusEq | TokenKind::StarEq | TokenKind::CaretEq | TokenKind::PipeEq | TokenKind::AmpEq)) { return false; }
                        None
                    };
                    let Ok(first) = lexer.peek() else { return false; };
                    let start = first.span.start;
                    let Some(mut end) = crate::lazy_syntax::expression_end(lexer.clone()) else { return false; };
                    let Ok(boundary) = end.peek().cloned() else { return false; };
                    let rhs = end.source_slice(start, boundary.span.start);
                    if !self.capture_assignment_template_expr(rhs, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return false; }
                    if let Some(name) = new_local { scopes.last_mut().unwrap().insert(name); }
                    *lexer = end;
                }
                _ => return false,
            }
        }
    }

    fn capture_statement_template_control(&self, lexer: &mut Lexer, scopes: &mut Vec<HashSet<String>>, renamed: &HashMap<String, String>, refs: &mut DeferredScalarRefs, state: &mut StatementTemplateScan, depth: usize) -> bool {
        if depth.saturating_add(state.stack.len()) >= 32 { return false; }
        let Ok(kind) = lexer.next_token() else { return false; };
        let is_loop = kind.kind == TokenKind::While;
        if !is_loop && kind.kind != TokenKind::If { return false; }
        let Ok(first) = lexer.peek() else { return false; };
        let start = first.span.start;
        let Some(mut end) = crate::lazy_syntax::expression_end(lexer.clone()) else { return false; };
        let Ok(boundary) = end.peek().cloned() else { return false; };
        if boundary.kind != TokenKind::LBrace { return false; }
        let condition = end.source_slice(start, boundary.span.start);
        // A trailing bare name can later become a struct-literal prefix.
        if Self::scalar_source_may_end_in_bare_name(condition) { return false; }
        if !self.capture_assignment_template_expr(condition, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return false; }
        *lexer = end;
        if !self.capture_statement_template_block(lexer, scopes, renamed, refs, state, depth) { return false; }
        if !is_loop && matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::Else) {
            if lexer.next_token().is_err() { return false; }
            if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::If) {
                if !self.capture_statement_template_control(lexer, scopes, renamed, refs, state, depth + 1) { return false; }
            } else if !self.capture_statement_template_block(lexer, scopes, renamed, refs, state, depth) { return false; }
        }
        true
    }

    fn scalar_source_may_end_in_bare_name(source: &str) -> bool {
        let mut lexer = Lexer::new(source);
        let mut last = None;
        for _ in 0..1024 {
            let Ok(t) = lexer.next_token() else { return true; };
            if t.kind == TokenKind::Eof { return matches!(last, Some(TokenKind::Ident(_))); }
            last = Some(t.kind);
        }
        true
    }

    // Bounds are evaluated before the induction variable is introduced. The
    // variable then shadows the caller only inside the loop body.
    fn capture_statement_template_for(&self, lexer: &mut Lexer, scopes: &mut Vec<HashSet<String>>, renamed: &HashMap<String, String>, refs: &mut DeferredScalarRefs, state: &mut StatementTemplateScan, depth: usize) -> bool {
        if depth.saturating_add(state.stack.len()) >= 32 || !matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::For) { return false; }
        let Ok(variable) = lexer.next_token() else { return false; };
        let TokenKind::Ident(variable) = variable.kind else { return false; };
        if !matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::In) { return false; }
        for bound in 0..2 {
            let Ok(first) = lexer.peek() else { return false; };
            let start = first.span.start;
            let Some(mut end) = crate::lazy_syntax::expression_end(lexer.clone()) else { return false; };
            let Ok(boundary) = end.peek().cloned() else { return false; };
            if bound == 0 {
                if !matches!(boundary.kind, TokenKind::DotDot | TokenKind::DotDotEq) { return false; }
            } else if boundary.kind != TokenKind::LBrace { return false; }
            let source = end.source_slice(start, boundary.span.start);
            if bound == 1 && Self::scalar_source_may_end_in_bare_name(source) { return false; }
            if !self.capture_assignment_template_expr(source, scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return false; }
            *lexer = end;
            if bound == 0 && lexer.next_token().is_err() { return false; }
        }
        scopes.push(HashSet::from([variable]));
        let result = self.capture_statement_template_block(lexer, scopes, renamed, refs, state, depth);
        scopes.pop();
        result
    }

    fn capture_assignment_template_expr(&self, source: &str, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        self.capture_assignment_template_expr_inner(source, scopes, constants, calls, types, value_queries, needs_decl_context, false)
    }

    // Projection arguments may capture aggregate constants as well as scalars.
    // Keep this opt-in: other users of the template scanner have their own
    // ownership and declaration-time preflight restrictions.
    fn capture_assignment_template_expr_inner(&self, source: &str, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool, projection_aggregates: bool) -> bool {
        let Some(mut syntax) = crate::lazy_syntax::expression_end(Lexer::new(source)) else { return false; };
        if !matches!(syntax.peek(), Ok(t) if t.kind == TokenKind::Eof) { return false; }
        let mut lexer = Lexer::new(source);
        for _ in 0..1024 {
            let Ok(token) = lexer.next_token() else { return false; };
            match token.kind {
                TokenKind::Eof => return true,
                TokenKind::LBracket if projection_aggregates && self.skip_deferred_projection_array_literal(&mut lexer, scopes, constants, calls, types, value_queries, needs_decl_context) => {},
                TokenKind::New if projection_aggregates && self.skip_deferred_projection_struct_literal(&mut lexer, scopes, constants, calls, types, value_queries, needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_literal_dsl(n, &mut lexer, scopes, constants, calls) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_futamura_generator(n, &mut lexer, &[], scopes, constants, calls, types, value_queries, needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_cached_second_projection(n, &mut lexer, &[], scopes, constants) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_cached_projection(n, &mut lexer, &[], scopes) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_local_meta(n, &mut lexer, &[], scopes) => {},
                TokenKind::Intrinsic(ref n) if self.skip_deferred_special_intrinsic(n, &mut lexer, &[], calls, types, needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_template_reflection(n, &mut lexer, &[], types) => {},
                TokenKind::Intrinsic(ref n) if matches!(n.as_str(), "interval_lo" | "interval_hi") => {
                    if self.user_at_fns.contains_key(n) || !Self::scalar_intrinsic_arity(n, lexer.clone(), (1, 1)) { return false; }
                }
                TokenKind::Intrinsic(ref n) if self.skip_template_type_query(n, &mut lexer, &[], scopes, types, constants, value_queries) => {},
                TokenKind::Intrinsic(ref n) if self.skip_scalar_expression_type_query(n, &mut lexer, &[], scopes, constants, calls, types, value_queries, needs_decl_context) => {},
                TokenKind::Intrinsic(ref n) if self.skip_template_cast_prefix(n, &mut lexer, &[], types) => {},
                TokenKind::Intrinsic(ref n) => {
                    if matches!(n.as_str(), "has_fn" | "has_const" | "has_type" | "option_or") { *needs_decl_context = true; }
                    if !self.accepts_deferred_intrinsic(n, lexer.clone(), scopes, constants, calls, types, value_queries, needs_decl_context) { return false; }
                }
                TokenKind::Ident(ref n) if self.skip_deferred_enum_variant(n, &mut lexer, types) => {},
                TokenKind::Ident(ref n) if self.skip_deferred_qualified_std(n, &mut lexer) => {},
                TokenKind::Ident(ref n) if self.skip_deferred_known_generic_call(n, &mut lexer, calls) => {},
                TokenKind::Ident(ref n) if self.skip_deferred_known_inferred_generic_call(n, &mut lexer, calls) => {},
                TokenKind::Ident(ref n) if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::LParen) => {
                    if !self.is_deferred_scalar_call(n) && !self.is_deferred_aggregate_producer(n)
                        && !self.is_deferred_async_call(n) && !self.is_deferred_std_call(n, lexer.clone()) { return false; }
                    calls.insert(n.clone());
                }
                TokenKind::Ident(ref n) if scopes.iter().rev().any(|scope| scope.contains(n))
                    && self.skip_deferred_local_postfix(&mut lexer, scopes, constants, calls, types, value_queries, needs_decl_context) => {},
                TokenKind::Ident(ref n) if scopes.iter().rev().any(|scope| scope.contains(n)) => {},
                TokenKind::Ident(ref n) if self.capture_scalar_constant(n, constants) => {},
                TokenKind::Ident(ref n) if projection_aggregates && n != "None"
                    && matches!(self.consts.get(n), Some(ComptimeVal::Array(_) | ComptimeVal::Struct(..))) => {
                    constants.insert(n.clone(), self.consts[n].clone());
                    // A postfix is optional; if present it must pass the same
                    // index/field checks as a local aggregate.
                    if matches!(lexer.peek(), Ok(t) if matches!(t.kind, TokenKind::Dot | TokenKind::LBracket))
                        && !self.skip_deferred_local_postfix(&mut lexer, scopes, constants, calls, types, value_queries, needs_decl_context) { return false; }
                },
                TokenKind::Dot if matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::Await) => {},
                TokenKind::Amp if projection_aggregates && self.skip_deferred_projection_const_borrow(&mut lexer, scopes, constants) => {},
                TokenKind::Amp if matches!(lexer.peek(), Ok(t) if matches!(t.kind, TokenKind::Mut | TokenKind::Ident(_))) => {
                    if !Self::skip_deferred_borrow(&mut lexer, scopes) { return false; }
                }
                TokenKind::Amp | TokenKind::Comma => {},
                ref kind if Self::scalar_expression_token(kind) => {},
                _ => return false,
            }
        }
        false
    }

    // Returning a local slice is a declaration-time E0704 safety seal. Only
    // defer the obvious identity shape until richer escape preflight exists.
    fn has_trivial_slice_return(&self, mut scan: Lexer, params: &[(String, Type)]) -> bool {
        if !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::LBrace)
            || !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Return) { return false; }
        let Ok(tok) = scan.next_token() else { return false; };
        let TokenKind::Ident(name) = tok.kind else { return false; };
        if tok.had_newline || !params.iter().any(|(n, ty)| *n == name && matches!(ty, Type::Slice { .. })) { return false; }
        while matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Semi) {
            if scan.next_token().is_err() { return false; }
        }
        matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RBrace)
    }

    // A pure prototype also has stable effect semantics before its definition.
    // Ordinary prototypes remain eager because their inferred purity may change.
    fn is_deferred_scalar_call(&self, name: &str) -> bool {
        let Some(sig) = self.fn_sigs.get(name) else { return false; };
        self.function_declarations.get(name).is_some_and(|d| d.defined || d.declared_pure)
            // Statement macros also take precedence for a call used as a
            // statement. We do not track that context here, so keep all
            // pre-existing macro collisions on the ordinary parser path.
            && !self.macros.contains_key(name)
            && !sig.is_irq_safe && !sig.is_futamura_specialized
            && !sig.comptime_params.iter().any(|&ct| ct)
            && (Self::is_deferred_simple_type(&sig.ret_ty) || sig.ret_ty == Type::Void)
            && sig.params.iter().all(|(_, ty)| Self::is_deferred_simple_type(ty))
    }

    // A pre-existing, pure scalar monomorphization may be referenced without
    // instantiating or evaluating a generic body during preflight. Bind the
    // exact definition-time symbol when the enclosing body is saved.
    fn skip_deferred_known_generic_call(&self, name: &str, scan: &mut Lexer, calls: &mut HashSet<String>) -> bool {
        use crate::adt_generics::{GenericArg, GenericParam};
        let Some(tpl) = self.generic_fns.get(name) else { return false; };
        if self.macros.contains_key(name) || tpl.params.is_empty()
            || tpl.params.iter().any(|p| matches!(p, GenericParam::TypeParam { bounds, .. } if !bounds.is_empty())) { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::ColonColon)
            || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LBracket) { return false; }
        let mut args = Vec::new();
        for (i, param) in tpl.params.iter().enumerate() {
            if i > 0 && !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
            let Ok(token) = look.next_token() else { return false; };
            let arg = match param {
                GenericParam::TypeParam { .. } => {
                    let ty = match token.kind {
                        TokenKind::TyInt => Type::int(), TokenKind::TyFloat => Type::float(),
                        TokenKind::TyBool => Type::Bool, TokenKind::TyStr => Type::Str,
                        _ => return false,
                    };
                    GenericArg::TypeArg(ty)
                }
                GenericParam::ConstParam { ty, .. } => {
                    let val = match token.kind {
                        TokenKind::Int(n) if matches!(ty, Type::Int(_)) => ComptimeVal::Int(n),
                        TokenKind::Minus if matches!(ty, Type::Int(_)) => {
                            let Ok(next) = look.next_token() else { return false; };
                            let TokenKind::Int(n) = next.kind else { return false; };
                            let Some(n) = n.checked_neg() else { return false; };
                            ComptimeVal::Int(n)
                        }
                        TokenKind::True if *ty == Type::Bool => ComptimeVal::Bool(true),
                        TokenKind::False if *ty == Type::Bool => ComptimeVal::Bool(false),
                        _ => return false,
                    };
                    GenericArg::ConstArg { ty: ty.clone(), val }
                }
            };
            args.push(arg);
        }
        if matches!(look.peek(), Ok(t) if t.kind == TokenKind::Comma) && look.next_token().is_err() { return false; }
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RBracket) { return false; }
        let context = GenericFnContext { const_context: self.const_context, type_bindings: Vec::new(), const_bindings: Vec::new() };
        let Some(symbol) = self.generic_fn_instances.get(&(name.to_owned(), args, context)) else { return false; };
        let Some(sig) = self.fn_sigs.get(symbol) else { return false; };
        if !sig.is_pure || !self.is_deferred_scalar_call(symbol)
            || !Self::scalar_intrinsic_arity(name, look.clone(), (sig.params.len(), sig.params.len())) { return false; }
        calls.insert(name.to_owned());
        scan.restore_cursor(look.save_cursor());
        true
    }

    // For a one-parameter identity-shaped generic signature, inference from
    // a literal is syntactically fixed. Only reuse a previously generated
    // pure scalar specialization, exactly as for the explicit spelling.
    fn skip_deferred_known_inferred_generic_call(&self, name: &str, scan: &mut Lexer, calls: &mut HashSet<String>) -> bool {
        use crate::adt_generics::{GenericArg, GenericParam, TypePat};
        let Some(tpl) = self.generic_fns.get(name) else { return false; };
        if self.macros.contains_key(name) || self.fn_sigs.contains_key(name) { return false; }
        let [GenericParam::TypeParam { name: type_name, bounds }] = tpl.params.as_slice() else { return false; };
        if !bounds.is_empty() { return false; }
        let [(_, TypePat::Param(param_type), false)] = tpl.param_pats.as_slice() else { return false; };
        if param_type != type_name || !matches!(&tpl.ret_pat, Some(TypePat::Param(ret)) if ret == type_name) { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        let Ok(tok) = look.next_token() else { return false; };
        let ty = match tok.kind {
            TokenKind::Int(_) => Type::int(), TokenKind::FloatBits(_) => Type::float(),
            TokenKind::True | TokenKind::False => Type::Bool, TokenKind::Str(_) => Type::Str,
            _ => return false,
        };
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        let context = GenericFnContext { const_context: self.const_context, type_bindings: Vec::new(), const_bindings: Vec::new() };
        let Some(symbol) = self.generic_fn_instances.get(&(name.to_owned(), vec![GenericArg::TypeArg(ty)], context)) else { return false; };
        let Some(sig) = self.fn_sigs.get(symbol) else { return false; };
        if !sig.is_pure || !self.is_deferred_scalar_call(symbol) { return false; }
        calls.insert(name.to_owned());
        // Do not consume the argument list: the enclosing scanner captures it.
        true
    }

    fn capture_scalar_constant(&self, name: &str, captured: &mut HashMap<String, ComptimeVal>) -> bool {
        // `None` is a prelude constructor resolved before top-level constants.
        if name == "None" { return false; }
        match self.consts.get(name) {
            Some(value @ (ComptimeVal::Int(_) | ComptimeVal::FloatBits(_) | ComptimeVal::Bool(_) | ComptimeVal::Str(_))) => {
                captured.insert(name.to_owned(), value.clone());
                true
            }
            _ => false,
        }
    }

    // Mirror the precedence of parse_type without loading modules during a
    // speculative scan. If a name could resolve to a user/catalog type, use
    // the normal eager path instead of guessing it is a builtin scalar type.
    fn capture_local_width_type(&self, name: &str, types: &mut HashMap<String, Type>) -> bool {
        if self.type_param_env.contains_key(name) || self.struct_names.contains(name)
            || self.enums.iter().any(|e| e.name == name)
            || self.devices.iter().any(|d| d.name == name)
            || crate::std_catalog::find_module_defining_type(name).is_some() {
            return false;
        }
        match Type::parse_zig_width_type(name) {
            Ok(Some(ty)) if Self::is_deferred_simple_type(&ty) => { types.insert(name.to_owned(), ty); true }
            _ => false,
        }
    }

    // Local annotations use a deliberately non-linear subset of types. Save
    // named bindings at definition time; type errors remain deferred with the body.
    fn skip_deferred_local_type(&self, scan: &mut Lexer, types: &mut HashMap<String, Type>, depth: usize) -> bool {
        if depth >= 16 { return false; }
        let Ok(tok) = scan.next_token() else { return false; };
        match tok.kind {
            TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::TyOwnedBuf => true,
            TokenKind::Ident(name) => {
                if self.capture_local_width_type(&name, types) { return true; }
                let ty = Type::Struct(name.clone());
                // Primitive-looking names have special parsing precedence; do
                // not reinterpret a colliding declaration as an ordinary struct.
                if matches!(name.as_str(), "isize" | "usize" | "f32" | "f64")
                    || matches!(Type::parse_zig_width_type(&name), Ok(Some(_)) | Err(_))
                    || self.type_param_env.contains_key(&name) || !self.is_deferred_signature_type(&ty)
                    || crate::std_catalog::find_module_defining_type(&name).is_some() { return false; }
                types.insert(name, ty);
                true
            }
            TokenKind::Amp if depth == 0 => {
                let mutable = matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Mut);
                if mutable && scan.next_token().is_err() { return false; }
                let slice = matches!(scan.peek(), Ok(t) if t.kind == TokenKind::LBracket);
                if !slice && mutable { return false; }
                if slice && scan.next_token().is_err() { return false; }
                let Ok(t) = scan.next_token() else { return false; };
                let scalar = match t.kind {
                    TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool => true,
                    TokenKind::Ident(n) => self.capture_local_width_type(&n, types),
                    _ => false,
                };
                scalar && (!slice || matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RBracket))
            }
            TokenKind::LBracket if depth == 0 => {
                !matches!(scan.peek(), Ok(t) if t.kind == TokenKind::TyOwnedBuf)
                    && self.skip_deferred_local_type(scan, types, depth + 1)
                    && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Semi)
                    && matches!(scan.next_token(), Ok(t) if matches!(t.kind, TokenKind::Int(_)))
                    && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RBracket)
            }
            _ => false,
        }
    }

    // Preflight array literals and repeats without evaluating their elements.
    // Parse each bounded expression independently and retain its bindings.
    fn skip_deferred_array_literal(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        self.skip_deferred_array_literal_inner(scan, scopes, constants, calls, types, value_queries, needs_decl_context, false)
    }

    fn skip_deferred_projection_array_literal(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        let Some(_guard) = FutamuraPreflightGuard::enter() else { return false; };
        self.skip_deferred_array_literal_inner(scan, scopes, constants, calls, types, value_queries, needs_decl_context, true)
    }

    fn skip_deferred_array_literal_inner(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool, projection_aggregates: bool) -> bool {
        let mut look = scan.clone();
        let mut captured_constants = HashMap::new();
        let mut captured_calls = HashSet::new();
        let mut captured_types = HashMap::new();
        let mut captured_queries = HashSet::new();
        let mut captured_context = false;
        let mut repeat = false;
        for _ in 0..128 {
            let Ok(start) = look.peek().map(|t| t.span.start) else { return false; };
            let Some(mut end) = crate::lazy_syntax::expression_end(look.clone()) else { return false; };
            let Ok(boundary) = end.peek().cloned() else { return false; };
            if !matches!(boundary.kind, TokenKind::Comma | TokenKind::Semi | TokenKind::RBracket) { return false; }
            let source = end.source_slice(start, boundary.span.start);
            if !self.capture_assignment_template_expr_inner(source, scopes, &mut captured_constants, &mut captured_calls, &mut captured_types, &mut captured_queries, &mut captured_context, projection_aggregates) { return false; }
            look = end;
            match boundary.kind {
                TokenKind::RBracket => { if look.next_token().is_err() { return false; } },
                TokenKind::Comma if !repeat => {
                    if look.next_token().is_err() { return false; }
                    if !matches!(look.peek(), Ok(t) if t.kind == TokenKind::RBracket) { continue; }
                    if look.next_token().is_err() { return false; }
                }
                TokenKind::Semi if !repeat => { repeat = true; if look.next_token().is_err() { return false; } continue; },
                _ => return false,
            }
            constants.extend(captured_constants); calls.extend(captured_calls);
            types.extend(captured_types); value_queries.extend(captured_queries);
            *needs_decl_context |= captured_context;
            scan.restore_cursor(look.save_cursor());
            return true;
        }
        false
    }

    // Preflight a concrete `new Struct { field: expression, ... }` without
    // constructing a value. Field expressions reuse the normal bounded
    // capture logic, preserving their declaration-time names and call targets.
    fn skip_deferred_struct_literal(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        self.skip_deferred_struct_literal_inner(scan, scopes, constants, calls, types, value_queries, needs_decl_context, false)
    }

    fn skip_deferred_projection_struct_literal(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        let Some(_guard) = FutamuraPreflightGuard::enter() else { return false; };
        self.skip_deferred_struct_literal_inner(scan, scopes, constants, calls, types, value_queries, needs_decl_context, true)
    }

    fn skip_deferred_struct_literal_inner(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool, projection_aggregates: bool) -> bool {
        let mut look = scan.clone();
        let Ok(name) = look.next_token() else { return false; };
        let TokenKind::Ident(name) = name.kind else { return false; };
        if self.type_param_env.contains_key(&name) || !self.is_deferred_signature_type(&Type::Struct(name.clone()))
            || crate::std_catalog::find_module_defining_type(&name).is_some()
            || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::LBrace) { return false; }
        let mut captured_constants = HashMap::new();
        let mut captured_calls = HashSet::new();
        let mut captured_types = HashMap::new();
        let mut captured_queries = HashSet::new();
        let mut captured_context = false;
        for _ in 0..128 {
            let Ok(next) = look.peek().cloned() else { return false; };
            if next.kind == TokenKind::RBrace {
                if look.next_token().is_err() { return false; }
                captured_types.insert(name.clone(), Type::Struct(name));
                constants.extend(captured_constants); calls.extend(captured_calls);
                types.extend(captured_types); value_queries.extend(captured_queries);
                *needs_decl_context |= captured_context;
                scan.restore_cursor(look.save_cursor());
                return true;
            }
            if !matches!(look.next_token(), Ok(t) if matches!(t.kind, TokenKind::Ident(_)))
                || !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::Colon) { return false; }
            let Ok(start) = look.peek().map(|t| t.span.start) else { return false; };
            let Some(mut end) = crate::lazy_syntax::expression_end(look.clone()) else { return false; };
            let Ok(boundary) = end.peek().cloned() else { return false; };
            if !matches!(boundary.kind, TokenKind::Comma | TokenKind::RBrace | TokenKind::Ident(_)) { return false; }
            let source = end.source_slice(start, boundary.span.start);
            if !self.capture_assignment_template_expr_inner(source, scopes, &mut captured_constants, &mut captured_calls, &mut captured_types, &mut captured_queries, &mut captured_context, projection_aggregates) { return false; }
            look = end;
            if matches!(look.peek(), Ok(t) if t.kind == TokenKind::Comma) && look.next_token().is_err() { return false; }
        }
        false
    }

    // A simple enum variant has a stable declaration-time type and tag.
    // Payload ADTs and associated methods use different lowering and stay eager.
    fn skip_deferred_enum_variant(&self, name: &str, scan: &mut Lexer, types: &mut HashMap<String, Type>) -> bool {
        if self.type_param_env.contains_key(name) || self.adts.contains_key(name)
            || self.generic_inst_origins.contains_key(name)
            || crate::std_catalog::find_module_defining_type(name).is_some() { return false; }
        let Some(def) = self.enums.iter().find(|e| e.name == name) else { return false; };
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if t.kind == TokenKind::ColonColon) { return false; }
        let Ok(tok) = look.next_token() else { return false; };
        let TokenKind::Ident(variant) = tok.kind else { return false; };
        if !def.variants.iter().any(|(v, _)| v == &variant)
            || matches!(look.peek(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
        types.insert(name.to_owned(), Type::Enum(name.to_owned()));
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Qualified native functions cannot be captured by a later prelude
    // declaration or macro. Exclude catalog functions and resource operations:
    // loading a catalog module mutates declaration state, while resources have
    // declaration-time purity seals. Leave both to the eager parser.
    fn skip_deferred_qualified_std(&self, name: &str, scan: &mut Lexer) -> bool {
        if name != "std" { return false; }
        let mut look = scan.clone();
        if !matches!(look.next_token(), Ok(t) if matches!(t.kind, TokenKind::Dot | TokenKind::ColonColon)) { return false; }
        let Ok(module) = look.next_token() else { return false; };
        let module = match module.kind {
            TokenKind::Ident(n) => n,
            TokenKind::TyStr => "str".to_owned(),
            TokenKind::TyInt => "int".to_owned(),
            TokenKind::TyBool => "bool".to_owned(),
            TokenKind::Test => "test".to_owned(),
            _ => return false,
        };
        if !matches!(look.next_token(), Ok(t) if matches!(t.kind, TokenKind::Dot | TokenKind::ColonColon)) { return false; }
        let Ok(item) = look.next_token() else { return false; };
        let TokenKind::Ident(item) = item.kind else { return false; };
        let Some(f) = StdFn::resolve(Some(&module), &item) else { return false; };
        if !matches!(f, StdFn::Abs | StdFn::Min | StdFn::Max | StdFn::Clamp | StdFn::Pow | StdFn::Isqrt | StdFn::Gcd | StdFn::Lcm
            | StdFn::DivOr | StdFn::ModOr | StdFn::DivCeil | StdFn::ModPow | StdFn::Fib | StdFn::Factorial | StdFn::Binom | StdFn::IsPrime
            | StdFn::WrappingAdd | StdFn::WrappingMul | StdFn::SaturatingAdd | StdFn::SaturatingSub | StdFn::Popcnt | StdFn::Clz
            | StdFn::Ctz | StdFn::Bswap | StdFn::Rotl | StdFn::Rotr | StdFn::IsPowerOfTwo | StdFn::NextPow2
            | StdFn::StrLen | StdFn::StrEq | StdFn::StrStartsWith | StdFn::StrEndsWith | StdFn::StrContains | StdFn::StrFind
            | StdFn::StrByteAt | StdFn::StrParseInt | StdFn::Fnv1a64 | StdFn::Wyhash64 | StdFn::Splitmix64 | StdFn::Crc32Int
            | StdFn::Crc32c | StdFn::Fma | StdFn::Fsqrt | StdFn::RsqrtFast | StdFn::Fabs | StdFn::Ffloor | StdFn::Fceil
            | StdFn::Ftrunc | StdFn::Fround | StdFn::Fmin | StdFn::Fmax | StdFn::Copysign | StdFn::FloatToBits
            | StdFn::BitsToFloat | StdFn::IntToFloat | StdFn::FloatToInt | StdFn::Utf8IsValid | StdFn::StrParseFloat
            | StdFn::StrSlice | StdFn::StrTrim | StdFn::StrEqIgnoreCase | StdFn::StrHash64) { return false; }
        use crate::intrinsic_contracts::Arity;
        let valid = match f.source_arity() {
            Arity::Exact(n) => Self::scalar_intrinsic_arity(&item, look.clone(), (n, n)),
            Arity::OneOf(a, b) => Self::scalar_intrinsic_arity(&item, look.clone(), (a, a)) || Self::scalar_intrinsic_arity(&item, look.clone(), (b, b)),
            _ => false,
        };
        if valid { scan.restore_cursor(look.save_cursor()); }
        valid
    }

    // Ordinary prelude calls whose source-level arity and direct lowering are
    // stable. The binding is saved per deferred body so a later user function
    // with the same spelling cannot capture it during materialization.
    fn is_deferred_std_call(&self, name: &str, scan: Lexer) -> bool {
        if self.fn_sigs.contains_key(name) || self.generic_fns.contains_key(name) || self.macros.contains_key(name) { return false; }
        let Some(f) = StdFn::resolve(None, name) else { return false; };
        if !matches!(f, StdFn::Print | StdFn::Println | StdFn::Eprintln | StdFn::PrintInt | StdFn::PrintHex | StdFn::PrintBool
            | StdFn::Abs | StdFn::Min | StdFn::Max | StdFn::Clamp | StdFn::Pow | StdFn::Isqrt | StdFn::Gcd | StdFn::Lcm
            | StdFn::DivOr | StdFn::ModOr | StdFn::DivCeil | StdFn::ModPow | StdFn::Fib | StdFn::Factorial | StdFn::Binom | StdFn::IsPrime
            | StdFn::WrappingAdd | StdFn::WrappingMul | StdFn::SaturatingAdd | StdFn::SaturatingSub
            | StdFn::Popcnt | StdFn::Clz | StdFn::Ctz | StdFn::Bswap | StdFn::Rotl | StdFn::Rotr | StdFn::IsPowerOfTwo | StdFn::NextPow2
            | StdFn::Len | StdFn::GetOr | StdFn::ArraySum | StdFn::DotProduct | StdFn::StrLen | StdFn::StrEq | StdFn::StrStartsWith
            | StdFn::StrEndsWith | StdFn::StrContains | StdFn::StrFind | StdFn::StrByteAt | StdFn::StrParseInt
            | StdFn::Fnv1a64 | StdFn::Wyhash64 | StdFn::Splitmix64 | StdFn::Crc32Int | StdFn::Crc32c
            | StdFn::Fma | StdFn::Fsqrt | StdFn::RsqrtFast | StdFn::Fabs | StdFn::Ffloor | StdFn::Fceil | StdFn::Ftrunc
            | StdFn::Fround | StdFn::Fmin | StdFn::Fmax | StdFn::Copysign | StdFn::FloatToBits | StdFn::BitsToFloat
            | StdFn::IntToFloat | StdFn::FloatToInt | StdFn::SwissMatchMask | StdFn::EytzingerSearch | StdFn::Utf8IsValid
            | StdFn::StrParseFloat | StdFn::StrSlice | StdFn::StrTrim | StdFn::StrEqIgnoreCase | StdFn::StrHash64
            | StdFn::MulHi64 | StdFn::UMulHi64
            | StdFn::Assert | StdFn::AssertEq | StdFn::AssertNe | StdFn::BlackBox
            // Local linear buffer operations: ownership and effect checks are
            // performed by the ordinary parser when the body is materialized.
            | StdFn::EmptyBuf | StdFn::AllocBuf | StdFn::FreeBuf | StdFn::BufLen | StdFn::BufRead | StdFn::BufWrite
            | StdFn::BufFill | StdFn::BufCopy | StdFn::TryResizeBuf | StdFn::SliceFromBuf | StdFn::SliceLen | StdFn::SliceGet { .. } | StdFn::SliceSet { .. } | StdFn::SliceSum { .. } | StdFn::AtomicLoad | StdFn::AtomicStore | StdFn::AtomicFetchAdd | StdFn::AtomicCas) { return false; }
        use crate::intrinsic_contracts::Arity;
        match f.source_arity() {
            Arity::Exact(n) => Self::scalar_intrinsic_arity(name, scan, (n, n)),
            Arity::OneOf(a, b) => Self::scalar_intrinsic_arity(name, scan.clone(), (a, a)) || Self::scalar_intrinsic_arity(name, scan, (b, b)),
            Arity::Variadic => Self::scalar_intrinsic_arity(name, scan, (0, 1024)),
            Arity::TaggedPairs => false,
        }
    }

    // Known ordinary calls with simple scalar/plain-struct signatures can be
    // captured as well. Resource, generic/IRQ functions and macro collisions
    // remain on the eager path; call-site contract proofs run on materialization.
    fn is_deferred_aggregate_producer(&self, name: &str) -> bool {
        let Some(sig) = self.fn_sigs.get(name) else { return false; };
        self.function_declarations.get(name).is_some_and(|d| d.defined)
            && !self.macros.contains_key(name) && !sig.is_irq_safe && !sig.is_futamura_specialized
            && !sig.comptime_params.iter().any(|v| *v)
            && self.is_deferred_signature_type(&sig.ret_ty)
            && sig.params.iter().all(|(_, ty)| self.is_deferred_signature_type(ty))
            && !matches!(sig.ret_ty, Type::Array(..))
            && (matches!(sig.ret_ty, Type::Struct(_) | Type::Enum(_) | Type::OwnedBuf | Type::Slice { .. } | Type::Ref(_)) || sig.params.iter().any(|(_, ty)| matches!(ty, Type::Struct(_) | Type::Enum(_) | Type::Array(..) | Type::OwnedBuf | Type::Slice { .. } | Type::Ref(_))))
    }

    // Async ordinary calls with non-resource inputs and result can be captured
    // like other function calls. The future itself remains a linear value and
    // is checked by the normal parser on materialization.
    fn is_deferred_async_call(&self, name: &str) -> bool {
        let Some(sig) = self.fn_sigs.get(name) else { return false; };
        let Type::Future(inner, crate::ast::FuturePhase::Pending) = &sig.ret_ty else { return false; };
        self.function_declarations.get(name).is_some_and(|d| d.defined)
            && !self.macros.contains_key(name) && !sig.is_irq_safe && !sig.is_futamura_specialized
            && !sig.comptime_params.iter().any(|ct| *ct)
            && self.is_deferred_signature_type(inner) && !self.is_linear_type(inner) && !matches!(inner.as_ref(), Type::Slice { .. } | Type::Ref(_))
            && sig.params.iter().all(|(_, ty)| self.is_deferred_signature_type(ty) && !self.is_linear_type(ty) && !matches!(ty, Type::Slice { .. } | Type::Ref(_)))
    }

    // Immutable constant-array borrows are also valid inside projection
    // expressions. Do not treat shadowed names or `&mut` as constant borrows.
    fn skip_deferred_projection_const_borrow(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>) -> bool {
        let mut look = scan.clone();
        let Ok(token) = look.next_token() else { return false; };
        let TokenKind::Ident(name) = token.kind else { return false; };
        if name == "None" || scopes.iter().rev().any(|scope| scope.contains(&name)) { return false; }
        let Some(value @ ComptimeVal::Array(_)) = self.consts.get(&name) else { return false; };
        constants.insert(name, value.clone());
        scan.restore_cursor(look.save_cursor());
        true
    }

    // The ordinary borrow grammar is `&[mut] local`. Globals, members and
    // more complex places stay eager; ownership is checked on materialization.
    fn skip_deferred_borrow(scan: &mut Lexer, scopes: &[HashSet<String>]) -> bool {
        let mut look = scan.clone();
        if matches!(look.peek(), Ok(t) if t.kind == TokenKind::Mut) && look.next_token().is_err() { return false; }
        let Ok(t) = look.next_token() else { return false; };
        let TokenKind::Ident(name) = t.kind else { return false; };
        if !scopes.iter().rev().any(|scope| scope.contains(&name)) { return false; }
        scan.restore_cursor(look.save_cursor());
        true
    }

    // Consume local field and index postfixes, capturing the complete index
    // expression transactionally. Method calls and unrecognized syntax stay eager.
    fn skip_deferred_local_postfix(&self, scan: &mut Lexer, scopes: &[HashSet<String>], constants: &mut HashMap<String, ComptimeVal>, calls: &mut HashSet<String>, types: &mut HashMap<String, Type>, value_queries: &mut HashSet<String>, needs_decl_context: &mut bool) -> bool {
        let mut look = scan.clone();
        let mut found = false;
        let mut captured = HashMap::new();
        let mut captured_calls = HashSet::new();
        let mut captured_types = HashMap::new();
        let mut captured_queries = HashSet::new();
        let mut captured_context = false;
        for _ in 0..64 {
            let Ok(next) = look.peek().cloned() else { return false; };
            match next.kind {
                TokenKind::Dot => {
                    if look.next_token().is_err() { return false; }
                    let Ok(field) = look.next_token() else { return false; };
                    if !matches!(field.kind, TokenKind::Ident(_) | TokenKind::Await) { return false; }
                    if matches!(field.kind, TokenKind::Ident(_)) && matches!(look.peek(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
                    found = true;
                }
                TokenKind::LBracket if !next.had_newline => {
                    if look.next_token().is_err() { return false; }
                    let Ok(start) = look.peek().map(|t| t.span.start) else { return false; };
                    let Some(mut end) = crate::lazy_syntax::expression_end(look.clone()) else { return false; };
                    let Ok(boundary) = end.peek().cloned() else { return false; };
                    if boundary.kind != TokenKind::RBracket { return false; }
                    let source = end.source_slice(start, boundary.span.start);
                    if !self.capture_assignment_template_expr(source, scopes, &mut captured, &mut captured_calls,
                        &mut captured_types, &mut captured_queries, &mut captured_context) { return false; }
                    if end.next_token().is_err() { return false; }
                    look = end;
                    found = true;
                }
                _ => {
                    if found {
                        constants.extend(captured); calls.extend(captured_calls); types.extend(captured_types);
                        value_queries.extend(captured_queries); *needs_decl_context |= captured_context;
                        scan.restore_cursor(look.save_cursor());
                    }
                    return found;
                }
            }
        }
        false
    }

    // Calls whose ordinary expression parsing is compatible with masking a
    // previously specialized typed call in their arguments. Queries, unchecked
    // casts, templates and unknown calls can reinterpret arguments and remain eager.
    fn is_safe_typed_call_container(&self, token: &TokenKind) -> Option<bool> {
        match token {
            TokenKind::Ident(name) => Some(self.is_deferred_scalar_call(name)),
            // Type syntax and arity are still validated on the masked source
            // by capture_assignment_template_expr and skip_template_cast_prefix.
            TokenKind::Intrinsic(name) if matches!(name.as_str(), "float_cast" | "bit_cast" | "int_cast" | "truncate") => Some(!self.user_at_fns.contains_key(name)),
            TokenKind::Intrinsic(name) => Some((Self::is_generated_scalar_helper_intrinsic(name) || matches!(name.as_str(),
                "abs" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse"
                | "likely" | "unlikely" | "min" | "max" | "rotl" | "rotr" | "sat_add" | "sat_sub"
                | "wrap_add" | "wrap_sub" | "wrap_mul" | "overflow_add" | "overflow_sub" | "overflow_mul"
                | "div_trunc" | "div_floor" | "div_exact" | "mod_floor" | "mul_hi64" | "umul_hi64" | "sqrt" | "fma"
                | "clamp" | "select" | "fast_math" | "ulp_bound" | "black_box"))
                && self.is_deferred_scalar_intrinsic(name)),
            _ => None,
        }
    }

    // Type queries can reinterpret an unparenthesized intrinsic as a type.
    // Only an explicitly grouped value operand is safe to mask while scanning
    // an already-specialized typed call; the query itself never proves runtime.
    fn is_grouped_typed_query_container(&self, token: &TokenKind, after_name: &Lexer) -> bool {
        let TokenKind::Intrinsic(name) = token else { return false; };
        if self.user_at_fns.contains_key(name) || !matches!(name.as_str(),
            "type_name" | "size_of" | "bit_size_of" | "align_of" | "min_val" | "max_val" | "array_len"
            | "is_int" | "is_signed" | "is_unsigned" | "is_float" | "is_bool" | "is_str"
            | "is_array" | "is_slice" | "is_struct" | "is_enum" | "is_linear") { return false; }
        let mut scan = after_name.clone();
        matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::LParen)
            && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::LParen)
    }

    // A directly marked parameter lowers to Var, and an independently
    // validated typed runtime call lowers to Call (or an aggregate result
    // slot), never a literal Int. Grouping does not change that property.
    fn runtime_marker_is_direct_value(source: &str, marker: &str) -> bool {
        let mut scan = Lexer::new(source);
        let mut parens = 0usize;
        loop {
            match scan.peek() {
                Ok(t) if t.kind == TokenKind::LParen => {
                    if parens >= 64 || scan.next_token().is_err() { return false; }
                    parens += 1;
                }
                _ => break,
            }
        }
        if !matches!(scan.next_token(), Ok(t) if matches!(t.kind, TokenKind::Ident(ref name) if name == marker)) { return false; }
        for _ in 0..parens {
            if !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RParen) { return false; }
        }
        matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Eof)
    }

    // These intrinsic lowerings and ordinary scalar runtime calls construct a
    // non-literal SIR node. Unlike pass-through intrinsics, they are safe under
    // integer casts, which also inspect the SIR shape to infer comptime values.
    fn runtime_marker_has_nonliteral_sir(&self, source: &str, marker: &str, depth: usize, budget: &mut usize) -> bool {
        if depth >= 32 { return false; }
        let Some(left) = budget.checked_sub(1) else { return false; };
        *budget = left;
        if Self::runtime_marker_is_direct_value(source, marker) { return true; }
        // Arithmetic, comparisons and short-circuit binary operators emit
        // Binary/FloatBin/Var (or a string equality call) when not comptime;
        // the parser does not simplify them to an integer literal here.
        let mut operators = Lexer::new(source);
        let mut nesting = 0usize;
        let mut previous_ends_operand = false;
        for _ in 0..1024 {
            let Ok(token) = operators.next_token() else { return false; };
            if token.kind == TokenKind::Eof { break; }
            if nesting == 0 && previous_ends_operand && matches!(token.kind,
                TokenKind::Plus | TokenKind::Minus | TokenKind::Star | TokenKind::Slash | TokenKind::SafeDiv
                | TokenKind::Percent | TokenKind::Amp | TokenKind::Pipe | TokenKind::Caret | TokenKind::Shl | TokenKind::Shr
                | TokenKind::EqEq | TokenKind::NotEq | TokenKind::Lt | TokenKind::Le | TokenKind::Gt | TokenKind::Ge
                | TokenKind::And | TokenKind::Or) {
                return self.runtime_marker_flows_through_calls(source, marker, depth + 1, budget);
            }
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket => { nesting += 1; if nesting > 128 { return false; } }
                TokenKind::RParen | TokenKind::RBracket => { let Some(n) = nesting.checked_sub(1) else { return false; }; nesting = n; }
                TokenKind::LBrace | TokenKind::RBrace => return false,
                _ => {},
            }
            previous_ends_operand = matches!(token.kind, TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_)
                | TokenKind::Ident(_) | TokenKind::True | TokenKind::False | TokenKind::RParen | TokenKind::RBracket);
        }
        let mut scan = Lexer::new(source);
        let Ok(token) = scan.next_token() else { return false; };
        match token.kind {
            TokenKind::Minus | TokenKind::Not | TokenKind::Tilde =>
                self.runtime_marker_flows_through_calls(source, marker, depth + 1, budget),
            TokenKind::LParen => {
                let Ok(start) = scan.peek().map(|t| t.span.start) else { return false; };
                let Some(mut end) = crate::lazy_syntax::expression_end(scan) else { return false; };
                let Ok(boundary) = end.peek().cloned() else { return false; };
                if boundary.kind != TokenKind::RParen { return false; }
                let nested = end.source_slice(start, boundary.span.start);
                if !self.runtime_marker_has_nonliteral_sir(nested, marker, depth + 1, budget) { return false; }
                end.next_token().is_ok() && matches!(end.next_token(), Ok(t) if t.kind == TokenKind::Eof)
            }
            TokenKind::Ident(name) if self.is_deferred_scalar_call(&name) =>
                self.runtime_marker_flows_through_calls(source, marker, depth + 1, budget),
            TokenKind::Intrinsic(name) if name == "select" && self.is_deferred_scalar_intrinsic(&name) => {
                if !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
                let mut args = Vec::new();
                for i in 0..3 {
                    if i > 0 && !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
                    let Ok(start) = scan.peek().map(|t| t.span.start) else { return false; };
                    let Some(mut end) = crate::lazy_syntax::expression_end(scan) else { return false; };
                    let Ok(boundary) = end.peek().cloned() else { return false; };
                    if !matches!(boundary.kind, TokenKind::Comma | TokenKind::RParen) { return false; }
                    args.push(end.source_slice(start, boundary.span.start).to_owned());
                    scan = end;
                }
                if !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RParen)
                    || !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Eof) { return false; }
                // A runtime condition constructs Select itself; a comptime
                // condition returns one branch unchanged, including its SIR.
                if args[0].contains(marker) && self.runtime_marker_flows_through_calls(&args[0], marker, depth + 1, budget) { return true; }
                let mut condition = Lexer::new(&args[0]);
                let selected = match (condition.next_token(), condition.next_token()) {
                    (Ok(t), Ok(end)) if end.kind == TokenKind::Eof => match t.kind {
                        TokenKind::True => Some(1), TokenKind::False => Some(2), _ => None,
                    },
                    _ => None,
                };
                if let Some(index) = selected {
                    self.runtime_marker_has_nonliteral_sir(&args[index], marker, depth + 1, budget)
                } else {
                    self.runtime_marker_has_nonliteral_sir(&args[1], marker, depth + 1, budget)
                        && self.runtime_marker_has_nonliteral_sir(&args[2], marker, depth + 1, budget)
                }
            }
            TokenKind::Intrinsic(name) if (Self::is_generated_scalar_helper_intrinsic(&name)
                || matches!(name.as_str(), "abs" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse" | "black_box"
                    | "rotl" | "rotr" | "min" | "max" | "sat_add" | "sat_sub" | "wrap_add" | "wrap_sub" | "wrap_mul"
                    | "overflow_add" | "overflow_sub" | "overflow_mul" | "div_trunc" | "div_floor" | "div_exact" | "mod_floor"
                    | "mul_hi64" | "umul_hi64" | "clamp" | "sqrt" | "fma")) && self.is_deferred_scalar_intrinsic(&name) =>
                self.runtime_marker_flows_through_calls(source, marker, depth + 1, budget),
            _ => false,
        }
    }

    // Follow validated runtime markers through grouping, scalar calls and
    // audited intrinsic implementations. Any runtime argument prevents ordinary
    // pure-call CTFE. The marker never enters the real parser.
    fn runtime_marker_flows_through_calls(&self, source: &str, marker: &str, depth: usize, budget: &mut usize) -> bool {
        if depth >= 32 { return false; }
        let Some(left) = budget.checked_sub(1) else { return false; };
        *budget = left;
        // Binary operators in the ordinary expression parser only set a
        // comptime result when both operands are comptime. Split at a
        // top-level operator and recursively prove either operand. This is
        // deliberately syntax-only: calls, @select and other subexpressions
        // must still prove their own result runtime.
        let mut operators = Lexer::new(source);
        let mut parens = 0usize;
        let mut brackets = 0usize;
        let mut previous_ends_operand = false;
        let mut finished = false;
        for _ in 0..1024 {
            let Ok(token) = operators.next_token() else { return false; };
            if token.kind == TokenKind::Eof { finished = true; break; }
            if parens == 0 && brackets == 0 && previous_ends_operand && matches!(token.kind,
                TokenKind::Plus | TokenKind::Minus | TokenKind::Star | TokenKind::Slash | TokenKind::SafeDiv
                | TokenKind::Percent | TokenKind::Amp | TokenKind::Pipe | TokenKind::Caret | TokenKind::Shl | TokenKind::Shr
                | TokenKind::EqEq | TokenKind::NotEq | TokenKind::Lt | TokenKind::Le | TokenKind::Gt | TokenKind::Ge
                | TokenKind::And | TokenKind::Or) {
                let lhs = operators.source_slice(0, token.span.start);
                let rhs = operators.source_slice(token.span.end, u32::try_from(source.len()).unwrap_or(u32::MAX));
                if lhs.contains(marker) && self.runtime_marker_flows_through_calls(lhs, marker, depth + 1, budget) { return true; }
                if rhs.contains(marker) && self.runtime_marker_flows_through_calls(rhs, marker, depth + 1, budget) { return true; }
                return false;
            }
            match token.kind {
                TokenKind::LParen => { parens += 1; if parens > 128 { return false; } }
                TokenKind::RParen => { let Some(n) = parens.checked_sub(1) else { return false; }; parens = n; }
                TokenKind::LBracket => { brackets += 1; if brackets > 128 { return false; } }
                TokenKind::RBracket => { let Some(n) = brackets.checked_sub(1) else { return false; }; brackets = n; }
                TokenKind::LBrace | TokenKind::RBrace => return false,
                _ => {},
            }
            previous_ends_operand = matches!(token.kind, TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_)
                | TokenKind::Ident(_) | TokenKind::True | TokenKind::False | TokenKind::RParen | TokenKind::RBracket);
        }
        if !finished || parens != 0 || brackets != 0 { return false; }
        let mut scan = Lexer::new(source);
        let Ok(first) = scan.next_token() else { return false; };
        match first.kind {
            TokenKind::Minus | TokenKind::Not | TokenKind::Tilde => {
                let rest = scan.source_slice(first.span.end, u32::try_from(source.len()).unwrap_or(u32::MAX));
                self.runtime_marker_flows_through_calls(rest, marker, depth + 1, budget)
            }
            TokenKind::Ident(ref name) if name == marker => matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Eof),
            TokenKind::LParen => {
                let Ok(start) = scan.peek().map(|t| t.span.start) else { return false; };
                let Some(mut end) = crate::lazy_syntax::expression_end(scan) else { return false; };
                let Ok(boundary) = end.peek().cloned() else { return false; };
                if boundary.kind != TokenKind::RParen { return false; }
                let nested = end.source_slice(start, boundary.span.start);
                if !self.runtime_marker_flows_through_calls(nested, marker, depth + 1, budget) { return false; }
                end.next_token().is_ok() && matches!(end.next_token(), Ok(t) if t.kind == TokenKind::Eof)
            }
            TokenKind::Intrinsic(name) if matches!(name.as_str(), "float_cast" | "bit_cast" | "int_cast" | "truncate") => {
                // Destination type parsing is not an expression and never
                // contributes a runtime proof. Reuse the conservative cast
                // prefix recognizer before inspecting only the source value.
                let mut types = HashMap::new();
                if !self.skip_template_cast_prefix(&name, &mut scan, &[], &mut types) { return false; }
                let Ok(start) = scan.peek().map(|t| t.span.start) else { return false; };
                let Some(mut end) = crate::lazy_syntax::expression_end(scan) else { return false; };
                let Ok(boundary) = end.peek().cloned() else { return false; };
                if boundary.kind != TokenKind::RParen { return false; }
                let value = end.source_slice(start, boundary.span.start);
                let proven = if matches!(name.as_str(), "int_cast" | "truncate") {
                    // Unlike the other casts, these can produce comptime from
                    // a literal SIR even when their source has no comptime value.
                    self.runtime_marker_has_nonliteral_sir(value, marker, depth + 1, budget)
                } else {
                    value.contains(marker) && self.runtime_marker_flows_through_calls(value, marker, depth + 1, budget)
                };
                if !proven { return false; }
                end.next_token().is_ok() && matches!(end.next_token(), Ok(t) if t.kind == TokenKind::Eof)
            }
            kind @ (TokenKind::Ident(_) | TokenKind::Intrinsic(_)) => {
                // Each listed intrinsic returns a runtime result when any one
                // argument is runtime. @select is different: its result may
                // be a compile-time selected branch, checked separately below.
                let (arity, runtime_position) = match &kind {
                    TokenKind::Ident(name) if self.is_deferred_scalar_call(name) => {
                        let Some(sig) = self.fn_sigs.get(name) else { return false; };
                        (sig.params.len(), None)
                    }
                    TokenKind::Intrinsic(name) if self.is_deferred_scalar_intrinsic(name) => match name.as_str() {
                        "abs" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse" | "likely" | "unlikely" | "black_box" | "sqrt" | "fast_math" => (1, None),
                        "rotl" | "rotr" | "min" | "max" | "sat_add" | "sat_sub" | "wrap_add" | "wrap_sub" | "wrap_mul"
                        | "overflow_add" | "overflow_sub" | "overflow_mul" | "div_trunc" | "div_floor" | "div_exact" | "mod_floor" | "mul_hi64" | "umul_hi64" => (2, None),
                        "clamp" | "fma" => (3, None),
                        "select" => (3, Some(0)),
                        // These helpers are already materialized (enforced by
                        // is_deferred_scalar_intrinsic). mega_helper returns
                        // comptime only when every argument is comptime.
                        n if Self::is_generated_scalar_helper_intrinsic(n) => {
                            let Some((min, max)) = Self::deferred_scalar_intrinsic_parameters(n) else { return false; };
                            if min != max { return false; }
                            (min, None)
                        }
                        _ => return false,
                    },
                    _ => return false,
                };
                if arity == 0 || arity > 128 || !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::LParen) { return false; }
                let is_select = matches!(&kind, TokenKind::Intrinsic(name) if name == "select");
                let mut saw_runtime = false;
                let mut select_runtime = [false; 3];
                let mut select_literal = None;
                for i in 0..arity {
                    let Some(left) = budget.checked_sub(1) else { return false; };
                    *budget = left;
                    if i > 0 && !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Comma) { return false; }
                    let Ok(start) = scan.peek().map(|t| t.span.start) else { return false; };
                    let Some(mut end) = crate::lazy_syntax::expression_end(scan) else { return false; };
                    let Ok(boundary) = end.peek().cloned() else { return false; };
                    if !matches!(boundary.kind, TokenKind::Comma | TokenKind::RParen) { return false; }
                    let arg = end.source_slice(start, boundary.span.start);
                    if is_select && i == 0 {
                        let mut literal = Lexer::new(arg);
                        select_literal = match (literal.next_token(), literal.next_token()) {
                            (Ok(t), Ok(end)) if end.kind == TokenKind::Eof => match t.kind {
                                TokenKind::True => Some(true),
                                TokenKind::False => Some(false),
                                _ => None,
                            },
                            _ => None,
                        };
                    }
                    if arg.contains(marker) && (is_select || !saw_runtime)
                        && (is_select || runtime_position.map_or(true, |position| position == i))
                        && self.runtime_marker_flows_through_calls(arg, marker, depth + 1, budget) {
                        if is_select { select_runtime[i] = true; }
                        else { saw_runtime = true; }
                    }
                    scan = end;
                }
                if is_select {
                    // A runtime condition produces a runtime Select. For a
                    // comptime condition, both branches being runtime is safe;
                    // for a literal condition only its chosen branch matters.
                    saw_runtime = select_runtime[0] || (select_runtime[1] && select_runtime[2])
                        || match select_literal {
                            Some(true) => select_runtime[1],
                            Some(false) => select_runtime[2],
                            None => false,
                        };
                }
                saw_runtime && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::RParen)
                    && matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Eof)
            }
            _ => false,
        }
    }

    // Mask validated typed calls in a scalar argument before capturing its
    // remaining bindings. Only known scalar calls and numeric intrinsics may
    // surround a typed call; other constructs may reinterpret their arguments.
    fn capture_composed_typed_argument(&self, source: &str, params: &[(String, Type, usize)], locals: &[String], refs: &mut DeferredScalarRefs, remaining: &mut usize, depth: usize, max_depth: usize) -> Option<bool> {
        let mut scan = Lexer::new(source);
        let mut unsafe_parens = Vec::new();
        let mut previous_call_is_safe = None;
        const RUNTIME_MARKER: &str = "__golda_runtime_proof_marker_2147483647";
        let marker_available = !source.contains(RUNTIME_MARKER);
        let mut masked = String::new();
        let mut proof_source = String::new();
        let mut segment_start = 0;
        let mut proof_segment_start = 0;
        let mut complete = false;
        let mut typed_count = 0usize;
        let mut runtime_markers = 0usize;
        let mut runtime_result_chain = true;
        for _ in 0..1024 {
            let token = scan.next_token().ok()?;
            if token.kind == TokenKind::Eof {
                if !unsafe_parens.is_empty() { return None; }
                masked.push_str(scan.source_slice(segment_start, token.span.start));
                proof_source.push_str(scan.source_slice(proof_segment_start, token.span.start));
                complete = true;
                break;
            }
            if let TokenKind::Intrinsic(name) = &token.kind {
                if matches!(self.user_at_fns.get(name), Some(UserAtFnDef::Typed { .. })) {
                    if unsafe_parens.iter().any(|&v| v) { return None; }
                    masked.push_str(scan.source_slice(segment_start, token.span.start));
                    masked.push_str(" 0 ");
                    proof_source.push_str(scan.source_slice(proof_segment_start, token.span.start));
                    proof_source.push(' ');
                    proof_source.push_str(RUNTIME_MARKER);
                    proof_source.push(' ');
                    self.capture_existing_typed_runtime_call(name, &mut scan, params, locals, refs, remaining, depth + 1, max_depth)?;
                    typed_count += 1;
                    runtime_markers += 1;
                    segment_start = scan.peek().ok()?.span.start;
                    proof_segment_start = segment_start;
                    previous_call_is_safe = None;
                    continue;
                }
            }
            // Caller parameters are runtime before any control-flow refinement.
            // Previous locals cannot prove runtime, even if they shadow a name.
            if let TokenKind::Ident(ref name) = token.kind {
                if params.iter().any(|(param, _, _)| param == name) && !locals.contains(name)
                    && !matches!(scan.peek(), Ok(t) if t.kind == TokenKind::LParen) {
                    proof_source.push_str(scan.source_slice(proof_segment_start, token.span.start));
                    proof_source.push(' ');
                    proof_source.push_str(RUNTIME_MARKER);
                    proof_source.push(' ');
                    proof_segment_start = token.span.end;
                    runtime_markers += 1;
                }
            }
            match token.kind {
                TokenKind::LParen => {
                    if typed_count != 0 { runtime_result_chain = false; }
                    unsafe_parens.push(previous_call_is_safe == Some(false));
                }
                TokenKind::RParen => {
                    if typed_count != 1 { runtime_result_chain = false; }
                    unsafe_parens.pop()?;
                }
                TokenKind::Ident(ref name) if typed_count == 0
                    && matches!(scan.peek(), Ok(t) if t.kind == TokenKind::LParen)
                    && self.is_deferred_scalar_call(name)
                    && self.fn_sigs.get(name).is_some_and(|sig| sig.params.len() == 1) => {},
                TokenKind::Intrinsic(ref name) if typed_count == 0
                    && matches!(scan.peek(), Ok(t) if t.kind == TokenKind::LParen)
                    && matches!(name.as_str(), "abs" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse" | "likely" | "unlikely" | "black_box" | "fast_math")
                    && self.is_deferred_scalar_intrinsic(name) => {},
                _ => { runtime_result_chain = false; },
            }
            previous_call_is_safe = if self.is_grouped_typed_query_container(&token.kind, &scan) {
                Some(true)
            } else { self.is_safe_typed_call_container(&token.kind) };
        }
        if !complete { return None; }
        let scopes = vec![params.iter().map(|(name, _, _)| name.clone()).chain(locals.iter().cloned()).collect()];
        if !self.capture_assignment_template_expr(&masked, &scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return None; }
        // A checked typed runtime call returns ExprOut with no comptime value.
        // Grouping, audited scalar operators, known scalar calls and selected
        // intrinsics preserve that fact. Other constructs may fold a runtime
        // input, so the bounded proof must inspect each enclosing expression.
        Some((typed_count == 1 && runtime_result_chain) || (runtime_markers > 0 && marker_available
            && self.runtime_marker_flows_through_calls(&proof_source, RUNTIME_MARKER, 0, &mut 256)))
    }

    // Validate a call to an already instantiated typed runtime function. A
    // parameter-dependent scalar argument or an independently proven nested
    // runtime typed result (possibly through grouping or selected unary calls)
    // proves it cannot take the CTFE path. Other intrinsic expressions may
    // produce comptime values and do not prove it.
    fn capture_existing_typed_runtime_call(&self, name: &str, scan: &mut Lexer, params: &[(String, Type, usize)], locals: &[String], refs: &mut DeferredScalarRefs, remaining: &mut usize, depth: usize, max_depth: usize) -> Option<()> {
        if depth > max_depth { return None; }
        *remaining = remaining.checked_sub(1)?;
        let Some(UserAtFnDef::Typed { params: typed_params, force_comptime: false, runtime_fn_cache: Some(runtime), .. }) = self.user_at_fns.get(name) else { return None; };
        if typed_params.is_empty() || typed_params.len() > 128 || !self.fn_sigs.contains_key(runtime) { return None; }
        let sig = self.fn_sigs.get(runtime)?;
        let static_mask: Vec<_> = typed_params.iter().map(|p| p.2).collect();
        if sig.comptime_params != static_mask || sig.params.len() != typed_params.len() { return None; }
        if scan.next_token().ok()?.kind != TokenKind::LParen { return None; }
        let mut has_runtime_argument = false;
        let mut static_values = Vec::new();
        for (i, typed_param) in typed_params.iter().enumerate() {
            if i > 0 && scan.next_token().ok()?.kind != TokenKind::Comma { return None; }
            let start = scan.peek().ok()?.span.start;
            let mut end = crate::lazy_syntax::expression_end(scan.clone())?;
            let boundary = end.peek().ok()?.clone();
            if !matches!(boundary.kind, TokenKind::Comma | TokenKind::RParen) { return None; }
            let source = end.source_slice(start, boundary.span.start);
            if typed_param.2 {
                // Accept literal integers and booleans or a captured scalar
                // constant that cannot be shadowed by a parameter or local.
                // Do not interpret expressions or interpolated strings.
                let mut literal = Lexer::new(source);
                let value = match literal.next_token().ok()?.kind {
                    TokenKind::Int(v) => crate::futamura::StaticVal::Int(v),
                    TokenKind::True => crate::futamura::StaticVal::Bool(true),
                    TokenKind::False => crate::futamura::StaticVal::Bool(false),
                    TokenKind::Ident(ref name) if self.deferred_constants.is_none()
                        && !params.iter().any(|(p, _, _)| p == name) && !locals.contains(name)
                        && self.capture_scalar_constant(name, &mut refs.constants) =>
                        Self::comptime_to_static_val(refs.constants.get(name)?)?,
                    TokenKind::Minus => match literal.next_token().ok()?.kind {
                        TokenKind::Int(v) => crate::futamura::StaticVal::Int(v.checked_neg()?),
                        _ => return None,
                    },
                    _ => return None,
                };
                if literal.next_token().ok()?.kind != TokenKind::Eof { return None; }
                static_values.push(value);
                *scan = end;
                continue;
            }
            // Some intrinsics produce comptime results even from runtime input.
            // Capture the expression, and prove runtime only through audited
            // operations that preserve non-comptime values.
            let mut probe = Lexer::new(source);
            let mut has_intrinsic = false;
            let mut probe_finished = false;
            for _ in 0..1024 {
                match probe.next_token().ok()?.kind {
                    TokenKind::Eof => { probe_finished = true; break; }
                    TokenKind::Intrinsic(_) => has_intrinsic = true,
                    _ => {},
                }
            }
            if !probe_finished { return None; }
            if has_intrinsic {
                // A direct nested runtime typed result, optionally grouped or
                // passed through known scalar calls or selected unary intrinsics,
                // proves runtime. Other expressions may fold runtime inputs.
                has_runtime_argument |= self.capture_composed_typed_argument(source, params, locals, refs, remaining, depth, max_depth)?;
                *scan = end;
                continue;
            }
            let mut expr = Lexer::new(source);
            let mut finished = false;
            for _ in 0..1024 {
                match expr.next_token().ok()?.kind {
                    TokenKind::Eof => { finished = true; break; }
                    TokenKind::Ident(name) if matches!(expr.peek(), Ok(t) if t.kind == TokenKind::LParen) => {
                        if !self.is_deferred_scalar_call(&name) { return None; }
                        refs.calls.insert(name);
                    }
                    TokenKind::Ident(arg) if params.iter().any(|(name, _, _)| name == &arg)
                        && !matches!(expr.peek(), Ok(t) if t.kind == TokenKind::LParen) => has_runtime_argument = true,
                    TokenKind::Ident(arg) if locals.contains(&arg)
                        && !matches!(expr.peek(), Ok(t) if t.kind == TokenKind::LParen) => {},
                    TokenKind::Ident(arg) if !matches!(expr.peek(), Ok(t) if t.kind == TokenKind::LParen)
                        && self.capture_scalar_constant(&arg, &mut refs.constants) => {},
                    TokenKind::Amp | TokenKind::Comma => {},
                    ref kind if Self::scalar_expression_token(kind) => {},
                    _ => return None,
                }
            }
            if !finished { return None; }
            *scan = end;
        }
        if !has_runtime_argument || scan.next_token().ok()?.kind != TokenKind::RParen { return None; }
        if !static_values.is_empty() {
            // Mixed calls normally generate a visible Futamura function. A
            // lazy caller may only reuse a projection created earlier, so it
            // cannot change declaration order or @has_fn results.
            let hash = crate::futamura::StaticVal::fnv1a_hash_slice(&static_values);
            let key = format!("{runtime}:{static_mask:?}:{hash:016x}");
            let target = self.futamura_cache.get(&key)?;
            if !self.fn_sigs.contains_key(target) { return None; }
        }
        Some(())
    }

    // Eligible bodies contain a single return expression. Mask each validated
    // runtime call before capturing surrounding references, without executing or
    // instantiating anything during the speculative scan.
    fn skip_existing_typed_runtime_body(&mut self, params: &[(String, Type, usize)], locals: &[String], max_depth: usize) -> Option<DeferredScalarRefs> {
        let mut scan = self.lexer.clone();
        if scan.next_token().ok()?.kind != TokenKind::LBrace { return None; }
        if scan.next_token().ok()?.kind != TokenKind::Return { return None; }
        let mut expression_end = crate::lazy_syntax::expression_end(scan.clone())?;
        let expression_boundary = expression_end.peek().ok()?.clone();
        let first = scan.peek().ok()?.clone();
        if first.had_newline || expression_boundary.span.start.saturating_sub(first.span.start) > 32768 { return None; }
        let scopes = vec![params.iter().map(|(name, _, _)| name.clone()).chain(locals.iter().cloned()).collect()];
        let mut refs = DeferredScalarRefs {
            calls: HashSet::new(), constants: HashMap::new(), local_types: HashMap::new(),
            value_query_names: HashSet::new(), needs_decl_context: false,
        };
        let mut parens_are_unsafe_calls = Vec::new();
        let mut previous_call_is_safe = None;
        let mut masked = String::new();
        let mut segment_start = first.span.start;
        let mut call_count = 0usize;
        let mut remaining_calls = 16usize;
        let mut complete = false;
        for _ in 0..1024 {
            let token = scan.peek().ok()?.clone();
            if token.span.start >= expression_boundary.span.start { complete = true; break; }
            let token = scan.next_token().ok()?;
            if let TokenKind::Intrinsic(name) = &token.kind {
                if matches!(self.user_at_fns.get(name), Some(UserAtFnDef::Typed { .. })) {
                    if parens_are_unsafe_calls.iter().any(|&unsafe_call| unsafe_call) || call_count >= 16 { return None; }
                    masked.push_str(scan.source_slice(segment_start, token.span.start));
                    masked.push_str(" 0 ");
                    self.capture_existing_typed_runtime_call(name, &mut scan, params, locals, &mut refs, &mut remaining_calls, 1, max_depth)?;
                    segment_start = scan.peek().ok()?.span.start;
                    call_count += 1;
                    previous_call_is_safe = None;
                    continue;
                }
            }
            match &token.kind {
                TokenKind::LParen => parens_are_unsafe_calls.push(previous_call_is_safe == Some(false)),
                TokenKind::RParen => { parens_are_unsafe_calls.pop()?; },
                _ => {},
            }
            previous_call_is_safe = if self.is_grouped_typed_query_container(&token.kind, &scan) {
                Some(true)
            } else { self.is_safe_typed_call_container(&token.kind) };
        }
        if !complete || call_count == 0 || !parens_are_unsafe_calls.is_empty() || segment_start > expression_boundary.span.start { return None; }
        masked.push_str(scan.source_slice(segment_start, expression_boundary.span.start));
        if !self.capture_assignment_template_expr(&masked, &scopes, &mut refs.constants, &mut refs.calls, &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context) { return None; }
        scan = expression_end;
        if matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Semi) { scan.next_token().ok()?; }
        if scan.next_token().ok()?.kind != TokenKind::RBrace { return None; }
        self.lexer.restore_cursor(scan.save_cursor());
        Some(refs)
    }

    // The synthetic return reuses the same conservative typed-call scanner for
    // initializers and final returns. Its lexer is always restored on failure.
    fn capture_typed_prefix_expression(&mut self, source: &str, params: &[(String, Type, usize)], locals: &[String], max_depth: usize) -> Option<DeferredScalarRefs> {
        if !source.contains('@') { return None; }
        let mut lexer = Lexer::new(source);
        let mut has_typed = false;
        let mut finished = false;
        for _ in 0..1024 {
            match lexer.next_token().ok()?.kind {
                TokenKind::Eof => { finished = true; break; }
                TokenKind::Intrinsic(n) if matches!(self.user_at_fns.get(&n), Some(UserAtFnDef::Typed { .. })) => has_typed = true,
                // Unexpanded template bodies may refer to previous locals.
                TokenKind::Intrinsic(n) if !locals.is_empty() && matches!(self.user_at_fns.get(&n), Some(UserAtFnDef::Template { .. })) => return None,
                _ => {},
            }
        }
        if !finished || !has_typed { return None; }
        let fake = format!("{{ return {source} }}");
        let original = std::mem::replace(&mut self.lexer, Lexer::new(&fake));
        let result = self.skip_existing_typed_runtime_body(params, locals, max_depth);
        self.lexer = original;
        result
    }

    // Recognize bounded straight-line typed-call templates without actually
    // expanding them or changing the real hygiene counter. Assignments,
    // control flow and ambiguous arguments stay on the eager path.
    fn capture_typed_statement_wrapper(&mut self, scan: &Lexer, params: &[(String, Type, usize)], locals: &[String]) -> Option<(Lexer, DeferredScalarRefs)> {
        let mut state = TypedWrapperScan { stack: Vec::new(), token_budget: 4096, byte_budget: 131072, statements: 0 };
        self.capture_typed_statement_wrapper_inner(scan, params, locals, &mut state)
    }

    fn capture_typed_statement_wrapper_inner(&mut self, scan: &Lexer, params: &[(String, Type, usize)], locals: &[String], state: &mut TypedWrapperScan) -> Option<(Lexer, DeferredScalarRefs)> {
        let mut probe = scan.clone();
        let TokenKind::Intrinsic(name) = probe.next_token().ok()?.kind else { return None; };
        // The final typed invocation itself consumes one expansion-depth
        // slot, so at most 15 template wrappers can surround it.
        if state.stack.len() >= 15 || state.stack.contains(&name) { return None; }
        state.stack.push(name);
        let result = self.capture_typed_statement_wrapper_body(scan, params, locals, state);
        state.stack.pop();
        result
    }

    fn capture_typed_statement_wrapper_body(&mut self, scan: &Lexer, params: &[(String, Type, usize)], locals: &[String], state: &mut TypedWrapperScan) -> Option<(Lexer, DeferredScalarRefs)> {
        let mut call = scan.clone();
        let TokenKind::Intrinsic(name) = call.next_token().ok()?.kind else { return None; };
        let Some(UserAtFnDef::Template { params: template_params, body_src, is_expr: false }) = self.user_at_fns.get(&name).cloned() else { return None; };
        if template_params.len() > 128 || body_src.len() > 8192 || call.next_token().ok()?.kind != TokenKind::LParen { return None; }
        let mut args = Vec::new();
        let mut budget = 1024usize;
        while !matches!(call.peek(), Ok(t) if t.kind == TokenKind::RParen) {
            let mut parts = Vec::new();
            let mut depth = 0usize;
            loop {
                let next = call.peek().ok()?;
                if depth == 0 && matches!(next.kind, TokenKind::Comma | TokenKind::RParen) { break; }
                budget = budget.checked_sub(1)?;
                state.token_budget = state.token_budget.checked_sub(1)?;
                let token = call.next_token().ok()?;
                match token.kind {
                    TokenKind::LParen => { depth = depth.checked_add(1)?; if depth > 64 { return None; } }
                    TokenKind::RParen if depth > 0 => depth -= 1,
                    TokenKind::Eof | TokenKind::LBrace | TokenKind::RBrace | TokenKind::LBracket | TokenKind::RBracket => return None,
                    _ => {},
                }
                parts.push(Self::token_to_source(&token.kind));
            }
            if parts.is_empty() { return None; }
            args.push(parts.join(" "));
            if args.len() > template_params.len() { return None; }
            if matches!(call.peek(), Ok(t) if t.kind == TokenKind::Comma) { call.next_token().ok()?; }
            else { break; }
        }
        if args.len() != template_params.len() || call.next_token().ok()?.kind != TokenKind::RParen { return None; }
        let boundary = call.peek().ok()?.clone();
        if !boundary.had_newline && !matches!(boundary.kind, TokenKind::Semi | TokenKind::RBrace) { return None; }
        let mut body = Lexer::new(&body_src);
        let mut pieces = Vec::new();
        let mut expanded_bytes = 0usize;
        let mut closed = false;
        for _ in 0..1024 {
            state.token_budget = state.token_budget.checked_sub(1)?;
            let token = body.next_token().ok()?;
            if token.kind == TokenKind::Eof { closed = true; break; }
            if token.had_newline {
                expanded_bytes = expanded_bytes.checked_add(2)?;
                state.byte_budget = state.byte_budget.checked_sub(2)?;
                if expanded_bytes > 32768 { return None; }
                pieces.push("\n".to_owned());
            }
            let piece = match &token.kind {
                TokenKind::Ident(n) if template_params.contains(n) => args[template_params.iter().position(|p| p == n)?].clone(),
                _ => Self::token_to_source(&token.kind),
            };
            expanded_bytes = expanded_bytes.checked_add(piece.len() + 1)?;
            state.byte_budget = state.byte_budget.checked_sub(piece.len() + 1)?;
            if expanded_bytes > 32768 { return None; }
            pieces.push(piece);
        }
        if !closed { return None; }
        let expanded = pieces.join(" ");
        if expanded.len() > 32768 { return None; }
        let mut lex = Lexer::new(&expanded);
        if lex.next_token().ok()?.kind != TokenKind::LBrace { return None; }
        let mut refs = DeferredScalarRefs { calls: HashSet::new(), constants: HashMap::new(), local_types: HashMap::new(), value_query_names: HashSet::new(), needs_decl_context: false };
        let mut captured = false;
        let mut block_depth = 1usize;
        loop {
            let first = lex.peek().ok()?.clone();
            if first.kind == TokenKind::RBrace {
                lex.next_token().ok()?;
                block_depth = block_depth.checked_sub(1)?;
                if block_depth == 0 { break; }
                continue;
            }
            if first.kind == TokenKind::LBrace {
                block_depth = block_depth.checked_add(1)?;
                if block_depth > 32 { return None; }
                lex.next_token().ok()?;
                continue;
            }
            if first.kind == TokenKind::Semi { lex.next_token().ok()?; continue; }
            state.statements = state.statements.checked_add(1)?;
            if state.statements > 128 { return None; }
            let (mut end, found) = match &first.kind {
                TokenKind::Intrinsic(inner) if matches!(self.user_at_fns.get(inner), Some(UserAtFnDef::Typed { .. })) => {
                    let mut end = crate::lazy_syntax::expression_end(lex)?;
                    let expr_end = end.peek().ok()?.clone();
                    let source = &expanded[first.span.start as usize..expr_end.span.start as usize];
                    let found = self.capture_typed_prefix_expression(source, params, locals, 16 - state.stack.len())?;
                    captured = true;
                    (end, found)
                }
                TokenKind::Intrinsic(inner) if matches!(self.user_at_fns.get(inner), Some(UserAtFnDef::Template { is_expr: false, .. })) => {
                    let result = self.capture_typed_statement_wrapper_inner(&lex, params, locals, state)?;
                    captured = true;
                    result
                }
                TokenKind::Intrinsic(_) | TokenKind::Ident(_) if matches!(&first.kind, TokenKind::Intrinsic(_) ) || matches!(&first.kind, TokenKind::Ident(name) if self.is_deferred_scalar_call(name)) => {
                    let mut end = crate::lazy_syntax::expression_end(lex)?;
                    let expr_end = end.peek().ok()?.clone();
                    let source = &expanded[first.span.start as usize..expr_end.span.start as usize];
                    if let Some(found) = self.capture_typed_prefix_expression(source, params, locals, 16 - state.stack.len()) {
                        captured = true;
                        (end, found)
                    } else {
                        // A failed typed-call proof must never fall through to
                        // the more general scanner (which can consume whole
                        // intrinsic arguments for reflection and type queries).
                        let mut probe = Lexer::new(source);
                        let mut finished = false;
                        for _ in 0..1024 {
                            match probe.next_token().ok()?.kind {
                                TokenKind::Eof => { finished = true; break; }
                                TokenKind::Intrinsic(n) if matches!(self.user_at_fns.get(&n), Some(UserAtFnDef::Typed { .. })) => return None,
                                _ => {},
                            }
                        }
                        if !finished { return None; }
                        let scopes = vec![params.iter().map(|(name, _, _)| name.clone()).chain(locals.iter().cloned()).collect()];
                        let mut found = DeferredScalarRefs { calls: HashSet::new(), constants: HashMap::new(), local_types: HashMap::new(), value_query_names: HashSet::new(), needs_decl_context: false };
                        if !self.capture_assignment_template_expr(source, &scopes, &mut found.constants, &mut found.calls, &mut found.local_types, &mut found.value_query_names, &mut found.needs_decl_context) { return None; }
                        (end, found)
                    }
                }
                _ => return None,
            };
            let boundary = end.peek().ok()?.clone();
            if boundary.kind == TokenKind::Semi { end.next_token().ok()?; }
            else if !boundary.had_newline && boundary.kind != TokenKind::RBrace { return None; }
            refs.calls.extend(found.calls);
            refs.constants.extend(found.constants);
            refs.local_types.extend(found.local_types);
            refs.value_query_names.extend(found.value_query_names);
            refs.needs_decl_context |= found.needs_decl_context;
            lex = end;
        }
        if !captured || lex.next_token().ok()?.kind != TokenKind::Eof { return None; }
        Some((call, refs))
    }

    // Scan a bounded straight-line prefix of `let` bindings and typed calls.
    // Earlier locals must not shadow
    // parameters or captured declarations. Earlier locals may be referenced,
    // but only an independent caller parameter can prove a call is runtime.
    // Mask only validated initializers, the final return, or the first control
    // header and let the ordinary preflight validate the entire resulting body.
    fn skip_typed_runtime_prefix(&mut self, params: &[(String, Type, usize)]) -> Option<DeferredScalarRefs> {
        let mut scan = self.lexer.clone();
        let start = scan.peek().ok()?.span.start;
        if scan.next_token().ok()?.kind != TokenKind::LBrace { return None; }
        let mut body_end = crate::lazy_syntax::body_end(self.lexer.clone())?;
        let end = body_end.peek().ok()?.span.start;
        if end.saturating_sub(start) > 32768 { return None; }
        let mut refs = DeferredScalarRefs { calls: HashSet::new(), constants: HashMap::new(), local_types: HashMap::new(), value_query_names: HashSet::new(), needs_decl_context: false };
        let mut ranges = Vec::new();
        let mut previous_locals: Vec<String> = Vec::new();
        let mut unsafe_scope = false;
        // Straight-line lets and validated typed expression statements may
        // alternate. Locals are recorded only after their initializer; any
        // assignment, unrelated statement or control flow ends this scan.
        let mut let_count = 0usize;
        for _ in 0..48 {
            if matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Let) {
                if let_count >= 32 { return None; }
                let_count += 1;
                scan.next_token().ok()?;
                if matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Mut) { scan.next_token().ok()?; }
                let TokenKind::Ident(name) = scan.next_token().ok()?.kind else { return None; };
                if matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Colon) {
                    scan.next_token().ok()?;
                    if !matches!(scan.next_token().ok()?.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::Ident(_)) { return None; }
                }
                if scan.next_token().ok()?.kind != TokenKind::Eq { return None; }
                let init_start = scan.peek().ok()?.span.start;
                let mut init_end = crate::lazy_syntax::expression_end(scan.clone())?;
                let boundary = init_end.peek().ok()?.clone();
                if !boundary.had_newline && !matches!(boundary.kind, TokenKind::Semi | TokenKind::RBrace) { return None; }
                let init = self.lexer.source_slice(init_start, boundary.span.start).to_owned();
                let init_refs = self.capture_typed_prefix_expression(&init, params, &previous_locals, 16);
                if let Some(found) = init_refs {
                    if unsafe_scope { return None; }
                    if ranges.len() >= 16 { return None; }
                    let masked_end = if boundary.had_newline {
                        init_start.checked_add(u32::try_from(init.trim_end().len()).ok()?)?
                    } else { boundary.span.start };
                    ranges.push((init_start, masked_end));
                    refs.calls.extend(found.calls);
                    refs.constants.extend(found.constants);
                    refs.local_types.extend(found.local_types);
                    refs.value_query_names.extend(found.value_query_names);
                    refs.needs_decl_context |= found.needs_decl_context;
                }
                // A local may shadow free bindings hidden inside an intrinsic or a
                // called template, so fail closed rather than resolve it as a global.
                unsafe_scope |= params.iter().any(|(p, _, _)| p == &name)
                    || self.consts.contains_key(&name) || self.fn_sigs.contains_key(&name)
                    || self.generic_fns.contains_key(&name) || self.macros.contains_key(&name)
                    || self.struct_names.contains(&name) || self.type_param_env.contains_key(&name)
                    || self.enums.iter().any(|e| e.name == name) || self.devices.iter().any(|d| d.name == name)
                    || Type::parse_zig_width_type(&name).ok().flatten().is_some()
                    || crate::std_catalog::find_module_defining_type(&name).is_some();
                previous_locals.push(name);
                scan = init_end;
                while matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Semi) { scan.next_token().ok()?; }
                continue;
            }
            if !matches!(scan.peek(), Ok(t) if matches!(t.kind, TokenKind::Intrinsic(_))) { break; }
            let first = scan.peek().ok()?.clone();
            if let Some((mut end, found)) = self.capture_typed_statement_wrapper(&scan, params, &previous_locals) {
                if unsafe_scope || ranges.len() >= 16 { return None; }
                let boundary = end.peek().ok()?.clone();
                // Preserve trailing whitespace/newlines between statements.
                let source = self.lexer.source_slice(first.span.start, boundary.span.start);
                let masked_end = first.span.start.checked_add(u32::try_from(source.trim_end().len()).ok()?)?;
                ranges.push((first.span.start, masked_end));
                refs.calls.extend(found.calls);
                refs.constants.extend(found.constants);
                refs.local_types.extend(found.local_types);
                refs.value_query_names.extend(found.value_query_names);
                refs.needs_decl_context |= found.needs_decl_context;
                if boundary.kind == TokenKind::Semi { end.next_token().ok()?; }
                else if !boundary.had_newline { break; }
                scan = end;
                continue;
            }
            let mut expr_end = crate::lazy_syntax::expression_end(scan.clone())?;
            let boundary = expr_end.peek().ok()?.clone();
            if !boundary.had_newline && !matches!(boundary.kind, TokenKind::Semi | TokenKind::RBrace) { break; }
            let source = self.lexer.source_slice(first.span.start, boundary.span.start).to_owned();
            // Keep the whitespace separating newline-terminated statements in
            // the masked body, including when it follows a trailing comment.
            let masked_end = if boundary.had_newline {
                first.span.start.checked_add(u32::try_from(source.trim_end().len()).ok()?)?
            } else { boundary.span.start };
            let Some(found) = self.capture_typed_prefix_expression(&source, params, &previous_locals, 16) else { break; };
            if unsafe_scope || ranges.len() >= 16 { return None; }
            ranges.push((first.span.start, masked_end));
            refs.calls.extend(found.calls);
            refs.constants.extend(found.constants);
            refs.local_types.extend(found.local_types);
            refs.value_query_names.extend(found.value_query_names);
            refs.needs_decl_context |= found.needs_decl_context;
            if boundary.kind == TokenKind::Semi { expr_end.next_token().ok()?; }
            else if !boundary.had_newline { break; }
            scan = expr_end;
        }
        // The first control header after the straight-line prefix is evaluated before
        // branch narrowing or loop-variable binding. Later headers are excluded:
        // equality facts can turn an immutable runtime parameter into comptime.
        if matches!(scan.peek(), Ok(t) if matches!(t.kind, TokenKind::If | TokenKind::While | TokenKind::For)) {
            let mut header = scan.clone();
            let kind = header.next_token().ok()?.kind;
            let bounds = if kind == TokenKind::For {
                if !matches!(header.next_token().ok()?.kind, TokenKind::Ident(_)) || header.next_token().ok()?.kind != TokenKind::In { return None; }
                2
            } else { 1 };
            for index in 0..bounds {
                let first = header.peek().ok()?.clone();
                let mut expr_end = crate::lazy_syntax::expression_end(header)?;
                let boundary = expr_end.peek().ok()?.clone();
                if index + 1 < bounds {
                    if !matches!(boundary.kind, TokenKind::DotDot | TokenKind::DotDotEq) { return None; }
                } else if boundary.kind != TokenKind::LBrace { return None; }
                let source = self.lexer.source_slice(first.span.start, boundary.span.start).to_owned();
                if let Some(found) = self.capture_typed_prefix_expression(&source, params, &previous_locals, 16) {
                    // A trailing bare name before `{` can later resolve as a
                    // struct literal; masking it must not hide that ambiguity.
                    if unsafe_scope || ranges.len() >= 16 || (index + 1 == bounds && Self::scalar_source_may_end_in_bare_name(&source)) { return None; }
                    ranges.push((first.span.start, boundary.span.start));
                    refs.calls.extend(found.calls);
                    refs.constants.extend(found.constants);
                    refs.local_types.extend(found.local_types);
                    refs.value_query_names.extend(found.value_query_names);
                    refs.needs_decl_context |= found.needs_decl_context;
                }
                header = expr_end;
                if index + 1 < bounds { header.next_token().ok()?; }
            }
        }
        // A final return may reference the same preceding locals. Only mask a
        // complete return at the end of the body; other statements remain on
        // the ordinary preflight path.
        if matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Return) {
            let mut tail = scan.clone();
            tail.next_token().ok()?;
            let first = tail.peek().ok()?.clone();
            if !first.had_newline && !matches!(first.kind, TokenKind::Semi | TokenKind::RBrace | TokenKind::Eof) {
                let mut expr_end = crate::lazy_syntax::expression_end(tail)?;
                let boundary = expr_end.peek().ok()?.clone();
                if matches!(boundary.kind, TokenKind::Semi) { expr_end.next_token().ok()?; }
                if matches!(expr_end.peek(), Ok(t) if t.kind == TokenKind::RBrace) {
                    let source = self.lexer.source_slice(first.span.start, boundary.span.start).to_owned();
                    if let Some(found) = self.capture_typed_prefix_expression(&source, params, &previous_locals, 16) {
                        if unsafe_scope || ranges.len() >= 16 { return None; }
                        ranges.push((first.span.start, boundary.span.start));
                        refs.calls.extend(found.calls);
                        refs.constants.extend(found.constants);
                        refs.local_types.extend(found.local_types);
                        refs.value_query_names.extend(found.value_query_names);
                        refs.needs_decl_context |= found.needs_decl_context;
                    }
                }
            }
        }
        if ranges.is_empty() { return None; }
        let mut masked = String::new();
        let mut segment = start;
        for (lo, hi) in ranges {
            masked.push_str(self.lexer.source_slice(segment, lo));
            masked.push_str(" 0 ");
            segment = hi;
        }
        masked.push_str(self.lexer.source_slice(segment, end));
        let original = std::mem::replace(&mut self.lexer, Lexer::new(&masked));
        let remaining_refs = self.skip_scalar_body_general(params);
        self.lexer = original;
        let other = remaining_refs?;
        refs.calls.extend(other.calls);
        refs.constants.extend(other.constants);
        refs.local_types.extend(other.local_types);
        refs.value_query_names.extend(other.value_query_names);
        refs.needs_decl_context |= other.needs_decl_context;
        self.lexer.restore_cursor(body_end.save_cursor());
        Some(refs)
    }

    // Restrict early preparation to primitive signatures and a single scalar
    // return. Other typed bodies may depend on caller state, expand templates,
    // or have effects while being parsed and require the normal eager path.
    fn first_typed_helper_is_context_safe(&self, params: &[(String, String, bool)], ret: &Option<String>, body: &str) -> bool {
        let primitive = |src: &str| {
            let mut lexer = Lexer::new(src);
            matches!(lexer.next_token(), Ok(t) if matches!(t.kind, TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr))
                && matches!(lexer.next_token(), Ok(t) if t.kind == TokenKind::Eof)
        };
        if !params.iter().all(|(_, ty, _)| primitive(ty)) || !ret.as_ref().is_some_and(|ty| primitive(ty)) { return false; }
        let mut scan = Lexer::new(body);
        if !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::LBrace)
            || !matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Return) { return false; }
        let mut end = match crate::lazy_syntax::expression_end(scan.clone()) { Some(end) => end, None => return false };
        let boundary = match end.peek() { Ok(t) => t.span.start, Err(_) => return false };
        let mut count = 0usize;
        loop {
            let token = match scan.next_token() { Ok(t) => t, Err(_) => return false };
            if token.span.start >= boundary { break; }
            count += 1;
            if count > 1024 { return false; }
            match token.kind {
                TokenKind::Ident(ref name) if !matches!(scan.peek(), Ok(t) if t.kind == TokenKind::LParen)
                    && (params.iter().any(|p| &p.0 == name) || self.capture_scalar_constant(name, &mut HashMap::new())) => {},
                ref kind if Self::scalar_expression_token(kind) => {},
                _ => return false,
            }
        }
        if count == 0 { return false; }
        if matches!(end.peek(), Ok(t) if t.kind == TokenKind::Semi) && end.next_token().is_err() { return false; }
        matches!(end.next_token(), Ok(t) if t.kind == TokenKind::RBrace)
            && matches!(end.next_token(), Ok(t) if t.kind == TokenKind::Eof)
    }

    // A direct first typed call with only caller parameters has no argument
    // parsing effects and necessarily takes the runtime path. Prepare its
    // helper at the original declaration point, before deferring the caller.
    // This deliberately does not attempt speculative parsing of expressions,
    // nested calls, locals, or any other source that could have effects.
    fn prepare_direct_first_typed_runtime_call(&mut self, params: &[(String, Type, usize)]) -> Result<(), Diagnostic> {
        let candidate = (|| -> Option<(String, String, Span)> {
            let mut scan = self.lexer.clone();
            if scan.next_token().ok()?.kind != TokenKind::LBrace || scan.next_token().ok()?.kind != TokenKind::Return { return None; }
            let call = scan.next_token().ok()?;
            if call.had_newline { return None; }
            let TokenKind::Intrinsic(name) = call.kind else { return None; };
            let Some(UserAtFnDef::Typed { params: typed_params, ret_type_src, body_src, force_comptime: false, runtime_fn_cache: None, tail_src, .. }) = self.user_at_fns.get(&name) else { return None; };
            if typed_params.is_empty() || typed_params.len() > 128 || typed_params.iter().any(|p| p.2)
                || !self.first_typed_helper_is_context_safe(typed_params, ret_type_src, body_src)
                || self.fn_sigs.contains_key(&format!("__user_at_fn__{name}")) { return None; }
            if scan.next_token().ok()?.kind != TokenKind::LParen { return None; }
            for i in 0..typed_params.len() {
                if i > 0 && scan.next_token().ok()?.kind != TokenKind::Comma { return None; }
                let arg = scan.next_token().ok()?;
                if !matches!(arg.kind, TokenKind::Ident(ref n) if params.iter().any(|(p, _, _)| p == n)) { return None; }
            }
            if scan.next_token().ok()?.kind != TokenKind::RParen { return None; }
            if matches!(scan.peek(), Ok(t) if t.kind == TokenKind::Semi) { scan.next_token().ok()?; }
            if scan.next_token().ok()?.kind != TokenKind::RBrace { return None; }
            Some((name, tail_src.clone(), call.span))
        })();
        if let Some((name, tail, span)) = candidate {
            self.with_user_at_expansion(span, |this| this.ensure_typed_runtime_specialization(&name, &tail, None, span))?;
        }
        Ok(())
    }

    // This is a lexical eligibility check, not a replacement for parsing or
    // type checking. Unsupported names and call targets stay eager.
    fn skip_scalar_body(&mut self, params: &[(String, Type, usize)]) -> Option<DeferredScalarRefs> {
        // Neither typed fast path is eligible before any runtime specialization
        // exists. Avoid re-scanning ordinary bodies in the common case.
        if self.user_at_fns.values().any(|def| matches!(def, UserAtFnDef::Typed { force_comptime: false, runtime_fn_cache: Some(_), .. })) {
            if let Some(refs) = self.skip_existing_typed_runtime_body(params, &[], 16) { return Some(refs); }
            if let Some(refs) = self.skip_typed_runtime_prefix(params) { return Some(refs); }
        }
        self.skip_scalar_body_general(params)
    }

    fn skip_scalar_body_general(&mut self, params: &[(String, Type, usize)]) -> Option<DeferredScalarRefs> {
        let mut scan = self.lexer.clone();
        // The structural pass has no access to compiler semantics. If it does
        // not recognize a body, the ordinary parser remains authoritative.
        crate::lazy_syntax::body_end(scan.clone())?;
        let result = (|| -> Option<DeferredScalarRefs> {
            if scan.next_token().ok()?.kind != TokenKind::LBrace { return None; }
            let mut scopes: Vec<HashSet<String>> = vec![params.iter().map(|(n, _, _)| n.clone()).collect()];
            let mut calls = HashSet::new();
            let mut constants = HashMap::new();
            let mut local_types = HashMap::new();
            let mut value_query_names = HashSet::new();
            let mut needs_decl_context = false;
            // Keep delimiter validation independent of semantic analysis. A
            // mismatched delimiter must fall back to the regular parser even
            // when the function is never called.
            let mut delimiters = vec![TokenKind::LBrace];
            // A for variable is visible in the body, not in either range bound.
            // Defer introducing it until the header's opening brace.
            let mut loop_header: Option<(String, usize, bool)> = None;
            let mut pending_defer = false;
            let mut defer_braces = Vec::new();
            let mut previous_ident = false;
            let mut previous_operand = false;
            let mut previous_kind: Option<TokenKind> = None;
            loop {
                let statement_start = scan.clone();
                let token = scan.next_token().ok()?;
                if !defer_braces.is_empty() && matches!(token.kind, TokenKind::Return | TokenKind::Break | TokenKind::Continue | TokenKind::Defer | TokenKind::ErrDefer) { return None; }
                if pending_defer && token.kind != TokenKind::LBrace { return None; }
                if matches!(&token.kind, TokenKind::Intrinsic(n) if matches!(n.as_str(), "has_fn" | "has_const" | "has_type" | "option_or")) {
                    needs_decl_context = true;
                }
                // At unambiguous statement boundaries, recognize expression
                // statements and assignments independently of semantic checks.
                if loop_header.is_none() && delimiters.last() == Some(&TokenKind::LBrace)
                    && matches!(&previous_kind, None | Some(TokenKind::LBrace | TokenKind::RBrace | TokenKind::Semi))
                    && matches!(token.kind, TokenKind::Ident(_) | TokenKind::Intrinsic(_) | TokenKind::LParen
                        | TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False
                        | TokenKind::Minus | TokenKind::Not | TokenKind::Tilde) {
                    let mut syntax = crate::lazy_syntax::expression_statement_end(statement_start)?;
                    let boundary = syntax.peek().ok()?;
                    if !boundary.had_newline && !matches!(boundary.kind, TokenKind::Semi | TokenKind::RBrace) { return None; }
                }
                // These tokens cannot finish an expression. Fall back to the
                // parser at a statement/block boundary rather than silently
                // accepting an unused body with a missing operand.
                if matches!(token.kind, TokenKind::Semi | TokenKind::RBrace | TokenKind::RParen | TokenKind::Comma | TokenKind::LBrace)
                    && previous_kind.as_ref().is_some_and(|kind| matches!(kind,
                        TokenKind::Plus | TokenKind::Minus | TokenKind::Star | TokenKind::Slash | TokenKind::SafeDiv
                        | TokenKind::Percent | TokenKind::Amp | TokenKind::Pipe | TokenKind::Caret | TokenKind::Tilde
                        | TokenKind::Shl | TokenKind::Shr | TokenKind::And | TokenKind::Or | TokenKind::Not
                        | TokenKind::EqEq | TokenKind::NotEq | TokenKind::Lt | TokenKind::Le | TokenKind::Gt | TokenKind::Ge
                        | TokenKind::Eq | TokenKind::PlusEq | TokenKind::MinusEq | TokenKind::StarEq
                        | TokenKind::CaretEq | TokenKind::PipeEq | TokenKind::AmpEq)) {
                    return None;
                }
                if token.kind == TokenKind::LBrace && matches!(previous_kind, Some(TokenKind::If | TokenKind::While)) { return None; }
                let statement_position = loop_header.is_none() && delimiters.last() == Some(&TokenKind::LBrace)
                    && (matches!(&previous_kind, None | Some(TokenKind::LBrace | TokenKind::RBrace | TokenKind::Semi))
                        || (token.had_newline && previous_operand));
                previous_kind = Some(token.kind.clone());
                if let Some((_, depth, seen_range)) = loop_header.as_mut() {
                    match token.kind {
                        TokenKind::DotDot | TokenKind::DotDotEq if !*seen_range && previous_operand && delimiters.len() == *depth => *seen_range = true,
                        TokenKind::LBrace if *seen_range && previous_operand && delimiters.len() == *depth => {},
                        TokenKind::Ident(_) | TokenKind::Amp | TokenKind::Comma => {},
                        // The regular intrinsic/type-query match below still
                        // validates and captures the complete invocation.
                        TokenKind::Intrinsic(_) => {},
                        ref kind if Self::scalar_expression_token(kind) => {},
                        _ => return None,
                    }
                }
                if previous_ident && matches!(token.kind, TokenKind::LParen | TokenKind::Not) { return None; }
                // `&` is also unary borrow. Admit it only after a token that can
                // end an operand; a borrow must use the ordinary eager path.
                let unary_borrow = token.kind == TokenKind::Amp && !previous_operand;
                previous_ident = matches!(token.kind, TokenKind::Ident(_));
                previous_operand = matches!(token.kind, TokenKind::Ident(_) | TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_)
                    | TokenKind::True | TokenKind::False | TokenKind::RParen);
                match token.kind {
                    TokenKind::Amp if unary_borrow => {
                        if !Self::skip_deferred_borrow(&mut scan, &scopes) { return None; }
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::LBracket if self.skip_deferred_array_literal(&mut scan, &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::New if self.skip_deferred_struct_literal(&mut scan, &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Defer => { pending_defer = matches!(scan.peek(), Ok(t) if t.kind == TokenKind::LBrace); }
                    TokenKind::LBrace => {
                        delimiters.push(TokenKind::LBrace);
                        if pending_defer { defer_braces.push(delimiters.len()); pending_defer = false; }
                        let mut scope = HashSet::new();
                        if let Some((name, _, _)) = loop_header.take() { scope.insert(name); }
                        scopes.push(scope);
                    }
                    TokenKind::RBrace => {
                        if defer_braces.last() == Some(&delimiters.len()) { defer_braces.pop(); }
                        if delimiters.pop()? != TokenKind::LBrace { return None; }
                        scopes.pop()?;
                        if scopes.is_empty() { break; }
                    }
                    TokenKind::Dot if matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Await) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::LParen => delimiters.push(TokenKind::LParen),
                    TokenKind::RParen => {
                        if delimiters.pop()? != TokenKind::LParen { return None; }
                    }
                    TokenKind::Intrinsic(ref name) if statement_position && self.skip_assignment_user_template(name, &mut scan, &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_literal_dsl(name, &mut scan, &scopes, &mut constants, &mut calls) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_scalar_cast_prefix(name, &mut scan, &mut local_types) => {
                        delimiters.push(TokenKind::LParen);
                        previous_ident = false;
                        previous_operand = false;
                        previous_kind = Some(TokenKind::Comma);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_deferred_futamura_generator(name, &mut scan, &[], &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_deferred_cached_second_projection(name, &mut scan, &[], &scopes, &mut constants) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_deferred_cached_projection(name, &mut scan, &[], &scopes) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_deferred_local_meta(name, &mut scan, &[], &scopes) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_deferred_special_intrinsic(name, &mut scan, &[], &mut calls, &mut local_types, &mut needs_decl_context) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_simple_reflection(name, &mut scan, &mut local_types) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_simple_type_query(name, &mut scan, &scopes, &mut local_types, &mut constants, &mut value_query_names) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.skip_scalar_expression_type_query(name, &mut scan, &[], &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Intrinsic(ref name) if self.accepts_deferred_intrinsic(name, scan.clone(), &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {},
                    TokenKind::Ident(ref name) if self.skip_deferred_enum_variant(name, &mut scan, &mut local_types) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Ident(ref name) if self.skip_deferred_qualified_std(name, &mut scan) => {
                        previous_ident = false;
                    }
                    TokenKind::Ident(ref name) if self.skip_deferred_known_generic_call(name, &mut scan, &mut calls) => {
                        previous_ident = false;
                    }
                    TokenKind::Ident(ref name) if self.skip_deferred_known_inferred_generic_call(name, &mut scan, &mut calls) => {
                        previous_ident = false;
                    }
                    TokenKind::Ident(ref name) if scan.peek().ok()?.kind == TokenKind::LParen => {
                        if !self.is_deferred_scalar_call(name) && !self.is_deferred_aggregate_producer(name)
                            && !self.is_deferred_async_call(name) && !self.is_deferred_std_call(name, scan.clone()) { return None; }
                        calls.insert(name.clone());
                        previous_ident = false;
                    }
                    // The ordinary parser checks for a bare struct literal before
                    // local-name resolution. A struct introduced later could change
                    // the meaning of `if flag { ... }`; keep this case eager.
                    TokenKind::Ident(_) if scan.peek().ok()?.kind == TokenKind::LBrace => return None,
                    TokenKind::Ident(ref name) if scopes.iter().rev().any(|scope| scope.contains(name))
                        && self.skip_deferred_local_postfix(&mut scan, &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                        previous_ident = false;
                        previous_operand = true;
                        previous_kind = Some(TokenKind::RParen);
                    }
                    TokenKind::Ident(ref name) if scopes.iter().rev().any(|scope| scope.contains(name)) => {},
                    TokenKind::Ident(ref name) if self.capture_scalar_constant(name, &mut constants) => {},
                    TokenKind::For => {
                        let TokenKind::Ident(name) = scan.next_token().ok()?.kind else { return None; };
                        if scan.next_token().ok()?.kind != TokenKind::In { return None; }
                        // The body syntax pass has already checked the range;
                        // this scan only captures its definition-time bindings.
                        loop_header = Some((name, delimiters.len(), false));
                        previous_ident = false;
                        previous_operand = false;
                        previous_kind = None;
                    }
                    TokenKind::DotDot | TokenKind::DotDotEq if loop_header.is_some() => {},
                    binding_kind @ (TokenKind::Let | TokenKind::Const) => {
                        // Newlines are safe inside balanced parentheses. At
                        // top level require a semicolon, closing brace, or an
                        // unambiguous newline before the next statement. The name
                        // becomes visible after the initializer, as in parse_stmt.
                        if binding_kind == TokenKind::Let && scan.peek().ok()?.kind == TokenKind::Mut {
                            scan.next_token().ok()?;
                        }
                        let TokenKind::Ident(name) = scan.next_token().ok()?.kind else { return None; };
                        if scan.peek().ok()?.kind == TokenKind::Colon {
                            scan.next_token().ok()?;
                            if !self.skip_deferred_local_type(&mut scan, &mut local_types, 0) { return None; }
                        }
                        if scan.next_token().ok()?.kind != TokenKind::Eq { return None; }
                        // Syntax was checked by the independent body pass;
                        // retain conservative boundary and binding rules here.
                        let initializer_depth = delimiters.len();
                        let mut init_count = 0;
                        let mut init_ident = false;
                        let mut can_end = false;
                        loop {
                            let next = scan.peek().ok()?;
                            // A bare identifier followed by `{` can be reinterpreted
                            // as a struct literal if a struct is declared later.
                            let safe_block_boundary = next.kind != TokenKind::LBrace || !init_ident;
                            if delimiters.len() == initializer_depth && can_end && (next.kind == TokenKind::RBrace || (next.had_newline && safe_block_boundary && matches!(next.kind,
                                TokenKind::Let | TokenKind::Const | TokenKind::If | TokenKind::While | TokenKind::For | TokenKind::Return
                                | TokenKind::Break | TokenKind::Continue | TokenKind::Ident(_) | TokenKind::Intrinsic(_) | TokenKind::LBrace
                                | TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False))) {
                                break;
                            }
                            let next = scan.next_token().ok()?;
                            if matches!(&next.kind, TokenKind::Intrinsic(n) if matches!(n.as_str(), "has_fn" | "has_const" | "has_type" | "option_or")) {
                                needs_decl_context = true;
                            }
                            if next.kind == TokenKind::Semi && can_end { break; }
                            if (next.had_newline && delimiters.len() == initializer_depth)
                                || (init_ident && matches!(next.kind, TokenKind::LParen | TokenKind::Not)) { return None; }
                            let left_operand = can_end;
                            init_ident = matches!(next.kind, TokenKind::Ident(_));
                            can_end = matches!(next.kind, TokenKind::Ident(_) | TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_)
                                | TokenKind::True | TokenKind::False | TokenKind::RParen);
                            match next.kind {
                                TokenKind::LBracket if self.skip_deferred_array_literal(&mut scan, &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::New if self.skip_deferred_struct_literal(&mut scan, &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Dot if matches!(scan.next_token(), Ok(t) if t.kind == TokenKind::Await) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::LParen => delimiters.push(TokenKind::LParen),
                                TokenKind::RParen => {
                                    if delimiters.len() <= initializer_depth || delimiters.pop()? != TokenKind::LParen { return None; }
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_literal_dsl(n, &mut scan, &scopes, &mut constants, &mut calls) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_scalar_cast_prefix(n, &mut scan, &mut local_types) => {
                                    delimiters.push(TokenKind::LParen);
                                    init_ident = false;
                                    can_end = false;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_deferred_futamura_generator(n, &mut scan, &[], &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_deferred_cached_second_projection(n, &mut scan, &[], &scopes, &mut constants) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_deferred_cached_projection(n, &mut scan, &[], &scopes) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_deferred_local_meta(n, &mut scan, &[], &scopes) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_deferred_special_intrinsic(n, &mut scan, &[], &mut calls, &mut local_types, &mut needs_decl_context) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_simple_reflection(n, &mut scan, &mut local_types) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_simple_type_query(n, &mut scan, &scopes, &mut local_types, &mut constants, &mut value_query_names) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.skip_scalar_expression_type_query(n, &mut scan, &[], &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Intrinsic(ref n) if self.accepts_deferred_intrinsic(n, scan.clone(), &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {},
                                TokenKind::Ident(ref n) if self.skip_deferred_enum_variant(n, &mut scan, &mut local_types) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Ident(ref n) if self.skip_deferred_known_generic_call(n, &mut scan, &mut calls) => {
                                    init_ident = false;
                                    can_end = false;
                                }
                                TokenKind::Ident(ref n) if self.skip_deferred_known_inferred_generic_call(n, &mut scan, &mut calls) => {
                                    init_ident = false;
                                    can_end = false;
                                }
                                TokenKind::Ident(ref n) if scan.peek().ok()?.kind == TokenKind::LParen => {
                                    if !self.is_deferred_scalar_call(n) && !self.is_deferred_aggregate_producer(n)
                                        && !self.is_deferred_async_call(n) && !self.is_deferred_std_call(n, scan.clone()) { return None; }
                                    calls.insert(n.clone());
                                    init_ident = false;
                                    can_end = false;
                                }
                                TokenKind::Ident(ref n) if scopes.iter().rev().any(|scope| scope.contains(n))
                                    && self.skip_deferred_local_postfix(&mut scan, &scopes, &mut constants, &mut calls, &mut local_types, &mut value_query_names, &mut needs_decl_context) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Ident(ref n) if scopes.iter().rev().any(|scope| scope.contains(n)) => {},
                                TokenKind::Ident(ref n) if self.capture_scalar_constant(n, &mut constants) => {},
                                TokenKind::Amp if !left_operand && Self::skip_deferred_borrow(&mut scan, &scopes) => {
                                    init_ident = false;
                                    can_end = true;
                                }
                                TokenKind::Amp if left_operand => {},
                                TokenKind::Comma => {},
                                ref kind if Self::scalar_expression_token(kind) => {},
                                _ => return None,
                            }
                            init_count += 1;
                        }
                        if init_count == 0 || delimiters.len() != initializer_depth { return None; }
                        scopes.last_mut()?.insert(name);
                        previous_ident = false;
                        previous_operand = false;
                        previous_kind = None;
                    }
                    TokenKind::If | TokenKind::While => {}
                    TokenKind::Return => {
                        let next = scan.peek().ok()?;
                        if !next.had_newline && !matches!(next.kind, TokenKind::Semi | TokenKind::RBrace | TokenKind::Eof) {
                            let mut syntax = crate::lazy_syntax::expression_end(scan.clone())?;
                            let boundary = syntax.peek().ok()?;
                            if !boundary.had_newline && !matches!(boundary.kind, TokenKind::Semi | TokenKind::RBrace) { return None; }
                        }
                    }
                    TokenKind::Else | TokenKind::Break | TokenKind::Continue | TokenKind::Semi | TokenKind::Eq | TokenKind::Comma
                    | TokenKind::PlusEq | TokenKind::MinusEq | TokenKind::StarEq
                    | TokenKind::CaretEq | TokenKind::PipeEq | TokenKind::AmpEq | TokenKind::Amp => {},
                    ref kind if Self::scalar_expression_token(kind) => {},
                    _ => return None,
                }
            }
            Some(DeferredScalarRefs { calls, constants, local_types, value_query_names, needs_decl_context })
        })();
        if result.is_some() { self.lexer.restore_cursor(scan.save_cursor()); }
        result
    }

    // Macro and generated-helper names share a counter. Detect any deferred
    // body that could advance it; uncertainty is conservatively treated as use.
    fn source_may_use_hygiene(&self, source: &str, budget: &mut usize) -> bool {
        let mut lexer = Lexer::new(source);
        loop {
            let Some(remaining) = budget.checked_sub(1) else { return true; };
            *budget = remaining;
            let Ok(token) = lexer.next_token() else { return true; };
            match token.kind {
                TokenKind::Eof => return false,
                TokenKind::Intrinsic(ref n) if matches!(n.as_str(), "regex_match" | "regex_find" | "perfect_hash") => return true,
                // Every user template expansion advances the same counter
                // that names generated helpers, even without generating one.
                TokenKind::Intrinsic(ref n) if self.user_at_fns.contains_key(n) => return true,
                _ => {},
            }
        }
    }

    // Futamura handles and residual names depend on declaration order. A
    // deferred generator can be skipped until a later observer/generator needs
    // the state, then earlier generators are materialized in source order.
    fn source_may_use_futamura(&self, source: &str, budget: &mut usize) -> bool {
        let mut lexer = Lexer::new(source);
        loop {
            let Some(remaining) = budget.checked_sub(1) else { return true; };
            *budget = remaining;
            let Ok(token) = lexer.next_token() else { return true; };
            match token.kind {
                TokenKind::Eof => return false,
                TokenKind::Intrinsic(ref n) if matches!(n.as_str(), "futamura_1" | "specialize" | "futamura_2" | "futamura_3" | "futamura_compile" | "cogen_compiler" | "cogen_compile") || self.user_at_fns.contains_key(n) => return true,
                TokenKind::Ident(ref n) if matches!(lexer.peek(), Ok(t) if t.kind == TokenKind::LParen)
                    && self.fn_sigs.get(n).is_some_and(|s| s.comptime_params.iter().any(|v| *v)
                        || s.params.iter().any(|(_, t)| matches!(t, Type::Array(..) | Type::Slice { .. }))) => return true,
                _ => {},
            }
        }
    }

    fn materialize_prior_futamura_users(&mut self) -> Result<(), Diagnostic> {
        let mut candidates: Vec<_> = self.deferred_scalar_functions.iter()
            .filter(|(name, def)| def.may_use_futamura
                && self.current_materialization_order.is_none_or(|order| def.declaration_order < order)
                && self.deferred_decl_context.as_ref().is_none_or(|ctx| ctx.functions.contains(*name)))
            .map(|(name, def)| (def.declaration_order, name.clone())).collect();
        candidates.sort_unstable();
        for (_, name) in candidates { self.materialize_scalar_function(&name)?; }
        Ok(())
    }

    fn materialize_prior_dsl_helpers(&mut self, query: &str) -> Result<(), Diagnostic> {
        if !query.starts_with("__rx_") && !query.starts_with("__golda_mega_ph_") && !query.starts_with("__user_at_fn__") { return Ok(()); }
        self.materialize_prior_hygiene_users()
    }

    // Macro expansions and generated helper names share a monotonic counter.
    // Earlier deferred users of that counter must run first, even if they do
    // not themselves generate a helper. The order bound prevents re-entry
    // into later functions when an older body is materialized out of order.
    fn materialize_prior_hygiene_users(&mut self) -> Result<(), Diagnostic> {
        let mut candidates: Vec<_> = self.deferred_scalar_functions.iter()
            .filter(|(name, def)| def.may_use_hygiene
                && self.current_materialization_order.is_none_or(|order| def.declaration_order < order)
                && self.deferred_decl_context.as_ref().is_none_or(|ctx| ctx.functions.contains(*name)))
            .map(|(name, def)| (def.declaration_order, name.clone())).collect();
        candidates.sort_unstable();
        for (_, name) in candidates { self.materialize_scalar_function(&name)?; }
        Ok(())
    }

    fn materialize_scalar_function(&mut self, name: &str) -> Result<(), Diagnostic> {
        self.referenced_functions.insert(name.to_owned());
        let Some(deferred) = self.deferred_scalar_functions.remove(name) else { return Ok(()); };
        let generated_before = (deferred.may_use_hygiene || deferred.may_use_futamura).then(|| self.fn_sigs.keys().cloned().collect::<HashSet<_>>());
        let declaration_order = deferred.declaration_order;
        let previous_order = self.current_materialization_order.replace(declaration_order);
        // The signature was checked at declaration; reparse it to reconstruct
        // the original parameter scope while retaining declaration checks.
        if let Some(decl) = self.function_declarations.get_mut(name) { decl.defined = false; }
        // A later expression or statement macro may have acquired the same
        // name. The deferred body bound these calls to functions, so hide macros only while
        // analyzing this body, then restore the caller's environment even on error.
        let hidden_macros: Vec<_> = deferred.called_functions.iter()
            .filter_map(|n| self.macros.remove(n).map(|m| (n.clone(), m))).collect();
        let previous_types: Vec<_> = deferred.type_bindings.into_iter().map(|(n, ty)| {
            let previous = self.type_param_env.insert(n.clone(), ty);
            (n, previous)
        }).collect();
        let previous_constants = self.deferred_constants.replace(deferred.constants);
        let previous_generic_bindings = self.deferred_generic_bindings.replace(deferred.generic_bindings);
        let previous_std_calls = self.deferred_std_calls.replace(deferred.std_calls);
        let previous_value_queries = self.deferred_value_query_names.replace(deferred.value_query_names);
        let previous_decl_context = std::mem::replace(&mut self.deferred_decl_context, deferred.decl_context);
        let fn_start = self.deferred_decl_context.as_ref().map(|_| self.fn_sigs.keys().cloned().collect());
        let previous_fn_start = std::mem::replace(&mut self.materialization_fn_start, fn_start);
        let original_source = deferred.lexer.shares_source_with(&self.root_lexer);
        let result = self.with_saved_fn_state("", |this| {
            this.lexer = deferred.lexer;
            this.parse_fn_def_after_name(deferred.is_pure, false, deferred.is_async, deferred.fn_span, name.to_owned(), deferred.name_span)
        });
        self.deferred_constants = previous_constants;
        self.deferred_generic_bindings = previous_generic_bindings;
        self.deferred_std_calls = previous_std_calls;
        self.deferred_value_query_names = previous_value_queries;
        self.deferred_decl_context = previous_decl_context;
        self.materialization_fn_start = previous_fn_start;
        self.current_materialization_order = previous_order;
        for (name, previous) in previous_types {
            if let Some(ty) = previous { self.type_param_env.insert(name, ty); }
            else { self.type_param_env.remove(&name); }
        }
        self.macros.extend(hidden_macros);
        if result.is_ok() {
            if let Some(before) = generated_before {
                let generated: Vec<_> = self.fn_sigs.keys().filter(|n| !before.contains(*n)).cloned().collect();
                for other in self.deferred_scalar_functions.values_mut() {
                    if other.declaration_order > declaration_order {
                        if let Some(ctx) = other.decl_context.as_mut() { ctx.functions.extend(generated.iter().cloned()); }
                    }
                }
            }
        }
        result.map_err(|mut d| {
            if original_source { d.original_source_span = true; }
            d
        })
    }

    fn parse_fn_def(&mut self, is_pure_kw: bool, is_irq_safe_kw: bool, is_async_kw: bool) -> Result<(), Diagnostic> {
        let fn_tok = self.expect(&TokenKind::Fn, "`fn`")?;
        let (name, name_span) = self.expect_ident("function")?;
        if name.starts_with("__fut") || name.starts_with("__autofut_") { self.materialize_prior_futamura_users()?; }
        if self.generic_fns.contains_key(&name) || (self.lexer.peek()?.kind == TokenKind::LBracket && self.function_declarations.contains_key(&name)) {
            return Err(Diagnostic::error("E0112",format!("duplicate function symbol `{name}`"),name_span,"function name is already declared"));
        }
        if self.lexer.peek()?.kind == TokenKind::LBracket {
            let gparams = self.parse_opt_generic_params()?;
            let tail_start = self.lexer.peek()?.span.start;
            let (_, param_pats) = self.parse_method_param_pats(&gparams, false)?;
            let ret_pat = if self.lexer.peek()?.kind == TokenKind::Arrow {
                self.lexer.next_token()?;
                Some(self.parse_type_pat(&gparams)?)
            } else {
                None
            };
            while self.lexer.peek()?.kind != TokenKind::LBrace
                && self.lexer.peek()?.kind != TokenKind::Eof
            {
                if self.lexer.peek()?.kind==TokenKind::Semi {return Err(Diagnostic::error("E0112","generic function prototypes are not supported",name_span,"provide the generic template body before instantiation"));}
                self.lexer.next_token()?;
            }
            let (_, body_span) = self.capture_braced_source_slice()?;
            let fn_tail_src = self
                .lexer
                .source_slice(tail_start, body_span.end)
                .to_string();
            self.generic_fns.insert(
                name.clone(),
                crate::adt_generics::GenericFnTemplate {
                    name,
                    params: gparams,
                    param_pats,
                    ret_pat,
                    fn_tail_src,
                    is_pure_kw,
                    is_irq_safe_kw,
                    is_async_kw,
                    fn_span: fn_tok.span,
                    name_span,
                },
            );
            return Ok(());
        }
        let tail = self.lexer.clone();
        self.parse_fn_def_with_defer(is_pure_kw, is_irq_safe_kw, is_async_kw, fn_tok.span, name, name_span, Some(tail))
    }

    fn parse_fn_def_after_name(
        &mut self, is_pure_kw: bool, is_irq_safe_kw: bool, is_async_kw: bool,
        fn_span: Span, name: String, name_span: Span,
    ) -> Result<(), Diagnostic> {
        self.parse_fn_def_with_defer(is_pure_kw, is_irq_safe_kw, is_async_kw, fn_span, name, name_span, None)
    }

    fn parse_fn_def_with_defer(
        &mut self,
        is_pure_kw: bool,
        is_irq_safe_kw: bool,
        is_async_kw: bool,
        fn_span: Span,
        name: String,
        name_span: Span,
        deferred_tail: Option<Lexer>,
    ) -> Result<(), Diagnostic> {
        self.expect(&TokenKind::LParen, "`(`")?;

        self.locals.clear();
        self.scopes.clear();
        self.pending_stmts.clear();
        self.defers.clear();
        self.local_slice_tainted_slots.clear();
        self.in_defer_depth = 0;
        self.scope_depth = 1;
        self.in_parallel_depth = 0;
        self.in_loop_depth = 0;

        let mut params = Vec::new();
        let mut comptime_params = Vec::new();
        let mut sir_params = Vec::new();
        let mut struct_param_prologue: Vec<SirStmt> = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let is_ct_param = if self.lexer.peek()?.kind == TokenKind::Comptime {
                self.lexer.next_token()?;
                true
            } else {
                false
            };
            let (pname, pspan) = self.expect_ident("parameter")?;
            let pty = if self.lexer.peek()?.kind == TokenKind::Colon {
                self.lexer.next_token()?;
                self.parse_type()?
            } else if params.is_empty() && pname == "self" {
                self.type_param_env.get("Self").cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "E0009",
                        "`self` without `: <Type>` is only valid inside an `impl` or `trait` method",
                        pspan,
                        "no `Self` type in scope",
                    )
                    .with_fix("move this method inside `impl MyType { ... }` or write `self: MyType`")
                })?
            } else {
                return Err(Diagnostic::error(
                    "E0009",
                    format!("parameter `{pname}` requires `: <Type>`"),
                    pspan,
                    "missing parameter type",
                )
                .with_fix(format!("annotate `{pname}: int`")));
            };
            if is_ct_param && self.is_linear_type(&pty) {
                return Err(Diagnostic::error(
                    "E0403",
                    format!("`comptime` parameter `{pname}` cannot have linear type `{}`", pty.display()),
                    pspan,
                    "linear resources exist only at runtime",
                )
                .with_fix(format!("use an immutable slice `&[int]`, array `[int; N]`, `str`, `int`, or `bool` for `comptime {pname}`")));
            }
            if let Type::Struct(ref sname) = pty {
                let sdef_fields = self
                    .structs
                    .iter()
                    .find(|s| s.name == *sname)
                    .map(|s| s.fields.clone())
                    .unwrap_or_default();
                let mut field_vars = Vec::with_capacity(sdef_fields.len());
                for (fi, (_, fty)) in sdef_fields.iter().enumerate() {
                    let fp_name = format!("__p_{pname}_{fi}");
                    let fp_slot = self.alloc_local(fp_name.clone(), fty.clone());
                    sir_params.push((fp_name, fty.clone(), fp_slot));
                    field_vars.push(SirExpr::Var(fp_slot));
                }
                let slot = self.alloc_local(pname.clone(), pty.clone());
                struct_param_prologue.push(SirStmt::Let {
                    slot,
                    init: SirExpr::StructLit {
                        slot,
                        fields: field_vars,
                    },
                });
                self.scopes.push(VarBinding {
                    name: pname.clone(),
                    slot,
                    ty: pty.clone(),
                    declared_ty: pty.clone(),
                    mutable: false,
                    is_loop_induction: false,
                    ownership: self.ownership_for_type(&pty,pspan),
                    scope_depth: 1,
                    comptime_val: None,
                });
                params.push((pname, pty));
                comptime_params.push(is_ct_param);
            } else {
                let slot = self.alloc_local(pname.clone(), pty.clone());
                let ownership = self.ownership_for_type(&pty, pspan);
                self.scopes.push(VarBinding {
                    name: pname.clone(),
                    slot,
                    ty: pty.clone(),
                    declared_ty: pty.clone(),
                    mutable: false,
                    is_loop_induction: false,
                    ownership,
                    scope_depth: 1,
                    comptime_val: None,
                });
                params.push((pname.clone(), pty.clone()));
                comptime_params.push(is_ct_param);
                sir_params.push((pname, pty, slot));
            }
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        self.expect(&TokenKind::RParen, "`)`")?;

        let ret_ty = if self.lexer.peek()?.kind == TokenKind::Arrow {
            self.lexer.next_token()?;
            self.parse_type()?
        } else {
            Type::Void
        };

        let sret_slot_opt = if matches!(ret_ty, Type::Struct(_)) {
            let Type::Struct(ref name)=ret_ty else{unreachable!()};
            let sret_ty = Type::Sret(name.clone());
            let sret_slot = self.alloc_local("__sret".to_string(), sret_ty.clone());
            sir_params.push(("__sret".to_string(), sret_ty, sret_slot));
            Some(sret_slot)
        } else {
            None
        };

        // Parse optional `ContractList`: `requires <expr>` / `ensures <expr>` before `{`!
        let mut requires_clauses = Vec::new();
        let mut ensures_clauses = Vec::new();
        let mut slot_names: HashMap<usize, String> = self
            .scopes
            .iter()
            .map(|b| (b.slot, b.name.clone()))
            .collect();

        while matches!(
            self.lexer.peek()?.kind,
            TokenKind::Requires | TokenKind::Ensures
        ) {
            let ctok = self.lexer.next_token()?;
            let is_req = ctok.kind == TokenKind::Requires;
            let mut pushed_result = false;
            if !is_req && !matches!(ret_ty, Type::Void) {
                let res_slot = self.alloc_local("__contract_result".to_string(), ret_ty.clone());
                slot_names.insert(res_slot, "result".to_string());
                self.scopes.push(VarBinding {
                    name: "result".to_string(),
                    slot: res_slot,
                    ty: ret_ty.clone(),
                    declared_ty: ret_ty.clone(),
                    mutable: false,
                    is_loop_induction: false,
                    ownership: Ownership::Copyable,
                    scope_depth: 1,
                    comptime_val: None,
                });
                pushed_result = true;
            }

            let cexpr_out = self.parse_expr()?;
            let end_pos = self.lexer.peek()?.span.start;
            let clause_span = Span::new(ctok.span.start, end_pos.max(ctok.span.end));

            if !matches!(cexpr_out.ty, Type::Bool) {
                if pushed_result {
                    if let Some(popped) = self.scopes.pop() {
                        slot_names.remove(&popped.slot);
                    }
                    self.locals.pop();
                }
                return Err(Diagnostic::error(
                    if is_req { "E0507" } else { "E0508" },
                    format!(
                        "`{}` contract condition on `{name}` must have type `bool`, found `{}`",
                        if is_req { "requires" } else { "ensures" },
                        cexpr_out.ty.display()
                    ),
                    clause_span,
                    "contract condition must evaluate to `bool`",
                ));
            }

            let sym_opt = hw_safety::sir_to_contract_expr(&cexpr_out.sir, &slot_names);
            if pushed_result {
                if let Some(popped) = self.scopes.pop() {
                    slot_names.remove(&popped.slot);
                }
                self.locals.pop();
            }

            let Some(sym_ce) = sym_opt else {
                return Err(Diagnostic::error(
                    if is_req { "E0507" } else { "E0508" },
                    format!(
                        "`{}` contract on `{name}` must be a pure arithmetic/relational expression over parameters{}",
                        if is_req { "requires" } else { "ensures" },
                        if is_req { "" } else { " and `result`" }
                    ),
                    clause_span,
                    "unsupported impure/call expression in contract",
                ));
            };

            let clause = ContractClause {
                expr: sym_ce,
                source_text: format!(
                    "{}",
                    if is_req { "requires ..." } else { "ensures ..." }
                ),
                span: clause_span,
            };
            if is_req {
                requires_clauses.push(clause);
            } else {
                ensures_clauses.push(clause);
            }
        }

        // Refine parameter intervals inside `f`'s body assuming all `requires` clauses hold!
        if !requires_clauses.is_empty() {
            let mut p_env: HashMap<String, Interval> = self
                .scopes
                .iter()
                .map(|b| (b.name.clone(), b.ty.interval()))
                .collect();
            for req in &requires_clauses {
                hw_safety::assume_contract_true(&req.expr, &mut p_env);
            }
            for b in &mut self.scopes {
                if matches!(b.ty, Type::Int(_)) {
                    if let Some(&refined_iv) = p_env.get(&b.name) {
                        b.ty = Type::Int(refined_iv);
                    }
                }
            }
        }

        // Preserve independently checkable unary preconditions in the lowered
        // signature. Previously only the parser's temporary scope was refined;
        // SIR consumers saw an unconstrained parameter paired with stronger
        // arithmetic annotations. Call sites must establish these refinements.
        for (_, ty, slot) in &mut sir_params {
            if let Some(binding) = self.scopes.iter().find(|b| b.slot == *slot) {
                if matches!((&*ty, &binding.ty), (Type::Int(_), Type::Int(_))) {
                    *ty = binding.ty.clone();
                    self.locals[*slot].ty = ty.clone();
                }
            }
        }

        if is_async_kw {
            if is_irq_safe_kw {
                return Err(Diagnostic::error(
                    "E0513",
                    format!("`async fn {name}` cannot be `irq_safe`"),
                    name_span,
                    "async functions may suspend and are not allowed in interrupt context",
                ));
            }
            if is_pure_kw {
                return Err(Diagnostic::error(
                    "E0514",
                    format!("`async fn {name}` cannot be `pure`"),
                    name_span,
                    "async functions may suspend on real I/O and are never compile-time pure",
                ));
            }
        }

        if is_irq_safe_kw {
            self.irq_safe_fns.insert(name.clone());
        }

        let is_pure = is_pure_kw && name != "main" && !is_async_kw;
        // An `async fn` returns `Future[T]`; the body's `return` yields the value `T`.
        let sir_ret_ty_async = if is_async_kw {
            Type::Future(Box::new(ret_ty.clone()), crate::ast::FuturePhase::Pending)
        } else {
            ret_ty.clone()
        };
        let signature=FnSig {
            name:name.clone(),params,comptime_params,ret_ty:sir_ret_ty_async.clone(),is_pure,
            is_irq_safe:is_irq_safe_kw,is_futamura_specialized:false,
            requires:requires_clauses,ensures:ensures_clauses.clone(),
        };
        let declaration_only=self.lexer.peek()?.kind==TokenKind::Semi;
        let had_previous_declaration = self.function_declarations.contains_key(&name);
        if let Some(previous)=self.function_declarations.get_mut(&name) {
            if previous.declared_pure!=is_pure_kw || !previous.signature.declaration_matches(&signature) {
                return Err(Diagnostic::error("E0112",format!("conflicting declaration of function `{name}`"),name_span,"signature, contracts or effect annotations differ"));
            }
            if !declaration_only && previous.defined {
                return Err(Diagnostic::error("E0112",format!("duplicate definition of function `{name}`"),name_span,"function already has a body"));
            }
            previous.defined|=!declaration_only;
        }else{
            self.function_declarations.insert(name.clone(),FunctionDeclaration {signature:signature.clone(),declared_pure:is_pure_kw,defined:!declaration_only,span:name_span});
        }
        // A repeated prototype must not erase inferred purity or body information.
        if !declaration_only || !self.fn_sigs.contains_key(&name) {self.fn_sigs.insert(name.clone(),signature);}

        let has_struct_abi = sret_slot_opt.is_some()
            || self
                .fn_sigs
                .get(&name)
                .is_some_and(|s| s.params.iter().any(|(_, t)| matches!(t, Type::Struct(_))));

        if self.lexer.peek()?.kind == TokenKind::Semi {
            self.lexer.next_token()?;
            return Ok(());
        }

        if let Some(tail) = deferred_tail {
            let signature = &self.fn_sigs[&name];
            let can_defer = name != "main" && !self.test_mode && !self.referenced_functions.contains(&name)
                && !is_irq_safe_kw
                && self.type_param_env.is_empty() && self.const_param_env.is_empty()
                // Preserve the established eager proof when a definition completes
                // a prototype or is explicitly pure. Other standalone contract
                // bodies can be checked on first use.
                && (!(had_previous_declaration || is_pure_kw) || (signature.requires.is_empty() && ensures_clauses.is_empty()))
                && !signature.comptime_params.iter().any(|&ct| ct)
                && self.is_deferred_signature_type(&ret_ty) && !matches!(ret_ty, Type::Array(..))
                && (!matches!(ret_ty, Type::Slice { .. }) || self.has_trivial_slice_return(self.lexer.clone(), &signature.params))
                // Definitions completing reference-returning prototypes keep
                // the existing eager escape/lifetime guarantee.
                && !(had_previous_declaration && matches!(ret_ty, Type::Slice { .. } | Type::Ref(_)))
                && (!is_async_kw || (!self.is_linear_type(&ret_ty) && !matches!(ret_ty, Type::Slice { .. } | Type::Ref(_))))
                && self.scopes.len() == signature.params.len()
                && signature.params.iter().all(|(_, ty)| self.is_deferred_signature_type(ty) && (!is_async_kw || (!self.is_linear_type(ty) && !matches!(ty, Type::Slice { .. } | Type::Ref(_)))));
            if can_defer {
                let source_params: Vec<_> = self.scopes.iter().map(|v| (v.name.clone(), v.declared_ty.clone(), v.slot)).collect();
                if let Some(mut type_bindings) = self.scalar_signature_types(tail.clone(), &source_params) {
                    let body_start = self.lexer.peek()?.span.start;
                    // Typed-runtime proofs assume scalar parameters and ABI.
                    let has_aggregate_params = has_struct_abi || source_params.iter().any(|(_, ty, _)| !Self::is_deferred_simple_type(ty));
                    let has_contracts = !signature.requires.is_empty() || !ensures_clauses.is_empty();
                    if !has_aggregate_params && !has_contracts && !is_async_kw { self.prepare_direct_first_typed_runtime_call(&source_params)?; }
                    let body_cursor = self.lexer.save_cursor();
                    let refs = if has_aggregate_params || has_contracts || is_async_kw { self.skip_scalar_body_general(&source_params) } else { self.skip_scalar_body(&source_params) };
                    // The resource API explicitly seals these operations in
                    // pure functions, including unused definitions. Preserve
                    // that existing guarantee while other effect diagnostics
                    // continue to follow the established lazy policy.
                    let impure_pure_body = is_pure_kw && refs.as_ref().is_some_and(|refs| refs.calls.iter().any(|call| {
                        !self.fn_sigs.contains_key(call) && matches!(StdFn::resolve(None, call),
                            Some(StdFn::EmptyBuf | StdFn::AllocBuf | StdFn::FreeBuf | StdFn::BufLen | StdFn::BufRead | StdFn::BufWrite
                                | StdFn::BufFill | StdFn::BufCopy | StdFn::TryResizeBuf | StdFn::SliceFromBuf
                                | StdFn::AtomicLoad | StdFn::AtomicStore | StdFn::AtomicFetchAdd | StdFn::AtomicCas))
                    }));
                    if impure_pure_body {
                        self.lexer.restore_cursor(body_cursor);
                    } else if let Some(refs) = refs {
                        let body_end = self.lexer.peek()?.span.start;
                        let may_use_hygiene = self.source_may_use_hygiene(
                            self.lexer.source_slice(body_start, body_end), &mut 4096);
                        let may_use_futamura = self.source_may_use_futamura(
                            self.lexer.source_slice(body_start, body_end), &mut 4096);
                        type_bindings.extend(refs.local_types);
                        let decl_context = refs.needs_decl_context.then(|| DeferredDeclContext {
                            impl_blocks: self.impl_blocks.clone(),
                            functions: self.fn_sigs.keys().cloned().collect(),
                            constants: self.consts.clone(),
                            types: self.structs.iter().map(|s| s.name.clone())
                                .chain(self.enums.iter().map(|e| e.name.clone())).collect(),
                        });
                        let declaration_order = self.next_deferred_order;
                        self.next_deferred_order = self.next_deferred_order.saturating_add(1);
                        let std_calls = refs.calls.iter().filter(|n| !self.fn_sigs.contains_key(*n)
                            && !self.generic_fns.contains_key(*n) && StdFn::resolve(None, n).is_some()).cloned().collect();
                        let generic_bindings = self.generic_fn_instances.iter()
                            .filter(|((base, _, context), _)| refs.calls.contains(base)
                                && context.const_context == self.const_context
                                && context.type_bindings.is_empty() && context.const_bindings.is_empty())
                            .map(|((base, args, _), symbol)| ((base.clone(), args.clone()), symbol.clone()))
                            .collect();
                        self.deferred_scalar_functions.insert(name, DeferredScalarFunction {
                            lexer: tail, fn_span, name_span, is_pure: is_pure_kw, is_async: is_async_kw,
                            called_functions: refs.calls, generic_bindings, std_calls, constants: refs.constants, type_bindings,
                            value_query_names: refs.value_query_names, decl_context,
                            may_use_hygiene, may_use_futamura, declaration_order,
                        });
                        return Ok(());
                    }
                }
            }
        }

        self.current_ret_ty = ret_ty.clone();
        self.current_sret_slot = sret_slot_opt;
        self.current_fn_pure = is_pure;
        self.current_fn_irq_safe = is_irq_safe_kw;
        self.current_ensures = ensures_clauses;
        self.current_fn_name = name.clone();

        let body_start = self.lexer.peek()?.span;
        let parsed_body = self.parse_block(false)?;
        let mut body = struct_param_prologue;
        body.extend(parsed_body);

        if !Self::stmts_definitely_diverge(&body) {
            self.emit_scope_defers(1, 1, false, &mut body)?;
            self.check_unfreed_linear_in_scope(1, name_span)?;
            if !matches!(ret_ty, Type::Void) {
                return Err(Diagnostic::error(
                    "E0110",
                    format!(
                        "function `{name}` expects return type `{}`, but control can reach end without `return`",
                        ret_ty.display()
                    ),
                    name_span.merge(body_start),
                    "missing `return` on all paths",
                )
                .with_fix(format!("add `return <{}>` at the end of `{name}`", ret_ty.display())));
            } else if !self.current_ensures.is_empty() {
                self.verify_ensures_on_return(None, name_span)?;
            }
        }
        self.defers.clear();
        self.current_sret_slot = None;

        self.current_fn_irq_safe = false;
        self.current_ensures.clear();

        let inferred_pure = !is_async_kw
            && !has_struct_abi
            && (is_pure || (name != "main" && Self::stmts_are_pure(&body, &self.fn_sigs)));
        if let Some(sig) = self.fn_sigs.get_mut(&name) {
            sig.is_pure = inferred_pure;
        }

        // SIR ret_ty is `Future[T]` for async fns so callers see the future;
        // the body's `return` yields the value `T` (unwrapped at verification).
        let sir_ret_ty = if sret_slot_opt.is_some() {
            Type::int()
        } else if is_async_kw {
            Type::Future(Box::new(ret_ty.clone()), crate::ast::FuturePhase::Pending)
        } else {
            ret_ty
        };

        let sir_func = SirFunc {
            name,
            params: sir_params,
            ret_ty: sir_ret_ty,
            is_pure: inferred_pure,
            is_async: is_async_kw,
            locals: std::mem::take(&mut self.locals),
            body,
            span: fn_span.merge(name_span),
        };

        self.funcs.push(sir_func);
        Ok(())
    }

    fn stmts_are_pure(stmts: &[SirStmt], sigs: &HashMap<String, FnSig>) -> bool {
        stmts.iter().all(|s| match s {
            SirStmt::Let { init, .. }
            | SirStmt::Assign { val: init, .. }
            | SirStmt::Expr(init) => Self::expr_is_pure(init, sigs),
            SirStmt::IndexAssign { idx, val, .. } => {
                Self::expr_is_pure(idx, sigs) && Self::expr_is_pure(val, sigs)
            }
            SirStmt::FieldAssign { val, .. } => Self::expr_is_pure(val, sigs),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                Self::expr_is_pure(cond, sigs)
                    && Self::stmts_are_pure(then_body, sigs)
                    && Self::stmts_are_pure(else_body, sigs)
            }
            SirStmt::While { cond, body } => {
                Self::expr_is_pure(cond, sigs) && Self::stmts_are_pure(body, sigs)
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                Self::expr_is_pure(start, sigs)
                    && Self::expr_is_pure(end, sigs)
                    && Self::stmts_are_pure(body, sigs)
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                Self::expr_is_pure(scrut, sigs)
                    && cases.iter().all(|(_, cb)| Self::stmts_are_pure(cb, sigs))
                    && Self::stmts_are_pure(default_body, sigs)
            }
            SirStmt::SimdVecLoop { .. } | SirStmt::Prefetch { .. } => true,
            SirStmt::TailCallSelf { args } => args.iter().all(|a| Self::expr_is_pure(a, sigs)),
            SirStmt::CfgGraph { blocks, .. } => blocks.iter().all(|b| {
                Self::stmts_are_pure(&b.stmts, sigs)
                    && match &b.term {
                        SirCfgTerm::Branch { cond, .. } => Self::expr_is_pure(cond, sigs),
                        SirCfgTerm::Return(Some(e)) => Self::expr_is_pure(e, sigs),
                        _ => true,
                    }
            }),
            SirStmt::Return(Some(e)) => Self::expr_is_pure(e, sigs),
            SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => true,
        })
    }

    fn expr_is_pure(e: &SirExpr, sigs: &HashMap<String, FnSig>) -> bool {
        match e {
            SirExpr::Int(_)
            | SirExpr::FloatBits(_)
            | SirExpr::Bool(_)
            | SirExpr::StrId(_)
            | SirExpr::Var(_) => true,
            SirExpr::Await { .. } => false, // may suspend on real I/O
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::Rotl(lhs, rhs)
            | SirExpr::Rotr(lhs, rhs)
            | SirExpr::Min(lhs, rhs)
            | SirExpr::Max(lhs, rhs) => {
                Self::expr_is_pure(lhs, sigs) && Self::expr_is_pure(rhs, sigs)
            }
            SirExpr::Fma { a, b, c } | SirExpr::Clamp(a, b, c) => {
                Self::expr_is_pure(a, sigs)
                    && Self::expr_is_pure(b, sigs)
                    && Self::expr_is_pure(c, sigs)
            }
            SirExpr::RuntimeDivMagic {
                dividend, divisor, ..
            } => Self::expr_is_pure(dividend, sigs) && Self::expr_is_pure(divisor, sigs),
            SirExpr::Unary { expr, .. }
            | SirExpr::Popcnt(expr)
            | SirExpr::Tzcnt(expr)
            | SirExpr::Lzcnt(expr)
            | SirExpr::Bswap(expr)
            | SirExpr::Abs(expr)
            | SirExpr::ClosedFormSquareSum { end: expr }
            | SirExpr::ClosedFormXorZeroToN { end: expr } => Self::expr_is_pure(expr, sigs),
            SirExpr::ClosedFormLinearSum { start, end, .. } => {
                Self::expr_is_pure(start, sigs) && Self::expr_is_pure(end, sigs)
            }
            SirExpr::Lea { base, index, .. } => {
                base.as_ref().map_or(true, |b| Self::expr_is_pure(b, sigs))
                    && Self::expr_is_pure(index, sigs)
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                Self::expr_is_pure(cond, sigs)
                    && Self::expr_is_pure(then_val, sigs)
                    && Self::expr_is_pure(else_val, sigs)
            }
            SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
                elems.iter().all(|x| Self::expr_is_pure(x, sigs))
            }
            SirExpr::ArrayRepeat { val, .. } => Self::expr_is_pure(val, sigs),
            SirExpr::Index { idx, .. } => Self::expr_is_pure(idx, sigs),
            SirExpr::SafeGetOr { idx, fallback, .. } => {
                Self::expr_is_pure(idx, sigs) && Self::expr_is_pure(fallback, sigs)
            }
            SirExpr::FieldLoad { .. } => true,
            SirExpr::StdCall { func, args } => {
                func.is_pure() && args.iter().all(|a| Self::expr_is_pure(a, sigs))
            }
            SirExpr::Blsr(a) | SirExpr::Blsi(a) => Self::expr_is_pure(a, sigs),
            SirExpr::AndNot(a, b) => Self::expr_is_pure(a, sigs) && Self::expr_is_pure(b, sigs),
            SirExpr::Call { func_name, args } => {
                sigs.get(func_name).is_some_and(|s| s.is_pure)
                    && args.iter().all(|a| Self::expr_is_pure(a, sigs))
            }
            SirExpr::ParReduce {
                start,
                end,
                init,
                body_expr,
                ..
            } => {
                Self::expr_is_pure(start, sigs)
                    && Self::expr_is_pure(end, sigs)
                    && Self::expr_is_pure(init, sigs)
                    && Self::expr_is_pure(body_expr, sigs)
            }
        }
    }

    fn stmts_definitely_diverge(stmts: &[SirStmt]) -> bool {
        stmts.iter().any(|s| match s {
            SirStmt::Return(_) | SirStmt::Break | SirStmt::Continue => true,
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                !else_body.is_empty()
                    && Self::stmts_definitely_diverge(then_body)
                    && Self::stmts_definitely_diverge(else_body)
            }
            _ => false,
        })
    }

    fn check_unfreed_linear_in_scope(&self, min_depth: usize, span: Span) -> Result<(), Diagnostic> {
        for b in self.scopes.iter().rev() {
            if b.scope_depth < min_depth {
                break;
            }
            let created_at=match &b.ownership {
                Ownership::Alive {created_at}=>Some(*created_at),
                Ownership::Fields(fields)=>fields.iter().find_map(|(_,state)|match state{Ownership::Alive {created_at}=>Some(*created_at),_=>None}),
                _=>None,
            };
            if let Some(created_at)=created_at {
                return Err(Diagnostic::error(
                    "E0202",
                    format!(
                        "linear resource or field in `{}` goes out of scope without being consumed",
                        b.name
                    ),
                    created_at.merge(span),
                    format!("all linear fields of `{}` must be consumed before scope ends", b.name),
                )
                .with_why("Golda tracks linear owners individually, including owners stored in aggregate fields.")
                .with_fix(format!(
                    "consume every linear field of `{}` before returning or leaving the block",
                    b.name
                )));
            }
        }
        Ok(())
    }

    fn parse_defer_stmt(&mut self, is_errdefer: bool) -> Result<(), Diagnostic> {
        let kw_tok = self.lexer.next_token()?;
        if is_errdefer
            && !self.in_test_block
            && !matches!(
                &self.current_ret_ty,
                Type::Struct(sname)
                    if self.adts.get(sname).is_some_and(|a| matches!(
                        a.kind,
                        crate::adt_generics::AdtKind::Result { .. }
                            | crate::adt_generics::AdtKind::Option { .. }
                    ))
            )
        {
            return Err(Diagnostic::error(
                "E0603",
                format!(
                    "`errdefer` requires the enclosing function `{}` to return `Result[T, E]` or `Option[T]` (found `{}`)",
                    self.current_fn_name,
                    self.current_ret_ty.display()
                ),
                kw_tok.span,
                "enclosing function cannot return an error variant",
            )
            .with_fix("use `defer` for unconditional cleanup or change return type to `Result[T, E]`"));
        }

        let (body_src, body_start) = if self.lexer.peek()?.kind == TokenKind::LBrace {
            let (src, span) = self.capture_braced_source_slice()?;
            (src, span.start)
        } else {
            let start = self.lexer.peek()?.span.start;
            let mut end = start;
            let mut depth = 0usize;
            while self.lexer.peek()?.kind != TokenKind::Eof {
                let pk = self.lexer.peek()?.clone();
                if depth == 0 && (pk.kind == TokenKind::Semi || (pk.had_newline && end > start)) {
                    break;
                }
                let t = self.lexer.next_token()?;
                match t.kind {
                    TokenKind::LParen | TokenKind::LBrace | TokenKind::LBracket => depth += 1,
                    TokenKind::RParen | TokenKind::RBrace | TokenKind::RBracket => {
                        depth = depth.saturating_sub(1);
                    }
                    _ => {}
                }
                end = t.span.end;
            }
            self.eat_optional_semi()?;
            (self.lexer.source_slice(start, end).to_string(), start)
        };

        // Statically typecheck deferred body syntax immediately on a cloned scope snapshot so
        // errors inside `defer` are reported even if all paths diverge, without prematurely consuming linear vars!
        let saved_scopes = self.scopes.clone();
        let saved_locals = self.locals.clone();
        let saved_pending = std::mem::take(&mut self.pending_stmts);
        self.in_defer_depth += 1;
        let mut dry_stmts = Vec::new();
        let check_res = if body_src.trim_start().starts_with('{') {
            let saved_lex = std::mem::replace(&mut self.lexer, Lexer::new(&body_src));
            let r = self.parse_block(true).map(|_| ());
            self.lexer = saved_lex;
            r
        } else {
            self.splice_and_parse_stmts(&body_src, &mut dry_stmts)
        };
        self.in_defer_depth -= 1;
        self.scopes = saved_scopes;
        self.locals = saved_locals;
        self.pending_stmts = saved_pending;
        check_res.map_err(|mut d| {
            if !d.original_source_span {
                d.span.start = d.span.start.saturating_add(body_start);
                d.span.end = d.span.end.saturating_add(body_start);
            }
            d
        })?;

        self.defers.push(crate::adt_generics::DeferEntry {
            scope_depth: self.scope_depth,
            is_errdefer,
            body_src,
            span: kw_tok.span,
            body_start,
        });
        Ok(())
    }

    fn emit_single_defer_entry(
        &mut self,
        entry: &crate::adt_generics::DeferEntry,
        out: &mut Vec<SirStmt>,
    ) -> Result<(), Diagnostic> {
        let saved_pending = std::mem::take(&mut self.pending_stmts);
        self.in_defer_depth += 1;
        let res = if entry.body_src.trim_start().starts_with('{') {
            let saved_lex = std::mem::replace(&mut self.lexer, Lexer::new(&entry.body_src));
            let r = self.parse_block(true);
            self.lexer = saved_lex;
            r.map(|blk| out.extend(blk))
        } else {
            self.splice_and_parse_stmts(&entry.body_src, out)
        };
        self.in_defer_depth -= 1;
        self.pending_stmts = saved_pending;
        res.map_err(|mut d| {
            if !d.original_source_span {
                d.span.start = d.span.start.saturating_add(entry.body_start);
                d.span.end = d.span.end.saturating_add(entry.body_start);
            }
            d
        })
    }

    /// Emits registered `defer` (and optionally `errdefer`) blocks in strict LIFO order
    /// across `min_depth..=max_depth`!
    fn emit_scope_defers(
        &mut self,
        min_depth: usize,
        max_depth: usize,
        include_errdefer: bool,
        out: &mut Vec<SirStmt>,
    ) -> Result<(), Diagnostic> {
        let matching: Vec<crate::adt_generics::DeferEntry> = self
            .defers
            .iter()
            .rev()
            .filter(|d| {
                d.scope_depth >= min_depth
                    && d.scope_depth <= max_depth
                    && (!d.is_errdefer || include_errdefer)
            })
            .cloned()
            .collect();
        for entry in matching {
            self.emit_single_defer_entry(&entry, out)?;
        }
        Ok(())
    }

    fn type_contains_slice(&self, ty: &Type) -> bool {
        match ty {
            Type::Slice { .. } => true,
            Type::Array(elem, _) => self.type_contains_slice(elem),
            Type::Struct(sname) => {
                if let Some(adt) = self.adts.get(sname) {
                    return adt
                        .variants
                        .iter()
                        .any(|v| v.payload_tys.iter().any(|pt| self.type_contains_slice(pt)));
                }
                if let Some(ls) = self.logical_structs.get(sname) {
                    return ls
                        .logical_fields
                        .iter()
                        .any(|f| self.type_contains_slice(&f.ty));
                }
                false
            }
            _ => false,
        }
    }

    fn expr_uses_local_frame_slice(expr: &SirExpr, tainted_slots: &HashSet<usize>) -> bool {
        match expr {
            SirExpr::Var(s) | SirExpr::FieldLoad { base_slot: s, .. } => {
                tainted_slots.contains(s)
            }
            SirExpr::StdCall {
                func: StdFn::SliceFromArray | StdFn::SliceFromBuf,
                ..
            } => true,
            SirExpr::StdCall { args, .. } | SirExpr::Call { args, .. } => args
                .iter()
                .any(|a| Self::expr_uses_local_frame_slice(a, tainted_slots)),
            SirExpr::StructLit { fields, .. } | SirExpr::ArrayLit { elems: fields, .. } => fields
                .iter()
                .any(|f| Self::expr_uses_local_frame_slice(f, tainted_slots)),
            SirExpr::Select {
                then_val, else_val, ..
            } => {
                Self::expr_uses_local_frame_slice(then_val, tainted_slots)
                    || Self::expr_uses_local_frame_slice(else_val, tainted_slots)
            }
            _ => false,
        }
    }

    fn spill_struct_expr_to_slot(
        &mut self,
        expr: SirExpr,
        ty: &Type,
        stmts_out: &mut Vec<SirStmt>,
    ) -> usize {
        if let SirExpr::Var(s) = expr {
            return s;
        }
        let tainted = Self::expr_uses_local_frame_slice(&expr, &self.local_slice_tainted_slots);
        let slot = self.alloc_local("__agg_tmp".to_string(), ty.clone());
        if tainted {
            self.local_slice_tainted_slots.insert(slot);
        }
        let fixed = match expr {
            SirExpr::StructLit { fields, .. } => SirExpr::StructLit { slot, fields },
            other => other,
        };
        stmts_out.push(SirStmt::Let { slot, init: fixed });
        slot
    }

    fn extract_value_leaf_exprs(
        &mut self,
        expr: SirExpr,
        ty: &Type,
        stmts_out: &mut Vec<SirStmt>,
    ) -> Vec<SirExpr> {
        match ty {
            Type::Struct(sname) => {
                if let SirExpr::StructLit { fields, .. } = expr {
                    return fields;
                }
                let n = self
                    .structs
                    .iter()
                    .find(|s| s.name == *sname)
                    .map(|s| s.fields.len())
                    .unwrap_or(1);
                let base_slot = self.spill_struct_expr_to_slot(expr, ty, stmts_out);
                (0..n)
                    .map(|i| SirExpr::FieldLoad {
                        base_slot,
                        offset_slots: i,
                    })
                    .collect()
            }
            Type::Str | Type::Ref(_) | Type::Slice { mutable: false, .. } => {
                if let SirExpr::StdCall {
                    func: StdFn::FatPtrMake,
                    args,
                } = expr
                {
                    if args.len() == 2 {
                        return args;
                    }
                    return vec![SirExpr::Int(0), SirExpr::Int(0)];
                }
                if matches!(expr, SirExpr::Var(_) | SirExpr::StrId(_)) {
                    return vec![
                        SirExpr::StdCall {
                            func: StdFn::FatPtrRawPtr,
                            args: vec![expr.clone()],
                        },
                        SirExpr::StdCall {
                            func: StdFn::FatPtrRawLen,
                            args: vec![expr],
                        },
                    ];
                }
                let tainted =
                    Self::expr_uses_local_frame_slice(&expr, &self.local_slice_tainted_slots);
                let tmp = self.alloc_local("__fat_val".to_string(), ty.clone());
                if tainted {
                    self.local_slice_tainted_slots.insert(tmp);
                }
                stmts_out.push(SirStmt::Let {
                    slot: tmp,
                    init: expr,
                });
                vec![
                    SirExpr::StdCall {
                        func: StdFn::FatPtrRawPtr,
                        args: vec![SirExpr::Var(tmp)],
                    },
                    SirExpr::StdCall {
                        func: StdFn::FatPtrRawLen,
                        args: vec![SirExpr::Var(tmp)],
                    },
                ]
            }
            Type::Array(elem, len) if *len <= 64 => {
                let base_slot = match expr {
                    SirExpr::Var(s) => s,
                    SirExpr::ArrayLit { elems, .. }
                        if !matches!(
                            elem.as_ref(),
                            Type::Struct(_) | Type::Array(_, _) | Type::Str | Type::Ref(_) | Type::Slice { .. }
                        ) =>
                    {
                        return elems;
                    }
                    other => {
                        let tmp = self.alloc_local("__arr_val".to_string(), ty.clone());
                        let fixed = match other {
                            SirExpr::ArrayLit { elems, .. } => {
                                SirExpr::ArrayLit { slot: tmp, elems }
                            }
                            SirExpr::ArrayRepeat { val, len: l, .. } => SirExpr::ArrayRepeat {
                                slot: tmp,
                                val,
                                len: l,
                            },
                            x => x,
                        };
                        stmts_out.push(SirStmt::Let {
                            slot: tmp,
                            init: fixed,
                        });
                        tmp
                    }
                };
                let elem_sz = elem.byte_size(&self.structs).max(1);
                (0..*len)
                    .map(|i| SirExpr::Index {
                        base_slot,
                        idx: Box::new(SirExpr::Int(i as i64)),
                        elem_size: elem_sz,
                    })
                    .collect()
            }
            _ => vec![Self::wrap_sir_to_type(expr, ty)],
        }
    }

    fn parse_block(&mut self, push_new_scope: bool) -> Result<Vec<SirStmt>, Diagnostic> {
        self.expect(&TokenKind::LBrace, "`{`")?;
        if push_new_scope {
            self.scope_depth += 1;
        }
        let target_depth = self.scope_depth;
        let mut stmts = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            if self.lexer.peek()?.kind == TokenKind::Eof {
                let eof = self.lexer.peek()?.span;
                return Err(Diagnostic::error(
                    "E0009",
                    "unclosed `{` block",
                    eof,
                    "expected `}` before end of file",
                )
                .with_fix("add a closing `}`"));
            }
            if self.profile_items {
                let item = self.lexer.peek()?.span;
                let start = Instant::now();
                self.parse_stmt(&mut stmts)?;
                let end = self.lexer.peek()?.span.start.max(item.start);
                let snippet = self.lexer.source_slice(item.start, end);
                let snippet: String = snippet
                    .chars()
                    .take(120)
                    .flat_map(char::escape_default)
                    .collect();
                eprintln!(
                    "frontend-stmt,{},{},{}",
                    item.start,
                    start.elapsed().as_nanos(),
                    snippet
                );
            } else {
                self.parse_stmt(&mut stmts)?;
            }
        }
        let end_tok = self.expect(&TokenKind::RBrace, "`}`")?;
        if push_new_scope {
            if !Self::stmts_definitely_diverge(&stmts) {
                self.emit_scope_defers(target_depth, target_depth, false, &mut stmts)?;
                self.check_unfreed_linear_in_scope(target_depth, end_tok.span)?;
            }
            self.defers.retain(|d| d.scope_depth < target_depth);
            self.scopes.retain(|b| b.scope_depth < target_depth);
            self.scope_depth -= 1;
        }
        Ok(stmts)
    }

    fn parse_stmt(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        match peek.kind {
            TokenKind::Intrinsic(ref n) if n == "fn" => self.parse_user_at_fn_top(),
            TokenKind::Intrinsic(ref n) if matches!(self.user_at_fns.get(n), Some(UserAtFnDef::Template { is_expr: false, .. })) => {
                self.lexer.next_token()?;
                let (src, _) = self.mega_template_expansion(n, peek.span)?;
                self.with_user_at_expansion(peek.span, |this| this.splice_and_parse_stmts(&src, out))
                    .map_err(|d| d.remap_expansion(peek.span, None))?;
                self.eat_optional_semi()
            }
            TokenKind::Intrinsic(_) => {
                let e = self.parse_expr()?;

                out.append(&mut self.pending_stmts);
                out.push(SirStmt::Expr(e.sir));
                self.eat_optional_semi()
            }
            TokenKind::Unsafe => {
                self.lexer.next_token()?;
                Err(Self::unsafe_forbidden_diag(peek.span))
            }
            TokenKind::Semi => {
                self.lexer.next_token()?;
                Ok(())
            }
            TokenKind::Defer => self.parse_defer_stmt(false),
            TokenKind::ErrDefer => self.parse_defer_stmt(true),
            TokenKind::Let => {
                self.lexer.next_token()?;
                let mutable = if self.lexer.peek()?.kind == TokenKind::Mut {
                    self.lexer.next_token()?;
                    true
                } else {
                    false
                };
                let (name, name_span) = self.expect_ident("variable")?;
                let explicit_ty = if self.lexer.peek()?.kind == TokenKind::Colon {
                    self.lexer.next_token()?;
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Eq, "`=`")?;
                let prev_hint = self.expected_ty_hint.clone();
                self.expected_ty_hint = explicit_ty.clone();
                let init_res = self.parse_expr();
                self.expected_ty_hint = prev_hint;
                let mut init = init_res?;
                out.append(&mut self.pending_stmts);
                if matches!(init.ty, Type::Void) {
                    return Err(Diagnostic::error(
                        "E0111",
                        format!("cannot bind `void` expression to variable `{name}`"),
                        name_span,
                        "expression returns `void`",
                    ));
                }
                // Allow `let mut s: &mut [u8] = buf_slice(buf, n)` typed heap-slice coercion!
                if let (
                    Some(Type::Slice { .. }),
                    SirExpr::StdCall {
                        func: StdFn::SliceFromBuf,
                        ..
                    },
                ) = (&explicit_ty, &init.sir)
                {
                    init.ty = explicit_ty.clone().unwrap();
                }

                let final_ty = if let Some(ref decl) = explicit_ty {
                    self.verify_type_compat(decl, &init.ty, name_span, &name)?;
                    match decl {
                        Type::BitInt { .. }
                        | Type::F32
                        | Type::Array(_, _)
                        | Type::Slice { .. } => decl.clone(),
                        Type::Int(iv)
                            if mutable && (iv.lo != Interval::MIN_I64 || iv.hi != Interval::MAX_I64) =>
                        {
                            Type::Int(*iv)
                        }
                        _ => init.ty.clone(),
                    }
                } else {
                    init.ty.clone()
                };

                let declared_ty = explicit_ty.clone().unwrap_or_else(|| match &final_ty {
                    Type::Int(_) => Type::int(),
                    Type::Array(elem, n)
                        if mutable && matches!(elem.as_ref(), Type::Int(_)) =>
                    {
                        Type::Array(Box::new(Type::int()), *n)
                    }
                    _ => final_ty.clone(),
                });
                let final_ty = if mutable && explicit_ty.is_none() {
                    if matches!(final_ty, Type::Array(_, _)) {
                        declared_ty.clone()
                    } else {
                        final_ty
                    }
                } else {
                    final_ty
                };

                if self.is_linear_type(&declared_ty) {
                    self.consume_linear_expr(&init.sir, &declared_ty, name_span)?;
                }
                let slot = self.alloc_local(name.clone(), declared_ty.clone());
                let init_tainted = self.type_contains_slice(&declared_ty)
                    && Self::expr_uses_local_frame_slice(&init.sir, &self.local_slice_tainted_slots);
                if init_tainted {
                    self.local_slice_tainted_slots.insert(slot);
                }
                match &mut init.sir {
                    SirExpr::ArrayLit { slot: s, elems } => {
                        if let Type::Array(ref elem_decl, _) = declared_ty {
                            for el in elems.iter_mut() {
                                let taken = std::mem::replace(el, SirExpr::Int(0));
                                *el = Self::wrap_sir_to_type(taken, elem_decl);
                            }
                        }
                        *s = slot;
                    }
                    SirExpr::ArrayRepeat { slot: s, val, .. } => {
                        if let Type::Array(ref elem_decl, _) = declared_ty {
                            let taken = std::mem::replace(val.as_mut(), SirExpr::Int(0));
                            **val = Self::wrap_sir_to_type(taken, elem_decl);
                        }
                        *s = slot;
                    }
                    SirExpr::StructLit { slot: s, .. } => {
                        *s = slot;
                    }
                    SirExpr::Var(src_slot) if matches!(declared_ty, Type::Struct(_)) => {
                        let Type::Struct(ref sname) = declared_ty else {
                            unreachable!()
                        };
                        let n = self
                            .structs
                            .iter()
                            .find(|s| s.name == *sname)
                            .map(|s| s.fields.len())
                            .unwrap_or(1);
                        let src = *src_slot;
                        init.sir = SirExpr::StructLit {
                            slot,
                            fields: (0..n)
                                .map(|i| SirExpr::FieldLoad {
                                    base_slot: src,
                                    offset_slots: i,
                                })
                                .collect(),
                        };
                    }
                    _ => {
                        init.sir = Self::wrap_sir_to_type(init.sir, &declared_ty);
                    }
                }

                let ownership = self.ownership_for_type(&declared_ty, name_span);

                self.scopes.push(VarBinding {
                    name,
                    slot,
                    ty: final_ty,
                    declared_ty,
                    mutable,
                    is_loop_induction: false,
                    ownership,
                    scope_depth: self.scope_depth,
                    comptime_val: if mutable { None } else { init.comptime },
                });
                out.push(SirStmt::Let {
                    slot,
                    init: init.sir,
                });
                self.eat_optional_semi()
            }
            TokenKind::Const => {
                self.lexer.next_token()?;
                let (name, span) = self.expect_ident("constant")?;
                let explicit_ty = if self.lexer.peek()?.kind == TokenKind::Colon {
                    self.lexer.next_token()?;
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Eq, "`=`")?;
                let prev_ct = std::mem::replace(&mut self.in_comptime_eval, true);
                let init_res = self.parse_expr();
                self.in_comptime_eval = prev_ct;
                let init = init_res?;
                let cval = init.comptime.clone().ok_or_else(|| {
                    Diagnostic::error(
                        "E0402",
                        format!("`const {name}` requires a compile-time constant expression"),
                        span,
                        "not known at compile time",
                    )
                    .with_fix(format!("use `let {name} = ...` for runtime values"))
                })?;
                if let Some(ref decl) = explicit_ty {
                    self.verify_type_compat(decl, &init.ty, span, &name)?;
                }
                let slot = self.alloc_local(name.clone(), init.ty.clone());
                self.scopes.push(VarBinding {
                    name,
                    slot,
                    ty: init.ty,
                    declared_ty: explicit_ty.unwrap_or_else(Type::int),
                    mutable: false,
                    is_loop_induction: false,
                    ownership: Ownership::Copyable,
                    scope_depth: self.scope_depth,
                    comptime_val: Some(cval),
                });
                out.push(SirStmt::Let {
                    slot,
                    init: init.sir,
                });
                self.report.comptime_folds += 1;
                self.eat_optional_semi()
            }
            TokenKind::Comptime => {
                self.lexer.next_token()?;
                self.parse_comptime_stmt_in_fn(out)
            }
            TokenKind::If => self.parse_if_stmt(out),
            TokenKind::Match => self.parse_match_stmt(out),
            TokenKind::While => self.parse_while_stmt(out),
            TokenKind::For => self.parse_for_stmt(out, false),
            TokenKind::ParFor => {
                if self.current_fn_irq_safe {
                    let t = self.lexer.peek()?;
                    return Err(Diagnostic::error(
                        "E0509",
                        format!(
                            "`irq_safe fn {}` cannot spawn worker threads via `par_for`",
                            self.current_fn_name
                        ),
                        t.span,
                        "thread spawning is forbidden in interrupt context",
                    )
                    .with_why(
                        "Interrupt handlers execute with interrupts masked and cannot invoke `clone` or wait on worker threads.",
                    )
                    .with_fix("use a bounded sequential `for` loop inside `irq_safe fn`"));
                }
                self.parse_for_stmt(out, true)
            }
            TokenKind::Return => {
                let ret_tok = self.lexer.next_token()?;
                if self.in_defer_depth > 0 {
                    return Err(Diagnostic::error(
                        "E0603",
                        "cannot `return` from inside a `defer` or `errdefer` block",
                        ret_tok.span,
                        "control-flow hijack inside `defer` is forbidden",
                    )
                    .with_fix("keep `defer` blocks strictly for cleanup side-effects"));
                }
                let next = self.lexer.peek()?;
                let has_val = !next.had_newline
                    && next.kind != TokenKind::RBrace
                    && next.kind != TokenKind::Semi
                    && next.kind != TokenKind::Eof;
                if has_val {
                    let prev_hint = self.expected_ty_hint.clone();
                    self.expected_ty_hint = Some(self.current_ret_ty.clone());
                    let val_res = self.parse_expr();
                    self.expected_ty_hint = prev_hint;
                    let val = val_res?;
                    out.append(&mut self.pending_stmts);
                    let expected = self.current_ret_ty.clone();
                    self.verify_type_compat(&expected, &val.ty, ret_tok.span, "return value")?;
                    if self.is_linear_type(&val.ty) {
                        self.consume_linear_expr(&val.sir, &val.ty, ret_tok.span)?;
                    }
                    if self.type_contains_slice(&expected)
                        && Self::expr_uses_local_frame_slice(
                            &val.sir,
                            &self.local_slice_tainted_slots,
                        )
                    {
                        return Err(Diagnostic::error(
                            "E0704",
                            format!(
                                "cannot return `{}` containing a slice derived from a stack-local array or buffer in `{}` (stack frame is deallocated on return)",
                                self.pretty_type_display(&expected),
                                self.current_fn_name
                            ),
                            ret_tok.span,
                            "stack-local slice would dangle after `return`",
                        )
                        .with_why(
                            "Golda enforces 100% memory-safe zero-copy slices without `'a` lifetime annotations by ensuring returned slices originate from caller slice parameters (`&[T]`) rather than stack-local arrays.",
                        )
                        .with_fix(
                            "pass the backing slice `&[T]` in as a function parameter, or return an owned value (`[T; N]` / `OwnedBuf`) instead",
                        ));
                    }
                    if !self.current_ensures.is_empty() {
                        self.verify_ensures_on_return(Some(&val), ret_tok.span)?;
                    }

                    if let Some(sret_slot) = self.current_sret_slot {
                        // Evaluate/spill struct return BEFORE running `defer`/`errdefer`!
                        let leaf_exprs = if !self.defers.is_empty() {
                            let tmp_s = self.spill_struct_expr_to_slot(val.sir, &expected, out);
                            let n = match &expected {
                                Type::Struct(sn) => self
                                    .structs
                                    .iter()
                                    .find(|s| s.name == *sn)
                                    .map(|s| s.fields.len())
                                    .unwrap_or(1),
                                _ => 1,
                            };
                            (0..n)
                                .map(|q| SirExpr::FieldLoad {
                                    base_slot: tmp_s,
                                    offset_slots: q,
                                })
                                .collect::<Vec<_>>()
                        } else {
                            self.extract_value_leaf_exprs(val.sir, &expected, out)
                        };

                        let err_tag_opt = match &expected {
                            Type::Struct(sn) => self.adts.get(sn).and_then(|a| match a.kind {
                                crate::adt_generics::AdtKind::Option { .. } => Some(0i64),
                                crate::adt_generics::AdtKind::Result { .. } => Some(1i64),
                                _ => None,
                            }),
                            _ => None,
                        };
                        let has_errdefers = self.defers.iter().any(|d| d.is_errdefer);

                        // Peek whether `val` was a direct `Ok`/`Err`/`Some`/`None` constructor if we spilled!
                        let known_const_tag = if let Some(SirStmt::Let {
                            init: SirExpr::StructLit { fields, .. },
                            ..
                        }) = out.last()
                        {
                            fields.first().and_then(|f| match f {
                                SirExpr::Int(t) => Some(*t),
                                _ => None,
                            })
                        } else {
                            leaf_exprs.first().and_then(|f| match f {
                                SirExpr::Int(t) => Some(*t),
                                _ => None,
                            })
                        };

                        if let (Some(err_tag), true) = (err_tag_opt, has_errdefers) {
                            if let Some(ct_tag) = known_const_tag {
                                self.emit_scope_defers(
                                    1,
                                    self.scope_depth,
                                    ct_tag == err_tag,
                                    out,
                                )?;
                            } else {
                                // Dynamic `return res`: run `errdefer`s conditionally when `tag == err_tag`!
                                let err_only: Vec<crate::adt_generics::DeferEntry> = self
                                    .defers
                                    .iter()
                                    .rev()
                                    .filter(|d| d.is_errdefer)
                                    .cloned()
                                    .collect();
                                let saved_sc = self.scopes.clone();
                                let mut err_stmts = Vec::new();
                                for ed in err_only {
                                    self.emit_single_defer_entry(&ed, &mut err_stmts)?;
                                }
                                self.scopes = saved_sc;
                                if !err_stmts.is_empty() {
                                    out.push(SirStmt::If {
                                        cond: SirExpr::Binary {
                                            op: BinOp::Eq,
                                            lhs: Box::new(leaf_exprs[0].clone()),
                                            rhs: Box::new(SirExpr::Int(err_tag)),
                                            lhs_iv: Interval::full_i64(),
                                            rhs_iv: Interval::exact(err_tag),
                                        },
                                        then_body: err_stmts,
                                        else_body: Vec::new(),
                                    });
                                }
                                self.emit_scope_defers(1, self.scope_depth, false, out)?;
                            }
                        } else {
                            self.emit_scope_defers(1, self.scope_depth, false, out)?;
                        }

                        self.check_unfreed_linear_in_scope(1, ret_tok.span)?;
                        for (field, value) in leaf_exprs.into_iter().enumerate() {
                            out.push(SirStmt::Expr(SirExpr::StdCall {
                                func: StdFn::SretStore {field},
                                args: vec![SirExpr::Var(sret_slot), value],
                            }));
                        }
                        out.push(SirStmt::Return(Some(SirExpr::Int(0))));
                    } else if !self.defers.is_empty() {
                        let ret_tmp = self.alloc_local("__ret_val".to_string(), expected);
                        out.push(SirStmt::Let {
                            slot: ret_tmp,
                            init: val.sir,
                        });
                        self.emit_scope_defers(1, self.scope_depth, false, out)?;
                        self.check_unfreed_linear_in_scope(1, ret_tok.span)?;
                        out.push(SirStmt::Return(Some(SirExpr::Var(ret_tmp))));
                    } else {
                        self.check_unfreed_linear_in_scope(1, ret_tok.span)?;
                        out.push(SirStmt::Return(Some(val.sir)));
                    }
                } else {
                    self.emit_scope_defers(1, self.scope_depth, false, out)?;
                    self.check_unfreed_linear_in_scope(1, ret_tok.span)?;
                    if !matches!(self.current_ret_ty, Type::Void) {
                        return Err(Diagnostic::error(
                            "E0110",
                            format!(
                                "expected return value of type `{}`",
                                self.current_ret_ty.display()
                            ),
                            ret_tok.span,
                            "empty `return` in non-void function",
                        )
                        .with_fix(format!(
                            "return a value of type `{}`",
                            self.current_ret_ty.display()
                        )));
                    }
                    if !self.current_ensures.is_empty() {
                        self.verify_ensures_on_return(None, ret_tok.span)?;
                    }
                    out.push(SirStmt::Return(None));
                }
                self.eat_optional_semi()
            }
            TokenKind::Break => {
                let t = self.lexer.next_token()?;
                if self.in_defer_depth > 0 {
                    return Err(Diagnostic::error(
                        "E0603",
                        "cannot `break` from inside a `defer` or `errdefer` block",
                        t.span,
                        "control-flow hijack inside `defer` is forbidden",
                    ));
                }
                if self.in_loop_depth == 0 {
                    return Err(Diagnostic::error(
                        "E0014",
                        "`break` used outside of a loop",
                        t.span,
                        "not inside `while` or `for`",
                    ));
                }
                self.emit_scope_defers(self.scope_depth, self.scope_depth, false, out)?;
                out.push(SirStmt::Break);
                self.eat_optional_semi()
            }
            TokenKind::Continue => {
                let t = self.lexer.next_token()?;
                if self.in_defer_depth > 0 {
                    return Err(Diagnostic::error(
                        "E0603",
                        "cannot `continue` from inside a `defer` or `errdefer` block",
                        t.span,
                        "control-flow hijack inside `defer` is forbidden",
                    ));
                }
                if self.in_loop_depth == 0 {
                    return Err(Diagnostic::error(
                        "E0014",
                        "`continue` used outside of a loop",
                        t.span,
                        "not inside `while` or `for`",
                    ));
                }
                self.emit_scope_defers(self.scope_depth, self.scope_depth, false, out)?;
                out.push(SirStmt::Continue);
                self.eat_optional_semi()
            }
            TokenKind::LBrace => {
                let blk = self.parse_block(true)?;
                out.extend(blk);
                Ok(())
            }
            _ => self.parse_assign_or_expr_stmt(out),
        }
    }

    fn verify_ensures_on_return(
        &self,
        ret_val: Option<&ExprOut>,
        ret_span: Span,
    ) -> Result<(), Diagnostic> {
        let mut env: HashMap<String, Interval> = HashMap::new();
        let mut slot_names: HashMap<usize, String> = HashMap::new();
        for b in &self.scopes {
            slot_names.insert(b.slot, b.name.clone());
            let iv = match b.comptime_val {
                Some(ComptimeVal::Int(v)) => Interval::exact(v),
                Some(ComptimeVal::Bool(bv)) => Interval::exact(i64::from(bv)),
                _ => b.ty.interval(),
            };
            env.insert(b.name.clone(), iv);
        }

        let mut subst: HashMap<String, hw_safety::ContractExpr> = HashMap::new();
        if let Some(v) = ret_val {
            let res_iv = match v.comptime {
                Some(ComptimeVal::Int(iv)) => Interval::exact(iv),
                Some(ComptimeVal::Bool(bv)) => Interval::exact(i64::from(bv)),
                _ => v.ty.interval(),
            };
            env.insert("result".to_string(), res_iv);
            if let Some(sym_res) = hw_safety::sir_to_contract_expr(&v.sir, &slot_names) {
                subst.insert("result".to_string(), sym_res);
            }
        }

        for clause in &self.current_ensures {
            let truth = hw_safety::eval_contract_truth(&clause.expr, &env, &subst);
            if truth != Truth::True {
                let res_desc = env
                    .get("result")
                    .map(|iv| format!("[{}..{}]", iv.lo, iv.hi))
                    .unwrap_or_else(|| "void".to_string());
                return Err(Diagnostic::error(
                    "E0508",
                    format!(
                        "postcondition `{}` on `{}` could not be proven at `return` (return value interval `{res_desc}`, verdict `{truth:?}`)",
                        clause.source_text, self.current_fn_name
                    ),
                    ret_span.merge(clause.span),
                    "unproven or violated `ensures` postcondition",
                )
                .with_why(
                    "Golda statically verifies every `ensures` contract at compile time using affine symbolic cancellation and 128-bit interval arithmetic (zero runtime overhead).",
                )
                .with_fix(
                    "strengthen the `requires` precondition, clamp/bound the returned value, or adjust the `ensures` postcondition",
                ));
            }
        }
        Ok(())
    }

    fn parse_comptime_stmt_in_fn(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        match peek.kind {
            TokenKind::If => {
                self.lexer.next_token()?;
                let cond = self.parse_expr()?;
                let b = match cond.comptime {
                    Some(ComptimeVal::Bool(b)) => b,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0402",
                            "`comptime if` condition must be a compile-time `bool`",
                            peek.span,
                            "not a compile-time boolean",
                        )
                        .with_fix("use `@target_os() == \"linux\"`, `@has_field(T, \"x\")`, or `const` expressions"));
                    }
                };
                if b {
                    let taken = self.parse_block(true)?;
                    out.extend(taken);
                    if self.lexer.peek()?.kind == TokenKind::Else {
                        self.lexer.next_token()?;
                        self.skip_balanced_braces_or_if()?;
                    }
                } else {
                    self.skip_balanced_braces_or_if()?;
                    if self.lexer.peek()?.kind == TokenKind::Else {
                        self.lexer.next_token()?;
                        if self.lexer.peek()?.kind == TokenKind::If {
                            return self.parse_comptime_stmt_in_fn(out);
                        }
                        let else_taken = self.parse_block(true)?;
                        out.extend(else_taken);
                    }
                }
                self.report.comptime_folds += 1;
                Ok(())
            }
            TokenKind::For => {
                self.lexer.next_token()?;
                let (var_name, vspan) = self.expect_ident("comptime loop variable")?;
                self.expect(&TokenKind::In, "`in`")?;
                let start_e = self.parse_expr()?;
                let inclusive = if self.lexer.peek()?.kind == TokenKind::DotDotEq {
                    self.lexer.next_token()?;
                    true
                } else {
                    self.expect(&TokenKind::DotDot, "`..`")?;
                    false
                };
                let end_e = self.parse_expr()?;
                let (Some(ComptimeVal::Int(s)), Some(ComptimeVal::Int(mut e))) =
                    (start_e.comptime, end_e.comptime)
                else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`comptime for` bounds must be compile-time integers",
                        vspan,
                        "bounds are not compile-time constants",
                    ));
                };
                if inclusive {
                    e += 1;
                }
                if (e - s) > 1024 {
                    return Err(Diagnostic::error(
                        "E0401",
                        format!("`comptime for` unroll count ({}) exceeds 1024", e - s),
                        vspan,
                        "unroll bound too large",
                    )
                    .with_fix("use a regular `for` loop (Golda's superoptimizer still collapses/vectorizes it!)"));
                }
                let body_src = self.capture_brace_block_source()?;
                for iter_val in s..e {
                    let sub_src = format!(
                        "{{ const {var_name}: int[{iter_val}..{iter_val}] = {iter_val};\n{body_src}\n}}"
                    );
                    self.splice_and_parse_stmts(&sub_src, out)?;
                }
                self.report.comptime_folds += 1;
                Ok(())
            }
            _ => {
                let (name, span) = self.expect_ident("comptime binding")?;
                if self.lexer.peek()?.kind == TokenKind::Colon {
                    self.lexer.next_token()?;
                    let _ = self.parse_type()?;
                }
                self.expect(&TokenKind::Eq, "`=`")?;
                let init = self.parse_expr()?;
                let cval = init.comptime.clone().ok_or_else(|| {
                    Diagnostic::error(
                        "E0402",
                        format!("`comptime {name}` expression could not be evaluated at compile time"),
                        span,
                        "depends on runtime state",
                    )
                })?;
                let slot = self.alloc_local(name.clone(), init.ty.clone());
                let mut sir = init.sir;
                if let SirExpr::ArrayLit { slot: s, .. } = &mut sir {
                    *s = slot;
                }
                self.scopes.push(VarBinding {
                    name,
                    slot,
                    ty: init.ty,
                    declared_ty: cval.to_type(),
                    mutable: false,
                    is_loop_induction: false,
                    ownership: Ownership::Copyable,
                    scope_depth: self.scope_depth,
                    comptime_val: Some(cval),
                });
                out.push(SirStmt::Let { slot, init: sir });
                self.report.comptime_folds += 1;
                self.eat_optional_semi()
            }
        }
    }

    fn capture_brace_block_source(&mut self) -> Result<String, Diagnostic> {
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut toks = Vec::new();
        let mut depth = 1usize;
        while depth > 0 {
            let t = self.lexer.next_token()?;
            if t.kind == TokenKind::Eof {
                return Err(Diagnostic::error(
                    "E0009",
                    "unterminated `{` block",
                    t.span,
                    "expected `}`",
                ));
            }
            if t.had_newline {
                toks.push("\n".to_string());
            }
            match t.kind {
                TokenKind::LBrace => {
                    depth += 1;
                    toks.push("{".to_string());
                }
                TokenKind::RBrace => {
                    depth -= 1;
                    if depth > 0 {
                        toks.push("}".to_string());
                    }
                }
                _ => toks.push(Self::token_to_source(&t.kind)),
            }
        }
        Ok(toks.join(" "))
    }

    fn skip_balanced_braces_or_if(&mut self) -> Result<(), Diagnostic> {
        if self.lexer.peek()?.kind == TokenKind::If {
            self.lexer.next_token()?;
            while self.lexer.peek()?.kind != TokenKind::LBrace
                && self.lexer.peek()?.kind != TokenKind::Eof
            {
                self.lexer.next_token()?;
            }
            let _ = self.capture_brace_block_source()?;
            if self.lexer.peek()?.kind == TokenKind::Else {
                self.lexer.next_token()?;
                self.skip_balanced_braces_or_if()?;
            }
            Ok(())
        } else {
            let _ = self.capture_brace_block_source()?;
            Ok(())
        }
    }

    fn apply_refine_facts(&mut self, facts: &[RefineFact]) {
        for fact in facts {
            for b in self.scopes.iter_mut().rev() {
                if b.slot == fact.slot {
                    if let Type::Int(mut iv) = b.ty {
                        if let Some(ex) = fact.exact {
                            iv = Interval::range(ex, ex);
                            // Only immutable bindings may be folded to a comptime
                            // constant: a `mut` variable stays a live slot so it
                            // remains a valid assignment target (E0015 guard).
                            if !b.mutable {
                                b.comptime_val = Some(ComptimeVal::Int(ex as i64));
                            }
                        } else {
                            if let Some(lo) = fact.min_lo {
                                iv.lo = iv.lo.max(lo);
                            }
                            if let Some(hi) = fact.max_hi {
                                iv.hi = iv.hi.min(hi);
                            }
                            if let Some(ne) = fact.not_equal {
                                if iv.lo == ne {
                                    iv.lo += 1;
                                }
                                if iv.hi == ne {
                                    iv.hi -= 1;
                                }
                                if ne == 0 {
                                    iv.non_zero = true;
                                }
                            }
                            iv.non_zero = iv.non_zero || iv.lo > 0 || iv.hi < 0;
                        }
                        b.ty = Type::Int(iv);
                    }
                    break;
                }
            }
        }
    }

    fn widen_mutable_vars_for_loop(&mut self) {
        for b in &mut self.scopes {
            if b.mutable && matches!(b.ty, Type::Int(_)) {
                b.ty = b.declared_ty.clone();
                b.comptime_val = None;
            }
        }
    }

    fn parse_if_stmt(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        let if_tok = self.expect(&TokenKind::If, "`if`")?;
        let cond = self.parse_expr()?;
        out.append(&mut self.pending_stmts);
        if !matches!(cond.ty, Type::Bool) {
            return Err(Diagnostic::error(
                "E0100",
                format!(
                    "`if` condition must be `bool`, found `{}`",
                    cond.ty.display()
                ),
                if_tok.span,
                "expected `bool` condition",
            )
            .with_fix("write an explicit comparison such as `x != 0` or `x > 0`"));
        }

        // Specializing an @fn must not execute diagnostics in a discarded branch.
        if self.in_comptime_eval {
            if let Some(ComptimeVal::Bool(take_then)) = cond.comptime {
                if take_then { out.extend(self.parse_block(true)?); }
                else { self.skip_balanced_braces_or_if()?; }
                if self.lexer.peek()?.kind == TokenKind::Else {
                    self.lexer.next_token()?;
                    if take_then { self.skip_balanced_braces_or_if()?; }
                    else if self.lexer.peek()?.kind == TokenKind::If { self.parse_if_stmt(out)?; }
                    else { out.extend(self.parse_block(true)?); }
                }
                return Ok(());
            }
        }

        let snapshot = self.scopes.clone();

        // Narrow types inside `then` branch!
        self.apply_refine_facts(&cond.refine_facts_true);
        let then_body = self.parse_block(true)?;
        let then_after = self.scopes.clone();
        let then_diverges = Self::stmts_definitely_diverge(&then_body);

        self.scopes = snapshot.clone();
        self.apply_refine_facts(&cond.refine_facts_false);

        let (else_body, else_diverges) = if self.lexer.peek()?.kind == TokenKind::Else {
            self.lexer.next_token()?;
            if self.lexer.peek()?.kind == TokenKind::If {
                let mut nested = Vec::new();
                self.parse_if_stmt(&mut nested)?;
                let div = Self::stmts_definitely_diverge(&nested);
                (nested, div)
            } else {
                let blk = self.parse_block(true)?;
                let div = Self::stmts_definitely_diverge(&blk);
                (blk, div)
            }
        } else {
            (Vec::new(), false)
        };
        let else_after = self.scopes.clone();

        // Merge intervals & ownership after `if / else`!
        if then_diverges && !else_diverges {
            // Early-return guard narrowing! `else_after` already holds `refine_facts_false`!
            self.scopes = else_after;
        } else if !then_diverges && else_diverges {
            self.scopes = then_after;
        } else {
            self.scopes = snapshot;
            for i in 0..self.scopes.len() {
                if let (Some(tb), Some(eb)) = (then_after.get(i), else_after.get(i)) {
                    if let (Type::Int(iv1), Type::Int(iv2)) = (&tb.ty, &eb.ty) {
                        self.scopes[i].ty = Type::Int(iv1.join(*iv2));
                        if tb.comptime_val != eb.comptime_val {
                            self.scopes[i].comptime_val = None;
                        }
                    }
                    let name = self.scopes[i].name.clone();
                    let joined = self.join_ownership(
                        &tb.ownership,
                        &eb.ownership,
                        &name,
                        if_tok.span,
                    )?;
                    self.scopes[i].ownership = joined;
                }
            }
        }

        out.push(SirStmt::If {
            cond: cond.sir,
            then_body,
            else_body,
        });
        Ok(())
    }

    fn parse_adt_arm_head(
        &mut self,
        adt: &crate::adt_generics::AdtDef,
        scrut_slot: usize,
        arm_scope_depth: usize,
    ) -> Result<(Option<i64>, Vec<SirStmt>), Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        if matches!(peek.kind, TokenKind::Ident(ref s) if s == "_") {
            self.lexer.next_token()?;
            return Ok((None, Vec::new()));
        }
        let (first_id, first_span) = self.expect_ident("ADT variant pattern")?;
        let (vname, vspan) = if self.lexer.peek()?.kind == TokenKind::ColonColon
            || self.lexer.peek()?.kind == TokenKind::Dot
        {
            self.lexer.next_token()?;
            if self.lexer.peek()?.kind == TokenKind::LBracket {
                // Allow `Option::[int]::Some(x)` qualified generic pattern!
                self.lexer.next_token()?;
                let mut d = 1usize;
                while d > 0 && self.lexer.peek()?.kind != TokenKind::Eof {
                    match self.lexer.next_token()?.kind {
                        TokenKind::LBracket => d += 1,
                        TokenKind::RBracket => d -= 1,
                        _ => {}
                    }
                }
                self.expect(&TokenKind::ColonColon, "`::` after generic arguments in pattern")?;
            }
            self.expect_ident("ADT variant name")?
        } else {
            (first_id, first_span)
        };

        let Some(variant) = adt.variants.iter().find(|v| v.name == vname).cloned() else {
            let cands: Vec<&str> = adt.variants.iter().map(|v| v.name.as_str()).collect();
            let mut diag = Diagnostic::error(
                "E0012",
                format!(
                    "ADT `{}` has no variant `{vname}`",
                    adt.display_name
                ),
                vspan,
                "unknown ADT variant",
            );
            if let Some(sug) = suggest_closest(&vname, cands) {
                diag = diag.with_fix(format!("did you mean `{sug}`?"));
            }
            return Err(diag);
        };

        let mut bindings: Vec<(String, Span)> = Vec::new();
        if self.lexer.peek()?.kind == TokenKind::LParen {
            self.lexer.next_token()?;
            while self.lexer.peek()?.kind != TokenKind::RParen {
                let (bname, bsp) = self.expect_ident("pattern binding or `_`")?;
                bindings.push((bname, bsp));
                if self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                } else {
                    break;
                }
            }
            let close = self.expect(&TokenKind::RParen, "`)` in destructuring pattern")?;
            if bindings.len() != variant.payload_tys.len() {
                return Err(Diagnostic::error(
                    "E0104",
                    format!(
                        "variant `{}::{vname}` has {} payload field(s), but pattern binds {}",
                        adt.display_name,
                        variant.payload_tys.len(),
                        bindings.len()
                    ),
                    vspan.merge(close.span),
                    "destructuring arity mismatch",
                ));
            }
        } else if !variant.payload_tys.is_empty() {
            return Err(Diagnostic::error(
                "E0104",
                format!(
                    "variant `{}::{vname}` carries {} payload value(s); destructure with `{vname}({})`",
                    adt.display_name,
                    variant.payload_tys.len(),
                    vec!["_"; variant.payload_tys.len()].join(", ")
                ),
                vspan,
                "missing payload bindings in `match` arm",
            ));
        }

        let mut arm_prologue = Vec::new();
        for ((bname, bsp), (pty, f_indices)) in bindings
            .into_iter()
            .zip(variant.payload_tys.iter().zip(variant.payload_field_indices.iter()))
        {
            if bname == "_" {
                continue;
            }
            let b_slot = self.alloc_local(bname.clone(), pty.clone());
            if self.local_slice_tainted_slots.contains(&scrut_slot)
                && self.type_contains_slice(pty)
            {
                self.local_slice_tainted_slots.insert(b_slot);
            }
            let init_expr = match pty {
                Type::Struct(_) => SirExpr::StructLit {
                    slot: b_slot,
                    fields: f_indices
                        .iter()
                        .map(|&fi| SirExpr::FieldLoad {
                            base_slot: scrut_slot,
                            offset_slots: fi,
                        })
                        .collect(),
                },
                Type::Str | Type::Ref(_) | Type::Slice { mutable: false, .. } => SirExpr::StdCall {
                    func: StdFn::FatPtrMake,
                    args: vec![
                        SirExpr::FieldLoad {
                            base_slot: scrut_slot,
                            offset_slots: f_indices[0],
                        },
                        SirExpr::FieldLoad {
                            base_slot: scrut_slot,
                            offset_slots: f_indices[1],
                        },
                    ],
                },
                Type::Array(elem, len) => {
                    let _ = (elem, len);
                    SirExpr::ArrayLit {
                        slot: b_slot,
                        elems: f_indices
                            .iter()
                            .map(|&fi| SirExpr::FieldLoad {
                                base_slot: scrut_slot,
                                offset_slots: fi,
                            })
                            .collect(),
                    }
                }
                _ => {
                    let raw = SirExpr::FieldLoad {
                        base_slot: scrut_slot,
                        offset_slots: f_indices[0],
                    };
                    Self::wrap_sir_to_type(raw, pty)
                }
            };
            arm_prologue.push(SirStmt::Let {
                slot: b_slot,
                init: init_expr,
            });
            let ownership = self.ownership_for_type(pty, bsp);
            self.scopes.push(VarBinding {
                name: bname,
                slot: b_slot,
                ty: pty.clone(),
                declared_ty: pty.clone(),
                mutable: false,
                is_loop_induction: false,
                ownership,
                scope_depth: arm_scope_depth,
                comptime_val: None,
            });
        }

        Ok((Some(variant.tag), arm_prologue))
    }

    fn check_adt_exhaustiveness(
        adt: &crate::adt_generics::AdtDef,
        covered_tags: &[i64],
        has_wildcard: bool,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if has_wildcard {
            return Ok(());
        }
        let missing: Vec<String> = adt
            .variants
            .iter()
            .filter(|v| !covered_tags.contains(&v.tag))
            .map(|v| {
                if v.payload_tys.is_empty() {
                    format!("`{}::{}`", adt.display_name, v.name)
                } else {
                    let holes = vec!["_"; v.payload_tys.len()].join(", ");
                    format!("`{}::{}({holes})`", adt.display_name, v.name)
                }
            })
            .collect();
        if !missing.is_empty() {
            return Err(Diagnostic::error(
                "E0108",
                format!(
                    "non-exhaustive `match` on `{}`: missing {}",
                    adt.display_name,
                    missing.join(", ")
                ),
                span,
                "missing ADT variant(s)",
            )
            .with_fix(format!(
                "handle {} or add a wildcard arm `_ => ...`",
                missing[0]
            )));
        }
        Ok(())
    }

    fn emit_adt_arms_as_stmts(
        scrut_slot: usize,
        mut arms: Vec<(Option<i64>, Vec<SirStmt>)>,
        has_wildcard: bool,
        out: &mut Vec<SirStmt>,
    ) {
        if !has_wildcard {
            if let Some(last) = arms.last_mut() {
                // Proven exhaustive ADT match: final variant needs zero extra branch!
                last.0 = None;
            }
        }
        let tag_load = SirExpr::FieldLoad {
            base_slot: scrut_slot,
            offset_slots: 0,
        };
        if arms.len() >= 3 {
            let mut cases: Vec<(Vec<i64>, Vec<SirStmt>)> = Vec::new();
            let mut default_body = Vec::new();
            for (tag_opt, body) in arms {
                match tag_opt {
                    Some(t) => cases.push((vec![t], body)),
                    None => default_body = body,
                }
            }
            out.push(SirStmt::Switch {
                scrut: tag_load,
                cases,
                default_body,
            });
        } else {
            let mut current_else = Vec::new();
            for (tag_opt, body) in arms.into_iter().rev() {
                match tag_opt {
                    None => current_else = body,
                    Some(t) => {
                        let cond = SirExpr::Binary {
                            op: BinOp::Eq,
                            lhs: Box::new(tag_load.clone()),
                            rhs: Box::new(SirExpr::Int(t)),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::exact(t),
                        };
                        current_else = vec![SirStmt::If {
                            cond,
                            then_body: body,
                            else_body: current_else,
                        }];
                    }
                }
            }
            out.extend(current_else);
        }
    }

    fn parse_adt_match_stmt(
        &mut self,
        adt: &crate::adt_generics::AdtDef,
        scrut: ExprOut,
        m_span: Span,
        out: &mut Vec<SirStmt>,
    ) -> Result<(), Diagnostic> {
        let scrut_slot = self.spill_struct_expr_to_slot(scrut.sir, &scrut.ty, out);
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut arms: Vec<(Option<i64>, Vec<SirStmt>)> = Vec::new();
        let mut covered_tags = Vec::new();
        let mut has_wildcard = false;

        while self.lexer.peek()?.kind != TokenKind::RBrace {
            self.scope_depth += 1;
            let arm_depth = self.scope_depth;
            let (tag_opt, mut arm_stmts) =
                self.parse_adt_arm_head(adt, scrut_slot, arm_depth)?;
            if let Some(t) = tag_opt {
                covered_tags.push(t);
            } else {
                has_wildcard = true;
            }
            self.expect(&TokenKind::FatArrow, "`=>`")?;
            if self.lexer.peek()?.kind == TokenKind::LBrace {
                let blk = self.parse_block(false)?;
                arm_stmts.extend(blk);
            } else {
                self.parse_stmt(&mut arm_stmts)?;
            }
            if !Self::stmts_definitely_diverge(&arm_stmts) {
                self.emit_scope_defers(arm_depth, arm_depth, false, &mut arm_stmts)?;
                self.check_unfreed_linear_in_scope(arm_depth, m_span)?;
            }
            self.defers.retain(|d| d.scope_depth < arm_depth);
            self.scopes.retain(|b| b.scope_depth < arm_depth);
            self.scope_depth -= 1;

            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
            arms.push((tag_opt, arm_stmts));
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        Self::check_adt_exhaustiveness(adt, &covered_tags, has_wildcard, m_span.merge(end.span))?;
        Self::emit_adt_arms_as_stmts(scrut_slot, arms, has_wildcard, out);
        Ok(())
    }

    fn parse_match_expr(&mut self, m_span: Span) -> Result<ExprOut, Diagnostic> {
        let scrut = self.parse_expr()?;
        let mut match_stmts = std::mem::take(&mut self.pending_stmts);

        if let Type::Struct(ref sname) = scrut.ty {
            if let Some(adt) = self.adts.get(sname).cloned() {
                let scrut_slot =
                    self.spill_struct_expr_to_slot(scrut.sir, &scrut.ty, &mut match_stmts);
                self.expect(&TokenKind::LBrace, "`{`")?;
                let mut raw_arms: Vec<(Option<i64>, Vec<SirStmt>, ExprOut)> = Vec::new();
                let mut covered_tags = Vec::new();
                let mut has_wildcard = false;

                while self.lexer.peek()?.kind != TokenKind::RBrace {
                    self.scope_depth += 1;
                    let arm_depth = self.scope_depth;
                    let (tag_opt, mut arm_stmts) =
                        self.parse_adt_arm_head(&adt, scrut_slot, arm_depth)?;
                    if let Some(t) = tag_opt {
                        covered_tags.push(t);
                    } else {
                        has_wildcard = true;
                    }
                    self.expect(&TokenKind::FatArrow, "`=>`")?;
                    let val = if self.lexer.peek()?.kind == TokenKind::LBrace {
                        self.lexer.next_token()?;
                        let v = self.parse_expr()?;
                        arm_stmts.append(&mut self.pending_stmts);
                        self.eat_optional_semi()?;
                        self.expect(&TokenKind::RBrace, "`}`")?;
                        v
                    } else {
                        let v = self.parse_expr()?;
                        arm_stmts.append(&mut self.pending_stmts);
                        v
                    };
                    self.emit_scope_defers(arm_depth, arm_depth, false, &mut arm_stmts)?;
                    self.check_unfreed_linear_in_scope(arm_depth, m_span)?;
                    self.defers.retain(|d| d.scope_depth < arm_depth);
                    self.scopes.retain(|b| b.scope_depth < arm_depth);
                    self.scope_depth -= 1;

                    if self.lexer.peek()?.kind == TokenKind::Comma
                        || self.lexer.peek()?.kind == TokenKind::Semi
                    {
                        self.lexer.next_token()?;
                    }
                    raw_arms.push((tag_opt, arm_stmts, val));
                }
                let end = self.expect(&TokenKind::RBrace, "`}`")?;
                Self::check_adt_exhaustiveness(
                    &adt,
                    &covered_tags,
                    has_wildcard,
                    m_span.merge(end.span),
                )?;
                if raw_arms.is_empty() {
                    return Err(Diagnostic::error(
                        "E0108",
                        "empty `match` expression",
                        m_span.merge(end.span),
                        "expected at least one arm",
                    ));
                }
                let mut res_ty = match &raw_arms[0].2.ty {
                    Type::Int(_) => Type::int(),
                    other => other.clone(),
                };
                for (_, _, av) in &raw_arms[1..] {
                    if !res_ty.same_base(&av.ty) {
                        return Err(Diagnostic::error(
                            "E0100",
                            format!(
                                "`match` expression arms have incompatible types `{}` and `{}`",
                                res_ty.display(),
                                av.ty.display()
                            ),
                            m_span.merge(end.span),
                            "arm types must match",
                        ));
                    }
                    if res_ty.is_int() {
                        res_ty = Type::Int(res_ty.interval().join(av.ty.interval()));
                    }
                }
                let res_slot = self.alloc_local("__match_res".to_string(), res_ty.clone());
                // Initialize `res_slot` with zero/default `StructLit` or scalar so `sroa_escape` scalarizes cleanly!
                let init_res = match &res_ty {
                    Type::Struct(rs) => {
                        let fields = self
                            .structs
                            .iter()
                            .find(|s| s.name == *rs)
                            .map(|s| {
                                s.fields
                                    .iter()
                                    .map(|(_, ft)| crate::adt_generics::default_zero_sir_for_scalar(ft))
                                    .collect()
                            })
                            .unwrap_or_else(|| vec![SirExpr::Int(0)]);
                        SirExpr::StructLit {
                            slot: res_slot,
                            fields,
                        }
                    }
                    other => crate::adt_generics::default_zero_sir_for_scalar(other),
                };
                match_stmts.push(SirStmt::Let {
                    slot: res_slot,
                    init: init_res,
                });
                let mut lowered_arms = Vec::with_capacity(raw_arms.len());
                for (tag_opt, mut astmts, aval) in raw_arms {
                    if matches!(res_ty, Type::Struct(_)) {
                        let leaves =
                            self.extract_value_leaf_exprs(aval.sir, &res_ty, &mut astmts);
                        for (q, le) in leaves.into_iter().enumerate() {
                            astmts.push(SirStmt::FieldAssign {
                                base_slot: res_slot,
                                offset_slots: q,
                                val: le,
                            });
                        }
                    } else {
                        astmts.push(SirStmt::Assign {
                            slot: res_slot,
                            val: Self::wrap_sir_to_type(aval.sir, &res_ty),
                        });
                    }
                    lowered_arms.push((tag_opt, astmts));
                }
                Self::emit_adt_arms_as_stmts(scrut_slot, lowered_arms, has_wildcard, &mut match_stmts);
                self.pending_stmts.extend(match_stmts);
                return Ok(ExprOut::simple(SirExpr::Var(res_slot), res_ty, None));
            }
        }

        // Scalar / Enum `match` expression!
        let tmp_slot = self.alloc_local("__match_scrut".into(), scrut.ty.clone());
        match_stmts.push(SirStmt::Let {
            slot: tmp_slot,
            init: scrut.sir,
        });
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut arms: Vec<(Option<SirExpr>, Vec<SirStmt>, ExprOut)> = Vec::new();
        let mut covered_vals = Vec::new();
        let mut has_wildcard = false;
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let pat = if matches!(self.lexer.peek()?.kind, TokenKind::Ident(ref s) if s == "_") {
                self.lexer.next_token()?;
                has_wildcard = true;
                None
            } else {
                let pe = self.parse_expr()?;
                if let Some(ComptimeVal::Int(v)) = pe.comptime {
                    covered_vals.push(v);
                }
                Some(pe.sir)
            };
            self.expect(&TokenKind::FatArrow, "`=>`")?;
            let mut arm_pre = Vec::new();
            let val = if self.lexer.peek()?.kind == TokenKind::LBrace {
                self.lexer.next_token()?;
                let v = self.parse_expr()?;
                arm_pre.append(&mut self.pending_stmts);
                self.eat_optional_semi()?;
                self.expect(&TokenKind::RBrace, "`}`")?;
                v
            } else {
                let v = self.parse_expr()?;
                arm_pre.append(&mut self.pending_stmts);
                v
            };
            if self.lexer.peek()?.kind == TokenKind::Comma
                || self.lexer.peek()?.kind == TokenKind::Semi
            {
                self.lexer.next_token()?;
            }
            arms.push((pat, arm_pre, val));
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        if let Type::Enum(ref ename) = scrut.ty {
            if !has_wildcard {
                if let Some(edef) = self.enums.iter().find(|e| e.name == *ename) {
                    let missing: Vec<&str> = edef
                        .variants
                        .iter()
                        .filter(|(_, val)| !covered_vals.contains(val))
                        .map(|(n, _)| n.as_str())
                        .collect();
                    if !missing.is_empty() {
                        return Err(Diagnostic::error(
                            "E0108",
                            format!(
                                "non-exhaustive `match` on enum `{ename}`: missing {}",
                                missing
                                    .iter()
                                    .map(|v| format!("`{ename}::{v}`"))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            m_span.merge(end.span),
                            "missing enum variant(s)",
                        ));
                    }
                }
            }
        }
        let res_ty = match &arms[0].2.ty {
            Type::Int(_) => Type::int(),
            other => other.clone(),
        };
        let res_slot = self.alloc_local("__match_res".into(), res_ty.clone());
        match_stmts.push(SirStmt::Let {
            slot: res_slot,
            init: crate::adt_generics::default_zero_sir_for_scalar(&res_ty),
        });
        let mut current_else = Vec::new();
        let n_arms = arms.len();
        for (idx, (pat, mut astmts, aval)) in arms.into_iter().enumerate().rev() {
            astmts.push(SirStmt::Assign {
                slot: res_slot,
                val: Self::wrap_sir_to_type(aval.sir, &res_ty),
            });
            let is_last_exhaustive =
                idx + 1 == n_arms && matches!(scrut.ty, Type::Enum(_)) && !has_wildcard;
            match pat {
                None => current_else = astmts,
                Some(_) if is_last_exhaustive => current_else = astmts,
                Some(pe) => {
                    let cond = SirExpr::Binary {
                        op: BinOp::Eq,
                        lhs: Box::new(SirExpr::Var(tmp_slot)),
                        rhs: Box::new(pe),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::full_i64(),
                    };
                    current_else = vec![SirStmt::If {
                        cond,
                        then_body: astmts,
                        else_body: current_else,
                    }];
                }
            }
        }
        match_stmts.extend(current_else);
        self.pending_stmts.extend(match_stmts);
        Ok(ExprOut::simple(SirExpr::Var(res_slot), res_ty, None))
    }

    fn parse_match_stmt(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        let m_tok = self.expect(&TokenKind::Match, "`match`")?;
        let scrut = self.parse_expr()?;
        out.append(&mut self.pending_stmts);
        if let Type::Struct(ref sname) = scrut.ty {
            if let Some(adt) = self.adts.get(sname).cloned() {
                return self.parse_adt_match_stmt(&adt, scrut, m_tok.span, out);
            }
        }
        let tmp_slot = self.alloc_local("__match_scrut".into(), scrut.ty.clone());
        out.push(SirStmt::Let {
            slot: tmp_slot,
            init: scrut.sir,
        });

        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut arms: Vec<(Option<SirExpr>, Vec<SirStmt>)> = Vec::new();
        let mut covered_vals = Vec::new();
        let mut has_wildcard = false;

        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let pat = if matches!(self.lexer.peek()?.kind, TokenKind::Ident(ref s) if s == "_") {
                self.lexer.next_token()?;
                has_wildcard = true;
                None
            } else {
                let pe = self.parse_expr()?;
                if let Some(ComptimeVal::Int(v)) = pe.comptime {
                    covered_vals.push(v);
                }
                Some(pe.sir)
            };
            self.expect(&TokenKind::FatArrow, "`=>`")?;
            let body = if self.lexer.peek()?.kind == TokenKind::LBrace {
                self.parse_block(true)?
            } else {
                let mut single = Vec::new();
                self.parse_stmt(&mut single)?;
                single
            };
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
            arms.push((pat, body));
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;

        // Check enum exhaustiveness!
        if let Type::Enum(ref ename) = scrut.ty {
            if !has_wildcard {
                if let Some(edef) = self.enums.iter().find(|e| e.name == *ename) {
                    let missing: Vec<&str> = edef
                        .variants
                        .iter()
                        .filter(|(_, val)| !covered_vals.contains(val))
                        .map(|(n, _)| n.as_str())
                        .collect();
                    if !missing.is_empty() {
                        return Err(Diagnostic::error(
                            "E0108",
                            format!(
                                "non-exhaustive `match` on enum `{ename}`: missing {}",
                                missing
                                    .iter()
                                    .map(|v| format!("`{ename}::{v}`"))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            m_tok.span.merge(end.span),
                            "missing enum variant(s)",
                        )
                        .with_fix(format!(
                            "handle `{ename}::{}` or add a wildcard arm `_ => {{ ... }}`",
                            missing[0]
                        )));
                    }
                }
            }
        }

        if matches!(scrut.ty, Type::Enum(_)) && !has_wildcard {
            if let Some(last) = arms.last_mut() {
                // Proven exhaustive enum match: final variant needs zero extra branch!
                last.0 = None;
            }
        }

        // When >= 3 constant integer/enum arms are present, lower directly to `SirStmt::Switch`
        // for adaptive lowering (64-bit `bt` bitmask / O(1) jump table / binary search tree)!
        if arms
            .iter()
            .all(|(p, _)| matches!(p, None | Some(SirExpr::Int(_))))
            && arms.iter().filter(|(p, _)| p.is_some()).count() >= 3
        {
            let mut cases: Vec<(Vec<i64>, Vec<SirStmt>)> = Vec::new();
            let mut default_body = Vec::new();
            for (pat, body) in arms {
                match pat {
                    Some(SirExpr::Int(v)) => {
                        let body_sig = format!("{body:?}");
                        if let Some((vals, _)) = cases
                            .iter_mut()
                            .find(|(_, b)| format!("{b:?}") == body_sig)
                        {
                            if !vals.contains(&v) {
                                vals.push(v);
                            }
                        } else {
                            cases.push((vec![v], body));
                        }
                    }
                    None => default_body = body,
                    _ => unreachable!(),
                }
            }
            out.push(SirStmt::Switch {
                scrut: SirExpr::Var(tmp_slot),
                cases,
                default_body,
            });
            return Ok(());
        }

        // Lower arms cleanly to nested `SirStmt::If`
        let mut current_else = Vec::new();
        for (pat, body) in arms.into_iter().rev() {
            match pat {
                None => current_else = body,
                Some(pe) => {
                    let cond = SirExpr::Binary {
                        op: BinOp::Eq,
                        lhs: Box::new(SirExpr::Var(tmp_slot)),
                        rhs: Box::new(pe),
                        lhs_iv: Interval::full_i64(),
                        rhs_iv: Interval::full_i64(),
                    };
                    current_else = vec![SirStmt::If {
                        cond,
                        then_body: body,
                        else_body: current_else,
                    }];
                }
            }
        }
        out.extend(current_else);
        Ok(())
    }

    fn parse_while_stmt(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        let w_tok = self.expect(&TokenKind::While, "`while`")?;
        self.widen_mutable_vars_for_loop();
        let cond = self.parse_expr()?;
        if !matches!(cond.ty, Type::Bool) {
            return Err(Diagnostic::error(
                "E0100",
                format!(
                    "`while` condition must be `bool`, found `{}`",
                    cond.ty.display()
                ),
                w_tok.span,
                "expected `bool`",
            ));
        }
        let mut condition_pre=std::mem::take(&mut self.pending_stmts);
        let snapshot = self.scopes.clone();
        self.apply_refine_facts(&cond.refine_facts_true);
        self.in_loop_depth += 1;
        let body = self.parse_block(true)?;
        self.in_loop_depth -= 1;
        self.scopes = snapshot;
        self.widen_mutable_vars_for_loop();

        if condition_pre.is_empty(){out.push(SirStmt::While {cond:cond.sir,body});}
        else{
            condition_pre.push(SirStmt::If {cond:cond.sir,then_body:Vec::new(),else_body:vec![SirStmt::Break]});
            condition_pre.extend(body);
            out.push(SirStmt::While {cond:SirExpr::Bool(true),body:condition_pre});
        }
        Ok(())
    }

    fn parse_for_stmt(&mut self, out: &mut Vec<SirStmt>, is_parallel: bool) -> Result<(), Diagnostic> {
        let kw_tok = self.lexer.next_token()?;
        let (var_name, _vspan) = self.expect_ident("loop variable")?;
        self.expect(&TokenKind::In, "`in`")?;
        let start_e = self.parse_expr()?;
        let inclusive = if self.lexer.peek()?.kind == TokenKind::DotDotEq {
            self.lexer.next_token()?;
            true
        } else {
            self.expect(&TokenKind::DotDot, "`..` in `for` range")?;
            false
        };
        let mut end_e = self.parse_expr()?;
        if !start_e.ty.is_int() || !end_e.ty.is_int() {
            return Err(Diagnostic::error(
                "E0100",
                "`for` range bounds must be `int`",
                kw_tok.span,
                "expected integer range `start..end`",
            ));
        }

        if inclusive {
            let end_iv = end_e.ty.interval().add(Interval::exact(1));
            end_e = ExprOut::simple(
                SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(end_e.sir),
                    rhs: Box::new(SirExpr::Int(1)),
                    lhs_iv: end_e.ty.interval(),
                    rhs_iv: Interval::exact(1),
                },
                Type::Int(end_iv),
                end_e.comptime.and_then(|c| match c {
                    ComptimeVal::Int(v) => Some(ComptimeVal::Int(v + 1)),
                    _ => None,
                }),
            );
        }

        let start_iv = start_e.ty.interval();
        let end_iv = end_e.ty.interval();
        let iter_iv = if start_iv.lo <= end_iv.hi.saturating_sub(1) {
            Interval::range(start_iv.lo, end_iv.hi.saturating_sub(1))
        } else {
            Interval::range(start_iv.lo, start_iv.lo)
        };

        self.widen_mutable_vars_for_loop();
        self.scope_depth += 1;
        let loop_scope = self.scope_depth;
        let iter_slot = self.alloc_local(var_name.clone(), Type::Int(iter_iv));
        self.scopes.push(VarBinding {
            name: var_name,
            slot: iter_slot,
            ty: Type::Int(iter_iv),
            declared_ty: Type::Int(iter_iv),
            mutable: false,
            is_loop_induction: true,
            ownership: Ownership::Copyable,
            scope_depth: loop_scope,
            comptime_val: None,
        });

        let saved_cutoff = self.parallel_outer_scope_cutoff;
        if is_parallel {
            if self.in_parallel_depth == 0 {
                self.parallel_outer_scope_cutoff = loop_scope - 1;
            }
            self.in_parallel_depth += 1;
        }
        self.in_loop_depth += 1;
        let body = self.parse_block(false)?;
        self.in_loop_depth -= 1;
        if is_parallel {
            self.in_parallel_depth -= 1;
            self.parallel_outer_scope_cutoff = saved_cutoff;
        }

        self.check_unfreed_linear_in_scope(loop_scope, kw_tok.span)?;
        self.scopes.retain(|b| b.scope_depth < loop_scope);
        self.scope_depth -= 1;
        self.widen_mutable_vars_for_loop();

        out.push(SirStmt::ForRange {
            iter_slot,
            start: start_e.sir,
            end: end_e.sir,
            body,
            is_parallel,
        });
        Ok(())
    }

    fn parse_assign_or_expr_stmt(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        // Check hygienic statement macro call `macro_name(...)` first!
        if let TokenKind::Ident(ref name) = self.lexer.peek()?.kind.clone() {
            if let Some(mdef) = self.macros.get(name).cloned() {
                if !mdef.is_expr {
                    let mtok = self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::Not {
                        self.lexer.next_token()?;
                    }
                    let args_src =
                        self.capture_macro_call_args(mdef.params.len(), mtok.span, name)?;
                    let expanded = self.expand_hygienic_macro(&mdef, &args_src)?;
                    self.eat_optional_semi()?;
                    self.report.comptime_folds += 1;
                    return self.splice_and_parse_stmts(&expanded, out);
                }
            }
        }

        // Parse LHS or full expression
        let start_span = self.lexer.peek()?.span;
        let mut lhs = self.parse_expr()?;
        out.append(&mut self.pending_stmts);

        let next_kind = self.lexer.peek()?.kind.clone();
        let assign_op = match next_kind {
            TokenKind::Eq => Some(None),
            TokenKind::PlusEq => Some(Some(BinOp::Add)),
            TokenKind::MinusEq => Some(Some(BinOp::Sub)),
            TokenKind::StarEq => Some(Some(BinOp::Mul)),
            TokenKind::CaretEq => Some(Some(BinOp::BitXor)),
            TokenKind::AmpEq => Some(Some(BinOp::BitAnd)),
            TokenKind::PipeEq => Some(Some(BinOp::BitOr)),
            _ => None,
        };

        if let Some(compound_op) = assign_op {
            let op_tok = self.lexer.next_token()?;
            let prev_hint = self.expected_ty_hint.clone();
            self.expected_ty_hint = Some(lhs.ty.clone());
            let rhs_res = self.parse_expr();
            self.expected_ty_hint = prev_hint;
            let rhs = rhs_res?;
            let rhs_pre=std::mem::take(&mut self.pending_stmts);
            let rhs_effects=!rhs_pre.is_empty()||!Self::expr_is_pure(&rhs.sir,&self.fn_sigs);
            // Capture the lvalue address before the RHS, without copying the
            // aggregate that owns the destination. A compound assignment also
            // reads its old value here, exactly once (including effectful idx).
            match &mut lhs.sir{
                SirExpr::Index {idx,..}=>{
                    if rhs_effects||!Self::expr_is_pure(idx,&self.fn_sigs){
                        let mut index=ExprOut::simple((**idx).clone(),Type::int(),None);
                        self.snapshot_pending_operand(&mut index);**idx=index.sir;
                    }
                },
                SirExpr::StdCall {func:StdFn::SliceGet {..},args} if args.len()==2=>{
                    if rhs_effects||!Self::expr_is_pure(&args[1],&self.fn_sigs){
                        let mut index=ExprOut::simple(args[1].clone(),Type::int(),None);
                        self.snapshot_pending_operand(&mut index);args[1]=index.sir;
                    }
                },
                _=>{},
            }
            let mut compound_value=if compound_op.is_some(){
                let mut value=ExprOut::simple(lhs.sir.clone(),lhs.ty.clone(),None);
                if rhs_effects{self.snapshot_pending_operand(&mut value);}Some(value)
            }else{None};
            out.append(&mut self.pending_stmts);
            out.extend(rhs_pre);

            match lhs.sir {
                SirExpr::Var(slot) => {
                    let binding_idx = self
                        .scopes
                        .iter()
                        .rposition(|b| b.slot == slot)
                        .ok_or_else(|| {
                            Diagnostic::error("E0012", "invalid assignment target", start_span, "not a variable")
                        })?;
                    let b = self.scopes[binding_idx].clone();
                    if b.is_loop_induction {
                        return Err(Diagnostic::error(
                            "E0109",
                            format!("cannot mutate `for` induction variable `{}`", b.name),
                            start_span.merge(op_tok.span),
                            "loop induction variables are immutable",
                        )
                        .with_fix(format!(
                            "introduce a separate `let mut cur = {}` if you need a mutable copy",
                            b.name
                        )));
                    }
                    if !b.mutable {
                        return Err(Diagnostic::error(
                            "E0109",
                            format!("cannot mutate immutable variable `{}`", b.name),
                            start_span.merge(op_tok.span),
                            format!("`{}` was declared without `mut`", b.name),
                        )
                        .with_fix(format!(
                            "declare `{}` as mutable: `let mut {} = ...`",
                            b.name, b.name
                        )));
                    }
                    if self.in_parallel_depth > 0
                        && b.scope_depth <= self.parallel_outer_scope_cutoff
                    {
                        return Err(Diagnostic::error(
                            "E0302",
                            format!(
                                "mutating outer variable `{}` inside parallel block breaks determinism",
                                b.name
                            ),
                            start_span.merge(op_tok.span),
                            "concurrent outer mutation is forbidden",
                        )
                        .with_why("Parallel blocks in Golda are 100% race-free and bit-deterministic by construction.")
                        .with_fix(format!(
                            "replace parallel mutation with `let {} = par_reduce(start..end, 0, +, i => ...)`",
                            b.name
                        )));
                    }

                    let (val_sir, val_ty) = if let Some(bin_op) = compound_op {
                        let comb = self.build_binary_expr(
                            bin_op,
                            compound_value.take().unwrap(),
                            rhs,
                            op_tok.span,
                        )?;
                        (comb.sir, comb.ty)
                    } else {
                        (rhs.sir, rhs.ty)
                    };

                    self.verify_type_compat(&b.declared_ty, &val_ty, op_tok.span, &b.name)?;
                    let wrapped_sir = Self::wrap_sir_to_type(val_sir, &b.declared_ty);
                    if self.is_linear_type(&b.declared_ty) {
                        self.consume_linear_expr(&wrapped_sir, &b.declared_ty, op_tok.span)?;
                        self.reinitialize_linear_slot(slot, &b.declared_ty, op_tok.span)?;
                    }
                    if self.type_contains_slice(&b.declared_ty)
                        && Self::expr_uses_local_frame_slice(
                            &wrapped_sir,
                            &self.local_slice_tainted_slots,
                        )
                    {
                        self.local_slice_tainted_slots.insert(slot);
                    }
                    self.scopes[binding_idx].ty = match &b.declared_ty {
                        Type::BitInt { .. } | Type::F32 => b.declared_ty.clone(),
                        _ => val_ty,
                    };
                    self.scopes[binding_idx].comptime_val = None;
                    if matches!(b.declared_ty, Type::Struct(_)) {
                        let leaves =
                            self.extract_value_leaf_exprs(wrapped_sir, &b.declared_ty, out);
                        for (q, le) in leaves.into_iter().enumerate() {
                            out.push(SirStmt::FieldAssign {
                                base_slot: slot,
                                offset_slots: q,
                                val: le,
                            });
                        }
                    } else {
                        out.push(SirStmt::Assign {
                            slot,
                            val: wrapped_sir,
                        });
                    }
                }
                SirExpr::Index { base_slot, idx, .. } => {
                    let b = self
                        .scopes
                        .iter()
                        .rev()
                        .find(|b| b.slot == base_slot)
                        .cloned()
                        .ok_or_else(|| {
                            Diagnostic::error("E0012", "invalid array target", start_span, "")
                        })?;
                    if !b.mutable {
                        return Err(Diagnostic::error(
                            "E0109",
                            format!("cannot mutate elements of immutable array `{}`", b.name),
                            start_span,
                            "array is not declared `mut`",
                        )
                        .with_fix(format!("declare `let mut {} = ...`", b.name)));
                    }
                    if self.in_parallel_depth > 0
                        && b.scope_depth <= self.parallel_outer_scope_cutoff
                    {
                        return Err(Diagnostic::error(
                            "E0302",
                            format!(
                                "mutating outer array `{}` inside parallel block breaks determinism",
                                b.name
                            ),
                            start_span,
                            "shared mutable array write is forbidden",
                        )
                        .with_fix("use `par_reduce` to aggregate results deterministically"));
                    }
                    let elem_ty = match &b.declared_ty {
                        Type::Array(inner, _) => (**inner).clone(),
                        _ => Type::int(),
                    };
                    let val_sir = if let Some(bin_op) = compound_op {
                        let comb = self.build_binary_expr(
                            bin_op,
                            compound_value.take().unwrap(),
                            rhs,
                            op_tok.span,
                        )?;
                        Self::wrap_sir_to_type(comb.sir, &elem_ty)
                    } else {
                        self.verify_type_compat(&elem_ty, &rhs.ty, op_tok.span, &b.name)?;
                        Self::wrap_sir_to_type(rhs.sir, &elem_ty)
                    };
                    out.push(SirStmt::IndexAssign {
                        base_slot,
                        idx: *idx,
                        val: val_sir,
                    });
                }
                SirExpr::StdCall {
                    func: StdFn::SliceGet {
                        elem_size, is_f32, ..
                    },
                    args: mut get_args,
                } if get_args.len() == 2 => {
                    let idx_sir = get_args.pop().unwrap();
                    let slice_sir = get_args.pop().unwrap();
                    let SirExpr::Var(slice_slot) = slice_sir else {
                        return Err(Diagnostic::error(
                            "E0012",
                            "invalid slice assignment target",
                            start_span,
                            "",
                        ));
                    };
                    let b = self
                        .scopes
                        .iter()
                        .rev()
                        .find(|b| b.slot == slice_slot)
                        .cloned()
                        .ok_or_else(|| {
                            Diagnostic::error("E0012", "invalid slice target", start_span, "")
                        })?;
                    let Type::Slice {
                        elem: ref elem_ty,
                        mutable: slice_mut,
                    } = b.declared_ty
                    else {
                        return Err(Diagnostic::error("E0012", "not a slice", start_span, ""));
                    };
                    if !slice_mut {
                        return Err(Diagnostic::error(
                            "E0109",
                            format!("cannot mutate elements through immutable slice `{}` (`&[{}]`)", b.name, elem_ty.display()),
                            start_span,
                            "slice type is immutable `&[T]`",
                        )
                        .with_fix(format!("change slice type to `&mut [{}]`", elem_ty.display())));
                    }
                    let val_sir = if let Some(bin_op) = compound_op {
                        let comb = self.build_binary_expr(
                            bin_op,
                            compound_value.take().unwrap(),
                            rhs,
                            op_tok.span,
                        )?;
                        Self::wrap_sir_to_type(comb.sir, elem_ty)
                    } else {
                        self.verify_type_compat(elem_ty, &rhs.ty, op_tok.span, &b.name)?;
                        Self::wrap_sir_to_type(rhs.sir, elem_ty)
                    };
                    out.push(SirStmt::Expr(SirExpr::StdCall {
                        func: StdFn::SliceSet { elem_size, is_f32 },
                        args: vec![SirExpr::Var(slice_slot), idx_sir, val_sir],
                    }));
                }
                SirExpr::FieldLoad {
                    base_slot,
                    offset_slots,
                } => {
                    let b = self
                        .scopes
                        .iter()
                        .rev()
                        .find(|b| b.slot == base_slot)
                        .cloned()
                        .ok_or_else(|| {
                            Diagnostic::error("E0012", "invalid struct field target", start_span, "")
                        })?;
                    if !b.mutable {
                        return Err(Diagnostic::error(
                            "E0109",
                            format!("cannot mutate field of immutable struct `{}`", b.name),
                            start_span,
                            "struct is not declared `mut`",
                        )
                        .with_fix(format!("declare `let mut {} = ...`", b.name)));
                    }
                    let val=if let Some(op)=compound_op{self.build_binary_expr(op,compound_value.take().unwrap(),rhs,op_tok.span)?}else{rhs};
                    self.verify_type_compat(&lhs.ty,&val.ty,op_tok.span,&b.name)?;
                    let wrapped=Self::wrap_sir_to_type(val.sir,&lhs.ty);
                    if self.is_linear_type(&lhs.ty) {
                        self.consume_linear_expr(&wrapped,&lhs.ty,op_tok.span)?;
                        self.reinitialize_linear_field(base_slot,offset_slots,&lhs.ty,op_tok.span)?;
                    }
                    if matches!(&lhs.ty, Type::Struct(_)) {
                        let leaves = self.extract_value_leaf_exprs(wrapped, &lhs.ty, out);
                        for (index, leaf) in leaves.into_iter().enumerate() {
                            let field_offset = offset_slots.checked_add(index).ok_or_else(|| {
                                Diagnostic::error(
                                    "E0901",
                                    "nested struct field offset overflow",
                                    op_tok.span,
                                    "invalid flattened field layout",
                                )
                            })?;
                            out.push(SirStmt::FieldAssign {
                                base_slot,
                                offset_slots: field_offset,
                                val: leaf,
                            });
                        }
                    } else {
                        out.push(SirStmt::FieldAssign {
                            base_slot,
                            offset_slots,
                            val: wrapped,
                        });
                    }
                }
                _ => {
                    return Err(Diagnostic::error(
                        "E0015",
                        "left-hand side of assignment is not assignable",
                        start_span,
                        "cannot assign to this expression",
                    )
                    .with_fix("assign to a `mut` variable, array element `arr[i]`, or struct field `s.field`"));
                }
            }
        } else {
            out.push(SirStmt::Expr(lhs.sir));
        }

        self.eat_optional_semi()
    }

    // ==================== EXPRESSION PARSER ====================

    fn parse_expr(&mut self) -> Result<ExprOut, Diagnostic> {
        self.parse_or()
    }

    fn snapshot_pending_operand(&mut self,value:&mut ExprOut){
        if self.is_linear_type(&value.ty)||matches!(value.sir,SirExpr::Int(_)|SirExpr::Bool(_)|SirExpr::FloatBits(_)|SirExpr::StrId(_)){return;}
        let slot=self.alloc_local("__operand_snapshot".into(),value.ty.clone());
        if Self::expr_uses_local_frame_slice(&value.sir,&self.local_slice_tainted_slots){self.local_slice_tainted_slots.insert(slot);}
        let mut init=std::mem::replace(&mut value.sir,SirExpr::Var(slot));
        match &mut init{SirExpr::StructLit {slot:target,..}|SirExpr::ArrayLit {slot:target,..}|SirExpr::ArrayRepeat {slot:target,..}=>*target=slot,_=>{}}
        self.pending_stmts.push(SirStmt::Let {slot,init});
    }
    fn sequence_pending_operands(&mut self,values:&mut [ExprOut],start:usize){
        if self.pending_stmts.len()==start{return;}
        let pre=self.pending_stmts.split_off(start);
        for value in values{self.snapshot_pending_operand(value);}
        self.pending_stmts.extend(pre);
    }

    // Pending aggregate/SRET effects belong to the RHS evaluation region,
    // not to its enclosing statement. Capture the LHS before entering it so
    // neither short-circuit guards nor sibling snapshots are reordered.
    fn guarded_rhs(&mut self,lhs:SirExpr,rhs:SirExpr,mut pre:Vec<SirStmt>,is_or:bool)->SirExpr{
        let slot=self.alloc_local("__short_circuit".into(),Type::Bool);
        self.pending_stmts.push(SirStmt::Let {slot,init:lhs});
        pre.push(SirStmt::Assign {slot,val:rhs});
        let (then_body,else_body)=if is_or{(Vec::new(),pre)}else{(pre,Vec::new())};
        self.pending_stmts.push(SirStmt::If {cond:SirExpr::Var(slot),then_body,else_body});
        SirExpr::Var(slot)
    }

    fn parse_or(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_and()?;
        while self.lexer.peek()?.kind == TokenKind::Or {
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_and()?;
            let rhs_pre=self.pending_stmts.split_off(rhs_start);
            if !matches!(lhs.ty, Type::Bool) || !matches!(rhs.ty, Type::Bool) {
                return Err(Diagnostic::error(
                    "E0100",
                    "`or` requires `bool` operands",
                    op_tok.span,
                    "expected `bool`",
                ));
            }
            // De Morgan: !(A or B) == (!A and !B) -> combine false facts!
            let mut false_facts = lhs.refine_facts_false.clone();
            false_facts.extend(rhs.refine_facts_false.clone());
            let ct = match (&lhs.comptime, &rhs.comptime) {
                (Some(ComptimeVal::Bool(a)), Some(ComptimeVal::Bool(b))) => {
                    Some(ComptimeVal::Bool(*a || *b))
                }
                _ => None,
            };
            let sir = if !rhs_pre.is_empty(){
                self.guarded_rhs(lhs.sir,rhs.sir,rhs_pre,true)
            }else if let Some(ComptimeVal::Bool(b)) = ct {
                SirExpr::Bool(b)
            } else {
                SirExpr::Binary {
                    op: BinOp::Or,
                    lhs: Box::new(lhs.sir),
                    rhs: Box::new(rhs.sir),
                    lhs_iv: Interval::range(0, 1),
                    rhs_iv: Interval::range(0, 1),
                }
            };
            lhs = ExprOut {
                sir,
                ty: Type::Bool,
                comptime: ct,
                refine_facts_true: Vec::new(),
                refine_facts_false: false_facts,
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_cmp()?;
        while self.lexer.peek()?.kind == TokenKind::And {
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_cmp()?;
            let rhs_pre=self.pending_stmts.split_off(rhs_start);
            if !matches!(lhs.ty, Type::Bool) || !matches!(rhs.ty, Type::Bool) {
                return Err(Diagnostic::error(
                    "E0100",
                    "`and` requires `bool` operands",
                    op_tok.span,
                    "expected `bool`",
                ));
            }
            let mut true_facts = lhs.refine_facts_true.clone();
            true_facts.extend(rhs.refine_facts_true.clone());
            let ct = match (&lhs.comptime, &rhs.comptime) {
                (Some(ComptimeVal::Bool(a)), Some(ComptimeVal::Bool(b))) => {
                    Some(ComptimeVal::Bool(*a && *b))
                }
                _ => None,
            };
            let sir = if !rhs_pre.is_empty(){
                self.guarded_rhs(lhs.sir,rhs.sir,rhs_pre,false)
            }else if let Some(ComptimeVal::Bool(b)) = ct {
                SirExpr::Bool(b)
            } else {
                SirExpr::Binary {
                    op: BinOp::And,
                    lhs: Box::new(lhs.sir),
                    rhs: Box::new(rhs.sir),
                    lhs_iv: Interval::range(0, 1),
                    rhs_iv: Interval::range(0, 1),
                }
            };
            lhs = ExprOut {
                sir,
                ty: Type::Bool,
                comptime: ct,
                refine_facts_true: true_facts,
                refine_facts_false: Vec::new(),
            };
        }
        Ok(lhs)
    }

    fn parse_cmp(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_bitor()?;
        let op = match self.lexer.peek()?.kind {
            TokenKind::EqEq => Some(BinOp::Eq),
            TokenKind::NotEq => Some(BinOp::Ne),
            TokenKind::Lt => Some(BinOp::Lt),
            TokenKind::Le => Some(BinOp::Le),
            TokenKind::Gt => Some(BinOp::Gt),
            TokenKind::Ge => Some(BinOp::Ge),
            _ => None,
        };
        if let Some(op) = op {
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_bitor()?;
            self.sequence_pending_operands(std::slice::from_mut(&mut lhs),rhs_start);
            return self.build_cmp_expr(op, lhs, rhs, op_tok.span);
        }
        Ok(lhs)
    }

    fn build_cmp_expr(
        &mut self,
        op: BinOp,
        lhs: ExprOut,
        rhs: ExprOut,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        if matches!(lhs.ty, Type::Str) && matches!(rhs.ty, Type::Str) {
            if !matches!(op, BinOp::Eq | BinOp::Ne) {
                return Err(Diagnostic::error(
                    "E0100",
                    "only `==` and `!=` are supported directly on `str`",
                    span,
                    "unsupported string comparison",
                ));
            }
            let ct = match (&lhs.comptime, &rhs.comptime) {
                (Some(ComptimeVal::Str(a)), Some(ComptimeVal::Str(b))) => {
                    Some(ComptimeVal::Bool(if op == BinOp::Eq { a == b } else { a != b }))
                }
                _ => None,
            };
            let eq_call = SirExpr::StdCall {
                func: StdFn::StrEq,
                args: vec![lhs.sir, rhs.sir],
            };
            let sir = if let Some(ComptimeVal::Bool(b)) = ct {
                SirExpr::Bool(b)
            } else if op == BinOp::Eq {
                eq_call
            } else {
                SirExpr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(eq_call),
                }
            };
            return Ok(ExprOut::simple(sir, Type::Bool, ct));
        }

        if lhs.ty.is_float() && rhs.ty.is_float() {
            let ct = match (&lhs.comptime, &rhs.comptime) {
                (Some(ComptimeVal::FloatBits(a)), Some(ComptimeVal::FloatBits(b))) => {
                    let fa = f64::from_bits(*a);
                    let fb = f64::from_bits(*b);
                    let r = match op {
                        BinOp::Eq => fa == fb,
                        BinOp::Ne => fa != fb,
                        BinOp::Lt => fa < fb,
                        BinOp::Le => fa <= fb,
                        BinOp::Gt => fa > fb,
                        BinOp::Ge => fa >= fb,
                        _ => false,
                    };
                    Some(ComptimeVal::Bool(r))
                }
                _ => None,
            };
            let sir = if let Some(ComptimeVal::Bool(b)) = ct {
                SirExpr::Bool(b)
            } else {
                SirExpr::FloatBin {
                    op,
                    lhs: Box::new(lhs.sir),
                    rhs: Box::new(rhs.sir),
                    fast_math: self.fast_math_depth > 0,
                }
            };
            return Ok(ExprOut::simple(sir, Type::Bool, ct));
        }

        if !lhs.ty.same_base(&rhs.ty) {
            return Err(Diagnostic::error(
                "E0100",
                format!(
                    "cannot compare `{}` with `{}`",
                    lhs.ty.display(),
                    rhs.ty.display()
                ),
                span,
                "mismatched types in comparison",
            ));
        }

        let l_iv = lhs.ty.interval();
        let r_iv = rhs.ty.interval();

        // Extract flow-sensitive refinement facts!
        let mut true_facts = Vec::new();
        let mut false_facts = Vec::new();
        if let (SirExpr::Var(slot), Some(k)) = (&lhs.sir, r_iv.as_const()) {
            let k = k as i128;
            let (tf, ff) = Self::facts_for_var_cmp(*slot, op, k);
            true_facts.push(tf);
            false_facts.push(ff);
        } else if let (Some(k), SirExpr::Var(slot)) = (l_iv.as_const(), &rhs.sir) {
            let flipped = match op {
                BinOp::Lt => BinOp::Gt,
                BinOp::Le => BinOp::Ge,
                BinOp::Gt => BinOp::Lt,
                BinOp::Ge => BinOp::Le,
                same => same,
            };
            let (tf, ff) = Self::facts_for_var_cmp(*slot, flipped, k as i128);
            true_facts.push(tf);
            false_facts.push(ff);
        }

        let ct = match (&lhs.comptime, &rhs.comptime) {
            (Some(ComptimeVal::Int(a)), Some(ComptimeVal::Int(b))) => {
                let res = match op {
                    BinOp::Eq => a == b,
                    BinOp::Ne => a != b,
                    BinOp::Lt => a < b,
                    BinOp::Le => a <= b,
                    BinOp::Gt => a > b,
                    BinOp::Ge => a >= b,
                    _ => unreachable!(),
                };
                Some(ComptimeVal::Bool(res))
            }
            (Some(ComptimeVal::Bool(a)), Some(ComptimeVal::Bool(b))) => {
                let res = match op {
                    BinOp::Eq => a == b,
                    BinOp::Ne => a != b,
                    _ => false,
                };
                Some(ComptimeVal::Bool(res))
            }
            _ => None,
        };

        let sir = if let Some(ComptimeVal::Bool(b)) = ct {
            SirExpr::Bool(b)
        } else {
            SirExpr::Binary {
                op,
                lhs: Box::new(lhs.sir),
                rhs: Box::new(rhs.sir),
                lhs_iv: l_iv,
                rhs_iv: r_iv,
            }
        };

        Ok(ExprOut {
            sir,
            ty: Type::Bool,
            comptime: ct,
            refine_facts_true: true_facts,
            refine_facts_false: false_facts,
        })
    }

    fn facts_for_var_cmp(slot: usize, op: BinOp, k: i128) -> (RefineFact, RefineFact) {
        let empty = RefineFact {
            slot,
            min_lo: None,
            max_hi: None,
            exact: None,
            not_equal: None,
        };
        match op {
            BinOp::Gt => (
                RefineFact {
                    min_lo: Some(k + 1),
                    ..empty
                },
                RefineFact {
                    max_hi: Some(k),
                    ..empty
                },
            ),
            BinOp::Ge => (
                RefineFact {
                    min_lo: Some(k),
                    ..empty
                },
                RefineFact {
                    max_hi: Some(k - 1),
                    ..empty
                },
            ),
            BinOp::Lt => (
                RefineFact {
                    max_hi: Some(k - 1),
                    ..empty
                },
                RefineFact {
                    min_lo: Some(k),
                    ..empty
                },
            ),
            BinOp::Le => (
                RefineFact {
                    max_hi: Some(k),
                    ..empty
                },
                RefineFact {
                    min_lo: Some(k + 1),
                    ..empty
                },
            ),
            BinOp::Eq => (
                RefineFact {
                    exact: Some(k),
                    ..empty
                },
                RefineFact {
                    not_equal: Some(k),
                    ..empty
                },
            ),
            BinOp::Ne => (
                RefineFact {
                    not_equal: Some(k),
                    ..empty
                },
                RefineFact {
                    exact: Some(k),
                    ..empty
                },
            ),
            _ => (empty, empty),
        }
    }

    fn parse_bitor(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_bitxor()?;
        while self.lexer.peek()?.kind == TokenKind::Pipe {
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_bitxor()?;
            self.sequence_pending_operands(std::slice::from_mut(&mut lhs),rhs_start);
            lhs = self.build_binary_expr(BinOp::BitOr, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_bitand()?;
        while self.lexer.peek()?.kind == TokenKind::Caret {
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_bitand()?;
            self.sequence_pending_operands(std::slice::from_mut(&mut lhs),rhs_start);
            lhs = self.build_binary_expr(BinOp::BitXor, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_shift()?;
        while self.lexer.peek()?.kind == TokenKind::Amp {
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_shift()?;
            self.sequence_pending_operands(std::slice::from_mut(&mut lhs),rhs_start);
            lhs = self.build_binary_expr(BinOp::BitAnd, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.lexer.peek()?.kind {
                TokenKind::Shl => BinOp::Shl,
                TokenKind::Shr => BinOp::Shr,
                _ => break,
            };
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_add()?;
            self.sequence_pending_operands(std::slice::from_mut(&mut lhs),rhs_start);
            lhs = self.build_binary_expr(op, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.lexer.peek()?.kind {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_mul()?;
            self.sequence_pending_operands(std::slice::from_mut(&mut lhs),rhs_start);
            lhs = self.build_binary_expr(op, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.lexer.peek()?.kind {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::SafeDiv => BinOp::SafeDiv,
                TokenKind::Percent => BinOp::Rem,
                _ => break,
            };
            let op_tok = self.lexer.next_token()?;
            let rhs_start=self.pending_stmts.len();
            let rhs = self.parse_unary()?;
            self.sequence_pending_operands(std::slice::from_mut(&mut lhs),rhs_start);
            lhs = self.build_binary_expr(op, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn build_binary_expr(
        &mut self,
        op: BinOp,
        lhs: ExprOut,
        rhs: ExprOut,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        if lhs.ty.is_float() && rhs.ty.is_float() {
            if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div) {
                return Err(Diagnostic::error(
                    "E0100",
                    format!("operator `{op:?}` is not valid on `float`"),
                    span,
                    "expected `+`, `-`, `*`, or `/` on `float`",
                ));
            }
            let ulp_l = match lhs.ty {
                Type::Float(u) => u,
                _ => 0,
            };
            let ulp_r = match rhs.ty {
                Type::Float(u) => u,
                _ => 0,
            };
            let fast = self.fast_math_depth > 0;
            let new_ulp = if fast {
                ulp_l.max(ulp_r).saturating_add(1)
            } else {
                ulp_l.max(ulp_r)
            };
            let res_ty = if matches!((&lhs.ty, &rhs.ty), (Type::F32, Type::F32)) {
                Type::F32
            } else {
                Type::Float(new_ulp)
            };
            let ct = match (&lhs.comptime, &rhs.comptime) {
                (Some(ComptimeVal::FloatBits(a)), Some(ComptimeVal::FloatBits(b))) => {
                    let fa = f64::from_bits(*a);
                    let fb = f64::from_bits(*b);
                    let fv = match op {
                        BinOp::Add => fa + fb,
                        BinOp::Sub => fa - fb,
                        BinOp::Mul => fa * fb,
                        BinOp::Div => fa / fb,
                        _ => unreachable!(),
                    };
                    Some(ComptimeVal::FloatBits(fv.to_bits()))
                }
                _ => None,
            };
            let sir = if let Some(ComptimeVal::FloatBits(bits)) = ct {
                SirExpr::FloatBits(bits)
            } else if fast && self.cpu.fma && op == BinOp::Add {
                // Both operations must permit contraction, and the target
                // profile must have an exact lowering for the resulting Fma.
                if let SirExpr::FloatBin {
                    op: BinOp::Mul,
                    lhs: ma,
                    rhs: mb,
                    fast_math: true,
                } = lhs.sir
                {
                    self.report.fma_contractions += 1;
                    SirExpr::Fma {
                        a: ma,
                        b: mb,
                        c: Box::new(rhs.sir),
                    }
                } else {
                    SirExpr::FloatBin {
                        op,
                        lhs: Box::new(lhs.sir),
                        rhs: Box::new(rhs.sir),
                        fast_math: true,
                    }
                }
            } else {
                SirExpr::FloatBin {
                    op,
                    lhs: Box::new(lhs.sir),
                    rhs: Box::new(rhs.sir),
                    fast_math: fast,
                }
            };
            return Ok(ExprOut::simple(sir, res_ty, ct));
        }

        if !lhs.ty.is_int() || !rhs.ty.is_int() {
            return Err(Diagnostic::error(
                "E0100",
                format!(
                    "arithmetic/bitwise operator requires `int`, found `{}` and `{}`",
                    lhs.ty.display(),
                    rhs.ty.display()
                ),
                span,
                "expected `int` operands",
            ));
        }

        let l_iv = lhs.ty.interval();
        let r_iv = rhs.ty.interval();

        // SAFETY PROOF 1: Division / Modulo by zero check!
        if matches!(op, BinOp::Div | BinOp::Rem) {
            if !r_iv.is_non_zero() {
                let op_ch = if op == BinOp::Div { "/" } else { "%" };
                let safe_fn = if op == BinOp::Div { "div_or" } else { "mod_or" };
                return Err(Diagnostic::error(
                    "E0101",
                    if op == BinOp::Div {
                        "potential division by zero"
                    } else {
                        "potential modulo by zero"
                    },
                    span,
                    format!(
                        "divisor has proven range {}, which may be 0",
                        r_iv.display()
                    ),
                )
                .with_why(
                    "Golda forbids unchecked `/` and `%` unless the divisor is statically proven non-zero (eliminating hardware SIGFPE traps and runtime panics).",
                )
                .with_fix(format!(
                    "guard the divisor (`if d != 0 {{ ... }}`), constrain its type (`d: int[1..1000]`), or use total safe division (`a /? d` or `{safe_fn}(a, d, 0)`) instead of `{op_ch}`"
                )));
            }
            if l_iv.lo == Interval::MIN_I64 && r_iv.lo <= -1 && r_iv.hi >= -1 {
                return Err(Diagnostic::error(
                    "E0105",
                    "potential `MIN_I64 / -1` signed division overflow",
                    span,
                    "MIN_I64 divided by -1 overflows 64-bit `int`",
                )
                .with_fix("use `div_or(a, b, 0)` or `a /? b` to safely handle `MIN_I64 / -1`"));
            }
        }

        // Shift width safety proof!
        if matches!(op, BinOp::Shl | BinOp::Shr) && (r_iv.lo < 0 || r_iv.hi >= 64) {
            if r_iv.as_const().is_some() {
                return Err(Diagnostic::error(
                    "E0105",
                    format!("bit shift amount {} is outside `0..63`", r_iv.display()),
                    span,
                    "undefined shift width in C/ASM is rejected in Golda",
                )
                .with_fix("keep shift amounts in `0..63` (e.g. `x << (amt & 63)`)"));
            }
        }

        let res_iv = match op {
            BinOp::Add => l_iv.add(r_iv),
            BinOp::Sub => l_iv.sub(r_iv),
            BinOp::Mul => l_iv.mul(r_iv),
            BinOp::Div => l_iv.div(r_iv),
            BinOp::SafeDiv => Interval::full_i64(),
            BinOp::Rem => l_iv.rem(r_iv),
            BinOp::BitAnd => l_iv.bit_and(r_iv),
            BinOp::BitOr | BinOp::BitXor => {
                if let (Some(a), Some(b)) = (l_iv.as_const(), r_iv.as_const()) {
                    Interval::exact(if op == BinOp::BitOr { a | b } else { a ^ b })
                } else {
                    Interval::full_i64()
                }
            }
            BinOp::Shl => {
                if let (Some(a), Some(b)) = (l_iv.as_const(), r_iv.as_const()) {
                    Interval::exact(a.wrapping_shl(b as u32))
                } else {
                    Interval::full_i64()
                }
            }
            BinOp::Shr => {
                if let Some(sh) = r_iv.as_const() {
                    if (0..64).contains(&sh) && l_iv.lo >= 0 {
                        Interval::range(l_iv.lo >> sh, l_iv.hi >> sh)
                    } else {
                        Interval::full_i64()
                    }
                } else {
                    Interval::full_i64()
                }
            }
            _ => Interval::full_i64(),
        };

        // SAFETY PROOF 2: Provable 64-bit integer overflow!
        if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) && res_iv.provably_overflows_i64() {
            return Err(Diagnostic::error(
                "E0105",
                "provable 64-bit integer overflow",
                span,
                format!(
                    "result range [{}..{}] always overflows `int`",
                    res_iv.lo, res_iv.hi
                ),
            )
            .with_why("Golda rejects arithmetic expressions that are statically guaranteed to overflow 64-bit signed `int`.")
            .with_fix("use `wrapping_add` / `saturating_add` if wraparound or saturation is intended"));
        }

        let ct = match (&lhs.comptime, &rhs.comptime) {
            (Some(ComptimeVal::Int(a)), Some(ComptimeVal::Int(b))) => {
                let v = match op {
                    BinOp::Add => a.checked_add(*b).ok_or_else(|| {
                        Diagnostic::error(
                            "E0105",
                            "compile-time integer addition overflow",
                            span,
                            "overflow",
                        )
                        .with_fix("use `wrapping_add(a, b)` for modular arithmetic")
                    })?,
                    BinOp::Sub => a.checked_sub(*b).ok_or_else(|| {
                        Diagnostic::error(
                            "E0105",
                            "compile-time integer subtraction overflow",
                            span,
                            "overflow",
                        )
                        .with_fix("use `saturating_sub(a, b)`")
                    })?,
                    BinOp::Mul => a.checked_mul(*b).ok_or_else(|| {
                        Diagnostic::error(
                            "E0105",
                            "compile-time integer multiplication overflow",
                            span,
                            "overflow",
                        )
                        .with_fix("use `wrapping_mul(a, b)` for modular arithmetic")
                    })?,
                    BinOp::Div => a.checked_div(*b).ok_or_else(|| Self::mega_error("E0105", "invalid constant division (zero or signed overflow)", span))?,
                    BinOp::SafeDiv => {
                        if *b == 0 || (*a == i64::MIN && *b == -1) {
                            0
                        } else {
                            a / b
                        }
                    }
                    BinOp::Rem => a.checked_rem(*b).ok_or_else(|| Self::mega_error("E0105", "invalid constant remainder (zero or signed overflow)", span))?,
                    BinOp::BitAnd => a & b,
                    BinOp::BitOr => a | b,
                    BinOp::BitXor => a ^ b,
                    BinOp::Shl => a.wrapping_shl(*b as u32),
                    BinOp::Shr => a.wrapping_shr(*b as u32),
                    _ => unreachable!(),
                };
                Some(ComptimeVal::Int(v))
            }
            _ => None,
        };

        let clamped_iv = if let Some(ComptimeVal::Int(v)) = ct {
            Interval::exact(v)
        } else {
            res_iv.clamp_i64()
        };

        let sir = if let Some(ComptimeVal::Int(v)) = ct {
            SirExpr::Int(v)
        } else {
            SirExpr::Binary {
                op,
                lhs: Box::new(lhs.sir),
                rhs: Box::new(rhs.sir),
                lhs_iv: l_iv,
                rhs_iv: r_iv,
            }
        };

        Ok(ExprOut::simple(sir, Type::Int(clamped_iv), ct))
    }

    // Intrinsic-heavy nested expressions are common in @fn arguments. Avoid
    // retaining the large unary parser frame when no prefix operator is present.
    fn parse_unary(&mut self) -> Result<ExprOut, Diagnostic> {
        if matches!(self.lexer.peek()?.kind, TokenKind::Intrinsic(_)) { self.parse_postfix() }
        else { self.parse_unary_slow() }
    }

    #[inline(never)]
    fn parse_unary_slow(&mut self) -> Result<ExprOut, Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        match peek.kind {
            TokenKind::Star=>{
                let tok=self.lexer.next_token()?;let inner=self.parse_unary()?;
                let Type::Ref(elem)=inner.ty else{return Err(Diagnostic::error("E0114","dereference requires a shared reference",tok.span,"expected `&T`"));};
                let kind=if elem.is_float(){crate::stdlib::RefKind::Float}else if matches!(*elem,Type::Bool){crate::stdlib::RefKind::Bool}else{crate::stdlib::RefKind::Int};
                Ok(ExprOut::simple(SirExpr::StdCall {func:StdFn::SharedRead {kind},args:vec![inner.sir]},*elem,None))
            }
            TokenKind::Minus => {
                let op_tok = self.lexer.next_token()?;
                let inner = self.parse_unary()?;
                if inner.ty.is_float() {
                    if let Some(ComptimeVal::FloatBits(b)) = inner.comptime {
                        let nb = (-f64::from_bits(b)).to_bits();
                        return Ok(ExprOut::simple(
                            SirExpr::FloatBits(nb),
                            inner.ty,
                            Some(ComptimeVal::FloatBits(nb)),
                        ));
                    }
                    return Ok(ExprOut::simple(
                        SirExpr::FloatBin {
                            op: BinOp::Sub,
                            lhs: Box::new(SirExpr::FloatBits(0.0f64.to_bits())),
                            rhs: Box::new(inner.sir),
                            fast_math: self.fast_math_depth > 0,
                        },
                        inner.ty,
                        None,
                    ));
                }
                if !inner.ty.is_int() {
                    return Err(Diagnostic::error(
                        "E0100",
                        "unary `-` requires `int`",
                        op_tok.span,
                        "expected `int`",
                    ));
                }
                let iv = Interval::exact(0).sub(inner.ty.interval());
                if iv.provably_overflows_i64() {
                    return Err(Diagnostic::error(
                        "E0105",
                        "negating `MIN_I64` overflows 64-bit signed `int`",
                        op_tok.span,
                        "overflow",
                    ));
                }
                if let Some(ComptimeVal::Int(v)) = inner.comptime {
                    let nv = -v;
                    return Ok(ExprOut::simple(
                        SirExpr::Int(nv),
                        Type::Int(Interval::exact(nv)),
                        Some(ComptimeVal::Int(nv)),
                    ));
                }
                Ok(ExprOut::simple(
                    SirExpr::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(inner.sir),
                    },
                    Type::Int(iv.clamp_i64()),
                    None,
                ))
            }
            TokenKind::Not => {
                let op_tok = self.lexer.next_token()?;
                let inner = self.parse_unary()?;
                if !matches!(inner.ty, Type::Bool) {
                    return Err(Diagnostic::error(
                        "E0100",
                        "`not` requires `bool`",
                        op_tok.span,
                        "expected `bool`",
                    ));
                }
                let ct = inner.comptime.map(|c| match c {
                    ComptimeVal::Bool(b) => ComptimeVal::Bool(!b),
                    other => other,
                });
                let sir = if let Some(ComptimeVal::Bool(b)) = ct {
                    SirExpr::Bool(b)
                } else {
                    SirExpr::Unary {
                        op: UnaryOp::Not,
                        expr: Box::new(inner.sir),
                    }
                };
                Ok(ExprOut {
                    sir,
                    ty: Type::Bool,
                    comptime: ct,
                    // Swap true/false refinement facts on negation!
                    refine_facts_true: inner.refine_facts_false,
                    refine_facts_false: inner.refine_facts_true,
                })
            }
            TokenKind::Tilde => {
                let op_tok = self.lexer.next_token()?;
                let inner = self.parse_unary()?;
                if !inner.ty.is_int() {
                    return Err(Diagnostic::error(
                        "E0100",
                        "bitwise `~` requires `int`",
                        op_tok.span,
                        "expected `int`",
                    ));
                }
                if let Some(ComptimeVal::Int(v)) = inner.comptime {
                    return Ok(ExprOut::simple(
                        SirExpr::Int(!v),
                        Type::Int(Interval::exact(!v)),
                        Some(ComptimeVal::Int(!v)),
                    ));
                }
                Ok(ExprOut::simple(
                    SirExpr::Unary {
                        op: UnaryOp::BitNot,
                        expr: Box::new(inner.sir),
                    },
                    Type::int(),
                    None,
                ))
            }
            TokenKind::Amp => {
                let amp_tok = self.lexer.next_token()?;
                let mutable = if self.lexer.peek()?.kind == TokenKind::Mut {
                    self.lexer.next_token()?;
                    true
                } else {
                    false
                };
                let (vname, vspan) = self.expect_ident("array variable")?;
                if self.scopes.iter().rev().all(|b| b.name != vname) {
                    if let Some(cv) = self.deferred_constants.as_ref().and_then(|values| values.get(&vname))
                        .or_else(|| self.consts.get(&vname)).cloned() {
                        if mutable {
                            return Err(Diagnostic::error(
                                "E0109",
                                format!("cannot take `&mut` slice of `const` array `{vname}`"),
                                amp_tok.span.merge(vspan),
                                "`const` arrays are immutable",
                            )
                            .with_fix(format!("use an immutable slice `&{vname}` or copy into `let mut`")));
                        }
                        if let ComptimeVal::Array(ref items) = cv {
                            let elem_ty = match items.first() {
                                Some(ComptimeVal::Bool(_)) => Type::Bool,
                                Some(ComptimeVal::FloatBits(_)) => Type::float(),
                                _ => Type::int(),
                            };
                            let arr_sir = self.comptime_val_to_sir(&cv);
                            return Ok(ExprOut::simple(
                                SirExpr::StdCall {
                                    func: StdFn::SliceFromArray,
                                    args: vec![arr_sir, SirExpr::Int(items.len() as i64)],
                                },
                                Type::Slice {
                                    elem: Box::new(elem_ty),
                                    mutable: false,
                                },
                                Some(cv),
                            ));
                        }
                    }
                }
                let b = self
                    .scopes
                    .iter()
                    .rev()
                    .find(|b| b.name == vname)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0012",
                            format!("unknown variable `{vname}` in slice borrow"),
                            vspan,
                            "not found in scope",
                        )
                        .with_fix(format!("declare `const {vname} = [...]` or `let {vname} = [...]` before borrowing `&{vname}`"))
                    })?;
                if mutable && !b.mutable {
                    return Err(Diagnostic::error(
                        "E0109",
                        format!("cannot take `&mut` slice of immutable array `{vname}`"),
                        amp_tok.span.merge(vspan),
                        "array is not declared `mut`",
                    )
                    .with_fix(format!("declare `let mut {vname} = ...`")));
                }
                let ct_slice = if !mutable && !b.mutable {
                    b.comptime_val.clone()
                } else {
                    None
                };
                match b.declared_ty {
                    Type::Array(elem_ty, len) => Ok(ExprOut::simple(
                        SirExpr::StdCall {
                            func: StdFn::SliceFromArray,
                            args: vec![SirExpr::Var(b.slot), SirExpr::Int(len as i64)],
                        },
                        Type::Slice {
                            elem: elem_ty,
                            mutable,
                        },
                        ct_slice,
                    )),
                    Type::Slice { elem, mutable: sm } => {
                        if mutable && !sm {
                            return Err(Diagnostic::error(
                                "E0109",
                                format!("cannot reborrow immutable slice `{vname}` as `&mut`"),
                                amp_tok.span.merge(vspan),
                                "slice is immutable",
                            )
                            .with_fix("change the parameter or binding to `&mut [...]`"));
                        }
                        Ok(ExprOut::simple(
                            SirExpr::Var(b.slot),
                            Type::Slice { elem, mutable },
                            ct_slice,
                        ))
                    }
                    other if !mutable&&(other.is_int()||other.is_float()||matches!(other,Type::Bool)||matches!(other,Type::Future(..))||matches!(other,Type::Chan(..))) => Ok(ExprOut::simple(SirExpr::StdCall {func:StdFn::SharedBorrow,args:vec![SirExpr::Var(b.slot)]},Type::Ref(Box::new(if matches!(other,Type::Int(_)){Type::int()}else{other})),None)),
                    other => Err(Diagnostic::error(
                        "E0100",
                        format!("cannot create slice from `{}` (expected `[T; N]`)", other.display()),
                        amp_tok.span.merge(vspan),
                        "expected array",
                    )),
                }
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<ExprOut, Diagnostic> {
        let base = self.parse_primary()?;
        let peek = self.lexer.peek()?;
        if matches!(peek.kind, TokenKind::Dot)
            || (!peek.had_newline && matches!(peek.kind, TokenKind::LBracket | TokenKind::Question)) {
            self.parse_postfix_tail(base)
        } else { Ok(base) }
    }

    #[inline(never)]
    fn parse_postfix_tail(&mut self, mut base: ExprOut) -> Result<ExprOut, Diagnostic> {
        loop {
            let peek = self.lexer.peek()?;
            match peek.kind {
                TokenKind::LBracket if !peek.had_newline => {
                    let lb = self.lexer.next_token()?;
                    let index_start=self.pending_stmts.len();
                    let idx = self.parse_expr()?;
                    let index_pre=self.pending_stmts.split_off(index_start);
                    if !matches!(base.sir,SirExpr::Var(_))||(!index_pre.is_empty()&&!matches!(base.ty,Type::Array(..))){self.snapshot_pending_operand(&mut base);}
                    self.pending_stmts.extend(index_pre);
                    let rb = self.expect(&TokenKind::RBracket, "`]`")?;
                    let idx_span = lb.span.merge(rb.span);
                    if !idx.ty.is_int() {
                        return Err(Diagnostic::error(
                            "E0100",
                            format!("array index must be `int`, found `{}`", idx.ty.display()),
                            idx_span,
                            "expected integer index",
                        ));
                    }
                    match &base.ty {
                        Type::Array(elem_ty, len) => {
                            let len_val = *len;
                            let elem_ty = (**elem_ty).clone();
                            let idx_iv = idx.ty.interval();

                            // COMPILE-TIME ARRAY BOUNDS PROOF!
                            if idx_iv.lo < 0 || idx_iv.hi >= len_val as i128 {
                                let base_name = if let SirExpr::Var(s) = base.sir {
                                    self.locals
                                        .get(s)
                                        .map(|l| l.name.clone())
                                        .unwrap_or_else(|| "array".into())
                                } else {
                                    "array".into()
                                };
                                return Err(Diagnostic::error(
                                    "E0102",
                                    "array index is not proven within bounds at compile time",
                                    idx_span,
                                    format!(
                                        "index has proven range {}, but `{base_name}` requires [0..{}] (len = {len_val})",
                                        idx_iv.display(),
                                        len_val - 1
                                    ),
                                )
                                .with_why(
                                    "Golda eliminates runtime bounds-check panics by requiring every `arr[idx]` to be statically proven in `0..len(arr)`.",
                                )
                                .with_fix(format!(
                                    "prove the index with `if idx >= 0 and idx < {len_val} {{ ... }}`, use a refined parameter `idx: int[0..{}]`, mask/mod `arr[idx & {}]`, or use safe `get_or({base_name}, idx, 0)`",
                                    len_val - 1,
                                    len_val.next_power_of_two() - 1
                                )));
                            }

                            self.report.bounds_checks_eliminated_by_proof += 1;

                            // Comptime constant array indexing!
                            if let (Some(ComptimeVal::Array(items)), Some(ComptimeVal::Int(ci))) =
                                (&base.comptime, &idx.comptime)
                            {
                                let v = items[*ci as usize].clone();
                                let v_sir = self.comptime_val_to_sir(&v);
                                let v_ty = v.to_type();
                                base = ExprOut::simple(v_sir, v_ty, Some(v));
                                continue;
                            }

                            let base_slot = match base.sir {
                                SirExpr::Var(s) => s,
                                other => {
                                    let tmp = self.alloc_local("__arr_tmp".into(), base.ty.clone());
                                    self.pending_stmts.push(SirStmt::Let {slot:tmp,init:other});
                                    tmp
                                }
                            };
                            let elem_sz = elem_ty.byte_size(&self.structs).max(1);
                            base = ExprOut::simple(
                                SirExpr::Index {
                                    base_slot,
                                    idx: Box::new(idx.sir),
                                    elem_size: elem_sz,
                                },
                                elem_ty,
                                None,
                            );
                        }
                        Type::Slice { elem, .. } => {
                            let elem_ty = (**elem).clone();
                            let elem_sz = elem_ty.byte_size(&self.structs).max(1) as u8;
                            let signed = matches!(
                                elem_ty,
                                Type::Int(_) | Type::BitInt { signed: true, .. }
                            );
                            let bits = match elem_ty {
                                Type::BitInt { bits, .. } => bits,
                                _ => 64,
                            };
                            let is_f32 = matches!(elem_ty, Type::F32);
                            base = ExprOut::simple(
                                SirExpr::StdCall {
                                    func: StdFn::SliceGet {
                                        elem_size: elem_sz,
                                        signed,
                                        bits,
                                        is_f32,
                                    },
                                    args: vec![base.sir, idx.sir],
                                },
                                elem_ty,
                                None,
                            );
                        }
                        other => {
                            return Err(Diagnostic::error(
                                "E0100",
                                format!("cannot index into value of type `{}`", other.display()),
                                idx_span,
                                "not an array",
                            ));
                        }
                    }
                }
                TokenKind::Dot => {
                    let dot_tok = self.lexer.next_token()?;
                    // `.await` on a linear future: consume it and yield T.
                    if self.lexer.peek()?.kind == TokenKind::Await {
                        let aw = self.lexer.next_token()?;
                        let span = dot_tok.span.merge(aw.span);
                        if self.current_fn_irq_safe {
                            return Err(Diagnostic::error(
                                "E0517",
                                "`.await` is forbidden in `irq_safe fn`",
                                span,
                                "await may suspend, which is not allowed in interrupt context",
                            )
                            .with_fix("remove the `await` or move the logic into a non-`irq_safe` function"));
                        }
                        let inner = match &base.ty {
                            Type::Future(t, crate::ast::FuturePhase::Pending | crate::ast::FuturePhase::Scheduled) => (**t).clone(),
                            Type::Future(..) => {
                                return Err(Diagnostic::error(
                                    "E0522",
                                    "cannot `.await` a cancelled future",
                                    span,
                                    "a cancelled future is a terminal token: it may only be freed",
                                )
                                .with_fix("drop the cancelled future with `std.sched.free(f)`; it cannot be awaited or polled"));
                            }
                            other => {
                                return Err(Diagnostic::error(
                                    "E0515",
                                    format!("cannot `.await` a value of type `{}`", other.display()),
                                    span,
                                    "await requires a linear `Future[T]` value produced by an `async fn`",
                                )
                                .with_fix("await a value returned by an `async fn`; the operand must be a linear `Future[T]`"));
                            }
                        };
                        // Comptime-async fold: `async_fn(comptime args).await` with a
                        // body free of real I/O resolves entirely at compile time —
                        // zero runtime future, zero allocation, zero overhead.
                        if let SirExpr::Call { func_name, args } = &base.sir {
                            if let Some(resolved) = self.try_eval_async_call_comptime(func_name, args, span) {
                                let sir = self.comptime_val_to_sir(&resolved);
                                self.report.comptime_folds += 1;
                                base = ExprOut::simple(sir, inner, Some(resolved));
                                continue;
                            }
                        }
                        self.consume_linear_expr(&base.sir, &base.ty, span)?;
                        let future_slot = match base.sir {
                            SirExpr::Var(s) => s,
                            other => {
                                let tmp = self.alloc_local("__future_tmp".into(), base.ty.clone());
                                self.pending_stmts.push(SirStmt::Let { slot: tmp, init: other });
                                tmp
                            }
                        };
                        // Linear consumption: the future is moved out here and
                        // must never be awaited or used again (E0201 on reuse).
                        let resolved = base.comptime.clone();
                        base = ExprOut::simple(SirExpr::Await { future_slot }, inner, resolved);
                        continue;
                    }
                    let (fname, fspan) = self.expect_ident("field or method")?;
                    let is_call = self.lexer.peek()?.kind == TokenKind::LParen;

                    // 1. Built-in zero-copy `str` & `&[T]` / `[T; N]` methods when followed by `(` (or `.len`)!
                    if let Type::Str = &base.ty.clone() {
                        if fname == "len" {
                            if is_call {
                                self.lexer.next_token()?;
                                self.expect(&TokenKind::RParen, "`)`")?;
                            }
                            if let Some(ComptimeVal::Str(ref st)) = base.comptime {
                                let l = st.len() as i64;
                                base = ExprOut::simple(
                                    SirExpr::Int(l),
                                    Type::Int(Interval::exact(l)),
                                    Some(ComptimeVal::Int(l)),
                                );
                            } else {
                                base = ExprOut::simple(
                                    SirExpr::StdCall {
                                        func: StdFn::StrLen,
                                        args: vec![base.sir],
                                    },
                                    Type::Int(Interval::range(0, Interval::MAX_I64)),
                                    None,
                                );
                            }
                            continue;
                        }
                        if is_call {
                            match fname.as_str() {
                                "is_empty" => {
                                    self.lexer.next_token()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    base = ExprOut::simple(
                                        SirExpr::Binary {
                                            op: BinOp::Eq,
                                            lhs: Box::new(SirExpr::StdCall {
                                                func: StdFn::StrLen,
                                                args: vec![base.sir],
                                            }),
                                            rhs: Box::new(SirExpr::Int(0)),
                                            lhs_iv: Interval::range(0, Interval::MAX_I64),
                                            rhs_iv: Interval::exact(0),
                                        },
                                        Type::Bool,
                                        None,
                                    );
                                    continue;
                                }
                                "trim" => {
                                    self.lexer.next_token()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::StrTrim,
                                            args: vec![base.sir],
                                        },
                                        Type::Str,
                                        None,
                                    );
                                    continue;
                                }
                                "slice" | "subslice" => {
                                    self.lexer.next_token()?;
                                    let st = self.parse_expr()?;
                                    self.expect(&TokenKind::Comma, "`,` in `.slice(start, end)`")?;
                                    let en = self.parse_expr()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    self.verify_type_compat(&Type::int(), &st.ty, fspan, "start")?;
                                    self.verify_type_compat(&Type::int(), &en.ty, fspan, "end")?;
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::StrSlice,
                                            args: vec![base.sir, st.sir, en.sir],
                                        },
                                        Type::Str,
                                        None,
                                    );
                                    continue;
                                }
                                "byte_at" => {
                                    self.lexer.next_token()?;
                                    let idx = self.parse_expr()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    self.verify_type_compat(&Type::int(), &idx.ty, fspan, "index")?;
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::StrByteAt,
                                            args: vec![base.sir, idx.sir],
                                        },
                                        Type::int(),
                                        None,
                                    );
                                    continue;
                                }
                                "starts_with" | "ends_with" | "contains" | "eq_ignore_case" => {
                                    self.lexer.next_token()?;
                                    let pat = self.parse_expr()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    self.verify_type_compat(&Type::Str, &pat.ty, fspan, &fname)?;
                                    let sfn = match fname.as_str() {
                                        "starts_with" => StdFn::StrStartsWith,
                                        "ends_with" => StdFn::StrEndsWith,
                                        "contains" => StdFn::StrContains,
                                        _ => StdFn::StrEqIgnoreCase,
                                    };
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: sfn,
                                            args: vec![base.sir, pat.sir],
                                        },
                                        Type::Bool,
                                        None,
                                    );
                                    continue;
                                }
                                "find" => {
                                    self.lexer.next_token()?;
                                    let pat = self.parse_expr()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    self.verify_type_compat(&Type::Str, &pat.ty, fspan, "find")?;
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::StrFind,
                                            args: vec![base.sir, pat.sir],
                                        },
                                        Type::int(),
                                        None,
                                    );
                                    continue;
                                }
                                "parse_int" => {
                                    self.lexer.next_token()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::StrParseInt,
                                            args: vec![base.sir],
                                        },
                                        Type::int(),
                                        None,
                                    );
                                    continue;
                                }
                                "parse_float" => {
                                    self.lexer.next_token()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::StrParseFloat,
                                            args: vec![base.sir],
                                        },
                                        Type::float(),
                                        None,
                                    );
                                    continue;
                                }
                                _ => {}
                            }
                        }
                    }

                    if let Type::Slice { elem, mutable } = base.ty.clone() {
                        if fname == "len" {
                            if is_call {
                                self.lexer.next_token()?;
                                self.expect(&TokenKind::RParen, "`)`")?;
                            }
                            base = ExprOut::simple(
                                SirExpr::StdCall {
                                    func: StdFn::SliceLen,
                                    args: vec![base.sir],
                                },
                                Type::Int(Interval::range(0, Interval::MAX_I64)),
                                None,
                            );
                            continue;
                        }
                        if is_call {
                            match fname.as_str() {
                                "is_empty" => {
                                    self.lexer.next_token()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    base = ExprOut::simple(
                                        SirExpr::Binary {
                                            op: BinOp::Eq,
                                            lhs: Box::new(SirExpr::StdCall {
                                                func: StdFn::SliceLen,
                                                args: vec![base.sir],
                                            }),
                                            rhs: Box::new(SirExpr::Int(0)),
                                            lhs_iv: Interval::range(0, Interval::MAX_I64),
                                            rhs_iv: Interval::exact(0),
                                        },
                                        Type::Bool,
                                        None,
                                    );
                                    continue;
                                }
                                "slice" | "subslice" => {
                                    self.lexer.next_token()?;
                                    let st = self.parse_expr()?;
                                    self.expect(&TokenKind::Comma, "`,` in `.slice(start, end)`")?;
                                    let en = self.parse_expr()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    self.verify_type_compat(&Type::int(), &st.ty, fspan, "start")?;
                                    self.verify_type_compat(&Type::int(), &en.ty, fspan, "end")?;
                                    let elem_sz = elem.byte_size(&self.structs).max(1) as u8;
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::SliceSubslice { elem_size: elem_sz },
                                            args: vec![base.sir, st.sir, en.sir],
                                        },
                                        Type::Slice { elem, mutable },
                                        None,
                                    );
                                    continue;
                                }
                                "sum" if elem.is_int() => {
                                    self.lexer.next_token()?;
                                    self.expect(&TokenKind::RParen, "`)`")?;
                                    let elem_size = elem.byte_size(&self.structs).max(1) as u8;
                                    let (signed, bits) = match *elem {
                                        Type::BitInt { signed, bits } => (signed, bits),
                                        Type::Bool => (false, 1),
                                        _ => (true, 64),
                                    };
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::SliceSum {
                                                elem_size,
                                                signed,
                                                bits,
                                            },
                                            args: vec![base.sir],
                                        },
                                        Type::int(),
                                        None,
                                    );
                                    continue;
                                }
                                _ => {}
                            }
                        }
                    }

                    match &base.ty.clone() {
                        Type::Struct(sname) => {
                            // Built-in ergonomic `Option` / `Result` methods!
                            if let Some(adt) = self.adts.get(sname).cloned() {
                                if matches!(
                                    fname.as_str(),
                                    "is_some" | "is_none" | "is_ok" | "is_err" | "unwrap_or"
                                ) {
                                    self.expect(&TokenKind::LParen, "`(` after ADT method")?;
                                    let mut m_stmts = Vec::new();
                                    let b_slot = self.spill_struct_expr_to_slot(
                                        base.sir.clone(),
                                        &base.ty,
                                        &mut m_stmts,
                                    );
                                    let tag_e = SirExpr::FieldLoad {
                                        base_slot: b_slot,
                                        offset_slots: 0,
                                    };
                                    if fname == "unwrap_or" {
                                        let fallback = self.parse_expr()?;
                                        self.expect(&TokenKind::RParen, "`)`")?;
                                        let (ok_tag, inner_ty, f_indices) = match &adt.kind {
                                            crate::adt_generics::AdtKind::Option { some_ty } => (
                                                1i64,
                                                some_ty.clone(),
                                                adt.variants[1].payload_field_indices[0].clone(),
                                            ),
                                            crate::adt_generics::AdtKind::Result { ok_ty, .. } => (
                                                0i64,
                                                ok_ty.clone(),
                                                adt.variants[0].payload_field_indices[0].clone(),
                                            ),
                                            _ => {
                                                return Err(Diagnostic::error(
                                                    "E0012",
                                                    format!(
                                                        "`unwrap_or` is only defined on `Option` and `Result`, not `{}`",
                                                        adt.display_name
                                                    ),
                                                    fspan,
                                                    "unsupported method",
                                                ));
                                            }
                                        };
                                        self.verify_type_compat(
                                            &inner_ty,
                                            &fallback.ty,
                                            fspan,
                                            "unwrap_or",
                                        )?;
                                        let cond = SirExpr::Binary {
                                            op: BinOp::Eq,
                                            lhs: Box::new(tag_e),
                                            rhs: Box::new(SirExpr::Int(ok_tag)),
                                            lhs_iv: Interval::full_i64(),
                                            rhs_iv: Interval::exact(ok_tag),
                                        };
                                        if matches!(inner_ty, Type::Struct(_)) {
                                            let res_slot = self
                                                .alloc_local("__unwrap_or".into(), inner_ty.clone());
                                            let zero_fields: Vec<SirExpr> = f_indices
                                                .iter()
                                                .map(|_| SirExpr::Int(0))
                                                .collect();
                                            m_stmts.push(SirStmt::Let {
                                                slot: res_slot,
                                                init: SirExpr::StructLit {
                                                    slot: res_slot,
                                                    fields: zero_fields,
                                                },
                                            });
                                            let mut then_b = Vec::new();
                                            for (q, &fi) in f_indices.iter().enumerate() {
                                                then_b.push(SirStmt::FieldAssign {
                                                    base_slot: res_slot,
                                                    offset_slots: q,
                                                    val: SirExpr::FieldLoad {
                                                        base_slot: b_slot,
                                                        offset_slots: fi,
                                                    },
                                                });
                                            }
                                            let mut else_b = Vec::new();
                                            let fb_leaves = self.extract_value_leaf_exprs(
                                                fallback.sir,
                                                &inner_ty,
                                                &mut else_b,
                                            );
                                            for (q, le) in fb_leaves.into_iter().enumerate() {
                                                else_b.push(SirStmt::FieldAssign {
                                                    base_slot: res_slot,
                                                    offset_slots: q,
                                                    val: le,
                                                });
                                            }
                                            m_stmts.push(SirStmt::If {
                                                cond,
                                                then_body: then_b,
                                                else_body: else_b,
                                            });
                                            self.pending_stmts.extend(m_stmts);
                                            base = ExprOut::simple(
                                                SirExpr::Var(res_slot),
                                                inner_ty,
                                                None,
                                            );
                                        } else if matches!(
                                            inner_ty,
                                            Type::Str | Type::Ref(_) | Type::Slice { mutable: false, .. }
                                        ) {
                                            // Branchless 2-`cmov` `FatPtrMake(Select(ptr), Select(len))`!
                                            let fb_leaves = self.extract_value_leaf_exprs(
                                                fallback.sir,
                                                &inner_ty,
                                                &mut m_stmts,
                                            );
                                            let sel_ptr = SirExpr::Select {
                                                cond: Box::new(cond.clone()),
                                                then_val: Box::new(SirExpr::FieldLoad {
                                                    base_slot: b_slot,
                                                    offset_slots: f_indices[0],
                                                }),
                                                else_val: Box::new(fb_leaves[0].clone()),
                                            };
                                            let sel_len = SirExpr::Select {
                                                cond: Box::new(cond),
                                                then_val: Box::new(SirExpr::FieldLoad {
                                                    base_slot: b_slot,
                                                    offset_slots: f_indices[1],
                                                }),
                                                else_val: Box::new(fb_leaves[1].clone()),
                                            };
                                            self.pending_stmts.extend(m_stmts);
                                            base = ExprOut::simple(
                                                SirExpr::StdCall {
                                                    func: StdFn::FatPtrMake,
                                                    args: vec![sel_ptr, sel_len],
                                                },
                                                inner_ty,
                                                None,
                                            );
                                        } else {
                                            let ok_load = Self::wrap_sir_to_type(
                                                SirExpr::FieldLoad {
                                                    base_slot: b_slot,
                                                    offset_slots: f_indices[0],
                                                },
                                                &inner_ty,
                                            );
                                            let fb_wrapped =
                                                Self::wrap_sir_to_type(fallback.sir, &inner_ty);
                                            self.pending_stmts.extend(m_stmts);
                                            base = ExprOut::simple(
                                                SirExpr::Select {
                                                    cond: Box::new(cond),
                                                    then_val: Box::new(ok_load),
                                                    else_val: Box::new(fb_wrapped),
                                                },
                                                inner_ty,
                                                None,
                                            );
                                        }
                                        continue;
                                    } else {
                                        self.expect(&TokenKind::RParen, "`)`")?;
                                        let target_tag = match (&adt.kind, fname.as_str()) {
                                            (
                                                crate::adt_generics::AdtKind::Option { .. },
                                                "is_some",
                                            ) => 1i64,
                                            (
                                                crate::adt_generics::AdtKind::Option { .. },
                                                "is_none",
                                            ) => 0i64,
                                            (
                                                crate::adt_generics::AdtKind::Result { .. },
                                                "is_ok",
                                            ) => 0i64,
                                            (
                                                crate::adt_generics::AdtKind::Result { .. },
                                                "is_err",
                                            ) => 1i64,
                                            _ => unreachable!(),
                                        };
                                        self.pending_stmts.extend(m_stmts);
                                        base = ExprOut::simple(
                                            SirExpr::Binary {
                                                op: BinOp::Eq,
                                                lhs: Box::new(tag_e),
                                                rhs: Box::new(SirExpr::Int(target_tag)),
                                                lhs_iv: Interval::full_i64(),
                                                rhs_iv: Interval::exact(target_tag),
                                            },
                                            Type::Bool,
                                            None,
                                        );
                                        continue;
                                    }
                                }
                            }

                            // 2. Zero-vtable `impl` / `trait` instance method call `s.method(...)`!
                            if is_call {
                                if let Some(dispatched) = self.try_dispatch_instance_method(
                                    base.clone(),
                                    &fname,
                                    dot_tok.span.merge(fspan),
                                )? {
                                    base = dispatched;
                                    continue;
                                }
                            }

                            if let Some(lstruct) = self.logical_structs.get(sname).cloned() {
                                let lf = lstruct
                                    .logical_fields
                                    .iter()
                                    .find(|f| f.name == fname)
                                    .cloned()
                                    .ok_or_else(|| {
                                        let cands: Vec<&str> = lstruct
                                            .logical_fields
                                            .iter()
                                            .map(|f| f.name.as_str())
                                            .collect();
                                        let mut d = Diagnostic::error(
                                            "E0012",
                                            format!(
                                                "`{}` has no {} `{fname}`",
                                                self.pretty_type_display(&Type::Struct(sname.clone())),
                                                if is_call { "method" } else { "field" }
                                            ),
                                            fspan,
                                            if is_call { "unknown method" } else { "unknown field" },
                                        );
                                        if let Some(sug) = suggest_closest(&fname, cands) {
                                            d = d.with_fix(format!("did you mean `.{sug}`?"));
                                        } else if is_call {
                                            d = d.with_fix(format!(
                                                "define `fn {fname}(self, ...)` inside `impl {} {{ ... }}`",
                                                self.pretty_type_display(&Type::Struct(sname.clone()))
                                            ));
                                        }
                                        d
                                    })?;
                                if let Some(ComptimeVal::Struct(_, ref kv)) = base.comptime {
                                    if let Some((_, cv)) = kv.iter().find(|(k, _)| *k == fname) {
                                        let sir = self.comptime_val_to_sir(cv);
                                        base = ExprOut::simple(sir, cv.to_type(), Some(cv.clone()));
                                        continue;
                                    }
                                }
                                let (base_slot, base_offset) = match base.sir {
                                    SirExpr::FieldLoad {
                                        base_slot,
                                        offset_slots,
                                    } => (base_slot, offset_slots),
                                    other => {
                                        let mut pre = Vec::new();
                                        let base_slot = self.spill_struct_expr_to_slot(
                                            other,
                                            &base.ty,
                                            &mut pre,
                                        );
                                        self.pending_stmts.extend(pre);
                                        (base_slot, 0)
                                    }
                                };
                                let field_offset = base_offset
                                    .checked_add(lf.qword_offset)
                                    .ok_or_else(|| {
                                        Diagnostic::error(
                                            "E0901",
                                            "nested struct field offset overflow",
                                            fspan,
                                            "invalid flattened field layout",
                                        )
                                    })?;
                                if matches!(lf.ty, Type::Struct(_)) {
                                    let next_kind = self.lexer.peek()?.kind.clone();
                                    let is_nested_field_projection = if next_kind == TokenKind::Dot {
                                        let mut lookahead = self.lexer.clone();
                                        lookahead.next_token()?;
                                        match lookahead.next_token()?.kind {
                                            TokenKind::Ident(ref next_field) => {
                                                let Type::Struct(nested_name) = &lf.ty else {
                                                    unreachable!()
                                                };
                                                self.logical_structs
                                                    .get(nested_name)
                                                    .is_some_and(|nested| {
                                                        nested
                                                            .logical_fields
                                                            .iter()
                                                            .any(|field| field.name == *next_field)
                                                    })
                                            }
                                            _ => false,
                                        }
                                    } else {
                                        false
                                    };
                                    let is_assignment_target = matches!(
                                        next_kind,
                                        TokenKind::Eq
                                            | TokenKind::PlusEq
                                            | TokenKind::MinusEq
                                            | TokenKind::StarEq
                                            | TokenKind::CaretEq
                                            | TokenKind::PipeEq
                                            | TokenKind::AmpEq
                                    );
                                    if is_nested_field_projection || is_assignment_target {
                                        // Keep nested projections in the original aggregate so
                                        // reading one scalar field does not move sibling owners,
                                        // and so a nested aggregate remains an assignable lvalue.
                                        base = ExprOut::simple(
                                            SirExpr::FieldLoad {
                                                base_slot,
                                                offset_slots: field_offset,
                                            },
                                            lf.ty,
                                            None,
                                        );
                                    } else {
                                        for offset in self.linear_leaf_offsets(&lf.ty) {
                                            self.consume_linear_field(
                                                base_slot,
                                                field_offset.saturating_add(offset),
                                                fspan,
                                            )?;
                                        }
                                        let sub_slot =
                                            self.alloc_local("__field_sub".into(), lf.ty.clone());
                                        if self.local_slice_tainted_slots.contains(&base_slot)
                                            && self.type_contains_slice(&lf.ty)
                                        {
                                            self.local_slice_tainted_slots.insert(sub_slot);
                                        }
                                        let fields: Vec<SirExpr> = (0..lf.qword_len)
                                            .map(|k| SirExpr::FieldLoad {
                                                base_slot,
                                                offset_slots: field_offset + k,
                                            })
                                            .collect();
                                        self.pending_stmts.push(SirStmt::Let {
                                            slot: sub_slot,
                                            init: SirExpr::StructLit {
                                                slot: sub_slot,
                                                fields,
                                            },
                                        });
                                        base = ExprOut::simple(
                                            SirExpr::Var(sub_slot),
                                            lf.ty,
                                            None,
                                        );
                                    }
                                } else if matches!(
                                    lf.ty,
                                    Type::Str | Type::Ref(_) | Type::Slice { mutable: false, .. }
                                ) {
                                    base = ExprOut::simple(
                                        SirExpr::StdCall {
                                            func: StdFn::FatPtrMake,
                                            args: vec![
                                                SirExpr::FieldLoad {
                                                    base_slot,
                                                    offset_slots: field_offset,
                                                },
                                                SirExpr::FieldLoad {
                                                    base_slot,
                                                    offset_slots: field_offset + 1,
                                                },
                                            ],
                                        },
                                        lf.ty,
                                        None,
                                    );
                                } else if matches!(lf.ty, Type::Array(_, _)) {
                                    let arr_slot =
                                        self.alloc_local("__field_arr".into(), lf.ty.clone());
                                    let elems: Vec<SirExpr> = (0..lf.qword_len)
                                        .map(|k| SirExpr::FieldLoad {
                                            base_slot,
                                            offset_slots: field_offset + k,
                                        })
                                        .collect();
                                    self.pending_stmts.push(SirStmt::Let {
                                        slot: arr_slot,
                                        init: SirExpr::ArrayLit {
                                            slot: arr_slot,
                                            elems,
                                        },
                                    });
                                    base =
                                        ExprOut::simple(SirExpr::Var(arr_slot), lf.ty, None);
                                } else {
                                    let raw = SirExpr::FieldLoad {
                                        base_slot,
                                        offset_slots: field_offset,
                                    };
                                    let assignment_target = matches!(
                                        self.lexer.peek()?.kind,
                                        TokenKind::Eq
                                            | TokenKind::PlusEq
                                            | TokenKind::MinusEq
                                            | TokenKind::StarEq
                                            | TokenKind::CaretEq
                                            | TokenKind::PipeEq
                                            | TokenKind::AmpEq
                                    );
                                    if self.is_linear_type(&lf.ty) && !assignment_target {
                                        self.check_linear_field_alive(base_slot, field_offset, fspan)?;
                                    }
                                    base = ExprOut::simple(
                                        Self::wrap_sir_to_type(raw, &lf.ty),
                                        lf.ty,
                                        None,
                                    );
                                }
                            } else {
                                let sdef = self
                                    .structs
                                    .iter()
                                    .find(|s| s.name == *sname)
                                    .cloned()
                                    .ok_or_else(|| {
                                        Diagnostic::error(
                                            "E0012",
                                            format!("unknown struct `{sname}`"),
                                            dot_tok.span,
                                            "",
                                        )
                                    })?;
                                let pos = sdef
                                    .fields
                                    .iter()
                                    .position(|(n, _)| *n == fname)
                                    .ok_or_else(|| {
                                        let disp = self.pretty_type_display(&Type::Struct(sname.clone()));
                                        let mut d = Diagnostic::error(
                                            "E0012",
                                            format!(
                                                "`{disp}` has no {} `{fname}`",
                                                if is_call { "method" } else { "field" }
                                            ),
                                            fspan,
                                            if is_call { "unknown method" } else { "unknown field" },
                                        );
                                        d = d.with_fix(format!(
                                            "define `fn {fname}(self, ...)` inside `impl {disp} {{ ... }}`"
                                        ));
                                        d
                                    })?;
                                let fty = sdef.fields[pos].1.clone();
                                if let Some(ComptimeVal::Struct(_, ref kv)) = base.comptime {
                                    if let Some((_, cv)) = kv.iter().find(|(k, _)| *k == fname) {
                                        let sir = self.comptime_val_to_sir(cv);
                                        base = ExprOut::simple(sir, cv.to_type(), Some(cv.clone()));
                                        continue;
                                    }
                                }
                                let mut pre = Vec::new();
                                let base_slot =
                                    self.spill_struct_expr_to_slot(base.sir, &base.ty, &mut pre);
                                self.pending_stmts.extend(pre);
                                let assignment_target = matches!(
                                    self.lexer.peek()?.kind,
                                    TokenKind::Eq
                                        | TokenKind::PlusEq
                                        | TokenKind::MinusEq
                                        | TokenKind::StarEq
                                        | TokenKind::CaretEq
                                        | TokenKind::PipeEq
                                        | TokenKind::AmpEq
                                );
                                if self.is_linear_type(&fty) && !assignment_target {
                                    self.check_linear_field_alive(base_slot, pos, fspan)?;
                                }
                                base = ExprOut::simple(
                                    SirExpr::FieldLoad {
                                        base_slot,
                                        offset_slots: pos,
                                    },
                                    fty,
                                    None,
                                );
                            }
                        }
                        Type::Array(_, n) if fname == "len" => {
                            if is_call {
                                self.lexer.next_token()?;
                                self.expect(&TokenKind::RParen, "`)`")?;
                            }
                            let len_i64 = *n as i64;
                            base = ExprOut::simple(
                                SirExpr::Int(len_i64),
                                Type::Int(Interval::exact(len_i64)),
                                Some(ComptimeVal::Int(len_i64)),
                            );
                        }
                        other => {
                            if is_call {
                                if let Some(dispatched) = self.try_dispatch_instance_method(
                                    base.clone(),
                                    &fname,
                                    dot_tok.span.merge(fspan),
                                )? {
                                    base = dispatched;
                                    continue;
                                }
                            }
                            let disp = self.pretty_type_display(other);
                            return Err(Diagnostic::error(
                                "E0012",
                                format!(
                                    "no {} `{fname}` on type `{disp}`",
                                    if is_call { "method" } else { "field" }
                                ),
                                fspan,
                                if is_call {
                                    "unknown method"
                                } else {
                                    "unknown field access"
                                },
                            )
                            .with_fix(format!(
                                "define `fn {fname}(self, ...)` inside `impl {disp} {{ ... }}`"
                            )));
                        }
                    }
                }
                TokenKind::Question if !peek.had_newline => {
                    let q_tok = self.lexer.next_token()?;
                    if self.in_defer_depth > 0 {
                        return Err(Diagnostic::error(
                            "E0603",
                            "cannot use `?` early-return propagation inside a `defer` or `errdefer` block",
                            q_tok.span,
                            "early return inside `defer` is forbidden",
                        )
                        .with_fix("keep `defer` blocks strictly for cleanup side-effects"));
                    }
                    let Some(adt) = (match &base.ty {
                        Type::Struct(sn) => self.adts.get(sn).cloned(),
                        _ => None,
                    }) else {
                        return Err(Diagnostic::error(
                            "E0602",
                            format!(
                                "`?` operator requires `Option[T]` or `Result[T, E]`, found `{}`",
                                base.ty.display()
                            ),
                            q_tok.span,
                            "expected `Option` or `Result`",
                        )
                        .with_fix("use `?` only on expressions returning `Option[T]` or `Result[T, E]`"));
                    };

                    let (ok_tag, unwrapped_ty, ok_indices, err_ty_opt, err_indices) =
                        match &adt.kind {
                            crate::adt_generics::AdtKind::Option { some_ty } => (
                                1i64,
                                some_ty.clone(),
                                adt.variants[1].payload_field_indices[0].clone(),
                                None,
                                Vec::new(),
                            ),
                            crate::adt_generics::AdtKind::Result { ok_ty, err_ty } => (
                                0i64,
                                ok_ty.clone(),
                                adt.variants[0].payload_field_indices[0].clone(),
                                Some(err_ty.clone()),
                                adt.variants[1].payload_field_indices[0].clone(),
                            ),
                            _ => {
                                return Err(Diagnostic::error(
                                    "E0602",
                                    format!(
                                        "`?` operator requires `Option[T]` or `Result[T, E]`, found `{}`",
                                        adt.display_name
                                    ),
                                    q_tok.span,
                                    "not `Option` or `Result`",
                                )
                                .with_fix("use `match` to destructure custom tagged-union enums"));
                            }
                        };

                    let mut pre = Vec::new();
                    let tmp_slot =
                        self.spill_struct_expr_to_slot(base.sir, &base.ty, &mut pre);

                    if self.in_test_block {
                        let saved_sc = self.scopes.clone();
                        let mut fail_body = Vec::new();
                        self.emit_scope_defers(1, self.scope_depth, true, &mut fail_body)?;
                        self.scopes = saved_sc;
                        fail_body.push(SirStmt::Expr(SirExpr::StdCall {
                            func: StdFn::Assert,
                            args: vec![SirExpr::Bool(false)],
                        }));
                        pre.push(SirStmt::If {
                            cond: SirExpr::Binary {
                                op: BinOp::Ne,
                                lhs: Box::new(SirExpr::FieldLoad {
                                    base_slot: tmp_slot,
                                    offset_slots: 0,
                                }),
                                rhs: Box::new(SirExpr::Int(ok_tag)),
                                lhs_iv: Interval::full_i64(),
                                rhs_iv: Interval::exact(ok_tag),
                            },
                            then_body: fail_body,
                            else_body: Vec::new(),
                        });
                    } else {
                        // Validate enclosing function return type matches `Option[_]` or `Result[_, E]`!
                        let Some(ret_adt) = (match &self.current_ret_ty {
                            Type::Struct(rsn) => self.adts.get(rsn).cloned(),
                            _ => None,
                        }) else {
                            return Err(Diagnostic::error(
                                "E0602",
                                format!(
                                    "cannot use `?` on `{}` in function `{}` returning `{}`",
                                    adt.display_name,
                                    self.current_fn_name,
                                    self.current_ret_ty.display()
                                ),
                                q_tok.span,
                                "incompatible enclosing return type for `?`",
                            )
                            .with_fix(format!(
                                "change `{}`'s return type to `Option[...]` or `Result[..., E]`",
                                self.current_fn_name
                            )));
                        };
                        let sret_slot = self.current_sret_slot.ok_or_else(|| {
                            Diagnostic::error(
                                "E0602",
                                "missing `sret` slot for `?` propagation",
                                q_tok.span,
                                "invalid return context",
                            )
                        })?;
                        let ret_sdef_len = self
                            .structs
                            .iter()
                            .find(|s| s.name == ret_adt.name)
                            .map(|s| s.fields.len())
                            .unwrap_or(2);

                        let mut sret_vals: Vec<SirExpr> = self.structs.iter().find(|s|s.name==ret_adt.name)
                            .map(|s|s.fields.iter().map(|(_,ty)|match ty {Type::Bool=>SirExpr::Bool(false),Type::Float(_)|Type::F32=>SirExpr::FloatBits(0),_=>SirExpr::Int(0)}).collect())
                            .unwrap_or_else(||(0..ret_sdef_len).map(|_|SirExpr::Int(0)).collect());
                        match (&adt.kind, &ret_adt.kind) {
                            (
                                crate::adt_generics::AdtKind::Option { .. },
                                crate::adt_generics::AdtKind::Option { .. },
                            ) => {
                                sret_vals[0] = SirExpr::Int(0); // `None`
                            }
                            (
                                crate::adt_generics::AdtKind::Result { .. },
                                crate::adt_generics::AdtKind::Result {
                                    err_ty: ret_err_ty, ..
                                },
                            ) => {
                                let src_err_ty = err_ty_opt.as_ref().unwrap();
                                self.verify_type_compat(
                                    ret_err_ty,
                                    src_err_ty,
                                    q_tok.span,
                                    "`?` error type",
                                )?;
                                if self.type_contains_slice(ret_err_ty)
                                    && self.local_slice_tainted_slots.contains(&tmp_slot)
                                {
                                    return Err(Diagnostic::error(
                                        "E0704",
                                        format!(
                                            "cannot propagate `Err` of type `{}` referencing a stack-local buffer from `{}` via `?`",
                                            ret_err_ty.display(),
                                            self.current_fn_name
                                        ),
                                        q_tok.span,
                                        "early-returning slice view into stack frame that is destroyed on return",
                                    )
                                    .with_why(
                                        "Golda guarantees memory safety with zero runtime overhead and zero lifetime annotations by forbidding stack-frame slices from escaping their frame.",
                                    )
                                    .with_fix(
                                        "use a caller-passed slice parameter, a `str` slice, or return a by-value `[T; N]` array instead",
                                    ));
                                }
                                sret_vals[0] = SirExpr::Int(1); // `Err`
                                let dst_err_indices =
                                    &ret_adt.variants[1].payload_field_indices[0];
                                for (&src_fi, &dst_fi) in
                                    err_indices.iter().zip(dst_err_indices.iter())
                                {
                                    sret_vals[dst_fi] = SirExpr::FieldLoad {
                                        base_slot: tmp_slot,
                                        offset_slots: src_fi,
                                    };
                                }
                            }
                            _ => {
                                return Err(Diagnostic::error(
                                    "E0602",
                                    format!(
                                        "cannot propagate `{}` with `?` inside function returning `{}`",
                                        adt.display_name, ret_adt.display_name
                                    ),
                                    q_tok.span,
                                    "mismatched `Option` vs `Result`",
                                )
                                .with_fix("convert `Option` to `Result` with `match` before applying `?`, or align the enclosing return type"));
                            }
                        }

                        // Snapshot scopes so linear cleanup inside early-return `errdefer`/`defer`
                        // is verified on the error path while keeping resources alive on the `Ok` path!
                        let saved_sc = self.scopes.clone();
                        let mut early_body = Vec::new();
                        self.emit_scope_defers(1, self.scope_depth, true, &mut early_body)?;
                        self.check_unfreed_linear_in_scope(1, q_tok.span)?;
                        self.scopes = saved_sc;

                        for (q, sv) in sret_vals.into_iter().enumerate() {
                            early_body.push(SirStmt::Expr(SirExpr::StdCall {
                                func: StdFn::SretStore {field:q},
                                args: vec![SirExpr::Var(sret_slot), sv],
                            }));
                        }
                        early_body.push(SirStmt::Return(Some(SirExpr::Int(0))));
                        pre.push(SirStmt::If {
                            cond: SirExpr::Binary {
                                op: BinOp::Ne,
                                lhs: Box::new(SirExpr::FieldLoad {
                                    base_slot: tmp_slot,
                                    offset_slots: 0,
                                }),
                                rhs: Box::new(SirExpr::Int(ok_tag)),
                                lhs_iv: Interval::full_i64(),
                                rhs_iv: Interval::exact(ok_tag),
                            },
                            then_body: early_body,
                            else_body: Vec::new(),
                        });
                    }

                    if matches!(unwrapped_ty, Type::Struct(_)) {
                        let out_slot =
                            self.alloc_local("__unwrap_ok".into(), unwrapped_ty.clone());
                        if self.local_slice_tainted_slots.contains(&tmp_slot)
                            && self.type_contains_slice(&unwrapped_ty)
                        {
                            self.local_slice_tainted_slots.insert(out_slot);
                        }
                        let fields: Vec<SirExpr> = ok_indices
                            .iter()
                            .map(|&fi| SirExpr::FieldLoad {
                                base_slot: tmp_slot,
                                offset_slots: fi,
                            })
                            .collect();
                        pre.push(SirStmt::Let {
                            slot: out_slot,
                            init: SirExpr::StructLit {
                                slot: out_slot,
                                fields,
                            },
                        });
                        self.pending_stmts.extend(pre);
                        base = ExprOut::simple(SirExpr::Var(out_slot), unwrapped_ty, None);
                    } else if matches!(
                        unwrapped_ty,
                        Type::Str | Type::Ref(_) | Type::Slice { mutable: false, .. }
                    ) {
                        self.pending_stmts.extend(pre);
                        base = ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::FatPtrMake,
                                args: vec![
                                    SirExpr::FieldLoad {
                                        base_slot: tmp_slot,
                                        offset_slots: ok_indices[0],
                                    },
                                    SirExpr::FieldLoad {
                                        base_slot: tmp_slot,
                                        offset_slots: ok_indices[1],
                                    },
                                ],
                            },
                            unwrapped_ty,
                            None,
                        );
                    } else if matches!(unwrapped_ty, Type::Array(_, _)) {
                        let out_slot =
                            self.alloc_local("__unwrap_arr".into(), unwrapped_ty.clone());
                        let elems: Vec<SirExpr> = ok_indices
                            .iter()
                            .map(|&fi| SirExpr::FieldLoad {
                                base_slot: tmp_slot,
                                offset_slots: fi,
                            })
                            .collect();
                        pre.push(SirStmt::Let {
                            slot: out_slot,
                            init: SirExpr::ArrayLit {
                                slot: out_slot,
                                elems,
                            },
                        });
                        self.pending_stmts.extend(pre);
                        base = ExprOut::simple(SirExpr::Var(out_slot), unwrapped_ty, None);
                    } else {
                        self.pending_stmts.extend(pre);
                        let raw = SirExpr::FieldLoad {
                            base_slot: tmp_slot,
                            offset_slots: ok_indices[0],
                        };
                        base = ExprOut::simple(
                            Self::wrap_sir_to_type(raw, &unwrapped_ty),
                            unwrapped_ty,
                            None,
                        );
                    }
                }
                _ => break,
            }
        }
        Ok(base)
    }

    fn comptime_val_to_sir(&mut self, cv: &ComptimeVal) -> SirExpr {
        match cv {
            ComptimeVal::Int(v) => SirExpr::Int(*v),
            ComptimeVal::FloatBits(b) => SirExpr::FloatBits(*b),
            ComptimeVal::Bool(b) => SirExpr::Bool(*b),
            ComptimeVal::Str(s) => {
                let id = self.intern_string(s.clone());
                SirExpr::StrId(id)
            }
            ComptimeVal::Array(items) => {
                let elems: Vec<SirExpr> =
                    items.iter().map(|x| self.comptime_val_to_sir(x)).collect();
                let slot = self.alloc_local(
                    "__ct_arr".into(),
                    Type::Array(Box::new(Type::int()), elems.len()),
                );
                SirExpr::ArrayLit { slot, elems }
            }
            ComptimeVal::Struct(sname, fields) => {
                let fs: Vec<SirExpr> = fields
                    .iter()
                    .map(|(_, v)| self.comptime_val_to_sir(v))
                    .collect();
                let slot = self.alloc_local("__ct_struct".into(), Type::Struct(sname.clone()));
                SirExpr::StructLit {
                    slot,
                    fields: fs,
                }
            }
            ComptimeVal::Void => SirExpr::Int(0),
        }
    }

    fn parse_primary(&mut self) -> Result<ExprOut, Diagnostic> {
        if matches!(self.lexer.peek()?.kind, TokenKind::Intrinsic(_)) {
            let token = self.lexer.next_token()?;
            let TokenKind::Intrinsic(name) = token.kind else { unreachable!() };
            self.parse_intrinsic(&name, token.span)
        } else { self.parse_primary_slow() }
    }

    #[inline(never)]
    fn parse_primary_slow(&mut self) -> Result<ExprOut, Diagnostic> {
        let tok = self.lexer.next_token()?;
        match tok.kind {
            TokenKind::Unsafe => Err(Self::unsafe_forbidden_diag(tok.span)),
            TokenKind::Int(v) => Ok(ExprOut::simple(
                SirExpr::Int(v),
                Type::Int(Interval::exact(v)),
                Some(ComptimeVal::Int(v)),
            )),
            TokenKind::FloatBits(b) => Ok(ExprOut::simple(
                SirExpr::FloatBits(b),
                Type::float(),
                Some(ComptimeVal::FloatBits(b)),
            )),
            TokenKind::True => Ok(ExprOut::simple(
                SirExpr::Bool(true),
                Type::Bool,
                Some(ComptimeVal::Bool(true)),
            )),
            TokenKind::False => Ok(ExprOut::simple(
                SirExpr::Bool(false),
                Type::Bool,
                Some(ComptimeVal::Bool(false)),
            )),
            TokenKind::Str(s) => {
                let id = self.intern_string(s.clone());
                Ok(ExprOut::simple(
                    SirExpr::StrId(id),
                    Type::Str,
                    Some(ComptimeVal::Str(s)),
                ))
            }
            TokenKind::LParen => {
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "`)`")?;
                Ok(inner)
            }
            TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr => {
                let prim_ty = match tok.kind {
                    TokenKind::TyInt => Type::int(),
                    TokenKind::TyFloat => Type::float(),
                    TokenKind::TyBool => Type::Bool,
                    _ => Type::Str,
                };
                self.expect(&TokenKind::ColonColon, "`::` after primitive type")?;
                let (mname, mspan) = self.expect_ident("associated function")?;
                self.parse_assoc_method_call(prim_ty, &mname, tok.span.merge(mspan))
            }
            TokenKind::New => {
                let (mut sname, sspan) = self.expect_ident("struct type after `new`")?;
                if let Some(bound_ty) = self.type_param_env.get(&sname).cloned() {
                    if let Type::Struct(resolved) = bound_ty {
                        sname = resolved;
                    }
                } else if self.lexer.peek()?.kind == TokenKind::LBracket {
                    let Some(gparams) = self.generic_structs.get(&sname).map(|g| g.params.clone())
                    else {
                        return Err(Diagnostic::error(
                            "E0012",
                            format!("`{sname}` is not a generic struct"),
                            sspan,
                            "unexpected generic arguments",
                        ));
                    };
                    let gargs = self.parse_generic_args_for_params(&gparams, &sname, sspan)?;
                    if let Type::Struct(inst_name) =
                        self.instantiate_generic_type(&sname, gargs, sspan)?
                    {
                        sname = inst_name;
                    }
                }
                self.ensure_std_type_loaded(&sname)?;
                let Some(sdef) = self.structs.iter().find(|s| s.name == sname).cloned() else {
                    return Err(Diagnostic::error(
                        "E0012",
                        format!("unknown struct `{sname}`"),
                        sspan,
                        "not a declared struct",
                    ));
                };
                self.parse_struct_lit_body(&sname, &sdef, tok.span)
            }
            TokenKind::LBracket => {
                let first = self.parse_expr()?;
                if self.lexer.peek()?.kind == TokenKind::Semi {
                    // `[val; N]`
                    self.lexer.next_token()?;
                    let len_e = self.parse_expr()?;
                    let end = self.expect(&TokenKind::RBracket, "`]`")?;
                    let len = match len_e.comptime {
                        Some(ComptimeVal::Int(n)) if n > 0 => n as usize,
                        _ => {
                            return Err(Diagnostic::error(
                                "E0107",
                                "repeat array length `[val; N]` must be a positive compile-time integer",
                                tok.span.merge(end.span),
                                "invalid repeat length",
                            ));
                        }
                    };
                    let tmp_slot =
                        self.alloc_local("__arr_lit".into(), Type::Array(Box::new(first.ty.clone()), len));
                    let ct = first
                        .comptime
                        .as_ref()
                        .map(|cv| ComptimeVal::Array(vec![cv.clone(); len]));
                    Ok(ExprOut::simple(
                        SirExpr::ArrayRepeat {
                            slot: tmp_slot,
                            val: Box::new(first.sir),
                            len,
                        },
                        Type::Array(Box::new(first.ty), len),
                        ct,
                    ))
                } else {
                    let mut elems = vec![first];
                    while self.lexer.peek()?.kind == TokenKind::Comma {
                        self.lexer.next_token()?;
                        if self.lexer.peek()?.kind == TokenKind::RBracket {
                            break;
                        }
                        let element_start=self.pending_stmts.len();
                        let e = self.parse_expr()?;
                        self.sequence_pending_operands(&mut elems,element_start);
                        if !elems[0].ty.same_base(&e.ty) {
                            return Err(Diagnostic::error(
                                "E0100",
                                "all elements of an array literal must have the same type",
                                tok.span,
                                "mismatched array element type",
                            ));
                        }
                        elems.push(e);
                    }
                    self.expect(&TokenKind::RBracket, "`]`")?;
                    let len = elems.len();
                    let elem_ty = if elems[0].ty.is_int() {
                        let mut iv = elems[0].ty.interval();
                        for e in &elems[1..] {
                            iv = iv.join(e.ty.interval());
                        }
                        Type::Int(iv)
                    } else {
                        elems[0].ty.clone()
                    };
                    let ct = if elems.iter().all(|e| e.comptime.is_some()) {
                        Some(ComptimeVal::Array(
                            elems.iter().map(|e| e.comptime.clone().unwrap()).collect(),
                        ))
                    } else {
                        None
                    };
                    let tmp_slot =
                        self.alloc_local("__arr_lit".into(), Type::Array(Box::new(elem_ty.clone()), len));
                    Ok(ExprOut::simple(
                        SirExpr::ArrayLit {
                            slot: tmp_slot,
                            elems: elems.into_iter().map(|e| e.sir).collect(),
                        },
                        Type::Array(Box::new(elem_ty), len),
                        ct,
                    ))
                }
            }
            TokenKind::If => {
                // Expression `if cond { a } else { b }` -> branchless CMOV candidate!
                let cond = self.parse_expr()?;
                if !matches!(cond.ty, Type::Bool) {
                    return Err(Diagnostic::error(
                        "E0100",
                        "`if` expression condition must be `bool`",
                        tok.span,
                        "expected `bool`",
                    ));
                }
                self.expect(&TokenKind::LBrace, "`{`")?;
                let branch_start=self.pending_stmts.len();
                let then_v = self.parse_expr()?;
                let then_pre=self.pending_stmts.split_off(branch_start);
                self.eat_optional_semi()?;
                self.expect(&TokenKind::RBrace, "`}`")?;
                self.expect(&TokenKind::Else, "`else` in `if` expression")?;
                self.expect(&TokenKind::LBrace, "`{`")?;
                let else_v = self.parse_expr()?;
                let else_pre=self.pending_stmts.split_off(branch_start);
                self.eat_optional_semi()?;
                self.expect(&TokenKind::RBrace, "`}`")?;
                if !then_v.ty.same_base(&else_v.ty) {
                    return Err(Diagnostic::error(
                        "E0100",
                        format!(
                            "`if` expression branches have incompatible types `{}` and `{}`",
                            then_v.ty.display(),
                            else_v.ty.display()
                        ),
                        tok.span,
                        "branch types must match",
                    ));
                }
                let joined_ty = if then_v.ty.is_int() {
                    Type::Int(then_v.ty.interval().join(else_v.ty.interval()))
                } else {
                    then_v.ty.clone()
                };
                if let Some(ComptimeVal::Bool(b)) = cond.comptime {
                    self.pending_stmts.extend(if b{then_pre}else{else_pre});
                    return Ok(if b { then_v } else { else_v });
                }
                if let Type::Struct(ref rs) = joined_ty {
                    let res_slot = self.alloc_local("__if_struct".into(), joined_ty.clone());
                    let zero_fields = self
                        .structs
                        .iter()
                        .find(|s| s.name == *rs)
                        .map(|s| {
                            s.fields
                                .iter()
                                .map(|(_, ft)| crate::adt_generics::default_zero_sir_for_scalar(ft))
                                .collect()
                        })
                        .unwrap_or_else(|| vec![SirExpr::Int(0)]);
                    self.pending_stmts.push(SirStmt::Let {
                        slot: res_slot,
                        init: SirExpr::StructLit {
                            slot: res_slot,
                            fields: zero_fields,
                        },
                    });
                    let mut tb = then_pre;
                    let t_leaves =
                        self.extract_value_leaf_exprs(then_v.sir, &joined_ty, &mut tb);
                    for (q, le) in t_leaves.into_iter().enumerate() {
                        tb.push(SirStmt::FieldAssign {
                            base_slot: res_slot,
                            offset_slots: q,
                            val: le,
                        });
                    }
                    let mut eb = else_pre;
                    let e_leaves =
                        self.extract_value_leaf_exprs(else_v.sir, &joined_ty, &mut eb);
                    for (q, le) in e_leaves.into_iter().enumerate() {
                        eb.push(SirStmt::FieldAssign {
                            base_slot: res_slot,
                            offset_slots: q,
                            val: le,
                        });
                    }
                    self.pending_stmts.push(SirStmt::If {
                        cond: cond.sir,
                        then_body: tb,
                        else_body: eb,
                    });
                    return Ok(ExprOut::simple(SirExpr::Var(res_slot), joined_ty, None));
                }
                if !then_pre.is_empty()||!else_pre.is_empty(){
                    let slot=self.alloc_local("__if_effect".into(),joined_ty.clone());
                    if self.type_contains_slice(&joined_ty)&&(Self::expr_uses_local_frame_slice(&then_v.sir,&self.local_slice_tainted_slots)||Self::expr_uses_local_frame_slice(&else_v.sir,&self.local_slice_tainted_slots)){self.local_slice_tainted_slots.insert(slot);}
                    let mut then_body=then_pre;then_body.push(SirStmt::Let {slot,init:then_v.sir});
                    let mut else_body=else_pre;else_body.push(SirStmt::Let {slot,init:else_v.sir});
                    self.pending_stmts.push(SirStmt::If {cond:cond.sir,then_body,else_body});
                    return Ok(ExprOut::simple(SirExpr::Var(slot),joined_ty,None));
                }
                Ok(ExprOut::simple(
                    SirExpr::Select {
                        cond: Box::new(cond.sir),
                        then_val: Box::new(then_v.sir),
                        else_val: Box::new(else_v.sir),
                    },
                    joined_ty,
                    None,
                ))
            }
            TokenKind::Match => self.parse_match_expr(tok.span),
            TokenKind::ParReduce | TokenKind::ParMap => {
                self.parse_par_reduce_expr(tok.span)
            }
            TokenKind::Intrinsic(name) => self.parse_intrinsic(&name, tok.span),
            TokenKind::Ident(name) => self.parse_ident_expr(name, tok.span),
            other => Err(Diagnostic::error(
                "E0009",
                format!(
                    "expected expression, found `{}`",
                    Self::token_desc(&other)
                ),
                tok.span,
                "unexpected token in expression",
            )),
        }
    }

    fn parse_par_reduce_expr(&mut self, span: Span) -> Result<ExprOut, Diagnostic> {
        self.expect(&TokenKind::LParen, "`(` after `par_reduce`")?;
        let start_e = self.parse_expr()?;
        self.expect(&TokenKind::DotDot, "`..` in `par_reduce` range")?;
        let end_e = self.parse_expr()?;
        self.expect(&TokenKind::Comma, "`,`")?;
        let init_e = self.parse_expr()?;
        self.expect(&TokenKind::Comma, "`,`")?;

        // Parse associative reduction operator: `+`, `*`, `^`, `&`, `|`, `min`, `max`
        let op_tok = self.lexer.next_token()?;
        let red_op = match &op_tok.kind {
            TokenKind::Plus => ReduceOp::Add,
            TokenKind::Star => ReduceOp::Mul,
            TokenKind::Caret => ReduceOp::BitXor,
            TokenKind::Amp => ReduceOp::BitAnd,
            TokenKind::Pipe => ReduceOp::BitOr,
            TokenKind::Ident(s) if s == "min" => ReduceOp::Min,
            TokenKind::Ident(s) if s == "max" => ReduceOp::Max,
            TokenKind::Minus | TokenKind::Slash | TokenKind::Percent => {
                return Err(Diagnostic::error(
                    "E0304",
                    format!(
                        "non-associative operator `{}` is forbidden in `par_reduce`",
                        Self::token_desc(&op_tok.kind)
                    ),
                    op_tok.span,
                    "non-associative operator makes parallel reduction order-dependent",
                )
                .with_why(
                    "Golda enforces 100% deterministic multithreading: only associative operators (`+`, `*`, `^`, `&`, `|`, `min`, `max`) guarantee identical results across thread schedules.",
                )
                .with_fix("use `+` and negate terms inside the worker expression (e.g. `-term`)"));
            }
            other => {
                return Err(Diagnostic::error(
                    "E0304",
                    format!(
                        "expected associative reduction operator (`+`, `*`, `^`, `&`, `|`, `min`, `max`), found `{}`",
                        Self::token_desc(other)
                    ),
                    op_tok.span,
                    "invalid reduction operator",
                ));
            }
        };

        // Support BOTH `par_reduce(0..n, 0, +, i => expr)` AND `par_reduce(0..n, 0, +) fn(i: int) -> int { return expr }`!
        let start_iv = start_e.ty.interval();
        let end_iv = end_e.ty.interval();
        let iter_iv = if start_iv.lo <= end_iv.hi.saturating_sub(1) {
            Interval::range(start_iv.lo, end_iv.hi.saturating_sub(1))
        } else {
            Interval::range(start_iv.lo, start_iv.lo)
        };

        let inline_lambda = if self.lexer.peek()?.kind == TokenKind::Comma {
            self.lexer.next_token()?;
            true
        } else {
            self.expect(&TokenKind::RParen, "`)`")?;
            false
        };

        self.scope_depth += 1;
        let par_scope = self.scope_depth;
        let saved_cutoff = self.parallel_outer_scope_cutoff;
        if self.in_parallel_depth == 0 {
            self.parallel_outer_scope_cutoff = par_scope - 1;
        }
        self.in_parallel_depth += 1;

        let (iter_slot, body_expr) = if inline_lambda {
            let (iname, _) = self.expect_ident("parallel index variable")?;
            if self.lexer.peek()?.kind == TokenKind::Colon {
                self.lexer.next_token()?;
                let _ = self.parse_type()?;
            }
            self.expect(&TokenKind::FatArrow, "`=>` in `par_reduce` lambda")?;
            let slot = self.alloc_local(iname.clone(), Type::Int(iter_iv));
            self.scopes.push(VarBinding {
                name: iname,
                slot,
                ty: Type::Int(iter_iv),
                declared_ty: Type::Int(iter_iv),
                mutable: false,
                is_loop_induction: true,
                ownership: Ownership::Copyable,
                scope_depth: par_scope,
                comptime_val: None,
            });
            let e = self.parse_expr()?;
            self.expect(&TokenKind::RParen, "`)`")?;
            (slot, e)
        } else {
            self.expect(&TokenKind::Fn, "`fn`")?;
            self.expect(&TokenKind::LParen, "`(`")?;
            let (iname, _) = self.expect_ident("parallel index parameter")?;
            if self.lexer.peek()?.kind == TokenKind::Colon {
                self.lexer.next_token()?;
                let _ = self.parse_type()?;
            }
            self.expect(&TokenKind::RParen, "`)`")?;
            if self.lexer.peek()?.kind == TokenKind::Arrow {
                self.lexer.next_token()?;
                let _ = self.parse_type()?;
            }
            let slot = self.alloc_local(iname.clone(), Type::Int(iter_iv));
            self.scopes.push(VarBinding {
                name: iname,
                slot,
                ty: Type::Int(iter_iv),
                declared_ty: Type::Int(iter_iv),
                mutable: false,
                is_loop_induction: true,
                ownership: Ownership::Copyable,
                scope_depth: par_scope,
                comptime_val: None,
            });
            self.expect(&TokenKind::LBrace, "`{`")?;
            if self.lexer.peek()?.kind == TokenKind::Return {
                self.lexer.next_token()?;
            }
            let e = self.parse_expr()?;
            self.eat_optional_semi()?;
            self.expect(&TokenKind::RBrace, "`}`")?;
            (slot, e)
        };

        self.in_parallel_depth -= 1;
        self.parallel_outer_scope_cutoff = saved_cutoff;
        self.scopes.retain(|b| b.scope_depth < par_scope);
        self.scope_depth -= 1;

        if !body_expr.ty.is_int() {
            return Err(Diagnostic::error(
                "E0100",
                "`par_reduce` worker body must evaluate to `int`",
                span,
                "expected `int`",
            ));
        }

        Ok(ExprOut::simple(
            SirExpr::ParReduce {
                iter_slot,
                start: Box::new(start_e.sir),
                end: Box::new(end_e.sir),
                init: Box::new(init_e.sir),
                op: red_op,
                body_expr: Box::new(body_expr.sir),
            },
            Type::int(),
            None,
        ))
    }

    // Dispatch user templates and common type predicates without entering the
    // large builtin parser frame on every recursive expansion.
    fn parse_intrinsic(&mut self, name: &str, span: Span) -> Result<ExprOut, Diagnostic> {
        if self.user_at_fns.contains_key(name) {
            return self.invoke_user_at_fn_expr(name, span);
        }
        if matches!(name, "futamura_1" | "specialize" | "futamura_2" | "futamura_3" | "futamura_compile" | "cogen_compiler" | "cogen_compile" | "futamura_opcodes" | "is_futamura_specialized") {
            self.materialize_prior_futamura_users()?;
        }
        if matches!(name, "is_int" | "is_signed" | "is_unsigned" | "is_float" | "is_bool" | "is_str"
            | "is_array" | "is_slice" | "is_struct" | "is_enum" | "is_linear" | "type_eq" | "array_len") {
            return self.parse_type_predicate_intrinsic(name, span);
        }
        if matches!(name, "bit_cast" | "int_cast" | "truncate" | "float_cast" | "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse" | "abs"
            | "rotl" | "rotr" | "min" | "max" | "sat_add" | "sat_sub" | "wrap_add" | "wrap_sub" | "wrap_mul"
            | "overflow_add" | "overflow_sub" | "overflow_mul" | "clamp" | "sqrt" | "fma" | "select"
            | "div_trunc" | "div_exact" | "div_floor" | "mod_floor") {
            return self.parse_numeric_intrinsic(name, span);
        }
        self.parse_builtin_intrinsic(name, span)
    }

    // Keep recursively nested scalar intrinsics out of the much larger builtin
    // parser frame; typed @fn expansion depth must be checked before the host
    // thread stack is exhausted. The lowering and bookkeeping are unchanged.
    #[inline(never)]
    fn parse_numeric_intrinsic(&mut self, name: &str, span: Span) -> Result<ExprOut, Diagnostic> {
        self.expect(&TokenKind::LParen, "`(` after intrinsic")?;
        let out = match name {
            "bit_cast" => {
                let dst_ty = self.parse_type()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let src = self.parse_expr()?;
                let dst_sz = dst_ty.byte_size(&self.structs);
                let src_sz = src.ty.byte_size(&self.structs);
                if dst_sz != src_sz {
                    return Err(Diagnostic::error(
                        "E0100",
                        format!(
                            "`@bit_cast` size mismatch: `{}` is {dst_sz} bytes, `{}` is {src_sz} bytes",
                            dst_ty.display(),
                            src.ty.display()
                        ),
                        span,
                        "types must have identical byte size",
                    ));
                }
                if dst_ty.is_float() && src.ty.is_int() {
                    if let Some(ComptimeVal::Int(bits)) = src.comptime {
                        let cv = ComptimeVal::FloatBits(bits as u64);
                        ExprOut::simple(SirExpr::FloatBits(bits as u64), dst_ty, Some(cv))
                    } else {
                        ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::BitsToFloat,
                                args: vec![src.sir],
                            },
                            dst_ty,
                            None,
                        )
                    }
                } else if dst_ty.is_int() && src.ty.is_float() {
                    if let Some(ComptimeVal::FloatBits(bits)) = src.comptime {
                        let iv = bits as i64;
                        ExprOut::simple(SirExpr::Int(iv), dst_ty, Some(ComptimeVal::Int(iv)))
                    } else {
                        ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::FloatToBits,
                                args: vec![src.sir],
                            },
                            dst_ty,
                            None,
                        )
                    }
                } else {
                    let wrapped = Self::wrap_sir_to_type(src.sir, &dst_ty);
                    ExprOut::simple(wrapped, dst_ty, src.comptime)
                }
            }
            "int_cast" | "truncate" => {
                let dst_ty = self.parse_type()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let src = self.parse_expr()?;
                let base_sir = if src.ty.is_float() {
                    SirExpr::StdCall {
                        func: StdFn::FloatToInt,
                        args: vec![src.sir],
                    }
                } else {
                    src.sir
                };
                let wrapped = Self::wrap_sir_to_type(base_sir, &dst_ty);
                let ct = match (&wrapped, &src.comptime) {
                    (SirExpr::Int(v), _) => Some(ComptimeVal::Int(*v)),
                    (_, Some(ComptimeVal::FloatBits(b))) => {
                        let iv = f64::from_bits(*b) as i64;
                        if let SirExpr::Int(wv) = Self::wrap_sir_to_type(SirExpr::Int(iv), &dst_ty) {
                            Some(ComptimeVal::Int(wv))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                let sir_final = if let Some(ComptimeVal::Int(v)) = ct {
                    SirExpr::Int(v)
                } else {
                    wrapped
                };
                ExprOut::simple(sir_final, dst_ty, ct)
            }
            "float_cast" => {
                let dst_ty = self.parse_type()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let src = self.parse_expr()?;
                if src.ty.is_int() {
                    if let Some(ComptimeVal::Int(v)) = src.comptime {
                        let bits = (v as f64).to_bits();
                        ExprOut::simple(
                            SirExpr::FloatBits(bits),
                            dst_ty,
                            Some(ComptimeVal::FloatBits(bits)),
                        )
                    } else {
                        ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::IntToFloat,
                                args: vec![src.sir],
                            },
                            dst_ty,
                            None,
                        )
                    }
                } else {
                    ExprOut::simple(src.sir, dst_ty, src.comptime)
                }
            }
            "clz" | "ctz" | "pop_count" | "byte_swap" | "bit_reverse" | "abs" => {
                let e = self.parse_expr()?;
                let sfn = match name {
                    "clz" => StdFn::Clz,
                    "ctz" => StdFn::Ctz,
                    "pop_count" => StdFn::Popcnt,
                    "byte_swap" => StdFn::Bswap,
                    "bit_reverse" => StdFn::ReverseBits,
                    _ => StdFn::Abs,
                };
                if let Some(cv) = e.comptime.as_ref().and_then(|c| sfn.eval_comptime(std::slice::from_ref(c))) {
                    let sir = self.comptime_val_to_sir(&cv);
                    ExprOut::simple(sir, cv.to_type(), Some(cv))
                } else {
                    let sir = match sfn {
                        StdFn::Clz => SirExpr::Lzcnt(Box::new(e.sir)),
                        StdFn::Ctz => SirExpr::Tzcnt(Box::new(e.sir)),
                        StdFn::Popcnt => SirExpr::Popcnt(Box::new(e.sir)),
                        StdFn::Bswap => SirExpr::Bswap(Box::new(e.sir)),
                        StdFn::Abs => SirExpr::Abs(Box::new(e.sir)),
                        _ => SirExpr::StdCall {
                            func: sfn,
                            args: vec![e.sir],
                        },
                    };
                    ExprOut::simple(sir, Type::int(), None)
                }
            }
            "rotl" | "rotr" | "min" | "max" | "sat_add" | "sat_sub" | "wrap_add" | "wrap_sub"
            | "wrap_mul" => {
                let a = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let b = self.parse_expr()?;
                if let (Some(ComptimeVal::Int(va)), Some(ComptimeVal::Int(vb))) =
                    (&a.comptime, &b.comptime)
                {
                    let r = match name {
                        "rotl" => (*va as u64).rotate_left((*vb & 63) as u32) as i64,
                        "rotr" => (*va as u64).rotate_right((*vb & 63) as u32) as i64,
                        "min" => (*va).min(*vb),
                        "max" => (*va).max(*vb),
                        "sat_add" => va.saturating_add(*vb),
                        "sat_sub" => va.saturating_sub(*vb),
                        "wrap_add" => va.wrapping_add(*vb),
                        "wrap_sub" => va.wrapping_sub(*vb),
                        _ => va.wrapping_mul(*vb),
                    };
                    ExprOut::simple(
                        SirExpr::Int(r),
                        Type::Int(Interval::exact(r)),
                        Some(ComptimeVal::Int(r)),
                    )
                } else {
                    let sir = match name {
                        "rotl" => SirExpr::Rotl(Box::new(a.sir), Box::new(b.sir)),
                        "rotr" => SirExpr::Rotr(Box::new(a.sir), Box::new(b.sir)),
                        "min" => SirExpr::Min(Box::new(a.sir), Box::new(b.sir)),
                        "max" => SirExpr::Max(Box::new(a.sir), Box::new(b.sir)),
                        "sat_add" => SirExpr::StdCall {
                            func: StdFn::SaturatingAdd,
                            args: vec![a.sir, b.sir],
                        },
                        "sat_sub" => SirExpr::StdCall {
                            func: StdFn::SaturatingSub,
                            args: vec![a.sir, b.sir],
                        },
                        "wrap_add" => SirExpr::StdCall {
                            func: StdFn::WrappingAdd,
                            args: vec![a.sir, b.sir],
                        },
                        "wrap_sub" => SirExpr::StdCall {
                            func: StdFn::WrappingAdd,
                            args: vec![
                                a.sir,
                                SirExpr::StdCall {
                                    func: StdFn::WrappingMul,
                                    args: vec![b.sir, SirExpr::Int(-1)],
                                },
                            ],
                        },
                        _ => SirExpr::StdCall {
                            func: StdFn::WrappingMul,
                            args: vec![a.sir, b.sir],
                        },
                    };
                    ExprOut::simple(sir, Type::int(), None)
                }
            }
            "overflow_add" | "overflow_sub" | "overflow_mul" => {
                let a = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let b = self.parse_expr()?;
                if let (Some(ComptimeVal::Int(va)), Some(ComptimeVal::Int(vb))) =
                    (&a.comptime, &b.comptime)
                {
                    let ov = match name {
                        "overflow_add" => va.overflowing_add(*vb).1,
                        "overflow_sub" => va.overflowing_sub(*vb).1,
                        _ => va.overflowing_mul(*vb).1,
                    };
                    ExprOut::simple(SirExpr::Bool(ov), Type::Bool, Some(ComptimeVal::Bool(ov)))
                } else {
                    // Runtime signed overflow predicate: `wrapping != saturating`!
                    let sat_fn = if name == "overflow_sub" {
                        StdFn::SaturatingSub
                    } else {
                        StdFn::SaturatingAdd
                    };
                    let wrap_expr = match name {
                        "overflow_add" => SirExpr::StdCall {
                            func: StdFn::WrappingAdd,
                            args: vec![a.sir.clone(), b.sir.clone()],
                        },
                        "overflow_sub" => SirExpr::StdCall {
                            func: StdFn::WrappingAdd,
                            args: vec![
                                a.sir.clone(),
                                SirExpr::StdCall {
                                    func: StdFn::WrappingMul,
                                    args: vec![b.sir.clone(), SirExpr::Int(-1)],
                                },
                            ],
                        },
                        _ => SirExpr::StdCall {
                            func: StdFn::WrappingMul,
                            args: vec![a.sir.clone(), b.sir.clone()],
                        },
                    };
                    let rhs_expr = if name == "overflow_mul" {
                        SirExpr::Binary {
                            op: BinOp::Ne,
                            lhs: Box::new(SirExpr::StdCall {
                                func: StdFn::DivOr,
                                args: vec![wrap_expr, b.sir, SirExpr::Int(0)],
                            }),
                            rhs: Box::new(a.sir),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::full_i64(),
                        }
                    } else {
                        SirExpr::Binary {
                            op: BinOp::Ne,
                            lhs: Box::new(wrap_expr),
                            rhs: Box::new(SirExpr::StdCall {
                                func: sat_fn,
                                args: vec![a.sir, b.sir],
                            }),
                            lhs_iv: Interval::full_i64(),
                            rhs_iv: Interval::full_i64(),
                        }
                    };
                    ExprOut::simple(rhs_expr, Type::Bool, None)
                }
            }
            "clamp" => {
                let v = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let lo = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let hi = self.parse_expr()?;
                if let (
                    Some(ComptimeVal::Int(vv)),
                    Some(ComptimeVal::Int(vl)),
                    Some(ComptimeVal::Int(vh)),
                ) = (&v.comptime, &lo.comptime, &hi.comptime)
                {
                    let r = (*vv).max(*vl).min(*vh);
                    ExprOut::simple(
                        SirExpr::Int(r),
                        Type::Int(Interval::exact(r)),
                        Some(ComptimeVal::Int(r)),
                    )
                } else {
                    ExprOut::simple(
                        SirExpr::Clamp(Box::new(v.sir), Box::new(lo.sir), Box::new(hi.sir)),
                        Type::int(),
                        None,
                    )
                }
            }
            "sqrt" => {
                let x = self.parse_expr()?;
                if let Some(ComptimeVal::FloatBits(b)) = x.comptime {
                    let r = f64::from_bits(b).sqrt().to_bits();
                    ExprOut::simple(
                        SirExpr::FloatBits(r),
                        Type::Float(0),
                        Some(ComptimeVal::FloatBits(r)),
                    )
                } else {
                    ExprOut::simple(
                        SirExpr::StdCall {
                            func: StdFn::Fsqrt,
                            args: vec![x.sir],
                        },
                        Type::Float(0),
                        None,
                    )
                }
            }
            "fma" => {
                let a = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let b = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let c = self.parse_expr()?;
                if let (
                    Some(ComptimeVal::FloatBits(ba)),
                    Some(ComptimeVal::FloatBits(bb)),
                    Some(ComptimeVal::FloatBits(bc)),
                ) = (&a.comptime, &b.comptime, &c.comptime)
                {
                    let r = f64::from_bits(*ba)
                        .mul_add(f64::from_bits(*bb), f64::from_bits(*bc))
                        .to_bits();
                    ExprOut::simple(
                        SirExpr::FloatBits(r),
                        Type::Float(0),
                        Some(ComptimeVal::FloatBits(r)),
                    )
                } else {
                    self.report.fma_contractions += 1;
                    ExprOut::simple(
                        SirExpr::Fma {
                            a: Box::new(a.sir),
                            b: Box::new(b.sir),
                            c: Box::new(c.sir),
                        },
                        Type::Float(0),
                        None,
                    )
                }
            }
            "select" => {
                let cond = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let t_val = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let f_val = self.parse_expr()?;
                if let Some(ComptimeVal::Bool(b)) = cond.comptime {
                    if b { t_val } else { f_val }
                } else {
                    let ty = t_val.ty.clone();
                    ExprOut::simple(
                        SirExpr::Select {
                            cond: Box::new(cond.sir),
                            then_val: Box::new(t_val.sir),
                            else_val: Box::new(f_val.sir),
                        },
                        ty,
                        None,
                    )
                }
            }
            "div_trunc" | "div_exact" | "div_floor" | "mod_floor" => {
                let a = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let b = self.parse_expr()?;
                if let (Some(ComptimeVal::Int(va)), Some(ComptimeVal::Int(vb))) =
                    (&a.comptime, &b.comptime)
                {
                    let r = if *vb == 0 {
                        0
                    } else {
                        match name {
                            "div_floor" => {
                                let q = va.wrapping_div(*vb);
                                let rem = va.wrapping_rem(*vb);
                                if rem != 0 && ((rem < 0) != (*vb < 0)) {
                                    q - 1
                                } else {
                                    q
                                }
                            }
                            "mod_floor" => {
                                let rem = va.wrapping_rem(*vb);
                                if rem != 0 && ((rem < 0) != (*vb < 0)) {
                                    rem + *vb
                                } else {
                                    rem
                                }
                            }
                            _ => va.wrapping_div(*vb),
                        }
                    };
                    ExprOut::simple(
                        SirExpr::Int(r),
                        Type::Int(Interval::exact(r)),
                        Some(ComptimeVal::Int(r)),
                    )
                } else {
                    let sfn = if name == "mod_floor" {
                        StdFn::ModOr
                    } else {
                        StdFn::DivOr
                    };
                    ExprOut::simple(
                        SirExpr::StdCall {
                            func: sfn,
                            args: vec![a.sir, b.sir, SirExpr::Int(0)],
                        },
                        Type::int(),
                        None,
                    )
                }
            }
            _ => unreachable!("numeric intrinsic dispatcher"),
        };
        self.expect(&TokenKind::RParen, "`)`")?;
        self.report.comptime_folds += 1;
        Ok(out)
    }

    fn parse_type_predicate_intrinsic(&mut self, name: &str, span: Span) -> Result<ExprOut, Diagnostic> {
        self.expect(&TokenKind::LParen, "`(` after intrinsic")?;
        let out = match name {
            "is_int" | "is_signed" | "is_unsigned" | "is_float" | "is_bool" | "is_str"
            | "is_array" | "is_slice" | "is_struct" | "is_enum" | "is_linear" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let b = match name {
                    "is_int" => ty.is_int(),
                    "is_signed" => matches!(
                        ty,
                        Type::Int(_) | Type::BitInt { signed: true, .. }
                    ),
                    "is_unsigned" => matches!(ty, Type::BitInt { signed: false, .. }),
                    "is_float" => ty.is_float(),
                    "is_bool" => matches!(ty, Type::Bool),
                    "is_str" => matches!(ty, Type::Str),
                    "is_array" => matches!(ty, Type::Array(_, _)),
                    "is_slice" => matches!(ty, Type::Slice { .. }),
                    "is_struct" => matches!(ty, Type::Struct(_)),
                    "is_enum" => matches!(ty, Type::Enum(_)),
                    _ => self.is_linear_type(&ty),
                };
                ExprOut::simple(SirExpr::Bool(b), Type::Bool, Some(ComptimeVal::Bool(b)))
            }
            "type_eq" => {
                let t1 = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                self.expect(&TokenKind::Comma, "`,`")?;
                let t2 = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let eq = t1.display() == t2.display();
                ExprOut::simple(SirExpr::Bool(eq), Type::Bool, Some(ComptimeVal::Bool(eq)))
            }
            "array_len" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let Type::Array(_, n) = ty else {
                    return Err(Diagnostic::error(
                        "E0100",
                        "`@array_len` expects an array type `[T; N]` or array value",
                        span,
                        "not a fixed-size array",
                    ));
                };
                let ni = n as i64;
                ExprOut::simple(
                    SirExpr::Int(ni),
                    Type::Int(Interval::exact(ni)),
                    Some(ComptimeVal::Int(ni)),
                )
            }
            _ => unreachable!("type predicate dispatcher"),
        };
        self.expect(&TokenKind::RParen, "`)`")?;
        self.report.comptime_folds += 1;
        Ok(out)
    }

    #[inline(never)]
    fn parse_builtin_intrinsic(&mut self, name: &str, span: Span) -> Result<ExprOut, Diagnostic> {
        self.expect(&TokenKind::LParen, "`(` after intrinsic")?;
        let out = match name {
            "target_os" => {
                let s = self.target.os_name().to_string();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "target_arch" => {
                let s = self.target.arch_name().to_string();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "cpu_model" => {
                let s = self.cpu.model_name.clone();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "is_native" => {
                let b = self.cpu.is_native;
                ExprOut::simple(SirExpr::Bool(b), Type::Bool, Some(ComptimeVal::Bool(b)))
            }
            "fast_math" => {
                self.fast_math_depth += 1;
                let inner = self.parse_expr();
                self.fast_math_depth -= 1;
                inner?
            }
            "ulp_bound" => {
                let e = self.parse_expr()?;
                let ulp = match e.ty {
                    Type::Float(u) => i64::from(u),
                    _ => 0,
                };
                ExprOut::simple(
                    SirExpr::Int(ulp),
                    Type::Int(Interval::exact(ulp)),
                    Some(ComptimeVal::Int(ulp)),
                )
            }
            "cpu_has" => {
                let fe = self.parse_expr()?;
                let Some(ComptimeVal::Str(feat)) = fe.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "feature name in `@cpu_has` must be a string literal",
                        span,
                        "expected string literal such as `\"avx2\"`, `\"avx512f\"`, or `\"bmi2\"`",
                    ));
                };
                let has = self.cpu.has_feature(&feat);
                ExprOut::simple(SirExpr::Bool(has), Type::Bool, Some(ComptimeVal::Bool(has)))
            }
            "type_name" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let s = ty.display();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "size_of" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let sz = ty.byte_size(&self.structs) as i64;
                ExprOut::simple(
                    SirExpr::Int(sz),
                    Type::Int(Interval::exact(sz)),
                    Some(ComptimeVal::Int(sz)),
                )
            }
            "bit_size_of" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let bsz = ty.bit_size(&self.structs) as i64;
                ExprOut::simple(
                    SirExpr::Int(bsz),
                    Type::Int(Interval::exact(bsz)),
                    Some(ComptimeVal::Int(bsz)),
                )
            }
            "min_val" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let v = ty.interval().lo.clamp(Interval::MIN_I64, Interval::MAX_I64) as i64;
                ExprOut::simple(
                    SirExpr::Int(v),
                    Type::Int(Interval::exact(v)),
                    Some(ComptimeVal::Int(v)),
                )
            }
            "max_val" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let v = ty.interval().hi.clamp(Interval::MIN_I64, Interval::MAX_I64) as i64;
                ExprOut::simple(
                    SirExpr::Int(v),
                    Type::Int(Interval::exact(v)),
                    Some(ComptimeVal::Int(v)),
                )
            }
            "field_count" => {
                let (sname, sspan) = self.expect_ident("struct type")?;
                self.ensure_std_type_loaded(&sname)?;
                let cnt = self
                    .structs
                    .iter()
                    .find(|s| s.name == sname)
                    .map(|s| s.fields.len() as i64)
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0012",
                            format!("unknown struct `{sname}` in `@field_count`"),
                            sspan,
                            "not a struct",
                        )
                    })?;
                ExprOut::simple(
                    SirExpr::Int(cnt),
                    Type::Int(Interval::exact(cnt)),
                    Some(ComptimeVal::Int(cnt)),
                )
            }
            "has_field" => {
                let (sname, sspan) = self.expect_ident("struct type")?;
                self.ensure_std_type_loaded(&sname)?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let fe = self.parse_expr()?;
                let Some(ComptimeVal::Str(fname)) = fe.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "field name in `@has_field` must be a string literal",
                        sspan,
                        "expected string literal",
                    ));
                };
                let has = self
                    .structs
                    .iter()
                    .find(|s| s.name == sname)
                    .is_some_and(|s| s.fields.iter().any(|(n, _)| *n == fname));
                ExprOut::simple(SirExpr::Bool(has), Type::Bool, Some(ComptimeVal::Bool(has)))
            }
            "field_offset" => {
                let (sname, sspan) = self.expect_ident("struct type")?;
                self.ensure_std_type_loaded(&sname)?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let fe = self.parse_expr()?;
                let Some(ComptimeVal::Str(fname)) = fe.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "field name in `@field_offset` must be a string literal",
                        sspan,
                        "expected string literal",
                    ));
                };
                let sdef = self
                    .structs
                    .iter()
                    .find(|s| s.name == sname)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0012",
                            format!("unknown struct `{sname}` in `@field_offset`"),
                            sspan,
                            "not a struct",
                        )
                    })?;
                let mut byte_off = 0i64;
                let mut found = None;
                for (n, fty) in &sdef.fields {
                    if *n == fname {
                        found = Some(byte_off);
                        break;
                    }
                    byte_off += (fty.qword_size(&self.structs) as i64) * 8;
                }
                let off = found.ok_or_else(|| {
                    Diagnostic::error(
                        "E0012",
                        format!("struct `{sname}` has no field `{fname}`"),
                        sspan,
                        "field not found",
                    )
                })?;
                ExprOut::simple(
                    SirExpr::Int(off),
                    Type::Int(Interval::exact(off)),
                    Some(ComptimeVal::Int(off)),
                )
            }
            "field_name" => {
                let (sname, sspan) = self.expect_ident("struct type")?;
                self.ensure_std_type_loaded(&sname)?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let ie = self.parse_expr()?;
                let Some(ComptimeVal::Int(idx)) = ie.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "field index in `@field_name` must be a compile-time integer",
                        sspan,
                        "expected constant index",
                    ));
                };
                let sdef = self.structs.iter().find(|s| s.name == sname).ok_or_else(|| {
                    Diagnostic::error(
                        "E0012",
                        format!("unknown struct `{sname}`"),
                        sspan,
                        "not a struct",
                    )
                })?;
                let fname = sdef
                    .fields
                    .get(idx.max(0) as usize)
                    .map(|(n, _)| n.clone())
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0401",
                            format!("field index `{idx}` out of bounds for `{sname}`"),
                            sspan,
                            "out of bounds",
                        )
                    })?;
                let id = self.intern_string(fname.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(fname)))
            }
            "field_type_name" => {
                let (sname, sspan) = self.expect_ident("struct type")?;
                self.ensure_std_type_loaded(&sname)?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let fe = self.parse_expr()?;
                let Some(ComptimeVal::Str(fname)) = fe.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "field name in `@field_type_name` must be a string literal",
                        sspan,
                        "expected string literal",
                    ));
                };
                let sdef = self.structs.iter().find(|s| s.name == sname).ok_or_else(|| {
                    Diagnostic::error(
                        "E0012",
                        format!("unknown struct `{sname}`"),
                        sspan,
                        "not a struct",
                    )
                })?;
                let tname = sdef
                    .fields
                    .iter()
                    .find(|(n, _)| *n == fname)
                    .map(|(_, t)| t.display())
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0012",
                            format!("struct `{sname}` has no field `{fname}`"),
                            sspan,
                            "field not found",
                        )
                    })?;
                let id = self.intern_string(tname.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(tname)))
            }
            "enum_count" => {
                let (ename, espan) = self.expect_ident("enum type")?;
                let cnt = self
                    .enums
                    .iter()
                    .find(|e| e.name == ename)
                    .map(|e| e.variants.len() as i64)
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0012",
                            format!("unknown enum `{ename}`"),
                            espan,
                            "not an enum",
                        )
                    })?;
                ExprOut::simple(
                    SirExpr::Int(cnt),
                    Type::Int(Interval::exact(cnt)),
                    Some(ComptimeVal::Int(cnt)),
                )
            }
            "has_variant" => {
                let (ename, espan) = self.expect_ident("enum type")?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let ve = self.parse_expr()?;
                let Some(ComptimeVal::Str(vname)) = ve.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "variant name in `@has_variant` must be a string literal",
                        espan,
                        "expected string literal",
                    ));
                };
                let has = self
                    .enums
                    .iter()
                    .find(|e| e.name == ename)
                    .is_some_and(|e| e.variants.iter().any(|(n, _)| *n == vname));
                ExprOut::simple(SirExpr::Bool(has), Type::Bool, Some(ComptimeVal::Bool(has)))
            }
            "enum_name" => {
                let (ename, espan) = self.expect_ident("enum type")?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let de = self.parse_expr()?;
                let Some(ComptimeVal::Int(disc)) = de.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "discriminant in `@enum_name` must be a compile-time integer",
                        espan,
                        "expected constant discriminant",
                    ));
                };
                let edef = self.enums.iter().find(|e| e.name == ename).ok_or_else(|| {
                    Diagnostic::error(
                        "E0012",
                        format!("unknown enum `{ename}`"),
                        espan,
                        "not an enum",
                    )
                })?;
                let vname = edef
                    .variants
                    .iter()
                    .find(|(_, v)| *v == disc)
                    .map(|(n, _)| n.clone())
                    .unwrap_or_else(|| "<unknown>".to_string());
                let id = self.intern_string(vname.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(vname)))
            }
            "target_abi" => {
                let s = match self.target {
                    TargetOs::WindowsX86_64 => "win64",
                    TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 | TargetOs::BareMetalX86_64 => "sysv",
                }
                .to_string();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "target_endian" => {
                let s = "little".to_string();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "target_exe_format" => {
                let s = match self.target {
                    TargetOs::WindowsX86_64 => "pe32+",
                    _ => "elf64",
                }
                .to_string();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "pointer_width" => ExprOut::simple(
                SirExpr::Int(64),
                Type::Int(Interval::exact(64)),
                Some(ComptimeVal::Int(64)),
            ),
            "simd_width_bits" => {
                let w: i64 = match self.target {
                    TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64 | TargetOs::BareMetalX86_64 => {
                        if self.cpu.avx512f {
                            512
                        } else if self.cpu.avx2 {
                            256
                        } else {
                            128
                        }
                    }
                    TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 => 128,
                };
                ExprOut::simple(
                    SirExpr::Int(w),
                    Type::Int(Interval::exact(w)),
                    Some(ComptimeVal::Int(w)),
                )
            }
            "cache_line_bytes" => ExprOut::simple(
                SirExpr::Int(64),
                Type::Int(Interval::exact(64)),
                Some(ComptimeVal::Int(64)),
            ),
            "page_size_bytes" => ExprOut::simple(
                SirExpr::Int(4096),
                Type::Int(Interval::exact(4096)),
                Some(ComptimeVal::Int(4096)),
            ),
            "opt_tier" => {
                let t = match self.tier {
                    OptTier::O0 => 0i64,
                    OptTier::O1 => 1,
                    OptTier::O2 => 2,
                    OptTier::O3 => 3,
                };
                ExprOut::simple(
                    SirExpr::Int(t),
                    Type::Int(Interval::exact(t)),
                    Some(ComptimeVal::Int(t)),
                )
            }
            "compiler_version" => {
                let s = "1.0.0".to_string();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "version_major" => ExprOut::simple(
                SirExpr::Int(1),
                Type::Int(Interval::exact(1)),
                Some(ComptimeVal::Int(1)),
            ),
            "version_minor" => ExprOut::simple(
                SirExpr::Int(0),
                Type::Int(Interval::exact(0)),
                Some(ComptimeVal::Int(0)),
            ),
            "version_patch" => ExprOut::simple(
                SirExpr::Int(0),
                Type::Int(Interval::exact(0)),
                Some(ComptimeVal::Int(0)),
            ),
            "is_comptime" => {
                let b = self.in_comptime_eval || self.current_fn_name == "<top-level>";
                ExprOut::simple(SirExpr::Bool(b), Type::Bool, Some(ComptimeVal::Bool(b)))
            }
            "file" => {
                let s = "<source.gld>".to_string();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "line" => {
                let (ln, _) = self.lexer.line_col(span.start);
                ExprOut::simple(
                    SirExpr::Int(ln),
                    Type::Int(Interval::exact(ln)),
                    Some(ComptimeVal::Int(ln)),
                )
            }
            "column" => {
                let (_, col) = self.lexer.line_col(span.start);
                ExprOut::simple(
                    SirExpr::Int(col),
                    Type::Int(Interval::exact(col)),
                    Some(ComptimeVal::Int(col)),
                )
            }
            "fn_name" => {
                let s = self.current_fn_name.clone();
                let id = self.intern_string(s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(s)))
            }
            "align_of" => {
                let ty = if self.peek_starts_builtin_type()? {
                    self.parse_type()?
                } else {
                    self.parse_expr()?.ty
                };
                let elem_sz = match &ty {
                    Type::Array(inner, _) => inner.byte_size(&self.structs),
                    _ => ty.byte_size(&self.structs),
                };
                let al = match elem_sz {
                    0 | 1 => 1i64,
                    2 => 2,
                    3 | 4 => 4,
                    _ => 8,
                };
                ExprOut::simple(
                    SirExpr::Int(al),
                    Type::Int(Interval::exact(al)),
                    Some(ComptimeVal::Int(al)),
                )
            }
            "has_fn" => {
                let e = self.parse_expr()?;
                let Some(ComptimeVal::Str(fn_q)) = e.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@has_fn` expects a string literal",
                        span,
                        "expected string literal",
                    ));
                };
                self.materialize_prior_dsl_helpers(&fn_q)?;
                if fn_q.starts_with("__fut") || fn_q.starts_with("__autofut_") { self.materialize_prior_futamura_users()?; }
                let has = self.deferred_decl_context.as_ref().map_or_else(
                    || self.fn_sigs.contains_key(&fn_q),
                    |ctx| ctx.functions.contains(&fn_q)
                        || (self.materialization_fn_start.as_ref().is_some_and(|start| !start.contains(&fn_q))
                            && self.fn_sigs.contains_key(&fn_q)))
                    || StdFn::resolve(None, &fn_q).is_some();
                ExprOut::simple(SirExpr::Bool(has), Type::Bool, Some(ComptimeVal::Bool(has)))
            }
            "has_const" => {
                let e = self.parse_expr()?;
                let Some(ComptimeVal::Str(cq)) = e.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@has_const` expects a string literal",
                        span,
                        "expected string literal",
                    ));
                };
                let has = self.deferred_decl_context.as_ref().map_or_else(
                    || self.consts.contains_key(&cq), |ctx| ctx.constants.contains_key(&cq));
                ExprOut::simple(SirExpr::Bool(has), Type::Bool, Some(ComptimeVal::Bool(has)))
            }
            "has_type" => {
                let e = self.parse_expr()?;
                let Some(ComptimeVal::Str(tq)) = e.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@has_type` expects a string literal",
                        span,
                        "expected string literal",
                    ));
                };
                let has = self.deferred_decl_context.as_ref().map_or_else(
                    || self.structs.iter().any(|s| s.name == tq) || self.enums.iter().any(|en| en.name == tq),
                    |ctx| ctx.types.contains(&tq))
                    || crate::std_catalog::find_module_defining_type(&tq).is_some()
                    || matches!(Type::parse_zig_width_type(&tq), Ok(Some(_)))
                    || matches!(
                        tq.as_str(),
                        "int" | "float" | "bool" | "str" | "void" | "OwnedBuf" | "i64x4" | "f64x4"
                    );
                ExprOut::simple(SirExpr::Bool(has), Type::Bool, Some(ComptimeVal::Bool(has)))
            }
            "option_or" => {
                let ke = self.parse_expr()?;
                let Some(ComptimeVal::Str(opt_key)) = ke.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@option_or` first argument must be an option name string literal",
                        span,
                        "expected string literal",
                    ));
                };
                self.expect(&TokenKind::Comma, "`,`")?;
                let def = self.parse_expr()?;
                let constants = self.deferred_decl_context.as_ref().map_or(&self.consts, |ctx| &ctx.constants);
                if let Some(cv) = constants.get(&opt_key)
                    .or_else(|| constants.get(&format!("OPT_{opt_key}")))
                    .cloned()
                {
                    let sir = self.comptime_val_to_sir(&cv);
                    ExprOut::simple(sir, cv.to_type(), Some(cv))
                } else {
                    def
                }
            }
            "interval_lo" => {
                let e = self.parse_expr()?;
                let lo = e.ty.interval().lo.clamp(Interval::MIN_I64, Interval::MAX_I64) as i64;
                ExprOut::simple(
                    SirExpr::Int(lo),
                    Type::Int(Interval::exact(lo)),
                    Some(ComptimeVal::Int(lo)),
                )
            }
            "interval_hi" => {
                let e = self.parse_expr()?;
                let hi = e.ty.interval().hi.clamp(Interval::MIN_I64, Interval::MAX_I64) as i64;
                ExprOut::simple(
                    SirExpr::Int(hi),
                    Type::Int(Interval::exact(hi)),
                    Some(ComptimeVal::Int(hi)),
                )
            }
            "compile_error" => {
                let me = self.parse_expr()?;
                let msg = match me.comptime {
                    Some(ComptimeVal::Str(s)) => s,
                    _ => "compile error triggered by `@compile_error`".to_string(),
                };
                return Err(Diagnostic::error(
                    "E0405",
                    format!("`@compile_error`: {msg}"),
                    span,
                    "explicit user compile-time error",
                ));
            }
            "unreachable" => ExprOut::simple(
                SirExpr::StdCall {
                    func: StdFn::Exit,
                    args: vec![SirExpr::Int(101)],
                },
                Type::Void,
                None,
            ),
            "likely" | "unlikely" => {
                let cond = self.parse_expr()?;
                if !matches!(cond.ty, Type::Bool) {
                    return Err(Diagnostic::error(
                        "E0100",
                        format!("`@{name}` expects `bool`"),
                        span,
                        "expected `bool`",
                    ));
                }
                cond
            }
            "black_box" => {
                let inner = self.parse_expr()?;
                let ty = inner.ty.clone();
                ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::BlackBox,
                        args: vec![inner.sir],
                    },
                    ty,
                    None,
                )
            }
            "splat" => {
                let len_e = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let val_e = self.parse_expr()?;
                let Some(ComptimeVal::Int(n)) = len_e.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@splat` length must be a compile-time integer",
                        span,
                        "expected constant length",
                    ));
                };
                if !(1..=65536).contains(&n) {
                    return Err(Diagnostic::error(
                        "E0401",
                        "`@splat` length must be in `1..65536`",
                        span,
                        "invalid splat length",
                    ));
                }
                let arr_ty = Type::Array(Box::new(val_e.ty.clone()), n as usize);
                let slot = self.alloc_local("__splat_arr".into(), arr_ty.clone());
                let ct = val_e
                    .comptime
                    .as_ref()
                    .map(|cv| ComptimeVal::Array(vec![cv.clone(); n as usize]));
                ExprOut::simple(
                    SirExpr::ArrayRepeat {
                        slot,
                        val: Box::new(val_e.sir),
                        len: n as usize,
                    },
                    arr_ty,
                    ct,
                )
            }
            "embed_str" => {
                let pe = self.parse_expr()?;
                let Some(ComptimeVal::Str(rel_path)) = pe.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@embed_str` path must be a compile-time string",
                        span,
                        "expected string literal",
                    ));
                };
                if rel_path.contains("..") || rel_path.starts_with('/') {
                    return Err(Diagnostic::error(
                        "E0405",
                        "`@embed_str` requires a safe workspace-relative path (no `..` or leading `/`)",
                        span,
                        "forbidden path traversal",
                    ));
                }
                let data = std::fs::read_to_string(&rel_path).map_err(|err| {
                    Diagnostic::error(
                        "E0405",
                        format!("`@embed_str` failed to read `{rel_path}`: {err}"),
                        span,
                        "file read failed",
                    )
                })?;
                let id = self.intern_string(data.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(data)))
            }
            "comptime_hash" => {
                let se = self.parse_expr()?;
                let Some(ComptimeVal::Str(s)) = se.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@comptime_hash` requires a compile-time string",
                        span,
                        "expected compile-time `str`",
                    ));
                };
                let mut h: u64 = 0xcbf29ce484222325;
                for &b in s.as_bytes() {
                    h ^= u64::from(b);
                    h = h.wrapping_mul(0x100000001b3);
                }
                let hi = h as i64;
                ExprOut::simple(
                    SirExpr::Int(hi),
                    Type::Int(Interval::exact(hi)),
                    Some(ComptimeVal::Int(hi)),
                )
            }
            "comptime_wyhash" => {
                let se = self.parse_expr()?;
                let seed = if self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    match self.parse_expr()?.comptime {
                        Some(ComptimeVal::Int(v)) => v as u64,
                        _ => 0,
                    }
                } else {
                    0
                };
                let Some(ComptimeVal::Str(s)) = se.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@comptime_wyhash` requires a compile-time string",
                        span,
                        "expected compile-time `str`",
                    ));
                };
                let hv = Self::wyhash64_bytes(s.as_bytes(), seed);
                ExprOut::simple(
                    SirExpr::Int(hv),
                    Type::Int(Interval::exact(hv)),
                    Some(ComptimeVal::Int(hv)),
                )
            }
            "comptime_crc32" => {
                let se = self.parse_expr()?;
                let Some(ComptimeVal::Str(s)) = se.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@comptime_crc32` requires a compile-time string",
                        span,
                        "expected compile-time `str`",
                    ));
                };
                let mut crc: u32 = 0xFFFF_FFFF;
                for &b in s.as_bytes() {
                    crc ^= u32::from(b);
                    for _ in 0..8 {
                        let mask = (crc & 1).wrapping_neg();
                        crc = (crc >> 1) ^ (0x82F6_3B78 & mask);
                    }
                }
                let v = i64::from(!crc);
                ExprOut::simple(
                    SirExpr::Int(v),
                    Type::Int(Interval::exact(v)),
                    Some(ComptimeVal::Int(v)),
                )
            }
            "comptime_sha256_u64" => {
                let se = self.parse_expr()?;
                let Some(ComptimeVal::Str(s)) = se.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@comptime_sha256_u64` requires a compile-time string",
                        span,
                        "expected compile-time `str`",
                    ));
                };
                let v = Self::sha256_u64_bytes(s.as_bytes());
                ExprOut::simple(
                    SirExpr::Int(v),
                    Type::Int(Interval::exact(v)),
                    Some(ComptimeVal::Int(v)),
                )
            }
            "comptime_hex" => {
                let se = self.parse_expr()?;
                let Some(ComptimeVal::Str(s)) = se.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@comptime_hex` requires a compile-time string",
                        span,
                        "expected hex string literal",
                    ));
                };
                let trimmed = s.trim();
                let body = trimmed
                    .strip_prefix("0x")
                    .or_else(|| trimmed.strip_prefix("0X"))
                    .unwrap_or(trimmed);
                let mut acc: u64 = 0;
                for &b in body.as_bytes() {
                    if b == b'_' {
                        continue;
                    }
                    let nib = match b {
                        b'0'..=b'9' => b - b'0',
                        b'a'..=b'f' => b - b'a' + 10,
                        b'A'..=b'F' => b - b'A' + 10,
                        _ => {
                            return Err(Diagnostic::error(
                                "E0402",
                                format!("invalid hex digit in `@comptime_hex(\"{s}\")`"),
                                span,
                                "invalid hex digit",
                            ));
                        }
                    };
                    acc = (acc << 4) | u64::from(nib);
                }
                let v = acc as i64;
                ExprOut::simple(
                    SirExpr::Int(v),
                    Type::Int(Interval::exact(v)),
                    Some(ComptimeVal::Int(v)),
                )
            }
            "comptime_concat" => {
                let mut out_s = String::new();
                if self.lexer.peek()?.kind != TokenKind::RParen {
                    loop {
                        let a = self.parse_expr()?;
                        match a.comptime {
                            Some(ComptimeVal::Str(s)) => out_s.push_str(&s),
                            Some(ComptimeVal::Int(i)) => out_s.push_str(&i.to_string()),
                            Some(ComptimeVal::Bool(b)) => {
                                out_s.push_str(if b { "true" } else { "false" })
                            }
                            Some(ComptimeVal::FloatBits(fb)) => {
                                out_s.push_str(&format!("{}", f64::from_bits(fb)))
                            }
                            _ => {
                                return Err(Diagnostic::error(
                                    "E0402",
                                    "all arguments to `@comptime_concat` must be compile-time constants",
                                    span,
                                    "not a compile-time constant",
                                ));
                            }
                        }
                        if self.lexer.peek()?.kind == TokenKind::Comma {
                            self.lexer.next_token()?;
                        } else {
                            break;
                        }
                    }
                }
                let id = self.intern_string(out_s.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(out_s)))
            }
            "comptime_upper" | "comptime_lower" | "comptime_trim" => {
                let se = self.parse_expr()?;
                let Some(ComptimeVal::Str(s)) = se.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        format!("`@{name}` requires a compile-time string"),
                        span,
                        "expected compile-time `str`",
                    ));
                };
                let res = match name {
                    "comptime_upper" => s.to_ascii_uppercase(),
                    "comptime_lower" => s.to_ascii_lowercase(),
                    _ => s.trim().to_string(),
                };
                let id = self.intern_string(res.clone());
                ExprOut::simple(SirExpr::StrId(id), Type::Str, Some(ComptimeVal::Str(res)))
            }
            "semver_pack" => {
                let maj = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let min_e = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let pat = self.parse_expr()?;
                let (
                    Some(ComptimeVal::Int(ma)),
                    Some(ComptimeVal::Int(mi)),
                    Some(ComptimeVal::Int(pa)),
                ) = (maj.comptime, min_e.comptime, pat.comptime)
                else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@semver_pack` arguments must be compile-time integers",
                        span,
                        "expected constants",
                    ));
                };
                let packed = ((ma & 0xFFFFF) << 40) | ((mi & 0xFFFFF) << 20) | (pa & 0xFFFFF);
                ExprOut::simple(
                    SirExpr::Int(packed),
                    Type::Int(Interval::exact(packed)),
                    Some(ComptimeVal::Int(packed)),
                )
            }
            "static_str_map" => {
                // `@static_str_map(query, "k0", v0, "k1", v1, ..., fallback)`
                // Evaluates at `comptime` if `query` is constant, OR compiles to zero-alloc 64-bit hash dispatch!
                let query = self.parse_expr()?;
                let mut pairs: Vec<(String, i64, ExprOut)> = Vec::new();
                loop {
                    self.expect(&TokenKind::Comma, "`,`")?;
                    let item = self.parse_expr()?;
                    if self.lexer.peek()?.kind == TokenKind::RParen {
                        // `item` is `fallback`!
                        if let Some(ComptimeVal::Str(ref qstr)) = query.comptime {
                            for (k, _, vexpr) in pairs {
                                if k == *qstr {
                                    return {
                                        self.expect(&TokenKind::RParen, "`)`")?;
                                        self.report.comptime_folds += 1;
                                        Ok(vexpr)
                                    };
                                }
                            }
                            self.expect(&TokenKind::RParen, "`)`")?;
                            self.report.comptime_folds += 1;
                            return Ok(item);
                        }
                        // Runtime zero-allocation FNV-1a hash chain!
                        let q_hash = SirExpr::StdCall {
                            func: StdFn::StrHash64,
                            args: vec![query.sir],
                        };
                        let ty = item.ty.clone();
                        let mut acc_sir = item.sir;
                        for (_, kh, vexpr) in pairs.into_iter().rev() {
                            acc_sir = SirExpr::Select {
                                cond: Box::new(SirExpr::Binary {
                                    op: BinOp::Eq,
                                    lhs: Box::new(q_hash.clone()),
                                    rhs: Box::new(SirExpr::Int(kh)),
                                    lhs_iv: Interval::full_i64(),
                                    rhs_iv: Interval::exact(kh),
                                }),
                                then_val: Box::new(vexpr.sir),
                                else_val: Box::new(acc_sir),
                            };
                        }
                        self.expect(&TokenKind::RParen, "`)`")?;
                        self.report.comptime_folds += 1;
                        return Ok(ExprOut::simple(acc_sir, ty, None));
                    }
                    let Some(ComptimeVal::Str(kstr)) = item.comptime else {
                        return Err(Diagnostic::error(
                            "E0402",
                            "keys in `@static_str_map` must be compile-time strings",
                            span,
                            "expected string literal key",
                        ));
                    };
                    let mut h: u64 = 0xcbf29ce484222325;
                    for &b in kstr.as_bytes() {
                        h ^= u64::from(b);
                        h = h.wrapping_mul(0x100000001b3);
                    }
                    self.expect(&TokenKind::Comma, "`,`")?;
                    let val_expr = self.parse_expr()?;
                    pairs.push((kstr, h as i64, val_expr));
                }
            }
            "comptime_eval" => {
                let prev_ct = std::mem::replace(&mut self.in_comptime_eval, true);
                let e_res = self.parse_expr();
                self.in_comptime_eval = prev_ct;
                let e = e_res?;
                let Some(cv) = e.comptime.clone() else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@comptime_eval(...)` argument cannot be evaluated at compile time",
                        span,
                        "expression depends on runtime state",
                    ));
                };
                let sir = self.comptime_val_to_sir(&cv);
                ExprOut::simple(sir, cv.to_type(), Some(cv))
            }
            "comptime_assert" => {
                let cond = self.parse_expr()?;
                let msg = if self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    match self.parse_expr()?.comptime {
                        Some(ComptimeVal::Str(s)) => s,
                        _ => "compile-time assertion failed".to_string(),
                    }
                } else {
                    "compile-time assertion failed".to_string()
                };
                match cond.comptime {
                    Some(ComptimeVal::Bool(true)) => {}
                    Some(ComptimeVal::Bool(false)) => {
                        return Err(Diagnostic::error(
                            "E0404",
                            format!("`@comptime_assert` failed: {msg}"),
                            span,
                            "assertion evaluated to `false` at compile time",
                        )
                        .with_fix("fix the constant expression or type invariant checked by `@comptime_assert`"));
                    }
                    _ => {
                        return Err(Diagnostic::error(
                            "E0402",
                            "`@comptime_assert` condition is not known at compile time",
                            span,
                            "not a compile-time `bool`",
                        ));
                    }
                }
                ExprOut::simple(SirExpr::Int(0), Type::Void, Some(ComptimeVal::Void))
            }
            "bake_table" => {
                // `@bake_table(N, fn_name)` -> evaluates `fn_name(0)..fn_name(N-1)` at compile time!
                let len_e = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let (fn_name, fn_span) = self.expect_ident("generator function")?;
                let Some(ComptimeVal::Int(n)) = len_e.comptime else {
                    return Err(Diagnostic::error(
                        "E0402",
                        "`@bake_table` length must be a compile-time integer",
                        span,
                        "expected constant length",
                    ));
                };
                if !(1..=4096).contains(&n) {
                    return Err(Diagnostic::error(
                        "E0401",
                        "`@bake_table` length must be in `1..4096`",
                        span,
                        "invalid table length",
                    ));
                }
                let mut vals = Vec::with_capacity(n as usize);
                let mut elems_sir = Vec::with_capacity(n as usize);
                let mut lo = i128::MAX;
                let mut hi = i128::MIN;
                for i in 0..n {
                    let args = [ComptimeVal::Int(i)];
                    let v = match self.eval_named_fn_comptime(&fn_name, &args, fn_span) {
                        Ok(value) => value,
                        Err(_) if self.deferred_scalar_functions.contains_key(&fn_name) => {
                            self.materialize_scalar_function(&fn_name)?;
                            self.eval_named_fn_comptime(&fn_name, &args, fn_span)?
                        }
                        Err(error) => return Err(error),
                    };
                    let ComptimeVal::Int(iv) = v else {
                        return Err(Diagnostic::error(
                            "E0402",
                            format!("`@bake_table` function `{fn_name}` must return `int`"),
                            fn_span,
                            "expected `int` return",
                        ));
                    };
                    lo = lo.min(iv as i128);
                    hi = hi.max(iv as i128);
                    vals.push(ComptimeVal::Int(iv));
                    elems_sir.push(SirExpr::Int(iv));
                }
                let arr_ty = Type::Array(
                    Box::new(Type::Int(Interval::range(lo, hi))),
                    n as usize,
                );
                let slot = self.alloc_local("__baked_tbl".into(), arr_ty.clone());
                self.report.comptime_folds += n as usize;
                ExprOut::simple(
                    SirExpr::ArrayLit {
                        slot,
                        elems: elems_sir,
                    },
                    arr_ty,
                    Some(ComptimeVal::Array(vals)),
                )
            }
            "max_stack_bytes" => {
                let tok = self.lexer.next_token()?;
                let fn_name = match tok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0510",
                            "`@max_stack_bytes(...)` expects a function name identifier or string literal",
                            tok.span,
                            "expected function name",
                        ));
                    }
                };
                // This intrinsic inspects SIR directly, bypassing normal call
                // resolution; materialize the target and its transitive calls.
                self.materialize_scalar_function(&fn_name)?;
                let bytes = hw_safety::compute_max_stack_bytes(
                    &self.funcs,
                    &fn_name,
                    self.target,
                    span.merge(tok.span),
                )?;
                let iv = bytes as i64;
                ExprOut::simple(
                    SirExpr::Int(iv),
                    Type::Int(Interval::exact(iv)),
                    Some(ComptimeVal::Int(iv)),
                )
            }
            "is_irq_safe" => {
                let tok = self.lexer.next_token()?;
                let fn_name = match tok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0509",
                            "`@is_irq_safe(...)` expects a function name identifier or string literal",
                            tok.span,
                            "expected function name",
                        ));
                    }
                };
                let b = self.irq_safe_fns.contains(&fn_name)
                    || self.fn_sigs.get(&fn_name).is_some_and(|s| s.is_irq_safe);
                ExprOut::simple(
                    SirExpr::Bool(b),
                    Type::Bool,
                    Some(ComptimeVal::Bool(b)),
                )
            }
            "futamura_2" => {
                let (interp_name, ispan) = self.expect_ident("interpreter function")?;
                let explicit_n = if self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    let ne = self.parse_expr()?;
                    let Some(ComptimeVal::Int(n)) = ne.comptime else {
                        return Err(Diagnostic::error(
                            "E0405",
                            "`@futamura_2` static parameter count must be a compile-time integer",
                            ispan,
                            "expected constant count",
                        )
                        .with_fix("pass an integer literal such as `1`"));
                    };
                    Some(n.max(1) as usize)
                } else {
                    None
                };
                let orig_sig = self.fn_sigs.get(&interp_name).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "E0013",
                        format!("unknown interpreter function `{interp_name}`"),
                        ispan,
                        "function not found",
                    )
                    .with_fix(format!("define `fn {interp_name}(...)` before `@futamura_2({interp_name})`"))
                })?;
                let decl_ct = orig_sig.comptime_params.iter().filter(|&&c| c).count();
                let n_stat = explicit_n.unwrap_or_else(|| if decl_ct > 0 { decl_ct } else { 1 });
                let (interp_func, _, static_mask) =
                    self.resolve_interp_and_mask(&interp_name, n_stat, ispan)?;
                let gen_ext = crate::futamura::futamura_project_2(
                    &interp_func,
                    &static_mask,
                    &mut self.report,
                );
                let key = format!("{}#{}", gen_ext.compiler_name, self.futamura_compilers.len());
                self.futamura_compilers.insert(key.clone(), gen_ext);
                let sid = self.intern_string(key.clone());
                ExprOut::simple(SirExpr::StrId(sid), Type::Str, Some(ComptimeVal::Str(key)))
            }
            "futamura_3" => {
                let cogen = crate::futamura::CogenEngine::new();
                self.report.futamura_3rd_cogens += 1;
                let key = format!("__fut3_cogen_{}", self.futamura_cogens.len());
                self.futamura_cogens.insert(key.clone(), cogen);
                let sid = self.intern_string(key.clone());
                ExprOut::simple(SirExpr::StrId(sid), Type::Str, Some(ComptimeVal::Str(key)))
            }
            "cogen_compiler" => {
                let cogen_expr = self.parse_expr()?;
                let Some(ComptimeVal::Str(cogen_key)) = cogen_expr.comptime else {
                    return Err(Diagnostic::error(
                        "E0406",
                        "`@cogen_compiler` first argument must be a `@futamura_3()` cogen handle",
                        span,
                        "expected `CogenEngine` handle",
                    )
                    .with_fix("declare `comptime cogen = @futamura_3()` first"));
                };
                self.expect(&TokenKind::Comma, "`,`")?;
                let (interp_name, ispan) = self.expect_ident("interpreter function")?;
                let orig_sig = self.fn_sigs.get(&interp_name).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "E0013",
                        format!("unknown interpreter function `{interp_name}`"),
                        ispan,
                        "function not found",
                    )
                    .with_fix(format!("define `fn {interp_name}(...)` first"))
                })?;
                let decl_ct = orig_sig.comptime_params.iter().filter(|&&c| c).count();
                let n_stat = if decl_ct > 0 { decl_ct } else { 1 };
                let (interp_func, _, static_mask) =
                    self.resolve_interp_and_mask(&interp_name, n_stat, ispan)?;
                let mut cogen = self
                    .futamura_cogens
                    .get(&cogen_key)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0406",
                            format!("unknown 3rd-Projection cogen handle `{cogen_key}`"),
                            span,
                            "cogen handle not found",
                        )
                        .with_fix("declare `comptime cogen = @futamura_3()` first")
                    })?;
                let gen_ext =
                    cogen.generate_compiler(&interp_func, &static_mask, &mut self.report);
                self.futamura_cogens.insert(cogen_key, cogen);
                let key = format!("{}#cogen{}", gen_ext.compiler_name, self.futamura_compilers.len());
                self.futamura_compilers.insert(key.clone(), gen_ext);
                let sid = self.intern_string(key.clone());
                ExprOut::simple(SirExpr::StrId(sid), Type::Str, Some(ComptimeVal::Str(key)))
            }
            "futamura_1" | "specialize" => {
                let (interp_name, ispan) = self.expect_ident("interpreter function")?;
                let orig_sig = self.fn_sigs.get(&interp_name).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "E0013",
                        format!("unknown function `{interp_name}` in `@{name}`"),
                        ispan,
                        "function not found",
                    )
                    .with_fix(format!("define `fn {interp_name}(...)` before calling `@{name}`"))
                })?;
                let mut supplied = Vec::new();
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::RParen {
                        break;
                    }
                    supplied.push(self.parse_expr()?);
                }
                if supplied.len() != orig_sig.params.len() {
                    return Err(Diagnostic::error(
                        "E0104",
                        format!(
                            "`@{name}({interp_name}, ...)` expects {} argument(s) matching `{interp_name}`, got {}",
                            orig_sig.params.len(),
                            supplied.len()
                        ),
                        span.merge(ispan),
                        "argument count mismatch",
                    )
                    .with_fix(format!(
                        "for standalone function generation without dynamic args, write `comptime fn target = @futamura_1({interp_name}, &PROG)`"
                    )));
                }
                let decl_ct = orig_sig.comptime_params.iter().filter(|&&c| c).count();
                let static_mask: Vec<bool> = if decl_ct > 0 {
                    orig_sig.comptime_params.clone()
                } else {
                    (0..orig_sig.params.len()).map(|i| i == 0).collect()
                };
                let mut static_vals = Vec::new();
                let mut dyn_sir_args = Vec::new();
                for (i, arg) in supplied.into_iter().enumerate() {
                    let (pname, pty) = &orig_sig.params[i];
                    self.verify_type_compat(pty, &arg.ty, span, pname)?;
                    if static_mask[i] {
                        static_vals.push(Self::extract_static_val_or_err(
                            &arg,
                            span,
                            &interp_name,
                        )?);
                    } else {
                        dyn_sir_args.push(arg.sir);
                    }
                }
                let target_fn = self.get_or_create_futamura_1_target(
                    &interp_name,
                    &static_mask,
                    &static_vals,
                    span.merge(ispan),
                )?;
                if !orig_sig.is_pure {
                    self.check_effect_allowed(&target_fn, span)?;
                }
                ExprOut::simple(
                    SirExpr::Call {
                        func_name: target_fn,
                        args: dyn_sir_args,
                    },
                    orig_sig.ret_ty,
                    None,
                )
            }
            "futamura_compile" => {
                let comp_expr = self.parse_expr()?;
                let Some(ComptimeVal::Str(comp_key)) = comp_expr.comptime else {
                    return Err(Diagnostic::error(
                        "E0405",
                        "`@futamura_compile` first argument must be a `@futamura_2` compiler handle",
                        span,
                        "expected `GeneratingExtension` compiler handle",
                    )
                    .with_fix("declare `comptime my_compiler = @futamura_2(interp_fn)` first"));
                };
                let gen_ext = self
                    .futamura_compilers
                    .get(&comp_key)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0405",
                            format!("unknown Futamura compiler `{comp_key}`"),
                            span,
                            "compiler not found",
                        )
                        .with_fix("declare `comptime my_compiler = @futamura_2(interp_fn)`")
                    })?;
                let orig_sig = self
                    .fn_sigs
                    .get(&gen_ext.interp_func.name)
                    .cloned()
                    .unwrap();
                let mut supplied = Vec::new();
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::RParen {
                        break;
                    }
                    supplied.push(self.parse_expr()?);
                }
                if supplied.len() != orig_sig.params.len() {
                    return Err(Diagnostic::error(
                        "E0104",
                        format!(
                            "`@futamura_compile` expects {} total (static + dynamic) argument(s) for `{}`, got {}",
                            orig_sig.params.len(),
                            orig_sig.name,
                            supplied.len()
                        ),
                        span,
                        "argument count mismatch",
                    )
                    .with_fix("use `comptime fn target = @futamura_compile(compiler, &PROG)` to generate a reusable function"));
                }
                let static_mask: Vec<bool> = (0..orig_sig.params.len())
                    .map(|i| gen_ext.bta.static_param_indices.contains(&i))
                    .collect();
                let mut static_vals = Vec::new();
                let mut dyn_sir_args = Vec::new();
                for (i, arg) in supplied.into_iter().enumerate() {
                    let (pname, pty) = &orig_sig.params[i];
                    self.verify_type_compat(pty, &arg.ty, span, pname)?;
                    if static_mask[i] {
                        static_vals.push(Self::extract_static_val_or_err(
                            &arg,
                            span,
                            &orig_sig.name,
                        )?);
                    } else {
                        dyn_sir_args.push(arg.sir);
                    }
                }
                let hash = crate::futamura::StaticVal::fnv1a_hash_slice(&static_vals);
                let target_fn = format!("__fut2_{}_{hash:016x}", orig_sig.name);
                if !self.fn_sigs.contains_key(&target_fn) {
                    let tf = gen_ext.compile_program(
                        target_fn.clone(),
                        &static_vals,
                        &mut self.strings,
                        &mut self.report,
                    );
                    self.register_futamura_target(tf, &orig_sig, &static_mask);
                }
                ExprOut::simple(
                    SirExpr::Call {
                        func_name: target_fn,
                        args: dyn_sir_args,
                    },
                    orig_sig.ret_ty,
                    None,
                )
            }
            "cogen_compile" => {
                let cogen_expr = self.parse_expr()?;
                let Some(ComptimeVal::Str(cogen_key)) = cogen_expr.comptime else {
                    return Err(Diagnostic::error(
                        "E0406",
                        "`@cogen_compile` first argument must be a `@futamura_3()` cogen handle",
                        span,
                        "expected `CogenEngine` handle",
                    )
                    .with_fix("declare `comptime cogen = @futamura_3()` first"));
                };
                self.expect(&TokenKind::Comma, "`,`")?;
                let (interp_name, ispan) = self.expect_ident("interpreter function")?;
                let orig_sig = self.fn_sigs.get(&interp_name).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "E0013",
                        format!("unknown interpreter `{interp_name}`"),
                        ispan,
                        "function not found",
                    )
                    .with_fix(format!("define `fn {interp_name}(...)` first"))
                })?;
                let mut supplied = Vec::new();
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::RParen {
                        break;
                    }
                    supplied.push(self.parse_expr()?);
                }
                let decl_ct = orig_sig.comptime_params.iter().filter(|&&c| c).count();
                let n_stat = if decl_ct > 0 { decl_ct } else { 1 };
                let (interp_func, _, static_mask) =
                    self.resolve_interp_and_mask(&interp_name, n_stat, ispan)?;
                let mut static_vals = Vec::new();
                let mut dyn_sir_args = Vec::new();
                for (i, arg) in supplied.into_iter().enumerate() {
                    let (pname, pty) = &orig_sig.params[i];
                    self.verify_type_compat(pty, &arg.ty, span, pname)?;
                    if static_mask[i] {
                        static_vals.push(Self::extract_static_val_or_err(
                            &arg,
                            span,
                            &interp_name,
                        )?);
                    } else {
                        dyn_sir_args.push(arg.sir);
                    }
                }
                let mut cogen = self
                    .futamura_cogens
                    .get(&cogen_key)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0406",
                            format!("unknown 3rd-Projection cogen handle `{cogen_key}`"),
                            span,
                            "cogen handle not found",
                        )
                        .with_fix("declare `comptime cogen = @futamura_3()` first")
                    })?;
                let gen_ext =
                    cogen.generate_compiler(&interp_func, &static_mask, &mut self.report);
                self.futamura_cogens.insert(cogen_key, cogen);
                let hash = crate::futamura::StaticVal::fnv1a_hash_slice(&static_vals);
                let target_fn = format!("__fut3_{interp_name}_{hash:016x}");
                if !self.fn_sigs.contains_key(&target_fn) {
                    let tf = gen_ext.compile_program(
                        target_fn.clone(),
                        &static_vals,
                        &mut self.strings,
                        &mut self.report,
                    );
                    self.register_futamura_target(tf, &orig_sig, &static_mask);
                }
                ExprOut::simple(
                    SirExpr::Call {
                        func_name: target_fn,
                        args: dyn_sir_args,
                    },
                    orig_sig.ret_ty,
                    None,
                )
            }
            "bta_state_vars" => {
                let tok = self.lexer.next_token()?;
                let fn_name = match tok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0404",
                            "`@bta_state_vars(...)` expects an interpreter function name",
                            tok.span,
                            "expected function name",
                        )
                        .with_fix("pass an interpreter function name such as `@bta_state_vars(run_vm)`"));
                    }
                };
                let orig_sig = self.fn_sigs.get(&fn_name).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        "E0013",
                        format!("unknown function `{fn_name}`"),
                        tok.span,
                        "function not found",
                    )
                    .with_fix(format!("define `fn {fn_name}(...)` first"))
                })?;
                let decl_ct = orig_sig.comptime_params.iter().filter(|&&c| c).count();
                let n_stat = if decl_ct > 0 { decl_ct } else { 1 };
                let (interp_func, _, static_mask) =
                    self.resolve_interp_and_mask(&fn_name, n_stat, tok.span)?;
                let bta = crate::futamura::compute_bta_division(&interp_func, &static_mask);
                let cnt = bta.state_slots.len() as i64;
                ExprOut::simple(
                    SirExpr::Int(cnt),
                    Type::Int(Interval::exact(cnt)),
                    Some(ComptimeVal::Int(cnt)),
                )
            }
            "futamura_opcodes" => {
                let tok = self.lexer.next_token()?;
                let ident_or_str = match tok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0405",
                            "`@futamura_opcodes(...)` expects a compiler handle or interpreter function name",
                            tok.span,
                            "expected identifier",
                        )
                        .with_fix("pass `@futamura_opcodes(my_compiler)` or `@futamura_opcodes(run_vm)`"));
                    }
                };
                let constants = self.deferred_decl_context.as_ref().map_or(&self.consts, |ctx| &ctx.constants);
                let cnt = if let Some(ComptimeVal::Str(ckey)) = constants.get(&ident_or_str) {
                    self.futamura_compilers
                        .get(ckey)
                        .map(|g| g.recognized_opcodes.len() as i64)
                        .unwrap_or(0)
                } else if let Some(g) = self.futamura_compilers.get(&ident_or_str) {
                    g.recognized_opcodes.len() as i64
                } else {
                    let orig_sig = self.fn_sigs.get(&ident_or_str).cloned().ok_or_else(|| {
                        Diagnostic::error(
                            "E0013",
                            format!("unknown compiler or function `{ident_or_str}`"),
                            tok.span,
                            "not found",
                        )
                        .with_fix("pass a compiler from `@futamura_2` or an interpreter function")
                    })?;
                    let decl_ct = orig_sig.comptime_params.iter().filter(|&&c| c).count();
                    let n_stat = if decl_ct > 0 { decl_ct } else { 1 };
                    let (interp_func, _, static_mask) =
                        self.resolve_interp_and_mask(&ident_or_str, n_stat, tok.span)?;
                    let mut dummy_rep = SuperoptReport::default();
                    let g = crate::futamura::futamura_project_2(
                        &interp_func,
                        &static_mask,
                        &mut dummy_rep,
                    );
                    g.recognized_opcodes.len() as i64
                };
                ExprOut::simple(
                    SirExpr::Int(cnt),
                    Type::Int(Interval::exact(cnt)),
                    Some(ComptimeVal::Int(cnt)),
                )
            }
            "is_futamura_specialized" => {
                let tok = self.lexer.next_token()?;
                let fn_name = match tok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0404",
                            "`@is_futamura_specialized(...)` expects a function name",
                            tok.span,
                            "expected function name",
                        )
                        .with_fix("pass a projected function name such as `@is_futamura_specialized(compiled_vm)`"));
                    }
                };
                let b = self
                    .fn_sigs
                    .get(&fn_name)
                    .is_some_and(|s| s.is_futamura_specialized);
                ExprOut::simple(SirExpr::Bool(b), Type::Bool, Some(ComptimeVal::Bool(b)))
            }
            _ => {
                if let Some(v10_out) = self.parse_v10_mega_intrinsic(name, span)? {
                    v10_out
                } else {
                    let user_names: Vec<String> = self.user_at_fns.keys().cloned().collect();
                    let mut cands: Vec<&str> = crate::std_catalog::ALL_COMPTIME_INTRINSICS
                        .iter()
                        .map(|(n, _)| *n)
                        .collect();
                    for u in &user_names {
                        cands.push(u.as_str());
                    }
                    let mut d = Diagnostic::error(
                        "E0012",
                        format!("unknown compile-time intrinsic `@{name}`"),
                        span,
                        "intrinsic not found",
                    );
                    if let Some(sug) = suggest_closest(name, cands) {
                        d = d.with_fix(format!("did you mean `@{sug}`?"));
                    } else {
                        d = d.with_fix(format!(
                            "declare a user `@fn {name}(...)` or run `golda std @intrinsics` to view all 180 built-ins"
                        ));
                    }
                    return Err(d);
                }
            }
        };
        self.expect(&TokenKind::RParen, "`)`")?;
        self.report.comptime_folds += 1;
        Ok(out)
    }

    fn peek_starts_builtin_type(&mut self) -> Result<bool, Diagnostic> {
        let kind = self.lexer.peek()?.kind.clone();
        match kind {
            TokenKind::TyInt
            | TokenKind::TyFloat
            | TokenKind::TyI64x4
            | TokenKind::TyF64x4
            | TokenKind::TyBool
            | TokenKind::TyStr
            | TokenKind::TyVoid
            | TokenKind::TyOwnedBuf
            | TokenKind::TyDmaBuf
            | TokenKind::TyDmaInFlight => Ok(true),
            TokenKind::Intrinsic(ref s)
                if matches!(
                    s.as_str(),
                    "IntFitting"
                        | "UnsignedInt"
                        | "SignedInt"
                        | "TypeOf"
                        | "ElemType"
                        | "FieldType"
                        | "SelectType"
                ) || matches!(self.user_at_fns.get(s), Some(UserAtFnDef::Template { is_expr: true, .. })) =>
            {
                Ok(true)
            }
            TokenKind::LBracket => {
                let cur = self.lexer.save_cursor();
                let _ = self.lexer.next_token();
                let inner_is_ty = self.peek_starts_builtin_type().unwrap_or(false);
                self.lexer.restore_cursor(cur);
                Ok(inner_is_ty)
            }
            TokenKind::Amp => {
                let cur = self.lexer.save_cursor();
                let _ = self.lexer.next_token();
                if matches!(self.lexer.peek(), Ok(t) if t.kind == TokenKind::Mut) {
                    let _ = self.lexer.next_token();
                }
                let is_slice_ty = if matches!(self.lexer.peek(), Ok(t) if t.kind == TokenKind::LBracket)
                {
                    let _ = self.lexer.next_token();
                    self.peek_starts_builtin_type().unwrap_or(false)
                } else {
                    self.peek_starts_builtin_type().unwrap_or(false)
                };
                self.lexer.restore_cursor(cur);
                Ok(is_slice_ty)
            }
            TokenKind::Ident(ref name) if self.deferred_value_query_names.as_ref().is_some_and(|names| names.contains(name)) => Ok(false),
            TokenKind::Ident(ref name) if name == "std" => {
                let cur = self.lexer.save_cursor();
                let _ = self.lexer.next_token(); // `std`
                let mut last_seg = String::new();
                while matches!(self.lexer.peek(), Ok(t) if t.kind == TokenKind::Dot) {
                    let _ = self.lexer.next_token(); // `.`
                    if let Ok(step) = self.lexer.next_token() {
                        if let TokenKind::Ident(seg) = step.kind {
                            last_seg = seg;
                        } else {
                            last_seg.clear();
                            break;
                        }
                    }
                }
                self.lexer.restore_cursor(cur);
                Ok(!last_seg.is_empty()
                    && (self.structs.iter().any(|s| s.name == last_seg)
                        || self.enums.iter().any(|e| e.name == last_seg)
                        || crate::std_catalog::find_module_defining_type(&last_seg).is_some()))
            }
            TokenKind::Ident(ref name) => Ok(!self.scopes.iter().any(|b| b.name == *name)
                && (self.structs.iter().any(|s| s.name == *name)
                    || self.enums.iter().any(|e| e.name == *name)
                    || self.devices.iter().any(|d| d.name == *name)
                    || crate::std_catalog::find_module_defining_type(name).is_some()
                    || matches!(Type::parse_zig_width_type(name), Ok(Some(_))))),
            _ => Ok(false),
        }
    }

    fn resolve_std_member(
        &mut self,
        mod_or_fn: &str,
        fn_name: &str,
        mspan: Span,
        fspan: Span,
    ) -> Result<ExprOut, Diagnostic> {
        // 1. Zig `std.options.<NAME>` root-overridable compile-time options!
        if mod_or_fn == "options" && self.lexer.peek()?.kind != TokenKind::LParen {
            if let Some(cv) = self
                .consts
                .get(fn_name)
                .or_else(|| self.consts.get(&format!("OPT_{fn_name}")))
                .cloned()
            {
                let sir = self.comptime_val_to_sir(&cv);
                return Ok(ExprOut::simple(sir, cv.to_type(), Some(cv)));
            }
            let default_cv = match fn_name {
                "log_level" => ComptimeVal::Int(2),
                "enable_segfault_handler" => ComptimeVal::Bool(true),
                "page_size" => ComptimeVal::Int(4096),
                "stack_size" => ComptimeVal::Int(16 * 1024 * 1024),
                _ => ComptimeVal::Int(0),
            };
            let sir = self.comptime_val_to_sir(&default_cv);
            return Ok(ExprOut::simple(sir, default_cv.to_type(), Some(default_cv)));
        }

        // 2. Constants (`std.math.PI`, `std.elf.ELF_MAGIC_LE`, `std.http.OK`, etc.)
        if self.lexer.peek()?.kind != TokenKind::LParen {
            if let Some(cv) = self.consts.get(fn_name).cloned() {
                let sir = self.comptime_val_to_sir(&cv);
                return Ok(ExprOut::simple(sir, cv.to_type(), Some(cv)));
            }
            if let Some((spec, mangled_c)) =
                crate::std_catalog::catalog_mangled_const(mod_or_fn, fn_name)
            {
                self.ensure_std_module_loaded(spec)?;
                if let Some(cv) = self.consts.get(&mangled_c).cloned() {
                    let sir = self.comptime_val_to_sir(&cv);
                    return Ok(ExprOut::simple(sir, cv.to_type(), Some(cv)));
                }
            }
            // `std.<ns>.StructType::{ ... }` qualified struct constructor!
            self.ensure_std_type_loaded(fn_name)?;
            if let Some(sdef) = self.structs.iter().find(|s| s.name == fn_name).cloned() {
                if self.lexer.peek()?.kind == TokenKind::ColonColon {
                    self.lexer.next_token()?;
                    return self.parse_struct_lit_body(fn_name, &sdef, mspan.merge(fspan));
                }
            }
        }

        // 3. Built-in native `StdFn` (`std.math.gcd`, `std.str.slice`, `std.atomic.fetch_add`, ...)
        if let Some(std_fn) = StdFn::resolve(Some(mod_or_fn), fn_name) {
            return self.parse_std_call(std_fn, fspan);
        }

        // 4. Lazy Zero-Bloat Catalog Function (`std.sort.heapsort`, `std.leb.encode_uleb128`, ...)
        if let Some((spec, mangled_fn)) = crate::std_catalog::catalog_mangled_fn(mod_or_fn, fn_name)
        {
            self.ensure_std_module_loaded(spec)?;
            if let Some(sig) = self.fn_sigs.get(&mangled_fn).cloned() {
                return self.parse_user_fn_call(sig, fspan);
            }
        }

        let mut cands: Vec<&str> = StdFn::all_names().to_vec();
        if let Some(spec) = crate::std_catalog::find_module(mod_or_fn) {
            cands.extend_from_slice(spec.exported_fns);
            cands.extend_from_slice(spec.exported_consts);
        }
        let mut d = Diagnostic::error(
            "E0012",
            format!("unknown `std.{mod_or_fn}.{fn_name}` item"),
            mspan.merge(fspan),
            "not found in `std`",
        );
        if let Some(sug) = suggest_closest(fn_name, cands) {
            d = d.with_fix(format!("did you mean `std.{mod_or_fn}.{sug}`?"));
        }
        Err(d)
    }

    fn parse_ident_expr(&mut self, name: String, span: Span) -> Result<ExprOut, Diagnostic> {
        // Generated targets are visible to later source just like eager ones.
        if (name.starts_with("__fut") || name.starts_with("__autofut_")) && matches!(self.lexer.peek(), Ok(t) if t.kind == TokenKind::LParen) {
            self.materialize_prior_futamura_users()?;
        }
        // 1. `std.module.func(...)` or `std::module::func(...)`
        if name == "std"
            && matches!(
                self.lexer.peek()?.kind,
                TokenKind::Dot | TokenKind::ColonColon
            )
        {
            self.lexer.next_token()?;
            let mod_tok = self.lexer.next_token()?;
            let (mod_or_fn, mspan) = match mod_tok.kind {
                TokenKind::Ident(s) => (s, mod_tok.span),
                TokenKind::Test => ("test".to_string(), mod_tok.span),
                TokenKind::TyStr => ("str".to_string(), mod_tok.span),
                TokenKind::TyInt => ("int".to_string(), mod_tok.span),
                TokenKind::TyBool => ("bool".to_string(), mod_tok.span),
                other => {
                    return Err(Diagnostic::error(
                        "E0009",
                        format!(
                            "expected std module or function name, found `{}`",
                            Self::token_desc(&other)
                        ),
                        mod_tok.span,
                        "expected std module identifier",
                    ));
                }
            };
            if matches!(
                self.lexer.peek()?.kind,
                TokenKind::Dot | TokenKind::ColonColon
            ) {
                self.lexer.next_token()?;
                let (fn_name, fspan) = self.expect_ident("std item")?;
                return self.resolve_std_member(&mod_or_fn, &fn_name, mspan, fspan);
            } else {
                // `std.SemanticVersion::{ ... }` or `std.gcd(...)`
                self.ensure_std_type_loaded(&mod_or_fn)?;
                if let Some(sdef) = self.structs.iter().find(|s| s.name == mod_or_fn).cloned() {
                    if self.lexer.peek()?.kind == TokenKind::ColonColon {
                        self.lexer.next_token()?;
                        return self.parse_struct_lit_body(&mod_or_fn, &sdef, span.merge(mspan));
                    }
                }
                let std_fn = StdFn::resolve(None, &mod_or_fn).ok_or_else(|| {
                    Diagnostic::error(
                        "E0012",
                        format!("unknown `std.{mod_or_fn}` item"),
                        mspan,
                        "expected one of Golda's 67 `std` namespaces (`math`, `str`, `mem`, `sort`, `hash_map`, `array_list`, `bit_set`, `crypto`, `leb`, `tz`, `uri`, `http`, `elf`, `wasm`, `linalg`, `graph`, ...)",
                    )
                })?;
                return self.parse_std_call(std_fn, mspan);
            }
        }

        // 1b. Imported `std` namespace shorthand (`import std.sort;` -> `sort.heapsort(...)`)!
        if !self.scopes.iter().any(|b| b.name == name)
            && self.imported_std_namespaces.iter().any(|ns| ns == &name)
            && matches!(
                self.lexer.peek()?.kind,
                TokenKind::Dot | TokenKind::ColonColon
            )
        {
            self.lexer.next_token()?;
            let (fn_name, fspan) = self.expect_ident("imported std module item")?;
            return self.resolve_std_member(&name, &fn_name, span, fspan);
        }

        // 1c. Explicit generic turbofish `Name::[T1, T2](...)` / `Name::[T1]::Variant(...)` / `Name::[T1]::{ ... }`!
        if self.lexer.peek()?.kind == TokenKind::ColonColon {
            let saved_cursor = self.lexer.save_cursor();
            self.lexer.next_token()?; // consume `::`
            if self.lexer.peek()?.kind == TokenKind::LBracket {
                if let Some(gf) = self.generic_fns.get(&name).cloned() {
                    let gargs = self.parse_generic_args_for_params(&gf.params, &name, span)?;
                    let sig = self.instantiate_generic_fn(&name, gargs, span)?;
                    return self.parse_user_fn_call(sig, span);
                }
                let gparams_opt = self
                    .generic_structs
                    .get(&name)
                    .map(|g| g.params.clone())
                    .or_else(|| self.generic_enums.get(&name).map(|g| g.params.clone()));
                if let Some(gparams) = gparams_opt {
                    let gargs = self.parse_generic_args_for_params(&gparams, &name, span)?;
                    let inst_ty = self.instantiate_generic_type(&name, gargs, span)?;
                    self.expect(&TokenKind::ColonColon, "`::` after generic type arguments")?;
                    match inst_ty {
                        Type::Struct(inst_name) => {
                            if self.lexer.peek()?.kind == TokenKind::LBrace {
                                let sdef = self
                                    .structs
                                    .iter()
                                    .find(|s| s.name == inst_name)
                                    .cloned()
                                    .unwrap();
                                return self.parse_struct_lit_body(&inst_name, &sdef, span);
                            }
                            let (vname, vspan) =
                                self.expect_ident("ADT variant or associated function")?;
                            if let Some(adt) = self.adts.get(&inst_name).cloned() {
                                if adt.variants.iter().any(|v| v.name == vname) {
                                    return self.parse_adt_variant_ctor(
                                        &adt,
                                        &vname,
                                        span.merge(vspan),
                                    );
                                }
                            }
                            return self.parse_assoc_method_call(
                                Type::Struct(inst_name),
                                &vname,
                                span.merge(vspan),
                            );
                        }
                        Type::Enum(inst_name) => {
                            let (vname, vspan) =
                                self.expect_ident("enum variant or associated function")?;
                            let key = format!("{inst_name}::{vname}");
                            if let Some(ComptimeVal::Int(val)) = self.consts.get(&key).cloned() {
                                return Ok(ExprOut::simple(
                                    SirExpr::Int(val),
                                    Type::Enum(inst_name),
                                    Some(ComptimeVal::Int(val)),
                                ));
                            }
                            return self.parse_assoc_method_call(
                                Type::Enum(inst_name),
                                &vname,
                                span.merge(vspan),
                            );
                        }
                        _ => unreachable!(),
                    }
                }
            }
            self.lexer.restore_cursor(saved_cursor);
        }

        // 1d. Type parameter / `Self` / Zig bit-width associated call (`T::default()`, `Self::origin()`, `u8::default()`)!
        if self.lexer.peek()?.kind == TokenKind::ColonColon {
            let assoc_ty_opt = if let Some(bt) = self.type_param_env.get(&name).cloned() {
                if !matches!(bt, Type::Struct(_) | Type::Enum(_)) {
                    Some(bt)
                } else {
                    None
                }
            } else if name == "f32" {
                Some(Type::F32)
            } else if name == "f64" {
                Some(Type::float())
            } else if let Ok(Some(zt)) = Type::parse_zig_width_type(&name) {
                Some(zt)
            } else {
                None
            };
            if let Some(assoc_ty) = assoc_ty_opt {
                self.lexer.next_token()?;
                let (mname, mspan) = self.expect_ident("associated function")?;
                return self.parse_assoc_method_call(assoc_ty, &mname, span.merge(mspan));
            }
        }

        // 1e. Unquantified generic struct/enum associated call or variant (`Pair::new(1, "hi")`, `Option::Some("hi")`, `Result::Ok(x)`)!
        if self.lexer.peek()?.kind == TokenKind::ColonColon
            && !self.type_param_env.contains_key(&name)
        {
            if self.generic_structs.contains_key(&name) {
                self.lexer.next_token()?;
                let (mname, mspan) = self.expect_ident("associated function")?;
                return self.parse_generic_type_assoc_call(&name, &mname, span.merge(mspan));
            }
            if self.generic_enums.contains_key(&name) {
                let saved_cursor = self.lexer.save_cursor();
                self.lexer.next_token()?;
                let (vname, vspan) = self.expect_ident("variant or associated function")?;
                if (name == "Option" && matches!(vname.as_str(), "None" | "Some"))
                    || (name == "Result" && matches!(vname.as_str(), "Ok" | "Err"))
                {
                    // Delegate directly to prelude `None` / `Some` / `Ok` / `Err` HM-lite constructor!
                    return self.parse_prelude_opt_res_ctor(&vname, span.merge(vspan));
                }
                if self.lexer.peek()?.kind == TokenKind::LParen {
                    // Check if `vname` is an associated `impl` function on `name`!
                    let has_assoc_fn = self.impl_blocks.iter().any(|ib| {
                        matches!(&ib.target_pat, crate::adt_generics::TypePat::App { base, .. } if base == &name)
                            && ib.methods.iter().any(|m| m.name == vname)
                    });
                    if has_assoc_fn {
                        return self.parse_generic_type_assoc_call(
                            &name,
                            &vname,
                            span.merge(vspan),
                        );
                    }
                }
                // Check if `expected_ty_hint` (or `current_ret_ty`) already names an instantiation of `name`!
                let hint_inst = self
                    .expected_ty_hint
                    .clone()
                    .or_else(|| Some(self.current_ret_ty.clone()));
                if let Some(Type::Struct(sn)) = hint_inst {
                    if self
                        .generic_inst_origins
                        .get(&sn)
                        .is_some_and(|(b, _)| b == &name)
                    {
                        if let Some(adt) = self.adts.get(&sn).cloned() {
                            if adt.variants.iter().any(|v| v.name == vname) {
                                return self.parse_adt_variant_ctor(
                                    &adt,
                                    &vname,
                                    span.merge(vspan),
                                );
                            }
                        }
                    }
                }
                self.lexer.restore_cursor(saved_cursor);
            }
        }

        // Resolve type-parameter alias if `name` is bound in `type_param_env` (e.g. `T::{ ... }`, `Self::origin()`)
        let resolved_type_name = match self.type_param_env.get(&name) {
            Some(Type::Struct(s)) | Some(Type::Enum(s)) => s.clone(),
            _ => name.clone(),
        };

        // 2a. Tagged-Union ADT variant `AdtName::Variant(...)` or `AdtName::assoc_fn(...)`!
        if let Some(adt) = self.adts.get(&resolved_type_name).cloned() {
            if matches!(
                self.lexer.peek()?.kind,
                TokenKind::ColonColon | TokenKind::Dot
            ) {
                self.lexer.next_token()?;
                let (vname, vspan) = self.expect_ident("ADT variant or associated function")?;
                if adt.variants.iter().any(|v| v.name == vname) {
                    return self.parse_adt_variant_ctor(&adt, &vname, span.merge(vspan));
                }
                return self.parse_assoc_method_call(
                    Type::Struct(resolved_type_name),
                    &vname,
                    span.merge(vspan),
                );
            }
        }

        // 2b. Enum variant `EnumName::Variant` or associated `EnumName::assoc_fn(...)`!
        if self.enums.iter().any(|e| e.name == resolved_type_name)
            && matches!(
                self.lexer.peek()?.kind,
                TokenKind::ColonColon | TokenKind::Dot
            )
        {
            self.lexer.next_token()?;
            let (vname, vspan) = self.expect_ident("enum variant or associated function")?;
            let key = format!("{resolved_type_name}::{vname}");
            if let Some(ComptimeVal::Int(val)) = self.consts.get(&key).cloned() {
                return Ok(ExprOut::simple(
                    SirExpr::Int(val),
                    Type::Enum(resolved_type_name),
                    Some(ComptimeVal::Int(val)),
                ));
            }
            if self.lexer.peek()?.kind == TokenKind::LParen {
                return self.parse_assoc_method_call(
                    Type::Enum(resolved_type_name),
                    &vname,
                    span.merge(vspan),
                );
            }
            let edef = self
                .enums
                .iter()
                .find(|e| e.name == resolved_type_name)
                .unwrap();
            let cands: Vec<&str> = edef.variants.iter().map(|(n, _)| n.as_str()).collect();
            let mut d = Diagnostic::error(
                "E0012",
                format!("enum `{resolved_type_name}` has no variant `{vname}`"),
                vspan,
                "unknown variant",
            );
            if let Some(sug) = suggest_closest(&vname, cands) {
                d = d.with_fix(format!("did you mean `{resolved_type_name}::{sug}`?"));
            }
            return Err(d);
        }

        // 3. Strict LL(1) Struct literal `StructName::{ f1: e1, f2: e2 }` OR associated `StructName::assoc(...)`!
        if matches!(
            self.lexer.peek()?.kind,
            TokenKind::ColonColon | TokenKind::LBrace
        ) {
            self.ensure_std_type_loaded(&resolved_type_name)?;
        }
        if !self.adts.contains_key(&resolved_type_name) {
            if let Some(sdef) = self
                .structs
                .iter()
                .find(|s| s.name == resolved_type_name)
                .cloned()
            {
                if self.lexer.peek()?.kind == TokenKind::ColonColon {
                    self.lexer.next_token()?;
                    if self.lexer.peek()?.kind == TokenKind::LBrace {
                        return self.parse_struct_lit_body(&resolved_type_name, &sdef, span);
                    }
                    let (mname, mspan) = self.expect_ident("associated function")?;
                    return self.parse_assoc_method_call(
                        Type::Struct(resolved_type_name),
                        &mname,
                        span.merge(mspan),
                    );
                }
                if self.lexer.peek()?.kind == TokenKind::LBrace {
                    return Err(Diagnostic::error(
                        "E0015",
                        format!(
                            "bare `{name} {{ ... }}` is forbidden by Golda's strict LL(1) grammar"
                        ),
                        span,
                        "ambiguous `{` lookahead with `if`/`while` blocks",
                    )
                    .with_why(
                        "Golda enforces a pure 1-token lookahead LL(1) syntax with zero `FIRST/FOLLOW` conflicts on `{`.",
                    )
                    .with_fix(format!(
                        "write `new {name} {{ ... }}` or `{name}::{{ ... }}`"
                    )));
                }
            }
        }

        // 3b. Built-in `Option` / `Result` prelude constructors: `Some(x)`, `None`, `Ok(x)`, `Err(e)`!
        if !self.scopes.iter().any(|b| b.name == name)
            && !self.fn_sigs.contains_key(&name)
            && !self.generic_fns.contains_key(&name)
        {
            if (name == "None" && self.lexer.peek()?.kind != TokenKind::LParen)
                || (matches!(name.as_str(), "Some" | "Ok" | "Err")
                    && self.lexer.peek()?.kind == TokenKind::LParen)
            {
                return self.parse_prelude_opt_res_ctor(&name, span);
            }
        }

        // A deferred body may have bound this name to a prelude function
        // before a later ordinary/generic function was declared. Re-entering
        // a different deferred body replaces this snapshot for that body.
        if self.deferred_std_calls.as_ref().is_some_and(|calls| calls.contains(&name))
            && self.lexer.peek()?.kind == TokenKind::LParen {
            if let Some(std_fn) = StdFn::resolve(None, &name) { return self.parse_std_call(std_fn, span); }
        }

        // 4. Function or Expression Macro or Prelude Std Call `name(...)` / `name!(...)`
        if self.lexer.peek()?.kind == TokenKind::Not && self.macros.contains_key(&name) {
            self.lexer.next_token()?;
        }
        if self.lexer.peek()?.kind == TokenKind::LParen {
            if let Some(mdef) = self.macros.get(&name).cloned() {
                if mdef.is_expr {
                    let args_src = self.capture_macro_call_args(mdef.params.len(), span, &name)?;
                    let expanded = self.expand_hygienic_macro(&mdef, &args_src)?;
                    self.report.comptime_folds += 1;
                    return self.splice_and_parse_expr(&expanded);
                }
            }
            if let Some(sig) = self.fn_sigs.get(&name).cloned() {
                return self.parse_user_fn_call(sig, span);
            }
            // Hindley–Milner-lite type-argument inference for generic `fn foo[T, const N: int](...)`!
            if let Some(gf) = self.generic_fns.get(&name).cloned() {
                let outer_ret_hint = self.expected_ty_hint.clone();
                self.expect(&TokenKind::LParen, "`(`")?;
                let mut args = Vec::new();
                while self.lexer.peek()?.kind != TokenKind::RParen {
                    let saved_h = self.expected_ty_hint.clone();
                    self.expected_ty_hint = None;
                    let argument_start=self.pending_stmts.len();                    let a_res = self.parse_expr();
                    self.expected_ty_hint = saved_h;
                    let argument=a_res?;
                    self.sequence_pending_operands(&mut args,argument_start);
                    args.push(argument);
                    if self.lexer.peek()?.kind == TokenKind::Comma {
                        self.lexer.next_token()?;
                    }
                }
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                if args.len() != gf.param_pats.len() {
                    return Err(Diagnostic::error(
                        "E0113",
                        format!(
                            "generic function `{}` expects {} argument(s), got {}",
                            gf.name,
                            gf.param_pats.len(),
                            args.len()
                        ),
                        span.merge(end.span),
                        "wrong argument count",
                    ));
                }
                let mut inferred = HashMap::new();
                for ((_, pat, _), arg) in gf.param_pats.iter().zip(args.iter()) {
                    crate::adt_generics::unify_type_pat(
                        pat,
                        &arg.ty,
                        &gf.params,
                        &self.generic_inst_origins,
                        &mut inferred,
                    );
                }
                if let (Some(ret_pat), Some(ret_hint)) = (&gf.ret_pat, &outer_ret_hint) {
                    crate::adt_generics::unify_type_pat(
                        ret_pat,
                        ret_hint,
                        &gf.params,
                        &self.generic_inst_origins,
                        &mut inferred,
                    );
                }
                let mut gargs = Vec::with_capacity(gf.params.len());
                for gp in &gf.params {
                    let pname = gp.name();
                    let Some(ga) = inferred.get(pname).cloned() else {
                        return Err(Diagnostic::error(
                            "E0604",
                            format!(
                                "cannot infer generic parameter `{pname}` for call to `{}`",
                                gf.name
                            ),
                            span.merge(end.span),
                            format!("unconstrained generic parameter `{pname}`"),
                        )
                        .with_fix(format!(
                            "supply explicit generic arguments `{name}::[...](...)`"
                        )));
                    };
                    gargs.push(ga);
                }
                let sig = self.instantiate_generic_fn(&name, gargs, span.merge(end.span))?;
                return self.finish_user_fn_call_with_args(sig, args, span, end.span);
            }
            if let Some(std_fn) = StdFn::resolve(None, &name) {
                return self.parse_std_call(std_fn, span);
            }
            // Zig-style arbitrary-width & float type-cast constructors: `u23(expr)`, `i1(expr)`, `u8(expr)`, `f32(expr)`!
            if let Ok(Some(cast_ty)) = Type::parse_zig_width_type(&name) {
                self.expect(&TokenKind::LParen, "`(` in type cast")?;
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "`)` in type cast")?;
                if cast_ty.is_float() {
                    if inner.ty.is_int() {
                        return Ok(ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::IntToFloat,
                                args: vec![inner.sir],
                            },
                            cast_ty,
                            None,
                        ));
                    }
                    return Ok(ExprOut::simple(inner.sir, cast_ty, inner.comptime));
                }
                if inner.ty.is_float() {
                    let as_i = SirExpr::StdCall {
                        func: StdFn::FloatToInt,
                        args: vec![inner.sir],
                    };
                    let wrapped = Self::wrap_sir_to_type(as_i, &cast_ty);
                    return Ok(ExprOut::simple(wrapped, cast_ty, None));
                }
                let wrapped = Self::wrap_sir_to_type(inner.sir, &cast_ty);
                let ct = if let SirExpr::Int(v) = &wrapped {
                    Some(ComptimeVal::Int(*v))
                } else {
                    None
                };
                return Ok(ExprOut::simple(wrapped, cast_ty, ct));
            }

            // Unknown function — suggest closest match!
            let mut cands: Vec<&str> = StdFn::all_names().to_vec();
            for k in self.fn_sigs.keys() {
                cands.push(k.as_str());
            }
            for k in self.macros.keys() {
                cands.push(k.as_str());
            }
            let mut diag = Diagnostic::error(
                "E0012",
                format!("unknown function `{name}`"),
                span,
                "function not found in scope",
            );
            if let Some(sug) = suggest_closest(&name, cands) {
                diag = diag.with_fix(format!("did you mean `{sug}`?"));
            } else {
                diag = diag.with_fix(format!(
                    "define `fn {name}(...)` above its call site (single-pass compilation) or check `std` module names"
                ));
            }
            return Err(diag);
        }

        // 5. Local variable in scope
        if let Some(b) = self.scopes.iter().rev().find(|b| b.name == name).cloned() {
            self.check_linear_alive(b.slot, span)?;
            let sir = if let Some(ref cv) = b.comptime_val {
                match cv {
                    ComptimeVal::Int(v) => SirExpr::Int(*v),
                    ComptimeVal::Bool(bl) => SirExpr::Bool(*bl),
                    _ => SirExpr::Var(b.slot),
                }
            } else {
                SirExpr::Var(b.slot)
            };
            let mut out = ExprOut::simple(sir, b.ty, b.comptime_val);
            if matches!(out.ty, Type::Bool) {
                // Boolean variable refinement
                let _ = &mut out;
            }
            return Ok(out);
        }

        // Deferred ordinary bodies bind eligible globals at definition time,
        // before any generic const environment of the eventual caller exists.
        if let Some(cv) = self.deferred_constants.as_ref().and_then(|values| values.get(&name)).cloned() {
            let sir = self.comptime_val_to_sir(&cv);
            let ty = cv.to_type();
            return Ok(ExprOut::simple(sir, ty, Some(cv)));
        }

        // 5b. Generic `const N: int` parameter in scope!
        if let Some(cv) = self.const_param_env.get(&name).cloned() {
            let sir = self.comptime_val_to_sir(&cv);
            let ty = cv.to_type();
            return Ok(ExprOut::simple(sir, ty, Some(cv)));
        }

        // 6. Top-level constant / comptime value
        if let Some(cv) = self.consts.get(&name).cloned() {
            let sir = self.comptime_val_to_sir(&cv);
            let ty = cv.to_type();
            return Ok(ExprOut::simple(sir, ty, Some(cv)));
        }

        // Unknown variable — suggest closest match!
        let mut cands: Vec<&str> = Vec::new();
        for b in &self.scopes {
            cands.push(&b.name);
        }
        for k in self.consts.keys() {
            cands.push(k.as_str());
        }
        let mut diag = Diagnostic::error(
            "E0012",
            format!("unknown variable or constant `{name}`"),
            span,
            "not found in current scope",
        );
        if let Some(sug) = suggest_closest(&name, cands) {
            diag = diag.with_fix(format!("did you mean `{sug}`?"));
        } else {
            diag = diag.with_fix(format!("declare it first with `let {name} = ...`"));
        }
        Err(diag)
    }

    fn parse_adt_variant_ctor(
        &mut self,
        adt: &crate::adt_generics::AdtDef,
        vname: &str,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        let Some(vdef) = adt.variants.iter().find(|v| v.name == vname).cloned() else {
            let cands: Vec<&str> = adt.variants.iter().map(|v| v.name.as_str()).collect();
            let mut d = Diagnostic::error(
                "E0012",
                format!("`{}` has no variant `{vname}`", adt.display_name),
                span,
                "unknown variant",
            );
            if let Some(sug) = suggest_closest(vname, cands) {
                d = d.with_fix(format!("did you mean `{sug}`?"));
            }
            return Err(d);
        };
        if vdef.payload_tys.is_empty() {
            return self.build_adt_variant_from_args(adt, vname, Vec::new(), span);
        }
        self.expect(&TokenKind::LParen, "`(` for payload enum variant")?;
        let mut args = Vec::new();
        let mut idx = 0usize;
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let saved_h = self.expected_ty_hint.clone();
            self.expected_ty_hint = vdef.payload_tys.get(idx).cloned();
            let argument_start=self.pending_stmts.len();
            let e_res = self.parse_expr();
            self.expected_ty_hint = saved_h;
            let argument=e_res?;
            self.sequence_pending_operands(&mut args,argument_start);
            args.push(argument);
            idx += 1;
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let close = self.expect(&TokenKind::RParen, "`)`")?;
        self.build_adt_variant_from_args(adt, vname, args, span.merge(close.span))
    }

    fn build_adt_variant_from_args(
        &mut self,
        adt: &crate::adt_generics::AdtDef,
        vname: &str,
        args: Vec<ExprOut>,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        let Some(vdef) = adt.variants.iter().find(|v| v.name == vname).cloned() else {
            return Err(Diagnostic::error(
                "E0012",
                format!("`{}` has no variant `{vname}`", adt.display_name),
                span,
                "unknown variant",
            ));
        };
        if args.len() != vdef.payload_tys.len() {
            return Err(Diagnostic::error(
                "E0113",
                format!(
                    "variant `{}::{vname}` expects {} payload value(s), got {}",
                    adt.display_name,
                    vdef.payload_tys.len(),
                    args.len()
                ),
                span,
                "wrong variant payload count",
            ));
        }
        let sdef = self
            .structs
            .iter()
            .find(|s| s.name == adt.name)
            .cloned()
            .unwrap();
        let mut fields: Vec<SirExpr> = sdef
            .fields
            .iter()
            .map(|(_, ft)| crate::adt_generics::default_zero_sir_for_scalar(ft))
            .collect();
        fields[0] = SirExpr::Int(vdef.tag);
        let mut pre = Vec::new();
        for (i, arg) in args.into_iter().enumerate() {
            let expected_pty = &vdef.payload_tys[i];
            self.verify_type_compat(expected_pty, &arg.ty, span, vname)?;
            if self.is_linear_type(expected_pty) {
                self.consume_linear_expr(&arg.sir, expected_pty, span)?;
            }
            let leaves = self.extract_value_leaf_exprs(arg.sir, expected_pty, &mut pre);
            for (&dst_fi, le) in vdef.payload_field_indices[i].iter().zip(leaves.into_iter()) {
                fields[dst_fi] = le;
            }
        }
        self.pending_stmts.extend(pre);
        let slot = self.alloc_local("__adt_lit".into(), Type::Struct(adt.name.clone()));
        Ok(ExprOut::simple(
            SirExpr::StructLit { slot, fields },
            Type::Struct(adt.name.clone()),
            None,
        ))
    }

    fn parse_struct_lit_body(
        &mut self,
        name: &str,
        sdef: &StructDef,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        let logical_opt = self.logical_structs.get(name).cloned();
        self.expect(&TokenKind::LBrace, "`{` in struct initializer")?;
        let mut field_map: HashMap<String, ExprOut> = HashMap::new();
        let mut parsed_fields:Vec<String>=Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let (fname, fspan) = self.expect_ident("field")?;
            self.expect(&TokenKind::Colon, "`:`")?;
            let expected_ty = if let Some(ref ldef) = logical_opt {
                ldef.logical_fields
                    .iter()
                    .find(|f| f.name == fname)
                    .map(|f| f.ty.clone())
            } else {
                sdef.fields
                    .iter()
                    .find(|(n, _)| *n == fname)
                    .map(|(_, t)| t.clone())
            };
            let Some(expected_ty) = expected_ty else {
                return Err(Diagnostic::error(
                    "E0012",
                    format!("struct `{name}` has no field `{fname}`"),
                    fspan,
                    "unknown field",
                ));
            };
            let saved_h = self.expected_ty_hint.clone();
            self.expected_ty_hint = Some(expected_ty.clone());
            let field_start=self.pending_stmts.len();
            let fval_res = self.parse_expr();
            self.expected_ty_hint = saved_h;
            let fval = fval_res?;
            if self.pending_stmts.len()!=field_start{let pre=self.pending_stmts.split_off(field_start);for name in &parsed_fields{self.snapshot_pending_operand(field_map.get_mut(name).unwrap());}self.pending_stmts.extend(pre);}
            self.verify_type_compat(&expected_ty, &fval.ty, fspan, &fname)?;
            parsed_fields.push(fname.clone());
            field_map.insert(fname, fval);
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        let mut ordered_sir = Vec::with_capacity(sdef.fields.len());
        let mut ordered_ct = Vec::with_capacity(sdef.fields.len());
        let mut all_ct = true;
        let mut pre = Vec::new();
        if let Some(ref ldef) = logical_opt {
            ordered_sir.resize(sdef.fields.len(), SirExpr::Int(0));
            for uf in &ldef.logical_fields {
                let Some(fv) = field_map.remove(&uf.name) else {
                    return Err(Diagnostic::error(
                        "E0112",
                        format!("missing field `{}` in `{}` initializer", uf.name, ldef.name),
                        span.merge(end.span),
                        format!("field `{}` required", uf.name),
                    )
                    .with_fix(format!(
                        "provide `{}: <value>` inside `new {} {{ ... }}`",
                        uf.name, ldef.name
                    )));
                };
                if let (Some(c), 1) = (&fv.comptime, uf.qword_len) {
                    ordered_ct.push((uf.name.clone(), c.clone()));
                } else {
                    all_ct = false;
                }
                let leaves = self.extract_value_leaf_exprs(fv.sir, &uf.ty, &mut pre);
                for (k, le) in leaves.into_iter().enumerate() {
                    ordered_sir[uf.qword_offset + k] = le;
                }
            }
        } else {
            for (fname, _) in &sdef.fields {
                let Some(fv) = field_map.remove(fname) else {
                    return Err(Diagnostic::error(
                        "E0112",
                        format!("missing field `{fname}` in `{name}` initializer"),
                        span.merge(end.span),
                        format!("field `{fname}` required"),
                    )
                    .with_fix(format!(
                        "provide `{fname}: <value>` inside `new {name} {{ ... }}`"
                    )));
                };
                if let Some(c) = fv.comptime {
                    ordered_ct.push((fname.clone(), c));
                } else {
                    all_ct = false;
                }
                ordered_sir.push(fv.sir);
            }
        }
        self.pending_stmts.extend(pre);
        let slot = self.alloc_local("__struct_lit".into(), Type::Struct(name.to_string()));
        let ct = if all_ct {
            Some(ComptimeVal::Struct(name.to_string(), ordered_ct))
        } else {
            None
        };
        Ok(ExprOut::simple(
            SirExpr::StructLit {
                slot,
                fields: ordered_sir,
            },
            Type::Struct(name.to_string()),
            ct,
        ))
    }

    fn parse_user_fn_call(&mut self, sig: FnSig, span: Span) -> Result<ExprOut, Diagnostic> {
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut args = Vec::new();
        let mut idx = 0usize;
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let saved_h = self.expected_ty_hint.clone();
            self.expected_ty_hint = sig.params.get(idx).map(|(_, t)| t.clone());
            let argument_start=self.pending_stmts.len();
            let a_res = self.parse_expr();
            self.expected_ty_hint = saved_h;
            let argument=a_res?;
            self.sequence_pending_operands(&mut args,argument_start);
            args.push(argument);
            idx += 1;
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RParen, "`)`")?;
        self.finish_user_fn_call_with_args(sig, args, span, end.span)
    }

    fn parse_prelude_opt_res_ctor(
        &mut self,
        ctor_name: &str,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        if ctor_name == "None" {
            let opt_ty = match &self.expected_ty_hint {
                Some(Type::Struct(sn))
                    if self.adts.get(sn).is_some_and(|a| {
                        matches!(a.kind, crate::adt_generics::AdtKind::Option { .. })
                    }) =>
                {
                    Type::Struct(sn.clone())
                }
                _ => {
                    return Err(Diagnostic::error(
                        "E0604",
                        "cannot infer `T` for `None` without a type annotation",
                        span,
                        "type parameter `T` of `Option[T]` is unknown here",
                    )
                    .with_fix(
                        "annotate the binding (`let x: Option[int] = None`) or write `Option::[int]::None`",
                    ));
                }
            };
            let Type::Struct(ref sn) = opt_ty else {
                unreachable!()
            };
            let adt = self.adts[sn].clone();
            return self.build_adt_variant_from_args(&adt, "None", Vec::new(), span);
        }

        let outer_hint = self.expected_ty_hint.clone();
        let inner_hint = match (&outer_hint, ctor_name) {
            (Some(Type::Struct(sn)), "Some") => self.adts.get(sn).and_then(|a| match &a.kind {
                crate::adt_generics::AdtKind::Option { some_ty } => Some(some_ty.clone()),
                _ => None,
            }),
            (Some(Type::Struct(sn)), "Ok") => self.adts.get(sn).and_then(|a| match &a.kind {
                crate::adt_generics::AdtKind::Result { ok_ty, .. } => Some(ok_ty.clone()),
                _ => None,
            }),
            (Some(Type::Struct(sn)), "Err") => self.adts.get(sn).and_then(|a| match &a.kind {
                crate::adt_generics::AdtKind::Result { err_ty, .. } => Some(err_ty.clone()),
                _ => None,
            }),
            _ => None,
        };
        self.expect(&TokenKind::LParen, "`(`")?;
        let saved_h = self.expected_ty_hint.clone();
        self.expected_ty_hint = inner_hint;
        let arg_res = self.parse_expr();
        self.expected_ty_hint = saved_h;
        let arg = arg_res?;
        let close = self.expect(&TokenKind::RParen, "`)`")?;
        let arg_base_ty = match &arg.ty {
            Type::Int(_) => Type::int(),
            other => other.clone(),
        };
        let adt_ty = if ctor_name == "Some" {
            match &outer_hint {
                Some(Type::Struct(sn))
                    if self.adts.get(sn).is_some_and(|a| {
                        matches!(a.kind, crate::adt_generics::AdtKind::Option { .. })
                    }) =>
                {
                    Type::Struct(sn.clone())
                }
                _ => self.instantiate_generic_type(
                    "Option",
                    vec![crate::adt_generics::GenericArg::TypeArg(arg_base_ty)],
                    span.merge(close.span),
                )?,
            }
        } else {
            let hint_res = outer_hint.or_else(|| Some(self.current_ret_ty.clone()));
            match hint_res {
                Some(Type::Struct(sn))
                    if self.adts.get(&sn).is_some_and(|a| {
                        matches!(a.kind, crate::adt_generics::AdtKind::Result { .. })
                    }) =>
                {
                    Type::Struct(sn)
                }
                _ => {
                    return Err(Diagnostic::error(
                        "E0604",
                        format!(
                            "cannot infer full `Result[T, E]` type for `{ctor_name}(...)` without return/let type context"
                        ),
                        span.merge(close.span),
                        "other type parameter of `Result[T, E]` is unknown here",
                    )
                    .with_fix(format!(
                        "annotate `let r: Result[int, int] = {ctor_name}(...)` or write `Result::[int, int]::{ctor_name}(...)`"
                    )));
                }
            }
        };
        let Type::Struct(ref sn) = adt_ty else {
            unreachable!()
        };
        let adt = self.adts[sn].clone();
        self.build_adt_variant_from_args(&adt, ctor_name, vec![arg], span.merge(close.span))
    }

    fn finish_user_fn_call_with_args(
        &mut self,
        sig: FnSig,
        args: Vec<ExprOut>,
        span: Span,
        end_span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        self.materialize_scalar_function(&sig.name)?;
        let sig = self.fn_sigs.get(&sig.name).cloned().unwrap_or(sig);
        if !sig.is_pure {
            self.check_effect_allowed(&sig.name, span)?;
        }
        if args.len() != sig.params.len() {
            return Err(Diagnostic::error(
                "E0113",
                format!(
                    "function `{}` expects {} argument(s), got {}",
                    sig.name,
                    sig.params.len(),
                    args.len()
                ),
                span.merge(end_span),
                "wrong argument count",
            ));
        }

        let any_user_arg_tainted = args
            .iter()
            .any(|a| Self::expr_uses_local_frame_slice(&a.sir, &self.local_slice_tainted_slots));
        let has_struct_abi = matches!(sig.ret_ty, Type::Struct(_))
            || sig.params.iter().any(|(_, t)| matches!(t, Type::Struct(_)));
        let has_ct_params = sig.comptime_params.iter().any(|&c| c);
        let mut static_param_vals = Vec::new();
        let mut dyn_sir_args = Vec::new();
        let mut all_ct = sig.is_pure && !has_struct_abi;
        let mut ct_args = Vec::with_capacity(args.len());
        let mut auto_ct_opts: Vec<Option<ComptimeVal>> = Vec::with_capacity(args.len());
        let mut sir_args = Vec::new();
        let mut call_pre = Vec::new();
        let mut call_env: HashMap<String, Interval> = HashMap::new();
        let mut call_subst: HashMap<String, hw_safety::ContractExpr> = HashMap::new();
        let slot_names: HashMap<usize, String> = self
            .scopes
            .iter()
            .map(|b| (b.slot, b.name.clone()))
            .collect();
        for b in &self.scopes {
            let biv = match b.comptime_val {
                Some(ComptimeVal::Int(v)) => Interval::exact(v),
                Some(ComptimeVal::Bool(bv)) => Interval::exact(i64::from(bv)),
                _ => b.ty.interval(),
            };
            call_env.insert(b.name.clone(), biv);
        }

        for (i, arg) in args.into_iter().enumerate() {
            let (pname, pty) = &sig.params[i];
            let is_ct_param = sig.comptime_params.get(i).copied().unwrap_or(false);
            self.verify_type_compat(pty, &arg.ty, span.merge(end_span), pname)?;
            if is_ct_param {
                let sv = Self::extract_static_val_or_err(&arg, span.merge(end_span), &sig.name)?;
                static_param_vals.push(sv);
            }
            if self.is_linear_type(pty) {
                self.consume_linear_expr(&arg.sir, pty, span)?;
            }
            let arg_iv = match arg.comptime {
                Some(ComptimeVal::Int(v)) => Interval::exact(v),
                Some(ComptimeVal::Bool(bv)) => Interval::exact(i64::from(bv)),
                _ => arg.ty.interval(),
            };
            call_env.insert(pname.clone(), arg_iv);
            if !sig.requires.is_empty() {
                if let Some(sym_arg) = hw_safety::sir_to_contract_expr(&arg.sir, &slot_names) {
                    call_subst.insert(pname.clone(), sym_arg);
                }
            }
            auto_ct_opts.push(arg.comptime.clone());
            if let Some(cv) = arg.comptime {
                ct_args.push(cv);
            } else {
                all_ct = false;
            }
            if matches!(pty, Type::Struct(_)) {
                let leaves = self.extract_value_leaf_exprs(arg.sir, pty, &mut call_pre);
                if !is_ct_param {
                    dyn_sir_args.extend(leaves.iter().cloned());
                }
                sir_args.extend(leaves);
            } else {
                if !is_ct_param {
                    dyn_sir_args.push(arg.sir.clone());
                }
                sir_args.push(arg.sir);
            }
        }

        // Static Precondition Verification (`requires`, `E0507`) at call site!
        let call_span = span.merge(end_span);
        for req in &sig.requires {
            let truth = hw_safety::eval_contract_truth(&req.expr, &call_env, &call_subst);
            if truth != Truth::True {
                return Err(Diagnostic::error(
                    "E0507",
                    format!(
                        "precondition `{}` on `{}` is unproven or violated at call site (verdict `{truth:?}`)",
                        req.source_text, sig.name
                    ),
                    call_span.merge(req.span),
                    "call argument does not satisfy `requires` contract",
                )
                .with_why(
                    "Golda verifies function `requires` contracts statically at every call site using interval + affine relational analysis.",
                )
                .with_fix(format!(
                    "narrow or validate arguments before calling `{}(...)`, or use a refined integer parameter type",
                    sig.name
                )));
            }
        }

        // Refine call return type using proven `ensures` postconditions!
        let mut refined_ret_ty = sig.ret_ty.clone();
        if !sig.ensures.is_empty() && matches!(refined_ret_ty, Type::Int(_)) {
            call_env.insert("result".to_string(), refined_ret_ty.interval());
            for ens in &sig.ensures {
                hw_safety::assume_contract_true(&ens.expr, &mut call_env);
            }
            if let Some(&res_iv) = call_env.get("result") {
                refined_ret_ty = Type::Int(res_iv);
            }
        }

        if has_struct_abi {
            if let Type::Struct(ref ret_sname) = refined_ret_ty {
                let sret_arr = self.alloc_local("__sret_buf".into(),Type::Struct(ret_sname.clone()));
                sir_args.push(SirExpr::StdCall {
                    func: StdFn::SretBorrow,
                    args: vec![SirExpr::Var(sret_arr)],
                });
                call_pre.push(SirStmt::Expr(SirExpr::Call {
                    func_name: sig.name,
                    args: sir_args,
                }));
                let res_slot = self.alloc_local("__call_res".into(), refined_ret_ty.clone());
                if any_user_arg_tainted && self.type_contains_slice(&refined_ret_ty) {
                    self.local_slice_tainted_slots.insert(res_slot);
                }
                let return_fields=self.structs.iter().find(|s|s.name==*ret_sname).map(|s|s.fields.clone()).unwrap_or_default();
                let fields: Vec<SirExpr> = return_fields.iter().enumerate()
                    .map(|(q,_)| SirExpr::FieldLoad {base_slot:sret_arr,offset_slots:q}).collect();
                call_pre.push(SirStmt::Let {
                    slot: res_slot,
                    init: SirExpr::StructLit {
                        slot: res_slot,
                        fields,
                    },
                });
                self.pending_stmts.extend(call_pre);
                return Ok(ExprOut::simple(SirExpr::Var(res_slot), refined_ret_ty, None));
            }
            self.pending_stmts.extend(call_pre);
            return Ok(ExprOut::simple(
                SirExpr::Call {
                    func_name: sig.name,
                    args: sir_args,
                },
                refined_ret_ty,
                None,
            ));
        }

        // Automatic Compile-Time Partial Evaluation of pure calls with constant arguments!
        if all_ct {
            if let Ok(cv) = self.eval_named_fn_comptime(&sig.name, &ct_args, span) {
                let sir = self.comptime_val_to_sir(&cv);
                let ty = match (&refined_ret_ty, &cv) {
                    (Type::Int(_), ComptimeVal::Int(v)) => Type::Int(Interval::exact(*v)),
                    _ => refined_ret_ty.clone(),
                };
                self.report.comptime_folds += 1;
                return Ok(ExprOut::simple(sir, ty, Some(cv)));
            }
        }

        // Automatic First Futamura Projection for functions with `comptime` parameters!
        if has_ct_params {
            let target_fn = self.get_or_create_futamura_1_target(
                &sig.name,
                &sig.comptime_params,
                &static_param_vals,
                call_span,
            )?;
            return Ok(ExprOut::simple(
                SirExpr::Call {
                    func_name: target_fn,
                    args: dyn_sir_args,
                },
                refined_ret_ty,
                None,
            ));
        }

        // Zero-Annotation Automatic Kleene–Futamura Specialization (`-O2`/`-O3`, default!):
        // Even when the user wrote ordinary `exec_vm(&PROG, x, y)` with ZERO `comptime` or
        // `@futamura_*` annotations, automatically specialize `while` interpreters via cached
        // `cogen -> GeneratingExtension -> CfgGraph`!
        if matches!(self.tier, OptTier::O2 | OptTier::O3)
            && !self.in_comptime_eval
            && sig.name != self.current_fn_name
        {
            let mut auto_mask = vec![false; sig.params.len()];
            let mut auto_svals = Vec::new();
            let mut auto_dyn = Vec::new();
            for (idx, (_, pty)) in sig.params.iter().enumerate() {
                let is_static_prog_ty = matches!(
                    pty,
                    Type::Slice { mutable: false, .. } | Type::Array(_, _)
                );
                if is_static_prog_ty {
                    if let Some(Some(sv)) = auto_ct_opts
                        .get(idx)
                        .and_then(|o| o.as_ref().map(Self::comptime_to_static_val))
                    {
                        auto_mask[idx] = true;
                        auto_svals.push(sv);
                        continue;
                    }
                }
                auto_dyn.push(sir_args[idx].clone());
            }
            if !auto_svals.is_empty() {
                self.materialize_prior_futamura_users()?;
                if let Some(target_fn) =
                    self.try_auto_futamura_target(&sig.name, &auto_mask, &auto_svals)
                {
                    return Ok(ExprOut::simple(
                        SirExpr::Call {
                            func_name: target_fn,
                            args: auto_dyn,
                        },
                        refined_ret_ty,
                        None,
                    ));
                }
            }
        }

        Ok(ExprOut::simple(
            SirExpr::Call {
                func_name: sig.name,
                args: sir_args,
            },
            refined_ret_ty,
            None,
        ))
    }

    fn pending_fallback_read(&mut self,mut target:ExprOut,index:ExprOut,fallback:ExprOut,mut pre:Vec<SirStmt>,len:Option<usize>,ty:Type)->ExprOut{
        if !matches!(target.sir,SirExpr::Var(_)){
            let slot=self.alloc_local("__read_target".into(),target.ty.clone());let mut init=std::mem::replace(&mut target.sir,SirExpr::Var(slot));
            match &mut init{SirExpr::ArrayLit {slot:base,..}|SirExpr::ArrayRepeat {slot:base,..}=>*base=slot,_=>{}}
            self.pending_stmts.push(SirStmt::Let {slot,init});
        }
        let index_slot=self.alloc_local("__read_index".into(),index.ty);self.pending_stmts.push(SirStmt::Let {slot:index_slot,init:index.sir});
        let count=len.map_or_else(||SirExpr::StdCall {func:StdFn::BufLen,args:vec![target.sir.clone()]},|n|SirExpr::Int(n as i64));
        let binary=|op,lhs,rhs|SirExpr::Binary {op,lhs:Box::new(lhs),rhs:Box::new(rhs),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
        let cond=binary(BinOp::And,binary(BinOp::Ge,SirExpr::Var(index_slot),SirExpr::Int(0)),binary(BinOp::Lt,SirExpr::Var(index_slot),count));
        let read=if let Some(len)=len{let SirExpr::Var(base_slot)=target.sir else{unreachable!()};SirExpr::SafeGetOr {base_slot,len,idx:Box::new(SirExpr::Var(index_slot)),fallback:Box::new(crate::adt_generics::default_zero_sir_for_scalar(&ty))}}else{SirExpr::StdCall {func:StdFn::BufRead,args:vec![target.sir,SirExpr::Var(index_slot),SirExpr::Int(0)]}};
        let slot=self.alloc_local("__read_value".into(),ty.clone());pre.push(SirStmt::Let {slot,init:fallback.sir});
        self.pending_stmts.push(SirStmt::If {cond,then_body:vec![SirStmt::Let {slot,init:read}],else_body:pre});
        ExprOut::simple(SirExpr::Var(slot),ty,None)
    }

    fn parse_std_call(&mut self, func: StdFn, span: Span) -> Result<ExprOut, Diagnostic> {
        if !func.is_pure() {
            self.check_effect_allowed(&format!("{func:?}"), span)?;
        }
        if matches!(
            func,
            StdFn::DeviceClaim
                | StdFn::DeviceRelease
                | StdFn::MmioRead
                | StdFn::MmioWrite
                | StdFn::DmaAlloc
                | StdFn::DmaRead
                | StdFn::DmaWrite
                | StdFn::DmaSubmit
                | StdFn::DmaComplete
                | StdFn::DmaFree
                | StdFn::IrqClaim
                | StdFn::IrqRelease
                | StdFn::IrqEnable
                | StdFn::IrqDisable
                | StdFn::IrqAck
                | StdFn::IrqPending
        ) {
            return self.parse_hw_dma_std_call(func, span);
        }
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut args:Vec<ExprOut> = Vec::new();
        let mut fallback_pre=Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let argument_start=self.pending_stmts.len();
            let argument=self.parse_expr()?;
            if matches!(func,StdFn::BufRead|StdFn::GetOr)&&args.len()==2{fallback_pre=self.pending_stmts.split_off(argument_start);}
            else if self.pending_stmts.len()!=argument_start{
                let pre=self.pending_stmts.split_off(argument_start);
                for value in &mut args{
                    // Array intrinsics take backing addresses, not by-value
                    // aggregate copies. Preserve a named target's identity;
                    // materialize only an unevaluated inline constructor.
                    if matches!(value.ty,Type::Array(..))&&matches!(value.sir,SirExpr::Var(_)){continue;}
                    self.snapshot_pending_operand(value);
                }
                self.pending_stmts.extend(pre);
            }
            args.push(argument);
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RParen, "`)`")?;
        let call_span = span.merge(end.span);

        // Validate arity before CTFE or any argument indexing, including pure
        // functions that otherwise silently fell through to partial codegen.
        if !func.source_arity().accepts(args.len()) {
            return Err(Diagnostic::error("E0113",format!("{func:?} expects {:?}, got {} arguments",func.source_arity(),args.len()),call_span,"invalid intrinsic argument count")
                .with_fix("pass the documented number of arguments for this function"));
        }
        let signature=func.signature();
        let source_args:&[crate::intrinsic_contracts::ArgKind]=match (func,args.len()) {
            (StdFn::BufCopy,2)=>&[crate::intrinsic_contracts::ArgKind::Owned,crate::intrinsic_contracts::ArgKind::Owned],
            _=>signature.arguments,
        };
        if !matches!(func,StdFn::Print|StdFn::Println|StdFn::Eprintln) {
            for (i,(arg,expected)) in args.iter().zip(source_args).enumerate() {
                if !expected.accepts_type(&arg.ty) {
                    return Err(Diagnostic::error("E0113",format!("{func:?} argument {} expects {expected:?}, found `{}`",i+1,arg.ty.display()),call_span,"invalid intrinsic operand type")
                        .with_fix(format!("pass an operand of type {expected:?} for `{func:?}` argument {}",i+1)));
                }
            }
        }
        // Scalar operands of buffer/atomic operations must be integers before
        // any lowering can reinterpret registers as indices or stored words.
        let invalid_scalar=match func {
            StdFn::BufWrite|StdFn::BufRead|StdFn::BufFill|StdFn::AtomicLoad|StdFn::AtomicStore|StdFn::AtomicFetchAdd|StdFn::AtomicCas=>args.iter().skip(1).any(|a|!a.ty.is_int()),
            StdFn::BufCopy if args.len()==5=>[1,3,4].iter().any(|&i|!args[i].ty.is_int()),
            _=>false,
        };
        if invalid_scalar {
            return Err(Diagnostic::error("E0113",format!("{func:?}: index, length and word operands must be integers"),call_span,"invalid intrinsic operand type"));
        }
        // Phase-2 deterministic cooperative scheduler (`std.sched`): poll/yield/
        // select/run over a set of linear `Future[int]` handles. `spawn` mints a
        // fresh linear future; `poll`/`value`/`select` borrow (`&Future[int]`) so
        // a future can be polled repeatedly without being consumed.
        if matches!(func, StdFn::SchedSpawn | StdFn::SchedPoll | StdFn::SchedValue | StdFn::SchedYield | StdFn::SchedSelect2 | StdFn::SchedSelect3 | StdFn::SchedRun | StdFn::SchedFree | StdFn::SchedCancel | StdFn::IoFuture | StdFn::IrqFuture | StdFn::SchedIoPoll) {
            let is_scheduler_int=|ty:&Type|matches!(ty,Type::Int(_)|Type::BitInt {signed:true,bits:64});
            let is_future_ref = |a: &ExprOut| matches!(&a.ty, Type::Ref(inner) if matches!(inner.as_ref(), Type::Future(payload, crate::ast::FuturePhase::Scheduled) if is_scheduler_int(payload)));
            match func {
                StdFn::SchedSpawn => {
                    if args.len() != 2 || !args[0].ty.is_int() || !args[1].ty.is_int() {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects (ready_after: int, value: int)"),call_span,"invalid scheduler spawn operands")
                            .with_fix("pass two integers: the poll count before readiness and the resolved value"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::Future(Box::new(Type::int()), crate::ast::FuturePhase::Scheduled),None));
                }
                StdFn::SchedPoll | StdFn::SchedValue => {
                    if args.len() != 1 || !is_future_ref(&args[0]) {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects a `&Future[int]` borrow"),call_span,"invalid scheduler operand type")
                            .with_fix("pass a shared borrow of a `Future[int]`, e.g. `std.sched.poll(&f)`"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::int(),None));
                }
                StdFn::SchedYield | StdFn::SchedRun => {
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:vec![]},Type::int(),None));
                }
                StdFn::SchedSelect2 => {
                    if args.len() != 2 || !is_future_ref(&args[0]) || !is_future_ref(&args[1]) {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects two `&Future[int]` borrows"),call_span,"invalid scheduler operand type")
                            .with_fix("pass two shared borrows of `Future[int]` values"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::int(),None));
                }
                StdFn::SchedSelect3 => {
                    if args.len() != 3 || !is_future_ref(&args[0]) || !is_future_ref(&args[1]) || !is_future_ref(&args[2]) {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects three `&Future[int]` borrows"),call_span,"invalid scheduler operand type")
                            .with_fix("pass three shared borrows of `Future[int]` values"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::int(),None));
                }
                StdFn::SchedFree => {
                    if args.len() != 1 || !matches!(&args[0].ty, Type::Future(inner,_) if is_scheduler_int(inner)) {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects a `Future[int]` value to drop"),call_span,"invalid scheduler operand type")
                            .with_fix("pass a `Future[int]` value, e.g. `std.sched.free(f)`"));
                    }
                    self.consume_linear_expr(&args[0].sir, &args[0].ty, call_span)?;
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::Void,None));
                }
                StdFn::SchedCancel => {
                    // Cancellation is only defined for scheduler-table handles,
                    // not eager `Future[T]/pending` values produced by async fn.
                    // The runtime ABI stores an integer task index in this slot.
                    let fut_ty = match &args[0].ty {
                        Type::Future(inner,crate::ast::FuturePhase::Scheduled) if is_scheduler_int(inner) => (**inner).clone(),
                        Type::Future(..) => {
                            return Err(Diagnostic::error("E0521",format!("{func:?} expects a scheduler-backed `Future[int]/scheduled` handle"),call_span,"only a live scheduler handle can be cancelled")
                                .with_fix("cancel only handles returned by `std.sched.spawn`, `std.io.io_future`, or `std.io.irq_future`"));
                        }
                        _ => {
                            return Err(Diagnostic::error("E0113",format!("{func:?} expects a `Future[T]` value to cancel"),call_span,"invalid scheduler operand type")
                                .with_fix("pass a `Future[T]` value, e.g. `std.sched.cancel(f)`"));
                        }
                    };
                    if args.len() != 1 {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects exactly one `Future[T]` operand"),call_span,"invalid scheduler operand count")
                            .with_fix("pass exactly one future handle to cancel"));
                    }
                    self.consume_linear_expr(&args[0].sir, &args[0].ty, call_span)?;
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::Future(Box::new(fut_ty), crate::ast::FuturePhase::Cancelled),None));
                }
                StdFn::IoFuture => {
                    // Phase-4: bind a future to a file descriptor (socket/file).
                    // The future resolves to 1 (ready) when the fd becomes
                    // readable, driven by `std.sched.io_poll` via `poll(2)`.
                    if args.len() != 1 || !args[0].ty.is_int() {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects a file-descriptor integer"),call_span,"invalid io_future operand type")
                            .with_fix("pass an integer file descriptor, e.g. `std.async.io_future(fd)`"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::Future(Box::new(Type::int()), crate::ast::FuturePhase::Scheduled),None));
                }
                StdFn::IrqFuture => {
                    // Phase-4: bind a future to an IRQ controller. Consumes the
                    // linear IrqCap; the future resolves to 1 (ready) when the
                    // controller's pending register is set, driven by io_poll.
                    if args.len() != 1 || !matches!(&args[0].ty, Type::IrqCap(_)) {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects a linear `IrqCap` handle"),call_span,"invalid irq_future operand type")
                            .with_fix("pass an IRQ capability handle, e.g. `std.async.irq_future(cap)`"));
                    }
                    self.consume_linear_expr(&args[0].sir, &args[0].ty, call_span)?;
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::Future(Box::new(Type::int()), crate::ast::FuturePhase::Scheduled),None));
                }
                StdFn::SchedIoPoll => {
                    // Phase-4: drive all I/O-bound and IRQ-bound futures to
                    // readiness. Returns the number of tasks resolved.
                    if args.len() != 1 || !args[0].ty.is_int() {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects a timeout integer (milliseconds)"),call_span,"invalid io_poll operand type")
                            .with_fix("pass a non-negative timeout in milliseconds, e.g. `std.sched.io_poll(100)`"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::int(),None));
                }
                _ => {}
            }
        }
        // Phase-3 phase-typed channels (`std.chan`): linear `Chan[T]` handles
        // with an Open/Closed phase, backed by a BSS single-slot rendezvous
        // table. `create` mints an open Chan[int]; `send`/`receive` take a shared
        // `&Chan[int]/open` borrow (the slot is only a pointer, mutation is in
        // BSS); `close` transitions Open -> Closed; `free` drops either phase.
        if matches!(func, StdFn::ChanCreate | StdFn::ChanSend | StdFn::ChanReceive | StdFn::ChanClose | StdFn::ChanFree) {
            let is_channel_int=|ty:&Type|matches!(ty,Type::Int(_)|Type::BitInt {signed:true,bits:64});
            let chan_ref_open = |a: &ExprOut| -> Option<Type> {
                match &a.ty {
                    Type::Ref(inner) => match &**inner {
                        Type::Chan(t,crate::ast::ChanPhase::Open) if is_channel_int(t)=>Some(t.as_ref().clone()),
                        _=>None,
                    },
                    _=>None,
                }
            };
            match func {
                StdFn::ChanCreate => {
                    if !args.is_empty() {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects no operands"),call_span,"invalid channel operand count")
                            .with_fix("call `std.chan.create()` with no arguments"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:vec![]},Type::Chan(Box::new(Type::int()), crate::ast::ChanPhase::Open),None));
                }
                StdFn::ChanSend => {
                    if args.len() != 2 || chan_ref_open(&args[0]).is_none() {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects `(&Chan[int]/open, int)`"),call_span,"invalid channel operand type")
                            .with_fix("pass a shared borrow of an open channel and a value to send"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::int(),None));
                }
                StdFn::ChanReceive => {
                    if args.len() != 1 || chan_ref_open(&args[0]).is_none() {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects a `&Chan[int]/open` borrow"),call_span,"invalid channel operand type")
                            .with_fix("pass a shared borrow of an open channel, e.g. `std.chan.receive(&c)`"));
                    }
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::int(),None));
                }
                StdFn::ChanClose => {
                    // Consumes a live `Chan[T]/open` and returns `Chan[T]/closed`.
                    let elem = match &args[0].ty {
                        Type::Chan(t,crate::ast::ChanPhase::Open) if is_channel_int(t)=>t.as_ref().clone(),
                        Type::Chan(_,crate::ast::ChanPhase::Open)=>{
                            return Err(Diagnostic::error("E0113",format!("{func:?} supports only `Chan[int]` handles"),call_span,"invalid channel payload type")
                                .with_fix("create an integer channel with `std.chan.create()`"));
                        }
                        Type::Chan(..) => {
                            return Err(Diagnostic::error("E0523",format!("{func:?} expects an open `Chan[int]` handle"),call_span,"cannot close an already-closed channel")
                                .with_fix("close each channel at most once; a closed channel may only be freed"));
                        }
                        _ => {
                            return Err(Diagnostic::error("E0113",format!("{func:?} expects a `Chan[int]` value to close"),call_span,"invalid channel operand type")
                                .with_fix("pass a `Chan[int]` value, e.g. `std.chan.close(c)`"));
                        }
                    };
                    if args.len() != 1 {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects exactly one `Chan[T]` operand"),call_span,"invalid channel operand count")
                            .with_fix("pass exactly one channel handle to close"));
                    }
                    self.consume_linear_expr(&args[0].sir, &args[0].ty, call_span)?;
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::Chan(Box::new(elem), crate::ast::ChanPhase::Closed),None));
                }
                StdFn::ChanFree => {
                    if args.len() != 1 || !matches!(&args[0].ty, Type::Chan(inner,_) if is_channel_int(inner)) {
                        return Err(Diagnostic::error("E0113",format!("{func:?} expects a `Chan[int]` value to drop"),call_span,"invalid channel operand type")
                            .with_fix("pass a `Chan[int]` value, e.g. `std.chan.free(c)`"));
                    }
                    self.consume_linear_expr(&args[0].sir, &args[0].ty, call_span)?;
                    return Ok(ExprOut::simple(SirExpr::StdCall {func,args:args.into_iter().map(|a|a.sir).collect()},Type::Void,None));
                }
                _ => {}
            }
        }
        // Special typing & linear ownership checks for `std` functions
        match func {
            StdFn::Print | StdFn::Println | StdFn::Eprintln => {
                let sir_args = self.lower_print_args(args, matches!(func, StdFn::Println | StdFn::Eprintln), matches!(func, StdFn::Eprintln));
                return Ok(ExprOut::simple(sir_args, Type::Void, None));
            }
            StdFn::Len => {
                if args.len() != 1 {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`len(x)` expects 1 argument",
                        call_span,
                        "expected 1 argument",
                    ));
                }
                match &args[0].ty {
                    Type::Array(_, n) => {
                        let l = *n as i64;
                        return Ok(ExprOut::simple(
                            SirExpr::Int(l),
                            Type::Int(Interval::exact(l)),
                            Some(ComptimeVal::Int(l)),
                        ));
                    }
                    Type::Str => {
                        if let Some(ComptimeVal::Str(ref s)) = args[0].comptime {
                            let l = s.len() as i64;
                            return Ok(ExprOut::simple(
                                SirExpr::Int(l),
                                Type::Int(Interval::exact(l)),
                                Some(ComptimeVal::Int(l)),
                            ));
                        }
                        return Ok(ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::StrLen,
                                args: vec![args.remove(0).sir],
                            },
                            Type::Int(Interval::range(0, Interval::MAX_I64)),
                            None,
                        ));
                    }
                    Type::OwnedBuf => {
                        if let SirExpr::Var(s) = args[0].sir {
                            self.check_linear_alive(s, call_span)?;
                        }
                        return Ok(ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::BufLen,
                                args: vec![args.remove(0).sir],
                            },
                            Type::Int(Interval::range(0, Interval::MAX_I64)),
                            None,
                        ));
                    }
                    Type::Slice { .. } => {
                        return Ok(ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::SliceLen,
                                args: vec![args.remove(0).sir],
                            },
                            Type::Int(Interval::range(0, Interval::MAX_I64)),
                            None,
                        ));
                    }
                    other => {
                        return Err(Diagnostic::error(
                            "E0100",
                            format!("`len(...)` requires array, slice, `str`, or `OwnedBuf`, found `{}`", other.display()),
                            call_span,
                            "has no length",
                        ));
                    }
                }
            }
            StdFn::GetOr => {
                if args.len() != 3 {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`get_or(arr, idx, fallback)` expects 3 arguments",
                        call_span,
                        "expected `(array, index, fallback)`",
                    ));
                }
                let Type::Array(elem_ty, len) = args[0].ty.clone() else {
                    return Err(Diagnostic::error(
                        "E0100",
                        "`get_or` first argument must be an array",
                        call_span,
                        "expected array",
                    ));
                };
                self.verify_type_compat(&elem_ty, &args[2].ty, call_span, "fallback")?;
                if !fallback_pre.is_empty(){
                    let ty=if elem_ty.is_int(){Type::Int(elem_ty.interval().join(args[2].ty.interval()))}else{(*elem_ty).clone()};
                    let target=args.remove(0);let index=args.remove(0);let fallback=args.remove(0);
                    return Ok(self.pending_fallback_read(target,index,fallback,fallback_pre,Some(len),ty));
                }
                if args.iter().all(|a| a.comptime.is_some()) {
                    let cargs: Vec<ComptimeVal> =
                        args.iter().map(|a| a.comptime.clone().unwrap()).collect();
                    if let Some(cv) = StdFn::GetOr.eval_comptime(&cargs) {
                        let sir = self.comptime_val_to_sir(&cv);
                        return Ok(ExprOut::simple(sir, cv.to_type(), Some(cv)));
                    }
                }
                if !matches!(args[0].sir,SirExpr::Var(_)){self.snapshot_pending_operand(&mut args[0]);}
                let SirExpr::Var(base_slot)=args[0].sir else{unreachable!()};
                let joined_ty = if elem_ty.is_int() {
                    Type::Int(elem_ty.interval().join(args[2].ty.interval()))
                } else {
                    (*elem_ty).clone()
                };
                return Ok(ExprOut::simple(
                    SirExpr::SafeGetOr {
                        base_slot,
                        len,
                        idx: Box::new(args[1].sir.clone()),
                        fallback: Box::new(args[2].sir.clone()),
                    },
                    joined_ty,
                    None,
                ));
            }
            StdFn::EmptyBuf => {
                return Ok(ExprOut::simple(SirExpr::StdCall {func:StdFn::EmptyBuf,args:vec![]},Type::OwnedBuf,None));
            }
            StdFn::TryResizeBuf => {
                let valid_status=args.get(2).is_some_and(|a|matches!(&a.ty,Type::Slice {elem,mutable:true} if matches!(elem.as_ref(),Type::Int(_))));
                if args.len()!=3 || !matches!(args[0].ty,Type::OwnedBuf) || !args[1].ty.is_int() || !valid_status {
                    return Err(Diagnostic::error("E0113","try_resize_buf expects (OwnedBuf, int, &mut [int])",call_span,"invalid transactional resize operands"));
                }
                self.consume_linear_expr(&args[0].sir,&args[0].ty,call_span)?;
                return Ok(ExprOut::simple(SirExpr::StdCall {func:StdFn::TryResizeBuf,args:args.into_iter().map(|a|a.sir).collect()},Type::OwnedBuf,None));
            }
            StdFn::AllocBuf => {
                if args.len() != 1 || !args[0].ty.is_int() {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`alloc_buf(len)` expects 1 positive `int` capacity",
                        call_span,
                        "expected `(len: int[1..MAX])`",
                    ));
                }
                if args[0].ty.interval().lo <= 0 {
                    return Err(Diagnostic::error(
                        "E0103",
                        "`alloc_buf(len)` capacity must be proven `>= 1`",
                        call_span,
                        format!("capacity has range {}", args[0].ty.interval().display()),
                    )
                    .with_fix("pass a positive capacity, e.g. `alloc_buf(64)` or guard `if n >= 1`"));
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::AllocBuf,
                        args: vec![args.remove(0).sir],
                    },
                    Type::OwnedBuf,
                    None,
                ));
            }
            StdFn::FreeBuf => {
                if args.len() != 1 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`free_buf(buf)` expects 1 `OwnedBuf` argument",
                        call_span,
                        "expected `OwnedBuf`",
                    ));
                }
                self.consume_linear_expr(&args[0].sir, &args[0].ty, call_span)?;
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::FreeBuf,
                        args: vec![args.remove(0).sir],
                    },
                    Type::Void,
                    None,
                ));
            }
            StdFn::BufWrite => {
                if args.len() != 3 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`buf_write(buf, idx, val)` expects `(OwnedBuf, int, int)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::BufWrite,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::Void,
                    None,
                ));
            }
            StdFn::BufRead => {
                if args.len() != 3 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`buf_read(buf, idx, fallback)` expects `(OwnedBuf, int, int)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                if !fallback_pre.is_empty(){let target=args.remove(0);let index=args.remove(0);let fallback=args.remove(0);return Ok(self.pending_fallback_read(target,index,fallback,fallback_pre,None,Type::int()));}
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::BufRead,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::int(),
                    None,
                ));
            }
            StdFn::BufLen => {
                if args.len() != 1 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`buf_len(buf)` expects `(OwnedBuf)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::BufLen,
                        args: vec![args.remove(0).sir],
                    },
                    Type::Int(Interval::range(1, Interval::MAX_I64)),
                    None,
                ));
            }
            StdFn::SliceFromBuf => {
                if args.len() != 2 || !matches!(args[0].ty, Type::OwnedBuf) || !args[1].ty.is_int()
                {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`buf_slice(buf, len)` expects `(OwnedBuf, int)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::SliceFromBuf,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::Slice {
                        elem: Box::new(Type::int()),
                        mutable: true,
                    },
                    None,
                ));
            }
            StdFn::BufFill => {
                if (args.len() != 2 && args.len() != 4) || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`buf_fill` expects `(buf, val)` or `(buf, off, count, val)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                let sir_args = if args.len() == 2 {
                    let b = args[0].sir.clone();
                    let val = args.pop().unwrap().sir;
                    vec![
                        b.clone(),
                        SirExpr::Int(0),
                        SirExpr::StdCall {
                            func: StdFn::BufLen,
                            args: vec![b],
                        },
                        val,
                    ]
                } else {
                    args.into_iter().map(|a| a.sir).collect()
                };
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::BufFill,
                        args: sir_args,
                    },
                    Type::Void,
                    None,
                ));
            }
            StdFn::BufCopy => {
                if args.len() == 2 {
                    if !matches!(args[0].ty, Type::OwnedBuf) || !matches!(args[1].ty, Type::OwnedBuf)
                    {
                        return Err(Diagnostic::error(
                            "E0113",
                            "`buf_copy(dst, src)` expects `(OwnedBuf, OwnedBuf)`",
                            call_span,
                            "invalid arguments",
                        ));
                    }
                    if let SirExpr::Var(s0) = args[0].sir {
                        self.check_linear_alive(s0, call_span)?;
                    }
                    if let SirExpr::Var(s1) = args[1].sir {
                        self.check_linear_alive(s1, call_span)?;
                    }
                    let src = args.pop().unwrap().sir;
                    let dst = args.pop().unwrap().sir;
                    return Ok(ExprOut::simple(
                        SirExpr::StdCall {
                            func: StdFn::BufCopy,
                            args: vec![
                                dst,
                                SirExpr::Int(0),
                                src.clone(),
                                SirExpr::Int(0),
                                SirExpr::StdCall {
                                    func: StdFn::BufLen,
                                    args: vec![src],
                                },
                            ],
                        },
                        Type::Void,
                        None,
                    ));
                }
                if args.len() != 5
                    || !matches!(args[0].ty, Type::OwnedBuf)
                    || !matches!(args[2].ty, Type::OwnedBuf)
                {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`buf_copy` expects `(dst, src)` or `(dst, dst_off, src, src_off, count)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s0) = args[0].sir {
                    self.check_linear_alive(s0, call_span)?;
                }
                if let SirExpr::Var(s2) = args[2].sir {
                    self.check_linear_alive(s2, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::BufCopy,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::Void,
                    None,
                ));
            }
            StdFn::AtomicLoad => {
                if args.len() != 2 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`atomic_load(buf, idx)` expects `(OwnedBuf, int)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::AtomicLoad,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::int(),
                    None,
                ));
            }
            StdFn::AtomicStore => {
                if args.len() != 3 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`atomic_store(buf, idx, val)` expects `(OwnedBuf, int, int)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::AtomicStore,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::Void,
                    None,
                ));
            }
            StdFn::AtomicFetchAdd => {
                if args.len() != 3 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`atomic_fetch_add(buf, idx, delta)` expects `(OwnedBuf, int, int)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::AtomicFetchAdd,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::int(),
                    None,
                ));
            }
            StdFn::AtomicCas => {
                if args.len() != 4 || !matches!(args[0].ty, Type::OwnedBuf) {
                    return Err(Diagnostic::error(
                        "E0113",
                        "`atomic_cas(buf, idx, expected, desired)` expects `(OwnedBuf, int, int, int)`",
                        call_span,
                        "invalid arguments",
                    ));
                }
                if let SirExpr::Var(s) = args[0].sir {
                    self.check_linear_alive(s, call_span)?;
                }
                return Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::AtomicCas,
                        args: args.into_iter().map(|a| a.sir).collect(),
                    },
                    Type::int(),
                    None,
                ));
            }
            StdFn::ArraySum => {
                if args.len() == 1 {
                    if let Type::Slice { ref elem, .. } = args[0].ty {
                        if !elem.is_int() {
                            return Err(Diagnostic::error(
                                "E0100",
                                format!("`sum(slice)` requires integer slice, found `{}`", args[0].ty.display()),
                                call_span,
                                "expected integer slice",
                            ));
                        }
                        let elem_size = elem.byte_size(&self.structs) as u8;
                        let (signed, bits) = match **elem {
                            Type::BitInt { signed, bits } => (signed, bits),
                            Type::Bool => (false, 1),
                            _ => (true, 64),
                        };
                        return Ok(ExprOut::simple(
                            SirExpr::StdCall {
                                func: StdFn::SliceSum {
                                    elem_size,
                                    signed,
                                    bits,
                                },
                                args: vec![args.remove(0).sir],
                            },
                            Type::int(),
                            None,
                        ));
                    }
                }
            }
            _ => {}
        }

        // General Comptime evaluation for any pure std function!
        if func.is_pure() && args.iter().all(|a| a.comptime.is_some()) {
            let ct_args: Vec<ComptimeVal> =
                args.iter().map(|a| a.comptime.clone().unwrap()).collect();
            if let Some(cv) = func.eval_comptime(&ct_args) {
                let sir = self.comptime_val_to_sir(&cv);
                let ty = cv.to_type();
                self.report.comptime_folds += 1;
                return Ok(ExprOut::simple(sir, ty, Some(cv)));
            }
        }

        if func==StdFn::Utf8IsValid {
            if args.len()!=1 || !matches!(args[0].ty,Type::Str) {return Err(Diagnostic::error("E0100","utf8_is_valid expects one str",call_span,"invalid UTF-8 validator operand"));}
            if self.loaded_std_modules.insert("$runtime.utf8") {
                self.with_saved_fn_state(include_str!("../runtime/host/utf8.gld"),|this| {
                    while this.lexer.peek()?.kind!=TokenKind::Eof {this.parse_top_level()?;}Ok(())
                })?;
            }
            return Ok(ExprOut::simple(SirExpr::Call {func_name:"__golda_utf8_validate".to_string(),args:args.into_iter().map(|a|a.sir).collect()},Type::Bool,None));
        }

        let arg_ivs: Vec<Interval> = args.iter().map(|a| a.ty.interval()).collect();
        let ret_ty = match func {
            StdFn::PrintInt
            | StdFn::PrintHex
            | StdFn::PrintBool
            | StdFn::PrintJsonKvInt
            | StdFn::PrintJsonKvStr
            | StdFn::Exit
            | StdFn::Fence
            | StdFn::SpinLoopHint
            | StdFn::AtomicStore
            | StdFn::BufCopy
            | StdFn::BufFill
            | StdFn::ArraySort
            | StdFn::ArrayReverse
            | StdFn::Assert
            | StdFn::AssertEq
            | StdFn::AssertNe => Type::Void,
            StdFn::IsPrime
            | StdFn::IsPowerOfTwo
            | StdFn::StrEq
            | StdFn::StrEqIgnoreCase
            | StdFn::StrStartsWith
            | StdFn::StrEndsWith
            | StdFn::StrContains
            | StdFn::StrIsAscii
            | StdFn::Utf8IsValid
            | StdFn::FileExists
            | StdFn::WriteFile
            | StdFn::ArrayContains
            | StdFn::ConstantTimeEq => Type::Bool,
            StdFn::BytesAsStr | StdFn::HostEnvAt | StdFn::HostArgAt | StdFn::StrSlice | StdFn::StrTrim => Type::Str,
            StdFn::Fma => {
                let max_ulp = args
                    .iter()
                    .filter_map(|a| match a.ty {
                        Type::Float(u) => Some(u),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0);
                Type::Float(max_ulp)
            }
            StdFn::Fsqrt
            | StdFn::Fabs
            | StdFn::Ffloor
            | StdFn::Fceil
            | StdFn::Ftrunc
            | StdFn::Fround
            | StdFn::Fmin
            | StdFn::Fmax
            | StdFn::Copysign
            | StdFn::BitsToFloat
            | StdFn::IntToFloat
            | StdFn::StrParseFloat => Type::Float(0),
            StdFn::RsqrtFast => Type::Float(0), // Strict RN(1 / RN(sqrt(x))), not an assumed global approximation refinement.
            StdFn::BlackBox => args.first().map(|a| a.ty.clone()).unwrap_or_else(Type::int),
            _ => Type::Int(func.result_interval(&arg_ivs)),
        };

        // Lower hardware/branchless intrinsics directly to dedicated SIR nodes so superoptimizer fuses them!
        let mut sir_args: Vec<SirExpr> = args.into_iter().map(|a| a.sir).collect();
        let sir = match func {
            StdFn::Fma if sir_args.len() == 3 => {
                let c = sir_args.pop().unwrap();
                let b = sir_args.pop().unwrap();
                let a = sir_args.pop().unwrap();
                self.report.fma_contractions += 1;
                SirExpr::Fma {
                    a: Box::new(a),
                    b: Box::new(b),
                    c: Box::new(c),
                }
            }
            StdFn::Popcnt if sir_args.len() == 1 => SirExpr::Popcnt(Box::new(sir_args.remove(0))),
            StdFn::Ctz if sir_args.len() == 1 => SirExpr::Tzcnt(Box::new(sir_args.remove(0))),
            StdFn::Clz if sir_args.len() == 1 => SirExpr::Lzcnt(Box::new(sir_args.remove(0))),
            StdFn::Bswap if sir_args.len() == 1 => SirExpr::Bswap(Box::new(sir_args.remove(0))),
            StdFn::Rotl if sir_args.len() == 2 => {
                let b = sir_args.pop().unwrap();
                let a = sir_args.pop().unwrap();
                SirExpr::Rotl(Box::new(a), Box::new(b))
            }
            StdFn::Rotr if sir_args.len() == 2 => {
                let b = sir_args.pop().unwrap();
                let a = sir_args.pop().unwrap();
                SirExpr::Rotr(Box::new(a), Box::new(b))
            }
            StdFn::Abs if sir_args.len() == 1 => SirExpr::Abs(Box::new(sir_args.remove(0))),
            StdFn::Min if sir_args.len() == 2 => {
                let b = sir_args.pop().unwrap();
                let a = sir_args.pop().unwrap();
                SirExpr::Min(Box::new(a), Box::new(b))
            }
            StdFn::Max if sir_args.len() == 2 => {
                let b = sir_args.pop().unwrap();
                let a = sir_args.pop().unwrap();
                SirExpr::Max(Box::new(a), Box::new(b))
            }
            StdFn::Clamp if sir_args.len() == 3 => {
                let hi = sir_args.pop().unwrap();
                let lo = sir_args.pop().unwrap();
                let v = sir_args.pop().unwrap();
                SirExpr::Clamp(Box::new(v), Box::new(lo), Box::new(hi))
            }
            _ => SirExpr::StdCall {
                func,
                args: sir_args,
            },
        };

        Ok(ExprOut::simple(sir, ret_ty, None))
    }

    fn lower_print_args(&mut self, args: Vec<ExprOut>, newline: bool, is_err: bool) -> SirExpr {
        // Variadic `print(a, b, c)` / `println(a, b, c)` supporting str, int, bool, enum seamlessly!
        let func = if is_err {
            StdFn::Eprintln
        } else if newline {
            StdFn::Println
        } else {
            StdFn::Print
        };
        let mut flat = Vec::with_capacity(args.len() * 2);
        for a in args {
            // Tag each argument with a compile-time type tag: 0 = int, 1 = str, 2 = bool, 3 = float
            let tag = match a.ty {
                Type::Str => 1i64,
                Type::Bool => 2i64,
                Type::Float(_) | Type::F32 => 3i64,
                _ => 0i64,
            };
            flat.push(SirExpr::Int(tag));
            flat.push(a.sir);
        }
        SirExpr::StdCall { func, args: flat }
    }

    fn parse_hw_dma_std_call(&mut self, func: StdFn, span: Span) -> Result<ExprOut, Diagnostic> {
        self.expect(&TokenKind::LParen, "`(`")?;
        match func {
            StdFn::DeviceClaim => {
                let tok = self.lexer.next_token()?;
                let dev_name = match tok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0503",
                            "`claim_device(DeviceName)` expects a declared `device` identifier",
                            tok.span,
                            "expected `device` name",
                        ));
                    }
                };
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                let Some(dev) = self.devices.iter().find(|d| d.name == dev_name).cloned() else {
                    return Err(Diagnostic::error(
                        "E0503",
                        format!("unknown hardware `device {dev_name}` in `claim_device`"),
                        call_span,
                        "device is not declared",
                    )
                    .with_fix(format!(
                        "declare `device {dev_name} @ 0x... .. 0x... {{ ... }}` at top level before claiming it"
                    )));
                };
                if !self.claimed_devices.insert(dev_name.clone()) {
                    return Err(Diagnostic::error(
                        "E0503",
                        format!(
                            "hardware device `{dev_name}` is already claimed; exclusive single-claim capability forbids concurrent driver aliasing"
                        ),
                        call_span,
                        "duplicate `claim_device` while capability is still active",
                    )
                    .with_why(
                        "In Rust, two drivers can fabricate aliasing raw MMIO pointers to the same peripheral via `unsafe`. Golda enforces linear single-claim peripheral capabilities (`0% unsafe`).",
                    )
                    .with_fix(format!(
                        "pass the existing `{dev_name}` capability or call `release_device(...)` before re-claiming `{dev_name}`"
                    )));
                }
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DeviceClaim,
                        args: vec![SirExpr::Int(dev.base_addr as i64)],
                    },
                    Type::DeviceCap(dev_name),
                    None,
                ))
            }
            StdFn::DeviceRelease => {
                let cap = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                let Type::DeviceCap(dev_name) = &cap.ty else {
                    return Err(Diagnostic::error(
                        "E0503",
                        format!(
                            "`release_device(dev)` expects a linear `device` capability, found `{}`",
                            cap.ty.display()
                        ),
                        call_span,
                        "expected `device` capability",
                    ));
                };
                self.consume_linear_expr(&cap.sir, &cap.ty, call_span)?;
                self.claimed_devices.remove(dev_name);
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DeviceRelease,
                        args: vec![cap.sir],
                    },
                    Type::Void,
                    None,
                ))
            }
            StdFn::MmioRead => {
                let cap = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,` after device capability in `mmio_read(dev, REG)`")?;
                let rtok = self.lexer.next_token()?;
                let reg_name = match rtok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0504",
                            "`mmio_read(dev, REG)` expects a register identifier or string literal as 2nd argument",
                            rtok.span,
                            "expected register name",
                        ));
                    }
                };
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);

                let Type::DeviceCap(ref dev_name) = cap.ty else {
                    return Err(Diagnostic::error(
                        "E0503",
                        format!(
                            "`mmio_read(dev, {reg_name})` expects a linear `device` capability as 1st argument, found `{}`",
                            cap.ty.display()
                        ),
                        call_span,
                        "expected `device` capability",
                    ));
                };
                if let SirExpr::Var(s) = cap.sir {
                    self.check_linear_alive(s, call_span)?;
                }
                let Some(dev) = self.devices.iter().find(|d| d.name == *dev_name).cloned() else {
                    return Err(Diagnostic::error(
                        "E0503",
                        format!("unknown hardware `device {dev_name}`"),
                        call_span,
                        "device not declared",
                    ));
                };
                let reg = hw_safety::validate_mmio_read(&dev, &reg_name, call_span)?.clone();
                let phys_addr = dev.base_addr + reg.offset;
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::MmioRead,
                        args: vec![
                            cap.sir,
                            SirExpr::Int(phys_addr as i64),
                            SirExpr::Int(reg.byte_width as i64),
                            SirExpr::Int(i64::from(reg.is_signed)),
                        ],
                    },
                    reg.ty,
                    None,
                ))
            }
            StdFn::MmioWrite => {
                let cap = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,` after device capability in `mmio_write(dev, REG, val)`")?;
                let rtok = self.lexer.next_token()?;
                let reg_name = match rtok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0504",
                            "`mmio_write(dev, REG, val)` expects a register identifier or string literal as 2nd argument",
                            rtok.span,
                            "expected register name",
                        ));
                    }
                };
                self.expect(&TokenKind::Comma, "`,` before value in `mmio_write(dev, REG, val)`")?;
                let val = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);

                let Type::DeviceCap(ref dev_name) = cap.ty else {
                    return Err(Diagnostic::error(
                        "E0503",
                        format!(
                            "`mmio_write(dev, {reg_name}, ...)` expects a linear `device` capability as 1st argument, found `{}`",
                            cap.ty.display()
                        ),
                        call_span,
                        "expected `device` capability",
                    ));
                };
                if let SirExpr::Var(s) = cap.sir {
                    self.check_linear_alive(s, call_span)?;
                }
                let Some(dev) = self.devices.iter().find(|d| d.name == *dev_name).cloned() else {
                    return Err(Diagnostic::error(
                        "E0503",
                        format!("unknown hardware `device {dev_name}`"),
                        call_span,
                        "device not declared",
                    ));
                };
                if !val.ty.is_int() {
                    return Err(Diagnostic::error(
                        "E0505",
                        format!(
                            "`mmio_write` value for `{dev_name}.{reg_name}` must be an integer type, found `{}`",
                            val.ty.display()
                        ),
                        call_span,
                        "expected integer register value",
                    ));
                }
                let mut val_iv = match val.comptime {
                    Some(ComptimeVal::Int(v)) => Interval::exact(v),
                    _ => val.ty.interval(),
                };
                if let SirExpr::Binary {
                    op: BinOp::BitAnd,
                    rhs,
                    ..
                } = &val.sir
                {
                    if let SirExpr::Int(mask) = rhs.as_ref() {
                        if *mask >= 0 {
                            val_iv = Interval::range(0, *mask as i128);
                        }
                    }
                }
                let reg = hw_safety::validate_mmio_write(&dev, &reg_name, val_iv, call_span)?
                    .clone();
                let phys_addr = dev.base_addr + reg.offset;
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::MmioWrite,
                        args: vec![
                            cap.sir,
                            SirExpr::Int(phys_addr as i64),
                            SirExpr::Int(reg.byte_width as i64),
                            val.sir,
                        ],
                    },
                    Type::Void,
                    None,
                ))
            }
            StdFn::DmaAlloc => {
                let len = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                if !len.ty.is_int() || len.ty.interval().hi < 1 {
                    return Err(Diagnostic::error(
                        "E0506",
                        "`dma_alloc(len)` expects a positive integer element count (`len >= 1`)",
                        call_span,
                        "invalid DMA buffer capacity",
                    ));
                }
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DmaAlloc,
                        args: vec![len.sir],
                    },
                    Type::DmaBuf,
                    None,
                ))
            }
            StdFn::DmaRead => {
                let buf = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,` in `dma_read(buf, idx, fallback)`")?;
                let idx = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,` in `dma_read(buf, idx, fallback)`")?;
                let fb = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                if matches!(buf.ty, Type::DmaInFlight) {
                    return Err(Diagnostic::error(
                        "E0506",
                        "CPU `dma_read` on in-flight `DmaInFlight` buffer owned by hardware DMA engine",
                        call_span,
                        "CPU/DMA race prevented: buffer is currently `DmaInFlight`",
                    )
                    .with_why(
                        "While a DMA buffer is in-flight (`DmaInFlight`), the hardware DMA engine owns the physical pages. Reading from the CPU causes torn reads and cache-coherency corruption.",
                    )
                    .with_fix("call `let buf = dma_complete(inflight)` before reading with `dma_read`"));
                }
                if !matches!(buf.ty, Type::DmaBuf) || !idx.ty.is_int() || !fb.ty.is_int() {
                    return Err(Diagnostic::error(
                        "E0506",
                        "`dma_read(buf, idx, fallback)` expects `(DmaBuf, int, int)`",
                        call_span,
                        "expected `(DmaBuf, int, int)`",
                    ));
                }
                if let SirExpr::Var(s) = buf.sir {
                    self.check_linear_alive(s, call_span)?;
                }
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DmaRead,
                        args: vec![buf.sir, idx.sir, fb.sir],
                    },
                    Type::int(),
                    None,
                ))
            }
            StdFn::DmaWrite => {
                let buf = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,` in `dma_write(buf, idx, val)`")?;
                let idx = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,` in `dma_write(buf, idx, val)`")?;
                let val = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                if matches!(buf.ty, Type::DmaInFlight) {
                    return Err(Diagnostic::error(
                        "E0506",
                        "CPU `dma_write` on in-flight `DmaInFlight` buffer owned by hardware DMA engine",
                        call_span,
                        "CPU/DMA race prevented: buffer is currently `DmaInFlight`",
                    )
                    .with_why(
                        "Writing from the CPU while a DMA transfer is active (`DmaInFlight`) causes hardware/CPU data races without a single line of warning in C or `unsafe` Rust.",
                    )
                    .with_fix("complete the transfer via `let buf = dma_complete(inflight)` before modifying the buffer"));
                }
                if !matches!(buf.ty, Type::DmaBuf) || !idx.ty.is_int() || !val.ty.is_int() {
                    return Err(Diagnostic::error(
                        "E0506",
                        "`dma_write(buf, idx, val)` expects `(DmaBuf, int, int)`",
                        call_span,
                        "expected `(DmaBuf, int, int)`",
                    ));
                }
                if let SirExpr::Var(s) = buf.sir {
                    self.check_linear_alive(s, call_span)?;
                }
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DmaWrite,
                        args: vec![buf.sir, idx.sir, val.sir],
                    },
                    Type::Void,
                    None,
                ))
            }
            StdFn::DmaSubmit => {
                let buf = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                if matches!(buf.ty, Type::DmaInFlight) {
                    return Err(Diagnostic::error(
                        "E0506",
                        "cannot `dma_submit` a buffer that is already `DmaInFlight`",
                        call_span,
                        "double DMA submission prevented",
                    ));
                }
                if !matches!(buf.ty, Type::DmaBuf) {
                    return Err(Diagnostic::error(
                        "E0506",
                        format!(
                            "`dma_submit(buf)` expects a CPU-owned `DmaBuf`, found `{}`",
                            buf.ty.display()
                        ),
                        call_span,
                        "expected `DmaBuf`",
                    ));
                }
                self.consume_linear_expr(&buf.sir, &buf.ty, call_span)?;
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DmaSubmit,
                        args: vec![buf.sir],
                    },
                    Type::DmaInFlight,
                    None,
                ))
            }
            StdFn::DmaComplete => {
                let inflight = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                if matches!(inflight.ty, Type::DmaBuf) {
                    return Err(Diagnostic::error(
                        "E0506",
                        "cannot `dma_complete` a CPU-owned `DmaBuf` that has not been submitted via `dma_submit`",
                        call_span,
                        "buffer is not `DmaInFlight`",
                    )
                    .with_fix("submit the buffer first via `let xfer = dma_submit(buf)`"));
                }
                if !matches!(inflight.ty, Type::DmaInFlight) {
                    return Err(Diagnostic::error(
                        "E0506",
                        format!(
                            "`dma_complete(xfer)` expects an in-flight `DmaInFlight` handle, found `{}`",
                            inflight.ty.display()
                        ),
                        call_span,
                        "expected `DmaInFlight`",
                    ));
                }
                self.consume_linear_expr(&inflight.sir, &inflight.ty, call_span)?;
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DmaComplete,
                        args: vec![inflight.sir],
                    },
                    Type::DmaBuf,
                    None,
                ))
            }
            StdFn::DmaFree => {
                let buf = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                if matches!(buf.ty, Type::DmaInFlight) {
                    return Err(Diagnostic::error(
                        "E0506",
                        "cannot `dma_free` an active `DmaInFlight` buffer while hardware DMA engine still owns physical memory",
                        call_span,
                        "DMA use-after-free / IOMMU fault prevented",
                    )
                    .with_why(
                        "Freeing a DMA buffer before hardware completion allows the device to overwrite recycled kernel/user pages.",
                    )
                    .with_fix("reclaim CPU ownership via `let buf = dma_complete(xfer)` before calling `dma_free(buf)`"));
                }
                if !matches!(buf.ty, Type::DmaBuf) {
                    return Err(Diagnostic::error(
                        "E0506",
                        format!(
                            "`dma_free(buf)` expects a CPU-owned `DmaBuf`, found `{}`",
                            buf.ty.display()
                        ),
                        call_span,
                        "expected `DmaBuf`",
                    ));
                }
                self.consume_linear_expr(&buf.sir, &buf.ty, call_span)?;
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::DmaFree,
                        args: vec![buf.sir],
                    },
                    Type::Void,
                    None,
                ))
            }
            StdFn::IrqClaim => {
                let tok = self.lexer.next_token()?;
                let ctrl_name = match tok.kind {
                    TokenKind::Ident(s) | TokenKind::Str(s) => s,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0512",
                            "`irq_claim(ControllerName)` expects a declared `irq_controller` identifier",
                            tok.span,
                            "expected `irq_controller` name",
                        ));
                    }
                };
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                let Some(ctrl) = self.irq_controllers.iter().find(|c| c.name == ctrl_name).cloned() else {
                    return Err(Diagnostic::error(
                        "E0512",
                        format!("unknown interrupt controller `{ctrl_name}` in `irq_claim`"),
                        call_span,
                        "controller is not declared",
                    )
                    .with_fix(format!(
                        "declare `irq_controller {ctrl_name} @ 0x... .. 0x... {{ vectors N }}` at top level before claiming it"
                    )));
                };
                if !self.claimed_irq_controllers.insert(ctrl_name.clone()) {
                    return Err(Diagnostic::error(
                        "E0512",
                        format!(
                            "interrupt controller `{ctrl_name}` is already claimed; exclusive single-claim capability forbids concurrent IRQ aliasing"
                        ),
                        call_span,
                        "duplicate `irq_claim` while capability is still active",
                    )
                    .with_why(
                        "In Rust, two drivers can fabricate aliasing raw IRQ controller pointers via `unsafe`. Golda enforces linear single-claim IRQ controller capabilities (`0% unsafe`).",
                    )
                    .with_fix(format!(
                        "pass the existing `{ctrl_name}` capability or call `irq_release(...)` before re-claiming `{ctrl_name}`"
                    )));
                }
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::IrqClaim,
                        args: vec![SirExpr::Int(ctrl.base_addr as i64)],
                    },
                    Type::IrqCap(ctrl_name),
                    None,
                ))
            }
            StdFn::IrqRelease => {
                let cap = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                let Type::IrqCap(ctrl_name) = &cap.ty else {
                    return Err(Diagnostic::error(
                        "E0512",
                        format!(
                            "`irq_release(ctrl)` expects a linear `irq_controller` capability, found `{}`",
                            cap.ty.display()
                        ),
                        call_span,
                        "expected `irq_controller` capability",
                    )
                    .with_fix("pass the capability returned by `irq_claim(...)`, not a raw value"));
                };
                self.consume_linear_expr(&cap.sir, &cap.ty, call_span)?;
                self.claimed_irq_controllers.remove(ctrl_name);
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: StdFn::IrqRelease,
                        args: vec![cap.sir],
                    },
                    Type::Void,
                    None,
                ))
            }
            StdFn::IrqEnable | StdFn::IrqDisable => {
                let is_disable = matches!(func, StdFn::IrqDisable);
                let cap = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,` after controller capability in `irq_*`")?;
                let vec_expr = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                let Type::IrqCap(ref ctrl_name) = cap.ty else {
                    return Err(Diagnostic::error(
                        "E0512",
                        format!(
                            "`irq_{}(ctrl, vector)` expects a linear `irq_controller` capability as 1st argument, found `{}`",
                            if is_disable { "disable" } else { "enable" },
                            cap.ty.display()
                        ),
                        call_span,
                        "expected `irq_controller` capability",
                    )
                    .with_fix("pass the capability returned by `irq_claim(...)` as the 1st argument"));
                };
                if let SirExpr::Var(s) = cap.sir {
                    self.check_linear_alive(s, call_span)?;
                }
                let Some(ctrl) = self.irq_controllers.iter().find(|c| c.name == *ctrl_name).cloned() else {
                    return Err(Diagnostic::error(
                        "E0512",
                        format!("unknown interrupt controller `{ctrl_name}`"),
                        call_span,
                        "controller not declared",
                    ));
                };
                let vector = match vec_expr.comptime {
                    Some(ComptimeVal::Int(v)) => v,
                    _ => {
                        return Err(Diagnostic::error(
                            "E0512",
                            format!(
                                "`irq_{}(ctrl, vector)` vector must be a constant integer literal",
                                if is_disable { "disable" } else { "enable" }
                            ),
                            call_span,
                            "expected a constant vector index",
                        )
                        .with_fix("pass a compile-time constant vector (e.g. `3`)"));
                    }
                };
                hw_safety::validate_irq_vector(&ctrl, vector, call_span)?;
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: if is_disable { StdFn::IrqDisable } else { StdFn::IrqEnable },
                        args: vec![cap.sir, SirExpr::Int(vector)],
                    },
                    Type::Void,
                    None,
                ))
            }
            StdFn::IrqAck | StdFn::IrqPending => {
                let is_pending = matches!(func, StdFn::IrqPending);
                let cap = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?;
                let call_span = span.merge(end.span);
                let Type::IrqCap(ref ctrl_name) = cap.ty else {
                    return Err(Diagnostic::error(
                        "E0512",
                        format!(
                            "`irq_{}(ctrl)` expects a linear `irq_controller` capability, found `{}`",
                            if is_pending { "pending" } else { "ack" },
                            cap.ty.display()
                        ),
                        call_span,
                        "expected `irq_controller` capability",
                    )
                    .with_fix("pass the capability returned by `irq_claim(...)`"));
                };
                if let SirExpr::Var(s) = cap.sir {
                    self.check_linear_alive(s, call_span)?;
                }
                let _ = self.irq_controllers.iter().find(|c| c.name == *ctrl_name);
                let result_ty = if is_pending { Type::Int(Interval::full_i64()) } else { Type::Void };
                Ok(ExprOut::simple(
                    SirExpr::StdCall {
                        func: if is_pending { StdFn::IrqPending } else { StdFn::IrqAck },
                        args: vec![cap.sir],
                    },
                    result_ty,
                    None,
                ))
            }
            _ => unreachable!(),
        }
    }

    // ==================== COMPTIME SIR INTERPRETER (CTFE) ====================

    pub fn eval_named_fn_comptime(
        &self,
        name: &str,
        args: &[ComptimeVal],
        span: Span,
    ) -> Result<ComptimeVal, Diagnostic> {
        if let Some(std_fn) = StdFn::resolve(None, name) {
            if let Some(v) = std_fn.eval_comptime(args) {
                return Ok(v);
            }
        }
        let Some(f) = self.funcs.iter().find(|f| f.name == name) else {
            return Err(Diagnostic::error(
                "E0402",
                format!("function `{name}` is not available for `comptime` evaluation yet"),
                span,
                "define pure helper function before using it at `comptime`",
            ));
        };
        if !f.is_pure {
            return Err(Diagnostic::error(
                "E0301",
                format!("cannot evaluate impure function `{name}` at compile time"),
                span,
                "function performs side effects",
            ));
        }
        let mut fuel = 500_000usize;
        self.eval_sir_fn(f, args, &mut fuel, span)
    }

    /// Comptime-async fold: evaluate an `async fn` call at compile time when all
    /// arguments are compile-time constants and the body is free of real I/O.
    /// Phase-1 futures resolve eagerly, so the resolved value `T` is the future
    /// itself. Returns `None` if the call cannot be folded (non-async callee,
    /// non-constant args, or a body that performs real suspension/I/O).
    fn try_eval_async_call_comptime(
        &self,
        func_name: &str,
        args: &[SirExpr],
        span: Span,
    ) -> Option<ComptimeVal> {
        let f = self.funcs.iter().find(|f| f.name == func_name)?;
        if !f.is_async {
            return None;
        }
        // Evaluate arguments at comptime with a minimal (empty) environment.
        // Non-constant args (e.g. local `Var`s) fail here and skip the fold.
        let mut env = vec![ComptimeVal::Void; 1];
        let mut ct_args = Vec::with_capacity(args.len());
        for a in args {
            let mut fuel = 500_000usize;
            let v = self.eval_sir_expr(a, &mut env, &mut fuel, span).ok()?;
            ct_args.push(v);
        }
        let mut fuel = 500_000usize;
        self.eval_sir_fn(f, &ct_args, &mut fuel, span).ok()
    }

    fn eval_sir_fn(
        &self,
        f: &SirFunc,
        args: &[ComptimeVal],
        fuel: &mut usize,
        span: Span,
    ) -> Result<ComptimeVal, Diagnostic> {
        let _depth = CtfeCallGuard::enter(span)?;
        if args.len() != f.params.len() { return Err(Self::mega_error("E0903", "comptime call arity mismatch", span)); }
        let mut env = vec![ComptimeVal::Void; f.locals.len().max(1)];
        for (i, (_, _, slot)) in f.params.iter().enumerate() {
            if let Some(v) = args.get(i) {
                env[*slot] = v.clone();
            }
        }
        match self.eval_sir_stmts(&f.body, &mut env, fuel, span)? {
            CtFlow::Return(v) => Ok(v),
            _ => Ok(ComptimeVal::Void),
        }
    }

    fn tick_fuel(fuel: &mut usize, span: Span) -> Result<(), Diagnostic> {
        if *fuel == 0 {
            return Err(Diagnostic::error(
                "E0401",
                "`comptime` evaluation exceeded 500,000 deterministic steps",
                span,
                "possible infinite loop or unbounded recursion at compile time",
            )
            .with_fix("ensure your `comptime` loop/recursion has a terminating base case"));
        }
        *fuel -= 1;
        Ok(())
    }

    fn eval_sir_stmts(
        &self,
        stmts: &[SirStmt],
        env: &mut [ComptimeVal],
        fuel: &mut usize,
        span: Span,
    ) -> Result<CtFlow, Diagnostic> {
        for s in stmts {
            Self::tick_fuel(fuel, span)?;
            match s {
                SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
                    let v = self.eval_sir_expr(init, env, fuel, span)?;
                    *env.get_mut(*slot).ok_or_else(|| Self::mega_error("E0903", "invalid comptime assignment slot", span))? = v;
                }
                SirStmt::IndexAssign { base_slot, idx, val } => {
                    let i = self.eval_sir_int(idx, env, fuel, span)?;
                    let v = self.eval_sir_expr(val, env, fuel, span)?;
                    if let ComptimeVal::Array(ref mut arr) = *env.get_mut(*base_slot).ok_or_else(|| Self::mega_error("E0903", "invalid comptime base slot", span))? {
                        if i >= 0 && (i as usize) < arr.len() {
                            arr[i as usize] = v;
                            continue;
                        }
                    }
                    return Err(Self::mega_error("E0903", "invalid comptime indexed write", span));
                }
                SirStmt::FieldAssign {
                    base_slot,
                    offset_slots,
                    val,
                } => {
                    let v = self.eval_sir_expr(val, env, fuel, span)?;
                    if let ComptimeVal::Struct(_, ref mut fs) = *env.get_mut(*base_slot).ok_or_else(|| Self::mega_error("E0903", "invalid comptime base slot", span))? {
                        if let Some(entry) = fs.get_mut(*offset_slots) {
                            entry.1 = v;
                            continue;
                        }
                    }
                    return Err(Self::mega_error("E0903", "invalid comptime field write", span));
                }
                SirStmt::Expr(e) => {
                    let _ = self.eval_sir_expr(e, env, fuel, span)?;
                }
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    if self.eval_sir_bool(cond, env, fuel, span)? {
                        let fl = self.eval_sir_stmts(then_body, env, fuel, span)?;
                        if !matches!(fl, CtFlow::Next) {
                            return Ok(fl);
                        }
                    } else {
                        let fl = self.eval_sir_stmts(else_body, env, fuel, span)?;
                        if !matches!(fl, CtFlow::Next) {
                            return Ok(fl);
                        }
                    }
                }
                SirStmt::While { cond, body } => {
                    while self.eval_sir_bool(cond, env, fuel, span)? {
                        Self::tick_fuel(fuel, span)?;
                        match self.eval_sir_stmts(body, env, fuel, span)? {
                            CtFlow::Next | CtFlow::Continue => {}
                            CtFlow::Break => break,
                            CtFlow::Return(v) => return Ok(CtFlow::Return(v)),
                        }
                    }
                }
                SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body, ..
                } => {
                    let s = self.eval_sir_int(start, env, fuel, span)?;
                    let e = self.eval_sir_int(end, env, fuel, span)?;
                    for iv in s..e {
                        Self::tick_fuel(fuel, span)?;
                        env[*iter_slot] = ComptimeVal::Int(iv);
                        match self.eval_sir_stmts(body, env, fuel, span)? {
                            CtFlow::Next | CtFlow::Continue => {}
                            CtFlow::Break => break,
                            CtFlow::Return(v) => return Ok(CtFlow::Return(v)),
                        }
                    }
                }
                SirStmt::Switch {
                    scrut,
                    cases,
                    default_body,
                } => {
                    let sv = self.eval_sir_int(scrut, env, fuel, span)?;
                    let mut matched = false;
                    for (vals, cb) in cases {
                        if vals.contains(&sv) {
                            matched = true;
                            let fl = self.eval_sir_stmts(cb, env, fuel, span)?;
                            if !matches!(fl, CtFlow::Next) {
                                return Ok(fl);
                            }
                            break;
                        }
                    }
                    if !matched {
                        let fl = self.eval_sir_stmts(default_body, env, fuel, span)?;
                        if !matches!(fl, CtFlow::Next) {
                            return Ok(fl);
                        }
                    }
                }
                SirStmt::Prefetch { .. } => {} // A non-semantic performance hint.
                SirStmt::SimdVecLoop { .. } | SirStmt::TailCallSelf { .. } => {
                    return Err(Self::mega_error("E0903", "unsupported comptime SIR statement", span));
                }
                SirStmt::CfgGraph { entry, blocks } => {
                    if !blocks.is_empty() {
                        let mut cur_bb = *entry;
                        loop {
                            Self::tick_fuel(fuel, span)?;
                            let Some(b) = blocks.iter().find(|b| b.id == cur_bb) else {
                                return Err(Self::mega_error("E0903", "dangling comptime CFG target", span));
                            };
                            match self.eval_sir_stmts(&b.stmts, env, fuel, span)? {
                                CtFlow::Next => {}
                                CtFlow::Break => break,
                                other => return Ok(other),
                            }
                            match &b.term {
                                SirCfgTerm::Jump(dst) => cur_bb = *dst,
                                SirCfgTerm::Branch {
                                    cond,
                                    then_bb,
                                    else_bb,
                                } => {
                                    cur_bb = if self.eval_sir_bool(cond, env, fuel, span)? {
                                        *then_bb
                                    } else {
                                        *else_bb
                                    };
                                }
                                SirCfgTerm::Return(Some(e)) => {
                                    return Ok(CtFlow::Return(
                                        self.eval_sir_expr(e, env, fuel, span)?,
                                    ));
                                }
                                SirCfgTerm::Return(None) => {
                                    return Ok(CtFlow::Return(ComptimeVal::Void));
                                }
                                SirCfgTerm::ExitCfg => break,
                            }
                        }
                    }
                }
                SirStmt::Return(Some(e)) => {
                    return Ok(CtFlow::Return(self.eval_sir_expr(e, env, fuel, span)?));
                }
                SirStmt::Return(None) => return Ok(CtFlow::Return(ComptimeVal::Void)),
                SirStmt::Break => return Ok(CtFlow::Break),
                SirStmt::Continue => return Ok(CtFlow::Continue),
            }
        }
        Ok(CtFlow::Next)
    }

    fn eval_sir_bool(&self,e:&SirExpr,env:&mut [ComptimeVal],fuel:&mut usize,span:Span)->Result<bool,Diagnostic> {
        match self.eval_sir_expr(e,env,fuel,span)? {
            ComptimeVal::Bool(b)=>Ok(b),
            _=>Err(Self::mega_error("E0903", "comptime condition must be bool", span)),
        }
    }

    fn eval_sir_int(
        &self,
        e: &SirExpr,
        env: &mut [ComptimeVal],
        fuel: &mut usize,
        span: Span,
    ) -> Result<i64, Diagnostic> {
        match self.eval_sir_expr(e, env, fuel, span)? {
            ComptimeVal::Int(v) => Ok(v),
            _ => Err(Self::mega_error("E0903", "comptime expected int, refusing an implicit zero", span)),
        }
    }

    fn eval_sir_expr(
        &self,
        e: &SirExpr,
        env: &mut [ComptimeVal],
        fuel: &mut usize,
        span: Span,
    ) -> Result<ComptimeVal, Diagnostic> {
        Self::tick_fuel(fuel, span)?;
        match e {
            SirExpr::Int(v) => Ok(ComptimeVal::Int(*v)),
            SirExpr::FloatBits(b) => Ok(ComptimeVal::FloatBits(*b)),
            SirExpr::Bool(b) => Ok(ComptimeVal::Bool(*b)),
            SirExpr::StrId(id) => self.strings.get(*id).cloned().map(ComptimeVal::Str)
                .ok_or_else(|| Self::mega_error("E0903", "invalid comptime string index", span)),
            SirExpr::Var(slot) => match env.get(*slot) {
                Some(v) if !matches!(v,ComptimeVal::Void) => Ok(v.clone()),
                _ => Err(Self::mega_error("E0903", "comptime read of uninitialized or invalid slot", span)),
            },
            SirExpr::Await { future_slot } => match env.get(*future_slot) {
                Some(v) if !matches!(v,ComptimeVal::Void) => Ok(v.clone()),
                _ => Err(Self::mega_error("E0903", "comptime await of an unresolved future", span)),
            },
            SirExpr::Unary { op, expr } => {
                let v = self.eval_sir_expr(expr, env, fuel, span)?;
                Ok(match (op, v) {
                    (UnaryOp::Neg, ComptimeVal::Int(i)) => ComptimeVal::Int(i.wrapping_neg()),
                    (UnaryOp::BitNot, ComptimeVal::Int(i)) => ComptimeVal::Int(!i),
                    (UnaryOp::Not, ComptimeVal::Bool(b)) => ComptimeVal::Bool(!b),
                    _ => return Err(Self::mega_error("E0903", "invalid comptime unary operand", span)),
                })
            }
            SirExpr::Binary { op, lhs, rhs, .. } => {
                let l = self.eval_sir_expr(lhs, env, fuel, span)?;
                if matches!((op, &l), (BinOp::And, ComptimeVal::Bool(false)) | (BinOp::Or, ComptimeVal::Bool(true))) { return Ok(l); }
                let r = self.eval_sir_expr(rhs, env, fuel, span)?;
                Ok(match (l, r) {
                    (ComptimeVal::Int(a), ComptimeVal::Int(b)) => match op {
                        BinOp::Add => ComptimeVal::Int(a.wrapping_add(b)),
                        BinOp::Sub => ComptimeVal::Int(a.wrapping_sub(b)),
                        BinOp::Mul => ComptimeVal::Int(a.wrapping_mul(b)),
                        BinOp::SafeDiv => ComptimeVal::Int(if b == 0 || (a == i64::MIN && b == -1) { 0 } else { a / b }),
                        BinOp::Div | BinOp::Rem => {
                            if b == 0 { return Err(Self::mega_error("E0903", "division by zero in comptime SIR", span)); }
                            let value = if *op == BinOp::Div { a.checked_div(b) } else { a.checked_rem(b) }
                                .ok_or_else(|| Self::mega_error("E0903", "signed division overflow in comptime SIR", span))?;
                            ComptimeVal::Int(value)
                        }
                        BinOp::BitAnd => ComptimeVal::Int(a & b),
                        BinOp::BitOr => ComptimeVal::Int(a | b),
                        BinOp::BitXor => ComptimeVal::Int(a ^ b),
                        BinOp::Shl => ComptimeVal::Int(a.wrapping_shl(b as u32)),
                        BinOp::Shr => ComptimeVal::Int(a.wrapping_shr(b as u32)),
                        BinOp::Eq => ComptimeVal::Bool(a == b),
                        BinOp::Ne => ComptimeVal::Bool(a != b),
                        BinOp::Lt => ComptimeVal::Bool(a < b),
                        BinOp::Le => ComptimeVal::Bool(a <= b),
                        BinOp::Gt => ComptimeVal::Bool(a > b),
                        BinOp::Ge => ComptimeVal::Bool(a >= b),
                        _ => return Err(Self::mega_error("E0903", "unsupported comptime operands/operator", span)),
                    },
                    (ComptimeVal::Bool(a), ComptimeVal::Bool(b)) => match op {
                        BinOp::And => ComptimeVal::Bool(a && b),
                        BinOp::Or => ComptimeVal::Bool(a || b),
                        BinOp::Eq => ComptimeVal::Bool(a == b),
                        BinOp::Ne => ComptimeVal::Bool(a != b),
                        _ => return Err(Self::mega_error("E0903", "unsupported comptime boolean operator", span)),
                    },
                    _ => return Err(Self::mega_error("E0903", "unsupported comptime operands/operator", span)),
                })
            }
            SirExpr::FloatBin { op, lhs, rhs, .. } => {
                let l = self.eval_sir_expr(lhs, env, fuel, span)?;
                let r = self.eval_sir_expr(rhs, env, fuel, span)?;
                if let (ComptimeVal::FloatBits(ab), ComptimeVal::FloatBits(bb)) = (l, r) {
                    let a = f64::from_bits(ab);
                    let b = f64::from_bits(bb);
                    return Ok(match op {
                        BinOp::Add => ComptimeVal::FloatBits((a + b).to_bits()),
                        BinOp::Sub => ComptimeVal::FloatBits((a - b).to_bits()),
                        BinOp::Mul => ComptimeVal::FloatBits((a * b).to_bits()),
                        BinOp::Div => ComptimeVal::FloatBits((a / b).to_bits()),
                        BinOp::Eq => ComptimeVal::Bool(a == b),
                        BinOp::Ne => ComptimeVal::Bool(a != b),
                        BinOp::Lt => ComptimeVal::Bool(a < b),
                        BinOp::Le => ComptimeVal::Bool(a <= b),
                        BinOp::Gt => ComptimeVal::Bool(a > b),
                        BinOp::Ge => ComptimeVal::Bool(a >= b),
                        _ => return Err(Self::mega_error("E0903", "unsupported comptime float operator", span)),
                    });
                }
                Err(Self::mega_error("E0903", "invalid comptime float operands", span))
            }
            SirExpr::Fma { a, b, c } => {
                let av = self.eval_sir_expr(a, env, fuel, span)?;
                let bv = self.eval_sir_expr(b, env, fuel, span)?;
                let cv = self.eval_sir_expr(c, env, fuel, span)?;
                if let (
                    ComptimeVal::FloatBits(ab),
                    ComptimeVal::FloatBits(bb),
                    ComptimeVal::FloatBits(cb),
                ) = (av, bv, cv)
                {
                    let res = f64::from_bits(ab).mul_add(f64::from_bits(bb), f64::from_bits(cb));
                    return Ok(ComptimeVal::FloatBits(res.to_bits()));
                }
                Err(Self::mega_error("E0903", "invalid comptime float operands", span))
            }
            SirExpr::RuntimeDivMagic {
                dividend, divisor, ..
            } => {
                let x = self.eval_sir_int(dividend, env, fuel, span)?;
                let d = self.eval_sir_int(divisor, env, fuel, span)?;
                Ok(ComptimeVal::Int(if d == 0 { 0 } else { x.wrapping_div(d) }))
            }
            SirExpr::Popcnt(x) => Ok(ComptimeVal::Int(
                (self.eval_sir_int(x, env, fuel, span)? as u64).count_ones() as i64,
            )),
            SirExpr::Tzcnt(x) => Ok(ComptimeVal::Int(
                (self.eval_sir_int(x, env, fuel, span)? as u64).trailing_zeros() as i64,
            )),
            SirExpr::Lzcnt(x) => Ok(ComptimeVal::Int(
                (self.eval_sir_int(x, env, fuel, span)? as u64).leading_zeros() as i64,
            )),
            SirExpr::Bswap(x) => Ok(ComptimeVal::Int(
                (self.eval_sir_int(x, env, fuel, span)? as u64).swap_bytes() as i64,
            )),
            SirExpr::Rotl(a, b) => {
                let av = self.eval_sir_int(a, env, fuel, span)? as u64;
                let bv = self.eval_sir_int(b, env, fuel, span)? as u32;
                Ok(ComptimeVal::Int(av.rotate_left(bv) as i64))
            }
            SirExpr::Rotr(a, b) => {
                let av = self.eval_sir_int(a, env, fuel, span)? as u64;
                let bv = self.eval_sir_int(b, env, fuel, span)? as u32;
                Ok(ComptimeVal::Int(av.rotate_right(bv) as i64))
            }
            SirExpr::Abs(x) => Ok(ComptimeVal::Int(
                self.eval_sir_int(x, env, fuel, span)?.wrapping_abs(),
            )),
            SirExpr::Min(a, b) => Ok(ComptimeVal::Int(
                self.eval_sir_int(a, env, fuel, span)?
                    .min(self.eval_sir_int(b, env, fuel, span)?),
            )),
            SirExpr::Max(a, b) => Ok(ComptimeVal::Int(
                self.eval_sir_int(a, env, fuel, span)?
                    .max(self.eval_sir_int(b, env, fuel, span)?),
            )),
            SirExpr::Clamp(v, lo, hi) => {
                let vv = self.eval_sir_int(v, env, fuel, span)?;
                let lov = self.eval_sir_int(lo, env, fuel, span)?;
                let hiv = self.eval_sir_int(hi, env, fuel, span)?;
                Ok(ComptimeVal::Int(vv.max(lov).min(hiv)))
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                if self.eval_sir_bool(cond, env, fuel, span)? {
                    self.eval_sir_expr(then_val, env, fuel, span)
                } else {
                    self.eval_sir_expr(else_val, env, fuel, span)
                }
            }
            SirExpr::ClosedFormLinearSum {
                start,
                end,
                coeff_a,
                coeff_b,
            } => {
                let s = self.eval_sir_int(start, env, fuel, span)? as i128;
                let en = self.eval_sir_int(end, env, fuel, span)? as i128;
                if en <= s {
                    return Ok(ComptimeVal::Int(0));
                }
                let cnt = en - s;
                let sum_i = cnt * (s + en - 1) / 2;
                let total = (*coeff_a as i128).checked_mul(sum_i)
                    .and_then(|a| (*coeff_b as i128).checked_mul(cnt).and_then(|b| a.checked_add(b)))
                    .ok_or_else(|| Self::mega_error("E0903", "comptime closed-form arithmetic exceeds i128", span))?;
                Ok(ComptimeVal::Int(total as i64))
            }
            SirExpr::ClosedFormSquareSum { end } => {
                let n = self.eval_sir_int(end, env, fuel, span)? as i128;
                if n <= 1 {
                    return Ok(ComptimeVal::Int(0));
                }
                let m = n - 1;
                // Divide exact factors before multiplication, then reject a host-domain overflow.
                let mut factors = [m,m+1,2*m+1];
                for d in [2,3] { if let Some(x) = factors.iter_mut().find(|x| **x % d == 0) { *x /= d; } }
                let total = factors[0].checked_mul(factors[1]).and_then(|v| v.checked_mul(factors[2]))
                    .ok_or_else(|| Self::mega_error("E0903", "comptime square sum exceeds i128", span))?;
                Ok(ComptimeVal::Int(total as i64))
            }
            SirExpr::ClosedFormXorZeroToN { end } => {
                let n = self.eval_sir_int(end, env, fuel, span)?;
                if n <= 0 {
                    return Ok(ComptimeVal::Int(0));
                }
                let m = n - 1;
                let res = match m & 3 {
                    0 => m,
                    1 => 1,
                    2 => m + 1,
                    _ => 0,
                };
                Ok(ComptimeVal::Int(res))
            }
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => {
                let b = match base {
                    Some(be) => self.eval_sir_int(be, env, fuel, span)?,
                    None => 0,
                };
                let i = self.eval_sir_int(index, env, fuel, span)?;
                Ok(ComptimeVal::Int(
                    b.wrapping_add(i.wrapping_mul(*scale as i64))
                        .wrapping_add(*disp as i64),
                ))
            }
            SirExpr::ArrayLit { elems, .. } => {
                let mut out = Vec::with_capacity(elems.len());
                for el in elems {
                    out.push(self.eval_sir_expr(el, env, fuel, span)?);
                }
                Ok(ComptimeVal::Array(out))
            }
            SirExpr::ArrayRepeat { val, len, .. } => {
                let v = self.eval_sir_expr(val, env, fuel, span)?;
                Ok(ComptimeVal::Array(vec![v; *len]))
            }
            SirExpr::Index { base_slot, idx, .. } => {
                let i = self.eval_sir_int(idx, env, fuel, span)?;
                if let ComptimeVal::Array(ref arr) = *env.get_mut(*base_slot).ok_or_else(|| Self::mega_error("E0903", "invalid comptime base slot", span))? {
                    if i >= 0 && (i as usize) < arr.len() {
                        return Ok(arr[i as usize].clone());
                    }
                }
                Err(Self::mega_error("E0903", "comptime array index outside initialized storage", span))
            }
            SirExpr::SafeGetOr {
                base_slot,
                idx,
                fallback,
                ..
            } => {
                let i = self.eval_sir_int(idx, env, fuel, span)?;
                if let ComptimeVal::Array(ref arr) = *env.get_mut(*base_slot).ok_or_else(|| Self::mega_error("E0903", "invalid comptime base slot", span))? {
                    if i >= 0 && (i as usize) < arr.len() {
                        return Ok(arr[i as usize].clone());
                    }
                }
                if !matches!(env.get(*base_slot),Some(ComptimeVal::Array(_))) {
                    return Err(Self::mega_error("E0903", "invalid comptime get_or base", span));
                }
                self.eval_sir_expr(fallback, env, fuel, span)
            }
            SirExpr::StructLit { fields, .. } => {
                let mut fs = Vec::with_capacity(fields.len());
                for (k, fe) in fields.iter().enumerate() {
                    fs.push((format!("{k}"), self.eval_sir_expr(fe, env, fuel, span)?));
                }
                Ok(ComptimeVal::Struct(String::new(), fs))
            }
            SirExpr::FieldLoad {
                base_slot,
                offset_slots,
            } => {
                if let ComptimeVal::Struct(_, ref fs) = *env.get_mut(*base_slot).ok_or_else(|| Self::mega_error("E0903", "invalid comptime base slot", span))? {
                    if let Some((_, v)) = fs.get(*offset_slots) {
                        return Ok(v.clone());
                    }
                }
                Err(Self::mega_error("E0903", "invalid comptime field load", span))
            }
            SirExpr::StdCall { func, args } => {
                let mut ev = Vec::with_capacity(args.len());
                for a in args {
                    ev.push(self.eval_sir_expr(a, env, fuel, span)?);
                }
                func.eval_comptime(&ev).ok_or_else(|| {
                    Diagnostic::error(
                        "E0402",
                        format!("cannot evaluate `{func:?}` at compile time"),
                        span,
                        "runtime-only std function",
                    )
                })
            }
            SirExpr::Call { func_name, args } => {
                let mut ev = Vec::with_capacity(args.len());
                for a in args {
                    ev.push(self.eval_sir_expr(a, env, fuel, span)?);
                }
                let Some(f) = self.funcs.iter().find(|f| f.name == *func_name) else {
                    return Err(Diagnostic::error(
                        "E0402",
                        format!("function `{func_name}` not yet compiled for `comptime`"),
                        span,
                        "",
                    ));
                };
                self.eval_sir_fn(f, &ev, fuel, span)
            }
            SirExpr::ParReduce {
                iter_slot,
                start,
                end,
                init,
                op,
                body_expr,
            } => {
                let s = self.eval_sir_int(start, env, fuel, span)?;
                let en = self.eval_sir_int(end, env, fuel, span)?;
                let mut acc = self.eval_sir_int(init, env, fuel, span)?;
                for iv in s..en {
                    env[*iter_slot] = ComptimeVal::Int(iv);
                    let v = self.eval_sir_int(body_expr, env, fuel, span)?;
                    acc = match op {
                        ReduceOp::Add => acc.wrapping_add(v),
                        ReduceOp::Mul => acc.wrapping_mul(v),
                        ReduceOp::BitXor => acc ^ v,
                        ReduceOp::BitAnd => acc & v,
                        ReduceOp::BitOr => acc | v,
                        ReduceOp::Min => acc.min(v),
                        ReduceOp::Max => acc.max(v),
                    };
                }
                Ok(ComptimeVal::Int(acc))
            }
            SirExpr::AndNot(a, b) => {
                let va = self.eval_sir_int(a, env, fuel, span)?;
                let vb = self.eval_sir_int(b, env, fuel, span)?;
                Ok(ComptimeVal::Int((!va) & vb))
            }
            SirExpr::Blsr(a) => {
                let va = self.eval_sir_int(a, env, fuel, span)?;
                Ok(ComptimeVal::Int(va & va.wrapping_sub(1)))
            }
            SirExpr::Blsi(a) => {
                let va = self.eval_sir_int(a, env, fuel, span)?;
                Ok(ComptimeVal::Int(va & va.wrapping_neg()))
            }
        }
    }
}

enum CtFlow {
    Next,
    Break,
    Continue,
    Return(ComptimeVal),
}

include!("frontend_dependent.rs");
include!("frontend_v10.rs");

include!("frontend_v10_intrinsics.rs");

#[cfg(test)]
mod ctfe_safety_regressions {
    use super::*;
    fn binary(op:BinOp,a:SirExpr,b:SirExpr)->SirExpr {
        SirExpr::Binary { op,lhs:Box::new(a),rhs:Box::new(b),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64() }
    }
    #[test]
    fn invalid_ctfe_is_not_zero_and_short_circuit_is_lazy() {
        let c=SinglePassCompiler::new("",TargetOs::LinuxX86_64);
        let span=Span::new(0,0);
        let mut env=[ComptimeVal::Void];
        let bad=[
            SirExpr::Var(0),SirExpr::Var(99),SirExpr::StrId(99),
            binary(BinOp::Add,SirExpr::Bool(true),SirExpr::Int(1)),
            binary(BinOp::Div,SirExpr::Int(3),SirExpr::Int(0)),
            binary(BinOp::Div,SirExpr::Int(i64::MIN),SirExpr::Int(-1)),
            SirExpr::Index { base_slot:99,idx:Box::new(SirExpr::Int(0)),elem_size:8 },
            SirExpr::FloatBin { op:BinOp::Add,lhs:Box::new(SirExpr::Bool(true)),rhs:Box::new(SirExpr::Int(1)),fast_math:false },
        ];
        for e in bad { assert_eq!(c.eval_sir_expr(&e,&mut env,&mut 100,span).unwrap_err().code,"E0903","{e:?}"); }
        for (op,left,want) in [(BinOp::And,false,false),(BinOp::Or,true,true)] {
            let e=binary(op,SirExpr::Bool(left),SirExpr::Var(99));
            assert!(matches!(c.eval_sir_expr(&e,&mut env,&mut 100,span).unwrap(),ComptimeVal::Bool(v) if v==want));
        }
        let e=binary(BinOp::SafeDiv,SirExpr::Int(i64::MIN),SirExpr::Int(-1));
        assert!(matches!(c.eval_sir_expr(&e,&mut env,&mut 100,span).unwrap(),ComptimeVal::Int(0)));
        assert!(c.eval_sir_bool(&SirExpr::Int(0),&mut env,&mut 100,span).is_err());
        assert!(c.eval_sir_int(&SirExpr::Bool(false),&mut env,&mut 100,span).is_err());
    }
    #[test]
    fn invalid_ctfe_writes_and_tail_calls_are_errors() {
        let c=SinglePassCompiler::new("",TargetOs::LinuxX86_64);
        let span=Span::new(0,0);
        for statement in [
            SirStmt::IndexAssign { base_slot:0,idx:SirExpr::Int(0),val:SirExpr::Int(1) },
            SirStmt::FieldAssign { base_slot:0,offset_slots:1,val:SirExpr::Int(1) },
            SirStmt::TailCallSelf { args:vec![] },
        ] {
            let mut env=[ComptimeVal::Int(0)];
            assert!(c.eval_sir_stmts(&[statement],&mut env,&mut 100,span).is_err());
        }
    }
}

#[cfg(test)]
mod lazy_type_query_template_preflight_tests {
    use super::*;

    fn template(body: &str) -> UserAtFnDef {
        UserAtFnDef::Template { params: Vec::new(), body_src: body.into(), is_expr: true }
    }

    #[test]
    fn leaf_template_preflight_rejects_user_intrinsics_and_limits_input() {
        let mut c = SinglePassCompiler::new("", TargetOs::LinuxX86_64);
        c.user_at_fns.insert("leaf".into(), template("@int_cast(u8, @size_of(int) + @abs(1))"));
        assert!(c.is_type_query_leaf_template("leaf"));
        assert!(c.type_query_arguments_are_reentry_safe(Lexer::new("((@leaf()))")));
        c.user_at_fns.insert("leaf".into(), template("@is_int((@leaf()))"));
        assert!(!c.is_type_query_leaf_template("leaf"));
        assert!(!c.type_query_arguments_are_reentry_safe(Lexer::new("((@leaf()))")));
        c.user_at_fns.insert("leaf".into(), template(&"1 + ".repeat(1024)));
        assert!(!c.is_type_query_leaf_template("leaf"));
        assert!(!c.type_query_arguments_are_reentry_safe(Lexer::new("(@unknown())")));
    }

    #[test]
    fn graph_cycles_depth_budget_and_unsupported_queries_fall_back() {
        let mut c = SinglePassCompiler::new("", TargetOs::LinuxX86_64);
        c.user_at_fns.insert("a".into(), template("@b()"));
        c.user_at_fns.insert("b".into(), template("@a()"));
        let mut stack = Vec::new();
        assert!(c.preflight_type_query_template("a", &[], &mut stack, &mut 4096).is_none());
        assert!(stack.is_empty());
        c.user_at_fns.insert("b".into(), template("@is_int(1)"));
        assert!(c.preflight_type_query_template("a", &[], &mut stack, &mut 4096).is_some());
        c.user_at_fns.insert("b".into(), template("@is_int(@a())"));
        assert!(c.preflight_type_query_template("a", &[], &mut stack, &mut 4096).is_none());
        c.user_at_fns.insert("b".into(), template("@int_cast(int, @a())"));
        assert!(c.preflight_type_query_template("a", &[], &mut stack, &mut 4096).is_none());
        c.user_at_fns.insert("b".into(), template("@int_cast(int, 1)"));
        assert!(c.preflight_type_query_template("a", &[], &mut stack, &mut 4096).is_some());
        c.user_at_fns.insert("b".into(), template("@abs(1)"));
        assert!(c.preflight_type_query_template("a", &[], &mut stack, &mut 1).is_none());
        assert!(c.preflight_type_query_template("a", &[], &mut stack, &mut 4096).is_some());
        for i in 0..17 {
            let body = if i == 16 { "1".to_owned() } else { format!("@t{}()", i + 1) };
            c.user_at_fns.insert(format!("t{i}"), template(&body));
        }
        assert!(c.preflight_type_query_template("t0", &[], &mut stack, &mut 4096).is_none());
        assert!(c.preflight_type_query_template("t1", &[], &mut stack, &mut 4096).is_some());
        assert!(stack.is_empty());
    }
}

#[cfg(test)]
mod lazy_statement_template_recursion_tests {
    use super::*;

    fn statement(body: &str) -> UserAtFnDef {
        UserAtFnDef::Template { params: vec!["x".into()], body_src: body.into(), is_expr: false }
    }

    fn try_capture(c: &SinglePassCompiler, name: &str, budget: usize) -> (bool, StatementTemplateScan) {
        let mut scan = Lexer::new("(x);");
        let scopes = [HashSet::from(["x".to_owned()])];
        let mut refs = DeferredScalarRefs { calls: HashSet::new(), constants: HashMap::new(),
            local_types: HashMap::new(), value_query_names: HashSet::new(), needs_decl_context: false };
        let mut state = StatementTemplateScan { stack: Vec::new(), budget, statements: 0, synthetic_names: HashSet::new(), next_synthetic: 0 };
        let ok = c.skip_statement_template_inner(name, &mut scan, &scopes, &mut refs.constants, &mut refs.calls,
            &mut refs.local_types, &mut refs.value_query_names, &mut refs.needs_decl_context, &mut state);
        (ok, state)
    }

    #[test]
    fn synthetic_locals_do_not_resolve_to_imported_constants() {
        let mut c = SinglePassCompiler::new("", TargetOs::LinuxX86_64);
        c.consts.insert("__hyg_lazy_local_0".into(), ComptimeVal::Int(7));
        c.user_at_fns.insert("a".into(), statement("{ let t = t + 1; x = t }"));
        assert!(!try_capture(&c, "a", 4096).0);
        c.user_at_fns.insert("a".into(), statement("{ let t = 1; x = t }"));
        let (ok, state) = try_capture(&c, "a", 4096);
        assert!(ok);
        assert!(state.synthetic_names.contains("__hyg_lazy_local_1"));
    }

    #[test]
    fn cycles_depth_and_shared_budget_use_eager_fallback() {
        let mut c = SinglePassCompiler::new("", TargetOs::LinuxX86_64);
        c.user_at_fns.insert("a".into(), statement("{ @b(x) }"));
        c.user_at_fns.insert("b".into(), statement("{ @a(x) }"));
        let (ok, state) = try_capture(&c, "a", 4096);
        assert!(!ok);
        assert!(state.stack.is_empty());
        c.user_at_fns.insert("b".into(), statement("{ x += 1 }"));
        assert!(!try_capture(&c, "a", 3).0);
        assert!(try_capture(&c, "a", 4096).0);
        for i in 0..17 {
            let body = if i == 16 { "{ x += 1 }".to_owned() } else { format!("{{ @t{}(x) }}", i + 1) };
            c.user_at_fns.insert(format!("t{i}"), statement(&body));
        }
        assert!(!try_capture(&c, "t0", 4096).0);
        assert!(try_capture(&c, "t1", 4096).0);
    }
}
