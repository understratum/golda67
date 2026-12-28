use crate::diag::Diagnostic;
use crate::input_budgets::{
    BudgetError, InvocationBudget,
};
use crate::span::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    // Literals & Identifiers
    Int(i64),
    FloatBits(u64),
    Str(String),
    Ident(String),
    Intrinsic(String), // @name

    // Keywords
    Fn,
    Async,
    Dependent,
    Pure,
    Let,
    Mut,
    Const,
    Comptime,
    Macro,
    Struct,
    New,
    Enum,
    If,
    Else,
    While,
    For,
    In,
    ParFor,
    ParReduce,
    ParMap,
    Match,
    Return,
    Await,
    Break,
    Continue,
    True,
    False,
    And,
    Or,
    Not,
    Import,
    Device,
    IrqController,
    IrqSafe,
    Requires,
    Ensures,
    Defer,
    ErrDefer,
    Test,
    Trait,
    Impl,
    Unsafe, // Recognized specifically to emit E0001!

    // Builtin primitive & SIMD type names (also usable in type position)
    TyInt,
    TyFloat,
    TyBool,
    TyStr,
    TyVoid,
    TyOwnedBuf,
    TyMappedPages,
    TyDmaBuf,
    TyDmaInFlight,
    TyFutexWord,
    TyFutexParticipant,
    TyI64x4,
    TyF64x4,

    // Operators & Punctuation
    At,        // @ (hardware MMIO address/offset separator when not `@intrinsic`)
    Plus,      // +
    Minus,     // -
    Star,      // *
    Slash,     // /
    SafeDiv,   // /?
    Percent,   // %
    Amp,       // &
    Pipe,      // |
    Caret,     // ^
    Tilde,     // ~
    Shl,       // <<
    Shr,       // >>
    Eq,        // =
    PlusEq,    // +=
    MinusEq,   // -=
    StarEq,    // *=
    CaretEq,   // ^=
    AmpEq,     // &=
    PipeEq,    // |=
    EqEq,      // ==
    NotEq,     // !=
    Lt,        // <
    Le,        // <=
    Gt,        // >
    Ge,        // >=
    DotDot,    // ..
    DotDotEq,  // ..=
    Arrow,     // ->
    FatArrow,  // =>
    Dot,       // .
    Comma,     // ,
    Colon,     // :
    ColonColon,// ::
    Semi,      // ;
    LParen,    // (
    RParen,    // )
    LBrace,    // {
    RBrace,    // }
    LBracket,  // [
    RBracket,  // ]
    Question,  // ? (postfix Result/Option error propagation)

    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    pub had_newline: bool,
}

impl Token {
    /// Clone a token after charging its owned string payload.  This is the
    /// budget-aware counterpart to the compatibility `Clone` implementation.
    pub fn clone_with_budget(
        &self,
        budget: &InvocationBudget,
    ) -> Result<Token, BudgetError> {
        budget.ensure_ok()?;
        budget.charge_allocation_bytes(token_allocation_size(&self.kind))?;
        clone_token_owned(self).map_err(|error| {
            budget.record_failure(error.clone());
            error
        })
    }
}

impl TokenKind {
    /// Clone a token kind without allocating an owned string before the
    /// invocation allocation charge has succeeded.
    pub fn clone_with_budget(
        &self,
        budget: &InvocationBudget,
    ) -> Result<TokenKind, BudgetError> {
        let result: Result<TokenKind, BudgetError> = (|| {
            budget.ensure_ok()?;
            budget.charge_allocation_bytes(token_allocation_size(self))?;
            let cloned = match self {
                TokenKind::Str(text) => TokenKind::Str(clone_token_string(text)?),
                TokenKind::Ident(text) => TokenKind::Ident(clone_token_string(text)?),
                TokenKind::Intrinsic(text) => TokenKind::Intrinsic(clone_token_string(text)?),
                _ => self.clone(),
            };
            Ok(cloned)
        })();
        result.map_err(|error| {
            budget.record_failure(error.clone());
            error
        })
    }
}

pub struct Lexer {
    src: std::sync::Arc<[u8]>,
    pos: usize,
    peeked: Option<Token>,
    budget: InvocationBudget,
    pending_error: Option<Diagnostic>,
}

#[derive(Clone, Copy)]
enum LexerCharge {
    Source,
    Expanded,
    Shared,
}

/// Grow a decoded string payload only after charging the capacity which will
/// actually be added.  The budget is cloned at the lexer boundary so this
/// helper can borrow the source slice without borrowing the whole lexer.
fn push_decoded_string(
    budget: &InvocationBudget,
    output: &mut String,
    text: &str,
    span: Span,
) -> Result<(), Diagnostic> {
    let result: Result<(), BudgetError> = (|| {
        let needed = output.len().checked_add(text.len()).ok_or_else(|| {
            BudgetError::overflow("decoded string byte count overflow")
        })?;
        let grow = needed.saturating_sub(output.capacity());
        budget.charge_allocation_bytes(grow)?;
        output.try_reserve_exact(text.len()).map_err(|_| {
            BudgetError::allocation_failed("cannot grow decoded string literal")
        })?;
        output.push_str(text);
        Ok(())
    })();
    result.map_err(|error| {
        budget.record_failure(error.clone());
        budget.resource_diagnostic(span, &error)
    })
}

