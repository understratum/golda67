//! Complete Kleene–Futamura Projection Engine (`src/futamura.rs`) for Golda `v0.7.0`.
//!
//! Implements all three Futamura Projections (Futamura 1971 / Jones, Gomard & Sestoft 1993 / Turchin):
//! 1. **First Futamura Projection** (`target = mix(interp, prog)`):
//!    Specializes any Golda interpreter (`While` bytecode VMs, streaming DFA/NFA regex & protocol
//!    matchers, eBPF-style packet filters, and columnar query evaluators) with respect to static
//!    program inputs (`&[T]`, `[T; N]`, `str`, `int`, `bool`) into a standalone native `SirFunc`
//!    lowered to **Zero-Dispatch Direct `LIR` Basic-Block CFG (`SirStmt::CfgGraph`)** — zero `pc`
//!    variable, zero `prog` memory reads, zero `switch`/indirect-jump BTB penalties, and full
//!    cascading into Array SROA (`regs[0..K]` -> hardware GPRs) + `AVX2`/`AVX-512` SIMD!
//! 2. **Second Futamura Projection** (`compiler = mix(mix, interp)`):
//!    Specializes the polyvariant partial evaluator `mix` with respect to `interp`'s Binding-Time
//!    Analysis (`BTA`) division and opcode dispatch skeleton, producing a reusable, pre-compiled
//!    **Generating Extension (`GeneratingExtension`)** that compiles arbitrary DSL programs `prog`
//!    directly into native target functions without re-analyzing `interp`.
//! 3. **Third Futamura Projection** (`cogen = mix(mix, mix)`):
//!    Self-application of the BTA & generating-extension synthesizer (`CompilerGenerator`), turning
//!    any interpreter `interp` into its dedicated `GeneratingExtension` compiler (`cogen(interp)`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::ast::{
    BinOp, Interval, LocalSlot, ReduceOp, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt,
    SuperoptReport, Type, UnaryOp,
};
use crate::stdlib::StdFn;
use crate::typed_ids::{SlotId, SlotTable, StrRef, StringPool};
use std::rc::Rc;

const MAX_FUTAMURA_CFG_STATES: usize = 512;
const MAX_STATIC_UNROLL_TRIPS: i64 = 512;
const MAX_STATE_MAGNITUDE: u64 = 1_000_000;

/// Compile-time static value supplied to a `comptime` parameter or `@futamura_1..3` / `@specialize`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StaticVal {
    Int(i64),
    Bool(bool),
    Str(String),
    IntArray(Vec<i64>),
}

/// Test-only seam: forces the static-tuple hash on the current thread so tests can
/// build forced name/key collisions. Compiled out of production builds.
#[cfg(test)]
pub mod test_seams {
    use std::cell::Cell;
    thread_local! { static FORCED_STATIC_HASH: Cell<Option<u64>> = const { Cell::new(None) }; }
    pub fn forced_static_hash() -> Option<u64> { FORCED_STATIC_HASH.with(Cell::get) }
    /// Restores the previous forced value on drop.
    pub struct ForcedStaticHash(Option<u64>);
    impl ForcedStaticHash {
        pub fn force(h: u64) -> Self { Self(FORCED_STATIC_HASH.with(|c| c.replace(Some(h)))) }
    }
    impl Drop for ForcedStaticHash {
        fn drop(&mut self) { FORCED_STATIC_HASH.with(|c| c.set(self.0)); }
    }
}

impl StaticVal {
    pub fn fnv1a_hash_slice(vals: &[StaticVal]) -> u64 {
        #[cfg(test)]
        if let Some(forced) = test_seams::forced_static_hash() { return forced; }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |b: u8| {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        for v in vals {
            match v {
                StaticVal::Int(x) => {
                    feed(1);
                    for b in x.to_le_bytes() {
                        feed(b);
                    }
                }
                StaticVal::Bool(b) => {
                    feed(2);
                    feed(u8::from(*b));
                }
                StaticVal::Str(s) => {
                    feed(3);
                    for &b in s.as_bytes() {
                        feed(b);
                    }
                }
                StaticVal::IntArray(arr) => {
                    feed(4);
                    for b in (arr.len() as u64).to_le_bytes() {
                        feed(b);
                    }
                    for &x in arr {
                        for b in x.to_le_bytes() {
                            feed(b);
                        }
                    }
                }
            }
        }
        h
    }
}

// ============================================================================
// 1. CONGRUENT BINDING-TIME ANALYSIS (BTA: Static / PolyvariantState / Dynamic)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingTime {
    /// Known single compile-time value (`prog`, `pat`, `len(prog)`, `op = prog[pc]`).
    Static,
    /// Finite polyvariant state variable (`pc`, `state`, `sp`) split into CFG basic blocks.
    PolyvariantState,
    /// Runtime value kept in CPU hardware registers (`r12..r15`, `xmm6..xmm13`, etc.).
    Dynamic,
}

#[derive(Debug, Clone)]
pub struct BtaDivision {
    pub func_name: String,
    pub slot_bt: Vec<BindingTime>,
    pub static_param_indices: Vec<usize>,
    pub dynamic_param_indices: Vec<usize>,
    pub state_slots: Vec<usize>,
    pub opcode_slots: Vec<usize>,
}

/// Computes the congruent Binding-Time Division of `func` given `static_param_mask`.
pub fn compute_bta_division(func: &SirFunc, static_param_mask: &[bool]) -> BtaDivision {
    let n_locals = func.locals.len();
    let mut slot_bt = vec![BindingTime::Static; n_locals];
    let mut static_param_indices = Vec::new();
    let mut dynamic_param_indices = Vec::new();

    for (idx, (_, _, pslot)) in func.params.iter().enumerate() {
        let is_stat = static_param_mask.get(idx).copied().unwrap_or(false);
        if is_stat {
            slot_bt[*pslot] = BindingTime::Static;
            static_param_indices.push(idx);
        } else {
            slot_bt[*pslot] = BindingTime::Dynamic;
            dynamic_param_indices.push(idx);
        }
    }

    // Any local array/struct/buffer initialized from dynamic expressions starts Dynamic;
    // propagate Dynamic taint to fixed point.
    let mut changed = true;
    let mut iters = 0usize;
    while changed && iters < 32 {
        changed = false;
        iters += 1;
        propagate_bta_stmts(&func.body, &func.locals, false, &mut slot_bt, &mut changed);
    }

    // Identify polyvariant state slots (`pc`, `state`, `sp`) mutated inside `While` loops
    // whose assigned RHS expressions only depend on Static / PolyvariantState slots!
    let mut state_slots = Vec::new();
    let mut opcode_slots = Vec::new();
    collect_while_state_and_opcode_slots(&func.body, &slot_bt, &mut state_slots, &mut opcode_slots);
    for &s in &state_slots {
        if slot_bt[s] == BindingTime::Static {
            slot_bt[s] = BindingTime::PolyvariantState;
        }
    }

    BtaDivision {
        func_name: func.name.clone(),
        slot_bt,
        static_param_indices,
        dynamic_param_indices,
        state_slots,
        opcode_slots,
    }
}

fn expr_bt(e: &SirExpr, slot_bt: &[BindingTime]) -> BindingTime {
    match e {
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => {
            BindingTime::Static
        }
        SirExpr::Var(s) => slot_bt.get(*s).copied().unwrap_or(BindingTime::Dynamic),
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr) => expr_bt(expr, slot_bt),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs) => join_bt(expr_bt(lhs, slot_bt), expr_bt(rhs, slot_bt)),
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => join_bt(
            expr_bt(a, slot_bt),
            join_bt(expr_bt(b, slot_bt), expr_bt(c, slot_bt)),
        ),
        SirExpr::Lea { base, index, .. } => {
            let b_bt = base
                .as_ref()
                .map(|b| expr_bt(b, slot_bt))
                .unwrap_or(BindingTime::Static);
            join_bt(b_bt, expr_bt(index, slot_bt))
        }
        SirExpr::Index { base_slot, idx, .. } | SirExpr::SafeGetOr { base_slot, idx, .. } => {
            let base_b = slot_bt
                .get(*base_slot)
                .copied()
                .unwrap_or(BindingTime::Dynamic);
            join_bt(base_b, expr_bt(idx, slot_bt))
        }
        SirExpr::StdCall { func, args } => match func {
            StdFn::SliceLen | StdFn::StrLen => args
                .first()
                .map(|a| expr_bt(a, slot_bt))
                .unwrap_or(BindingTime::Dynamic),
            StdFn::SliceGet { .. } | StdFn::StrByteAt => {
                if args.len() >= 2 {
                    join_bt(expr_bt(&args[0], slot_bt), expr_bt(&args[1], slot_bt))
                } else {
                    BindingTime::Dynamic
                }
            }
            StdFn::SliceFromArray => args
                .first()
                .map(|a| expr_bt(a, slot_bt))
                .unwrap_or(BindingTime::Dynamic),
            _ if func.is_pure() => args
                .iter()
                .fold(BindingTime::Static, |acc, a| join_bt(acc, expr_bt(a, slot_bt))),
            _ => BindingTime::Dynamic,
        },
        SirExpr::ArrayLit { elems, .. } => elems
            .iter()
            .fold(BindingTime::Static, |acc, a| join_bt(acc, expr_bt(a, slot_bt))),
        SirExpr::ArrayRepeat { val, .. } => expr_bt(val, slot_bt),
        _ => BindingTime::Dynamic,
    }
}

fn join_bt(a: BindingTime, b: BindingTime) -> BindingTime {
    if a == BindingTime::Dynamic || b == BindingTime::Dynamic {
        BindingTime::Dynamic
    } else if a == BindingTime::PolyvariantState || b == BindingTime::PolyvariantState {
        BindingTime::PolyvariantState
    } else {
        BindingTime::Static
    }
}

fn propagate_bta_stmts(
    stmts: &[SirStmt],
    locals: &[LocalSlot],
    under_dyn_branch: bool,
    slot_bt: &mut [BindingTime],
    changed: &mut bool,
) {
    for st in stmts {
        match st {
            SirStmt::Let { slot, init } => {
                let mut rhs_b = expr_bt(init, slot_bt);
                if matches!(locals[*slot].ty, Type::OwnedBuf | Type::MappedPages | Type::DmaBuf | Type::DmaInFlight | Type::DeviceCap(_)) {
                    rhs_b = BindingTime::Dynamic;
                }
                if rhs_b == BindingTime::Dynamic && slot_bt[*slot] != BindingTime::Dynamic {
                    slot_bt[*slot] = BindingTime::Dynamic;
                    *changed = true;
                }
            }
            SirStmt::Assign { slot, val } => {
                let rhs_b = expr_bt(val, slot_bt);
                // Note: inside a dynamic `if` (such as `OP_JZ`: `if reg == 0 { pc = tgt } else { pc = pc + 2 }`),
                // `pc` receives static RHS values on both paths — keep `pc` eligible for PolyvariantState!
                if rhs_b == BindingTime::Dynamic && slot_bt[*slot] != BindingTime::Dynamic {
                    slot_bt[*slot] = BindingTime::Dynamic;
                    *changed = true;
                } else if under_dyn_branch && rhs_b == BindingTime::Static {
                    // Mark as at least PolyvariantState if mutated under a dynamic branch
                    if slot_bt[*slot] == BindingTime::Static {
                        slot_bt[*slot] = BindingTime::PolyvariantState;
                        *changed = true;
                    }
                }
            }
            SirStmt::IndexAssign { base_slot, idx, val } => {
                if expr_bt(idx, slot_bt) == BindingTime::Dynamic
                    || expr_bt(val, slot_bt) == BindingTime::Dynamic
                    || under_dyn_branch
                {
                    if slot_bt[*base_slot] != BindingTime::Dynamic {
                        slot_bt[*base_slot] = BindingTime::Dynamic;
                        *changed = true;
                    }
                }
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                if expr_bt(val, slot_bt) == BindingTime::Dynamic || under_dyn_branch {
                    if slot_bt[*base_slot] != BindingTime::Dynamic {
                        slot_bt[*base_slot] = BindingTime::Dynamic;
                        *changed = true;
                    }
                }
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let dyn_c = under_dyn_branch || expr_bt(cond, slot_bt) == BindingTime::Dynamic;
                propagate_bta_stmts(then_body, locals, dyn_c, slot_bt, changed);
                propagate_bta_stmts(else_body, locals, dyn_c, slot_bt, changed);
            }
            SirStmt::While { cond, body } => {
                let dyn_c = under_dyn_branch || expr_bt(cond, slot_bt) == BindingTime::Dynamic;
                propagate_bta_stmts(body, locals, dyn_c, slot_bt, changed);
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body, ..
            } => {
                let bounds_dyn = expr_bt(start, slot_bt) == BindingTime::Dynamic
                    || expr_bt(end, slot_bt) == BindingTime::Dynamic;
                if bounds_dyn && slot_bt[*iter_slot] != BindingTime::Dynamic {
                    slot_bt[*iter_slot] = BindingTime::Dynamic;
                    *changed = true;
                }
                propagate_bta_stmts(body, locals, under_dyn_branch || bounds_dyn, slot_bt, changed);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                let dyn_s = under_dyn_branch || expr_bt(scrut, slot_bt) == BindingTime::Dynamic;
                for (_, cb) in cases {
                    propagate_bta_stmts(cb, locals, dyn_s, slot_bt, changed);
                }
                propagate_bta_stmts(default_body, locals, dyn_s, slot_bt, changed);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    propagate_bta_stmts(&b.stmts, locals, true, slot_bt, changed);
                }
            }
            _ => {}
        }
    }
}

fn collect_while_state_and_opcode_slots(
    stmts: &[SirStmt],
    slot_bt: &[BindingTime],
    state_slots: &mut Vec<usize>,
    opcode_slots: &mut Vec<usize>,
) {
    for st in stmts {
        match st {
            SirStmt::While { body, .. } => {
                for inner in body {
                    collect_mutated_nondyn(inner, slot_bt, state_slots);
                    if let SirStmt::Let { slot, .. } = inner {
                        if slot_bt[*slot] != BindingTime::Dynamic && !opcode_slots.contains(slot) {
                            opcode_slots.push(*slot);
                        }
                    }
                }
                collect_while_state_and_opcode_slots(body, slot_bt, state_slots, opcode_slots);
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_while_state_and_opcode_slots(then_body, slot_bt, state_slots, opcode_slots);
                collect_while_state_and_opcode_slots(else_body, slot_bt, state_slots, opcode_slots);
            }
            SirStmt::ForRange { body, .. } => {
                collect_while_state_and_opcode_slots(body, slot_bt, state_slots, opcode_slots);
            }
            _ => {}
        }
    }
}

fn collect_mutated_nondyn(st: &SirStmt, slot_bt: &[BindingTime], out: &mut Vec<usize>) {
    match st {
        SirStmt::Assign { slot, .. } => {
            if slot_bt[*slot] != BindingTime::Dynamic && !out.contains(slot) {
                out.push(*slot);
            }
        }
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => {
            for s in then_body {
                collect_mutated_nondyn(s, slot_bt, out);
            }
            for s in else_body {
                collect_mutated_nondyn(s, slot_bt, out);
            }
        }
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => {
            for (_, cb) in cases {
                for s in cb {
                    collect_mutated_nondyn(s, slot_bt, out);
                }
            }
            for s in default_body {
                collect_mutated_nondyn(s, slot_bt, out);
            }
        }
        _ => {}
    }
}

