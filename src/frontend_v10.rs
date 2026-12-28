// Super-comptime frontend. Included in frontend.rs to share its private parser state.
impl SinglePassCompiler {
    fn mega_error(code: &'static str, msg: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic::error(code, msg, span, "invalid compile-time operation")
            .with_fix("check the intrinsic's arguments with `golda std @intrinsics`")
    }

    fn mega_full_expr(&mut self, src: &str) -> Result<ExprOut, Diagnostic> {
        let _budget_guard = self.budget.enter_nesting().map_err(|error| {
            self.budget.resource_diagnostic(Span::new(0, 0), &error)
        })?;
        let lex = std::mem::replace(&mut self.lexer, Lexer::new_shared_with_budget(src, self.budget.clone()));
        let r = (|| {
            let e = self.parse_expr()?;
            self.expect(&TokenKind::Eof, "end of expression")?;
            Ok(e)
        })();
        self.lexer = lex;
        self.finish_budget(r)
    }

    fn mega_value(&mut self, v: ComptimeVal) -> Result<ExprOut, Diagnostic> {
        // Lowering performs the checked graph preflight before allocating SIR
        // or cloning strings.  Deriving the type first would recursively walk
        // a hostile value before that guard gets a chance to run.
        let sir = self.comptime_val_to_sir(&v)?;
        let ty = self.comptime_val_to_type(&v, Span::new(0, 0))?;
        Ok(ExprOut::simple(sir, ty, Some(v)))
    }