/// Allocate an owned token payload only after charging its complete byte
/// length.  In particular, `str::to_owned` and `String::replace` are not used
/// on compiler paths because either can allocate before accounting runs.
fn owned_string_with_budget(
    budget: &InvocationBudget,
    text: &str,
    span: Span,
) -> Result<String, Diagnostic> {
    let result: Result<String, BudgetError> = (|| {
        budget.charge_allocation_bytes(text.len())?;
        let mut owned = String::new();
        owned.try_reserve_exact(text.len()).map_err(|_| {
            BudgetError::allocation_failed("cannot allocate owned token string")
        })?;
        owned.push_str(text);
        Ok(owned)
    })();
    result.map_err(|error| {
        budget.record_failure(error.clone());
        budget.resource_diagnostic(span, &error)
    })
}

fn normalize_float_literal<'a>(
    budget: &InvocationBudget,
    literal: &'a str,
    span: Span,
) -> Result<std::borrow::Cow<'a, str>, Diagnostic> {
    if !literal.as_bytes().contains(&b'_') {
        return Ok(std::borrow::Cow::Borrowed(literal));
    }
    let result: Result<std::borrow::Cow<'a, str>, BudgetError> = (|| {
        let underscores = literal.as_bytes().iter().filter(|byte| **byte == b'_').count();
        let normalized_len = literal.len().checked_sub(underscores).ok_or_else(|| {
            BudgetError::overflow("normalized float literal length overflow")
        })?;
        budget.charge_allocation_bytes(normalized_len)?;
        let mut normalized = String::new();
        normalized.try_reserve_exact(normalized_len).map_err(|_| {
            BudgetError::allocation_failed("cannot normalize floating-point literal")
        })?;
        // Lexer float literals are ASCII, so removing underscores cannot
        // split a UTF-8 codepoint.
        for byte in literal.bytes().filter(|byte| *byte != b'_') {
            normalized.push(byte as char);
        }
        Ok(std::borrow::Cow::Owned(normalized))
    })();
    result.map_err(|error| {
        budget.record_failure(error.clone());
        budget.resource_diagnostic(span, &error)
    })
}

fn clone_token_string(text: &str) -> Result<String, BudgetError> {
    let mut cloned = String::new();
    cloned.try_reserve_exact(text.len()).map_err(|_| {
        BudgetError::allocation_failed("cannot clone token string")
    })?;
    cloned.push_str(text);
    Ok(cloned)
}

fn token_allocation_size(kind: &TokenKind) -> usize {
    match kind {
        TokenKind::Str(text) | TokenKind::Ident(text) | TokenKind::Intrinsic(text) => text.len(),
        _ => 0,
    }
}

/// Clone a token without using the infallible `Clone` implementation for its
/// owned strings.  The caller charges `token_allocation_size` first.
fn clone_token_owned(token: &Token) -> Result<Token, BudgetError> {
    let kind = match &token.kind {
        TokenKind::Str(text) => TokenKind::Str(clone_token_string(text)?),
        TokenKind::Ident(text) => TokenKind::Ident(clone_token_string(text)?),
        TokenKind::Intrinsic(text) => TokenKind::Intrinsic(clone_token_string(text)?),
        // All remaining TokenKind variants contain only Copy data or
        // keywords.  Keep this arm exhaustive as new variants are added.
        _ => token.kind.clone(),
    };
    Ok(Token {
        kind,
        span: token.span,
        had_newline: token.had_newline,
    })
}

fn diagnostic_allocation_size(diagnostic: &Diagnostic) -> Result<usize, BudgetError> {
    diagnostic
        .title
        .len()
        .checked_add(diagnostic.label.len())
        .and_then(|amount| {
            amount.checked_add(diagnostic.why.as_ref().map_or(0, String::len))
        })
        .and_then(|amount| {
            amount.checked_add(diagnostic.fix.as_ref().map_or(0, String::len))
        })
        .ok_or_else(|| BudgetError::overflow("diagnostic clone byte count overflow"))
}

fn clone_diagnostic_owned(diagnostic: &Diagnostic) -> Result<Diagnostic, BudgetError> {
    Ok(Diagnostic {
        code: diagnostic.code,
        title: clone_token_string(&diagnostic.title)?,
        span: diagnostic.span,
        label: clone_token_string(&diagnostic.label)?,
        why: diagnostic
            .why
            .as_ref()
            .map(|text| clone_token_string(text))
            .transpose()?,
        fix: diagnostic
            .fix
            .as_ref()
            .map(|text| clone_token_string(text))
            .transpose()?,
        original_source_span: diagnostic.original_source_span,
    })
}

impl Lexer {
    pub fn new(src: &str) -> Self {
        Self::new_with_budget(src, InvocationBudget::new())
    }

    /// Construct a lexer with invocation-shared token accounting and charge
    /// its source bytes once.  This is the entry-point constructor.
    pub fn new_with_budget(src: &str, budget: InvocationBudget) -> Self {
        Self::build(src, budget, LexerCharge::Source)
    }

    /// Reparse an already accounted source buffer without charging its bytes a
    /// second time.  Token accounting remains shared with the invocation.
    pub fn new_shared_with_budget(src: &str, budget: InvocationBudget) -> Self {
        Self::build(src, budget, LexerCharge::Shared)
    }

    /// Construct a lexer for generated source, charging expanded-output bytes
    /// before copying the source into the lexer.
    pub fn new_generated_with_budget(src: &str, budget: InvocationBudget) -> Self {
        Self::build(src, budget, LexerCharge::Expanded)
    }

