// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
use super::*;

fn kinds(src: &str) -> Vec<(TokenKind, String, u32)> {
    token_get_all(src.as_bytes())
        .into_iter()
        .map(|t| (t.kind, String::from_utf8_lossy(t.text).into_owned(), t.line))
        .collect()
}

#[test]
fn basic() {
    use TokenKind as T;
    let t = kinds("<?php echo $a + 1;");
    let k: Vec<TokenKind> = t.iter().map(|x| x.0).collect();
    assert_eq!(
        k,
        vec![
            T::OpenTag,
            T::Echo,
            T::Whitespace,
            T::Variable,
            T::Whitespace,
            T::Plus,
            T::Whitespace,
            T::LNumber,
            T::Semicolon
        ]
    );
}

#[test]
fn shebang() {
    let opts = LexerOptions {
        skip_shebang: true,
        ..LexerOptions::default()
    };
    let toks = token_get_all_with(b"#!/usr/bin/php\n<?php\necho 1;", opts);
    assert_eq!(toks[0].kind, TokenKind::OpenTag);
    // PHP restarts scanning after the shebang without resetting the token's
    // start line, so the open tag reports line 1; the following code is on
    // the right lines.
    assert_eq!(toks[0].line, 1);
    assert_eq!(toks[0].pos, 15);
    assert_eq!(toks[0].text, b"<?php\n");
    assert_eq!(toks[1].line, 3);
    // \r line endings: the match extends to the last \r.
    let toks = token_get_all_with(b"#!php\r<?php 1;", opts);
    assert_eq!(toks[0].kind, TokenKind::OpenTag);
    // No line ending at all: nothing is skipped.
    let toks = token_get_all_with(b"#!php", opts);
    assert_eq!(toks[0].kind, TokenKind::InlineHtml);
    // Without the option the shebang is inline HTML.
    let toks = token_get_all(b"#!/usr/bin/php\n<?php");
    assert_eq!(toks[0].kind, TokenKind::InlineHtml);
}

#[test]
fn halt_compiler() {
    let toks = token_get_all(b"<?php __halt_compiler ( ) ; raw <?php stuff");
    let last = toks.last().unwrap();
    assert_eq!(last.kind, TokenKind::InlineHtml);
    assert_eq!(last.text, b" raw <?php stuff");
}

#[test]
fn tokenizer_mode_warnings() {
    let mut lx = Lexer::new(b"<?php (integer)\"\\400\";");
    while lx.next_token().is_some() {}
    assert_eq!(lx.warnings().len(), 1);
    assert_eq!(lx.warnings()[0].kind, WarningKind::CompileWarning);
}

#[test]
fn eval_mode_starts_in_scripting() {
    let opts = LexerOptions {
        start_in_scripting: true,
        ..LexerOptions::default()
    };
    let toks = token_get_all_with(b"echo 1;", opts);
    assert_eq!(toks[0].kind, TokenKind::Echo);
}

#[test]
fn short_tags() {
    use TokenKind as T;
    let opts = LexerOptions {
        short_tags: true,
        ..LexerOptions::default()
    };
    let toks = token_get_all_with(b"a<? echo 1; ?>b<?phpx", opts);
    let k: Vec<_> = toks.iter().map(|t| t.kind).collect();
    assert_eq!(k[0], T::InlineHtml);
    assert_eq!(k[1], T::OpenTag);
    assert_eq!(toks[1].text, b"<?");
    assert_eq!(*k.last().unwrap(), T::String);
}

#[test]
fn iterator_interface() {
    let lx = Lexer::new(b"<?php $a;");
    let kinds: Vec<_> = lx.map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::OpenTag,
            TokenKind::Variable,
            TokenKind::Semicolon
        ]
    );
}

fn significant(src: &str) -> Vec<(TokenKind, String)> {
    kinds(src)
        .into_iter()
        .filter(|t| !t.0.is_trivia())
        .map(|t| (t.0, t.1))
        .collect()
}