    // Capture source without reserializing tokens (preserves Unicode, escapes and newlines).
    fn mega_source_until(&mut self, stops: &[TokenKind]) -> Result<String, Diagnostic> {
        let start = self.lexer.peek()?.span.start;
        let mut end = start;
        let mut depth = 0usize;
        loop {
            let t = self.clone_peeked_token_checked()?;
            if depth == 0 && stops.contains(&t.kind) { break; }
            if t.kind == TokenKind::Eof {
                return Err(Self::mega_error("E0801", "unterminated @fn declaration", t.span));
            }
            match t.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth = depth.saturating_sub(1),
                _ => {}
            }
            end = self.lexer.next_token()?.span.end;
        }
        Ok(self.lexer.source_slice(start, end).to_string())
    }

    fn parse_user_at_fn_top(&mut self) -> Result<(), Diagnostic> {
        let t = self.lexer.next_token()?;
        let (name, span) = self.expect_ident("@fn name")?;
        self.parse_user_at_fn_after_name(name, t.span.merge(span), false)
    }

    fn parse_user_at_fn_after_name(&mut self, name: String, span: Span, force_comptime: bool) -> Result<(), Diagnostic> {
        if crate::std_catalog::ALL_COMPTIME_INTRINSICS.iter().any(|(n, _)| *n == name)
            || matches!(name.as_str(), "fn" | "derive") || self.user_at_fns.contains_key(&name) {
            return Err(Self::mega_error("E0801", format!("reserved or duplicate @fn name `@{name}`"), span));
        }
        let tail_start = self.lexer.peek()?.span.start;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        let mut typed = force_comptime;
        while self.lexer.peek()?.kind != TokenKind::RParen {
            let ct = if self.lexer.peek()?.kind == TokenKind::Comptime { self.lexer.next_token()?; true } else { false };
            let (p, ps) = self.expect_ident("@fn parameter")?;
            if params.iter().any(|(n, _, _)| n == &p) { return Err(Self::mega_error("E0801", "duplicate @fn parameter", ps)); }
            let ty = if self.lexer.peek()?.kind == TokenKind::Colon {
                typed = true;
                self.lexer.next_token()?;
                self.mega_source_until(&[TokenKind::Comma, TokenKind::RParen])?
            } else { String::new() };
            params.push((p, ty, ct));
            if self.lexer.peek()?.kind != TokenKind::Comma { break; }
            self.lexer.next_token()?;
        }
        self.expect(&TokenKind::RParen, "`)`")?;
        let ret_type_src = if self.lexer.peek()?.kind == TokenKind::Arrow {
            typed = true;
            self.lexer.next_token()?;
            Some(self.mega_source_until(&[TokenKind::LBrace])?)
        } else { None };
        let def = if self.lexer.peek()?.kind == TokenKind::FatArrow {
            if typed { return Err(Self::mega_error("E0801", "typed @fn requires a block body", span)); }
            self.lexer.next_token()?;
            let start = self.lexer.peek()?.span.start;
            let mut end = start;
            let mut depth = 0usize;
            loop {
                let t = self.clone_peeked_token_checked()?;
                if t.kind == TokenKind::Eof || (depth == 0 && (t.had_newline || matches!(t.kind, TokenKind::Semi | TokenKind::RBrace))) { break; }
                match t.kind {
                    TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                    TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth = depth.saturating_sub(1),
                    _ => {}
                }
                end = self.lexer.next_token()?.span.end;
            }
            let body_src = self.lexer.source_slice(start, end).to_string();
            if body_src.trim().is_empty() { return Err(Self::mega_error("E0801", "empty @fn expression", span)); }
            UserAtFnDef::Template { params: params.into_iter().map(|p| p.0).collect(), body_src, is_expr: true }
        } else {
            let (body_src, bs) = self.capture_braced_source_slice()?;
            if typed {
                if params.iter().any(|p| p.1.is_empty()) { return Err(Self::mega_error("E0801", "all typed @fn parameters need a type", span)); }
                UserAtFnDef::Typed { params, ret_type_src, tail_src: self.lexer.source_slice(tail_start, bs.end).to_string(), body_src, force_comptime, runtime_fn_cache: None }
            } else {
                UserAtFnDef::Template { params: params.into_iter().map(|p| p.0).collect(), body_src, is_expr: false }
            }
        };
        self.user_at_fns.insert(name, def);
        self.eat_optional_semi()
    }

    fn mega_template_expansion(&mut self, name: &str, span: Span) -> Result<(String, bool), Diagnostic> {
        let Some(UserAtFnDef::Template { params, body_src, is_expr }) = self.user_at_fns.get(name).cloned() else {
            return Err(Self::mega_error("E0801", "expected a template @fn", span));
        };
        let args = self.capture_macro_call_args(params.len(), span, name)?;
        let m = MacroDef { params, body_src, is_expr };
        // Type expressions must not be parenthesized, unlike expression operands.
        let expanded = self.expand_hygienic_macro(&m, &args)?;
        Ok((expanded, is_expr))
    }

    fn with_user_at_expansion<T>(&mut self, span: Span, f: impl FnOnce(&mut Self) -> Result<T, Diagnostic>) -> Result<T, Diagnostic> {
        // Retain the legacy cycle diagnostic, but also make every nested user
        // expansion consume the invocation's shared nesting budget.  The local
        // counter alone would allow independent depth accounting to drift.
        if self.user_at_depth >= 16 { return Err(Self::mega_error("E0801", "@fn expansion depth exceeds 16 (possible recursive template)", span)); }
        self.user_at_depth += 1;
        let budget_guard = match self.budget.enter_nesting() {
            Ok(guard) => guard,
            Err(error) => {
                self.user_at_depth -= 1;
                return Err(self.budget.resource_diagnostic(span, &error));
            }
        };
        let r = f(self);
        self.user_at_depth -= 1;
        drop(budget_guard);
        r
    }

    fn invoke_user_at_fn_expr(&mut self, name: &str, span: Span) -> Result<ExprOut, Diagnostic> {
        self.with_user_at_expansion(span, |this| this.invoke_user_at_fn_expr_inner(name, span))
    }
    fn invoke_user_at_fn_expr_inner(&mut self, name: &str, span: Span) -> Result<ExprOut, Diagnostic> {
        let def = self.user_at_fns.get(name).cloned().unwrap();
        if let UserAtFnDef::Template { is_expr, .. } = &def {
            if !is_expr { return Err(Self::mega_error("E0801", "block @fn must be used as a statement", span)); }
            let (src, _) = self.mega_template_expansion(name, span)?;
            return self.mega_full_expr(&src).map_err(|d| d.remap_expansion(span, None));
        }
        let UserAtFnDef::Typed { params, ret_type_src, tail_src, body_src, force_comptime, runtime_fn_cache } = def else { unreachable!() };
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut args = Vec::new();
        while self.lexer.peek()?.kind != TokenKind::RParen {
            args.push(self.parse_expr()?);
            if self.lexer.peek()?.kind != TokenKind::Comma { break; }
            self.lexer.next_token()?;
        }
        self.expect(&TokenKind::RParen, "`)`")?;
        if args.len() != params.len() { return Err(Self::mega_error("E0801", format!("@{name} expects {} arguments", params.len()), span)); }
        if args.iter().all(|a| a.comptime.is_some()) {
            self.materialize_prior_hygiene_users()?;
            let saved_consts = self.consts.clone();
            let saved_const_context = self.const_context;
            let comptime_args = self.clone_comptime_args(&args, span)?
                .ok_or_else(|| Self::mega_error("E0402", "missing comptime argument", span))?;
            for ((n, _, _), value) in params.iter().zip(comptime_args) {
                self.set_compile_const(n.clone(), value);
            }
            self.macro_hygiene_counter += 1;
            let inst_name = format!("__user_at_fn__{name}_{}", self.macro_hygiene_counter);
            let src = format!("() {} {body_src}", ret_type_src.as_ref().map(|r| format!("-> {r}")).unwrap_or_default());
            self.budget.charge_expanded_bytes(src.len()).map_err(|error| {
                self.budget.resource_diagnostic(span, &error)
            })?;
            let res = self.with_saved_fn_state(&src, |this| {
                this.in_comptime_eval = true;
                for ((n, t, _), a) in params.iter().zip(&args) {
                    let ty = this.with_saved_fn_state(t, |p| p.parse_type())?;
                    this.verify_type_compat(&ty, &a.ty, span, n)?;
                }
                this.parse_fn_def_after_name(false, false, false, span, inst_name.clone(), span)?;
                let f = this.funcs.iter().find(|f| f.name == inst_name).unwrap();
                let mut fuel = 1_000_000;
                this.eval_sir_fn(f, &[], &mut fuel, span)
            });
            self.consts = saved_consts;
            self.const_context = saved_const_context;
            let v = res.map_err(|d| d.remap_expansion(span, None))?;
            return Ok(self.mega_value(v)?);
        }
        if force_comptime || params.iter().zip(&args).any(|(p,a)| p.2 && a.comptime.is_none()) {
            return Err(Self::mega_error("E0402", format!("@{name} requires compile-time arguments"), span));
        }
        let runtime_name = self.ensure_typed_runtime_specialization(name, &tail_src, runtime_fn_cache, span)?;
        let sig = self.fn_sigs[&runtime_name].clone();
        self.finish_user_fn_call_with_args(sig, args, span, span)
    }

    // Create the runtime helper at the same source-order point as an eager
    // first call. This is also used by the narrow lazy-body preflight, after
    // it has proven that argument parsing has no semantic effects.
    fn ensure_typed_runtime_specialization(&mut self, name: &str, tail_src: &str, cached: Option<String>, span: Span) -> Result<String, Diagnostic> {
        let runtime_name = cached.unwrap_or_else(|| format!("__user_at_fn__{name}"));
        if !self.fn_sigs.contains_key(&runtime_name) {
            self.with_saved_fn_state(tail_src, |this| this.parse_fn_def_after_name(false, false, false, span, runtime_name.clone(), span))
                .map_err(|d| d.remap_expansion(span, None))?;
            if let Some(UserAtFnDef::Typed { runtime_fn_cache, .. }) = self.user_at_fns.get_mut(name) { *runtime_fn_cache = Some(runtime_name.clone()); }
        }
        Ok(runtime_name)
    }

    fn parse_top_derive_attr(&mut self) -> Result<(), Diagnostic> {
        let t = self.lexer.next_token()?;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut seen = HashSet::new();
        loop {
            let (n, sp) = self.expect_ident("derive name")?;
            if !crate::comptime_mega::SUPPORTED_DERIVES.contains(&n.as_str()) || !seen.insert(n.clone()) || self.pending_derives.iter().any(|(old,_)| old == &n) {
                return Err(Self::mega_error("E0802", format!("unsupported or duplicate @derive({n})"), sp));
            }
            self.pending_derives.push((n, t.span.merge(sp)));
            if self.lexer.peek()?.kind != TokenKind::Comma { break; }
            self.lexer.next_token()?;
            if self.lexer.peek()?.kind == TokenKind::RParen { break; }
        }
        self.expect(&TokenKind::RParen, "`)`")?;
        Ok(())
    }

    fn mega_parse_generated(&mut self, src: &str, span: Span) -> Result<(), Diagnostic> {
        // This entry point is only for compiler-synthesized source. Charge the
        // complete buffer before reparsing it; callers which already built the
        // buffer through checked macro output must not receive a second free
        // reparse.
        self.budget.charge_expanded_bytes(src.len()).map_err(|error| {
            self.budget.resource_diagnostic(span, &error)
        })?;
        self.with_saved_fn_state(src, |this| {
            while this.lexer.peek()?.kind != TokenKind::Eof { this.parse_top_level()?; }
            Ok(())
        }).map_err(|d| d.remap_expansion(span, None))
    }

    fn apply_derives_to_struct(&mut self, name: &str, gp: &[crate::adt_generics::GenericParam], ds: &[(String, Span)]) -> Result<(), Diagnostic> {
        let mut fields = Vec::new();
        if gp.is_empty() {
            let s = self.logical_structs.get(name).unwrap();
            for f in &s.logical_fields { fields.push((f.name.clone(), self.pretty_type_display(&f.ty), Some(f.ty.clone()))); }
        } else {
            let src = self.generic_structs[name].body_src.clone();
            self.with_saved_fn_state(&src, |this| {
                this.expect(&TokenKind::LBrace, "`{`")?;
                while this.lexer.peek()?.kind != TokenKind::RBrace {
                    let (n, _) = this.expect_ident("field")?;
                    this.expect(&TokenKind::Colon, "`:`")?;
                    let ty = this.mega_source_until(&[TokenKind::Comma, TokenKind::RBrace])?;
                    fields.push((n, ty, None));
                    if this.lexer.peek()?.kind == TokenKind::Comma { this.lexer.next_token()?; }
                }
                Ok(())
            })?;
        }
        for (d, sp) in ds {
            if !gp.is_empty() && d == "Binary" {
                self.deferred_type_derives.entry(name.to_string()).or_default().push((d.clone(), *sp));
                continue;
            }
            let mut src = crate::comptime_mega::synthesize_struct_derive_source(name, gp, &fields, d)
                .map_err(|e| Self::mega_error("E0802", e, *sp))?;
            if d == "Binary" {
                let encoder = crate::comptime_binary::struct_encoder(&fields).map_err(|e| Self::mega_error("E0802", e, *sp))?;
                src.insert_str(src.rfind('}').unwrap(), &encoder);
            }
            self.mega_parse_generated(&src, *sp)?;
        }
        Ok(())
    }

    fn apply_derives_to_enum(&mut self, name: &str, ds: &[(String, Span)]) -> Result<(), Diagnostic> {
        let adt = self.adts.get(name).cloned();
        let en = self.enums.iter().find(|e| e.name == name).cloned();
        for (d, sp) in ds {
            let mut src = crate::comptime_mega::synthesize_enum_derive_source(name, adt.as_ref(), en.as_ref().map(|e| e.variants.as_slice()), d)
                .map_err(|e| Self::mega_error("E0802", e, *sp))?;
            if d == "Binary" {
                let encoder = crate::comptime_binary::enum_encoder(name, adt.as_ref()).map_err(|e| Self::mega_error("E0802", e, *sp))?;
                src.insert_str(src.rfind('}').unwrap(), &encoder);
            }
            self.mega_parse_generated(&src, *sp)?;
        }
        Ok(())
    }

    fn mega_ct_int(&mut self, span: Span) -> Result<i64, Diagnostic> {
        match self.parse_expr()?.comptime {
            Some(ComptimeVal::Int(i)) => Ok(i),
            _ => Err(Self::mega_error("E0402", "expected compile-time integer", span))
        }
    }
    fn mega_ct_str(&mut self, span: Span) -> Result<String, Diagnostic> {
        match self.parse_expr()?.comptime {
            Some(ComptimeVal::Str(s)) => Ok(s),
            _ => Err(Self::mega_error("E0402", "expected compile-time string", span))
        }
    }

    fn parse_type_intrinsic(&mut self, name: &str, span: Span) -> Result<Type, Diagnostic> {
        self.with_user_at_expansion(span, |this| this.parse_type_intrinsic_inner(name, span))
    }
    fn parse_type_intrinsic_inner(&mut self, name: &str, span: Span) -> Result<Type, Diagnostic> {
        use crate::comptime_mega as m;
        if let Some(UserAtFnDef::Template { params, body_src, .. }) = self.user_at_fns.get(name).cloned() {
            let args = self.capture_macro_call_args(params.len(), span, name)?;
            let src = self.expand_hygienic_macro(&MacroDef { params, body_src, is_expr: false }, &args)?;
            let _budget_guard = self.budget.enter_nesting().map_err(|error| {
                self.budget.resource_diagnostic(Span::new(0, 0), &error)
            })?;
            let lex = std::mem::replace(&mut self.lexer, Lexer::new_shared_with_budget(&src, self.budget.clone()));
            let r: Result<Type, Diagnostic> = (|| {
                let t = self.parse_type()?;
                self.expect(&TokenKind::Eof, "end of type expression")?;
                Ok(t)
            })();
            self.lexer = lex;
            return r.map_err(|d| d.remap_expansion(span, None));
        }
        let r = (|| {
            self.expect(&TokenKind::LParen, "`(`")?;
            let ty = match name {
                "IntFitting" => {
                    let lo = self.mega_ct_int(span)?;
                    self.expect(&TokenKind::Comma, "`,`")?;
                    let hi = self.mega_ct_int(span)?;
                    m::int_fitting_type(lo as i128, hi as i128).map_err(|e| Self::mega_error("E0805", e, span))?
                }
                "UnsignedInt" | "SignedInt" => {
                    let bits = self.mega_ct_int(span)?;
                    (if name == "UnsignedInt" { m::unsigned_int_type(bits) } else { m::signed_int_type(bits) })
                        .map_err(|e| Self::mega_error("E0805", e, span))?
                }
                "TypeOf" => {
                    let pending = self.pending_stmts.clone();
                    let scopes = self.scopes.clone();
                    let r = self.parse_expr();
                    self.pending_stmts = pending;
                    self.scopes = scopes;
                    r?.ty
                }
                "ElemType" => match self.parse_type()? {
                    Type::Array(t, _) | Type::Slice { elem: t, .. } => *t,
                    _ => return Err(Self::mega_error("E0805", "@ElemType requires an array or slice", span))
                },
                "FieldType" => {
                    let t = self.parse_type()?;
                    self.expect(&TokenKind::Comma, "`,`")?;
                    let key = self.mega_ct_str(span)?;
                    let Type::Struct(n) = t else { return Err(Self::mega_error("E0805", "@FieldType requires a struct", span)); };
                    self.logical_structs.get(&n).and_then(|s| s.logical_fields.iter().find(|f| f.name == key)).map(|f| f.ty.clone())
                        .ok_or_else(|| Self::mega_error("E0805", format!("unknown field `{key}`"), span))?
                }
                "SelectType" => {
                    let c = self.parse_expr()?.comptime;
                    self.expect(&TokenKind::Comma, "`,`")?;
                    let a = self.parse_type()?;
                    self.expect(&TokenKind::Comma, "`,`")?;
                    let b = self.parse_type()?;
                    match c { Some(ComptimeVal::Bool(true)) => a, Some(ComptimeVal::Bool(false)) => b,
                        _ => return Err(Self::mega_error("E0805", "@SelectType requires a compile-time bool", span)) }
                }
                _ => return Err(Self::mega_error("E0805", format!("unknown type intrinsic `@{name}`"), span))
            };
            self.expect(&TokenKind::RParen, "`)`")?;
            Ok(ty)
        })();
        r.map_err(|d| d.remap_expansion(span, Some("E0805")))
    }
}
