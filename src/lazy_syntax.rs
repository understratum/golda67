//! Syntax-only recognition for the expression subset eligible for lazy bodies.
//!
//! This parser never resolves names, evaluates constants, or changes compiler
//! state. Failure means "use the regular parser", not necessarily invalid Golda:
//! richer expression forms intentionally stay on the eager path.
use crate::lexer::{Lexer, TokenKind};

const MAX_DEPTH: usize = 128;

fn precedence(kind: &TokenKind) -> Option<u8> {
    Some(match kind {
        TokenKind::Or => 1,
        TokenKind::And => 2,
        TokenKind::EqEq | TokenKind::NotEq | TokenKind::Lt | TokenKind::Le | TokenKind::Gt | TokenKind::Ge => 3,
        TokenKind::Pipe => 4,
        TokenKind::Caret => 5,
        TokenKind::Amp => 6,
        TokenKind::Shl | TokenKind::Shr => 7,
        TokenKind::Plus | TokenKind::Minus => 8,
        TokenKind::Star | TokenKind::Slash | TokenKind::SafeDiv | TokenKind::Percent => 9,
        _ => return None,
    })
}

fn expression(lexer: &mut Lexer, min_precedence: u8, depth: usize) -> Option<()> {
    if depth >= MAX_DEPTH { return None; }
    let token = lexer.next_token().ok()?;
    match token.kind {
        TokenKind::Minus | TokenKind::Not | TokenKind::Tilde => expression(lexer, 10, depth + 1)?,
        TokenKind::LParen => {
            expression(lexer, 1, depth + 1)?;
            if lexer.next_token().ok()?.kind != TokenKind::RParen { return None; }
        }
        TokenKind::Ident(_) | TokenKind::Intrinsic(_) => {
            if lexer.peek().ok()?.kind == TokenKind::LParen {
                lexer.next_token().ok()?;
                if lexer.peek().ok()?.kind != TokenKind::RParen {
                    loop {
                        expression(lexer, 1, depth + 1)?;
                        if lexer.peek().ok()?.kind != TokenKind::Comma { break; }
                        lexer.next_token().ok()?;
                        if lexer.peek().ok()?.kind == TokenKind::RParen { break; }
                    }
                }
                if lexer.next_token().ok()?.kind != TokenKind::RParen { return None; }
            } else if matches!(token.kind, TokenKind::Intrinsic(_)) {
                return None;
            }
        }
        TokenKind::Int(_) | TokenKind::FloatBits(_) | TokenKind::Str(_) | TokenKind::True | TokenKind::False
        | TokenKind::TyInt | TokenKind::TyFloat | TokenKind::TyBool | TokenKind::TyStr | TokenKind::TyVoid => {},
        _ => return None,
    }
    let mut saw_comparison = false;
    while let Some(op_precedence) = precedence(&lexer.peek().ok()?.kind) {
        if op_precedence < min_precedence { break; }
        if op_precedence == 3 {
            if saw_comparison { return None; }
            saw_comparison = true;
        }
        lexer.next_token().ok()?;
        expression(lexer, op_precedence + 1, depth + 1)?;
    }
    Some(())
}

// Match the ordinary parser's statement terminator rules. Without this,
// adjacent statements such as `break continue` could be silently deferred.
fn optional_semi(lexer: &mut Lexer) -> Option<()> {
    let next = lexer.peek().ok()?;
    if next.kind == TokenKind::Semi {
        while lexer.peek().ok()?.kind == TokenKind::Semi { lexer.next_token().ok()?; }
        Some(())
    } else if next.had_newline || matches!(next.kind, TokenKind::Comma | TokenKind::RBrace | TokenKind::Eof) {
        Some(())
    } else {
        None
    }
}

fn block(lexer: &mut Lexer, depth: usize) -> Option<()> {
    if depth >= MAX_DEPTH || lexer.next_token().ok()?.kind != TokenKind::LBrace { return None; }
    loop {
        match lexer.peek().ok()?.kind {
            TokenKind::RBrace => { lexer.next_token().ok()?; return Some(()); }
            TokenKind::Eof => return None,
            _ => statement(lexer, depth + 1)?,
        }
    }
}

fn conditional(lexer: &mut Lexer, depth: usize) -> Option<()> {
    if depth >= MAX_DEPTH || lexer.next_token().ok()?.kind != TokenKind::If { return None; }
    expression(lexer, 1, 0)?;
    block(lexer, depth + 1)?;
    if lexer.peek().ok()?.kind == TokenKind::Else {
        lexer.next_token().ok()?;
        if lexer.peek().ok()?.kind == TokenKind::If { conditional(lexer, depth + 1)?; }
        else { block(lexer, depth + 1)?; }
    }
    Some(())
}