#[test]
fn asymmetric_visibility_tokens() {
    use TokenKind as T;
    let t = significant("<?php public(set) protected(SET) PRIVATE(set) public (set) public(get)");
    let k: Vec<_> = t.iter().map(|x| x.0).collect();
    assert_eq!(
        k,
        vec![
            T::PublicSet,
            T::ProtectedSet,
            T::PrivateSet,
            T::Public,
            T::LParen,
            T::String,
            T::RParen,
            T::Public,
            T::LParen,
            T::String,
            T::RParen
        ]
    );
    assert_eq!(t[1].1, "protected(SET)");
}

#[test]
fn pipe_void_cast_property_constant() {
    use TokenKind as T;
    let k: Vec<_> = significant(
        "<?php $a |> f(...); $a ||> $b; $a |>= 1; (void) f(); ( VOID\t)$x; __PROPERTY__;",
    )
    .into_iter()
    .map(|x| x.0)
    .collect();
    assert_eq!(
        k,
        vec![
            T::Variable,
            T::PipeOp,
            T::String,
            T::LParen,
            T::Ellipsis,
            T::RParen,
            T::Semicolon,
            T::Variable,
            T::BooleanOr,
            T::Gt,
            T::Variable,
            T::Semicolon,
            T::Variable,
            T::PipeOp,
            T::Equals,
            T::LNumber,
            T::Semicolon,
            T::VoidCast,
            T::String,
            T::LParen,
            T::RParen,
            T::Semicolon,
            T::VoidCast,
            T::Variable,
            T::Semicolon,
            T::PropertyC,
            T::Semicolon
        ]
    );
}

#[test]
fn comments_after_object_operator() {
    // gh14961 (fixed in php-src master): comments between `->` and a keyword
    // keep the scanner looking for a property name.
    use TokenKind as T;
    let t = kinds("<?php $c->/* c */class; $c?->\n// x\nclass; $c->\n# y\nclass;");
    let k: Vec<_> = t
        .iter()
        .filter(|t| !matches!(t.0, T::Whitespace))
        .map(|t| t.0)
        .collect();
    assert_eq!(
        k,
        vec![
            T::OpenTag,
            T::Variable,
            T::ObjectOperator,
            T::Comment,
            T::String,
            T::Semicolon,
            T::Variable,
            T::NullsafeObjectOperator,
            T::Comment,
            T::String,
            T::Semicolon,
            T::Variable,
            T::ObjectOperator,
            T::Comment,
            T::String,
            T::Semicolon
        ]
    );
}

#[test]
fn keywords_are_case_insensitive_and_whole_words() {
    use TokenKind as T;
    let k: Vec<_> = significant("<?php CLASS Classes iF ELSEIF __halt_COMPILER Die")
        .into_iter()
        .map(|x| x.0)
        .collect();
    assert_eq!(
        k,
        vec![
            T::Class,
            T::String,
            T::If,
            T::ElseIf,
            T::HaltCompiler,
            T::Exit
        ]
    );
}

#[test]
fn line_numbers() {
    use TokenKind as T;
    let t = kinds("<?php\n$a\n=\n<<<X\n  a\n  b\n  X\n;\n/* c\n*/ $b ?>\nx\ny<?php $c");
    let lines: Vec<_> = t
        .iter()
        .filter(|t| !matches!(t.0, TokenKind::Whitespace))
        .map(|t| (t.0, t.2))
        .collect();
    assert_eq!(
        lines,
        vec![
            (T::OpenTag, 1),
            (T::Variable, 2),
            (T::Equals, 3),
            (T::StartHeredoc, 4),
            (T::EncapsedAndWhitespace, 5),
            (T::EndHeredoc, 7),
            (T::Semicolon, 8),
            (T::Comment, 9),
            (T::Variable, 10),
            (T::CloseTag, 10),
            (T::InlineHtml, 11),
            (T::OpenTag, 12),
            (T::Variable, 12),
        ]
    );
}

/// Parser-mode scan as `(token, value, error, warnings so far)` per token,
/// either with [`Lexer::set_skip_trivia`] or by dropping the skipped kinds
/// from a full scan.
type Scanned = Vec<(Token, Option<TokenValue>, Option<LexError>, usize)>;