// ============================================================================
// 2. SECOND & THIRD FUTAMURA PROJECTIONS (`GeneratingExtension` & `CogenEngine`)
// ============================================================================

/// **Second Futamura Projection (`compiler = mix(mix, interp)`)**:
/// An interpreter-specific compiler generated by specializing `mix` with respect to `interp`.
#[derive(Debug, Clone)]
pub struct GeneratingExtension {
    pub compiler_name: String,
    pub interp_func: SirFunc,
    pub bta: BtaDivision,
    /// Pre-indexed static opcode values discovered in `interp`'s dispatch tree (`op == K`).
    pub recognized_opcodes: Vec<i64>,
}

impl GeneratingExtension {
    /// Applies this 2nd-projection compiler to a concrete `prog` (`compiler(prog) -> target_fn`).
    pub fn compile_program(
        &self,
        target_name: String,
        static_args: &[StaticVal],
        prog_strings: &mut StringPool,
        report: &mut SuperoptReport,
    ) -> SirFunc {
        report.futamura_2nd_compilers += 1;
        let f = specialize_with_bta(
            &self.interp_func,
            &self.bta,
            target_name,
            static_args,
            prog_strings,
            report,
        );
        report.notes.push(format!(
            "Futamura 2nd Projection (`mix(mix, {})`): compiled DSL program via pre-specialized GeneratingExtension ({} BTA state slot(s), {} opcodes)",
            self.interp_func.name,
            self.bta.state_slots.len(),
            self.recognized_opcodes.len()
        ));
        f
    }
}

/// **Third Futamura Projection (`cogen = mix(mix, mix)`)**:
/// Compiler-generator produced by self-applying the BTA & dispatch-extraction rules of `mix`.
#[derive(Debug, Clone, Default)]
pub struct CogenEngine {
    pub generated_compilers: usize,
}

impl CogenEngine {
    pub fn new() -> Self {
        Self {
            generated_compilers: 0,
        }
    }

    /// `cogen(interp)` -> produces the 2nd-projection `GeneratingExtension` compiler for `interp`!
    pub fn generate_compiler(
        &mut self,
        interp_func: &SirFunc,
        static_param_mask: &[bool],
        report: &mut SuperoptReport,
    ) -> GeneratingExtension {
        self.generated_compilers += 1;
        report.futamura_3rd_cogens += 1;
        let gen_ext = futamura_project_2(interp_func, static_param_mask, report);
        report.notes.push(format!(
            "Futamura 3rd Projection (`cogen = mix(mix, mix)`): generated standalone compiler `{}` for interpreter `{}`",
            gen_ext.compiler_name, interp_func.name
        ));
        gen_ext
    }
}

/// **First Futamura Projection (`target = mix(interp, prog)`)**:
/// Specializes `interp_func` on `static_args` (placed at `static_param_mask` positions),
/// returning a residual `SirFunc` taking only the dynamic parameters!
pub fn futamura_project_1(
    interp_func: &SirFunc,
    static_param_mask: &[bool],
    target_name: String,
    static_args: &[StaticVal],
    prog_strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> SirFunc {
    let bta = compute_bta_division(interp_func, static_param_mask);
    report.futamura_1st_specializations += 1;
    let f = specialize_with_bta(
        interp_func,
        &bta,
        target_name,
        static_args,
        prog_strings,
        report,
    );
    report.notes.push(format!(
        "Futamura 1st Projection (`mix({}, prog)`): emitted zero-dispatch residual function `{}`",
        interp_func.name, f.name
    ));
    f
}

/// **Second Futamura Projection (`compiler = mix(mix, interp)`)**:
/// Pre-computes the BTA division and opcode dispatch skeleton of `interp_func`.
pub fn futamura_project_2(
    interp_func: &SirFunc,
    static_param_mask: &[bool],
    report: &mut SuperoptReport,
) -> GeneratingExtension {
    let bta = compute_bta_division(interp_func, static_param_mask);
    let mut opcodes = Vec::new();
    extract_opcode_constants(&interp_func.body, &bta.opcode_slots, &mut opcodes);
    opcodes.sort_unstable();
    opcodes.dedup();
    report.futamura_2nd_compilers += 1;
    GeneratingExtension {
        compiler_name: format!("__fut2_compiler_{}", interp_func.name),
        interp_func: interp_func.clone(),
        bta,
        recognized_opcodes: opcodes,
    }
}

fn extract_opcode_constants(stmts: &[SirStmt], op_slots: &[usize], out: &mut Vec<i64>) {
    fn scan_expr(e: &SirExpr, op_slots: &[usize], out: &mut Vec<i64>) {
        match e {
            SirExpr::Binary {
                op: BinOp::Eq | BinOp::Ne,
                lhs,
                rhs,
                ..
            } => {
                if let (SirExpr::Var(s), SirExpr::Int(k)) | (SirExpr::Int(k), SirExpr::Var(s)) =
                    (lhs.as_ref(), rhs.as_ref())
                {
                    if op_slots.contains(s) {
                        out.push(*k);
                    }
                }
                scan_expr(lhs, op_slots, out);
                scan_expr(rhs, op_slots, out);
            }
            SirExpr::Binary { lhs, rhs, .. } => {
                scan_expr(lhs, op_slots, out);
                scan_expr(rhs, op_slots, out);
            }
            _ => {}
        }
    }
    for st in stmts {
        match st {
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                scan_expr(cond, op_slots, out);
                extract_opcode_constants(then_body, op_slots, out);
                extract_opcode_constants(else_body, op_slots, out);
            }
            SirStmt::While { cond, body } => {
                scan_expr(cond, op_slots, out);
                extract_opcode_constants(body, op_slots, out);
            }
            SirStmt::ForRange { body, .. } => extract_opcode_constants(body, op_slots, out),
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (vals, cb) in cases {
                    out.extend(vals.iter().copied());
                    extract_opcode_constants(cb, op_slots, out);
                }
                extract_opcode_constants(default_body, op_slots, out);
            }
            _ => {}
        }
    }
}

// ============================================================================
// 3. POLYVARIANT PARTIAL EVALUATOR (`mix`) & DIRECT `SirStmt::CfgGraph` BUILDER
// ============================================================================

/// Static environment of one specialization (P3 S5).
///
/// Keys are typed slot handles minted by the specialization's `SlotTable`.
/// The SIR-facing API takes raw `usize` slot indices and adopts them through the
/// table: reads treat an index outside the table as an absent fact, writes treat
/// it as an internal invariant violation (E0922). Forks share the table via `Rc`.
#[derive(Debug, Clone)]
struct MixEnv {
    table: Rc<SlotTable>,
    ints: HashMap<SlotId, i64>,
    bools: HashMap<SlotId, bool>,
    strs: HashMap<SlotId, StrRef>, // slot -> handle into `prog_strings`
    arrays: HashMap<SlotId, Vec<i64>>,
}

impl MixEnv {
    fn new(table: Rc<SlotTable>) -> Self {
        MixEnv {
            table,
            ints: HashMap::new(),
            bools: HashMap::new(),
            strs: HashMap::new(),
            arrays: HashMap::new(),
        }
    }

    /// SIR boundary for reads: an index outside the table has no facts.
    fn adopt(&self, s: usize) -> Option<SlotId> {
        self.table.adopt(s).ok()
    }

    /// SIR boundary for writes: a slot outside the table is malformed input.
    fn adopt_write(&self, s: usize) -> SlotId {
        self.table
            .adopt(s)
            .unwrap_or_else(|e| panic!("internal: SIR slot {s} rejected by slot table ({})", e.code()))
    }

    fn egress(&self, id: SlotId) -> usize {
        self.table
            .index_of(id)
            .unwrap_or_else(|e| panic!("internal: slot handle rejected by checked remap ({})", e.code()))
    }

    fn int(&self, s: usize) -> Option<i64> {
        self.ints.get(&self.adopt(s)?).copied()
    }
    fn bool_of(&self, s: usize) -> Option<bool> {
        self.bools.get(&self.adopt(s)?).copied()
    }
    fn str_of(&self, s: usize) -> Option<StrRef> {
        self.strs.get(&self.adopt(s)?).copied()
    }
    fn arr(&self, s: usize) -> Option<&Vec<i64>> {
        self.arrays.get(&self.adopt(s)?)
    }
    fn arr_mut(&mut self, s: usize) -> Option<&mut Vec<i64>> {
        let id = self.adopt(s)?;
        self.arrays.get_mut(&id)
    }
    fn has_arr(&self, s: usize) -> bool {
        self.adopt(s).is_some_and(|id| self.arrays.contains_key(&id))
    }
    fn has_str(&self, s: usize) -> bool {
        self.adopt(s).is_some_and(|id| self.strs.contains_key(&id))
    }

    fn set_int(&mut self, s: usize, v: i64) {
        let id = self.adopt_write(s);
        self.ints.insert(id, v);
    }
    fn set_bool(&mut self, s: usize, v: bool) {
        let id = self.adopt_write(s);
        self.bools.insert(id, v);
    }
    fn set_str(&mut self, s: usize, v: StrRef) {
        let id = self.adopt_write(s);
        self.strs.insert(id, v);
    }
    fn set_arr(&mut self, s: usize, v: Vec<i64>) {
        let id = self.adopt_write(s);
        self.arrays.insert(id, v);
    }
    fn remove_arr(&mut self, s: usize) {
        if let Some(id) = self.adopt(s) {
            self.arrays.remove(&id);
        }
    }

    /// Egress for set-based analysis: keys as raw indices, checked on the way out.
    fn int_slots(&self) -> Vec<usize> {
        self.ints.keys().map(|&id| self.egress(id)).collect()
    }
    fn bool_slots(&self) -> Vec<usize> {
        self.bools.keys().map(|&id| self.egress(id)).collect()
    }
    fn str_slots(&self) -> Vec<usize> {
        self.strs.keys().map(|&id| self.egress(id)).collect()
    }
    fn arr_slots(&self) -> Vec<usize> {
        self.arrays.keys().map(|&id| self.egress(id)).collect()
    }

    fn invalidate(&mut self, slot: usize) {
        if let Some(id) = self.adopt(slot) {
            self.ints.remove(&id);
            self.bools.remove(&id);
            self.strs.remove(&id);
            self.arrays.remove(&id);
        }
    }

    fn intersect_from(&mut self, other: &MixEnv) {
        self.ints.retain(|k, v| other.ints.get(k) == Some(v));
        self.bools.retain(|k, v| other.bools.get(k) == Some(v));
        self.strs.retain(|k, v| other.strs.get(k) == Some(v));
        self.arrays.retain(|k, v| other.arrays.get(k) == Some(v));
    }
}

/// Hash-consing interning table for string constants. Writes go through the
/// program's `StringPool` as pending entries: they are not resolvable (no
/// constant folding of `StrLen`/`StrByteAt`) until `publish`, which runs once
/// at the end of specialization, exactly where the old flush happened.
struct StrInterner {
    index: HashMap<String, StrRef>,
}

impl StrInterner {
    fn new() -> Self {
        StrInterner {
            index: HashMap::new(),
        }
    }

    fn intern(&mut self, pool: &mut StringPool, s: &str) -> StrRef {
        if let Some(&r) = self.index.get(s) {
            return r;
        }
        let r = pool.push_pending(s.to_string());
        self.index.insert(s.to_string(), r);
        r
    }
}

/// SIR boundary: the index stored in `SirExpr::StrId` for a pool handle.
/// Handles are minted by the same pool in the same revision, so a refusal is
/// an internal invariant violation.
fn sir_str_index(pool: &StringPool, r: StrRef) -> usize {
    pool.index_of(r)
        .unwrap_or_else(|e| panic!("internal: string handle rejected by checked remap ({})", e.code()))
}

#[cfg(test)]
#[path = "futamura_typed_pool_tests.rs"]
mod typed_pool_site_tests;

