use std::collections::HashMap;

use crate::ast::{
    BinOp, CompiledProgram, ComptimeVal, EnumDef, Interval, LocalSlot, OptTier, ReduceOp, SirExpr,
    SirFunc, SirStmt, StructDef, SuperoptReport, TargetOs, Type, UnaryOp,
};
use crate::cpu::CpuFeatures;
use crate::diag::{suggest_closest, Diagnostic};
use crate::lexer::{Lexer, Token, TokenKind};
use crate::span::Span;
use crate::stdlib::StdFn;

#[derive(Debug, Clone)]
enum Ownership {
    Copyable,
    Alive { created_at: Span },
    Moved { moved_at: Span },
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
    ret_ty: Type,
    is_pure: bool,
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

pub struct SinglePassCompiler {
    lexer: Lexer,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    fast_math_depth: usize,
    structs: Vec<StructDef>,
    enums: Vec<EnumDef>,
    consts: HashMap<String, ComptimeVal>,
    macros: HashMap<String, MacroDef>,
    fn_sigs: HashMap<String, FnSig>,
    funcs: Vec<SirFunc>,
    strings: Vec<String>,
    string_dedup: HashMap<String, usize>,
    report: SuperoptReport,
    macro_hygiene_counter: usize,

    // Active function state
    locals: Vec<LocalSlot>,
    scopes: Vec<VarBinding>,
    scope_depth: usize,
    current_ret_ty: Type,
    current_fn_pure: bool,
    in_parallel_depth: usize,
    parallel_outer_scope_cutoff: usize,
    in_loop_depth: usize,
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

        Self {
            lexer: Lexer::new(src),
            target,
            cpu,
            tier,
            fast_math_depth: 0,
            structs: Vec::new(),
            enums: Vec::new(),
            consts,
            macros: HashMap::new(),
            fn_sigs: HashMap::new(),
            funcs: Vec::new(),
            strings: Vec::new(),
            string_dedup: HashMap::new(),
            report: SuperoptReport::default(),
            macro_hygiene_counter: 0,
            locals: Vec::new(),
            scopes: Vec::new(),
            scope_depth: 0,
            current_ret_ty: Type::Void,
            current_fn_pure: false,
            in_parallel_depth: 0,
            parallel_outer_scope_cutoff: 0,
            in_loop_depth: 0,
        }
    }

    pub fn compile(self) -> Result<CompiledProgram, Diagnostic> {
        let cpu = self.cpu.clone();
        let tier = self.tier;
        let mut prog = self.compile_unoptimized()?;
        let _ = crate::tiers::optimize_program_with_tier(&mut prog, tier, &cpu, None);
        Ok(prog)
    }