fn parser_scan(src: &[u8], skip: bool, start_in_scripting: bool) -> Scanned {
    let opts = LexerOptions {
        mode: LexMode::Parser,
        start_in_scripting,
        ..LexerOptions::default()
    };
    let mut lx = Lexer::with_options(src, opts);
    lx.set_skip_trivia(skip);
    let mut out = Vec::new();
    while let Some(t) = lx.next_token() {
        let value = lx.take_value();
        if matches!(
            t.kind,
            TokenKind::Whitespace | TokenKind::Comment | TokenKind::OpenTag
        ) {
            assert!(!skip, "{t:?} returned while skipping trivia");
            continue;
        }
        out.push((t, value, lx.error().cloned(), lx.warnings().len()));
    }
    out.push((lx.next_token_or_end(), None, None, lx.warnings().len()));
    out
}

#[test]
fn skip_trivia_matches_discarding_trivia_tokens() {
    let cases: &[&[u8]] = &[
        b"<?php echo $a + 1;",
        b"<?php\n\n  $a = 1; // c\n# d\r\n$b\r$c\r\r\n /* x\n y */ $d /**/ $e /** doc */ $f /**x*/ $g",
        b"<?php #[Attr]\nfunction f() {}\n#",
        b"<?php // comment ?>html<?php $a; ?>\n<?php\r\n/* a */?>\n",
        b"<?php $a -> b /* c */ -> c;\n$x?->y;",
        b"<?php $s = \"a {$b /* c */ ->d} $e[1]\";\n$h = <<<EOT\n  x {$y // z\n  }\n  EOT;\n",
        b"<?php /* unterminated\n\n",
        b"<?php\n\n /** unterminated",
        b"<?php \t\x0b $a;",
        b"<?php __halt_compiler(); // tail\n junk",
        b"<?php (int) /* c */ $a; (integer) $b; \"\\400\";",
        b"<?php\n{\n// x\n",
        b"<?php $a = 0x1F + 08;",
        b"<?php\r",
    ];
    for &src in cases {
        assert_eq!(
            parser_scan(src, true, false),
            parser_scan(src, false, false),
            "{}",
            String::from_utf8_lossy(src)
        );
    }
    let src = b"  /* a */\n$x // b\n;";
    assert_eq!(parser_scan(src, true, true), parser_scan(src, false, true));
}

#[test]
fn skip_trivia_keeps_doc_comments_and_lines() {
    let mut lx = Lexer::with_options(
        b"<?php\n// a\n/** d */\n\r\nfunction",
        LexerOptions {
            mode: LexMode::Parser,
            ..LexerOptions::default()
        },
    );
    lx.set_skip_trivia(true);
    let doc = lx.next_token().map(|t| (t.kind, t.span.line, t.end_line));
    assert_eq!(doc, Some((TokenKind::DocComment, 3, 3)));
    let f = lx.next_token().map(|t| (t.kind, t.span.line, t.end_line));
    assert_eq!(f, Some((TokenKind::Function, 5, 5)));
    assert_eq!(lx.next_token(), None);
}

#[test]
fn memchr_inline_html_and_line_comments_with_mixed_newlines() {
    use TokenKind as T;
    // Inline HTML with `<`, `<?` (short_tags off), `<?phpx`, trailing `<`,
    // and mixed `\n`, `\r\n`, and lone `\r` line endings.
    let src = "a<div>b\nc\r\nd\re<?phpx<?php\n// what? really??>$x;\n# hash\r$y;\n// eof?";
    let toks = kinds(src);
    let non_ws: Vec<_> = toks
        .into_iter()
        .filter(|(k, _, _)| *k != T::Whitespace)
        .collect();
    assert_eq!(
        non_ws,
        vec![
            (T::InlineHtml, "a<div>b\nc\r\nd\re<?phpx".into(), 1),
            (T::OpenTag, "<?php\n".into(), 4),
            (T::Comment, "// what? really?".into(), 5),
            (T::CloseTag, "?>".into(), 5),
            (T::InlineHtml, "$x;\n# hash\r$y;\n// eof?".into(), 5),
        ]
    );

    // Line comments terminated by `\n`, `\r\n`, lone `\r`, `?>`, and EOF.
    let src = "<?php\n// a?b\r$x;\n# c??\r\n$y;\n// d?e?>html<?php // tail?";
    let non_ws: Vec<_> = kinds(src)
        .into_iter()
        .filter(|(k, _, _)| *k != T::Whitespace)
        .collect();
    assert_eq!(
        non_ws,
        vec![
            (T::OpenTag, "<?php\n".into(), 1),
            (T::Comment, "// a?b".into(), 2),
            (T::Variable, "$x".into(), 3),
            (T::Semicolon, ";".into(), 3),
            (T::Comment, "# c??".into(), 4),
            (T::Variable, "$y".into(), 5),
            (T::Semicolon, ";".into(), 5),
            (T::Comment, "// d?e".into(), 6),
            (T::CloseTag, "?>".into(), 6),
            (T::InlineHtml, "html".into(), 6),
            (T::OpenTag, "<?php ".into(), 6),
            (T::Comment, "// tail?".into(), 6),
        ]
    );

    // Trailing `<` at EOF in inline HTML.
    assert_eq!(kinds("abc<"), vec![(T::InlineHtml, "abc<".into(), 1)]);
}