fn specialize_with_bta(
    interp: &SirFunc,
    bta: &BtaDivision,
    target_name: String,
    static_args: &[StaticVal],
    prog_strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> SirFunc {
    let mut interner = StrInterner::new();
    let mut env = MixEnv::new(Rc::new(SlotTable::new(interp.locals.len())));
    let mut locals = interp.locals.clone();
    let mut new_params = Vec::new();
    let mut static_cursor = 0usize;

    let mut static_param_inits: Vec<(usize, Type, StaticVal)> = Vec::new();

    for (idx, (pname, pty, pslot)) in interp.params.iter().enumerate() {
        if bta.static_param_indices.contains(&idx) {
            if let Some(sval) = static_args.get(static_cursor) {
                static_cursor += 1;
                match sval {
                    StaticVal::Int(v) => {
                        env.set_int(*pslot, *v);
                    }
                    StaticVal::Bool(b) => {
                        env.set_bool(*pslot, *b);
                    }
                    StaticVal::Str(s) => {
                        let sid = interner.intern(prog_strings, s);
                        env.set_str(*pslot, sid);
                    }
                    StaticVal::IntArray(arr) => {
                        env.set_arr(*pslot, arr.clone());
                    }
                }
                static_param_inits.push((*pslot, pty.clone(), sval.clone()));
            }
        } else {
            new_params.push((pname.clone(), pty.clone(), *pslot));
        }
    }

    // Materialize static inputs but retain runtime memory operations rather
    // than interpreting a partially overwritten array as its initializer.
    let mut body = if crate::host_runtime_x86::may_read_memory(&interp.body,&[]) {
        interp.body.clone()
    }else{peval_block(&interp.body, &mut env, &mut locals, prog_strings, report)};

    // Soundness fallback: if any static parameter slot is STILL read dynamically in `body`
    // (e.g., runtime table lookup `table[dyn_idx]`), materialize its static initializer!
    let mut live_reads = HashSet::new();
    collect_read_slots_stmts(&body, &mut live_reads);
    let mut prologue_inits = Vec::new();
    for (pslot, pty, sval) in static_param_inits {
        if live_reads.contains(&pslot) {
            match sval {
                StaticVal::Int(v) => prologue_inits.push(SirStmt::Let {
                    slot: pslot,
                    init: SirExpr::Int(v),
                }),
                StaticVal::Bool(b) => prologue_inits.push(SirStmt::Let {
                    slot: pslot,
                    init: SirExpr::Bool(b),
                }),
                StaticVal::Str(s) => {
                    let sid = interner.intern(prog_strings, &s);
                    prologue_inits.push(SirStmt::Let {
                        slot: pslot,
                        init: SirExpr::StrId(sir_str_index(prog_strings, sid)),
                    });
                }
                StaticVal::IntArray(arr) => {
                    let elems: Vec<SirExpr> = arr.iter().map(|&x| SirExpr::Int(x)).collect();
                    if matches!(pty, Type::Slice { .. }) {
                        let arr_ty = Type::Array(Box::new(Type::int()), arr.len());
                        let arr_slot = locals.len();
                        locals.push(LocalSlot {
                            name: format!("__futa_static_arr_{pslot}"),
                            ty: arr_ty,
                            qword_count: arr.len().max(1),
                        });
                        prologue_inits.push(SirStmt::Let {
                            slot: arr_slot,
                            init: SirExpr::ArrayLit {
                                slot: arr_slot,
                                elems,
                            },
                        });
                        prologue_inits.push(SirStmt::Let {
                            slot: pslot,
                            init: SirExpr::StdCall {
                                func: StdFn::SliceFromArray,
                                args: vec![SirExpr::Var(arr_slot)],
                            },
                        });
                    } else {
                        prologue_inits.push(SirStmt::Let {
                            slot: pslot,
                            init: SirExpr::ArrayLit { slot: pslot, elems },
                        });
                    }
                }
            }
        }
    }
    if !prologue_inits.is_empty() {
        prologue_inits.append(&mut body);
        body = prologue_inits;
    }

    // Prune dead `Let`/`Assign` to slots that were fully folded away (never read dynamically!)
    prune_unused_static_slots(&mut body, &new_params, &mut locals);

    // Flush interned string constants into the global pool. IDs were computed
    // as `offset + local_index` at intern time, so they already resolve
    // correctly against the extended pool — no remapping needed.
    prog_strings.publish();

    SirFunc {
        name: target_name,
        params: new_params,
        ret_ty: interp.ret_ty.clone(),
        is_pure: interp.is_pure,
        is_async: false,
        locals,
        body,
        span: interp.span,
    }
}

fn peval_block(
    stmts: &[SirStmt],
    env: &mut MixEnv,
    locals: &mut Vec<LocalSlot>,
    prog_strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::new();
    for st in stmts {
        match st {
            SirStmt::Let { slot, init } => {
                env.invalidate(*slot);
                // Check static array literal / slice alias first
                if let Some(arr) = try_eval_static_array(init, env) {
                    env.set_arr(*slot, arr);
                    let p_init = peval_expr(init, env, prog_strings);
                    out.push(SirStmt::Let {
                        slot: *slot,
                        init: p_init,
                    });
                    continue;
                }
                let p_init = peval_expr(init, env, prog_strings);
                record_scalar_fact(*slot, &p_init, env, prog_strings);
                out.push(SirStmt::Let {
                    slot: *slot,
                    init: p_init,
                });
            }
            SirStmt::Assign { slot, val } => {
                let p_val = peval_expr(val, env, prog_strings);
                env.invalidate(*slot);
                record_scalar_fact(*slot, &p_val, env, prog_strings);
                out.push(SirStmt::Assign {
                    slot: *slot,
                    val: p_val,
                });
            }
            SirStmt::IndexAssign { base_slot, idx, val } => {
                let p_idx = peval_expr(idx, env, prog_strings);
                let p_val = peval_expr(val, env, prog_strings);
                if let (SirExpr::Int(k), SirExpr::Int(v)) = (&p_idx, &p_val) {
                    if let Some(arr) = env.arr_mut(*base_slot) {
                        if *k >= 0 && (*k as usize) < arr.len() {
                            arr[*k as usize] = *v;
                        }
                    }
                } else {
                    env.remove_arr(*base_slot);
                }
                out.push(SirStmt::IndexAssign {
                    base_slot: *base_slot,
                    idx: p_idx,
                    val: p_val,
                });
            }
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => {
                let p_val = peval_expr(val, env, prog_strings);
                out.push(SirStmt::FieldAssign {
                    base_slot: *base_slot,
                    offset_slots: *offset_slots,
                    val: p_val,
                });
            }
            SirStmt::Expr(e) => {
                let pe = peval_expr(e, env, prog_strings);
                invalidate_mutated_by_expr(&pe, env);
                out.push(SirStmt::Expr(pe));
            }
            SirStmt::Return(opt_e) => {
                let pe = opt_e.as_ref().map(|e| peval_expr(e, env, prog_strings));
                out.push(SirStmt::Return(pe));
                break;
            }
            SirStmt::Break => {
                out.push(SirStmt::Break);
                break;
            }
            SirStmt::Continue => {
                out.push(SirStmt::Continue);
                break;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let p_cond = peval_expr(cond, env, prog_strings);
                if let SirExpr::Bool(b) = p_cond {
                    report.supercomp_branches_pruned += 1;
                    let chosen = if b { then_body } else { else_body };
                    let sub = peval_block(chosen, env, locals, prog_strings, report);
                    let diverges = stmts_diverge(&sub);
                    out.extend(sub);
                    if diverges {
                        break;
                    }
                } else {
                    let mut env_t = env.clone();
                    let mut env_e = env.clone();
                    let t_stmts = peval_block(then_body, &mut env_t, locals, prog_strings, report);
                    let e_stmts = peval_block(else_body, &mut env_e, locals, prog_strings, report);
                    let t_div = stmts_diverge(&t_stmts);
                    let e_div = stmts_diverge(&e_stmts);
                    match (t_div, e_div) {
                        (true, false) => *env = env_e,
                        (false, true) => *env = env_t,
                        _ => {
                            env_t.intersect_from(&env_e);
                            *env = env_t;
                        }
                    }
                    out.push(SirStmt::If {
                        cond: p_cond,
                        then_body: t_stmts,
                        else_body: e_stmts,
                    });
                    if t_div && e_div {
                        break;
                    }
                }
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                let p_start = peval_expr(start, env, prog_strings);
                let p_end = peval_expr(end, env, prog_strings);
                if let (SirExpr::Int(s), SirExpr::Int(e)) = (&p_start, &p_end) {
                    let trips = e.saturating_sub(*s);
                    if (0..=MAX_STATIC_UNROLL_TRIPS).contains(&trips)
                        && !body_contains_break_or_continue(body)
                        && (body_reads_known_static(body, env, *iter_slot) || trips <= 16)
                    {
                        report.supercomp_futamura_projections += 1;
                        report.estimated_cycles_saved += (trips as u64) * 20;
                        let mut broke_return = false;
                        for iv in *s..*e {
                            env.invalidate(*iter_slot);
                            env.set_int(*iter_slot, iv);
                            let step_stmts = peval_block(body, env, locals, prog_strings, report);
                            let div = stmts_diverge(&step_stmts);
                            out.extend(step_stmts);
                            if div {
                                broke_return = true;
                                break;
                            }
                        }
                        env.invalidate(*iter_slot);
                        if broke_return {
                            break;
                        }
                        continue;
                    }
                }
                // Dynamic loop: keep only static arrays/strings that are NOT mutated inside `body`!
                let mut mutated = HashSet::new();
                collect_mutated_slots_in_stmts(body, &mut mutated);
                mutated.insert(*iter_slot);
                for &m in &mutated {
                    env.invalidate(m);
                }
                let mut inner_env = env.clone();
                let d_body = peval_block(body, &mut inner_env, locals, prog_strings, report);
                for &m in &mutated {
                    env.invalidate(m);
                }
                out.push(SirStmt::ForRange {
                    iter_slot: *iter_slot,
                    start: p_start,
                    end: p_end,
                    body: d_body,
                    is_parallel: *is_parallel,
                });
            }
            SirStmt::While { cond, body } => {
                // Attempt Polyvariant State-Splitting directly into Zero-Dispatch `SirStmt::CfgGraph`!
                if let Some(cfg_stmts) =
                    try_build_direct_futamura_cfg(cond, body, env, locals, prog_strings, report)
                {
                    let div = stmts_diverge(&cfg_stmts);
                    out.extend(cfg_stmts);
                    if div {
                        break;
                    }
                    continue;
                }
                let mut mutated = HashSet::new();
                collect_mutated_slots_in_stmts(body, &mut mutated);
                for &m in &mutated {
                    env.invalidate(m);
                }
                let p_cond = peval_expr(cond, env, prog_strings);
                let mut inner_env = env.clone();
                let p_body = peval_block(body, &mut inner_env, locals, prog_strings, report);
                for &m in &mutated {
                    env.invalidate(m);
                }
                out.push(SirStmt::While {
                    cond: p_cond,
                    body: p_body,
                });
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                let p_scrut = peval_expr(scrut, env, prog_strings);
                if let SirExpr::Int(v) = p_scrut {
                    report.supercomp_branches_pruned += 1;
                    let chosen = cases
                        .iter()
                        .find(|(vals, _)| vals.contains(&v))
                        .map(|(_, b)| b.as_slice())
                        .unwrap_or(default_body.as_slice());
                    let sub = peval_block(chosen, env, locals, prog_strings, report);
                    let div = stmts_diverge(&sub);
                    out.extend(sub);
                    if div {
                        break;
                    }
                } else {
                    let mut mutated = HashSet::new();
                    for (_, cb) in cases {
                        collect_mutated_slots_in_stmts(cb, &mut mutated);
                    }
                    collect_mutated_slots_in_stmts(default_body, &mut mutated);
                    let mut new_cases = Vec::with_capacity(cases.len());
                    for (vals, cb) in cases {
                        let mut arm_env = env.clone();
                        new_cases.push((
                            vals.clone(),
                            peval_block(cb, &mut arm_env, locals, prog_strings, report),
                        ));
                    }
                    let mut def_env = env.clone();
                    let new_def =
                        peval_block(default_body, &mut def_env, locals, prog_strings, report);
                    for &m in &mutated {
                        env.invalidate(m);
                    }
                    out.push(SirStmt::Switch {
                        scrut: p_scrut,
                        cases: new_cases,
                        default_body: new_def,
                    });
                }
            }
            other => out.push(other.clone()),
        }
    }
    out
}

// ============================================================================
// 4. POLYVARIANT STATE-SPLITTING -> DIRECT `SirStmt::CfgGraph` ENGINE
// ============================================================================

#[derive(Debug, Clone)]
enum TraceTree {
    NextState(Vec<(usize, i64)>),
    ExitLoop,
    Return(Option<SirExpr>),
    Seq(Vec<SirStmt>, Box<TraceTree>),
    Branch {
        cond: SirExpr,
        then_tree: Box<TraceTree>,
        else_tree: Box<TraceTree>,
    },
}

fn try_build_direct_futamura_cfg(
    cond: &SirExpr,
    body: &[SirStmt],
    outer_env: &mut MixEnv,
    _locals: &mut Vec<LocalSlot>,
    prog_strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> Option<Vec<SirStmt>> {
    if outer_env.arrays.is_empty() && outer_env.strs.is_empty() {
        return None;
    }

    let mut mutated = HashSet::new();
    collect_mutated_slots_in_stmts(body, &mut mutated);

    // Determine which mutated slots are finite polyvariant state variables (`pc`, `state`, `sp`)
    // vs dynamic runtime registers (`acc`, `regs`, `pos`)!
    // A slot `s` is a polyvariant state variable iff:
    // 1. `s` currently has a known integer value in `outer_env.ints`, AND
    // 2. Every assignment `s = rhs` inside `body` depends ONLY on static constants/arrays/strings
    //    and candidate state variables (never on dynamic inputs!).
    let mut candidate_states: HashSet<usize> = outer_env
        .int_slots()
        .into_iter()
        .filter(|s| mutated.contains(s))
        .collect();

    if candidate_states.is_empty() {
        return None;
    }

    // Refine `candidate_states` to fixed point: drop any slot assigned a dynamic expression!
    let mut static_env_slots: HashSet<usize> = outer_env
        .int_slots()
        .into_iter()
        .chain(outer_env.bool_slots())
        .chain(outer_env.str_slots())
        .chain(outer_env.arr_slots())
        .collect();
    for &m in &mutated {
        if !candidate_states.contains(&m) {
            static_env_slots.remove(&m);
        }
    }

    loop {
        let mut dropped = Vec::new();
        for &cs in &candidate_states {
            if !all_assigns_stay_static(body, cs, &static_env_slots) {
                dropped.push(cs);
            }
        }
        if dropped.is_empty() {
            break;
        }
        for d in dropped {
            candidate_states.remove(&d);
            static_env_slots.remove(&d);
        }
    }

    if candidate_states.is_empty() {
        return None;
    }

    // Distinguish genuine finite control/stack state variables (`pc`, `state`, `sp`)
    // from dynamic input cursors or runtime counters (`pos = 0; pos += 1`, `steps += 1`):
    // - `primary_states`: index a static array/string (`prog[pc]`), or are compared against a
    //   static constant/length in `cond`/`If`/`Switch` (`pc < len(prog)`, `state == 0`).
    // - `stack_states`: index a fixed-size local `[T; N]` array (`stack[sp & 7]`).
    let static_data_slots: HashSet<usize> = outer_env
        .arr_slots()
        .into_iter()
        .chain(outer_env.str_slots())
        .collect();
    let mut primary_states = Vec::new();
    let mut all_state_slots = Vec::new();
    let slot_roles = classify_state_slot_roles(
        cond,
        body,
        &candidate_states,
        &static_data_slots,
        &static_env_slots,
    );
    for &cs in &candidate_states {
        let (is_primary, is_stack) = slot_roles.get(&cs).copied().unwrap_or((false, false));
        if is_primary {
            primary_states.push(cs);
            all_state_slots.push(cs);
        } else if is_stack {
            all_state_slots.push(cs);
        }
    }
    if primary_states.is_empty() {
        return None;
    }
    primary_states.sort_unstable();
    all_state_slots.sort_unstable();

    let res = run_polyvariant_cfg_bfs(
        &all_state_slots,
        cond,
        body,
        outer_env,
        &mutated,
        prog_strings,
        report,
    )
    .or_else(|| {
        if all_state_slots.len() > primary_states.len() {
            run_polyvariant_cfg_bfs(
                &primary_states,
                cond,
                body,
                outer_env,
                &mutated,
                prog_strings,
                report,
            )
        } else {
            None
        }
    })?;

    // Invalidate all loop-mutated slots in `outer_env` after the loop
    for &m in &mutated {
        outer_env.invalidate(m);
    }

    Some(res)
}

/// Classifies every candidate state slot's role (primary / stack) in a SINGLE
/// walk of `cond` + `body`, instead of one full walk per slot. The per-slot
/// version ran `expr_mentions_slot` for every expr node for every candidate
/// slot; this version collects the mentioned-slot set once per classification
/// event and updates all candidate slots at once. Semantics are identical to
/// the previous per-slot `classify_state_slot_role`.
fn classify_state_slot_roles(
    cond: &SirExpr,
    body: &[SirStmt],
    candidate_states: &HashSet<usize>,
    static_data_slots: &HashSet<usize>,
    static_env_slots: &HashSet<usize>,
) -> HashMap<usize, (bool, bool)> {
    type Role = (bool, bool);
    let mut roles: HashMap<usize, Role> = HashMap::new();
    let mut mentioned: HashSet<usize> = HashSet::new();

    fn mark(
        roles: &mut HashMap<usize, Role>,
        candidate_states: &HashSet<usize>,
        mentioned: &HashSet<usize>,
        primary: bool,
        stack: bool,
    ) {
        for &s in mentioned {
            if candidate_states.contains(&s) {
                let e = roles.entry(s).or_insert((false, false));
                e.0 |= primary;
                e.1 |= stack;
            }
        }
    }

    fn walk_expr(
        e: &SirExpr,
        in_guard: bool,
        roles: &mut HashMap<usize, Role>,
        candidate_states: &HashSet<usize>,
        static_data_slots: &HashSet<usize>,
        static_env_slots: &HashSet<usize>,
        mentioned: &mut HashSet<usize>,
    ) {
        match e {
            SirExpr::Index { base_slot, idx, .. } | SirExpr::SafeGetOr { base_slot, idx, .. } => {
                mentioned.clear();
                collect_read_slots_expr(idx, mentioned);
                let primary = static_data_slots.contains(base_slot);
                mark(roles, candidate_states, mentioned, primary, !primary);
                walk_expr(idx, false, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
            }
            SirExpr::StdCall { func, args } => {
                if matches!(func, StdFn::SliceGet { .. } | StdFn::StrByteAt) && args.len() >= 2 {
                    if let SirExpr::Var(b) = &args[0] {
                        if static_data_slots.contains(b) {
                            mentioned.clear();
                            collect_read_slots_expr(&args[1], mentioned);
                            mark(roles, candidate_states, mentioned, true, false);
                        }
                    }
                }
                for a in args {
                    walk_expr(a, false, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                }
            }
            SirExpr::Binary {
                op: BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge,
                lhs,
                rhs,
                ..
            } => {
                if in_guard
                    && expr_only_uses_slots(lhs, static_env_slots)
                    && expr_only_uses_slots(rhs, static_env_slots)
                {
                    mentioned.clear();
                    collect_read_slots_expr(lhs, mentioned);
                    collect_read_slots_expr(rhs, mentioned);
                    mark(roles, candidate_states, mentioned, true, false);
                }
                walk_expr(lhs, in_guard, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                walk_expr(rhs, in_guard, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
            }
            SirExpr::Binary { lhs, rhs, .. } => {
                walk_expr(lhs, in_guard, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                walk_expr(rhs, in_guard, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
            }
            SirExpr::Unary { expr, .. } => walk_expr(expr, in_guard, roles, candidate_states, static_data_slots, static_env_slots, mentioned),
            SirExpr::Select { cond, then_val, else_val } => {
                walk_expr(cond, true, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                walk_expr(then_val, in_guard, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                walk_expr(else_val, in_guard, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
            }
            _ => {}
        }
    }

    fn walk_stmts(
        stmts: &[SirStmt],
        roles: &mut HashMap<usize, Role>,
        candidate_states: &HashSet<usize>,
        static_data_slots: &HashSet<usize>,
        static_env_slots: &HashSet<usize>,
        mentioned: &mut HashSet<usize>,
    ) {
        for st in stmts {
            match st {
                SirStmt::Let { init: e, .. }
                | SirStmt::Assign { val: e, .. }
                | SirStmt::Expr(e)
                | SirStmt::Return(Some(e)) => {
                    walk_expr(e, false, roles, candidate_states, static_data_slots, static_env_slots, mentioned)
                }
                SirStmt::IndexAssign { idx, val, .. } => {
                    mentioned.clear();
                    collect_read_slots_expr(idx, mentioned);
                    mark(roles, candidate_states, mentioned, false, true);
                    walk_expr(idx, false, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    walk_expr(val, false, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                }
                SirStmt::If { cond, then_body, else_body } => {
                    walk_expr(cond, true, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    walk_stmts(then_body, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    walk_stmts(else_body, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                }
                SirStmt::Switch { scrut, cases, default_body } => {
                    if expr_only_uses_slots(scrut, static_env_slots) {
                        mentioned.clear();
                        collect_read_slots_expr(scrut, mentioned);
                        mark(roles, candidate_states, mentioned, true, false);
                    }
                    walk_expr(scrut, true, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    for (_, cb) in cases {
                        walk_stmts(cb, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    }
                    walk_stmts(default_body, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                }
                SirStmt::While { cond, body } => {
                    walk_expr(cond, true, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    walk_stmts(body, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                }
                SirStmt::ForRange { start, end, body, .. } => {
                    walk_expr(start, false, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    walk_expr(end, false, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                    walk_stmts(body, roles, candidate_states, static_data_slots, static_env_slots, mentioned);
                }
                _ => {}
            }
        }
    }

    walk_expr(cond, true, &mut roles, candidate_states, static_data_slots, static_env_slots, &mut mentioned);
    walk_stmts(body, &mut roles, candidate_states, static_data_slots, static_env_slots, &mut mentioned);
    roles
}

fn run_polyvariant_cfg_bfs(
    state_slots: &[usize],
    cond: &SirExpr,
    body: &[SirStmt],
    outer_env: &MixEnv,
    mutated: &HashSet<usize>,
    prog_strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> Option<Vec<SirStmt>> {
    let init_state: Vec<(usize, i64)> = state_slots
        .iter()
        .map(|&s| (s, outer_env.int(s).expect("state slot has a known integer value")))
        .collect();

    // Build base environment containing only loop-invariant static facts (`prog`, `pat`, `len`, etc.)
    let mut base_env = outer_env.clone();
    for &m in mutated {
        base_env.invalidate(m);
    }

    // Explore reachable state tuples `σ` via BFS!
    let mut state_to_entry_bb: HashMap<Vec<(usize, i64)>, usize> = HashMap::new();
    let mut queue: VecDeque<Vec<(usize, i64)>> = VecDeque::new();
    let mut blocks: Vec<SirCfgBlock> = Vec::new();
    // Placeholder jumps pointing to `state_vec` resolved once all state entry blocks exist
    let mut unresolved_state_jumps: Vec<(usize, bool, Vec<(usize, i64)>)> = Vec::new();

    state_to_entry_bb.insert(init_state.clone(), 0);
    queue.push_back(init_state);

    // Pre-allocate block IDs cleanly: reserve block 0 for `init_state`
    blocks.push(SirCfgBlock {
        id: 0,
        stmts: Vec::new(),
        term: SirCfgTerm::ExitCfg,
    });

    while let Some(sigma) = queue.pop_front() {
        if state_to_entry_bb.len() > MAX_FUTAMURA_CFG_STATES {
            return None;
        }
        // Higman–Kruskal magnitude bound to prevent infinite state growth on non-bounded counters
        if sigma
            .iter()
            .any(|(_, v)| v.unsigned_abs() > MAX_STATE_MAGNITUDE)
        {
            return None;
        }

        let entry_bb = state_to_entry_bb[&sigma];
        let mut step_env = base_env.clone();
        for &(s, v) in &sigma {
            step_env.set_int(s, v);
        }

        let p_cond = peval_expr(cond, &step_env, prog_strings);
        match p_cond {
            SirExpr::Bool(false) => {
                blocks[entry_bb] = SirCfgBlock {
                    id: entry_bb,
                    stmts: Vec::new(),
                    term: SirCfgTerm::ExitCfg,
                };
            }
            SirExpr::Bool(true) => {
                let tree = trace_body_symbolic(body, step_env, state_slots, prog_strings, report)?;
                materialize_trace_tree(
                    tree,
                    entry_bb,
                    &mut blocks,
                    &mut state_to_entry_bb,
                    &mut queue,
                    &mut unresolved_state_jumps,
                );
            }
            dyn_cond => {
                // Streaming DFA / Lexer / Regex loop (`while pos < n` with static `state`!):
                // Emit header guard block `if dyn_cond -> body_bb else -> ExitCfg`!
                let body_bb = blocks.len();
                blocks.push(SirCfgBlock {
                    id: body_bb,
                    stmts: Vec::new(),
                    term: SirCfgTerm::ExitCfg,
                });
                let mut exit_stmts = Vec::with_capacity(sigma.len());
                for &(s, v) in &sigma {
                    exit_stmts.push(SirStmt::Assign {
                        slot: s,
                        val: SirExpr::Int(v),
                    });
                }
                let exit_bb = blocks.len();
                blocks.push(SirCfgBlock {
                    id: exit_bb,
                    stmts: exit_stmts,
                    term: SirCfgTerm::ExitCfg,
                });
                blocks[entry_bb] = SirCfgBlock {
                    id: entry_bb,
                    stmts: Vec::new(),
                    term: SirCfgTerm::Branch {
                        cond: dyn_cond,
                        then_bb: body_bb,
                        else_bb: exit_bb,
                    },
                };
                let tree = trace_body_symbolic(body, step_env, state_slots, prog_strings, report)?;
                materialize_trace_tree(
                    tree,
                    body_bb,
                    &mut blocks,
                    &mut state_to_entry_bb,
                    &mut queue,
                    &mut unresolved_state_jumps,
                );
            }
        }
    }

    // Resolve all deferred `NextState(sigma)` transitions!
    for (bb_id, is_then, target_sigma) in unresolved_state_jumps {
        let target_bb = *state_to_entry_bb.get(&target_sigma)?;
        match &mut blocks[bb_id].term {
            SirCfgTerm::Jump(dst) => *dst = target_bb,
            SirCfgTerm::Branch {
                then_bb, else_bb, ..
            } => {
                if is_then {
                    *then_bb = target_bb;
                } else {
                    *else_bb = target_bb;
                }
            }
            _ => {}
        }
    }

    for (sigma, &bb_id) in &state_to_entry_bb {
        if matches!(blocks[bb_id].term, SirCfgTerm::ExitCfg) && blocks[bb_id].stmts.is_empty() {
            for &(s, v) in sigma {
                blocks[bb_id].stmts.push(SirStmt::Assign {
                    slot: s,
                    val: SirExpr::Int(v),
                });
            }
        }
    }
    let state_set: HashSet<usize> = state_slots.iter().copied().collect();
    for b in &mut blocks {
        if !matches!(b.term, SirCfgTerm::ExitCfg) {
            b.stmts.retain(|st| {
                !matches!(st, SirStmt::Assign { slot, .. } if state_set.contains(slot))
            });
        }
    }

    // Fuse linear superblock chains & compact unreachable blocks!
    let compacted = compact_and_fuse_cfg_blocks(0, blocks);

    let num_states = state_to_entry_bb.len();
    report.supercomp_futamura_projections += 1;
    report.futamura_direct_cfg_states += num_states;
    report.estimated_cycles_saved += (num_states as u64) * 32;
    report.notes.push(format!(
        "Direct LIR Futamura CFG: lowered {num_states}-state interpreter into {} zero-dispatch native basic block(s)",
        compacted.len()
    ));

    // Fast path: if the entire CFG collapsed to 1 straight-line block ending in `ExitCfg` or `Return`,
    // emit pure straight-line statements without even wrapping in `CfgGraph`!
    if compacted.len() == 1 {
        let only = &compacted[0];
        match &only.term {
            SirCfgTerm::ExitCfg => return Some(only.stmts.clone()),
            SirCfgTerm::Return(r) => {
                let mut v = only.stmts.clone();
                v.push(SirStmt::Return(r.clone()));
                return Some(v);
            }
            _ => {}
        }
    }

    Some(vec![SirStmt::CfgGraph {
        entry: 0,
        blocks: compacted,
    }])
}

fn trace_body_symbolic(
    stmts: &[SirStmt],
    env: MixEnv,
    state_slots: &[usize],
    prog_strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> Option<TraceTree> {
    trace_slice(stmts, 0, env, state_slots, prog_strings, report)
}

fn trace_slice(
    stmts: &[SirStmt],
    idx: usize,
    mut env: MixEnv,
    state_slots: &[usize],
    prog_strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> Option<TraceTree> {
    let mut emitted = Vec::new();
    let mut i = idx;
    while i < stmts.len() {
        match &stmts[i] {
            SirStmt::Let { slot, init } => {
                env.invalidate(*slot);
                let p_init = peval_expr(init, &env, prog_strings);
                record_scalar_fact(*slot, &p_init, &mut env, prog_strings);
                emitted.push(SirStmt::Let {
                    slot: *slot,
                    init: p_init,
                });
                i += 1;
            }
            SirStmt::Assign { slot, val } => {
                let p_val = peval_expr(val, &env, prog_strings);
                if state_slots.contains(slot) {
                    // Must fold to a concrete integer along every symbolic path!
                    let SirExpr::Int(v) = p_val else {
                        return None;
                    };
                    env.set_int(*slot, v);
                } else {
                    env.invalidate(*slot);
                    record_scalar_fact(*slot, &p_val, &mut env, prog_strings);
                    emitted.push(SirStmt::Assign {
                        slot: *slot,
                        val: p_val,
                    });
                }
                i += 1;
            }
            SirStmt::IndexAssign { base_slot, idx: ix, val } => {
                let p_ix = peval_expr(ix, &env, prog_strings);
                let p_val = peval_expr(val, &env, prog_strings);
                emitted.push(SirStmt::IndexAssign {
                    base_slot: *base_slot,
                    idx: p_ix,
                    val: p_val,
                });
                i += 1;
            }
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => {
                let p_val = peval_expr(val, &env, prog_strings);
                emitted.push(SirStmt::FieldAssign {
                    base_slot: *base_slot,
                    offset_slots: *offset_slots,
                    val: p_val,
                });
                i += 1;
            }
            SirStmt::Expr(e) => {
                let pe = peval_expr(e, &env, prog_strings);
                invalidate_mutated_by_expr(&pe, &mut env);
                emitted.push(SirStmt::Expr(pe));
                i += 1;
            }
            SirStmt::Return(opt_e) => {
                let pe = opt_e.as_ref().map(|e| peval_expr(e, &env, prog_strings));
                return Some(wrap_seq(emitted, TraceTree::Return(pe)));
            }
            SirStmt::Break => {
                for &s in state_slots {
                    if let Some(v) = env.int(s) {
                        emitted.push(SirStmt::Assign {
                            slot: s,
                            val: SirExpr::Int(v),
                        });
                    }
                }
                return Some(wrap_seq(emitted, TraceTree::ExitLoop));
            }
            SirStmt::Continue => {
                let next_sigma = extract_sigma(state_slots, &env)?;
                return Some(wrap_seq(emitted, TraceTree::NextState(next_sigma)));
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let p_cond = peval_expr(cond, &env, prog_strings);
                let rest = &stmts[i + 1..];
                if let SirExpr::Bool(b) = p_cond {
                    report.supercomp_branches_pruned += 1;
                    let mut combined = if b {
                        then_body.clone()
                    } else {
                        else_body.clone()
                    };
                    combined.extend_from_slice(rest);
                    let sub = trace_slice(&combined, 0, env, state_slots, prog_strings, report)?;
                    return Some(wrap_seq(emitted, sub));
                } else {
                    // Dynamic branch inside opcode (e.g. `OP_JZ` / `OP_JLT` / Regex char match!):
                    // Splice `rest` onto each arm and trace both symbolically so each path
                    // resolves its own exact `next_sigma`!
                    if rest.len() > 32 {
                        return None;
                    }
                    let mut t_all = then_body.clone();
                    t_all.extend_from_slice(rest);
                    let mut e_all = else_body.clone();
                    e_all.extend_from_slice(rest);

                    // Clear non-state dynamic scalar facts that might differ, keep `state_slots` & static arrays!
                    let t_tree =
                        trace_slice(&t_all, 0, env.clone(), state_slots, prog_strings, report)?;
                    let e_tree = trace_slice(&e_all, 0, env, state_slots, prog_strings, report)?;
                    return Some(wrap_seq(
                        emitted,
                        TraceTree::Branch {
                            cond: p_cond,
                            then_tree: Box::new(t_tree),
                            else_tree: Box::new(e_tree),
                        },
                    ));
                }
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                let p_scrut = peval_expr(scrut, &env, prog_strings);
                let SirExpr::Int(v) = p_scrut else {
                    return None;
                };
                report.supercomp_branches_pruned += 1;
                let chosen = cases
                    .iter()
                    .find(|(vals, _)| vals.contains(&v))
                    .map(|(_, b)| b.as_slice())
                    .unwrap_or(default_body.as_slice());
                let mut combined = chosen.to_vec();
                combined.extend_from_slice(&stmts[i + 1..]);
                let sub = trace_slice(&combined, 0, env, state_slots, prog_strings, report)?;
                return Some(wrap_seq(emitted, sub));
            }
            _ => return None,
        }
    }

    let next_sigma = extract_sigma(state_slots, &env)?;
    Some(wrap_seq(emitted, TraceTree::NextState(next_sigma)))
}

fn wrap_seq(mut prefix: Vec<SirStmt>, tree: TraceTree) -> TraceTree {
    if prefix.is_empty() {
        return tree;
    }
    match tree {
        TraceTree::Seq(mut more, tail) => {
            prefix.append(&mut more);
            TraceTree::Seq(prefix, tail)
        }
        other => TraceTree::Seq(prefix, Box::new(other)),
    }
}

fn extract_sigma(state_slots: &[usize], env: &MixEnv) -> Option<Vec<(usize, i64)>> {
    let mut out = Vec::with_capacity(state_slots.len());
    for &s in state_slots {
        out.push((s, env.int(s)?));
    }
    Some(out)
}

fn materialize_trace_tree(
    tree: TraceTree,
    cur_bb: usize,
    blocks: &mut Vec<SirCfgBlock>,
    state_to_entry_bb: &mut HashMap<Vec<(usize, i64)>, usize>,
    queue: &mut VecDeque<Vec<(usize, i64)>>,
    unresolved: &mut Vec<(usize, bool, Vec<(usize, i64)>)>,
) {
    let mut stmts_acc = Vec::new();
    let mut node = tree;
    loop {
        match node {
            TraceTree::Seq(mut s, next) => {
                stmts_acc.append(&mut s);
                node = *next;
            }
            TraceTree::ExitLoop => {
                blocks[cur_bb] = SirCfgBlock {
                    id: cur_bb,
                    stmts: stmts_acc,
                    term: SirCfgTerm::ExitCfg,
                };
                return;
            }
            TraceTree::Return(r) => {
                blocks[cur_bb] = SirCfgBlock {
                    id: cur_bb,
                    stmts: stmts_acc,
                    term: SirCfgTerm::Return(r),
                };
                return;
            }
            TraceTree::NextState(sigma) => {
                let tgt = ensure_state_bb(&sigma, blocks, state_to_entry_bb, queue);
                blocks[cur_bb] = SirCfgBlock {
                    id: cur_bb,
                    stmts: stmts_acc,
                    term: SirCfgTerm::Jump(tgt),
                };
                unresolved.push((cur_bb, true, sigma));
                return;
            }
            TraceTree::Branch {
                cond,
                then_tree,
                else_tree,
            } => {
                // Optimization: if both `then_tree` and `else_tree` are direct `NextState` without statements,
                // avoid creating empty trampoline blocks!
                let then_bb = match then_tree.as_ref() {
                    TraceTree::NextState(sig) => {
                        let t = ensure_state_bb(sig, blocks, state_to_entry_bb, queue);
                        unresolved.push((cur_bb, true, sig.clone()));
                        Some(t)
                    }
                    _ => None,
                };
                let else_bb = match else_tree.as_ref() {
                    TraceTree::NextState(sig) => {
                        let e = ensure_state_bb(sig, blocks, state_to_entry_bb, queue);
                        unresolved.push((cur_bb, false, sig.clone()));
                        Some(e)
                    }
                    _ => None,
                };

                let t_id = then_bb.unwrap_or_else(|| {
                    let id = blocks.len();
                    blocks.push(SirCfgBlock {
                        id,
                        stmts: Vec::new(),
                        term: SirCfgTerm::ExitCfg,
                    });
                    id
                });
                let e_id = else_bb.unwrap_or_else(|| {
                    let id = blocks.len();
                    blocks.push(SirCfgBlock {
                        id,
                        stmts: Vec::new(),
                        term: SirCfgTerm::ExitCfg,
                    });
                    id
                });

                blocks[cur_bb] = SirCfgBlock {
                    id: cur_bb,
                    stmts: stmts_acc,
                    term: SirCfgTerm::Branch {
                        cond,
                        then_bb: t_id,
                        else_bb: e_id,
                    },
                };

                if then_bb.is_none() {
                    materialize_trace_tree(
                        *then_tree,
                        t_id,
                        blocks,
                        state_to_entry_bb,
                        queue,
                        unresolved,
                    );
                }
                if else_bb.is_none() {
                    materialize_trace_tree(
                        *else_tree,
                        e_id,
                        blocks,
                        state_to_entry_bb,
                        queue,
                        unresolved,
                    );
                }
                return;
            }
        }
    }
}

fn ensure_state_bb(
    sigma: &Vec<(usize, i64)>,
    blocks: &mut Vec<SirCfgBlock>,
    state_to_entry_bb: &mut HashMap<Vec<(usize, i64)>, usize>,
    queue: &mut VecDeque<Vec<(usize, i64)>>,
) -> usize {
    if let Some(&id) = state_to_entry_bb.get(sigma) {
        id
    } else {
        let id = blocks.len();
        blocks.push(SirCfgBlock {
            id,
            stmts: Vec::new(),
            term: SirCfgTerm::ExitCfg,
        });
        state_to_entry_bb.insert(sigma.clone(), id);
        queue.push_back(sigma.clone());
        id
    }
}

/// Fuses unconditional single-predecessor `Jump` chains (`B_a -> B_b` into one superblock),
/// threads empty jump-trampolines, and renumbers reachable blocks in DFS fallthrough order!
pub fn compact_and_fuse_cfg_blocks(entry: usize, mut blocks: Vec<SirCfgBlock>) -> Vec<SirCfgBlock> {
    if blocks.is_empty() {
        return blocks;
    }

    // 1. Thread empty `Jump(next)` trampolines (blocks with 0 statements and `Jump(dst)` where `dst != id`)
    for _ in 0..8 {
        let mut redirect: HashMap<usize, usize> = HashMap::new();
        for b in &blocks {
            if b.id != entry && b.stmts.is_empty() {
                if let SirCfgTerm::Jump(dst) = b.term {
                    if dst != b.id {
                        redirect.insert(b.id, dst);
                    }
                }
            }
        }
        if redirect.is_empty() {
            break;
        }
        for b in &mut blocks {
            match &mut b.term {
                SirCfgTerm::Jump(dst) => {
                    if let Some(&nd) = redirect.get(dst) {
                        *dst = nd;
                    }
                }
                SirCfgTerm::Branch {
                    then_bb, else_bb, ..
                } => {
                    if let Some(&nt) = redirect.get(then_bb) {
                        *then_bb = nt;
                    }
                    if let Some(&ne) = redirect.get(else_bb) {
                        *else_bb = ne;
                    }
                }
                _ => {}
            }
        }
    }

    // 2. Superblock chain fusion: if `B_a` ends in `Jump(B_b)`, `B_b != entry`, `B_b != B_a`,
    // and `B_b` has total predecessor count == 1, merge `B_b` directly into `B_a`!
    loop {
        let mut pred_count = vec![0usize; blocks.len()];
        pred_count[entry] += 2; // Never fuse into `entry` if jumped back to
        let mut reachable = vec![false; blocks.len()];
        let mut stack = vec![entry];
        reachable[entry] = true;
        while let Some(u) = stack.pop() {
            match blocks[u].term {
                SirCfgTerm::Jump(v) => {
                    pred_count[v] += 1;
                    if !reachable[v] {
                        reachable[v] = true;
                        stack.push(v);
                    }
                }
                SirCfgTerm::Branch {
                    then_bb, else_bb, ..
                } => {
                    pred_count[then_bb] += 1;
                    if !reachable[then_bb] {
                        reachable[then_bb] = true;
                        stack.push(then_bb);
                    }
                    pred_count[else_bb] += 1;
                    if !reachable[else_bb] {
                        reachable[else_bb] = true;
                        stack.push(else_bb);
                    }
                }
                _ => {}
            }
        }

        let mut fused_any = false;
        for u in 0..blocks.len() {
            if !reachable[u] {
                continue;
            }
            if let SirCfgTerm::Jump(v) = blocks[u].term {
                if v != u && v != entry && pred_count[v] == 1 {
                    let mut v_stmts = blocks[v].stmts.clone();
                    let v_term = blocks[v].term.clone();
                    blocks[u].stmts.append(&mut v_stmts);
                    blocks[u].term = v_term;
                    fused_any = true;
                    break;
                }
            }
        }
        if !fused_any {
            break;
        }
    }

    // 3. Lay out reachable blocks in fallthrough-friendly order (`else_bb` placed immediately after `Branch`!)
    let mut order = Vec::new();
    let mut visited = vec![false; blocks.len()];
    fn place_dfs(u: usize, blocks: &[SirCfgBlock], visited: &mut [bool], order: &mut Vec<usize>) {
        if visited[u] {
            return;
        }
        visited[u] = true;
        order.push(u);
        match blocks[u].term {
            SirCfgTerm::Jump(v) => place_dfs(v, blocks, visited, order),
            SirCfgTerm::Branch {
                then_bb, else_bb, ..
            } => {
                // Place `else_bb` immediately next so `jcc then_bb` falls through into `else_bb` with 0 extra jmp!
                place_dfs(else_bb, blocks, visited, order);
                place_dfs(then_bb, blocks, visited, order);
            }
            _ => {}
        }
    }
    place_dfs(entry, &blocks, &mut visited, &mut order);

    let mut old_to_new = HashMap::with_capacity(order.len());
    for (new_id, &old_id) in order.iter().enumerate() {
        old_to_new.insert(old_id, new_id);
    }

    let mut result = Vec::with_capacity(order.len());
    for (new_id, &old_id) in order.iter().enumerate() {
        let mut b = blocks[old_id].clone();
        b.id = new_id;
        b.term = match b.term {
            SirCfgTerm::Jump(v) => SirCfgTerm::Jump(old_to_new[&v]),
            SirCfgTerm::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                let nt = old_to_new[&then_bb];
                let ne = old_to_new[&else_bb];
                if nt == ne {
                    SirCfgTerm::Jump(nt)
                } else {
                    SirCfgTerm::Branch {
                        cond,
                        then_bb: nt,
                        else_bb: ne,
                    }
                }
            }
            other => other,
        };
        result.push(b);
    }
    result
}

/// Also promotes `While { Switch(Var(pc)) }` state machines synthesized by `supercompile.rs`
/// into direct zero-dispatch `SirStmt::CfgGraph` blocks!
pub fn promote_switch_loops_to_direct_cfg(func: &mut SirFunc, report: &mut SuperoptReport) {
    let mut used_outside = HashSet::new();
    let body = std::mem::take(&mut func.body);
    func.body = rewrite_switch_loops(body, &mut used_outside, report);
}

fn rewrite_switch_loops(
    stmts: Vec<SirStmt>,
    _used_outside: &mut HashSet<usize>,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut known_const_ints: HashMap<usize, i64> = HashMap::new();
    let mut out = Vec::with_capacity(stmts.len());

    for st in stmts {
        match st {
            SirStmt::Let { slot, init } => {
                if let SirExpr::Int(v) = &init {
                    known_const_ints.insert(slot, *v);
                } else {
                    known_const_ints.remove(&slot);
                }
                out.push(SirStmt::Let { slot, init });
            }
            SirStmt::Assign { slot, val } => {
                if let SirExpr::Int(v) = &val {
                    known_const_ints.insert(slot, *v);
                } else {
                    known_const_ints.remove(&slot);
                }
                out.push(SirStmt::Assign { slot, val });
            }
            SirStmt::While { cond, body } => {
                if let Some(cfg) = try_convert_while_switch_to_cfg(&cond, &body, &known_const_ints)
                {
                    let n_blocks = match &cfg {
                        SirStmt::CfgGraph { blocks, .. } => blocks.len(),
                        _ => 0,
                    };
                    report.futamura_direct_cfg_states += n_blocks;
                    report.notes.push(format!(
                        "Direct LIR State-Machine Lowering: promoted `while+switch` interpreter into {n_blocks} native basic blocks"
                    ));
                    known_const_ints.clear();
                    out.push(cfg);
                } else {
                    known_const_ints.clear();
                    let new_body = rewrite_switch_loops(body, _used_outside, report);
                    out.push(SirStmt::While {
                        cond,
                        body: new_body,
                    });
                }
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                known_const_ints.clear();
                out.push(SirStmt::If {
                    cond,
                    then_body: rewrite_switch_loops(then_body, _used_outside, report),
                    else_body: rewrite_switch_loops(else_body, _used_outside, report),
                });
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => {
                known_const_ints.clear();
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body: rewrite_switch_loops(body, _used_outside, report),
                    is_parallel,
                });
            }
            other => {
                let mut muts = HashSet::new();
                collect_mutated_slots_in_stmt(&other, &mut muts);
                for m in muts {
                    known_const_ints.remove(&m);
                }
                out.push(other);
            }
        }
    }
    out
}

fn try_convert_while_switch_to_cfg(
    cond: &SirExpr,
    body: &[SirStmt],
    known_const_ints: &HashMap<usize, i64>,
) -> Option<SirStmt> {
    if body.len() != 1 {
        return None;
    }
    let SirStmt::Switch {
        scrut: SirExpr::Var(pc_slot),
        cases,
        default_body,
    } = &body[0]
    else {
        return None;
    };
    if !matches!(default_body.as_slice(), [SirStmt::Break]) {
        return None;
    }
    let init_pc = *known_const_ints.get(pc_slot)?;
    // Verify `cond` is simply `pc < limit` or `true`
    let limit_opt = match cond {
        SirExpr::Bool(true) => None,
        SirExpr::Binary {
            op: BinOp::Lt,
            lhs,
            rhs,
            ..
        } => match (lhs.as_ref(), rhs.as_ref()) {
            (SirExpr::Var(s), SirExpr::Int(lim)) if *s == *pc_slot => Some(*lim),
            _ => return None,
        },
        _ => return None,
    };

    let mut pc_to_bb: HashMap<i64, usize> = HashMap::new();
    for (idx, (vals, _)) in cases.iter().enumerate() {
        if vals.len() != 1 {
            return None;
        }
        pc_to_bb.insert(vals[0], idx);
    }
    let entry_bb = *pc_to_bb.get(&init_pc)?;
    let exit_bb_id = cases.len();
    let mut blocks = Vec::with_capacity(cases.len() + 1);
    for (idx, (_, arm_stmts)) in cases.iter().enumerate() {
        blocks.push((idx, arm_stmts));
    }

    let resolve_pc_target = |next_pc: i64| -> usize {
        if let Some(lim) = limit_opt {
            if next_pc < 0 || next_pc >= lim {
                return exit_bb_id;
            }
        }
        pc_to_bb.get(&next_pc).copied().unwrap_or(exit_bb_id)
    };

    let mut cfg_blocks = Vec::with_capacity(cases.len() + 1);
    for (idx, _) in cases.iter().enumerate() {
        cfg_blocks.push(SirCfgBlock {
            id: idx,
            stmts: Vec::new(),
            term: SirCfgTerm::ExitCfg,
        });
    }
    cfg_blocks.push(SirCfgBlock {
        id: exit_bb_id,
        stmts: Vec::new(),
        term: SirCfgTerm::ExitCfg,
    });

    for (idx, arm_stmts) in blocks {
        build_arm_cfg_block(
            idx,
            arm_stmts,
            *pc_slot,
            &resolve_pc_target,
            &mut cfg_blocks,
        )?;
    }

    let compacted = compact_and_fuse_cfg_blocks(entry_bb, cfg_blocks);
    Some(SirStmt::CfgGraph {
        entry: 0,
        blocks: compacted,
    })
}

fn build_arm_cfg_block<F: Fn(i64) -> usize>(
    cur_bb: usize,
    stmts: &[SirStmt],
    pc_slot: usize,
    resolve_pc: &F,
    cfg_blocks: &mut Vec<SirCfgBlock>,
) -> Option<()> {
    if stmts.is_empty() {
        return None;
    }
    let prefix = &stmts[..stmts.len() - 1];
    // Ensure `pc_slot` is not read or written in `prefix`
    for st in prefix {
        if stmt_mentions_slot(st, pc_slot) {
            return None;
        }
    }
    let mut clean_prefix = prefix.to_vec();
    match &stmts[stmts.len() - 1] {
        SirStmt::Assign {
            slot,
            val: SirExpr::Int(next_pc),
        } if *slot == pc_slot => {
            cfg_blocks[cur_bb] = SirCfgBlock {
                id: cur_bb,
                stmts: clean_prefix,
                term: SirCfgTerm::Jump(resolve_pc(*next_pc)),
            };
            Some(())
        }
        SirStmt::Return(r) => {
            if r.as_ref().is_some_and(|e| expr_mentions_slot(e, pc_slot)) {
                return None;
            }
            cfg_blocks[cur_bb] = SirCfgBlock {
                id: cur_bb,
                stmts: clean_prefix,
                term: SirCfgTerm::Return(r.clone()),
            };
            Some(())
        }
        SirStmt::Break => {
            cfg_blocks[cur_bb] = SirCfgBlock {
                id: cur_bb,
                stmts: clean_prefix,
                term: SirCfgTerm::ExitCfg,
            };
            Some(())
        }
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } if !expr_mentions_slot(cond, pc_slot) => {
            let t_bb = cfg_blocks.len();
            cfg_blocks.push(SirCfgBlock {
                id: t_bb,
                stmts: Vec::new(),
                term: SirCfgTerm::ExitCfg,
            });
            let e_bb = cfg_blocks.len();
            cfg_blocks.push(SirCfgBlock {
                id: e_bb,
                stmts: Vec::new(),
                term: SirCfgTerm::ExitCfg,
            });
            let cond_c = cond.clone();
            cfg_blocks[cur_bb] = SirCfgBlock {
                id: cur_bb,
                stmts: std::mem::take(&mut clean_prefix),
                term: SirCfgTerm::Branch {
                    cond: cond_c,
                    then_bb: t_bb,
                    else_bb: e_bb,
                },
            };
            build_arm_cfg_block(t_bb, then_body, pc_slot, resolve_pc, cfg_blocks)?;
            build_arm_cfg_block(e_bb, else_body, pc_slot, resolve_pc, cfg_blocks)?;
            Some(())
        }
        _ => None,
    }
}

// ============================================================================
// 5. EXPRESSION PARTIAL EVALUATOR & DEAD STATIC SLOT PRUNER
// ============================================================================

fn peval_expr(e: &SirExpr, env: &MixEnv, prog_strings: &StringPool) -> SirExpr {
    match e {
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => e.clone(),
        SirExpr::Var(s) => {
            if let Some(v) = env.int(*s) {
                SirExpr::Int(v)
            } else if let Some(b) = env.bool_of(*s) {
                SirExpr::Bool(b)
            } else if let Some(sid) = env.str_of(*s) {
                SirExpr::StrId(sir_str_index(prog_strings, sid))
            } else {
                SirExpr::Var(*s)
            }
        }
        SirExpr::Unary { op, expr } => {
            let pe = peval_expr(expr, env, prog_strings);
            match (op, &pe) {
                (UnaryOp::Neg, SirExpr::Int(v)) => SirExpr::Int(v.wrapping_neg()),
                (UnaryOp::BitNot, SirExpr::Int(v)) => SirExpr::Int(!*v),
                (UnaryOp::Not, SirExpr::Bool(b)) => SirExpr::Bool(!*b),
                _ => SirExpr::Unary {
                    op: *op,
                    expr: Box::new(pe),
                },
            }
        }
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => {
            // Fast path: when one operand is a literal that makes the whole
            // expression collapse to the other operand (or a constant), peval
            // only the needed side. This avoids recursing into the literal and
            // a Box allocation for the collapsed `Binary` node. Mirrors the
            // algebraic-simplification match below, but applied to the raw
            // (un-peval'd) operands before any recursion.
            match (op, lhs.as_ref(), rhs.as_ref()) {
                (BinOp::And, SirExpr::Bool(true), _) => return peval_expr(rhs, env, prog_strings),
                (BinOp::And, _, SirExpr::Bool(true)) => return peval_expr(lhs, env, prog_strings),
                (BinOp::And, SirExpr::Bool(false), _) => return SirExpr::Bool(false),
                (BinOp::Or, SirExpr::Bool(false), _) => return peval_expr(rhs, env, prog_strings),
                (BinOp::Or, _, SirExpr::Bool(false)) => return peval_expr(lhs, env, prog_strings),
                (BinOp::Or, SirExpr::Bool(true), _) => return SirExpr::Bool(true),
                (BinOp::Add | BinOp::Sub | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr, _, SirExpr::Int(0)) => {
                    return peval_expr(lhs, env, prog_strings)
                }
                (BinOp::Add | BinOp::BitOr | BinOp::BitXor, SirExpr::Int(0), _) => {
                    return peval_expr(rhs, env, prog_strings)
                }
                (BinOp::Mul, _, SirExpr::Int(1)) => return peval_expr(lhs, env, prog_strings),
                (BinOp::Mul, SirExpr::Int(1), _) => return peval_expr(rhs, env, prog_strings),
                (BinOp::Mul | BinOp::BitAnd, _, SirExpr::Int(0))
                | (BinOp::Mul | BinOp::BitAnd, SirExpr::Int(0), _) => return SirExpr::Int(0),
                _ => {}
            }
            let l = peval_expr(lhs, env, prog_strings);
            let r = peval_expr(rhs, env, prog_strings);
            if let (SirExpr::Int(a), SirExpr::Int(b)) = (&l, &r) {
                return match op {
                    BinOp::Add => SirExpr::Int(a.wrapping_add(*b)),
                    BinOp::Sub => SirExpr::Int(a.wrapping_sub(*b)),
                    BinOp::Mul => SirExpr::Int(a.wrapping_mul(*b)),
                    BinOp::Div if *b != 0 && !(*a == i64::MIN && *b == -1) => SirExpr::Int(a / b),
                    BinOp::SafeDiv => SirExpr::Int(if *b == 0 || (*a == i64::MIN && *b == -1) { 0 } else { a / b }),
                    BinOp::Rem if *b != 0 && !(*a == i64::MIN && *b == -1) => SirExpr::Int(a % b),
                    BinOp::BitAnd => SirExpr::Int(a & b),
                    BinOp::BitOr => SirExpr::Int(a | b),
                    BinOp::BitXor => SirExpr::Int(a ^ b),
                    BinOp::Shl => SirExpr::Int(a.wrapping_shl((*b as u32) & 63)),
                    BinOp::Shr => SirExpr::Int(a.wrapping_shr((*b as u32) & 63)),
                    BinOp::Eq => SirExpr::Bool(a == b),
                    BinOp::Ne => SirExpr::Bool(a != b),
                    BinOp::Lt => SirExpr::Bool(a < b),
                    BinOp::Le => SirExpr::Bool(a <= b),
                    BinOp::Gt => SirExpr::Bool(a > b),
                    BinOp::Ge => SirExpr::Bool(a >= b),
                    _ => SirExpr::Binary {
                        op: *op,
                        lhs: Box::new(l),
                        rhs: Box::new(r),
                        lhs_iv: *lhs_iv,
                        rhs_iv: *rhs_iv,
                    },
                };
            }
            if let (SirExpr::Bool(a), SirExpr::Bool(b)) = (&l, &r) {
                return match op {
                    BinOp::And => SirExpr::Bool(*a && *b),
                    BinOp::Or => SirExpr::Bool(*a || *b),
                    BinOp::Eq => SirExpr::Bool(a == b),
                    BinOp::Ne => SirExpr::Bool(a != b),
                    _ => SirExpr::Bool(*a),
                };
            }
            // Algebraic specialization simplifications on mixed `(Static, Dynamic)` operands!
            match (op, &l, &r) {
                (BinOp::And, SirExpr::Bool(true), _) => return r,
                (BinOp::And, _, SirExpr::Bool(true)) => return l,
                (BinOp::And, SirExpr::Bool(false), _) => return SirExpr::Bool(false),
                (BinOp::Or, SirExpr::Bool(false), _) => return r,
                (BinOp::Or, _, SirExpr::Bool(false)) => return l,
                (BinOp::Or, SirExpr::Bool(true), _) => return SirExpr::Bool(true),
                (BinOp::Add | BinOp::Sub | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr, _, SirExpr::Int(0)) => return l,
                (BinOp::Add | BinOp::BitOr | BinOp::BitXor, SirExpr::Int(0), _) => return r,
                (BinOp::Mul, _, SirExpr::Int(1)) => return l,
                (BinOp::Mul, SirExpr::Int(1), _) => return r,
                (BinOp::Mul | BinOp::BitAnd, _, SirExpr::Int(0))
                | (BinOp::Mul | BinOp::BitAnd, SirExpr::Int(0), _) => return SirExpr::Int(0),
                _ => {}
            }
            let new_l_iv = match &l {
                SirExpr::Int(v) => Interval::exact(*v),
                _ => *lhs_iv,
            };
            let new_r_iv = match &r {
                SirExpr::Int(v) => Interval::exact(*v),
                _ => *rhs_iv,
            };
            SirExpr::Binary {
                op: *op,
                lhs: Box::new(l),
                rhs: Box::new(r),
                lhs_iv: new_l_iv,
                rhs_iv: new_r_iv,
            }
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            let pc = peval_expr(cond, env, prog_strings);
            if let SirExpr::Bool(b) = pc {
                if b {
                    peval_expr(then_val, env, prog_strings)
                } else {
                    peval_expr(else_val, env, prog_strings)
                }
            } else {
                SirExpr::Select {
                    cond: Box::new(pc),
                    then_val: Box::new(peval_expr(then_val, env, prog_strings)),
                    else_val: Box::new(peval_expr(else_val, env, prog_strings)),
                }
            }
        }
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => {
            let pi = peval_expr(idx, env, prog_strings);
            if let (Some(arr), SirExpr::Int(k)) = (env.arr(*base_slot), &pi) {
                if *k >= 0 && (*k as usize) < arr.len() {
                    return SirExpr::Int(arr[*k as usize]);
                }
            }
            SirExpr::Index {
                base_slot: *base_slot,
                idx: Box::new(pi),
                elem_size: *elem_size,
            }
        }
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => {
            let pi = peval_expr(idx, env, prog_strings);
            let pf = peval_expr(fallback, env, prog_strings);
            if let (Some(arr), SirExpr::Int(k)) = (env.arr(*base_slot), &pi) {
                if *k >= 0 && (*k as usize) < arr.len() {
                    return SirExpr::Int(arr[*k as usize]);
                } else {
                    return pf;
                }
            }
            SirExpr::SafeGetOr {
                base_slot: *base_slot,
                len: *len,
                idx: Box::new(pi),
                fallback: Box::new(pf),
            }
        }
        SirExpr::StdCall { func, args } => {
            // Preserve `Var(base_slot)` on static-array/slice intrinsics!
            match func {
                StdFn::SliceLen => {
                    if let Some(SirExpr::Var(s)) = args.first() {
                        if let Some(arr) = env.arr(*s) {
                            return SirExpr::Int(arr.len() as i64);
                        }
                    }
                }
                StdFn::SliceGet { .. } => {
                    if args.len() >= 2 {
                        let pi = peval_expr(&args[1], env, prog_strings);
                        if let (SirExpr::Var(s), SirExpr::Int(k)) = (&args[0], &pi) {
                            if let Some(arr) = env.arr(*s) {
                                if *k >= 0 && (*k as usize) < arr.len() {
                                    return SirExpr::Int(arr[*k as usize]);
                                }
                            }
                        }
                    }
                }
                StdFn::StrLen => {
                    if let Some(a0) = args.first() {
                        let pa = peval_expr(a0, env, prog_strings);
                        if let SirExpr::StrId(sid) = pa {
                            if let Ok(s) = prog_strings.resolve_index(sid) {
                                return SirExpr::Int(s.len() as i64);
                            }
                        }
                    }
                }
                StdFn::StrByteAt => {
                    if args.len() >= 2 {
                        let ps = peval_expr(&args[0], env, prog_strings);
                        let pi = peval_expr(&args[1], env, prog_strings);
                        if let (SirExpr::StrId(sid), SirExpr::Int(k)) = (ps, pi) {
                            if let Ok(s) = prog_strings.resolve_index(sid) {
                                let bytes = s.as_bytes();
                                let v = if k >= 0 && (k as usize) < bytes.len() {
                                    i64::from(bytes[k as usize])
                                } else {
                                    -1
                                };
                                return SirExpr::Int(v);
                            }
                        }
                    }
                }
                _ => {}
            }
            let p_args: Vec<SirExpr> = args
                .iter()
                .map(|a| peval_expr(a, env, prog_strings))
                .collect();
            SirExpr::StdCall {
                func: *func,
                args: p_args,
            }
        }
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name: func_name.clone(),
            args: args
                .iter()
                .map(|a| peval_expr(a, env, prog_strings))
                .collect(),
        },
        SirExpr::Min(a, b) => {
            let pa = peval_expr(a, env, prog_strings);
            let pb = peval_expr(b, env, prog_strings);
            if let (SirExpr::Int(va), SirExpr::Int(vb)) = (&pa, &pb) {
                SirExpr::Int((*va).min(*vb))
            } else {
                SirExpr::Min(Box::new(pa), Box::new(pb))
            }
        }
        SirExpr::Max(a, b) => {
            let pa = peval_expr(a, env, prog_strings);
            let pb = peval_expr(b, env, prog_strings);
            if let (SirExpr::Int(va), SirExpr::Int(vb)) = (&pa, &pb) {
                SirExpr::Int((*va).max(*vb))
            } else {
                SirExpr::Max(Box::new(pa), Box::new(pb))
            }
        }
        SirExpr::Clamp(v, lo, hi) => {
            let pv = peval_expr(v, env, prog_strings);
            let plo = peval_expr(lo, env, prog_strings);
            let phi = peval_expr(hi, env, prog_strings);
            if let (SirExpr::Int(vv), SirExpr::Int(l), SirExpr::Int(h)) = (&pv, &plo, &phi) {
                SirExpr::Int((*vv).clamp(*l, *h))
            } else {
                SirExpr::Clamp(Box::new(pv), Box::new(plo), Box::new(phi))
            }
        }
        SirExpr::Abs(a) => {
            let pa = peval_expr(a, env, prog_strings);
            if let SirExpr::Int(v) = pa {
                SirExpr::Int(v.wrapping_abs())
            } else {
                SirExpr::Abs(Box::new(pa))
            }
        }
        SirExpr::Popcnt(a) => {
            let pa = peval_expr(a, env, prog_strings);
            if let SirExpr::Int(v) = pa {
                SirExpr::Int((v as u64).count_ones() as i64)
            } else {
                SirExpr::Popcnt(Box::new(pa))
            }
        }
        SirExpr::Tzcnt(a) => {
            let pa = peval_expr(a, env, prog_strings);
            if let SirExpr::Int(v) = pa {
                SirExpr::Int((v as u64).trailing_zeros() as i64)
            } else {
                SirExpr::Tzcnt(Box::new(pa))
            }
        }
        SirExpr::Lzcnt(a) => {
            let pa = peval_expr(a, env, prog_strings);
            if let SirExpr::Int(v) = pa {
                SirExpr::Int((v as u64).leading_zeros() as i64)
            } else {
                SirExpr::Lzcnt(Box::new(pa))
            }
        }
        SirExpr::ParReduce {
            iter_slot,
            start,
            end,
            init,
            op: rop @ ReduceOp::Add,
            body_expr,
        } => SirExpr::ParReduce {
            iter_slot: *iter_slot,
            start: Box::new(peval_expr(start, env, prog_strings)),
            end: Box::new(peval_expr(end, env, prog_strings)),
            init: Box::new(peval_expr(init, env, prog_strings)),
            op: *rop,
            body_expr: Box::new(body_expr.as_ref().clone()),
        },
        other => other.clone(),
    }
}

fn try_eval_static_array(e: &SirExpr, env: &MixEnv) -> Option<Vec<i64>> {
    match e {
        SirExpr::Var(s) => env.arr(*s).cloned(),
        SirExpr::StdCall {
            func: StdFn::SliceFromArray,
            args,
        } => {
            if let Some(SirExpr::Var(s)) = args.first() {
                env.arr(*s).cloned()
            } else {
                None
            }
        }
        SirExpr::ArrayLit { elems, .. } => {
            let mut out = Vec::with_capacity(elems.len());
            for el in elems {
                match el {
                    SirExpr::Int(v) => out.push(*v),
                    SirExpr::Var(s) => out.push(env.int(*s)?),
                    _ => return None,
                }
            }
            Some(out)
        }
        SirExpr::ArrayRepeat { val, len, .. } if *len <= 4096 => match val.as_ref() {
            SirExpr::Int(v) => Some(vec![*v; *len]),
            SirExpr::Var(s) => Some(vec![env.int(*s)?; *len]),
            _ => None,
        },
        _ => None,
    }
}

fn record_scalar_fact(slot: usize, val: &SirExpr, env: &mut MixEnv, prog_strings: &StringPool) {
    match val {
        SirExpr::Int(v) => {
            env.set_int(slot, *v);
        }
        SirExpr::Bool(b) => {
            env.set_bool(slot, *b);
        }
        SirExpr::StrId(sid) => {
            let r = prog_strings
                .adopt(*sid)
                .unwrap_or_else(|e| panic!("internal: SIR string index rejected ({})", e.code()));
            env.set_str(slot, r);
        }
        _ => {}
    }
}

fn invalidate_mutated_by_expr(e: &SirExpr, env: &mut MixEnv) {
    if let SirExpr::StdCall {
        func: StdFn::SretStore { .. } | StdFn::SliceSet { .. } | StdFn::BufWrite | StdFn::ArraySort | StdFn::ArrayReverse,
        args,
    } = e
    {
        if let Some(SirExpr::Var(s)) = args.first() {
            env.remove_arr(*s);
        }
    }
}

fn stmts_diverge(stmts: &[SirStmt]) -> bool {
    stmts.last().is_some_and(|s| {
        matches!(
            s,
            SirStmt::Return(_) | SirStmt::Break | SirStmt::Continue
        )
    })
}

fn body_contains_break_or_continue(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|st| match st {
        SirStmt::Break | SirStmt::Continue => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => {
            body_contains_break_or_continue(then_body) || body_contains_break_or_continue(else_body)
        }
        _ => false,
    })
}

fn body_reads_known_static(stmts: &[SirStmt], env: &MixEnv, iter_slot: usize) -> bool {
    fn check_e(e: &SirExpr, env: &MixEnv, iter_slot: usize) -> bool {
        match e {
            SirExpr::Index { base_slot, idx, .. } | SirExpr::SafeGetOr { base_slot, idx, .. } => {
                (env.has_arr(*base_slot) && expr_mentions_slot(idx, iter_slot))
                    || check_e(idx, env, iter_slot)
            }
            SirExpr::StdCall {
                func: StdFn::SliceGet { .. } | StdFn::StrByteAt,
                args,
            } if args.len() >= 2 => {
                if let SirExpr::Var(s) = &args[0] {
                    if (env.has_arr(*s) || env.has_str(*s))
                        && expr_mentions_slot(&args[1], iter_slot)
                    {
                        return true;
                    }
                }
                args.iter().any(|a| check_e(a, env, iter_slot))
            }
            SirExpr::Binary { lhs, rhs, .. } => {
                check_e(lhs, env, iter_slot) || check_e(rhs, env, iter_slot)
            }
            SirExpr::Unary { expr, .. } => check_e(expr, env, iter_slot),
            SirExpr::StdCall { args, .. } | SirExpr::Call { args, .. } => {
                args.iter().any(|a| check_e(a, env, iter_slot))
            }
            _ => false,
        }
    }
    stmts.iter().any(|st| match st {
        SirStmt::Let { init, .. } => check_e(init, env, iter_slot),
        SirStmt::Assign { val, .. } => check_e(val, env, iter_slot),
        SirStmt::IndexAssign { idx, val, .. } => {
            check_e(idx, env, iter_slot) || check_e(val, env, iter_slot)
        }
        SirStmt::Expr(e) => check_e(e, env, iter_slot),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            check_e(cond, env, iter_slot)
                || body_reads_known_static(then_body, env, iter_slot)
                || body_reads_known_static(else_body, env, iter_slot)
        }
        _ => false,
    })
}

fn all_assigns_stay_static(
    stmts: &[SirStmt],
    target_slot: usize,
    static_slots: &HashSet<usize>,
) -> bool {
    let mut local_static = static_slots.clone();
    check_static_assigns_seq(stmts, target_slot, &mut local_static)
}

fn check_static_assigns_seq(
    stmts: &[SirStmt],
    target_slot: usize,
    static_slots: &mut HashSet<usize>,
) -> bool {
    for st in stmts {
        match st {
            SirStmt::Let { slot, init } => {
                if expr_only_uses_slots(init, static_slots) {
                    static_slots.insert(*slot);
                } else {
                    static_slots.remove(slot);
                }
            }
            SirStmt::Assign { slot, val } => {
                if *slot == target_slot && !expr_only_uses_slots(val, static_slots) {
                    return false;
                }
                if expr_only_uses_slots(val, static_slots) {
                    static_slots.insert(*slot);
                } else if *slot != target_slot {
                    static_slots.remove(slot);
                }
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                let mut s_t = static_slots.clone();
                let mut s_e = static_slots.clone();
                if !check_static_assigns_seq(then_body, target_slot, &mut s_t)
                    || !check_static_assigns_seq(else_body, target_slot, &mut s_e)
                {
                    return false;
                }
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, cb) in cases {
                    let mut s_c = static_slots.clone();
                    if !check_static_assigns_seq(cb, target_slot, &mut s_c) {
                        return false;
                    }
                }
                let mut s_d = static_slots.clone();
                if !check_static_assigns_seq(default_body, target_slot, &mut s_d) {
                    return false;
                }
            }
            SirStmt::While { .. } | SirStmt::ForRange { .. } => {
                let mut inner_mut = HashSet::new();
                collect_mutated_slots_in_stmt(st, &mut inner_mut);
                if inner_mut.contains(&target_slot) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn expr_only_uses_slots(e: &SirExpr, allowed: &HashSet<usize>) -> bool {
    match e {
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => true,
        SirExpr::Var(s) => allowed.contains(s),
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr) => expr_only_uses_slots(expr, allowed),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs) => {
            expr_only_uses_slots(lhs, allowed) && expr_only_uses_slots(rhs, allowed)
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            expr_only_uses_slots(a, allowed)
                && expr_only_uses_slots(b, allowed)
                && expr_only_uses_slots(c, allowed)
        }
        SirExpr::Index { base_slot, idx, .. } | SirExpr::SafeGetOr { base_slot, idx, .. } => {
            allowed.contains(base_slot) && expr_only_uses_slots(idx, allowed)
        }
        SirExpr::StdCall { func, args } => {
            func.is_pure() && args.iter().all(|a| expr_only_uses_slots(a, allowed))
        }
        _ => false,
    }
}

fn collect_mutated_slots_in_stmts(stmts: &[SirStmt], out: &mut HashSet<usize>) {
    for st in stmts {
        collect_mutated_slots_in_stmt(st, out);
    }
}

fn collect_mutated_slots_in_stmt(st: &SirStmt, out: &mut HashSet<usize>) {
    match st {
        SirStmt::Let { slot, .. } | SirStmt::Assign { slot, .. } => {
            out.insert(*slot);
        }
        SirStmt::IndexAssign { base_slot, .. } | SirStmt::FieldAssign { base_slot, .. } => {
            out.insert(*base_slot);
        }
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => {
            collect_mutated_slots_in_stmts(then_body, out);
            collect_mutated_slots_in_stmts(else_body, out);
        }
        SirStmt::While { body, .. } => collect_mutated_slots_in_stmts(body, out),
        SirStmt::ForRange {
            iter_slot, body, ..
        } => {
            out.insert(*iter_slot);
            collect_mutated_slots_in_stmts(body, out);
        }
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => {
            for (_, cb) in cases {
                collect_mutated_slots_in_stmts(cb, out);
            }
            collect_mutated_slots_in_stmts(default_body, out);
        }
        SirStmt::CfgGraph { blocks, .. } => {
            for b in blocks {
                collect_mutated_slots_in_stmts(&b.stmts, out);
            }
        }
        _ => {}
    }
}

fn expr_is_side_effect_free(e: &SirExpr) -> bool {
    match e {
        SirExpr::Int(_)
        | SirExpr::FloatBits(_)
        | SirExpr::Bool(_)
        | SirExpr::StrId(_)
        | SirExpr::Var(_) => true,
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr) => expr_is_side_effect_free(expr),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs) => {
            expr_is_side_effect_free(lhs) && expr_is_side_effect_free(rhs)
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            expr_is_side_effect_free(a)
                && expr_is_side_effect_free(b)
                && expr_is_side_effect_free(c)
        }
        SirExpr::Index { idx, .. } | SirExpr::SafeGetOr { idx, .. } => expr_is_side_effect_free(idx),
        SirExpr::ArrayLit { elems, .. } => elems.iter().all(expr_is_side_effect_free),
        SirExpr::ArrayRepeat { val, .. } => expr_is_side_effect_free(val),
        SirExpr::StdCall { func, args } => func.is_pure() && args.iter().all(expr_is_side_effect_free),
        _ => false,
    }
}

fn collect_read_slots_expr(e: &SirExpr, reads: &mut HashSet<usize>) {
    match e {
        SirExpr::Var(s) => {
            reads.insert(*s);
        }
        SirExpr::Index { base_slot, idx, .. } => {
            reads.insert(*base_slot);
            collect_read_slots_expr(idx, reads);
        }
        SirExpr::SafeGetOr {
            base_slot,
            idx,
            fallback,
            ..
        } => {
            reads.insert(*base_slot);
            collect_read_slots_expr(idx, reads);
            collect_read_slots_expr(fallback, reads);
        }
        SirExpr::FieldLoad { base_slot, .. } => {
            reads.insert(*base_slot);
        }
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::ArrayRepeat { val: expr, .. } => collect_read_slots_expr(expr, reads),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs) => {
            collect_read_slots_expr(lhs, reads);
            collect_read_slots_expr(rhs, reads);
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            collect_read_slots_expr(a, reads);
            collect_read_slots_expr(b, reads);
            collect_read_slots_expr(c, reads);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_read_slots_expr(b, reads);
            }
            collect_read_slots_expr(index, reads);
        }
        SirExpr::ArrayLit { elems, .. }
        | SirExpr::StructLit { fields: elems, .. }
        | SirExpr::StdCall { args: elems, .. }
        | SirExpr::Call { args: elems, .. } => {
            for a in elems {
                collect_read_slots_expr(a, reads);
            }
        }
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            collect_read_slots_expr(start, reads);
            collect_read_slots_expr(end, reads);
            collect_read_slots_expr(init, reads);
            collect_read_slots_expr(body_expr, reads);
        }
        _ => {}
    }
}

fn collect_read_slots_stmts(stmts: &[SirStmt], reads: &mut HashSet<usize>) {
    for st in stmts {
        match st {
            SirStmt::Let { init, .. } => collect_read_slots_expr(init, reads),
            SirStmt::Assign { val, .. } => collect_read_slots_expr(val, reads),
            SirStmt::IndexAssign { base_slot, idx, val } => {
                reads.insert(*base_slot);
                collect_read_slots_expr(idx, reads);
                collect_read_slots_expr(val, reads);
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                reads.insert(*base_slot);
                collect_read_slots_expr(val, reads);
            }
            SirStmt::Expr(e) => collect_read_slots_expr(e, reads),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_read_slots_expr(cond, reads);
                collect_read_slots_stmts(then_body, reads);
                collect_read_slots_stmts(else_body, reads);
            }
            SirStmt::While { cond, body } => {
                collect_read_slots_expr(cond, reads);
                collect_read_slots_stmts(body, reads);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_read_slots_expr(start, reads);
                collect_read_slots_expr(end, reads);
                collect_read_slots_stmts(body, reads);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_read_slots_expr(scrut, reads);
                for (_, cb) in cases {
                    collect_read_slots_stmts(cb, reads);
                }
                collect_read_slots_stmts(default_body, reads);
            }
            SirStmt::SimdVecLoop {
                dst_slot,
                src_a,
                src_b,
                ..
            } => {
                reads.insert(*dst_slot);
                reads.insert(*src_a);
                if let Some(sb) = src_b {
                    reads.insert(*sb);
                }
            }
            SirStmt::Prefetch { base_slot, idx } => {
                reads.insert(*base_slot);
                collect_read_slots_expr(idx, reads);
            }
            SirStmt::TailCallSelf { args } => {
                for a in args {
                    collect_read_slots_expr(a, reads);
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_read_slots_stmts(&b.stmts, reads);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => collect_read_slots_expr(cond, reads),
                        SirCfgTerm::Return( Some(e) ) => collect_read_slots_expr(e, reads),
                        _ => {}
                    }
                }
            }
            SirStmt::Return(Some(e)) => collect_read_slots_expr(e, reads),
            _ => {}
        }
    }
}

fn prune_unused_static_slots(
    body: &mut Vec<SirStmt>,
    params: &[(String, Type, usize)],
    locals: &mut [LocalSlot],
) {
    let param_slots: HashSet<usize> = params.iter().map(|(_, _, s)| *s).collect();
    for _ in 0..4 {
        let mut reads = HashSet::new();
        collect_read_slots_stmts(body, &mut reads);
        let before_len = count_stmts(body);
        prune_stmts_rec(body, &reads);
        for (slot, loc) in locals.iter_mut().enumerate() {
            if !reads.contains(&slot) && !param_slots.contains(&slot) {
                loc.qword_count = 0;
            }
        }
        if count_stmts(body) == before_len {
            break;
        }
    }
}

fn count_stmts(stmts: &[SirStmt]) -> usize {
    stmts
        .iter()
        .map(|st| match st {
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => 1 + count_stmts(then_body) + count_stmts(else_body),
            SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => 1 + count_stmts(body),
            SirStmt::CfgGraph { blocks, .. } => {
                1 + blocks.iter().map(|b| count_stmts(&b.stmts)).sum::<usize>()
            }
            _ => 1,
        })
        .sum()
}

fn prune_stmts_rec(stmts: &mut Vec<SirStmt>, reads: &HashSet<usize>) {
    stmts.retain_mut(|st| match st {
        SirStmt::Let { slot, init } => {
            reads.contains(slot) || !expr_is_side_effect_free(init)
        }
        SirStmt::Assign { slot, val } => {
            reads.contains(slot) || !expr_is_side_effect_free(val)
        }
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => {
            prune_stmts_rec(then_body, reads);
            prune_stmts_rec(else_body, reads);
            true
        }
        SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => {
            prune_stmts_rec(body, reads);
            true
        }
        SirStmt::CfgGraph { blocks, .. } => {
            for b in blocks {
                prune_stmts_rec(&mut b.stmts, reads);
            }
            true
        }
        _ => true,
    });
}

fn expr_mentions_slot(e: &SirExpr, target: usize) -> bool {
    expr_mentions_slot_direct(e, target)
}

/// Direct single-slot containment check: mirrors `collect_read_slots_expr` but
/// tests `== target` while recursing, avoiding a per-call `HashSet` allocation
/// in the hot `classify_state_slot_role` walk (one check per expr node per
/// candidate state slot).
fn expr_mentions_slot_direct(e: &SirExpr, target: usize) -> bool {
    match e {
        SirExpr::Var(s) => *s == target,
        SirExpr::Index { base_slot, idx, .. } => {
            *base_slot == target || expr_mentions_slot_direct(idx, target)
        }
        SirExpr::SafeGetOr {
            base_slot,
            idx,
            fallback,
            ..
        } => {
            *base_slot == target
                || expr_mentions_slot_direct(idx, target)
                || expr_mentions_slot_direct(fallback, target)
        }
        SirExpr::FieldLoad { base_slot, .. } => *base_slot == target,
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Abs(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::ArrayRepeat { val: expr, .. } => expr_mentions_slot_direct(expr, target),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs) => {
            expr_mentions_slot_direct(lhs, target) || expr_mentions_slot_direct(rhs, target)
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            expr_mentions_slot_direct(a, target)
                || expr_mentions_slot_direct(b, target)
                || expr_mentions_slot_direct(c, target)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_deref().is_some_and(|b| expr_mentions_slot_direct(b, target))
                || expr_mentions_slot_direct(index, target)
        }
        SirExpr::ArrayLit { elems, .. }
        | SirExpr::StructLit { fields: elems, .. }
        | SirExpr::StdCall { args: elems, .. }
        | SirExpr::Call { args: elems, .. } => elems.iter().any(|a| expr_mentions_slot_direct(a, target)),
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            expr_mentions_slot_direct(start, target)
                || expr_mentions_slot_direct(end, target)
                || expr_mentions_slot_direct(init, target)
                || expr_mentions_slot_direct(body_expr, target)
        }
        _ => false,
    }
}

fn stmt_mentions_slot(st: &SirStmt, target: usize) -> bool {
    stmt_mentions_slot_direct(st, target)
}

/// Direct single-slot read/write containment check: mirrors
/// `collect_read_slots_stmts` + `collect_mutated_slots_in_stmt` but tests
/// `== target` while recursing, avoiding two per-call `HashSet` allocations in
/// the `build_arm_cfg_block` prefix scan.
fn stmt_mentions_slot_direct(st: &SirStmt, target: usize) -> bool {
    match st {
        SirStmt::Let { slot, init, .. } => {
            *slot == target || expr_mentions_slot_direct(init, target)
        }
        SirStmt::Assign { slot, val, .. } => {
            *slot == target || expr_mentions_slot_direct(val, target)
        }
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } => {
            *base_slot == target
                || expr_mentions_slot_direct(idx, target)
                || expr_mentions_slot_direct(val, target)
        }
        SirStmt::FieldAssign {
            base_slot, val, ..
        } => {
            *base_slot == target || expr_mentions_slot_direct(val, target)
        }
        SirStmt::Expr(e) => expr_mentions_slot_direct(e, target),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_mentions_slot_direct(cond, target)
                || stmts_mention_slot_direct(then_body, target)
                || stmts_mention_slot_direct(else_body, target)
        }
        SirStmt::While { cond, body } => {
            expr_mentions_slot_direct(cond, target)
                || stmts_mention_slot_direct(body, target)
        }
        SirStmt::ForRange {
            iter_slot,
            start,
            end,
            body,
            ..
        } => {
            *iter_slot == target
                || expr_mentions_slot_direct(start, target)
                || expr_mentions_slot_direct(end, target)
                || stmts_mention_slot_direct(body, target)
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            expr_mentions_slot_direct(scrut, target)
                || cases.iter().any(|(_, cb)| stmts_mention_slot_direct(cb, target))
                || stmts_mention_slot_direct(default_body, target)
        }
        SirStmt::SimdVecLoop {
            dst_slot,
            src_a,
            src_b,
            ..
        } => {
            *dst_slot == target
                || *src_a == target
                || src_b.is_some_and(|sb| sb == target)
        }
        SirStmt::Prefetch { base_slot, idx } => {
            *base_slot == target || expr_mentions_slot_direct(idx, target)
        }
        SirStmt::TailCallSelf { args } => args.iter().any(|a| expr_mentions_slot_direct(a, target)),
        SirStmt::CfgGraph { blocks, .. } => blocks.iter().any(|b| {
            stmts_mention_slot_direct(&b.stmts, target)
                || match &b.term {
                    SirCfgTerm::Branch { cond, .. } => expr_mentions_slot_direct(cond, target),
                    SirCfgTerm::Return(Some(e)) => expr_mentions_slot_direct(e, target),
                    _ => false,
                }
        }),
        _ => false,
    }
}

fn stmts_mention_slot_direct(stmts: &[SirStmt], target: usize) -> bool {
    stmts.iter().any(|st| stmt_mentions_slot_direct(st, target))
}

pub fn stmts_contain_while(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::While { .. } => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => stmts_contain_while(then_body) || stmts_contain_while(else_body),
        SirStmt::ForRange { body, .. } => stmts_contain_while(body),
        SirStmt::Switch {
            cases,
            default_body,
            ..
        } => {
            cases.iter().any(|(_, b)| stmts_contain_while(b)) || stmts_contain_while(default_body)
        }
        _ => false,
    })
}

fn stmts_have_const_int_array_lit(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::Let {
            init: SirExpr::ArrayLit { elems, .. },
            ..
        } => elems.len() >= 4 && elems.iter().all(|e| matches!(e, SirExpr::Int(_))),
        SirStmt::Let {
            init:
                SirExpr::StdCall {
                    func: StdFn::SliceFromArray,
                    args,
                },
            ..
        } => matches!(
            args.first(),
            Some(SirExpr::ArrayLit { elems, .. })
                if elems.len() >= 4 && elems.iter().all(|e| matches!(e, SirExpr::Int(_)))
        ),
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => stmts_have_const_int_array_lit(then_body) || stmts_have_const_int_array_lit(else_body),
        _ => false,
    })
}

/// Zero-Annotation Automatic Futamura Projection for functions that embed a static `const`
/// bytecode/DFA array directly inside their body (`fn exec_vm(a: int, b: int)` with `CONST_PROG`
/// or `let code = &CONST_PROG`), requiring zero `comptime` or `@futamura_*` annotations!
///
/// Boundary adapter: the caller (`tiers.rs`, frozen) owns a plain SIR pool
/// `Vec<String>`. It is adopted into a `StringPool` for the duration of the
/// specialization and sealed back afterwards.
pub fn try_auto_specialize_internal_const_vm(
    func: &mut SirFunc,
    strings: &mut Vec<String>,
    report: &mut SuperoptReport,
) -> bool {
    let mut pool = StringPool::from_published(std::mem::take(strings));
    let changed = try_auto_specialize_internal_const_vm_in_pool(func, &mut pool, report);
    *strings = pool.into_vec();
    changed
}

fn try_auto_specialize_internal_const_vm_in_pool(
    func: &mut SirFunc,
    strings: &mut StringPool,
    report: &mut SuperoptReport,
) -> bool {
    if crate::host_runtime_x86::may_read_memory(&func.body,&[]) || func.name == "main"
        || !stmts_contain_while(&func.body)
        || func.body.iter().any(|s| matches!(s, SirStmt::CfgGraph { .. }))
        || !stmts_have_const_int_array_lit(&func.body)
    {
        return false;
    }
    let mask = vec![false; func.params.len()];
    let bta = compute_bta_division(func, &mask);
    if bta.state_slots.is_empty() || bta.opcode_slots.is_empty() {
        return false;
    }
    let mut tmp_rep = SuperoptReport::default();
    let mut cogen = CogenEngine::new();
    let compiler = cogen.generate_compiler(func, &mask, &mut tmp_rep);
    let spec = compiler.compile_program(func.name.clone(), &[], strings, &mut tmp_rep);
    if stmts_contain_while(&spec.body) {
        return false;
    }
    *func = spec;
    report.futamura_1st_specializations += 1;
    report.futamura_2nd_compilers += tmp_rep.futamura_2nd_compilers;
    report.futamura_3rd_cogens += tmp_rep.futamura_3rd_cogens;
    report.futamura_direct_cfg_states += tmp_rep.futamura_direct_cfg_states;
    report.supercomp_futamura_projections += 1;
    report.notes.extend(tmp_rep.notes);
    true
}


/// Forced-collision regressions (I-10/I-11, I-13..I-15): every static tuple below
/// hashes to the same value, so any reuse keyed by the hash alone returns the wrong
/// target. Exact results prove that reuse compares the full static tuple.
#[cfg(test)]
mod forced_collision_tests {
    use super::test_seams::ForcedStaticHash;
    use crate::ast::TargetOs;
    use crate::frontend::SinglePassCompiler;
    use crate::trust::eval_sir_program;

    fn run(src: &str, target_prefix: &str) -> (i64, usize) {
        let prog = SinglePassCompiler::new(src, TargetOs::LinuxX86_64)
            .compile_unoptimized()
            .unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let targets = prog.funcs.iter().filter(|f| f.name.starts_with(target_prefix)).count();
        (eval_sir_program(&prog, 1_000_000).return_code, targets)
    }

    #[test]
    fn forced_collision_first_projection_compares_static_values() {
        let _forced = ForcedStaticHash::force(0xC0_111D_E0);
        let src = "pure fn vm(op: int, x: int) -> int { return op + x }
            fn g2(x: int) -> int { return @futamura_1(vm, 2, x) }
            fn g3(x: int) -> int { return @futamura_1(vm, 3, x) }
            fn main() -> int { return g2(10) * 100 + g3(10) }";
        let (code, targets) = run(src, "__fut1_vm_");
        assert_eq!(code, 1213, "a hash-only reuse would return 1212");
        assert_eq!(targets, 2);
    }

    #[test]
    fn forced_collision_second_projection_compares_static_values() {
        let _forced = ForcedStaticHash::force(0xC0_111D_E1);
        let src = "pure fn vm(op: int, x: int) -> int { return op + x }
            comptime compiler = @futamura_2(vm);
            fn first(x: int) -> int { return @futamura_compile(compiler, 2, x) }
            fn next(x: int) -> int { return @futamura_compile(compiler, 3, x) }
            fn main() -> int { return first(10) * 100 + next(10) }";
        let (code, targets) = run(src, "__fut2_vm_");
        assert_eq!(code, 1213, "a hash-only reuse would return 1212");
        assert_eq!(targets, 2);
    }

    #[test]
    fn forced_collision_third_projection_compares_static_values() {
        let _forced = ForcedStaticHash::force(0xC0_111D_E2);
        let src = "fn vm(op: int, x: int) -> int { return op + x }
            comptime cogen = @futamura_3();
            fn a(x: int) -> int { return @cogen_compile(cogen, vm, 2, x) }
            fn b(x: int) -> int { return @cogen_compile(cogen, vm, 3, x) }
            fn main() -> int { return a(10) * 100 + b(10) }";
        let (code, targets) = run(src, "__fut3_vm_");
        assert_eq!(code, 1213, "a hash-only reuse would return 1212");
        assert_eq!(targets, 2);
    }

    /// Automatic (call-site) projection of a `while` interpreter (`__autofut_`, frontend
    /// `try_auto_futamura_target`). Two static programs of equal length and different
    /// contents share one forced hash. Expected values: PROG_A = [1,3,2,5] gives (x+3)*5 = 65,
    /// PROG_B = [2,5,1,3] gives x*5+3 = 53 at x = 10. The third call repeats PROG_A and must
    /// reuse its target, so exactly two `__autofut_run_vm_` targets exist.
    #[test]
    fn forced_collision_auto_projection_compares_static_values() {
        use crate::ast::OptTier;
        use crate::cpu::CpuFeatures;
        let _forced = ForcedStaticHash::force(0xC0_111D_E3);
        let src = "fn run_vm(prog: &[int], x: int) -> int {
                let mut acc = x
                let mut pc = 0
                while pc < 4 {
                    if prog[pc] == 1 { acc = acc + prog[pc + 1] } else { acc = acc * prog[pc + 1] }
                    pc = pc + 2
                }
                return acc
            }
            const PROG_A: [int; 4] = [1, 3, 2, 5]
            const PROG_B: [int; 4] = [2, 5, 1, 3]
            fn main() -> int { return run_vm(&PROG_A, 10) * 10000 + run_vm(&PROG_B, 10) * 100 + run_vm(&PROG_A, 10) }";
        let prog = SinglePassCompiler::with_cpu_and_tier(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O3)
            .compile_unoptimized()
            .unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let targets = prog.funcs.iter().filter(|f| f.name.starts_with("__autofut_run_vm_")).count();
        let code = eval_sir_program(&prog, 1_000_000).return_code;
        assert_eq!(code, 655_365, "a hash-only reuse would return 65 for PROG_B");
        assert_eq!(targets, 2, "expected one auto target per distinct static program");
    }
}
