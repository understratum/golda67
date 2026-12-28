use crate::input_budgets::{
    EMBED_BYTES_MAX_BYTES as EMBED_BYTES_MAX_LEN, EMBED_BYTES_LIMIT_ERROR,
};

fn embed_bytes_io_error(path: &str, error: std::io::Error) -> String {
    format!("cannot embed `{path}`: {error}")
}

fn read_embed_bytes_from<R: std::io::Read>(
    path: &str,
    file: R,
    metadata_len: u64,
) -> Result<Vec<u8>, String> {
    use std::io::Read;

    // Keep the metadata check in the bounded reader as well as in the caller.
    // This makes the no-read guarantee explicit and testable with any reader.
    if metadata_len > EMBED_BYTES_MAX_LEN {
        return Err(EMBED_BYTES_LIMIT_ERROR.to_string());
    }

    let mut bytes = Vec::new();
    file.take(EMBED_BYTES_MAX_LEN + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| embed_bytes_io_error(path, e))?;
    // The metadata can be stale or describe a non-regular file. Never accept
    // more than the limit even if the content grows after the first check.
    if bytes.len() as u64 > EMBED_BYTES_MAX_LEN {
        return Err(EMBED_BYTES_LIMIT_ERROR.to_string());
    }
    Ok(bytes)
}

fn read_embed_bytes(path: &str) -> Result<Vec<u8>, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|e| embed_bytes_io_error(path, e))?;
    // Refuse an oversized regular file before opening or reading its contents.
    if metadata.len() > EMBED_BYTES_MAX_LEN {
        return Err(EMBED_BYTES_LIMIT_ERROR.to_string());
    }
    let file = std::fs::File::open(path)
        .map_err(|e| embed_bytes_io_error(path, e))?;
    read_embed_bytes_from(path, file, metadata.len())
}

/// Fixed-capacity formatting storage used by `@fmt`.  `Display` formatting
/// writes here without creating a heap string; the producer charges the final
/// result string before copying these bytes into it.  Rust's decimal Display
/// representation can be 326 bytes for the smallest subnormal (and one more
/// with a sign), so 512 bytes covers the complete finite-f64 domain while
/// retaining a fixed-stack, allocation-free temporary.
struct Phase3FmtStack {
    bytes: [u8; 512],
    len: usize,
    has_decimal_or_exp: bool,
}

impl Phase3FmtStack {
    fn new() -> Self {
        Self {
            bytes: [0; 512],
            len: 0,
            has_decimal_or_exp: false,
        }
    }

    fn as_str(&self) -> Result<&str, ()> {
        std::str::from_utf8(&self.bytes[..self.len]).map_err(|_| ())
    }
}

impl std::fmt::Write for Phase3FmtStack {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let end = self.len.checked_add(text.len()).ok_or(std::fmt::Error)?;
        if end > self.bytes.len() {
            return Err(std::fmt::Error);
        }
        self.bytes[self.len..end].copy_from_slice(text.as_bytes());
        self.len = end;
        if text.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
            self.has_decimal_or_exp = true;
        }
        Ok(())
    }
}


impl SinglePassCompiler {
    // Compile a tiny ordinary Golda helper once. All targets share the same SIR lowering.
    fn mega_helper(&mut self, key: &str, signature: &str, body: &str, args: Vec<ExprOut>, span: Span) -> Result<ExprOut, Diagnostic> {
        let fn_name = format!("__golda_mega_{key}");
        if !self.fn_sigs.contains_key(&fn_name) {
            let src = format!("pure fn {fn_name}{signature} {{\n{body}\n}}\n");
            self.mega_parse_generated(&src, span)?;
        }
        self.materialize_scalar_function(&fn_name)?;
        let sig = self.fn_sigs[&fn_name].clone();
        if args.len() != sig.params.len() { return Err(Self::mega_error("E0404", format!("@{key} expects {} arguments", sig.params.len()), span)); }
        for (a,(p,t)) in args.iter().zip(&sig.params) { self.verify_type_compat(t, &a.ty, span, p)?; }
        if let Some(av) = self.clone_comptime_args(&args, span)? {
            let f = self.funcs.iter().find(|f| f.name == fn_name).unwrap();
            let mut fuel = 1_000_000;
            let v = self.eval_sir_fn(f, &av, &mut fuel, span)?;
            return Ok(self.mega_value(v)?);
        }
        let mut sir_args = self.reserve_checked_vec(args.len(), span)?;
        for arg in args {
            sir_args.push(arg.sir);
        }
        Ok(ExprOut::simple(SirExpr::Call { func_name: fn_name, args: sir_args }, sig.ret_ty, None))
    }