    fn build(src: &str, budget: InvocationBudget, charge: LexerCharge) -> Self {
        let prior_error = budget.failure();
        let charge_result = if prior_error.is_some() {
            Ok(())
        } else {
            match charge {
                LexerCharge::Source => budget.charge_source_bytes(src.len()),
                LexerCharge::Expanded => budget.charge_expanded_bytes(src.len()),
                // The buffer was already accounted by its producer.  In
                // particular, generated macro output has its own 64 MiB
                // aggregate budget and must not be mistaken for a second
                // 16 MiB entry-source buffer.
                LexerCharge::Shared => Ok(()),
            }
        };
        let pending_error = prior_error.or_else(|| charge_result.err()).map(|error| {
            budget.resource_diagnostic(Span::new(0, 0), &error)
        });
        let source: std::sync::Arc<[u8]> = if pending_error.is_some() {
            // Do not duplicate an oversized source before reporting it.
            std::sync::Arc::from(&[][..])
        } else {
            std::sync::Arc::from(src.as_bytes())
        };
        Self {
            src: source,
            pos: 0,
            peeked: None,
            budget,
            pending_error,
        }
    }

    pub fn budget(&self) -> &InvocationBudget {
        &self.budget
    }

    /// Fallible lexer clone used by the compatibility `Clone` implementation
    /// below.  Source and budget Arcs are shared; every owned token or pending
    /// diagnostic payload is charged before it is duplicated.
    fn clone_owned(&self) -> Result<Lexer, BudgetError> {
        self.budget.ensure_ok()?;
        let pending_error = match &self.pending_error {
            Some(diagnostic) => {
                self.budget
                    .charge_allocation_bytes(diagnostic_allocation_size(diagnostic)?)?;
                Some(clone_diagnostic_owned(diagnostic)?)
            }
            None => None,
        };
        let peeked = match &self.peeked {
            Some(token) => {
                self.budget
                    .charge_allocation_bytes(token_allocation_size(&token.kind))?;
                Some(clone_token_owned(token)?)
            }
            None => None,
        };
        Ok(Lexer {
            src: self.src.clone(),
            pos: self.pos,
            peeked,
            budget: self.budget.clone(),
            pending_error,
        })
    }

    fn pending_error(&self) -> Option<Diagnostic> {
        if let Some(error) = self.budget.failure() {
            return Some(self.budget.resource_diagnostic(Span::new(0, 0), &error));
        }
        let diagnostic = self.pending_error.as_ref()?;
        let result: Result<Diagnostic, BudgetError> = (|| {
            self.budget.ensure_ok()?;
            self.budget
                .charge_allocation_bytes(diagnostic_allocation_size(diagnostic)?)?;
            clone_diagnostic_owned(diagnostic)
        })();
        match result {
            Ok(diagnostic) => Some(diagnostic),
            Err(error) => {
                self.budget.record_failure(error.clone());
                Some(self.budget.resource_diagnostic(Span::new(0, 0), &error))
            }
        }
    }