#[test]
fn memchr_heredoc_and_nowdoc_newlines_and_escapes() {
    use TokenKind as T;
    // Heredoc with `\n`, `\r\n`, and lone `\r` line endings + interpolation +
    // escaped `\{$x}` vs unescaped `{$x}`.
    let src = "<?php\n<<<EOT\nline1\r\nline2\rline3\rEOT;\n$after;";
    let non_ws: Vec<_> = kinds(src)
        .into_iter()
        .filter(|(k, _, _)| *k != T::Whitespace)
        .collect();
    assert_eq!(
        non_ws,
        vec![
            (T::OpenTag, "<?php\n".into(), 1),
            (T::StartHeredoc, "<<<EOT\n".into(), 2),
            (
                T::EncapsedAndWhitespace,
                "line1\r\nline2\rline3\r".into(),
                3
            ),
            (T::EndHeredoc, "EOT".into(), 6),
            (T::Semicolon, ";".into(), 6),
            (T::Variable, "$after".into(), 7),
            (T::Semicolon, ";".into(), 7),
        ]
    );

    // Nowdoc with `\n`, `\r\n`, lone `\r`, false label prefix `EOTX`, and
    // unterminated trailing body.
    let src = "<?php\n<<<'EOT'\n  a\r\n  EOTX\r  b\r  EOT;\n$z;";
    let non_ws: Vec<_> = kinds(src)
        .into_iter()
        .filter(|(k, _, _)| *k != T::Whitespace)
        .collect();
    assert_eq!(
        non_ws,
        vec![
            (T::OpenTag, "<?php\n".into(), 1),
            (T::StartHeredoc, "<<<'EOT'\n".into(), 2),
            (T::EncapsedAndWhitespace, "  a\r\n  EOTX\r  b\r".into(), 3),
            (T::EndHeredoc, "  EOT".into(), 6),
            (T::Semicolon, ";".into(), 6),
            (T::Variable, "$z".into(), 7),
            (T::Semicolon, ";".into(), 7),
        ]
    );

    // Unterminated nowdoc without closing label consumes to EOF.
    let toks = kinds("<?php\n<<<'EOT'\nhello\nworld");
    assert_eq!(
        toks.last(),
        Some(&(T::EncapsedAndWhitespace, "hello\nworld".into(), 3))
    );
}

#[test]
fn parser_mode_escape_free_and_interpolated_strings() {
    use TokenKind as T;
    // Parser-mode values for escape-free vs escaped strings, interpolated
    // double quotes (including `{$a}` vs `\{$a}` and `$$a`), and heredocs.
    let parser_src = concat!(
        "<?php ",
        "'plain\r\nline' 'esc\\'d' ",
        "\"plain\rline\" \"esc\\n\" ",
        "\"a{$x}b\\{$y}c$$z\" ",
        "<<<EOT\nplain heredoc\nEOT;\n",
        "<<<EOT\nesc\\nheredoc\nEOT;\n",
        "<<<'NOW'\nplain nowdoc\\n\nNOW;\n",
    );
    let mut lx = Lexer::with_options(
        parser_src.as_bytes(),
        LexerOptions {
            mode: LexMode::Parser,
            ..LexerOptions::default()
        },
    );
    let mut str_vals: Vec<(TokenKind, Vec<u8>)> = Vec::new();
    while let Some(t) = lx.next_token() {
        if let Some(TokenValue::Str(bytes)) = lx.take_value() {
            str_vals.push((t.kind, bytes));
        }
    }
    assert_eq!(lx.error(), None);
    assert_eq!(
        str_vals,
        vec![
            (T::ConstantEncapsedString, b"plain\r\nline".to_vec()),
            (T::ConstantEncapsedString, b"esc'd".to_vec()),
            (T::ConstantEncapsedString, b"plain\rline".to_vec()),
            (T::ConstantEncapsedString, b"esc\n".to_vec()),
            (T::EncapsedAndWhitespace, b"a".to_vec()),
            (T::EncapsedAndWhitespace, b"b\\{".to_vec()),
            (T::EncapsedAndWhitespace, b"}c$".to_vec()),
            (T::EncapsedAndWhitespace, b"plain heredoc".to_vec()),
            (T::EncapsedAndWhitespace, b"esc\nheredoc".to_vec()),
            (T::EncapsedAndWhitespace, b"plain nowdoc\\n".to_vec()),
        ]
    );
}