    // Generated DSL helpers must resolve their internal standard functions as
    // they did at the deferred body's definition. Earlier shadowing prevents
    // deferral; later shadowing is hidden only while compiling the helper.
    fn with_deferred_dsl_builtins<T>(&mut self, names: &[&str], f: impl FnOnce(&mut Self) -> Result<T, Diagnostic>) -> Result<T, Diagnostic> {
        let mut hidden = Vec::new();
        if self.deferred_constants.is_some() {
            for &n in names {
                hidden.push((n, self.macros.remove(n), self.fn_sigs.remove(n), self.generic_fns.remove(n)));
            }
        }
        let result = f(self);
        for (n, mac, sig, generic) in hidden {
            if let Some(v) = mac { self.macros.insert(n.to_owned(), v); }
            if let Some(v) = sig { self.fn_sigs.insert(n.to_owned(), v); }
            if let Some(v) = generic { self.generic_fns.insert(n.to_owned(), v); }
        }
        result
    }

    fn mega_args(&mut self, span: Span) -> Result<Vec<ExprOut>, Diagnostic> {
        let mut args = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let arg = self.parse_expr()?;
            phase3_push_checked_vec(&self.budget, &mut args, arg, span)?;
            if self.lexer.peek()?.kind != TokenKind::Comma { break; }
            self.lexer.next_token()?;
        }
        Ok(args)
    }

    fn append_fmt_value(
        &self,
        output: &mut String,
        value: ComptimeVal,
        span: Span,
    ) -> Result<(), Diagnostic> {
        use std::fmt::Write as _;

        let mut stack = Phase3FmtStack::new();
        match value {
            ComptimeVal::Str(text) => {
                return phase3_append_comptime_string(&self.budget, output, &text, span);
            }
            ComptimeVal::Int(n) => {
                write!(&mut stack, "{n}").map_err(|_| {
                    Self::mega_error("E0803", "formatted integer exceeds temporary storage", span)
                })?;
            }
            ComptimeVal::Bool(b) => {
                write!(&mut stack, "{b}").map_err(|_| {
                    Self::mega_error("E0803", "formatted boolean exceeds temporary storage", span)
                })?;
            }
            ComptimeVal::FloatBits(bits) => {
                let value = f64::from_bits(bits);
                if value.is_nan() {
                    stack.write_str("nan").map_err(|_| {
                        Self::mega_error("E0803", "formatted float exceeds temporary storage", span)
                    })?;
                } else if value.is_infinite() {
                    stack.write_str(if value.is_sign_negative() { "-inf" } else { "inf" })
                        .map_err(|_| Self::mega_error("E0803", "formatted float exceeds temporary storage", span))?;
                } else if value == 0.0 {
                    stack.write_str("0.0").map_err(|_| {
                        Self::mega_error("E0803", "formatted float exceeds temporary storage", span)
                    })?;
                } else {
                    write!(&mut stack, "{value}").map_err(|_| {
                        Self::mega_error("E0803", "formatted float exceeds temporary storage", span)
                    })?;
                    if !stack.has_decimal_or_exp {
                        stack.write_str(".0").map_err(|_| {
                            Self::mega_error("E0803", "formatted float exceeds temporary storage", span)
                        })?;
                    }
                }
            }
            _ => return Err(Self::mega_error("E0803", "unsupported format value", span)),
        }
        let text = stack.as_str().map_err(|_| {
            Self::mega_error("E0803", "formatted scalar is not valid UTF-8", span)
        })?;
        phase3_append_comptime_string(&self.budget, output, text, span)
    }

    fn parse_v10_mega_intrinsic(&mut self, name: &str, span: Span) -> Result<Option<ExprOut>, Diagnostic> {
        use crate::comptime_mega as m;
        let out = match name {
            "fmt" | "print_fmt" | "println_fmt" => {
                let template = self.mega_ct_str(span).map_err(|d| d.remap_expansion(span, Some("E0803")))?;
                let pieces = m::parse_fmt_template_with_budget(&template, &self.budget).map_err(|error| {
                    match error {
                        m::FmtTemplateError::Resource(error) => {
                            self.budget.resource_diagnostic(span, &error)
                        }
                        m::FmtTemplateError::Invalid(message) => {
                            Self::mega_error("E0803", message, span)
                        }
                    }
                })?;
                let mut vals = self.reserve_checked_vec(pieces.len(), span)?;
                for p in pieces {
                    let e = match p {
                        m::FmtPiece::Lit(s) => self.mega_value(ComptimeVal::Str(s))?,
                        m::FmtPiece::Expr(src) => self.mega_full_expr(&src).map_err(|d| d.remap_expansion(span, Some("E0803")))?
                    };
                    if !matches!(e.ty, Type::Int(_) | Type::BitInt { .. } | Type::Bool | Type::Str | Type::Float(_) | Type::F32) {
                        return Err(Self::mega_error("E0803", "format interpolation needs a scalar or str", span));
                    }
                    phase3_push_checked_vec(&self.budget, &mut vals, e, span)?;
                }
                if name == "fmt" {
                    let mut result = String::new();
                    for e in vals {
                        let Some(v) = e.comptime else { return Err(Self::mega_error("E0803", "@fmt returns a compile-time str; use @print_fmt for runtime values", span)); };
                        self.append_fmt_value(&mut result, v, span)?;
                    }
                    self.mega_value(ComptimeVal::Str(result))?
                } else {
                    self.check_effect_allowed("print", span)?;
                    let print_capacity = vals.len().checked_mul(2).ok_or_else(|| {
                        self.budget.resource_diagnostic(
                            span,
                            &BudgetError::overflow("format print argument count overflow"),
                        )
                    })?;
                    let mut print_args = self.reserve_checked_vec(print_capacity, span)?;
                    for e in vals {
                        let tag = match e.ty { Type::Str => 1, Type::Bool => 2, Type::Float(_) | Type::F32 => 3, _ => 0 };
                        phase3_push_checked_vec(&self.budget, &mut print_args, SirExpr::Int(tag), span)?;
                        phase3_push_checked_vec(&self.budget, &mut print_args, e.sir, span)?;
                    }
                    phase3_push_checked_vec(
                        &self.budget,
                        &mut self.pending_stmts,
                        SirStmt::Expr(SirExpr::StdCall {
                            func: if name == "println_fmt" { StdFn::Println } else { StdFn::Print }, args: print_args
                        }),
                        span,
                    )?;
                    ExprOut::simple(SirExpr::Int(0), Type::Void, None)
                }
            }
            "regex_match" | "regex_find" => {
                self.materialize_prior_hygiene_users()?;
                let pat = self.mega_ct_str(span).map_err(|d| d.remap_expansion(span, Some("E0804")))?;
                let rx = m::compile_regex_with_budget(&pat, &self.budget).map_err(|e| {
                    if let Some(error) = self.budget.failure() {
                        self.budget.resource_diagnostic(span, &error)
                    } else {
                        Self::mega_error("E0804", e, span)
                    }
                })?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let text = self.parse_expr()?;
                self.verify_type_compat(&Type::Str, &text.ty, span, "text")?;
                if let Some(ComptimeVal::Str(s)) = &text.comptime {
                    if name == "regex_match" {
                        let matched = rx.is_match_with_budget(s, &self.budget)
                            .map_err(|error| self.budget.resource_diagnostic(span, &error))?;
                        self.mega_value(ComptimeVal::Bool(matched))?
                    } else {
                        let found = rx.find_first_with_budget(s, &self.budget)
                            .map_err(|error| self.budget.resource_diagnostic(span, &error))?;
                        self.mega_value(ComptimeVal::Int(found))?
                    }
                } else {
                    // Materialization can happen after additional declarations.
                    // Never let those names or macros capture generated helpers.
                    let prefix = loop {
                        self.macro_hygiene_counter += 1;
                        let candidate = format!("__rx_{}", self.macro_hygiene_counter);
                        let occupied = ["find", "match"].iter().any(|suffix| {
                            let name = format!("{candidate}_{suffix}");
                            self.fn_sigs.contains_key(&name) || self.generic_fns.contains_key(&name)
                                || self.macros.contains_key(&name)
                        });
                        if !occupied { break candidate; }
                    };
                    let src = m::synthesize_regex_golda_fns_with_budget(
                        &prefix,
                        &rx.root,
                        &self.budget,
                    )
                    .map_err(|error| self.budget.resource_diagnostic(span, &error))?;
                    let entry = format!("{prefix}_{}", if name == "regex_match" { "match" } else { "find" });
                    self.with_deferred_dsl_builtins(&["str_len", "str_byte_at"], |this| {
                        this.mega_parse_generated(&src, span)?;
                        this.materialize_scalar_function(&entry)
                    })?;
                    ExprOut::simple(SirExpr::Call { func_name: entry, args: vec![text.sir] }, if name == "regex_match" { Type::Bool } else { Type::int() }, None)
                }
            }
            "perfect_hash" => {
                self.materialize_prior_hygiene_users()?;
                let key = self.parse_expr()?;
                self.verify_type_compat(&Type::Str, &key.ty, span, "key")?;
                let mut keys = Vec::new();
                let mut key_bytes = 0u64;
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    if keys.len() >= self.budget.limits().perfect_hash_keys {
                        return Err(self.budget.resource_diagnostic(span, &BudgetError::new(
                            crate::input_budgets::BudgetErrorKind::PerfectHashKeys,
                            format!("@perfect_hash key count exceeds the {} limit", self.budget.limits().perfect_hash_keys),
                        )));
                    }
                    self.lexer.next_token()?;
                    let next_key = self.mega_ct_str(span)?;
                    let next_count = keys.len().checked_add(1).ok_or_else(|| {
                        self.budget.resource_diagnostic(span, &BudgetError::overflow("perfect-hash key count overflow"))
                    })?;
                    let key_len = u64::try_from(next_key.len()).map_err(|_| {
                        self.budget.resource_diagnostic(span, &BudgetError::overflow("perfect-hash key length does not fit u64"))
                    })?;
                    key_bytes = key_bytes.checked_add(key_len).ok_or_else(|| {
                        self.budget.resource_diagnostic(span, &BudgetError::overflow("perfect-hash aggregate key byte count overflow"))
                    })?;
                    if next_count > self.budget.limits().perfect_hash_keys
                        || key_bytes > self.budget.limits().perfect_hash_key_bytes
                    {
                        return Err(self.budget.resource_diagnostic(span, &BudgetError::new(
                            if next_count > self.budget.limits().perfect_hash_keys {
                                crate::input_budgets::BudgetErrorKind::PerfectHashKeys
                            } else {
                                crate::input_budgets::BudgetErrorKind::PerfectHashKeyBytes
                            },
                            "@perfect_hash key count or aggregate key bytes exceed the invocation limit",
                        )));
                    }
                    self.budget.charge_allocation(1, std::mem::size_of::<String>()).map_err(|error| {
                        self.budget.resource_diagnostic(span, &error)
                    })?;
                    keys.try_reserve(1).map_err(|_| {
                        self.budget.resource_diagnostic(span, &BudgetError::allocation_failed("cannot reserve perfect-hash keys"))
                    })?;
                    keys.push(next_key);
                }
                let plan = m::synthesize_perfect_hash_with_budget(&keys, &self.budget).map_err(|error| {
                    match error {
                        m::PerfectHashError::Resource(error) => self.budget.resource_diagnostic(span, &error),
                        m::PerfectHashError::Invalid(message) => Self::mega_error("E0404", message, span),
                    }
                })?;
                if let Some(ComptimeVal::Str(s)) = &key.comptime {
                    self.mega_value(ComptimeVal::Int(keys.iter().position(|k| k == s).map(|i| i as i64).unwrap_or(-1)))?
                } else {
                    // The generated collision-free table dispatches one candidate; equality rejects nonmembers.
                    let unique = loop {
                        self.macro_hygiene_counter += 1;
                        let candidate = format!("ph_{}", self.macro_hygiene_counter);
                        let symbol = format!("__golda_mega_{candidate}");
                        if !self.fn_sigs.contains_key(&symbol) && !self.generic_fns.contains_key(&symbol)
                            && !self.macros.contains_key(&symbol) { break candidate; }
                    };
                    let mask = (1u64 << plan.table_bits) - 1;
                    let mut body = format!("let mut h = {}\nlet mut i = 0\nwhile i < str_len(s) {{\n h = @wrap_mul(h ^ str_byte_at(s, i), 1099511628211)\n i = i + 1\n}}\nlet slot = (h ^ ((h >> 32) & 4294967295)) & {}\n", plan.seed as i64, mask);
                    body.push_str("return match slot {\n");
                    for (slot, idx) in plan.slots.iter().enumerate() {
                        let expr = if let Some(idx) = idx {
                            let q = self.string_token_to_source_checked(&keys[*idx], span)?;
                            format!("@select(str_eq(s, {q}), {idx}, -1)")
                        } else { "-1".into() };
                        body.push_str(&format!("{slot} => {expr},\n"));
                    }
                    body.push_str("_ => -1\n}");
                    self.with_deferred_dsl_builtins(&["str_len", "str_byte_at", "str_eq"], |this| {
                        this.mega_helper(&unique, "(s: str) -> int", &body, vec![key], span)
                    })?
                }
            }
            "embed_bytes" => {
                let path = self.mega_ct_str(span)?;
                let bytes = read_embed_bytes(&path)
                    .map_err(|message| Self::mega_error("E0404", message, span))?;
                if bytes.is_empty() { return Err(Self::mega_error("E0404", "Golda fixed arrays cannot be empty", span)); }
                let elem = Type::BitInt { signed: false, bits: 8 };
                let ty = Type::Array(Box::new(elem), bytes.len());
                let vals = bytes.iter().map(|b| ComptimeVal::Int(*b as i64)).collect::<Vec<_>>();
                let slot = self.alloc_local_checked("__embed_bytes".into(), ty.clone())?;
                ExprOut::simple(SirExpr::ArrayLit { slot, elems: bytes.into_iter().map(|b| SirExpr::Int(b as i64)).collect() }, ty, Some(ComptimeVal::Array(vals)))
            }
            "field_get" => {
                let base = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let key = self.parse_expr()?.comptime;
                let Type::Struct(ref n) = base.ty else { return Err(Self::mega_error("E0404", "@field_get requires a struct", span)); };
                let s = self.logical_structs.get(n).ok_or_else(|| Self::mega_error("E0404", "unknown struct", span))?;
                let f = match key {
                    Some(ComptimeVal::Str(k)) => s.logical_fields.iter().find(|f| f.name == k),
                    Some(ComptimeVal::Int(i)) if i >= 0 => s.logical_fields.get(i as usize),
                    _ => None
                }.cloned().ok_or_else(|| Self::mega_error("E0404", "unknown @field_get field", span))?;
                if let Some(ComptimeVal::Struct(_, fields)) = &base.comptime {
                    if let Some((_, v)) = fields.iter().find(|(k,_)| k == &f.name) {
                        let value = self.clone_comptime_value(v, span)?;
                        return Ok(Some(self.mega_value(value)?));
                    }
                }
                let mut pre = Vec::new();
                let base_slot = self.spill_struct_expr_to_slot(base.sir, &base.ty, &mut pre)?;
                self.pending_stmts.extend(pre);
                let mut loads = self.reserve_checked_vec(f.qword_len, span)?;
                for k in 0..f.qword_len {
                    loads.push(SirExpr::FieldLoad { base_slot, offset_slots: f.qword_offset + k });
                }
                let raw = match &f.ty {
                    Type::Str | Type::Slice { mutable: false, .. } => SirExpr::StdCall { func: StdFn::FatPtrMake, args: loads },
                    Type::Struct(_) | Type::Array(_,_) => {
                        let slot = self.alloc_local_checked("__meta_field".into(), f.ty.clone())?;
                        let init = if matches!(f.ty, Type::Struct(_)) { SirExpr::StructLit { slot, fields: loads } } else { SirExpr::ArrayLit { slot, elems: loads } };
                        self.pending_stmts.push(SirStmt::Let { slot, init });
                        if self.local_slice_tainted_slots.contains(&base_slot) && self.type_contains_slice(&f.ty) { self.local_slice_tainted_slots.insert(slot); }
                        SirExpr::Var(slot)
                    }
                    _ => Self::wrap_sir_to_type(loads[0].clone(), &f.ty)
                };
                ExprOut::simple(raw, f.ty, None)
            }
            "variant_tag" => {
                let e = self.parse_expr()?;
                match &e.ty {
                    Type::Enum(_) => ExprOut::simple(e.sir, Type::int(), e.comptime),
                    Type::Struct(n) if self.adts.contains_key(n) => {
                        let mut pre = Vec::new();
                        let slot = self.spill_struct_expr_to_slot(e.sir, &e.ty, &mut pre)?;
                        self.pending_stmts.extend(pre);
                        ExprOut::simple(SirExpr::FieldLoad { base_slot: slot, offset_slots: 0 }, Type::int(), None)
                    }
                    _ => return Err(Self::mega_error("E0404", "@variant_tag requires an enum/Option/Result", span))
                }
            }
            "variant_name_at" | "variant_arity" => {
                let t = self.parse_type()?;
                let mut vars = Vec::new();
                match t {
                    Type::Struct(n) => if let Some(a) = self.adts.get(&n) { vars.extend(a.variants.iter().map(|v| (v.name.clone(), v.payload_tys.len()))); },
                    Type::Enum(n) => if let Some(e) = self.enums.iter().find(|e| e.name == n) { vars.extend(e.variants.iter().map(|(n,_)| (n.clone(), 0))); },
                    _ => {}
                }
                self.expect(&TokenKind::Comma, "`,`")?;
                let key = self.parse_expr()?.comptime;
                let v = match key {
                    Some(ComptimeVal::Int(i)) if i >= 0 => vars.get(i as usize),
                    Some(ComptimeVal::Str(s)) => vars.iter().find(|(n,_)| n == &s),
                    _ => None
                }.ok_or_else(|| Self::mega_error("E0404", "unknown enum variant", span))?;
                let val = if name == "variant_name_at" {
                    ComptimeVal::Str(self.clone_comptime_string(&v.0, span)?)
                } else {
                    ComptimeVal::Int(v.1 as i64)
                };
                self.mega_value(val)?
            }
            "implements" => {
                let t = self.parse_type()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let (tr, _) = self.expect_ident("trait name")?;
                let mut ta = Vec::new();
                if self.lexer.peek()?.kind == TokenKind::LBracket {
                    self.lexer.next_token()?;
                    while self.lexer.peek()?.kind != TokenKind::RBracket {
                        ta.push(self.parse_type()?);
                        if self.lexer.peek()?.kind != TokenKind::Comma { break; }
                        self.lexer.next_token()?;
                    }
                    self.expect(&TokenKind::RBracket, "`]`")?;
                }
                let prior = self.deferred_decl_context.as_ref().map(|c| c.impl_blocks.clone());
                let yes = if let Some(blocks) = prior {
                    let current = std::mem::replace(&mut self.impl_blocks, blocks);
                    let result = self.type_satisfies_trait_with_args(&t, &tr, &ta, span);
                    self.impl_blocks = current;
                    result
                } else { self.type_satisfies_trait_with_args(&t, &tr, &ta, span) };
                self.mega_value(ComptimeVal::Bool(yes))?
            }
            "code_size_of" | "is_leaf_fn" | "is_zero_alloc" | "is_pure_fn" | "is_branchless" | "fn_arity" | "call_depth" => {
                let (n, _) = self.expect_ident("previously defined function name")?;
                self.materialize_scalar_function(&n)?;
                let f = self.funcs.iter().find(|f| f.name == n).ok_or_else(|| Self::mega_error("E0404", format!("function `{n}` must be defined before introspection"), span))?;
                let val = match name {
                    "fn_arity" => ComptimeVal::Int(self.fn_sigs[&n].params.len() as i64),
                    "call_depth" => ComptimeVal::Int(m::sir_fn_call_depth(&n, &self.funcs)),
                    "is_leaf_fn" => ComptimeVal::Bool(m::sir_fn_is_leaf(f)),
                    "is_branchless" => ComptimeVal::Bool(m::sir_fn_is_branchless(f)),
                    "is_zero_alloc" => ComptimeVal::Bool(m::sir_fn_is_zero_alloc_transitive(&n, &self.funcs)),
                    "is_pure_fn" => ComptimeVal::Bool(f.is_pure),
                    _ => {
                        let p = CompiledProgram { funcs: self.funcs.clone(), strings: self.strings.snapshot(), structs: self.structs.clone(), enums: self.enums.clone(), report: self.report.clone() };
                        let size = crate::codegen_x86_64::CodegenX86_64::measure_frontend_function_code_size(&p, &self.cpu, &n).ok_or_else(|| Self::mega_error("E0404", "cannot measure function", span))?;
                        ComptimeVal::Int(size as i64)
                    }
                };
                self.mega_value(val)?
            }
            "char_code" => {
                let s = self.mega_ct_str(span)?;
                let mut chars = s.chars();
                let c = chars.next().ok_or_else(|| Self::mega_error("E0404", "@char_code requires exactly one Unicode scalar", span))?;
                if chars.next().is_some() { return Err(Self::mega_error("E0404", "@char_code requires exactly one Unicode scalar", span)); }
                self.mega_value(ComptimeVal::Int(c as i64))?
            }
            "comptime_split_count" | "comptime_split_at" | "comptime_starts_with" | "comptime_ends_with" | "comptime_find" => {
                let s = self.mega_ct_str(span)?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let delim = self.mega_ct_str(span)?;
                // These intrinsics scan caller-provided strings directly rather
                // than going through StdFn::eval_comptime.  Charge the input
                // scan here so this producer path cannot bypass shared CTFE
                // work accounting.
                let scan_work = s.len().checked_add(delim.len()).ok_or_else(|| {
                    self.budget.resource_diagnostic(
                        span,
                        &BudgetError::overflow("compile-time split scan length overflow"),
                    )
                })?;
                self.budget.charge_ctfe_work(scan_work).map_err(|error| {
                    self.budget.resource_diagnostic(span, &error)
                })?;
                let v = match name {
                    "comptime_starts_with" => ComptimeVal::Bool(s.starts_with(&delim)),
                    "comptime_ends_with" => ComptimeVal::Bool(s.ends_with(&delim)),
                    "comptime_find" => ComptimeVal::Int(s.find(&delim).map(|i| i as i64).unwrap_or(-1)),
                    "comptime_split_count" => ComptimeVal::Int(s.split(&delim).count() as i64),
                    _ => {
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let i = self.mega_ct_int(span)?;
                        let part = if i < 0 { None } else { s.split(&delim).nth(i as usize) }.ok_or_else(|| Self::mega_error("E0404", "split index out of range", span))?;
                        ComptimeVal::Str(self.clone_comptime_string(part, span)?)
                    }
                };
                self.mega_value(v)?
            }
            "magic_div_mul" | "magic_div_shift" | "magic_div_add" => {
                let d = self.mega_ct_int(span)?;
                if d < 2 { return Err(Self::mega_error("E0404", "magic divisor must be >= 2", span)); }
                let (mul, shift, add) = crate::trust::magic_signed_i64(d);
                self.mega_value(match name { "magic_div_mul" => ComptimeVal::Int(mul), "magic_div_shift" => ComptimeVal::Int(shift as i64), _ => ComptimeVal::Bool(add) })?
            }
            "mul_hi64" | "umul_hi64" => {
                let args = self.mega_args(span)?;
                if args.len() != 2 { return Err(Self::mega_error("E0404", "multiply-high needs two integers", span)); }
                for a in &args { if !a.ty.is_int() { return Err(Self::mega_error("E0404", "multiply-high needs integers", span)); } }
                let func = if name == "mul_hi64" { StdFn::MulHi64 } else { StdFn::UMulHi64 };
                let folded = match self.clone_comptime_args(&args, span)? {
                    Some(values) => self.eval_std_comptime(func, &values, span)?,
                    None => None,
                };
                if let Some(v) = folded {
                    self.mega_value(v)?
                } else {
                    ExprOut::simple(SirExpr::StdCall { func, args: args.into_iter().map(|a| a.sir).collect() }, Type::int(), None)
                }
            }
            _ => {
                let (sig, body) = match name {
                    "ascii_class" => ("(x: int) -> int", "let a = (x >= 65 and x <= 90) or (x >= 97 and x <= 122) or x == 95\nlet d = x >= 48 and x <= 57\nlet h = d or (x >= 65 and x <= 70) or (x >= 97 and x <= 102)\nlet w = x == 32 or (x >= 9 and x <= 13)\nlet id = a or d or x == 95\nlet p = x >= 33 and x <= 126 and not id\nreturn @select(a, 1, 0) | @select(d, 2, 0) | @select(h, 4, 0) | @select(w, 8, 0) | @select(id, 16, 0) | @select(p, 32, 0)"),
                    "utf8_seq_len" => ("(x: int) -> int", "if x >= 0 and x <= 127 { return 1 }\nif x >= 194 and x <= 223 { return 2 }\nif x >= 224 and x <= 239 { return 3 }\nif x >= 240 and x <= 244 { return 4 }\nreturn 0"),
                    "bitset_set" => ("(x: int, b: int) -> int", "return x | (1 << (b & 63))"),
                    "bitset_clear" => ("(x: int, b: int) -> int", "return x & ~(1 << (b & 63))"),
                    "bitset_has" => ("(x: int, b: int) -> bool", "return (x & (1 << (b & 63))) != 0"),
                    "bitset_next" => ("(x: int) -> int", "return @select(x == 0, -1, @ctz(x))"),
                    "align_up" => ("(x: int, a: int) -> int", "return @wrap_add(x, @wrap_sub(a, 1)) & ~@wrap_sub(a, 1)"),
                    "align_down" => ("(x: int, a: int) -> int", "return x & ~@wrap_sub(a, 1)"),
                    "is_power_of_two" => ("(x: int) -> bool", "return x > 0 and (x & @wrap_sub(x, 1)) == 0"),
                    "zigzag_encode" => ("(x: int) -> int", "return (x << 1) ^ (x >> 63)"),
                    "zigzag_decode" => ("(x: int) -> int", "return ((x >> 1) & 9223372036854775807) ^ (0 - (x & 1))"),
                    "uleb128_len" => ("(x: int) -> int", "return @select(x == 0, 1, (70 - @clz(x)) / 7)"),
                    "x86_rex" => ("(w: int, r: int, x: int, b: int) -> int", "return 64 | ((w & 1) << 3) | ((r & 1) << 2) | ((x & 1) << 1) | (b & 1)"),
                    "x86_modrm" => ("(m: int, r: int, b: int) -> int", "return ((m & 3) << 6) | ((r & 7) << 3) | (b & 7)"),
                    "x86_sib" => ("(s: int, i: int, b: int) -> int", "return ((s & 3) << 6) | ((i & 7) << 3) | (b & 7)"),
                    "x86_rel32" => ("(t: int, p: int) -> int", "return @int_cast(i32, @wrap_sub(t, p))"),
                    "arm64_add_imm" => ("(sf: int, rd: int, rn: int, imm: int) -> int", "return ((sf & 1) << 31) | 285212672 | ((imm & 4095) << 10) | ((rn & 31) << 5) | (rd & 31)"),
                    "rv64_itype" => ("(imm: int, rs: int, f: int, rd: int, op: int) -> int", "return ((imm & 4095) << 20) | ((rs & 31) << 15) | ((f & 7) << 12) | ((rd & 31) << 7) | (op & 127)"),
                    "pack_u16_le" => ("(a: int, b: int) -> int", "return (a & 255) | ((b & 255) << 8)"),
                    "pack_u32_le" => ("(a: int, b: int, c: int, d: int) -> int", "return (a & 255) | ((b & 255) << 8) | ((c & 255) << 16) | ((d & 255) << 24)"),
                    "pack_u64_le" => ("(lo: int, hi: int) -> int", "return (lo & 4294967295) | ((hi & 4294967295) << 32)"),
                    "hash_combine" => ("(a: int, b: int) -> int", "return a ^ @wrap_add(@wrap_add(@wrap_add(b, -7046029254386353131), a << 6), (a >> 2) & 4611686018427387903)"),
                    _ => return Ok(None)
                };
                let args = self.mega_args(span)?;
                if matches!(name, "align_up" | "align_down") {
                    if let Some(Some(ComptimeVal::Int(a))) = args.get(1).map(|a| &a.comptime) {
                        if *a <= 0 || !(*a as u64).is_power_of_two() { return Err(Self::mega_error("E0404", "alignment must be a positive power of two", span)); }
                    }
                }
                self.mega_helper(name, sig, body, args, span)?
            }
        };
        Ok(Some(out))
    }
}