fn statement(lexer: &mut Lexer, depth: usize) -> Option<()> {
    if depth >= MAX_DEPTH { return None; }
    match lexer.peek().ok()?.kind {
        TokenKind::Semi => { lexer.next_token().ok()?; }
        TokenKind::LBrace => block(lexer, depth + 1)?,
        TokenKind::If => conditional(lexer, depth + 1)?,
        TokenKind::While => {
            lexer.next_token().ok()?;
            expression(lexer, 1, 0)?;
            block(lexer, depth + 1)?;
        }
        TokenKind::For => {
            lexer.next_token().ok()?;
            if !matches!(lexer.next_token().ok()?.kind, TokenKind::Ident(_)) { return None; }
            if lexer.next_token().ok()?.kind != TokenKind::In { return None; }
            expression(lexer, 1, 0)?;
            if !matches!(lexer.next_token().ok()?.kind, TokenKind::DotDot | TokenKind::DotDotEq) { return None; }
            expression(lexer, 1, 0)?;
            block(lexer, depth + 1)?;
        }
        TokenKind::Let | TokenKind::Const => {
            let binding = lexer.next_token().ok()?.kind;
            if binding == TokenKind::Let && lexer.peek().ok()?.kind == TokenKind::Mut { lexer.next_token().ok()?; }
            if !matches!(lexer.next_token().ok()?.kind, TokenKind::Ident(_)) { return None; }
            if lexer.peek().ok()?.kind == TokenKind::Colon {
                lexer.next_token().ok()?;
                if !matches!(lexer.next_token().ok()?.kind, TokenKind::TyInt | TokenKind::TyFloat
                    | TokenKind::TyBool | TokenKind::TyStr | TokenKind::Ident(_)) { return None; }
            }
            if lexer.next_token().ok()?.kind != TokenKind::Eq { return None; }
            expression(lexer, 1, 0)?;
            optional_semi(lexer)?;
        }
        TokenKind::Return => {
            lexer.next_token().ok()?;
            let next = lexer.peek().ok()?;
            if !next.had_newline && !matches!(next.kind, TokenKind::RBrace | TokenKind::Semi | TokenKind::Eof) {
                expression(lexer, 1, 0)?;
            }
            optional_semi(lexer)?;
        }
        TokenKind::Break | TokenKind::Continue => { lexer.next_token().ok()?; optional_semi(lexer)?; }
        _ => {
            let end = expression_statement_end(lexer.clone())?;
            lexer.restore_cursor(end.save_cursor());
            optional_semi(lexer)?;
        }
    }
    Some(())
}

/// Recognize the supported body grammar without name resolution or type checks.
/// A failure always delegates to the regular parser.
pub(crate) fn body_end(mut lexer: Lexer) -> Option<Lexer> {
    block(&mut lexer, 0)?;
    Some(lexer)
}

/// Return a cursor after one syntactically recognized expression.
pub(crate) fn expression_end(mut lexer: Lexer) -> Option<Lexer> {
    expression(&mut lexer, 1, 0)?;
    Some(lexer)
}

/// Recognize an expression statement or an assignment without checking its
/// types, mutability, effects, or whether its left side is assignable.
pub(crate) fn expression_statement_end(lexer: Lexer) -> Option<Lexer> {
    let mut lexer = expression_end(lexer)?;
    if matches!(lexer.peek().ok()?.kind, TokenKind::Eq | TokenKind::PlusEq | TokenKind::MinusEq
        | TokenKind::StarEq | TokenKind::CaretEq | TokenKind::PipeEq | TokenKind::AmpEq) {
        lexer.next_token().ok()?;
        lexer = expression_end(lexer)?;
    }
    Some(lexer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_expressions_without_resolving_names() {
        for source in ["f(unknown, @size_of(u8)) + -3;", "@max(1, (x + 2))..end", "not false and x != 0}"] {
            assert!(expression_end(Lexer::new(source)).is_some(), "{source}");
        }
    }

    #[test]
    fn rejects_incomplete_expression_syntax() {
        for source in ["(1 + )", "f(1,,2)", "1 + ;", "(1 + 2", "not )", "1 < 2 < 3"] {
            assert!(expression_end(Lexer::new(source)).is_none(), "{source}");
        }
    }

    #[test]
    fn recognizes_nested_body_structure_without_semantics() {
        let source = "{ let mut x: int = true; if x { x += 1 } else if false { return 1 } else { while x { break } } for i in 0..=3 { x += i } return x }";
        let mut end = body_end(Lexer::new(source)).expect("recognized body");
        assert_eq!(end.peek().unwrap().kind, TokenKind::Eof);
    }

    #[test]
    fn rejects_invalid_body_structure() {
        for source in ["{ else { return 1 } }", "{ if true { } else else { } }", "{ let x = 1; x = 2 + * 3 }", "{ for i in 0..3 return i }", "{ if true { }", "{ let mut = 1 }"] {
            assert!(body_end(Lexer::new(source)).is_none(), "{source}");
        }
    }

    #[test]
    fn simple_statements_require_a_valid_terminator() {
        for source in ["{ break continue }", "{ continue break }", "{ let x = 1 let y = 2 }", "{ return 1 break }"] {
            assert!(body_end(Lexer::new(source)).is_none(), "{source}");
        }
        for source in ["{ break; continue }", "{ break\ncontinue }", "{ let x = 1;; return x }"] {
            assert!(body_end(Lexer::new(source)).is_some(), "{source}");
        }
    }

    #[test]
    fn recognizes_assignments_without_semantic_checks() {
        for source in ["x += f(1);", "x = true + 1;", "call(1, 2);", "1 = 2;"] {
            let mut end = expression_statement_end(Lexer::new(source)).expect(source);
            assert_eq!(end.peek().unwrap().kind, TokenKind::Semi, "{source}");
        }
        for source in ["x = 1 + * 2;", "x += f(1,,2);", "call(1 + );"] {
            assert!(expression_statement_end(Lexer::new(source)).is_none(), "{source}");
        }
    }
}