/// Every token of `src` as a parser gets them, with [`Lexer::quick_token`]
/// asked first or not at all.
fn parser_tokens(src: &[u8], quick: bool) -> Vec<(Token, Option<TokenValue>, Option<LexError>)> {
    let mut lexer = Lexer::with_options(
        src,
        LexerOptions {
            mode: LexMode::Parser,
            start_in_scripting: true,
            ..LexerOptions::default()
        },
    );
    lexer.set_skip_trivia(true);
    let mut out = Vec::new();
    loop {
        let token = quick.then(|| lexer.quick_token()).flatten();
        let token = token.unwrap_or_else(|| lexer.next_token_or_end());
        out.push((token, lexer.take_value(), lexer.error().cloned()));
        if matches!(token.kind, TokenKind::End | TokenKind::Error) || out.len() > 5000 {
            return out;
        }
    }
}

#[test]
fn quick_tokens_are_the_tokens() {
    let pieces: &[&str] = &[
        "$a",
        "$abcdefgh12",
        "$",
        "foo",
        "Foo\\Bar",
        "\\Foo",
        "namespace\\x",
        "enum",
        "enum X",
        "enum extends",
        "yield",
        "yield from",
        "public(set)",
        "private",
        "b",
        "b'x'",
        "class",
        "FUNCTION",
        "__halt_compiler",
        "_",
        "a_long_identifier_of_many_letters",
        "\u{e9}t\u{e9}",
        "->",
        "?->",
        "->class",
        "-> /* c */ x",
        "->\n\t y",
        "--",
        "-=",
        "-",
        "+",
        "++",
        "+=",
        "=",
        "==",
        "===",
        "=>",
        "=&",
        "!",
        "!=",
        "!!",
        ":",
        "::",
        "?",
        "??",
        "??=",
        "?:",
        "*",
        "**",
        "*=",
        "%",
        "%=",
        "<",
        "<<",
        "<=",
        "<=>",
        "<>",
        ">",
        ">>",
        ">=",
        ".",
        "..",
        "...",
        ".5",
        ".=",
        ",",
        ";",
        "(",
        ")",
        "[",
        "]",
        "{",
        "}",
        "(int)",
        "( string )",
        "(x)",
        "( $",
        "(\t",
        "1",
        "0x1F",
        "1.5",
        "'s'",
        "\"a $b[0] {$c->d} \"",
        "\"",
        "`",
        "#c\n",
        "//c\n",
        "/* c */",
        "/** d */",
        "#[",
        "?>x<?php ",
        "@",
        "~",
        "&",
        "&&",
        "|",
        "|>",
        "^",
        "\n",
        "\r\n",
        "\r",
        "    ",
        "\t",
        " ",
        "\0",
        "\x01",
        "<<<X\na\nX;\n",
    ];
    // (Numerical Recipes' generator: the same texts each time.)
    let mut seed = 1u32;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % n
    };
    for _ in 0..20_000 {
        let mut src = String::new();
        for _ in 0..=next(14) {
            src.push_str(pieces[next(pieces.len())]);
            if next(3) == 0 {
                src.push(' ');
            }
        }
        assert_eq!(
            parser_tokens(src.as_bytes(), true),
            parser_tokens(src.as_bytes(), false),
            "{src:?}"
        );
    }
}