    pub(crate) fn shares_source_with(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.src, &other.src)
    }

    /// Conservative syntax estimate used to select a larger parser stack.
    /// It deliberately does not tokenize or charge the shared budget: this is
    /// only a scheduling hint, and false positives merely use more stack.
    pub(crate) fn requires_large_stack(&self) -> bool {
        let source = self.source_slice(0, u32::MAX);
        let mut delimiter_depth = 0usize;
        let mut maximum_depth = 0usize;
        let mut operator_count = 0usize;
        for byte in source.bytes() {
            match byte {
                b'(' | b'[' | b'{' => {
                    delimiter_depth = delimiter_depth.saturating_add(1);
                    maximum_depth = maximum_depth.max(delimiter_depth);
                }
                b')' | b']' | b'}' => {
                    delimiter_depth = delimiter_depth.saturating_sub(1);
                }
                b'-' | b'!' | b'~' | b'&' | b'*' | b'<' | b'>' => {
                    operator_count = operator_count.saturating_add(1);
                }
                _ => {}
            }
        }
        maximum_depth > 32
            || operator_count > 32
            || source.len() > 4096
            || source.matches("not").count() > 32
            || source.matches("await").count() > 32
            || source.contains("macro")
            || source.contains("@fn")
            || source.contains("struct")
            || source.contains("enum")
    }

    pub fn source_slice(&self, start: u32, end: u32) -> &str {
        let s = (start as usize).min(self.src.len());
        let e = (end as usize).min(self.src.len()).max(s);
        std::str::from_utf8(&self.src[s..e]).unwrap_or("")
    }

    pub fn line_col(&self, byte_offset: u32) -> (i64, i64) {
        let lim = (byte_offset as usize).min(self.src.len());
        let mut line = 1i64;
        let mut col = 1i64;
        for &b in &self.src[..lim] {
            if b == b'\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    /// Save a parser cursor with the invocation's allocation accounting.
    /// The token payload is charged and cloned with fallible reservations
    /// before the cursor is returned.  This is the fail-closed form for new
    /// parser code and focused boundary tests.
    pub fn save_cursor_with_budget(&self) -> Result<(usize, Option<Token>), Diagnostic> {
        let span = self.peeked.as_ref().map(|token| token.span).unwrap_or_default();
        let result: Result<(usize, Option<Token>), BudgetError> = (|| {
            self.budget.ensure_ok()?;
            let peeked = match &self.peeked {
                Some(token) => {
                    self.budget.charge_allocation_bytes(token_allocation_size(&token.kind))?;
                    Some(clone_token_owned(token)?)
                }
                None => None,
            };
            Ok((self.pos, peeked))
        })();
        result.map_err(|error| {
            self.budget.record_failure(error.clone());
            self.budget.resource_diagnostic(span, &error)
        })
    }

    /// Compatibility cursor API.  On resource exhaustion it returns an empty
    /// saved token and poisons the shared budget; the next lexer operation or
    /// compiler boundary reports E0905.  New code which needs an immediate
    /// error should use [`Lexer::save_cursor_with_budget`].
    #[inline]
    pub fn save_cursor(&self) -> (usize, Option<Token>) {
        match self.save_cursor_with_budget() {
            Ok(cursor) => cursor,
            Err(_) => (self.pos, None),
        }
    }

    #[inline]
    pub fn restore_cursor(&mut self, cur: (usize, Option<Token>)) {
        self.pos = cur.0;
        self.peeked = cur.1;
    }

    #[inline]
    pub fn peek(&mut self) -> Result<&Token, Diagnostic> {
        if let Some(error) = self.pending_error() {
            return Err(error);
        }
        if self.peeked.is_none() {
            let tok = self.lex_next()?;
            self.peeked = Some(tok);
        }
        Ok(self.peeked.as_ref().unwrap())
    }

    #[inline]
    pub fn next_token(&mut self) -> Result<Token, Diagnostic> {
        if let Some(error) = self.pending_error() {
            return Err(error);
        }
        if let Some(tok) = self.peeked.take() {
            Ok(tok)
        } else {
            self.lex_next()
        }
    }

    fn skip_ws_and_comments(&mut self) -> Result<bool, Diagnostic> {
        let mut had_newline = false;
        loop {
            // `simdjson`-inspired 8-byte SWAR fast path for skipping horizontal ASCII whitespace blocks!
            while self.pos + 8 <= self.src.len() {
                let s = &self.src[self.pos..self.pos + 8];
                if s.iter().all(|&c| c == b' ' || c == b'\t' || c == b'\r') {
                    self.pos += 8;
                } else {
                    break;
                }
            }
            while self.pos < self.src.len() {
                let b = self.src[self.pos];
                if b == b'\n' {
                    had_newline = true;
                    self.pos += 1;
                } else if b == b' ' || b == b'\t' || b == b'\r' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos + 1 < self.src.len()
                && self.src[self.pos] == b'/'
                && self.src[self.pos + 1] == b'/'
            {
                self.pos += 2;
                // 8-byte SWAR scan for end-of-line `\n`!
                while self.pos + 8 <= self.src.len() {
                    if !self.src[self.pos..self.pos + 8].contains(&b'\n') {
                        self.pos += 8;
                    } else {
                        break;
                    }
                }
                while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            if self.pos + 1 < self.src.len()
                && self.src[self.pos] == b'/'
                && self.src[self.pos + 1] == b'*'
            {
                let start = self.pos as u32;
                self.pos += 2;
                let mut depth = 1usize;
                if depth > self.budget.limits().nesting_depth {
                    return Err(self.budget.resource_diagnostic(
                        Span::new(start, self.pos as u32),
                        &BudgetError::new(
                            crate::input_budgets::BudgetErrorKind::NestingDepth,
                            format!("block-comment nesting exceeds the {} limit", self.budget.limits().nesting_depth),
                        ),
                    ));
                }
                while self.pos + 1 < self.src.len() && depth > 0 {
                    if self.src[self.pos] == b'\n' {
                        had_newline = true;
                    }
                    if self.src[self.pos] == b'/' && self.src[self.pos + 1] == b'*' {
                        let next = depth.checked_add(1).ok_or_else(|| {
                            self.budget.resource_diagnostic(
                                Span::new(start, self.pos as u32),
                                &BudgetError::overflow("block-comment nesting overflow"),
                            )
                        })?;
                        if next > self.budget.limits().nesting_depth {
                            return Err(self.budget.resource_diagnostic(
                                Span::new(start, self.pos as u32),
                                &BudgetError::new(
                                    crate::input_budgets::BudgetErrorKind::NestingDepth,
                                    format!("block-comment nesting exceeds the {} limit", self.budget.limits().nesting_depth),
                                ),
                            ));
                        }
                        depth = next;
                        self.pos += 2;
                    } else if self.src[self.pos] == b'*' && self.src[self.pos + 1] == b'/' {
                        depth -= 1;
                        self.pos += 2;
                    } else {
                        self.pos += 1;
                    }
                }
                if depth != 0 {
                    return Err(Diagnostic::error(
                        "E0002",
                        "unterminated block comment",
                        Span::new(start, self.pos as u32),
                        "comment starts here without matching `*/`",
                    )
                    .with_fix("add `*/` at the end of the comment"));
                }
                continue;
            }
            break;
        }
        Ok(had_newline)
    }

    fn lex_next(&mut self) -> Result<Token, Diagnostic> {
        if let Some(error) = self.pending_error() {
            return Err(error);
        }
        let had_newline = self.skip_ws_and_comments()?;
        let start = self.pos;
        if start >= self.src.len() {
            return Ok(Token {
                kind: TokenKind::Eof,
                span: Span::new(start as u32, start as u32),
                had_newline,
            });
        }
        // Charge before allocating identifier/string token payloads.  `peek`
        // caching ensures a token is charged once, not once per lookahead.
        if let Err(error) = self.budget.charge_tokens(1) {
            return Err(self.budget.resource_diagnostic(Span::new(start as u32, start as u32), &error));
        }

        let b = self.src[start];

        // Identifiers & Keywords
        if b.is_ascii_alphabetic() || b == b'_' {
            self.pos += 1;
            while self.pos < self.src.len()
                && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_')
            {
                self.pos += 1;
            }
            let ident = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("");
            let kind = match ident {
                "fn" => TokenKind::Fn,
                "async" => TokenKind::Async,
                "dependent" => TokenKind::Dependent,
                "pure" => TokenKind::Pure,
                "let" => TokenKind::Let,
                "mut" => TokenKind::Mut,
                "const" => TokenKind::Const,
                "comptime" => TokenKind::Comptime,
                "macro" => TokenKind::Macro,
                "struct" => TokenKind::Struct,
                "new" => TokenKind::New,
                "enum" => TokenKind::Enum,
                "if" => TokenKind::If,
                "else" => TokenKind::Else,
                "while" => TokenKind::While,
                "for" => TokenKind::For,
                "in" => TokenKind::In,
                "par_for" => TokenKind::ParFor,
                "par_reduce" => TokenKind::ParReduce,
                "par_map" => TokenKind::ParMap,
                "match" => TokenKind::Match,
                "return" => TokenKind::Return,
                "await" => TokenKind::Await,
                "break" => TokenKind::Break,
                "continue" => TokenKind::Continue,
                "true" => TokenKind::True,
                "false" => TokenKind::False,
                "and" => TokenKind::And,
                "or" => TokenKind::Or,
                "not" => TokenKind::Not,
                "import" => TokenKind::Import,
                "device" => TokenKind::Device,
                "irq_controller" => TokenKind::IrqController,
                "irq_safe" => TokenKind::IrqSafe,
                "requires" => TokenKind::Requires,
                "ensures" => TokenKind::Ensures,
                "defer" => TokenKind::Defer,
                "errdefer" => TokenKind::ErrDefer,
                "test" => TokenKind::Test,
                "trait" => TokenKind::Trait,
                "impl" => TokenKind::Impl,
                "unsafe" => TokenKind::Unsafe,
                "int" => TokenKind::TyInt,
                "float" => TokenKind::TyFloat,
                "bool" => TokenKind::TyBool,
                "str" => TokenKind::TyStr,
                "void" => TokenKind::TyVoid,
                "OwnedBuf" => TokenKind::TyOwnedBuf,
                "MappedPages" => TokenKind::TyMappedPages,
                "DmaBuf" => TokenKind::TyDmaBuf,
                "DmaInFlight" => TokenKind::TyDmaInFlight,
                "FutexWord" => TokenKind::TyFutexWord,
                "FutexParticipant" => TokenKind::TyFutexParticipant,
                "i64x4" => TokenKind::TyI64x4,
                "f64x4" => TokenKind::TyF64x4,
                _ => TokenKind::Ident(owned_string_with_budget(
                    &self.budget,
                    ident,
                    Span::new(start as u32, self.pos as u32),
                )?),
            };
            return Ok(Token {
                kind,
                span: Span::new(start as u32, self.pos as u32),
                had_newline,
            });
        }

        // `@intrinsic` when immediately followed by identifier start (`a..zA..Z_`),
        // or standalone `@` separator (`device Uart0 @ 0x4000_0000..0x4000_0100`, `reg TX @ 0x00`)!
        if b == b'@' {
            self.pos += 1;
            if self.pos < self.src.len()
                && (self.src[self.pos].is_ascii_alphabetic() || self.src[self.pos] == b'_')
            {
                let name_start = self.pos;
                while self.pos < self.src.len()
                    && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_')
                {
                    self.pos += 1;
                }
                let name = std::str::from_utf8(&self.src[name_start..self.pos])
                    .unwrap_or("");
                let span = Span::new(start as u32, self.pos as u32);
                return Ok(Token {
                    kind: TokenKind::Intrinsic(owned_string_with_budget(
                        &self.budget, name, span,
                    )?),
                    span,
                    had_newline,
                });
            }
            return Ok(Token {
                kind: TokenKind::At,
                span: Span::new(start as u32, self.pos as u32),
                had_newline,
            });
        }

        // Integer literals (decimal, 0x, 0b, 0o)
        if b.is_ascii_digit() {
            let (radix, num_start) = if b == b'0' && self.pos + 1 < self.src.len() {
                match self.src[self.pos + 1] {
                    b'x' | b'X' => {
                        self.pos += 2;
                        (16u32, self.pos)
                    }
                    b'b' | b'B' => {
                        self.pos += 2;
                        (2u32, self.pos)
                    }
                    b'o' | b'O' => {
                        self.pos += 2;
                        (8u32, self.pos)
                    }
                    _ => (10u32, self.pos),
                }
            } else {
                (10u32, self.pos)
            };

            let mut acc: u128 = 0;
            let mut digits = 0usize;
            while self.pos < self.src.len() {
                let c = self.src[self.pos];
                if c == b'_' {
                    self.pos += 1;
                    continue;
                }
                let d = match c {
                    b'0'..=b'9' => (c - b'0') as u32,
                    b'a'..=b'f' if radix == 16 => (c - b'a' + 10) as u32,
                    b'A'..=b'F' if radix == 16 => (c - b'A' + 10) as u32,
                    _ => break,
                };
                if d >= radix {
                    return Err(Diagnostic::error(
                        "E0004",
                        format!("invalid digit `{}` for base-{} literal", c as char, radix),
                        Span::new(self.pos as u32, (self.pos + 1) as u32),
                        "digit out of range",
                    )
                    .with_fix(format!("use valid base-{radix} digits only")));
                }
                acc = acc
                    .checked_mul(radix as u128)
                    .and_then(|v| v.checked_add(d as u128))
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "E0005",
                            "integer literal exceeds 64-bit signed range",
                            Span::new(start as u32, (self.pos + 1) as u32),
                            "overflow in literal",
                        )
                        .with_fix("keep integer literals within -9223372036854775808..9223372036854775807")
                    })?;
                digits += 1;
                self.pos += 1;
            }

            if digits == 0 || self.pos == num_start && radix != 10 {
                return Err(Diagnostic::error(
                    "E0004",
                    "missing digits in integer literal",
                    Span::new(start as u32, self.pos as u32),
                    "expected at least one digit",
                )
                .with_fix("provide digits after base prefix, e.g. `0xFF` or `0b1010`"));
            }

            // IEEE-754 64-bit `float` literal (`3.14159`, `1.5e-6`, `2e9`) — strictly disjoint from `..` range!
            if radix == 10
                && self.pos < self.src.len()
                && ((self.src[self.pos] == b'.'
                    && self.src.get(self.pos + 1) != Some(&b'.')
                    && self
                        .src
                        .get(self.pos + 1)
                        .is_some_and(|c| c.is_ascii_digit()))
                    || matches!(self.src[self.pos], b'e' | b'E'))
            {
                if self.src[self.pos] == b'.' {
                    self.pos += 1;
                    while self.pos < self.src.len()
                        && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == b'_')
                    {
                        self.pos += 1;
                    }
                }
                if self.pos < self.src.len() && matches!(self.src[self.pos], b'e' | b'E') {
                    self.pos += 1;
                    if self.pos < self.src.len() && matches!(self.src[self.pos], b'+' | b'-') {
                        self.pos += 1;
                    }
                    while self.pos < self.src.len()
                        && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == b'_')
                    {
                        self.pos += 1;
                    }
                }
                let literal = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("0.0");
                // Most literals need no normalization. Borrow directly from the source;
                // allocate only when separators actually have to be removed.
                let raw = normalize_float_literal(
                    &self.budget,
                    literal,
                    Span::new(start as u32, self.pos as u32),
                )?;
                let fval = eisel_lemire_or_std_parse_f64(&raw).ok_or_else(|| {
                    Diagnostic::error(
                        "E0005",
                        format!("invalid floating-point literal `{raw}`"),
                        Span::new(start as u32, self.pos as u32),
                        "malformed float literal",
                    )
                })?;
                return Ok(Token {
                    kind: TokenKind::FloatBits(fval.to_bits()),
                    span: Span::new(start as u32, self.pos as u32),
                    had_newline,
                });
            }

            // Allow hex/bin bit patterns up to u64::MAX (for bitmasks like 0xFFFF_FFFF_FFFF_FFFF)
            let val = if radix != 10 && acc <= u64::MAX as u128 {
                acc as u64 as i64
            } else if acc <= i64::MAX as u128 {
                acc as i64
            } else {
                return Err(Diagnostic::error(
                    "E0005",
                    "integer literal exceeds `int` maximum (9223372036854775807)",
                    Span::new(start as u32, self.pos as u32),
                    "value too large for 64-bit signed `int`",
                )
                .with_why("decimal literals must fit in signed 64-bit `int` (or use `0x...` for raw 64-bit bitmasks)")
                .with_fix("reduce the literal or write a hex bitmask if you intended a 64-bit pattern"));
            };

            return Ok(Token {
                kind: TokenKind::Int(val),
                span: Span::new(start as u32, self.pos as u32),
                had_newline,
            });
        }

        // String literal. Lexer input is UTF-8, and the ASCII quote and
        // backslash bytes cannot occur inside a multibyte character.
        if b == b'"' {
            self.pos += 1;
            let budget = self.budget.clone();
            let mut chunk_start = self.pos;
            let mut decoded: Option<String> = None;
            loop {
                while self.pos < self.src.len() && !matches!(self.src[self.pos], b'"' | b'\\') {
                    self.pos += 1;
                }
                let chunk = std::str::from_utf8(&self.src[chunk_start..self.pos])
                    .expect("string chunk boundaries are valid UTF-8");
                if self.pos == self.src.len() { break; }
                let span = Span::new(start as u32, self.pos as u32);
                if self.src[self.pos] == b'"' {
                    let s = if let Some(mut s) = decoded {
                        push_decoded_string(&budget, &mut s, chunk, span)?;
                        s
                    } else {
                        owned_string_with_budget(&budget, chunk, span)?
                    };
                    self.pos += 1;
                    return Ok(Token {
                        kind: TokenKind::Str(s),
                        span: Span::new(start as u32, self.pos as u32),
                        had_newline,
                    });
                }
                let s = decoded.get_or_insert_with(String::new);
                push_decoded_string(&budget, s, chunk, span)?;
                self.pos += 1;
                if self.pos >= self.src.len() { break; }
                let esc = self.src[self.pos];
                self.pos += 1;
                let escaped = match esc {
                    b'n' => "\n",
                    b'r' => "\r",
                    b't' => "\t",
                    b'0' => "\0",
                    b'\\' => "\\",
                    b'"' => "\"",
                    _ => {
                        return Err(Diagnostic::error(
                            "E0006",
                            format!("unknown escape sequence `\\{}`", esc as char),
                            Span::new((self.pos - 2) as u32, self.pos as u32),
                            "invalid string escape",
                        )
                        .with_fix("supported escapes are `\\n`, `\\r`, `\\t`, `\\0`, `\\\\`, `\\\"`"));
                    }
                };
                push_decoded_string(&budget, s, escaped, span)?;
                chunk_start = self.pos;
            }
            return Err(Diagnostic::error(
                "E0006",
                "unterminated string literal",
                Span::new(start as u32, self.pos as u32),
                "missing closing `\"`",
            )
            .with_fix("add a closing `\"` at the end of the string"));
        }

        // Character literal `'A'` -> Int(65)
        if b == b'\'' {
            self.pos += 1;
            if self.pos >= self.src.len() {
                return Err(Diagnostic::error(
                    "E0007",
                    "unterminated character literal",
                    Span::new(start as u32, self.pos as u32),
                    "expected character and closing `'`",
                ));
            }
            let code = if self.src[self.pos] == b'\\' {
                self.pos += 1;
                let esc = *self.src.get(self.pos).unwrap_or(&0);
                self.pos += 1;
                match esc {
                    b'n' => b'\n' as i64,
                    b'r' => b'\r' as i64,
                    b't' => b'\t' as i64,
                    b'0' => 0,
                    b'\\' => b'\\' as i64,
                    b'\'' => b'\'' as i64,
                    _ => esc as i64,
                }
            } else {
                let c = self.src[self.pos] as i64;
                self.pos += 1;
                c
            };
            if self.pos >= self.src.len() || self.src[self.pos] != b'\'' {
                return Err(Diagnostic::error(
                    "E0007",
                    "unterminated character literal",
                    Span::new(start as u32, self.pos as u32),
                    "expected closing `'`",
                )
                .with_fix("use double quotes `\"...\"` for multi-character strings"));
            }
            self.pos += 1;
            return Ok(Token {
                kind: TokenKind::Int(code),
                span: Span::new(start as u32, self.pos as u32),
                had_newline,
            });
        }

        // Multi-char & single-char operators
        let next = self.src.get(start + 1).copied();
        let next2 = self.src.get(start + 2).copied();

        let (kind, len) = match (b, next, next2) {
            (b'.', Some(b'.'), Some(b'=')) => (TokenKind::DotDotEq, 3),
            (b'.', Some(b'.'), _) => (TokenKind::DotDot, 2),
            (b'/', Some(b'?'), _) => (TokenKind::SafeDiv, 2),
            (b'-', Some(b'>'), _) => (TokenKind::Arrow, 2),
            (b'=', Some(b'>'), _) => (TokenKind::FatArrow, 2),
            (b'=', Some(b'='), _) => (TokenKind::EqEq, 2),
            (b'!', Some(b'='), _) => (TokenKind::NotEq, 2),
            (b'<', Some(b'<'), _) => (TokenKind::Shl, 2),
            (b'>', Some(b'>'), _) => (TokenKind::Shr, 2),
            (b'<', Some(b'='), _) => (TokenKind::Le, 2),
            (b'>', Some(b'='), _) => (TokenKind::Ge, 2),
            (b'+', Some(b'='), _) => (TokenKind::PlusEq, 2),
            (b'-', Some(b'='), _) => (TokenKind::MinusEq, 2),
            (b'*', Some(b'='), _) => (TokenKind::StarEq, 2),
            (b'^', Some(b'='), _) => (TokenKind::CaretEq, 2),
            (b'&', Some(b'='), _) => (TokenKind::AmpEq, 2),
            (b'|', Some(b'='), _) => (TokenKind::PipeEq, 2),
            (b'&', Some(b'&'), _) => (TokenKind::And, 2),
            (b'|', Some(b'|'), _) => (TokenKind::Or, 2),
            (b':', Some(b':'), _) => (TokenKind::ColonColon, 2),
            (b'+', _, _) => (TokenKind::Plus, 1),
            (b'-', _, _) => (TokenKind::Minus, 1),
            (b'*', _, _) => (TokenKind::Star, 1),
            (b'/', _, _) => (TokenKind::Slash, 1),
            (b'%', _, _) => (TokenKind::Percent, 1),
            (b'&', _, _) => (TokenKind::Amp, 1),
            (b'|', _, _) => (TokenKind::Pipe, 1),
            (b'^', _, _) => (TokenKind::Caret, 1),
            (b'~', _, _) => (TokenKind::Tilde, 1),
            (b'!', _, _) => (TokenKind::Not, 1),
            (b'=', _, _) => (TokenKind::Eq, 1),
            (b'<', _, _) => (TokenKind::Lt, 1),
            (b'>', _, _) => (TokenKind::Gt, 1),
            (b'.', _, _) => (TokenKind::Dot, 1),
            (b',', _, _) => (TokenKind::Comma, 1),
            (b':', _, _) => (TokenKind::Colon, 1),
            (b';', _, _) => (TokenKind::Semi, 1),
            (b'(', _, _) => (TokenKind::LParen, 1),
            (b')', _, _) => (TokenKind::RParen, 1),
            (b'{', _, _) => (TokenKind::LBrace, 1),
            (b'}', _, _) => (TokenKind::RBrace, 1),
            (b'[', _, _) => (TokenKind::LBracket, 1),
            (b']', _, _) => (TokenKind::RBracket, 1),
            (b'?', _, _) => (TokenKind::Question, 1),
            _ => {
                return Err(Diagnostic::error(
                    "E0008",
                    format!("unexpected character `{}`", b as char),
                    Span::new(start as u32, (start + 1) as u32),
                    "unrecognized token",
                )
                .with_fix("remove or replace this character with a valid Golda operator or identifier"));
            }
        };

        self.pos += len;
        Ok(Token {
            kind,
            span: Span::new(start as u32, self.pos as u32),
            had_newline,
        })
    }
}