#[cfg(test)]
mod embed_bytes_input_budget_tests {
    use super::{
        read_embed_bytes, read_embed_bytes_from, EMBED_BYTES_LIMIT_ERROR, EMBED_BYTES_MAX_LEN,
    };
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    struct TempFile(PathBuf);

    impl TempFile {
        fn new(label: &str, len: u64) -> Self {
            let path = std::env::temp_dir().join(format!(
                "golda_embed_bytes_{label}_{}_{}",
                std::process::id(),
                NEXT_FILE.fetch_add(1, Ordering::Relaxed)
            ));
            let file = std::fs::File::create(&path).unwrap();
            file.set_len(len).unwrap();
            Self(path)
        }

        fn as_str(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    struct PanicReader;

    impl std::io::Read for PanicReader {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            panic!("oversized embed_bytes content was read")
        }
    }

    #[test]
    fn embed_bytes_accepts_exactly_one_mib() {
        let file = TempFile::new("exact", EMBED_BYTES_MAX_LEN);
        let bytes = read_embed_bytes(file.as_str()).unwrap();
        assert_eq!(bytes.len(), EMBED_BYTES_MAX_LEN as usize);
    }

    #[test]
    fn embed_bytes_rejects_one_mib_plus_one() {
        let file = TempFile::new("over", EMBED_BYTES_MAX_LEN + 1);
        let error = read_embed_bytes(file.as_str()).unwrap_err();
        assert_eq!(error, EMBED_BYTES_LIMIT_ERROR);
    }

