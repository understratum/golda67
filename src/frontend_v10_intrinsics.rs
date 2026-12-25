const EMBED_BYTES_MAX_LEN: u64 = 1_048_576;
const EMBED_BYTES_LIMIT_ERROR: &str = "@embed_bytes exceeds the 1 MiB compile-time limit";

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
        if args.iter().all(|a| a.comptime.is_some()) {
            let av = args.iter().map(|a| a.comptime.clone().unwrap()).collect::<Vec<_>>();
            let f = self.funcs.iter().find(|f| f.name == fn_name).unwrap();
            let mut fuel = 1_000_000;
            let v = self.eval_sir_fn(f, &av, &mut fuel, span)?;
            return Ok(self.mega_value(v));
        }
        Ok(ExprOut::simple(SirExpr::Call { func_name: fn_name, args: args.into_iter().map(|a| a.sir).collect() }, sig.ret_ty, None))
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

    fn mega_args(&mut self) -> Result<Vec<ExprOut>, Diagnostic> {
        let mut args = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            args.push(self.parse_expr()?);
            if self.lexer.peek()?.kind != TokenKind::Comma { break; }
            self.lexer.next_token()?;
        }
        Ok(args)
    }

    fn parse_v10_mega_intrinsic(&mut self, name: &str, span: Span) -> Result<Option<ExprOut>, Diagnostic> {
        use crate::comptime_mega as m;
        let out = match name {
            "fmt" | "print_fmt" | "println_fmt" => {
                let template = self.mega_ct_str(span).map_err(|mut d| { if !d.original_source_span { d.code = "E0803"; } d })?;
                let pieces = m::parse_fmt_template(&template).map_err(|e| Self::mega_error("E0803", e, span))?;
                let mut vals = Vec::new();
                for p in pieces {
                    let e = match p {
                        m::FmtPiece::Lit(s) => self.mega_value(ComptimeVal::Str(s)),
                        m::FmtPiece::Expr(src) => self.mega_full_expr(&src).map_err(|d| d.remap_expansion(span, Some("E0803")))?
                    };
                    if !matches!(e.ty, Type::Int(_) | Type::BitInt { .. } | Type::Bool | Type::Str | Type::Float(_) | Type::F32) {
                        return Err(Self::mega_error("E0803", "format interpolation needs a scalar or str", span));
                    }
                    vals.push(e);
                }
                if name == "fmt" {
                    let mut result = String::new();
                    for e in vals {
                        let Some(v) = e.comptime else { return Err(Self::mega_error("E0803", "@fmt returns a compile-time str; use @print_fmt for runtime values", span)); };
                        result.push_str(&match v {
                            ComptimeVal::Str(s) => s,
                            ComptimeVal::Int(n) => n.to_string(),
                            ComptimeVal::Bool(b) => b.to_string(),
                            ComptimeVal::FloatBits(b) => crate::lexer::dragonbox_format_f64(b),
                            _ => return Err(Self::mega_error("E0803", "unsupported format value", span))
                        });
                    }
                    self.mega_value(ComptimeVal::Str(result))
                } else {
                    self.check_effect_allowed("print", span)?;
                    let mut print_args = Vec::new();
                    for e in vals {
                        let tag = match e.ty { Type::Str => 1, Type::Bool => 2, Type::Float(_) | Type::F32 => 3, _ => 0 };
                        print_args.push(SirExpr::Int(tag));
                        print_args.push(e.sir);
                    }
                    self.pending_stmts.push(SirStmt::Expr(SirExpr::StdCall {
                        func: if name == "println_fmt" { StdFn::Println } else { StdFn::Print }, args: print_args
                    }));
                    ExprOut::simple(SirExpr::Int(0), Type::Void, None)
                }
            }
            "regex_match" | "regex_find" => {
                self.materialize_prior_hygiene_users()?;
                let pat = self.mega_ct_str(span).map_err(|mut d| { if !d.original_source_span { d.code = "E0804"; } d })?;
                let rx = m::compile_regex(&pat).map_err(|e| Self::mega_error("E0804", e, span))?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let text = self.parse_expr()?;
                self.verify_type_compat(&Type::Str, &text.ty, span, "text")?;
                if let Some(ComptimeVal::Str(s)) = &text.comptime {
                    if name == "regex_match" { self.mega_value(ComptimeVal::Bool(rx.is_match(s))) }
                    else { self.mega_value(ComptimeVal::Int(rx.find_first(s))) }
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
                    let src = m::synthesize_regex_golda_fns(&prefix, &rx.root);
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
                while self.lexer.peek()?.kind == TokenKind::Comma {
                    self.lexer.next_token()?;
                    keys.push(self.mega_ct_str(span)?);
                }
                let plan = m::synthesize_perfect_hash(&keys).map_err(|e| Self::mega_error("E0404", e, span))?;
                if let Some(ComptimeVal::Str(s)) = &key.comptime {
                    self.mega_value(ComptimeVal::Int(keys.iter().position(|k| k == s).map(|i| i as i64).unwrap_or(-1)))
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
                            let q = Self::token_to_source(&TokenKind::Str(keys[*idx].clone()));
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
                let slot = self.alloc_local("__embed_bytes".into(), ty.clone());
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
                    if let Some((_, v)) = fields.iter().find(|(k,_)| k == &f.name) { return Ok(Some(self.mega_value(v.clone()))); }
                }
                let mut pre = Vec::new();
                let base_slot = self.spill_struct_expr_to_slot(base.sir, &base.ty, &mut pre);
                self.pending_stmts.extend(pre);
                let loads = (0..f.qword_len).map(|k| SirExpr::FieldLoad { base_slot, offset_slots: f.qword_offset + k }).collect::<Vec<_>>();
                let raw = match &f.ty {
                    Type::Str | Type::Slice { mutable: false, .. } => SirExpr::StdCall { func: StdFn::FatPtrMake, args: loads },
                    Type::Struct(_) | Type::Array(_,_) => {
                        let slot = self.alloc_local("__meta_field".into(), f.ty.clone());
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
                        let slot = self.spill_struct_expr_to_slot(e.sir, &e.ty, &mut pre);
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
                let val = if name == "variant_name_at" { ComptimeVal::Str(v.0.clone()) } else { ComptimeVal::Int(v.1 as i64) };
                self.mega_value(val)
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
                self.mega_value(ComptimeVal::Bool(yes))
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
                        let p = CompiledProgram { funcs: self.funcs.clone(), strings: self.strings.clone(), structs: self.structs.clone(), enums: self.enums.clone(), report: self.report.clone() };
                        let size = crate::codegen_x86_64::CodegenX86_64::measure_frontend_function_code_size(&p, &self.cpu, &n).ok_or_else(|| Self::mega_error("E0404", "cannot measure function", span))?;
                        ComptimeVal::Int(size as i64)
                    }
                };
                self.mega_value(val)
            }
            "char_code" => {
                let s = self.mega_ct_str(span)?;
                let mut chars = s.chars();
                let c = chars.next().ok_or_else(|| Self::mega_error("E0404", "@char_code requires exactly one Unicode scalar", span))?;
                if chars.next().is_some() { return Err(Self::mega_error("E0404", "@char_code requires exactly one Unicode scalar", span)); }
                self.mega_value(ComptimeVal::Int(c as i64))
            }
            "comptime_split_count" | "comptime_split_at" | "comptime_starts_with" | "comptime_ends_with" | "comptime_find" => {
                let s = self.mega_ct_str(span)?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let delim = self.mega_ct_str(span)?;
                let v = match name {
                    "comptime_starts_with" => ComptimeVal::Bool(s.starts_with(&delim)),
                    "comptime_ends_with" => ComptimeVal::Bool(s.ends_with(&delim)),
                    "comptime_find" => ComptimeVal::Int(s.find(&delim).map(|i| i as i64).unwrap_or(-1)),
                    "comptime_split_count" => ComptimeVal::Int(s.split(&delim).count() as i64),
                    _ => {
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let i = self.mega_ct_int(span)?;
                        let part = if i < 0 { None } else { s.split(&delim).nth(i as usize) }.ok_or_else(|| Self::mega_error("E0404", "split index out of range", span))?;
                        ComptimeVal::Str(part.to_string())
                    }
                };
                self.mega_value(v)
            }
            "magic_div_mul" | "magic_div_shift" | "magic_div_add" => {
                let d = self.mega_ct_int(span)?;
                if d < 2 { return Err(Self::mega_error("E0404", "magic divisor must be >= 2", span)); }
                let (mul, shift, add) = crate::superopt::magic_signed_i64(d);
                self.mega_value(match name { "magic_div_mul" => ComptimeVal::Int(mul), "magic_div_shift" => ComptimeVal::Int(shift as i64), _ => ComptimeVal::Bool(add) })
            }
            "mul_hi64" | "umul_hi64" => {
                let args = self.mega_args()?;
                if args.len() != 2 { return Err(Self::mega_error("E0404", "multiply-high needs two integers", span)); }
                for a in &args { if !a.ty.is_int() { return Err(Self::mega_error("E0404", "multiply-high needs integers", span)); } }
                let func = if name == "mul_hi64" { StdFn::MulHi64 } else { StdFn::UMulHi64 };
                if let Some(v) = args.iter().map(|a| a.comptime.clone()).collect::<Option<Vec<_>>>().and_then(|v| func.eval_comptime(&v)) {
                    self.mega_value(v)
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
                let args = self.mega_args()?;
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