impl Clone for Lexer {
    fn clone(&self) -> Self {
        match self.clone_owned() {
            Ok(cloned) => cloned,
            Err(error) => {
                // `Clone` cannot return a Result without breaking the existing
                // speculative-parser API.  Poison the shared budget and return
                // an inert lexer instead; the next lexer/compiler check must
                // report the original resource failure as E0905.
                self.budget.record_failure(error);
                Lexer {
                    src: std::sync::Arc::from(&[][..]),
                    pos: self.pos,
                    peeked: None,
                    budget: self.budget.clone(),
                    pending_error: None,
                }
            }
        }
    }
}

/// Fast Eisel–Lemire 128-bit mantissa decimal-to-binary `f64` parser with exact fallback (Item #18).
pub fn eisel_lemire_or_std_parse_f64(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    // Fast path for up to 18 decimal digits without exponent overflow (`mantissa * 10^exp10`)
    let mut idx = 0usize;
    let neg = if bytes[0] == b'-' {
        idx += 1;
        true
    } else if bytes[0] == b'+' {
        idx += 1;
        false
    } else {
        false
    };
    let mut mant: u64 = 0;
    let mut digits = 0usize;
    let mut frac_digits: i32 = 0;
    let mut seen_dot = false;
    while idx < bytes.len() {
        let b = bytes[idx];
        if b.is_ascii_digit() {
            if digits < 18 {
                mant = mant * 10 + u64::from(b - b'0');
                digits += 1;
                if seen_dot {
                    frac_digits += 1;
                }
            } else {
                // Delegate >18 significant digits to exact Clinger/Eisel-Lemire in Rust core
                return s.parse::<f64>().ok();
            }
            idx += 1;
        } else if b == b'.' && !seen_dot {
            seen_dot = true;
            idx += 1;
        } else {
            break;
        }
    }
    if idx == bytes.len() && digits > 0 && (0..=15).contains(&frac_digits) && mant <= (1u64 << 53) {
        // Clinger exact IEEE-754 fast path: both `mant` and `10^frac_digits` are exact in 53-bit `f64`!
        const POW10: [f64; 16] = [
            1.0,
            1e1,
            1e2,
            1e3,
            1e4,
            1e5,
            1e6,
            1e7,
            1e8,
            1e9,
            1e10,
            1e11,
            1e12,
            1e13,
            1e14,
            1e15,
        ];
        let v = (mant as f64) / POW10[frac_digits as usize];
        return Some(if neg { -v } else { v });
    }
    s.parse::<f64>().ok()
}