    pub fn compile_unoptimized(mut self) -> Result<CompiledProgram, Diagnostic> {
        while self.lexer.peek()?.kind != TokenKind::Eof {
            self.parse_top_level()?;
        }

        if !self.fn_sigs.contains_key("main") {
            return Err(Diagnostic::error(
                "E0010",
                "missing entry point `fn main() -> int`",
                Span::new(0, 0),
                "program has no `main` function",
            )
            .with_why("every executable Golda program starts deterministically at `fn main()`")
            .with_fix("add an entry function:\nfn main() -> int {\n    println(\"Hello, Golda!\")\n    return 0\n}"));
        }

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

    fn verify_type_compat(
        &self,
        expected: &Type,
        actual: &Type,
        span: Span,
        context_name: &str,
    ) -> Result<(), Diagnostic> {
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

    fn consume_linear_slot(&mut self, slot: usize, use_span: Span) -> Result<(), Diagnostic> {
        for b in self.scopes.iter_mut().rev() {
            if b.slot == slot {
                match b.ownership {
                    Ownership::Copyable => return Ok(()),
                    Ownership::Alive { .. } => {
                        b.ownership = Ownership::Moved { moved_at: use_span };
                        return Ok(());
                    }
                    Ownership::Moved { moved_at } => {
                        let _ = moved_at;
                        return Err(Diagnostic::error(
                            "E0201",
                            format!("use of already moved/freed linear resource `{}`", b.name),
                            use_span,
                            format!("`{}` was already consumed earlier", b.name),
                        )
                        .with_why("Linear resources (`OwnedBuf`) can only be moved or freed once, eliminating use-after-free and double-free without a GC.")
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
        match peek.kind {
            TokenKind::Unsafe => {
                self.lexer.next_token()?;
                Err(Self::unsafe_forbidden_diag(peek.span))
            }
            TokenKind::Import => {
                self.lexer.next_token()?;
                while matches!(
                    self.lexer.peek()?.kind,
                    TokenKind::Ident(_)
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
                    self.lexer.next_token()?;
                }
                self.eat_optional_semi()
            }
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
                    self.parse_fn_def(true)
                } else {
                    self.parse_top_const(true)
                }
            }
            TokenKind::Macro => self.parse_macro_def(),
            TokenKind::Pure => {
                self.lexer.next_token()?;
                self.parse_fn_def(true)
            }
            TokenKind::Fn => self.parse_fn_def(false),
            TokenKind::Intrinsic(ref name) if name == "comptime_assert" => {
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
                "expected `fn`, `pure fn`, `struct`, `enum`, `const`, `comptime`, `macro`, or `import`",
            )
            .with_fix("place executable statements inside `fn main() -> int { ... }`")),
        }
    }

    fn parse_top_comptime_stmt(&mut self) -> Result<(), Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        match peek.kind {
            TokenKind::Const | TokenKind::Let => {
                self.lexer.next_token()?;
                self.parse_top_const(true)
            }
            TokenKind::Intrinsic(_) => {
                let _ = self.parse_expr()?;
                self.eat_optional_semi()
            }
            _ => self.parse_top_const(true),
        }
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
        self.consts.insert(name, val);
        self.report.comptime_folds += 1;
        self.eat_optional_semi()
    }

    fn parse_struct_def(&mut self) -> Result<(), Diagnostic> {
        let kw = self.lexer.next_token()?;
        let (name, name_span) = self.expect_ident("struct")?;
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut fields = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let (fname, _) = self.expect_ident("field")?;
            self.expect(&TokenKind::Colon, "`:`")?;
            let fty = self.parse_type()?;
            fields.push((fname, fty));
            if self.lexer.peek()?.kind == TokenKind::Comma
                || self.lexer.peek()?.kind == TokenKind::Semi
            {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        self.structs.push(StructDef {
            name,
            fields,
            span: kw.span.merge(end.span).merge(name_span),
        });
        Ok(())
    }

    fn parse_enum_def(&mut self) -> Result<(), Diagnostic> {
        let kw = self.lexer.next_token()?;
        let (name, _) = self.expect_ident("enum")?;
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut variants = Vec::new();
        let mut next_val = 0i64;
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let (vname, _) = self.expect_ident("enum variant")?;
            if self.lexer.peek()?.kind == TokenKind::Eq {
                self.lexer.next_token()?;
                let vexpr = self.parse_expr()?;
                if let Some(ComptimeVal::Int(v)) = vexpr.comptime {
                    next_val = v;
                }
            }
            variants.push((vname.clone(), next_val));
            self.consts
                .insert(format!("{name}::{vname}"), ComptimeVal::Int(next_val));
            next_val += 1;
            if self.lexer.peek()?.kind == TokenKind::Comma
                || self.lexer.peek()?.kind == TokenKind::Semi
            {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        self.enums.push(EnumDef {
            name,
            variants,
            span: kw.span.merge(end.span),
        });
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
            TokenKind::Ident(name) => {
                if self.structs.iter().any(|s| s.name == name) {
                    Ok(Type::Struct(name))
                } else if self.enums.iter().any(|e| e.name == name) {
                    Ok(Type::Enum(name))
                } else {
                    let mut cands: Vec<&str> = vec!["int", "bool", "str", "void", "OwnedBuf"];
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
                            "use a built-in type (`int`, `int[lo..hi]`, `bool`, `str`, `[T; N]`, `OwnedBuf`) or declare `struct` first",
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
            Type::Str => 2,
            Type::I64x4 | Type::F64x4 => 4,
            Type::Array(elem, len) => {
                let elem_q = (elem.byte_size(&self.structs).max(8)) / 8;
                (elem_q * len).max(1)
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

    fn parse_fn_def(&mut self, is_pure_kw: bool) -> Result<(), Diagnostic> {
        let fn_tok = self.expect(&TokenKind::Fn, "`fn`")?;
        let (name, name_span) = self.expect_ident("function")?;
        self.expect(&TokenKind::LParen, "`(`")?;

        self.locals.clear();
        self.scopes.clear();
        self.scope_depth = 1;
        self.in_parallel_depth = 0;
        self.in_loop_depth = 0;

        let mut params = Vec::new();
        let mut sir_params = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let (pname, pspan) = self.expect_ident("parameter")?;
            self.expect(&TokenKind::Colon, "`:`")?;
            let pty = self.parse_type()?;
            let slot = self.alloc_local(pname.clone(), pty.clone());
            let ownership = if pty.is_linear() {
                Ownership::Alive { created_at: pspan }
            } else {
                Ownership::Copyable
            };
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
            sir_params.push((pname, pty, slot));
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

        let is_pure = is_pure_kw && name != "main";
        self.fn_sigs.insert(
            name.clone(),
            FnSig {
                name: name.clone(),
                params,
                ret_ty: ret_ty.clone(),
                is_pure,
            },
        );

        if self.lexer.peek()?.kind == TokenKind::Semi {
            self.lexer.next_token()?;
            return Ok(());
        }

        self.current_ret_ty = ret_ty.clone();
        self.current_fn_pure = is_pure;

        let body_start = self.lexer.peek()?.span;
        let body = self.parse_block(false)?;

        if !Self::stmts_definitely_diverge(&body) {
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
            }
        }

        let inferred_pure =
            is_pure || (name != "main" && Self::stmts_are_pure(&body, &self.fn_sigs));
        if let Some(sig) = self.fn_sigs.get_mut(&name) {
            sig.is_pure = inferred_pure;
        }

        let sir_func = SirFunc {
            name,
            params: sir_params,
            ret_ty,
            is_pure: inferred_pure,
            locals: std::mem::take(&mut self.locals),
            body,
            span: fn_tok.span.merge(name_span),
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
            if let Ownership::Alive { created_at } = b.ownership {
                return Err(Diagnostic::error(
                    "E0202",
                    format!(
                        "linear resource `{}` goes out of scope without being freed",
                        b.name
                    ),
                    created_at.merge(span),
                    format!("`{}` must be consumed before scope ends", b.name),
                )
                .with_why("Golda enforces strict linear ownership: every `OwnedBuf` must be freed or moved exactly once (zero memory leaks, zero double-frees).")
                .with_fix(format!(
                    "call `free_buf({})` before returning or leaving the block",
                    b.name
                )));
            }
        }
        Ok(())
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
            self.parse_stmt(&mut stmts)?;
        }
        let end_tok = self.expect(&TokenKind::RBrace, "`}`")?;
        if push_new_scope {
            if !Self::stmts_definitely_diverge(&stmts) {
                self.check_unfreed_linear_in_scope(target_depth, end_tok.span)?;
            }
            self.scopes.retain(|b| b.scope_depth < target_depth);
            self.scope_depth -= 1;
        }
        Ok(stmts)
    }

    fn parse_stmt(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        match peek.kind {
            TokenKind::Unsafe => {
                self.lexer.next_token()?;
                Err(Self::unsafe_forbidden_diag(peek.span))
            }
            TokenKind::Semi => {
                self.lexer.next_token()?;
                Ok(())
            }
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
                let mut init = self.parse_expr()?;
                if matches!(init.ty, Type::Void) {
                    return Err(Diagnostic::error(
                        "E0111",
                        format!("cannot bind `void` expression to variable `{name}`"),
                        name_span,
                        "expression returns `void`",
                    ));
                }
                if init.ty.is_linear() {
                    if let SirExpr::Var(src_slot) = init.sir {
                        self.consume_linear_slot(src_slot, name_span)?;
                    }
                }
                let final_ty = if let Some(ref decl) = explicit_ty {
                    self.verify_type_compat(decl, &init.ty, name_span, &name)?;
                    if mutable {
                        match decl {
                            Type::Int(iv)
                                if iv.lo != Interval::MIN_I64 || iv.hi != Interval::MAX_I64 =>
                            {
                                Type::Int(*iv)
                            }
                            _ => init.ty.clone(),
                        }
                    } else {
                        init.ty.clone()
                    }
                } else {
                    init.ty.clone()
                };

                let declared_ty = explicit_ty.clone().unwrap_or_else(|| match &final_ty {
                    Type::Int(_) => Type::int(),
                    Type::Array(elem, n) if mutable && elem.is_int() => {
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

                let slot = self.alloc_local(name.clone(), declared_ty.clone());
                match &mut init.sir {
                    SirExpr::ArrayLit { slot: s, .. }
                    | SirExpr::ArrayRepeat { slot: s, .. }
                    | SirExpr::StructLit { slot: s, .. } => {
                        *s = slot;
                    }
                    _ => {}
                }

                let ownership = if declared_ty.is_linear() {
                    Ownership::Alive {
                        created_at: name_span,
                    }
                } else {
                    Ownership::Copyable
                };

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
                let init = self.parse_expr()?;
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
            TokenKind::ParFor => self.parse_for_stmt(out, true),
            TokenKind::Return => {
                let ret_tok = self.lexer.next_token()?;
                let next = self.lexer.peek()?;
                let has_val = !next.had_newline
                    && next.kind != TokenKind::RBrace
                    && next.kind != TokenKind::Semi
                    && next.kind != TokenKind::Eof;
                if has_val {
                    let val = self.parse_expr()?;
                    if val.ty.is_linear() {
                        if let SirExpr::Var(src_slot) = val.sir {
                            self.consume_linear_slot(src_slot, ret_tok.span)?;
                        }
                    }
                    self.check_unfreed_linear_in_scope(1, ret_tok.span)?;
                    let expected = self.current_ret_ty.clone();
                    self.verify_type_compat(&expected, &val.ty, ret_tok.span, "return value")?;
                    out.push(SirStmt::Return(Some(val.sir)));
                } else {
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
                    out.push(SirStmt::Return(None));
                }
                self.eat_optional_semi()
            }
            TokenKind::Break => {
                let t = self.lexer.next_token()?;
                if self.in_loop_depth == 0 {
                    return Err(Diagnostic::error(
                        "E0014",
                        "`break` used outside of a loop",
                        t.span,
                        "not inside `while` or `for`",
                    ));
                }
                out.push(SirStmt::Break);
                self.eat_optional_semi()
            }
            TokenKind::Continue => {
                let t = self.lexer.next_token()?;
                if self.in_loop_depth == 0 {
                    return Err(Diagnostic::error(
                        "E0014",
                        "`continue` used outside of a loop",
                        t.span,
                        "not inside `while` or `for`",
                    ));
                }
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
                            b.comptime_val = Some(ComptimeVal::Int(ex as i64));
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
                    if matches!(tb.ownership, Ownership::Moved { .. })
                        || matches!(eb.ownership, Ownership::Moved { .. })
                    {
                        if !matches!(tb.ownership, Ownership::Moved { .. })
                            || !matches!(eb.ownership, Ownership::Moved { .. })
                        {
                            return Err(Diagnostic::error(
                                "E0203",
                                format!(
                                    "linear resource `{}` freed/moved in only one branch of `if`",
                                    self.scopes[i].name
                                ),
                                if_tok.span,
                                "inconsistent linear ownership across branches",
                            )
                            .with_fix(format!(
                                "consume `{}` in both branches or after the `if` statement",
                                self.scopes[i].name
                            )));
                        }
                        self.scopes[i].ownership = tb.ownership.clone();
                    }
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

    fn parse_match_stmt(&mut self, out: &mut Vec<SirStmt>) -> Result<(), Diagnostic> {
        let m_tok = self.expect(&TokenKind::Match, "`match`")?;
        let scrut = self.parse_expr()?;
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
        let snapshot = self.scopes.clone();
        self.apply_refine_facts(&cond.refine_facts_true);
        self.in_loop_depth += 1;
        let body = self.parse_block(true)?;
        self.in_loop_depth -= 1;
        self.scopes = snapshot;
        self.widen_mutable_vars_for_loop();

        out.push(SirStmt::While {
            cond: cond.sir,
            body,
        });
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
        let lhs = self.parse_expr()?;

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
            let rhs = self.parse_expr()?;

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
                            ExprOut::simple(SirExpr::Var(slot), b.ty.clone(), None),
                            rhs,
                            op_tok.span,
                        )?;
                        (comb.sir, comb.ty)
                    } else {
                        (rhs.sir, rhs.ty)
                    };

                    self.verify_type_compat(&b.declared_ty, &val_ty, op_tok.span, &b.name)?;
                    self.scopes[binding_idx].ty = val_ty;
                    self.scopes[binding_idx].comptime_val = None;
                    out.push(SirStmt::Assign { slot, val: val_sir });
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
                            ExprOut::simple(
                                SirExpr::Index {
                                    base_slot,
                                    idx: idx.clone(),
                                    elem_size: 8,
                                },
                                elem_ty.clone(),
                                None,
                            ),
                            rhs,
                            op_tok.span,
                        )?;
                        comb.sir
                    } else {
                        self.verify_type_compat(&elem_ty, &rhs.ty, op_tok.span, &b.name)?;
                        rhs.sir
                    };
                    out.push(SirStmt::IndexAssign {
                        base_slot,
                        idx: *idx,
                        val: val_sir,
                    });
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
                    out.push(SirStmt::FieldAssign {
                        base_slot,
                        offset_slots,
                        val: rhs.sir,
                    });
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

    fn parse_or(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_and()?;
        while self.lexer.peek()?.kind == TokenKind::Or {
            let op_tok = self.lexer.next_token()?;
            let rhs = self.parse_and()?;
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
            let sir = if let Some(ComptimeVal::Bool(b)) = ct {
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
            let rhs = self.parse_cmp()?;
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
            let sir = if let Some(ComptimeVal::Bool(b)) = ct {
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
        let lhs = self.parse_bitor()?;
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
            let rhs = self.parse_bitor()?;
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
            let rhs = self.parse_bitxor()?;
            lhs = self.build_binary_expr(BinOp::BitOr, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_bitand()?;
        while self.lexer.peek()?.kind == TokenKind::Caret {
            let op_tok = self.lexer.next_token()?;
            let rhs = self.parse_bitand()?;
            lhs = self.build_binary_expr(BinOp::BitXor, lhs, rhs, op_tok.span)?;
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut lhs = self.parse_shift()?;
        while self.lexer.peek()?.kind == TokenKind::Amp {
            let op_tok = self.lexer.next_token()?;
            let rhs = self.parse_shift()?;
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
            let rhs = self.parse_add()?;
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
            let rhs = self.parse_mul()?;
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
            let rhs = self.parse_unary()?;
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
        if let (Type::Float(ulp_l), Type::Float(ulp_r)) = (&lhs.ty, &rhs.ty) {
            if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div) {
                return Err(Diagnostic::error(
                    "E0100",
                    format!("operator `{op:?}` is not valid on `float`"),
                    span,
                    "expected `+`, `-`, `*`, or `/` on `float`",
                ));
            }
            let fast = self.fast_math_depth > 0;
            let new_ulp = if fast {
                (*ulp_l).max(*ulp_r).saturating_add(1)
            } else {
                (*ulp_l).max(*ulp_r)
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
            } else if fast && op == BinOp::Add {
                // `@fast_math` FMA contraction: `(a * b) + c` -> single-rounding `SirExpr::Fma`!
                if let SirExpr::FloatBin {
                    op: BinOp::Mul,
                    lhs: ma,
                    rhs: mb,
                    ..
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
            return Ok(ExprOut::simple(sir, Type::Float(new_ulp), ct));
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
                    BinOp::Div => a / b,
                    BinOp::SafeDiv => {
                        if *b == 0 || (*a == i64::MIN && *b == -1) {
                            0
                        } else {
                            a / b
                        }
                    }
                    BinOp::Rem => a % b,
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

    fn parse_unary(&mut self) -> Result<ExprOut, Diagnostic> {
        let peek = self.lexer.peek()?.clone();
        match peek.kind {
            TokenKind::Minus => {
                let op_tok = self.lexer.next_token()?;
                let inner = self.parse_unary()?;
                if let Type::Float(ulp) = inner.ty {
                    if let Some(ComptimeVal::FloatBits(b)) = inner.comptime {
                        let nb = (-f64::from_bits(b)).to_bits();
                        return Ok(ExprOut::simple(
                            SirExpr::FloatBits(nb),
                            Type::Float(ulp),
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
                        Type::Float(ulp),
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
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<ExprOut, Diagnostic> {
        let mut base = self.parse_primary()?;
        loop {
            let peek = self.lexer.peek()?;
            match peek.kind {
                TokenKind::LBracket if !peek.had_newline => {
                    let lb = self.lexer.next_token()?;
                    let idx = self.parse_expr()?;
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
                                    let _ = other;
                                    tmp
                                }
                            };
                            base = ExprOut::simple(
                                SirExpr::Index {
                                    base_slot,
                                    idx: Box::new(idx.sir),
                                    elem_size: 8,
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
                    let (fname, fspan) = self.expect_ident("field or method")?;
                    match &base.ty {
                        Type::Struct(sname) => {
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
                                    let cands: Vec<&str> =
                                        sdef.fields.iter().map(|(n, _)| n.as_str()).collect();
                                    let mut d = Diagnostic::error(
                                        "E0012",
                                        format!("struct `{sname}` has no field `{fname}`"),
                                        fspan,
                                        "unknown field",
                                    );
                                    if let Some(sug) = suggest_closest(&fname, cands) {
                                        d = d.with_fix(format!("did you mean `.{sug}`?"));
                                    }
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
                            let base_slot = match base.sir {
                                SirExpr::Var(s) => s,
                                _ => 0,
                            };
                            base = ExprOut::simple(
                                SirExpr::FieldLoad {
                                    base_slot,
                                    offset_slots: pos,
                                },
                                fty,
                                None,
                            );
                        }
                        Type::Array(_, n) if fname == "len" => {
                            if self.lexer.peek()?.kind == TokenKind::LParen {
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
                        Type::Str if fname == "len" => {
                            if self.lexer.peek()?.kind == TokenKind::LParen {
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
                        }
                        other => {
                            return Err(Diagnostic::error(
                                "E0012",
                                format!(
                                    "no field `{fname}` on type `{}`",
                                    other.display()
                                ),
                                fspan,
                                "unknown field access",
                            ));
                        }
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
            TokenKind::New => {
                let (sname, sspan) = self.expect_ident("struct type after `new`")?;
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
                        let e = self.parse_expr()?;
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
                let then_v = self.parse_expr()?;
                self.eat_optional_semi()?;
                self.expect(&TokenKind::RBrace, "`}`")?;
                self.expect(&TokenKind::Else, "`else` in `if` expression")?;
                self.expect(&TokenKind::LBrace, "`{`")?;
                let else_v = self.parse_expr()?;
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
                    return Ok(if b { then_v } else { else_v });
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

    fn parse_intrinsic(&mut self, name: &str, span: Span) -> Result<ExprOut, Diagnostic> {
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
                    let v = self.eval_named_fn_comptime(&fn_name, &[ComptimeVal::Int(i)], fn_span)?;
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
            _ => {
                let cands = [
                    "target_os",
                    "target_arch",
                    "type_name",
                    "size_of",
                    "min_val",
                    "max_val",
                    "field_count",
                    "has_field",
                    "comptime_assert",
                    "bake_table",
                ];
                let mut d = Diagnostic::error(
                    "E0012",
                    format!("unknown compile-time intrinsic `@{name}`"),
                    span,
                    "intrinsic not found",
                );
                if let Some(sug) = suggest_closest(name, cands) {
                    d = d.with_fix(format!("did you mean `@{sug}`?"));
                }
                return Err(d);
            }
        };
        self.expect(&TokenKind::RParen, "`)`")?;
        self.report.comptime_folds += 1;
        Ok(out)
    }

    fn peek_starts_builtin_type(&mut self) -> Result<bool, Diagnostic> {
        let kind = self.lexer.peek()?.kind.clone();
        Ok(match kind {
            TokenKind::TyInt
            | TokenKind::TyFloat
            | TokenKind::TyI64x4
            | TokenKind::TyF64x4
            | TokenKind::TyBool
            | TokenKind::TyStr
            | TokenKind::TyVoid
            | TokenKind::TyOwnedBuf => true,
            TokenKind::Ident(ref name) => {
                self.structs.iter().any(|s| s.name == *name)
                    || self.enums.iter().any(|e| e.name == *name)
            }
            _ => false,
        })
    }

    fn parse_ident_expr(&mut self, name: String, span: Span) -> Result<ExprOut, Diagnostic> {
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
                let (fn_name, fspan) = self.expect_ident("std function")?;
                // Builtin std constants (`std.math.PI_MICRO`, `std.math.MAX_I64`, etc.)
                if self.lexer.peek()?.kind != TokenKind::LParen {
                    if let Some(cv) = self.consts.get(&fn_name).cloned() {
                        let sir = self.comptime_val_to_sir(&cv);
                        return Ok(ExprOut::simple(sir, cv.to_type(), Some(cv)));
                    }
                }
                let std_fn = StdFn::resolve(Some(&mod_or_fn), &fn_name).ok_or_else(|| {
                    let mut d = Diagnostic::error(
                        "E0012",
                        format!("unknown `std.{mod_or_fn}.{fn_name}` function"),
                        mspan.merge(fspan),
                        "not found in `std`",
                    );
                    if let Some(sug) = suggest_closest(&fn_name, StdFn::all_names().iter().copied())
                    {
                        d = d.with_fix(format!("did you mean `std.{mod_or_fn}.{sug}` or `{sug}`?"));
                    }
                    d
                })?;
                return self.parse_std_call(std_fn, fspan);
            } else {
                let std_fn = StdFn::resolve(None, &mod_or_fn).ok_or_else(|| {
                    Diagnostic::error(
                        "E0012",
                        format!("unknown `std.{mod_or_fn}` item"),
                        mspan,
                        "expected submodule (`math`, `str`, `mem`, `bits`, `crypto`, `rand`, `io`, `fs`, `time`, `json`, `test`)",
                    )
                })?;
                return self.parse_std_call(std_fn, mspan);
            }
        }

        // 2. Enum variant `EnumName::Variant` or `EnumName.Variant`
        if self.enums.iter().any(|e| e.name == name)
            && matches!(
                self.lexer.peek()?.kind,
                TokenKind::ColonColon | TokenKind::Dot
            )
        {
            self.lexer.next_token()?;
            let (vname, vspan) = self.expect_ident("enum variant")?;
            let key = format!("{name}::{vname}");
            let Some(ComptimeVal::Int(val)) = self.consts.get(&key).cloned() else {
                let edef = self.enums.iter().find(|e| e.name == name).unwrap();
                let cands: Vec<&str> = edef.variants.iter().map(|(n, _)| n.as_str()).collect();
                let mut d = Diagnostic::error(
                    "E0012",
                    format!("enum `{name}` has no variant `{vname}`"),
                    vspan,
                    "unknown variant",
                );
                if let Some(sug) = suggest_closest(&vname, cands) {
                    d = d.with_fix(format!("did you mean `{name}::{sug}`?"));
                }
                return Err(d);
            };
            return Ok(ExprOut::simple(
                SirExpr::Int(val),
                Type::Enum(name),
                Some(ComptimeVal::Int(val)),
            ));
        }

        // 3. Strict LL(1) Struct literal `StructName::{ f1: e1, f2: e2 }`
        //    (or `new StructName { ... }` handled in `parse_primary`!)
        if let Some(sdef) = self.structs.iter().find(|s| s.name == name).cloned() {
            if self.lexer.peek()?.kind == TokenKind::ColonColon {
                self.lexer.next_token()?;
                return self.parse_struct_lit_body(&name, &sdef, span);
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
            if let Some(std_fn) = StdFn::resolve(None, &name) {
                return self.parse_std_call(std_fn, span);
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

    fn parse_struct_lit_body(
        &mut self,
        name: &str,
        sdef: &StructDef,
        span: Span,
    ) -> Result<ExprOut, Diagnostic> {
        self.expect(&TokenKind::LBrace, "`{` in struct initializer")?;
        let mut field_map: HashMap<String, ExprOut> = HashMap::new();
        while self.lexer.peek()?.kind != TokenKind::RBrace {
            let (fname, fspan) = self.expect_ident("field")?;
            self.expect(&TokenKind::Colon, "`:`")?;
            let fval = self.parse_expr()?;
            let Some((_, expected_ty)) = sdef.fields.iter().find(|(n, _)| *n == fname) else {
                return Err(Diagnostic::error(
                    "E0012",
                    format!("struct `{name}` has no field `{fname}`"),
                    fspan,
                    "unknown field",
                ));
            };
            self.verify_type_compat(expected_ty, &fval.ty, fspan, &fname)?;
            field_map.insert(fname, fval);
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "`}`")?;
        let mut ordered_sir = Vec::with_capacity(sdef.fields.len());
        let mut ordered_ct = Vec::with_capacity(sdef.fields.len());
        let mut all_ct = true;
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
        if !sig.is_pure {
            self.check_effect_allowed(&sig.name, span)?;
        }
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut args = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            args.push(self.parse_expr()?);
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RParen, "`)`")?;
        if args.len() != sig.params.len() {
            return Err(Diagnostic::error(
                "E0113",
                format!(
                    "function `{}` expects {} argument(s), got {}",
                    sig.name,
                    sig.params.len(),
                    args.len()
                ),
                span.merge(end.span),
                "wrong argument count",
            ));
        }

        let mut all_ct = sig.is_pure;
        let mut ct_args = Vec::with_capacity(args.len());
        let mut sir_args = Vec::with_capacity(args.len());
        for (i, arg) in args.into_iter().enumerate() {
            let (pname, pty) = &sig.params[i];
            self.verify_type_compat(pty, &arg.ty, span.merge(end.span), pname)?;
            if pty.is_linear() {
                if let SirExpr::Var(s) = arg.sir {
                    self.consume_linear_slot(s, span)?;
                }
            }
            if let Some(cv) = arg.comptime {
                ct_args.push(cv);
            } else {
                all_ct = false;
            }
            sir_args.push(arg.sir);
        }

        // Automatic Compile-Time Partial Evaluation of pure calls with constant arguments!
        if all_ct {
            if let Ok(cv) = self.eval_named_fn_comptime(&sig.name, &ct_args, span) {
                let sir = self.comptime_val_to_sir(&cv);
                let ty = match (&sig.ret_ty, &cv) {
                    (Type::Int(_), ComptimeVal::Int(v)) => Type::Int(Interval::exact(*v)),
                    _ => sig.ret_ty.clone(),
                };
                self.report.comptime_folds += 1;
                return Ok(ExprOut::simple(sir, ty, Some(cv)));
            }
        }

        Ok(ExprOut::simple(
            SirExpr::Call {
                func_name: sig.name,
                args: sir_args,
            },
            sig.ret_ty,
            None,
        ))
    }

    fn parse_std_call(&mut self, func: StdFn, span: Span) -> Result<ExprOut, Diagnostic> {
        if !func.is_pure() {
            self.check_effect_allowed(&format!("{func:?}"), span)?;
        }
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut args = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            args.push(self.parse_expr()?);
            if self.lexer.peek()?.kind == TokenKind::Comma {
                self.lexer.next_token()?;
            }
        }
        let end = self.expect(&TokenKind::RParen, "`)`")?;
        let call_span = span.merge(end.span);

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
                    other => {
                        return Err(Diagnostic::error(
                            "E0100",
                            format!("`len(...)` requires array, `str`, or `OwnedBuf`, found `{}`", other.display()),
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
                if args.iter().all(|a| a.comptime.is_some()) {
                    let cargs: Vec<ComptimeVal> =
                        args.iter().map(|a| a.comptime.clone().unwrap()).collect();
                    if let Some(cv) = StdFn::GetOr.eval_comptime(&cargs) {
                        let sir = self.comptime_val_to_sir(&cv);
                        return Ok(ExprOut::simple(sir, cv.to_type(), Some(cv)));
                    }
                }
                let base_slot = match args[0].sir {
                    SirExpr::Var(s) => s,
                    _ => 0,
                };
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
                if let SirExpr::Var(s) = args[0].sir {
                    self.consume_linear_slot(s, call_span)?;
                }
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

        let arg_ivs: Vec<Interval> = args.iter().map(|a| a.ty.interval()).collect();
        let ret_ty = match func {
            StdFn::PrintInt
            | StdFn::PrintHex
            | StdFn::PrintBool
            | StdFn::PrintJsonKvInt
            | StdFn::PrintJsonKvStr
            | StdFn::Exit
            | StdFn::Fence
            | StdFn::ArraySort
            | StdFn::ArrayReverse
            | StdFn::Assert
            | StdFn::AssertEq
            | StdFn::AssertNe => Type::Void,
            StdFn::IsPrime
            | StdFn::IsPowerOfTwo
            | StdFn::StrEq
            | StdFn::StrStartsWith
            | StdFn::StrEndsWith
            | StdFn::StrContains
            | StdFn::StrIsAscii
            | StdFn::Utf8IsValid
            | StdFn::ArrayContains
            | StdFn::ConstantTimeEq => Type::Bool,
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
            StdFn::Fsqrt | StdFn::BitsToFloat | StdFn::IntToFloat | StdFn::StrParseFloat => {
                Type::Float(0)
            }
            StdFn::RsqrtFast => Type::Float(2), // Static refinement: 2-ULP Newton-Raphson bound!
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
                Type::Float(_) => 3i64,
                _ => 0i64,
            };
            flat.push(SirExpr::Int(tag));
            flat.push(a.sir);
        }
        SirExpr::StdCall { func, args: flat }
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

    fn eval_sir_fn(
        &self,
        f: &SirFunc,
        args: &[ComptimeVal],
        fuel: &mut usize,
        span: Span,
    ) -> Result<ComptimeVal, Diagnostic> {
        let mut env = vec![ComptimeVal::Int(0); f.locals.len().max(1)];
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
                    env[*slot] = v;
                }
                SirStmt::IndexAssign { base_slot, idx, val } => {
                    let i = self.eval_sir_int(idx, env, fuel, span)?;
                    let v = self.eval_sir_expr(val, env, fuel, span)?;
                    if let ComptimeVal::Array(ref mut arr) = env[*base_slot] {
                        if i >= 0 && (i as usize) < arr.len() {
                            arr[i as usize] = v;
                        }
                    }
                }
                SirStmt::FieldAssign {
                    base_slot,
                    offset_slots,
                    val,
                } => {
                    let v = self.eval_sir_expr(val, env, fuel, span)?;
                    if let ComptimeVal::Struct(_, ref mut fs) = env[*base_slot] {
                        if let Some(entry) = fs.get_mut(*offset_slots) {
                            entry.1 = v;
                        }
                    }
                }
                SirStmt::Expr(e) => {
                    let _ = self.eval_sir_expr(e, env, fuel, span)?;
                }
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    let c = self.eval_sir_expr(cond, env, fuel, span)?;
                    if matches!(c, ComptimeVal::Bool(true)) {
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
                    while matches!(
                        self.eval_sir_expr(cond, env, fuel, span)?,
                        ComptimeVal::Bool(true)
                    ) {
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
                    body,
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
                SirStmt::SimdVecLoop { .. } | SirStmt::Prefetch { .. } => {}
                SirStmt::TailCallSelf { args } => {
                    let mut next_vals = Vec::with_capacity(args.len());
                    for a in args {
                        next_vals.push(self.eval_sir_expr(a, env, fuel, span)?);
                    }
                    for (i, v) in next_vals.into_iter().enumerate() {
                        if i < env.len() {
                            env[i] = v;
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

    fn eval_sir_int(
        &self,
        e: &SirExpr,
        env: &mut [ComptimeVal],
        fuel: &mut usize,
        span: Span,
    ) -> Result<i64, Diagnostic> {
        match self.eval_sir_expr(e, env, fuel, span)? {
            ComptimeVal::Int(v) => Ok(v),
            _ => Ok(0),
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
            SirExpr::StrId(id) => Ok(ComptimeVal::Str(self.strings[*id].clone())),
            SirExpr::Var(slot) => Ok(env[*slot].clone()),
            SirExpr::Unary { op, expr } => {
                let v = self.eval_sir_expr(expr, env, fuel, span)?;
                Ok(match (op, v) {
                    (UnaryOp::Neg, ComptimeVal::Int(i)) => ComptimeVal::Int(i.wrapping_neg()),
                    (UnaryOp::BitNot, ComptimeVal::Int(i)) => ComptimeVal::Int(!i),
                    (UnaryOp::Not, ComptimeVal::Bool(b)) => ComptimeVal::Bool(!b),
                    (_, other) => other,
                })
            }
            SirExpr::Binary { op, lhs, rhs, .. } => {
                let l = self.eval_sir_expr(lhs, env, fuel, span)?;
                let r = self.eval_sir_expr(rhs, env, fuel, span)?;
                Ok(match (l, r) {
                    (ComptimeVal::Int(a), ComptimeVal::Int(b)) => match op {
                        BinOp::Add => ComptimeVal::Int(a.wrapping_add(b)),
                        BinOp::Sub => ComptimeVal::Int(a.wrapping_sub(b)),
                        BinOp::Mul => ComptimeVal::Int(a.wrapping_mul(b)),
                        BinOp::Div | BinOp::SafeDiv => {
                            ComptimeVal::Int(if b == 0 { 0 } else { a.wrapping_div(b) })
                        }
                        BinOp::Rem => ComptimeVal::Int(if b == 0 { 0 } else { a.wrapping_rem(b) }),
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
                        _ => ComptimeVal::Int(0),
                    },
                    (ComptimeVal::Bool(a), ComptimeVal::Bool(b)) => match op {
                        BinOp::And => ComptimeVal::Bool(a && b),
                        BinOp::Or => ComptimeVal::Bool(a || b),
                        BinOp::Eq => ComptimeVal::Bool(a == b),
                        BinOp::Ne => ComptimeVal::Bool(a != b),
                        _ => ComptimeVal::Bool(false),
                    },
                    _ => ComptimeVal::Int(0),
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
                        _ => ComptimeVal::FloatBits(0),
                    });
                }
                Ok(ComptimeVal::FloatBits(0))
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
                Ok(ComptimeVal::FloatBits(0))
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
                if matches!(
                    self.eval_sir_expr(cond, env, fuel, span)?,
                    ComptimeVal::Bool(true)
                ) {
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
                let total = (*coeff_a as i128) * sum_i + (*coeff_b as i128) * cnt;
                Ok(ComptimeVal::Int(total as i64))
            }
            SirExpr::ClosedFormSquareSum { end } => {
                let n = self.eval_sir_int(end, env, fuel, span)? as i128;
                if n <= 1 {
                    return Ok(ComptimeVal::Int(0));
                }
                let m = n - 1;
                let total = m * (m + 1) * (2 * m + 1) / 6;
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
                if let ComptimeVal::Array(ref arr) = env[*base_slot] {
                    if i >= 0 && (i as usize) < arr.len() {
                        return Ok(arr[i as usize].clone());
                    }
                }
                Ok(ComptimeVal::Int(0))
            }
            SirExpr::SafeGetOr {
                base_slot,
                idx,
                fallback,
                ..
            } => {
                let i = self.eval_sir_int(idx, env, fuel, span)?;
                if let ComptimeVal::Array(ref arr) = env[*base_slot] {
                    if i >= 0 && (i as usize) < arr.len() {
                        return Ok(arr[i as usize].clone());
                    }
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
                if let ComptimeVal::Struct(_, ref fs) = env[*base_slot] {
                    if let Some((_, v)) = fs.get(*offset_slots) {
                        return Ok(v.clone());
                    }
                }
                Ok(ComptimeVal::Int(0))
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