    #[test]
    fn oversized_metadata_is_rejected_without_reading() {
        let error = read_embed_bytes_from(
            "oversized",
            PanicReader,
            EMBED_BYTES_MAX_LEN + 1,
        )
        .unwrap_err();
        assert_eq!(error, EMBED_BYTES_LIMIT_ERROR);
    }
}

#[cfg(test)]
mod phase3_fmt_compatibility_tests {
    use super::*;
    use crate::input_budgets::InvocationBudgetLimits;

    fn compiler_with_budget(budget: InvocationBudget) -> SinglePassCompiler {
        SinglePassCompiler::new_with_budget("", TargetOs::LinuxX86_64, budget)
    }

    #[test]
    fn float_format_matches_the_legacy_representation() {
        let compiler = compiler_with_budget(InvocationBudget::new());
        let cases = [
            (0.0f64.to_bits(), "0.0"),
            ((-0.0f64).to_bits(), "0.0"),
            (1.0f64.to_bits(), "1.0"),
            (1.5f64.to_bits(), "1.5"),
            (f64::INFINITY.to_bits(), "inf"),
            (f64::NEG_INFINITY.to_bits(), "-inf"),
            (f64::NAN.to_bits(), "nan"),
        ];
        for (bits, expected) in cases {
            let mut output = String::new();
            compiler
                .append_fmt_value(&mut output, ComptimeVal::FloatBits(bits), Span::new(0, 0))
                .unwrap();
            assert_eq!(output, expected, "bits={bits:#x}");
            assert_eq!(output, crate::lexer::dragonbox_format_f64(bits), "bits={bits:#x}");
        }
        for bits in [
            f64::MAX.to_bits(),
            (-f64::MAX).to_bits(),
            f64::MIN_POSITIVE.to_bits(),
            (-f64::MIN_POSITIVE).to_bits(),
            0x0000_0000_0000_0001,
            0x8000_0000_0000_0001,
        ] {
            let mut output = String::new();
            compiler
                .append_fmt_value(&mut output, ComptimeVal::FloatBits(bits), Span::new(0, 0))
                .unwrap();
            assert_eq!(output, crate::lexer::dragonbox_format_f64(bits), "bits={bits:#x}");
        }
    }