/// Dragonbox / Ryu-style shortest clean decimal representation of an IEEE-754 `f64` (Item #18).
pub fn dragonbox_format_f64(bits: u64) -> String {
    let v = f64::from_bits(bits);
    if v.is_nan() {
        return "nan".to_string();
    }
    if v.is_infinite() {
        return if v.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    if v == 0.0 {
        return "0.0".to_string();
    }
    let s = format!("{v}");
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

#[cfg(test)]
mod phase3_lexer_budget_tests {
    use super::*;

    #[test]
    fn invocation_failure_precedes_an_ordinary_pending_error() {
        let budget = InvocationBudget::new();
        let mut lexer = Lexer::new_with_budget("x", budget.clone());
        lexer.pending_error = Some(Diagnostic::error(
            "E0002",
            "ordinary pending error",
            Span::new(0, 1),
            "syntax",
        ));
        budget.record_failure(BudgetError::new(
            crate::input_budgets::BudgetErrorKind::Tokens,
            "injected token exhaustion",
        ));
        assert_eq!(lexer.peek().unwrap_err().code, "E0905");
    }

    #[test]
    fn ordinary_pending_error_is_preserved_without_resource_failure() {
        let budget = InvocationBudget::new();
        let mut lexer = Lexer::new_with_budget("x", budget);
        lexer.pending_error = Some(Diagnostic::error(
            "E0002",
            "ordinary pending error",
            Span::new(0, 1),
            "syntax",
        ));
        assert_eq!(lexer.peek().unwrap_err().code, "E0002");
    }

    #[test]
    fn nested_comment_limit_poisons_the_shared_budget() {
        let mut limits = crate::input_budgets::InvocationBudgetLimits::default();
        limits.nesting_depth = 1;
        let budget = InvocationBudget::with_limits(limits);
        let mut lexer = Lexer::new_with_budget("/* outer /* inner */ still outer */ x", budget.clone());
        assert_eq!(lexer.peek().unwrap_err().code, "E0905");
        assert_eq!(
            budget.failure().map(|error| error.kind),
            Some(crate::input_budgets::BudgetErrorKind::NestingDepth)
        );
    }
}
