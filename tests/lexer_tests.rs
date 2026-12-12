use golda::lexer::{Lexer, TokenKind};

#[test]
fn floats_with_and_without_separators_preserve_values_and_errors() {
    for (literal, expected) in [
        ("12.345", "12.345"),
        ("1_234.5_6e-3", "1234.56e-3"),
        ("0.000000000000000001", "0.000000000000000001"),
        ("1e100", "1e100"),
    ] {
        let mut lexer = Lexer::new(literal);
        let tok = lexer.next_token().unwrap();
        assert_eq!(tok.kind, TokenKind::FloatBits(expected.parse::<f64>().unwrap().to_bits()), "{literal}");
        assert_eq!(tok.span.start, 0);
        assert_eq!(tok.span.end as usize, literal.len());
        assert_eq!(lexer.next_token().unwrap().kind, TokenKind::Eof);
    }
    assert!(Lexer::new("1e+").next_token().is_err());
}

#[test]
fn checkpoint_restores_peeked_token_and_cursor() {
    let mut lexer = Lexer::new("name::value \"привет\\n\"");
    assert_eq!(lexer.next_token().unwrap().kind, TokenKind::Ident("name".into()));
    assert_eq!(lexer.peek().unwrap().kind, TokenKind::ColonColon);
    let checkpoint = lexer.save_cursor();
    let first = lexer.next_token().unwrap();
    let second = lexer.next_token().unwrap();
    lexer.restore_cursor(checkpoint);
    assert_eq!(lexer.next_token().unwrap().kind, first.kind);
    assert_eq!(lexer.next_token().unwrap().kind, second.kind);
    assert_eq!(lexer.next_token().unwrap().kind, TokenKind::Str("привет\n".into()));
}

#[test]
fn unicode_string_chunks_and_escapes_keep_values_spans_and_errors() {
    for (src, expected) in [
        ("\"\"", ""),
        ("\"привет 🌍\"", "привет 🌍"),
        ("\"東京\\nмир\\t🌍\\r\\0\\\\\\\"fin\"", "東京\nмир\t🌍\r\0\\\"fin"),
        ("\"line\nстрока\"", "line\nстрока"),
    ] {
        let mut lexer = Lexer::new(src);
        let token = lexer.next_token().unwrap();
        assert_eq!(token.kind, TokenKind::Str(expected.to_owned()));
        assert_eq!((token.span.start, token.span.end as usize), (0, src.len()));
        assert_eq!(lexer.next_token().unwrap().kind, TokenKind::Eof);
    }
    let src = "\"я\\q\"";
    let err = Lexer::new(src).next_token().unwrap_err();
    assert_eq!(err.code, "E0006");
    assert_eq!((err.span.start, err.span.end), (3, 5));
    assert!(err.title.contains("unknown escape"));
    for src in ["\"", "\"東京", "\"東京\\"] {
        let err = Lexer::new(src).next_token().unwrap_err();
        assert_eq!(err.code, "E0006");
        assert_eq!((err.span.start, err.span.end as usize), (0, src.len()));
        assert!(err.title.contains("unterminated"));
    }
}