    #[test]
    fn formatted_result_growth_has_an_exact_allocation_boundary() {
        let measurement = InvocationBudget::new();
        let compiler = compiler_with_budget(measurement.clone());
        let mut output = String::new();
        compiler
            .append_fmt_value(&mut output, ComptimeVal::FloatBits(1.5f64.to_bits()), Span::new(0, 0))
            .unwrap();
        let allocation = measurement.snapshot().7;
        assert!(allocation > 0);

        let mut limits = InvocationBudgetLimits::default();
        limits.allocation_bytes = allocation;
        let exact = compiler_with_budget(InvocationBudget::with_limits(limits.clone()));
        let mut exact_output = String::new();
        exact
            .append_fmt_value(&mut exact_output, ComptimeVal::FloatBits(1.5f64.to_bits()), Span::new(0, 0))
            .unwrap();
        assert_eq!(exact_output, "1.5");

        limits.allocation_bytes = allocation - 1;
        let budget = InvocationBudget::with_limits(limits);
        let rejected = compiler_with_budget(budget.clone());
        let mut rejected_output = String::new();
        let error = rejected
            .append_fmt_value(&mut rejected_output, ComptimeVal::FloatBits(1.5f64.to_bits()), Span::new(0, 0))
            .unwrap_err();
        assert_eq!(error.code, "E0905");
        assert!(rejected_output.is_empty());
        assert!(budget.failure().is_some());
    }
}
