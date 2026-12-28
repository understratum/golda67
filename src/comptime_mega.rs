use std::collections::{HashMap, HashSet};

use crate::adt_generics::{AdtDef, GenericParam};
use crate::ast::{SirCfgTerm, SirExpr, SirFunc, SirStmt, Type};
use crate::stdlib::StdFn;
use crate::input_budgets::{
    BudgetError, BudgetErrorKind, InvocationBudget, InvocationBudgetLimits,
};

/// Pillar 4: Compute the smallest `BitInt` (`u1..u64` or `i1..i64`) covering `[lo..hi]`.
pub fn int_fitting_type(lo: i128, hi: i128) -> Result<Type, String> {
    if lo > hi {
        return Err(format!(
            "`@IntFitting({lo}, {hi})` requires `lo <= hi` (got `{lo} > {hi}`)"
        ));
    }
    if lo < (i64::MIN as i128) || hi > (u64::MAX as i128) {
        return Err(format!(
            "`@IntFitting({lo}, {hi})` exceeds 64-bit hardware integer bounds"
        ));
    }
    if lo >= 0 {
        let uhi = hi as u128;
        let bits = if uhi <= 1 {
            1u8
        } else {
            let lz = (uhi as u64).leading_zeros();
            (64 - lz).clamp(1, 64) as u8
        };
        Ok(Type::BitInt {
            signed: false,
            bits,
        })
    } else {
        for bits in 1u8..=63 {
            let min_v = -(1i128 << (bits - 1));
            let max_v = (1i128 << (bits - 1)) - 1;
            if lo >= min_v && hi <= max_v {
                return Ok(Type::BitInt { signed: true, bits });
            }
        }
        if hi <= (i64::MAX as i128) {
            Ok(Type::BitInt {
                signed: true,
                bits: 64,
            })
        } else {
            Err(format!(
                "`@IntFitting({lo}, {hi})` spans negative values and unsigned `> i64::MAX`, which fits no 64-bit integer"
            ))
        }
    }
}

pub fn unsigned_int_type(bits: i64) -> Result<Type, String> {
    if !(1..=64).contains(&bits) {
        return Err(format!(
            "`@UnsignedInt({bits})` requires bit width in `1..=64`"
        ));
    }
    Ok(Type::BitInt {
        signed: false,
        bits: bits as u8,
    })
}

pub fn signed_int_type(bits: i64) -> Result<Type, String> {
    if !(1..=64).contains(&bits) {
        return Err(format!(
            "`@SignedInt({bits})` requires bit width in `1..=64`"
        ));
    }
    Ok(Type::BitInt {
        signed: true,
        bits: bits as u8,
    })
}

// ============================================================================
// Pillar 3A: Compile-Time Format String Parser (`@fmt`, `@print_fmt`, `@println_fmt`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FmtPiece {
    Lit(String),
    Expr(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FmtTemplateError {
    Invalid(String),
    Resource(BudgetError),
}

fn fmt_error_message(error: FmtTemplateError) -> String {
    match error {
        FmtTemplateError::Invalid(message) | FmtTemplateError::Resource(BudgetError { message, .. }) => message,
    }
}

fn fmt_resource_error(
    budget: Option<&InvocationBudget>,
    error: BudgetError,
) -> FmtTemplateError {
    if let Some(budget) = budget {
        budget.record_failure(error.clone());
    }
    FmtTemplateError::Resource(error)
}

fn fmt_charge_work(
    budget: Option<&InvocationBudget>,
    amount: usize,
) -> Result<(), FmtTemplateError> {
    match budget {
        Some(budget) => budget.charge_ctfe_work(amount).map_err(|error| {
            fmt_resource_error(Some(budget), error)
        }),
        None => Ok(()),
    }
}

fn fmt_charge_allocation(
    budget: Option<&InvocationBudget>,
    elements: usize,
    element_bytes: usize,
) -> Result<(), FmtTemplateError> {
    match budget {
        Some(budget) => budget.charge_allocation(elements, element_bytes).map_err(|error| {
            fmt_resource_error(Some(budget), error)
        }),
        None => Ok(()),
    }
}

fn fmt_charge_allocation_bytes(
    budget: Option<&InvocationBudget>,
    amount: usize,
) -> Result<(), FmtTemplateError> {
    match budget {
        Some(budget) => budget.charge_allocation_bytes(amount).map_err(|error| {
            fmt_resource_error(Some(budget), error)
        }),
        None => Ok(()),
    }
}

/// Reserve vector growth only after charging the slots which will be added.
fn fmt_reserve_vec<T>(
    values: &mut Vec<T>,
    additional: usize,
    budget: Option<&InvocationBudget>,
) -> Result<(), FmtTemplateError> {
    if additional == 0 {
        return Ok(());
    }
    let needed = values.len().checked_add(additional).ok_or_else(|| {
        fmt_resource_error(
            budget,
            BudgetError::overflow("format piece vector length overflow"),
        )
    })?;
    let grow = needed.saturating_sub(values.capacity());
    fmt_charge_allocation(budget, grow, std::mem::size_of::<T>())?;
    values.try_reserve_exact(additional).map_err(|_| {
        fmt_resource_error(
            budget,
            BudgetError::allocation_failed("cannot reserve format pieces"),
        )
    })?;
    Ok(())
}

fn fmt_push_piece(
    budget: Option<&InvocationBudget>,
    pieces: &mut Vec<FmtPiece>,
    piece: FmtPiece,
) -> Result<(), FmtTemplateError> {
    fmt_reserve_vec(pieces, 1, budget)?;
    pieces.push(piece);
    Ok(())
}

/// Append without letting `String` grow before its capacity charge.  The
/// charge is for actual capacity growth; repeated appends within reserved
/// capacity still consume parser work but do not create a second allocation.
fn fmt_push_str(
    budget: Option<&InvocationBudget>,
    output: &mut String,
    text: &str,
) -> Result<(), FmtTemplateError> {
    if let Some(budget) = budget {
        budget.ensure_ok().map_err(|error| fmt_resource_error(Some(budget), error))?;
    }
    if text.is_empty() {
        return Ok(());
    }
    let needed = output.len().checked_add(text.len()).ok_or_else(|| {
        fmt_resource_error(
            budget,
            BudgetError::overflow("format string length overflow"),
        )
    })?;
    let grow = needed.saturating_sub(output.capacity());
    fmt_charge_allocation_bytes(budget, grow)?;
    output.try_reserve_exact(text.len()).map_err(|_| {
        fmt_resource_error(
            budget,
            BudgetError::allocation_failed("cannot reserve format string"),
        )
    })?;
    output.push_str(text);
    Ok(())
}

fn fmt_push_char(
    budget: Option<&InvocationBudget>,
    output: &mut String,
    ch: char,
) -> Result<(), FmtTemplateError> {
    let mut encoded = [0u8; 4];
    fmt_push_str(budget, output, ch.encode_utf8(&mut encoded))
}

fn parse_fmt_template_impl(
    template: &str,
    budget: Option<&InvocationBudget>,
) -> Result<Vec<FmtPiece>, FmtTemplateError> {
    fmt_charge_work(budget, 1)?;
    let bytes = template.as_bytes();
    let mut i = 0usize;
    let mut cur_lit = String::new();
    let mut pieces = Vec::new();

    while i < bytes.len() {
        // Every parser step is bounded by the input byte length.  Charge it
        // before scanning or allocating the next piece.
        fmt_charge_work(budget, 1)?;
        if bytes[i] == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                fmt_push_char(budget, &mut cur_lit, '{')?;
                i += 2;
                continue;
            }
            if !cur_lit.is_empty() {
                let literal = std::mem::take(&mut cur_lit);
                fmt_push_piece(budget, &mut pieces, FmtPiece::Lit(literal))?;
            }
            i += 1;
            let expr_start = i;
            let mut brace_depth = 1usize;
            let mut in_str = false;
            while i < bytes.len() && brace_depth > 0 {
                fmt_charge_work(budget, 1)?;
                let c = bytes[i];
                if in_str {
                    if c == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if c == b'"' {
                        in_str = false;
                    }
                } else if c == b'"' {
                    in_str = true;
                } else if c == b'{' {
                    brace_depth = brace_depth.checked_add(1).ok_or_else(|| {
                        fmt_resource_error(
                            budget,
                            BudgetError::overflow("format expression brace depth overflow"),
                        )
                    })?;
                } else if c == b'}' {
                    brace_depth -= 1;
                    if brace_depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            if brace_depth != 0 {
                return Err(FmtTemplateError::Invalid(
                    "unclosed `{` in format string (escape literal `{` as `{{`)".into(),
                ));
            }
            let raw_expr = template[expr_start..i].trim();
            if raw_expr.is_empty() {
                return Err(FmtTemplateError::Invalid(
                    "empty `{}` placeholder in format string; write `{expr}` inside braces".into(),
                ));
            }
            let mut owned_expr = String::new();
            fmt_push_str(budget, &mut owned_expr, raw_expr)?;
            fmt_push_piece(budget, &mut pieces, FmtPiece::Expr(owned_expr))?;
            i += 1; // consume `}`
        } else if bytes[i] == b'}' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                fmt_push_char(budget, &mut cur_lit, '}')?;
                i += 2;
                continue;
            }
            return Err(FmtTemplateError::Invalid(
                "unmatched `}` in format string (escape literal `}` as `}}`)".into(),
            ));
        } else {
            let ch = template[i..].chars().next().unwrap_or('\0');
            fmt_push_char(budget, &mut cur_lit, ch)?;
            i += ch.len_utf8();
        }
    }
    if !cur_lit.is_empty() {
        fmt_push_piece(budget, &mut pieces, FmtPiece::Lit(cur_lit))?;
    }
    Ok(pieces)
}

/// Compatibility entry point for callers which only need parsed pieces or a
/// string error.  Frontend paths with an invocation budget must use the
/// budget-aware entry point below.
pub fn parse_fmt_template(template: &str) -> Result<Vec<FmtPiece>, String> {
    parse_fmt_template_impl(template, None).map_err(fmt_error_message)
}

/// Parse and materialize a format template with shared invocation accounting.
/// String capacity growth and piece-vector growth are charged before their
/// respective reservations; scanner iterations consume the shared CTFE work
/// budget rather than receiving a fresh local allowance.
pub fn parse_fmt_template_with_budget(
    template: &str,
    budget: &InvocationBudget,
) -> Result<Vec<FmtPiece>, FmtTemplateError> {
    parse_fmt_template_impl(template, Some(budget))
}

// ============================================================================
// Pillar 3B: Compile-Time Validated Regex Compiler & Matcher (`@regex_match`, `@regex_find`)
// ============================================================================

#[derive(Debug, Clone)]
pub enum RegexNode {
    Empty,
    AnchorStart,
    AnchorEnd,
    AnyByte,
    Byte(u8),
    CharClass { bitmap: [u64; 4], negated: bool },
    Seq(Vec<RegexNode>),
    Alt(Box<RegexNode>, Box<RegexNode>),
    Repeat {
        inner: Box<RegexNode>,
        min: usize,
        max: Option<usize>,
    },
}

#[derive(Debug, Clone)]
pub struct CompiledRegex {
    pub root: RegexNode,
    /// Fast path classification for zero-overhead runtime lowering!
    pub fast_path: RegexFastPath,
}

#[derive(Debug, Clone)]
pub enum RegexFastPath {
    Exact(String),
    Prefix(String),
    Suffix(String),
    Substring(String),
    General,
}

fn regex_shape_error(pat: &str) -> Option<String> {
    if pat.len() > 512 {
        return Some("regex pattern exceeds 512-byte compile-time budget".into());
    }
    let mut depth = 0usize;
    let mut escaped = false;
    let mut in_class = false;
    for c in pat.bytes() {
        if escaped { escaped = false; continue; }
        if c == b'\\' { escaped = true; continue; }
        if c == b'[' { in_class = true; }
        if c == b']' { in_class = false; }
        if !in_class && c == b'(' { depth += 1; }
        if depth > 16 { return Some("regex group nesting exceeds 16".into()); }
        if !in_class && c == b')' { depth = depth.saturating_sub(1); }
    }
    None
}

pub fn compile_regex(pat: &str) -> Result<CompiledRegex, String> {
    if let Some(error) = regex_shape_error(pat) {
        return Err(error);
    }
    let bytes = pat.as_bytes();
    let mut pos = 0usize;
    let root = parse_regex_alt(bytes, &mut pos)?;
    if pos < bytes.len() {
        return Err(format!(
            "unexpected `{}` at byte offset {pos} in regex `{pat}`",
            bytes[pos] as char
        ));
    }
    let fast_path = classify_regex_fast_path(pat);
    Ok(CompiledRegex { root, fast_path })
}

/// Budget-aware regex compilation.  The parser's existing local shape checks
/// run first; the shared invocation charge then covers the parser vectors,
/// boxed nodes, and fast-path string before `compile_regex` allocates them.
/// Resource failures remain sticky and are distinguishable through
/// `InvocationBudget::failure()` by the frontend diagnostic mapper.
pub fn compile_regex_with_budget(
    pat: &str,
    budget: &InvocationBudget,
) -> Result<CompiledRegex, String> {
    if let Err(error) = budget.ensure_ok() {
        return Err(error.message);
    }
    if let Some(error) = regex_shape_error(pat) {
        return Err(error);
    }
    let charge = (|| -> Result<(), BudgetError> {
        // Each input byte can cause one parser step, and a character-class
        // range can cause at most 256 bitmap iterations.  Charge that complete
        // upper bound before the parser allocates or scans those ranges.
        let parser_work = pat
            .len()
            .max(1)
            .checked_mul(257)
            .ok_or_else(|| BudgetError::overflow("regex parser work overflow"))?;
        budget.charge_ctfe_work(parser_work)?;
        // A pattern byte can produce at most one atom.  Allow for a Vec slot,
        // a boxed node, and Vec growth for every possible atom, plus the
        // fast-path String.  All arithmetic is checked before compilation.
        let nodes = pat.len().checked_add(1).ok_or_else(|| {
            BudgetError::overflow("regex node count overflow")
        })?;
        let node_bytes = nodes
            .checked_mul(std::mem::size_of::<RegexNode>())
            .and_then(|bytes| bytes.checked_mul(6))
            .ok_or_else(|| BudgetError::overflow("regex parser allocation overflow"))?;
        let total = node_bytes
            .checked_add(pat.len())
            .ok_or_else(|| BudgetError::overflow("regex parser byte total overflow"))?;
        budget.charge_allocation_bytes(total)
    })();
    if let Err(error) = charge {
        budget.record_failure(error.clone());
        return Err(error.message);
    }
    compile_regex(pat)
}

fn is_plain_regex_literal_char(b: u8) -> bool {
    !matches!(
        b,
        b'.' | b'*' | b'+' | b'?' | b'[' | b']' | b'(' | b')' | b'|' | b'^' | b'$' | b'\\'
    )
}

fn classify_regex_fast_path(pat: &str) -> RegexFastPath {
    let b = pat.as_bytes();
    if b.len() >= 2
        && b[0] == b'^'
        && b[b.len() - 1] == b'$'
        && b[1..b.len() - 1].iter().copied().all(is_plain_regex_literal_char)
    {
        return RegexFastPath::Exact(pat[1..b.len() - 1].to_string());
    }
    if !b.is_empty() && b[0] == b'^' && b[1..].iter().copied().all(is_plain_regex_literal_char) {
        return RegexFastPath::Prefix(pat[1..].to_string());
    }
    if !b.is_empty()
        && b[b.len() - 1] == b'$'
        && b[..b.len() - 1].iter().copied().all(is_plain_regex_literal_char)
    {
        return RegexFastPath::Suffix(pat[..b.len() - 1].to_string());
    }
    if !b.is_empty() && b.iter().copied().all(is_plain_regex_literal_char) {
        return RegexFastPath::Substring(pat.to_string());
    }
    RegexFastPath::General
}

fn parse_regex_alt(bytes: &[u8], pos: &mut usize) -> Result<RegexNode, String> {
    let mut left = parse_regex_seq(bytes, pos)?;
    while *pos < bytes.len() && bytes[*pos] == b'|' {
        *pos += 1;
        let right = parse_regex_seq(bytes, pos)?;
        left = RegexNode::Alt(Box::new(left), Box::new(right));
    }
    Ok(left)
}

fn parse_regex_seq(bytes: &[u8], pos: &mut usize) -> Result<RegexNode, String> {
    let mut items = Vec::new();
    while *pos < bytes.len() && bytes[*pos] != b'|' && bytes[*pos] != b')' {
        let atom = parse_regex_atom(bytes, pos)?;
        let node = if *pos < bytes.len() {
            match bytes[*pos] {
                b'*' => {
                    if matches!(atom, RegexNode::AnchorStart | RegexNode::AnchorEnd) {
                        return Err("cannot apply `*` quantifier to `^` or `$` anchor".into());
                    }
                    *pos += 1;
                    RegexNode::Repeat {
                        inner: Box::new(atom),
                        min: 0,
                        max: None,
                    }
                }
                b'+' => {
                    if matches!(atom, RegexNode::AnchorStart | RegexNode::AnchorEnd) {
                        return Err("cannot apply `+` quantifier to `^` or `$` anchor".into());
                    }
                    *pos += 1;
                    RegexNode::Repeat {
                        inner: Box::new(atom),
                        min: 1,
                        max: None,
                    }
                }
                b'?' => {
                    if matches!(atom, RegexNode::AnchorStart | RegexNode::AnchorEnd) {
                        return Err("cannot apply `?` quantifier to `^` or `$` anchor".into());
                    }
                    *pos += 1;
                    RegexNode::Repeat {
                        inner: Box::new(atom),
                        min: 0,
                        max: Some(1),
                    }
                }
                _ => atom,
            }
        } else {
            atom
        };
        items.push(node);
    }
    match items.len() {
        0 => Ok(RegexNode::Empty),
        1 => Ok(items.pop().unwrap()),
        _ => Ok(RegexNode::Seq(items)),
    }
}

fn set_bitmap_byte(bm: &mut [u64; 4], b: u8) {
    bm[(b >> 6) as usize] |= 1u64 << (b & 63);
}

fn class_for_escape(esc: u8) -> Option<RegexNode> {
    let mut bm = [0u64; 4];
    match esc {
        b'd' | b'D' => {
            for c in b'0'..=b'9' {
                set_bitmap_byte(&mut bm, c);
            }
            Some(RegexNode::CharClass {
                bitmap: bm,
                negated: esc == b'D',
            })
        }
        b'w' | b'W' => {
            for c in b'a'..=b'z' {
                set_bitmap_byte(&mut bm, c);
            }
            for c in b'A'..=b'Z' {
                set_bitmap_byte(&mut bm, c);
            }
            for c in b'0'..=b'9' {
                set_bitmap_byte(&mut bm, c);
            }
            set_bitmap_byte(&mut bm, b'_');
            Some(RegexNode::CharClass {
                bitmap: bm,
                negated: esc == b'W',
            })
        }
        b's' | b'S' => {
            for c in [b' ', b'\t', b'\n', b'\r', 0x0B, 0x0C] {
                set_bitmap_byte(&mut bm, c);
            }
            Some(RegexNode::CharClass {
                bitmap: bm,
                negated: esc == b'S',
            })
        }
        _ => None,
    }
}

fn parse_escaped_byte(esc: u8) -> u8 {
    match esc {
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'0' => 0,
        other => other,
    }
}

fn parse_regex_atom(bytes: &[u8], pos: &mut usize) -> Result<RegexNode, String> {
    let b = bytes[*pos];
    match b {
        b'*' | b'+' | b'?' => Err(format!(
            "dangling quantifier `{}` at byte offset {pos} with no preceding atom",
            b as char
        )),
        b']' => Err(format!("unmatched `]` at byte offset {pos}")),
        b'^' => {
            *pos += 1;
            Ok(RegexNode::AnchorStart)
        }
        b'$' => {
            *pos += 1;
            Ok(RegexNode::AnchorEnd)
        }
        b'.' => {
            *pos += 1;
            Ok(RegexNode::AnyByte)
        }
        b'(' => {
            *pos += 1;
            let inner = parse_regex_alt(bytes, pos)?;
            if *pos >= bytes.len() || bytes[*pos] != b')' {
                return Err("unclosed `(` in regular expression".into());
            }
            *pos += 1;
            Ok(inner)
        }
        b'[' => {
            *pos += 1;
            if *pos >= bytes.len() {
                return Err("unclosed `[` character class in regular expression".into());
            }
            let negated = if bytes[*pos] == b'^' {
                *pos += 1;
                true
            } else {
                false
            };
            let mut bm = [0u64; 4];
            let mut any = false;
            while *pos < bytes.len() && (bytes[*pos] != b']' || !any) {
                any = true;
                let start_b = if bytes[*pos] == b'\\' {
                    *pos += 1;
                    if *pos >= bytes.len() {
                        return Err("trailing `\\` inside `[...]` character class".into());
                    }
                    let eb = bytes[*pos];
                    *pos += 1;
                    if let Some(RegexNode::CharClass {
                        bitmap: sub,
                        negated: false,
                    }) = class_for_escape(eb)
                    {
                        for k in 0..4 {
                            bm[k] |= sub[k];
                        }
                        continue;
                    }
                    parse_escaped_byte(eb)
                } else {
                    let c = bytes[*pos];
                    *pos += 1;
                    c
                };
                if *pos + 1 < bytes.len() && bytes[*pos] == b'-' && bytes[*pos + 1] != b']' {
                    *pos += 1; // `-`
                    let end_b = if bytes[*pos] == b'\\' {
                        *pos += 1;
                        if *pos >= bytes.len() {
                            return Err("trailing `\\` inside `[...]` range".into());
                        }
                        let eb = bytes[*pos];
                        *pos += 1;
                        parse_escaped_byte(eb)
                    } else {
                        let c = bytes[*pos];
                        *pos += 1;
                        c
                    };
                    if start_b > end_b {
                        return Err(format!(
                            "inverted character range `{}-{}` in `[...]`",
                            start_b as char, end_b as char
                        ));
                    }
                    for c in start_b..=end_b {
                        set_bitmap_byte(&mut bm, c);
                    }
                } else {
                    set_bitmap_byte(&mut bm, start_b);
                }
            }
            if *pos >= bytes.len() || bytes[*pos] != b']' {
                return Err("unclosed `[` character class in regular expression".into());
            }
            *pos += 1;
            Ok(RegexNode::CharClass {
                bitmap: bm,
                negated,
            })
        }
        b'\\' => {
            *pos += 1;
            if *pos >= bytes.len() {
                return Err("trailing `\\` at end of regular expression".into());
            }
            let esc = bytes[*pos];
            *pos += 1;
            if let Some(cls) = class_for_escape(esc) {
                Ok(cls)
            } else {
                Ok(RegexNode::Byte(parse_escaped_byte(esc)))
            }
        }
        lit => {
            *pos += 1;
            Ok(RegexNode::Byte(lit))
        }
    }
}

impl CompiledRegex {
    pub fn is_match(&self, text: &str) -> bool {
        self.find_first(text) >= 0
    }

    pub fn find_first(&self, text: &str) -> i64 {
        let (graph, entry) = regex_nfa(&self.root);
        match self.find_first_in_graph(&graph, entry, text, None) {
            Ok(value) => value,
            Err(_) => unreachable!("infallible regex matching failed"),
        }
    }

    fn find_first_in_graph(
        &self,
        graph: &[Vec<Edge>],
        entry: usize,
        text: &str,
        budget: Option<&InvocationBudget>,
    ) -> Result<i64, BudgetError> {
        if let Some(budget) = budget {
            budget.ensure_ok()?;
            // This prepass inspects the graph shape; charge it before reading
            // the graph and before allocating either state array.
            budget.charge_ctfe_work(graph.len())?;
        }
        let mut scan_work = 0usize;
        for edges in graph {
            let next = scan_work
                .checked_add(edges.len())
                .and_then(|value| value.checked_add(1));
            scan_work = match next {
                Some(value) => value,
                None => {
                    let error = BudgetError::overflow("regex scan work overflow");
                    if let Some(budget) = budget {
                        budget.record_failure(error.clone());
                    }
                    return Err(error);
                }
            };
        }

        let mut cur = if budget.is_some() {
            let mut values = Vec::new();
            values.try_reserve_exact(graph.len()).map_err(|_| {
                let error = BudgetError::allocation_failed("cannot reserve regex state array");
                if let Some(budget) = budget {
                    budget.record_failure(error.clone());
                }
                error
            })?;
            values.resize(graph.len(), 0);
            values
        } else {
            vec![0usize; graph.len()]
        };
        let mut nxt = if budget.is_some() {
            let mut values = Vec::new();
            values.try_reserve_exact(graph.len()).map_err(|_| {
                let error = BudgetError::allocation_failed("cannot reserve regex state array");
                if let Some(budget) = budget {
                    budget.record_failure(error.clone());
                }
                error
            })?;
            values.resize(graph.len(), 0);
            values
        } else {
            cur.clone()
        };
        let mut best = usize::MAX;
        let bs = text.as_bytes();
        for p in 0..=bs.len() {
            if let Some(budget) = budget {
                budget.charge_ctfe_work(1)?;
            }
            if cur[entry] == 0 { cur[entry] = p + 1; }
            let mut changed = true;
            while changed {
                if let Some(budget) = budget {
                    // Every closure iteration scans all states and edges.
                    budget.charge_ctfe_work(scan_work)?;
                }
                changed = false;
                for (i, edges) in graph.iter().enumerate() {
                    if cur[i] == 0 { continue; }
                    for e in edges {
                        let dest = match e {
                            Edge::Eps(k) => *k,
                            Edge::Start(k) if p == 0 => *k,
                            Edge::End(k) if p == bs.len() => *k,
                            _ => continue
                        };
                        if cur[dest] == 0 || cur[i] < cur[dest] {
                            cur[dest] = cur[i]; changed = true;
                        }
                    }
                }
            }
            if cur[0] > 0 { best = best.min(cur[0] - 1); }
            if p == bs.len() { break; }
            if let Some(budget) = budget {
                budget.charge_ctfe_work(scan_work)?;
            }
            for (i,edges) in graph.iter().enumerate() {
                if cur[i] == 0 { continue; }
                for e in edges {
                    if let Edge::Byte(atom, dest) = e {
                        let c = bs[p];
                        let hit = match atom {
                            RegexNode::AnyByte => c != b'\n',
                            RegexNode::Byte(b) => c == *b,
                            RegexNode::CharClass { bitmap, negated } => (((bitmap[(c >> 6) as usize] >> (c & 63)) & 1) != 0) ^ *negated,
                            _ => false
                        };
                        if hit && (nxt[*dest] == 0 || cur[i] < nxt[*dest]) { nxt[*dest] = cur[i]; }
                    }
                }
            }
            std::mem::swap(&mut cur, &mut nxt);
            if let Some(budget) = budget {
                budget.charge_ctfe_work(graph.len())?;
            }
            nxt.fill(0);
        }
        Ok(if best == usize::MAX { -1 } else { best as i64 })
    }

    /// Match with the invocation's shared allocation and CTFE counters.  NFA
    /// bounds, lowering work, and temporary allocations are charged before
    /// lowering; matcher scan batches are then charged before each batch.
    pub fn find_first_with_budget(
        &self,
        text: &str,
        budget: &InvocationBudget,
    ) -> Result<i64, BudgetError> {
        budget.ensure_ok()?;
        let bounds = regex_nfa_bounds(&self.root, budget)?;
        let charge = (|| -> Result<(), BudgetError> {
            // The bounds walk and the legacy lowering are separate passes.
            // Include one operation per recursive build/state/edge plus the
            // initial graph allocation in the lowering allowance.
            let build_work = bounds
                .work
                .checked_add(bounds.states)
                .and_then(|value| value.checked_add(bounds.edges))
                .and_then(|value| value.checked_add(1))
                .ok_or_else(|| BudgetError::overflow("regex lowering work overflow"))?;
            budget.charge_ctfe_work(build_work)?;

            // Outer Vec growth, inner edge Vec growth, cloned Byte nodes, and
            // the two `usize` state arrays are all bounded before any of them
            // is allocated by `regex_nfa` or the matcher.
            let state_slot_bytes = std::mem::size_of::<Vec<Edge>>()
                .checked_mul(2)
                .ok_or_else(|| BudgetError::overflow("regex state slot size overflow"))?;
            let edge_slot_bytes = std::mem::size_of::<Edge>()
                .checked_mul(2)
                .ok_or_else(|| BudgetError::overflow("regex edge slot size overflow"))?;
            let graph_states = bounds
                .states
                .checked_mul(state_slot_bytes)
                .ok_or_else(|| BudgetError::overflow("regex state allocation overflow"))?;
            let graph_edges = bounds
                .edges
                .checked_mul(edge_slot_bytes)
                .ok_or_else(|| BudgetError::overflow("regex edge allocation overflow"))?;
            let cloned_nodes = bounds
                .edges
                .checked_mul(std::mem::size_of::<RegexNode>())
                .ok_or_else(|| BudgetError::overflow("regex node clone overflow"))?;
            let arrays = bounds
                .states
                .checked_mul(std::mem::size_of::<usize>())
                .and_then(|n| n.checked_mul(2))
                .ok_or_else(|| BudgetError::overflow("regex state array overflow"))?;
            let total = graph_states
                .checked_add(graph_edges)
                .and_then(|n| n.checked_add(cloned_nodes))
                .and_then(|n| n.checked_add(arrays))
                .ok_or_else(|| BudgetError::overflow("regex allocation total overflow"))?;
            budget.charge_allocation_bytes(total)
        })();
        if let Err(error) = charge {
            budget.record_failure(error.clone());
            return Err(error);
        }
        let (graph, entry) = regex_nfa(&self.root);
        self.find_first_in_graph(&graph, entry, text, Some(budget))
    }

    pub fn is_match_with_budget(
        &self,
        text: &str,
        budget: &InvocationBudget,
    ) -> Result<bool, BudgetError> {
        Ok(self.find_first_with_budget(text, budget)? >= 0)
    }
}

// ============================================================================
// Pillar 3C: `@perfect_hash` Collision-Free Keyword Table Synthesizer
// ============================================================================

#[derive(Debug, Clone)]
pub struct PerfectHashPlan {
    pub seed: u64,
    pub table_bits: u32,
    /// `slots[bucket] = Some(keyword_index)`
    pub slots: Vec<Option<usize>>,
}

pub fn fnv1a_seeded(s: &str, seed: u64) -> u64 {
    let mut h = seed;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001B3);
    }
    h ^ (h >> 32)
}

/// Errors from perfect-hash synthesis.  Resource errors are kept distinct so
/// the frontend can emit E0905 instead of remapping them to E0404.
#[derive(Debug)]
pub enum PerfectHashError {
    Invalid(String),
    Resource(BudgetError),
}

impl From<String> for PerfectHashError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

impl From<&str> for PerfectHashError {
    fn from(message: &str) -> Self {
        Self::Invalid(message.to_string())
    }
}

/// Validate the caller-provided key slice before the duplicate-key prepass.
/// The count check is deliberately first: it does not inspect any key and
/// therefore also bounds work for a slice with a duplicate at its end.
pub fn validate_perfect_hash_keys(
    keys: &[String],
    limits: &InvocationBudgetLimits,
) -> Result<(), BudgetError> {
    validate_perfect_hash_keys_impl(keys, limits, None)
}

fn validate_perfect_hash_keys_impl(
    keys: &[String],
    limits: &InvocationBudgetLimits,
    budget: Option<&InvocationBudget>,
) -> Result<(), BudgetError> {
    let result: Result<(), BudgetError> = (|| {
        if let Some(budget) = budget {
            budget.ensure_ok()?;
        }
        // The count check is deliberately first: it does not inspect any key
        // and therefore bounds work for a slice with a duplicate at its end.
        if keys.len() > limits.perfect_hash_keys {
            return Err(BudgetError::new(
                BudgetErrorKind::PerfectHashKeys,
                format!(
                    "@perfect_hash key count {} exceeds the {} limit",
                    keys.len(), limits.perfect_hash_keys
                ),
            ));
        }
        let mut total = 0u64;
        for key in keys {
            if let Some(budget) = budget {
                budget.charge_ctfe_work(1)?;
            }
            let len = u64::try_from(key.len())
                .map_err(|_| BudgetError::overflow("perfect-hash key length does not fit u64"))?;
            total = total.checked_add(len).ok_or_else(|| {
                BudgetError::overflow("perfect-hash aggregate key byte count overflow")
            })?;
            if total > limits.perfect_hash_key_bytes {
                return Err(BudgetError::new(
                    BudgetErrorKind::PerfectHashKeyBytes,
                    format!(
                        "@perfect_hash aggregate key bytes exceed the {} byte limit",
                        limits.perfect_hash_key_bytes
                    ),
                ));
            }
        }
        Ok(())
    })();
    if let (Some(budget), Err(error)) = (budget, &result) {
        budget.record_failure(error.clone());
    }
    result
}

fn perfect_hash_resource(
    budget: Option<&InvocationBudget>,
    error: BudgetError,
) -> PerfectHashError {
    if let Some(budget) = budget {
        budget.record_failure(error.clone());
    }
    PerfectHashError::Resource(error)
}

fn perfect_hash_charge_allocation(
    budget: Option<&InvocationBudget>,
    elements: usize,
    element_bytes: usize,
) -> Result<(), PerfectHashError> {
    if let Some(budget) = budget {
        budget
            .charge_allocation(elements, element_bytes)
            .map_err(|error| {
                budget.record_failure(error.clone());
                PerfectHashError::Resource(error)
            })?;
    }
    Ok(())
}

fn perfect_hash_charge_work(
    budget: Option<&InvocationBudget>,
    amount: usize,
) -> Result<(), PerfectHashError> {
    if let Some(budget) = budget {
        budget
            .charge_ctfe_work(amount)
            .map_err(|error| {
                budget.record_failure(error.clone());
                PerfectHashError::Resource(error)
            })?;
    }
    Ok(())
}

fn synthesize_perfect_hash_impl(
    keys: &[String],
    budget: Option<&InvocationBudget>,
) -> Result<PerfectHashPlan, PerfectHashError> {
    if keys.is_empty() {
        return Err("`@perfect_hash(...)` requires at least 1 static string key".into());
    }
    // This is the existing table-synthesis capacity, not the invocation's
    // resource ceiling.  Keep it as an ordinary semantic error, but reject it
    // before the duplicate prepass so an oversized caller slice is never
    // walked merely to discover the old capacity limit.
    if keys.len() > 64 {
        return Err("@perfect_hash supports up to 64 keys per table".into());
    }
    // The budgeted duplicate prepass is allocation-free: comparing borrowed
    // keys avoids HashSet bucket storage that is difficult to bound exactly.
    // The legacy path retains its original HashSet implementation.
    if budget.is_some() {
        for (index, key) in keys.iter().enumerate() {
            for previous in &keys[..index] {
                perfect_hash_charge_work(budget, 1)?;
                if previous == key {
                    return Err(format!("duplicate key `\"{key}\"` in `@perfect_hash(...)`").into());
                }
            }
        }
    } else {
        let mut seen = HashSet::new();
        for key in keys {
            if !seen.insert(key.as_str()) {
                return Err(format!("duplicate key `\"{key}\"` in `@perfect_hash(...)`").into());
            }
        }
    }
    let n = keys.len();
    let min_cap = n
        .checked_mul(2)
        .ok_or_else(|| {
            perfect_hash_resource(
                budget,
                BudgetError::overflow("perfect-hash capacity overflow"),
            )
        })?
        .next_power_of_two()
        .max(4);
    for extra_shift in 0u32..=3 {
        let cap = min_cap << extra_shift;
        if cap > 512 { break; }
        let table_bits = cap.trailing_zeros();
        let mask = cap - 1;
        let mut seed = 0xCBF2_9CE4_8422_2325u64;
        for _attempt in 0..4096 {
            let attempt_work = cap
                .checked_add(keys.len())
                .and_then(|value| value.checked_add(1))
                .ok_or_else(|| {
                    perfect_hash_resource(
                        budget,
                        BudgetError::overflow("perfect-hash attempt work overflow"),
                    )
                })?;
            // Initialize the table and perform its slot checks only after the
            // corresponding CTFE work has been accepted.
            perfect_hash_charge_work(budget, attempt_work)?;
            perfect_hash_charge_allocation(
                budget,
                cap,
                std::mem::size_of::<Option<usize>>(),
            )?;
            let mut slots = if budget.is_some() {
                let mut values = Vec::new();
                values.try_reserve_exact(cap).map_err(|_| {
                    perfect_hash_resource(
                        budget,
                        BudgetError::allocation_failed("cannot allocate perfect-hash table"),
                    )
                })?;
                values.resize(cap, None);
                values
            } else {
                vec![None; cap]
            };
            let mut ok = true;
            for (idx, k) in keys.iter().enumerate() {
                perfect_hash_charge_work(budget, k.len().max(1))?;
                let h = fnv1a_seeded(k, seed);
                let bucket = (h as usize) & mask;
                if slots[bucket].is_some() {
                    ok = false;
                    break;
                }
                slots[bucket] = Some(idx);
            }
            if ok {
                return Ok(PerfectHashPlan {
                    seed,
                    table_bits,
                    slots,
                });
            }
            seed = seed
                .wrapping_add(0x9E37_79B9_7F4A_7C15)
                .wrapping_mul(0xBF58_476D_1CE4_E5B9);
        }
    }
    Err("failed to synthesize collision-free `@perfect_hash` table".into())
}

/// Budget-aware entry point used by the frontend.  Validation happens before
/// either the legacy capacity check or duplicate detection.
pub fn synthesize_perfect_hash_with_budget(
    keys: &[String],
    budget: &InvocationBudget,
) -> Result<PerfectHashPlan, PerfectHashError> {
    if let Err(error) = budget.ensure_ok() {
        return Err(PerfectHashError::Resource(error));
    }
    if let Err(error) = validate_perfect_hash_keys_impl(keys, &budget.limits(), Some(budget)) {
        return Err(PerfectHashError::Resource(error));
    }
    synthesize_perfect_hash_impl(keys, Some(budget))
}

/// Compatibility entry point for callers which only need a plan or a string
/// error.  New frontend code must use the budget-aware entry point above.
pub fn synthesize_perfect_hash(keys: &[String]) -> Result<PerfectHashPlan, String> {
    synthesize_perfect_hash_impl(keys, None).map_err(|error| match error {
        PerfectHashError::Invalid(message) => message,
        PerfectHashError::Resource(error) => error.message,
    })
}

// ============================================================================
// Pillar 2: `@derive(Eq, Ord, Hash, Default, Debug, Binary)` Code Synthesizer
// ============================================================================

pub const SUPPORTED_DERIVES: &[&str] = &["Eq", "Ord", "Hash", "Default", "Debug", "Binary"];

fn format_impl_header(
    trait_name: Option<&str>,
    type_name: &str,
    gparams: &[GenericParam],
    extra_bound: Option<&str>,
) -> String {
    if gparams.is_empty() {
        return match trait_name {
            Some(tr) => format!("impl {tr} for {type_name}"),
            None => format!("impl {type_name}"),
        };
    }
    let mut decls = Vec::new();
    let mut args = Vec::new();
    for gp in gparams {
        match gp {
            GenericParam::TypeParam { name, bounds } => {
                args.push(name.clone());
                let mut bnames: Vec<String> = bounds.iter().map(|b| b.trait_name.clone()).collect();
                if let Some(eb) = extra_bound {
                    if !bnames.iter().any(|x| x == eb) {
                        bnames.push(eb.to_string());
                    }
                }
                if bnames.is_empty() {
                    decls.push(name.clone());
                } else {
                    decls.push(format!("{name}: {}", bnames.join(" + ")));
                }
            }
            GenericParam::ConstParam { name, ty } => {
                args.push(name.clone());
                let tstr = match ty {
                    Type::Bool => "bool",
                    _ => "int",
                };
                decls.push(format!("const {name}: {tstr}"));
            }
        }
    }
    let dp = decls.join(", ");
    let ap = args.join(", ");
    match trait_name {
        Some(tr) => format!("impl[{dp}] {tr} for {type_name}[{ap}]"),
        None => format!("impl[{dp}] {type_name}[{ap}]"),
    }
}

pub fn synthesize_struct_derive_source(
    type_name: &str,
    gparams: &[GenericParam],
    fields: &[(String, String, Option<Type>)], // (field_name, field_type_src, concrete_type_opt)
    derive_name: &str,
) -> Result<String, String> {
    match derive_name {
        "Eq" => {
            let hdr = format_impl_header(Some("Eq"), type_name, gparams, Some("Eq"));
            let mut conds = Vec::new();
            for (fname, _, cty) in fields {
                let expr = match cty {
                    Some(Type::Int(_) | Type::BitInt { .. } | Type::Bool | Type::Float(_) | Type::F32) => {
                        format!("self.{fname} == other.{fname}")
                    }
                    Some(Type::Str) => format!("str_eq(self.{fname}, other.{fname})"),
                    _ => format!("self.{fname}.eq(other.{fname})"),
                };
                conds.push(expr);
            }
            let body_expr = if conds.is_empty() {
                "true".to_string()
            } else {
                conds.join(" and ")
            };
            Ok(format!(
                "{hdr} {{\n    fn eq(self, other: Self) -> bool {{\n        return {body_expr}\n    }}\n}}\n"
            ))
        }
        "Ord" => {
            let hdr = format_impl_header(Some("Ord"), type_name, gparams, Some("Ord"));
            let mut body = String::new();
            for (i, (fname, _, cty)) in fields.iter().enumerate() {
                let cv = format!("__c{i}");
                let step = match cty {
                    Some(Type::Int(_) | Type::BitInt { .. }) => format!(
                        "        if self.{fname} < other.{fname} {{ return -1 }}\n        if self.{fname} > other.{fname} {{ return 1 }}\n"
                    ),
                    Some(Type::Bool) => format!(
                        "        if not self.{fname} and other.{fname} {{ return -1 }}\n        if self.{fname} and not other.{fname} {{ return 1 }}\n"
                    ),
                    _ => format!(
                        "        let {cv} = self.{fname}.cmp(other.{fname})\n        if {cv} != 0 {{ return {cv} }}\n"
                    ),
                };
                body.push_str(&step);
            }
            body.push_str("        return 0\n");
            Ok(format!(
                "{hdr} {{\n    fn cmp(self, other: Self) -> int {{\n{body}    }}\n}}\n"
            ))
        }
        "Hash" => {
            let hdr = format_impl_header(Some("Hash"), type_name, gparams, Some("Hash"));
            let mut body = String::from("        let mut __h = -3750763034362895579\n");
            for (fname, _, cty) in fields {
                let hv = match cty {
                    Some(Type::Int(_) | Type::BitInt { .. }) => format!("@int_cast(int, self.{fname})"),
                    Some(Type::Bool) => format!("@select(self.{fname}, 1, 0)"),
                    Some(Type::Str) => format!("str_hash64(self.{fname})"),
                    _ => format!("self.{fname}.hash()"),
                };
                body.push_str(&format!(
                    "        __h = @wrap_mul(__h ^ ({hv}), 1099511628211)\n"
                ));
            }
            body.push_str("        return __h ^ (__h >> 32)\n");
            Ok(format!("{hdr} {{\n    fn hash(self) -> int {{\n{body}    }}\n}}\n"))
        }
        "Default" => {
            let hdr = format_impl_header(Some("Default"), type_name, gparams, Some("Default"));
            let mut inits = Vec::new();
            for (fname, fty_src, cty) in fields {
                let dv = match cty {
                    Some(Type::Int(_) | Type::BitInt { .. }) => "0".to_string(),
                    Some(Type::Float(_) | Type::F32) => "0.0".to_string(),
                    Some(Type::Bool) => "false".to_string(),
                    Some(Type::Str) => "\"\"".to_string(),
                    _ => format!("{fty_src}::default()"),
                };
                inits.push(format!("{fname}: {dv}"));
            }
            let ctor_ty = if gparams.is_empty() {
                type_name.to_string()
            } else {
                let ap: Vec<&str> = gparams.iter().map(|g| g.name()).collect();
                format!("{type_name}[{}]", ap.join(", "))
            };
            Ok(format!(
                "{hdr} {{\n    fn default() -> Self {{\n        return new {ctor_ty} {{ {} }}\n    }}\n}}\n",
                inits.join(", ")
            ))
        }
        "Debug" => {
            let hdr = format_impl_header(Some("Debug"), type_name, gparams, None);
            let mut prints = format!("        print(\"{type_name} {{ \")\n");
            for (i, (fname, _, cty)) in fields.iter().enumerate() {
                let prefix = if i == 0 {
                    format!("{fname}: ")
                } else {
                    format!(", {fname}: ")
                };
                prints.push_str(&format!("        print(\"{prefix}\")\n"));
                match cty {
                    Some(Type::Int(_) | Type::BitInt { .. } | Type::Bool | Type::Float(_) | Type::F32 | Type::Str) => {
                        prints.push_str(&format!("        print(self.{fname})\n"));
                    }
                    _ => {
                        prints.push_str(&format!("        print(\"<\")\n        print(\"{fname}\")\n        print(\">\")\n"));
                    }
                }
            }
            prints.push_str("        println(\" }\")\n");
            Ok(format!(
                "{hdr} {{\n    fn debug_name(self) -> str {{\n        return \"{type_name}\"\n    }}\n    fn print_debug(self) {{\n{prints}    }}\n}}\n"
            ))
        }
        "Binary" => {
            let hdr = format_impl_header(Some("Binary"), type_name, gparams, None);
            let mut csum = String::from("        let mut __acc = 0\n");
            for (i, (fname, _, cty)) in fields.iter().enumerate() {
                let salt = (i as i64 + 1).wrapping_mul(0x517C_C1B7_2722_0A95u64 as i64);
                match cty {
                    Some(Type::Int(_) | Type::BitInt { .. }) => {
                        csum.push_str(&format!(
                            "        __acc = @wrap_add(__acc, @wrap_mul(@int_cast(int, self.{fname}), {salt}))\n"
                        ));
                    }
                    Some(Type::Bool) => {
                        csum.push_str(&format!(
                            "        __acc = @wrap_add(__acc, @select(self.{fname}, {salt}, 0))\n"
                        ));
                    }
                    Some(Type::Str) => {
                        csum.push_str(&format!(
                            "        __acc = @wrap_add(__acc, str_hash64(self.{fname}))\n"
                        ));
                    }
                    _ => {}
                }
            }
            csum.push_str("        return __acc\n");
            let ctor_ty = if gparams.is_empty() {
                type_name.to_string()
            } else {
                let ap: Vec<&str> = gparams.iter().map(|g| g.name()).collect();
                format!("{type_name}[{}]", ap.join(", "))
            };
            Ok(format!(
                "{hdr} {{\n    fn wire_size() -> int {{\n        return @size_of({ctor_ty})\n    }}\n    fn wire_checksum(self) -> int {{\n{csum}    }}\n}}\n"
            ))
        }
        other => Err(format!(
            "unsupported `@derive({other})`; supported derives are: {}",
            SUPPORTED_DERIVES.join(", ")
        )),
    }
}

pub fn synthesize_enum_derive_source(
    enum_name: &str,
    adt_opt: Option<&AdtDef>,
    c_variants_opt: Option<&[(String, i64)]>,
    derive_name: &str,
) -> Result<String, String> {
    if let Some(c_vars) = c_variants_opt {
        return match derive_name {
            "Eq" => Ok(format!(
                "impl Eq for {enum_name} {{\n    fn eq(self, other: Self) -> bool {{\n        return self == other\n    }}\n}}\n"
            )),
            "Ord" => Ok(format!(
                "impl Ord for {enum_name} {{\n    fn cmp(self, other: Self) -> int {{\n        let a = @variant_tag(self)\n        let b = @variant_tag(other)\n        if a < b {{ return -1 }}\n        if a > b {{ return 1 }}\n        return 0\n    }}\n}}\n"
            )),
            "Hash" => Ok(format!(
                "impl Hash for {enum_name} {{\n    fn hash(self) -> int {{\n        return @wrap_mul(@variant_tag(self) ^ 1469598103934665603, 1099511628211)\n    }}\n}}\n"
            )),
            "Default" => {
                let Some((first_v, _)) = c_vars.first() else {
                    return Err(format!("cannot `@derive(Default)` on empty enum `{enum_name}`"));
                };
                Ok(format!(
                    "impl Default for {enum_name} {{\n    fn default() -> Self {{\n        return {enum_name}::{first_v}\n    }}\n}}\n"
                ))
            }
            "Debug" => {
                let mut arms = String::new();
                for (vname, _) in c_vars {
                    arms.push_str(&format!(
                        "            {enum_name}::{vname} => \"{enum_name}::{vname}\",\n"
                    ));
                }
                Ok(format!(
                    "impl Debug for {enum_name} {{\n    fn debug_name(self) -> str {{\n        return match self {{\n{arms}        }}\n    }}\n    fn print_debug(self) {{\n        println(self.debug_name())\n    }}\n}}\n"
                ))
            }
            "Binary" => Ok(format!(
                "impl Binary for {enum_name} {{\n    fn wire_size() -> int {{\n        return 8\n    }}\n    fn wire_checksum(self) -> int {{\n        return @variant_tag(self)\n    }}\n}}\n"
            )),
            other => Err(format!(
                "unsupported `@derive({other})`; supported derives are: {}",
                SUPPORTED_DERIVES.join(", ")
            )),
        };
    }

    let Some(adt) = adt_opt else {
        return Err(format!("unknown enum `{enum_name}` in `@derive`"));
    };
    match derive_name {
        "Eq" => {
            let mut arms = String::new();
            for v in &adt.variants {
                if v.payload_tys.is_empty() {
                    arms.push_str(&format!(
                        "            {enum_name}::{} => @variant_tag(other) == {},\n",
                        v.name, v.tag
                    ));
                } else {
                    let lhs_binds: Vec<String> =
                        (0..v.payload_tys.len()).map(|i| format!("__a{i}")).collect();
                    let rhs_binds: Vec<String> =
                        (0..v.payload_tys.len()).map(|i| format!("__b{i}")).collect();
                    let mut eqs = Vec::new();
                    for (i, fty) in v.payload_tys.iter().enumerate() {
                        let cmp_e = match fty {
                            Type::Str => format!("str_eq(__a{i}, __b{i})"),
                            Type::Int(_) | Type::BitInt { .. } | Type::Bool | Type::Float(_) | Type::F32 => {
                                format!("__a{i} == __b{i}")
                            }
                            _ => format!("__a{i}.eq(__b{i})"),
                        };
                        eqs.push(cmp_e);
                    }
                    arms.push_str(&format!(
                        "            {enum_name}::{}({}) => match other {{ {enum_name}::{}({}) => {}, _ => false }},\n",
                        v.name,
                        lhs_binds.join(", "),
                        v.name,
                        rhs_binds.join(", "),
                        eqs.join(" and ")
                    ));
                }
            }
            Ok(format!(
                "impl Eq for {enum_name} {{\n    fn eq(self, other: Self) -> bool {{\n        return match self {{\n{arms}        }}\n    }}\n}}\n"
            ))
        }
        "Ord" => {
            let mut arms = String::new();
            for v in &adt.variants {
                if v.payload_tys.is_empty() {
                    arms.push_str(&format!("{enum_name}::{} => 0,\n", v.name));
                    continue;
                }
                let left = (0..v.payload_tys.len()).map(|i| format!("__a{i}")).collect::<Vec<_>>();
                let right = (0..v.payload_tys.len()).map(|i| format!("__b{i}")).collect::<Vec<_>>();
                let mut result = "0".to_string();
                for (i,ty) in v.payload_tys.iter().enumerate().rev() {
                    result = match ty {
                        Type::Int(_) | Type::BitInt { .. } | Type::Float(_) | Type::F32 =>
                            format!("@select(__a{i} < __b{i}, -1, @select(__a{i} > __b{i}, 1, {result}))"),
                        Type::Bool =>
                            format!("@select(not __a{i} and __b{i}, -1, @select(__a{i} and not __b{i}, 1, {result}))"),
                        _ => format!("@select(__a{i}.cmp(__b{i}) != 0, __a{i}.cmp(__b{i}), {result})")
                    };
                }
                arms.push_str(&format!("{enum_name}::{}({}) => match other {{ {enum_name}::{}({}) => {result}, _ => 0 }},\n",v.name,left.join(", "),v.name,right.join(", ")));
            }
            Ok(format!("impl Ord for {enum_name} {{\nfn cmp(self, other: Self) -> int {{\nlet a = @variant_tag(self)\nlet b = @variant_tag(other)\nif a < b {{ return -1 }}\nif a > b {{ return 1 }}\nreturn match self {{\n{arms}}}\n}}\n}}\n"))
        }
        "Hash" => {
            let mut arms = String::new();
            for v in &adt.variants {
                if v.payload_tys.is_empty() {
                    let h = (v.tag + 1).wrapping_mul(0x517C_C1B7_2722_0A95u64 as i64);
                    arms.push_str(&format!("            {enum_name}::{} => {h},\n", v.name));
                } else {
                    let binds: Vec<String> =
                        (0..v.payload_tys.len()).map(|i| format!("__x{i}")).collect();
                    let mut expr = format!("{}", (v.tag + 1).wrapping_mul(1099511628211));
                    for (i, fty) in v.payload_tys.iter().enumerate() {
                        let part = match fty {
                            Type::Int(_) | Type::BitInt { .. } => format!("@int_cast(int, __x{i})"),
                            Type::Bool => format!("@select(__x{i}, 1, 0)"),
                            Type::Str => format!("str_hash64(__x{i})"),
                            _ => format!("__x{i}.hash()"),
                        };
                        expr = format!("@wrap_mul(({expr}) ^ ({part}), 1099511628211)");
                    }
                    arms.push_str(&format!(
                        "            {enum_name}::{}({}) => {expr},\n",
                        v.name,
                        binds.join(", ")
                    ));
                }
            }
            Ok(format!(
                "impl Hash for {enum_name} {{\n    fn hash(self) -> int {{\n        return match self {{\n{arms}        }}\n    }}\n}}\n"
            ))
        }
        "Default" => {
            let Some(v0) = adt.variants.first() else {
                return Err(format!("cannot `@derive(Default)` on empty enum `{enum_name}`"));
            };
            let mut values = Vec::new();
            for t in &v0.payload_tys {
                values.push(match t {
                    Type::Int(_) | Type::BitInt { .. } => "0".into(),
                    Type::Bool => "false".into(),
                    Type::Float(_) | Type::F32 => "0.0".into(),
                    Type::Str => "\"\"".into(),
                    _ => format!("{}::default()", t.display())
                });
            }
            let payload = if values.is_empty() { String::new() } else { format!("({})", values.join(", ")) };
            Ok(format!(
                "impl Default for {enum_name} {{\n    fn default() -> Self {{\n        return {enum_name}::{}{payload}\n    }}\n}}\n",
                v0.name
            ))
        }
        "Debug" => {
            let mut arms = String::new();
            for v in &adt.variants {
                if v.payload_tys.is_empty() {
                    arms.push_str(&format!(
                        "            {enum_name}::{} => \"{enum_name}::{}\",\n",
                        v.name, v.name
                    ));
                } else {
                    let wilds: Vec<&str> = (0..v.payload_tys.len()).map(|_| "_").collect();
                    arms.push_str(&format!(
                        "            {enum_name}::{}({}) => \"{enum_name}::{}\",\n",
                        v.name,
                        wilds.join(", "),
                        v.name
                    ));
                }
            }
            Ok(format!(
                "impl Debug for {enum_name} {{\n    fn debug_name(self) -> str {{\n        return match self {{\n{arms}        }}\n    }}\n    fn print_debug(self) {{\n        println(self.debug_name())\n    }}\n}}\n"
            ))
        }
        "Binary" => Ok(format!(
            "impl Binary for {enum_name} {{\n    fn wire_size() -> int {{\n        return @size_of({enum_name})\n    }}\n    fn wire_checksum(self) -> int {{\n        return @variant_tag(self)\n    }}\n}}\n"
        )),
        other => Err(format!(
            "unsupported `@derive({other})`; supported derives are: {}",
            SUPPORTED_DERIVES.join(", ")
        )),
    }
}

// ============================================================================
// Self-Hosting Pure Evaluators & Static SIR Function Introspection (Pillar 5)
// ============================================================================

/// `@ascii_class(byte)`:
/// bit 0 (`1`)  = ASCII alpha or `_` (`ident_start`)
/// bit 1 (`2`)  = ASCII decimal digit (`0..9`)
/// bit 2 (`4`)  = ASCII hex digit (`0..9`, `a..f`, `A..F`)
/// bit 3 (`8`)  = ASCII whitespace (`' '`, `'\t'`, `'\n'`, `'\r'`)
/// bit 4 (`16`) = `ident_continue` (`alpha | digit | '_'`)
/// bit 5 (`32`) = printable ASCII punctuation/operator
pub fn ascii_class_bits(b: i64) -> i64 {
    if !(0..=127).contains(&b) {
        return 0;
    }
    let u = b as u8;
    let is_alpha_or_us = u.is_ascii_alphabetic() || u == b'_';
    let is_digit = u.is_ascii_digit();
    let is_hex = u.is_ascii_hexdigit();
    let is_ws = matches!(u, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C);
    let is_ident_cont = is_alpha_or_us || is_digit;
    let is_punct = (0x21..=0x7E).contains(&u) && !is_ident_cont;
    (i64::from(is_alpha_or_us))
        | (i64::from(is_digit) << 1)
        | (i64::from(is_hex) << 2)
        | (i64::from(is_ws) << 3)
        | (i64::from(is_ident_cont) << 4)
        | (i64::from(is_punct) << 5)
}

pub fn utf8_seq_len_from_lead(b: i64) -> i64 {
    let u = (b & 0xFF) as u8;
    if u < 0x80 {
        1
    } else if (u & 0xE0) == 0xC0 && u >= 0xC2 {
        2
    } else if (u & 0xF0) == 0xE0 {
        3
    } else if (u & 0xF8) == 0xF0 && u <= 0xF4 {
        4
    } else {
        0
    }
}

pub fn uleb128_byte_len(val: i64) -> i64 {
    let mut u = val as u64;
    let mut len = 1i64;
    while u >= 0x80 {
        u >>= 7;
        len += 1;
    }
    len
}

pub fn zigzag_encode_i64(n: i64) -> i64 {
    (n << 1) ^ (n >> 63)
}

pub fn zigzag_decode_i64(u: i64) -> i64 {
    let uv = u as u64;
    ((uv >> 1) as i64) ^ -((uv & 1) as i64)
}

pub fn x86_rex_byte(w: i64, r: i64, x: i64, b: i64) -> i64 {
    0x40 | ((w & 1) << 3) | ((r & 1) << 2) | ((x & 1) << 1) | (b & 1)
}

pub fn x86_modrm_byte(mod2: i64, reg: i64, rm: i64) -> i64 {
    ((mod2 & 3) << 6) | ((reg & 7) << 3) | (rm & 7)
}

pub fn x86_sib_byte(scale_log2: i64, index: i64, base: i64) -> i64 {
    ((scale_log2 & 3) << 6) | ((index & 7) << 3) | (base & 7)
}

pub fn arm64_add_imm_word(sf: i64, rd: i64, rn: i64, imm12: i64) -> i64 {
    (((sf & 1) as u64) << 31
        | (0b001000100u64 << 22)
        | (((imm12 as u64) & 0xFFF) << 10)
        | (((rn as u64) & 31) << 5)
        | ((rd as u64) & 31)) as i64
}

pub fn rv64_itype_word(imm12: i64, rs1: i64, funct3: i64, rd: i64, opcode: i64) -> i64 {
    ((((imm12 as u64) & 0xFFF) << 20)
        | (((rs1 as u64) & 31) << 15)
        | (((funct3 as u64) & 7) << 12)
        | (((rd as u64) & 31) << 7)
        | ((opcode as u64) & 0x7F)) as i64
}

pub fn hash_combine_64(h1: i64, h2: i64) -> i64 {
    let a = h1 as u64;
    let b = h2 as u64;
    let mixed = b
        .wrapping_add(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(a << 6)
        .wrapping_add(a >> 2);
    (a ^ mixed) as i64
}

// ---- Static SIR Function Introspection (`@is_leaf_fn`, `@is_zero_alloc`, `@is_branchless`, `@call_depth`) ----

fn expr_callees_and_alloc(
    expr: &SirExpr,
    callees: &mut Vec<String>,
    has_any_call: &mut bool,
    has_alloc: &mut bool,
) {
    match expr {
        SirExpr::Call { func_name, args } => {
            *has_any_call = true;
            callees.push(func_name.clone());
            for a in args {
                expr_callees_and_alloc(a, callees, has_any_call, has_alloc);
            }
        }
        SirExpr::StdCall { func, args } => {
            if matches!(func, StdFn::TryResizeBuf | StdFn::AllocBuf | StdFn::DmaAlloc) {
                *has_alloc = true;
                *has_any_call = true;
            } else if !matches!(func,
                StdFn::WrappingAdd | StdFn::WrappingMul | StdFn::MulHi64 | StdFn::UMulHi64
                | StdFn::FatPtrRawPtr | StdFn::FatPtrRawLen | StdFn::FatPtrMake | StdFn::StrLen
                | StdFn::BlackBox | StdFn::FloatToBits | StdFn::BitsToFloat | StdFn::IntToFloat
                | StdFn::FloatToInt | StdFn::SliceLen | StdFn::StrByteAt
            ) {
                // Conservative: pure std helpers can still emit out-of-line runtime calls.
                *has_any_call = true;
            }
            for a in args {
                expr_callees_and_alloc(a, callees, has_any_call, has_alloc);
            }
        }
        SirExpr::Unary { expr: rhs, .. }
        | SirExpr::Popcnt(rhs)
        | SirExpr::Tzcnt(rhs)
        | SirExpr::Lzcnt(rhs)
        | SirExpr::Bswap(rhs)
        | SirExpr::Abs(rhs)
        | SirExpr::Blsr(rhs)
        | SirExpr::Blsi(rhs)
        | SirExpr::ArrayRepeat { val: rhs, .. } => {
            expr_callees_and_alloc(rhs, callees, has_any_call, has_alloc);
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs) => {
            expr_callees_and_alloc(lhs, callees, has_any_call, has_alloc);
            expr_callees_and_alloc(rhs, callees, has_any_call, has_alloc);
        }
        SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        }
        | SirExpr::Clamp(a, b, c) => {
            expr_callees_and_alloc(a, callees, has_any_call, has_alloc);
            expr_callees_and_alloc(b, callees, has_any_call, has_alloc);
            expr_callees_and_alloc(c, callees, has_any_call, has_alloc);
        }
        SirExpr::Index { idx, .. } => {
            expr_callees_and_alloc(idx, callees, has_any_call, has_alloc);
        }
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            expr_callees_and_alloc(idx, callees, has_any_call, has_alloc);
            expr_callees_and_alloc(fallback, callees, has_any_call, has_alloc);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                expr_callees_and_alloc(b, callees, has_any_call, has_alloc);
            }
            expr_callees_and_alloc(index, callees, has_any_call, has_alloc);
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
            for e in elems {
                expr_callees_and_alloc(e, callees, has_any_call, has_alloc);
            }
        }
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            expr_callees_and_alloc(start, callees, has_any_call, has_alloc);
            expr_callees_and_alloc(end, callees, has_any_call, has_alloc);
            expr_callees_and_alloc(init, callees, has_any_call, has_alloc);
            expr_callees_and_alloc(body_expr, callees, has_any_call, has_alloc);
        }
        _ => {}
    }
}

fn stmts_walk_introspect(
    stmts: &[SirStmt],
    callees: &mut Vec<String>,
    has_any_call: &mut bool,
    has_alloc: &mut bool,
    has_branch: &mut bool,
) {
    for st in stmts {
        match st {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
                expr_callees_and_alloc(init, callees, has_any_call, has_alloc);
            }
            SirStmt::Return(Some(e)) => {
                expr_callees_and_alloc(e, callees, has_any_call, has_alloc);
            }
            SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => {}
            SirStmt::IndexAssign { idx, val, .. } => {
                expr_callees_and_alloc(idx, callees, has_any_call, has_alloc);
                expr_callees_and_alloc(val, callees, has_any_call, has_alloc);
            }
            SirStmt::FieldAssign { val, .. } => {
                expr_callees_and_alloc(val, callees, has_any_call, has_alloc);
            }
            SirStmt::Prefetch { idx, .. } => {
                expr_callees_and_alloc(idx, callees, has_any_call, has_alloc);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                *has_branch = true;
                expr_callees_and_alloc(cond, callees, has_any_call, has_alloc);
                stmts_walk_introspect(then_body, callees, has_any_call, has_alloc, has_branch);
                stmts_walk_introspect(else_body, callees, has_any_call, has_alloc, has_branch);
            }
            SirStmt::While { cond, body } => {
                *has_branch = true;
                expr_callees_and_alloc(cond, callees, has_any_call, has_alloc);
                stmts_walk_introspect(body, callees, has_any_call, has_alloc, has_branch);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                *has_branch = true;
                expr_callees_and_alloc(start, callees, has_any_call, has_alloc);
                expr_callees_and_alloc(end, callees, has_any_call, has_alloc);
                stmts_walk_introspect(body, callees, has_any_call, has_alloc, has_branch);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                *has_branch = true;
                expr_callees_and_alloc(scrut, callees, has_any_call, has_alloc);
                for (_, b) in cases {
                    stmts_walk_introspect(b, callees, has_any_call, has_alloc, has_branch);
                }
                stmts_walk_introspect(default_body, callees, has_any_call, has_alloc, has_branch);
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for blk in blocks {
                    stmts_walk_introspect(&blk.stmts, callees, has_any_call, has_alloc, has_branch);
                    match &blk.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            *has_branch = true;
                            expr_callees_and_alloc(cond, callees, has_any_call, has_alloc);
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            expr_callees_and_alloc(e, callees, has_any_call, has_alloc);
                        }
                        SirCfgTerm::Jump(_) | SirCfgTerm::Return(None) | SirCfgTerm::ExitCfg => {}
                    }
                }
            }
            SirStmt::TailCallSelf { args } => {
                *has_branch = true;
                for a in args {
                    expr_callees_and_alloc(a, callees, has_any_call, has_alloc);
                }
            }
            SirStmt::SimdVecLoop { .. } => {
                *has_branch = true;
            }
        }
    }
}

pub fn sir_fn_is_leaf(f: &SirFunc) -> bool {
    let mut callees = Vec::new();
    let mut has_call = false;
    let mut has_alloc = false;
    let mut has_branch = false;
    stmts_walk_introspect(
        &f.body,
        &mut callees,
        &mut has_call,
        &mut has_alloc,
        &mut has_branch,
    );
    !has_call && callees.is_empty()
}

pub fn sir_fn_is_branchless(f: &SirFunc) -> bool {
    let mut callees = Vec::new();
    let mut has_call = false;
    let mut has_alloc = false;
    let mut has_branch = false;
    stmts_walk_introspect(
        &f.body,
        &mut callees,
        &mut has_call,
        &mut has_alloc,
        &mut has_branch,
    );
    !has_branch
}

pub fn sir_fn_is_zero_alloc_transitive(root: &str, funcs: &[SirFunc]) -> bool {
    let map: HashMap<&str, &SirFunc> = funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut visited = HashSet::new();
    let mut stack = vec![root.to_string()];
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(f) = map.get(cur.as_str()) {
            let mut callees = Vec::new();
            let mut has_call = false;
            let mut has_alloc = false;
            let mut has_branch = false;
            stmts_walk_introspect(
                &f.body,
                &mut callees,
                &mut has_call,
                &mut has_alloc,
                &mut has_branch,
            );
            if has_alloc {
                return false;
            }
            for c in callees {
                stack.push(c);
            }
        } else {
            // An unresolved callee is not a proof of zero allocation.
            return false;
        }
    }
    true
}

pub fn sir_fn_call_depth(root: &str, funcs: &[SirFunc]) -> i64 {
    fn dfs<'a>(
        cur: &'a str,
        map: &HashMap<&'a str, &'a SirFunc>,
        visiting: &mut HashSet<String>,
        memo: &mut HashMap<String, i64>,
    ) -> i64 {
        if let Some(&d) = memo.get(cur) {
            return d;
        }
        if !visiting.insert(cur.to_string()) {
            return -1; // recursive cycle
        }
        let res = if let Some(f) = map.get(cur) {
            let mut callees = Vec::new();
            let mut hc = false;
            let mut ha = false;
            let mut hb = false;
            stmts_walk_introspect(&f.body, &mut callees, &mut hc, &mut ha, &mut hb);
            if callees.is_empty() {
                if hc { 1 } else { 0 }
            } else {
                let mut best = 0i64;
                for c in &callees {
                    if let Some(cf) = map.get(c.as_str()) {
                        let sub = dfs(cf.name.as_str(), map, visiting, memo);
                        if sub < 0 {
                            visiting.remove(cur);
                            return -1;
                        }
                        best = best.max(1 + sub);
                    } else {
                        best = best.max(1);
                    }
                }
                best
            }
        } else {
            0
        };
        visiting.remove(cur);
        memo.insert(cur.to_string(), res);
        res
    }

    let map: HashMap<&str, &SirFunc> = funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut visiting = HashSet::new();
    let mut memo = HashMap::new();
    dfs(root, &map, &mut visiting, &mut memo)
}

/// Thompson NFA lowering. Active states carry their earliest start offset (+1), so
/// search is linear in text length, including ambiguous/nested repetitions. No
/// recursion, backtracking stack, heap allocation or arbitrary repeat count cap.
#[derive(Debug, Clone)]
enum Edge { Eps(usize), Start(usize), End(usize), Byte(RegexNode, usize) }

#[derive(Debug, Clone, Copy)]
struct RegexNfaBounds {
    states: usize,
    edges: usize,
    work: usize,
}

fn regex_nfa_bounds_at(
    node: &RegexNode,
    depth: usize,
    budget: &InvocationBudget,
) -> Result<(usize, usize, usize), BudgetError> {
    if depth > budget.limits().nesting_depth {
        return Err(BudgetError::new(
            BudgetErrorKind::NestingDepth,
            format!("regex nesting exceeds the {} limit", budget.limits().nesting_depth),
        ));
    }
    budget.ensure_ok()?;
    budget.charge_ctfe_work(1)?;
    let next_depth = depth.checked_add(1).ok_or_else(|| {
        BudgetError::overflow("regex nesting counter overflow")
    })?;
    match node {
        RegexNode::Empty => Ok((0, 0, 0)),
        RegexNode::Seq(nodes) => {
            let mut extra_states = 0usize;
            let mut edges = 0usize;
            let mut work = 0usize;
            for child in nodes {
                let (child_states, child_edges, child_work) =
                    regex_nfa_bounds_at(child, next_depth, budget)?;
                extra_states = extra_states.checked_add(child_states).ok_or_else(|| {
                    BudgetError::overflow("regex state count overflow")
                })?;
                edges = edges.checked_add(child_edges).ok_or_else(|| {
                    BudgetError::overflow("regex edge count overflow")
                })?;
                work = work.checked_add(child_work).ok_or_else(|| {
                    BudgetError::overflow("regex work count overflow")
                })?;
            }
            Ok((extra_states, edges, work))
        }
        RegexNode::Alt(left, right) => {
            let (left_states, left_edges, left_work) =
                regex_nfa_bounds_at(left, next_depth, budget)?;
            let (right_states, right_edges, right_work) =
                regex_nfa_bounds_at(right, next_depth, budget)?;
            let extra_states = left_states
                .checked_add(right_states)
                .and_then(|n| n.checked_add(1))
                .ok_or_else(|| BudgetError::overflow("regex state count overflow"))?;
            let edges = left_edges
                .checked_add(right_edges)
                .and_then(|n| n.checked_add(2))
                .ok_or_else(|| BudgetError::overflow("regex edge count overflow"))?;
            let work = left_work
                .checked_add(right_work)
                .and_then(|n| n.checked_add(1))
                .ok_or_else(|| BudgetError::overflow("regex work count overflow"))?;
            Ok((extra_states, edges, work))
        }
        RegexNode::Repeat { inner, min, max } => {
            let (inner_states, inner_edges, inner_work) =
                regex_nfa_bounds_at(inner, next_depth, budget)?;
            match max {
                Some(max) => {
                    // The legacy lowering builds `min` copies after the
                    // bounded `min..max` wrappers; `max(min, max)` is a safe
                    // upper bound for both cases.
                    let count = (*min).max(*max);
                    let states_per_copy = inner_states
                        .checked_add(1)
                        .ok_or_else(|| BudgetError::overflow("regex state count overflow"))?;
                    let edges_per_copy = inner_edges
                        .checked_add(2)
                        .ok_or_else(|| BudgetError::overflow("regex edge count overflow"))?;
                    let work_per_copy = inner_work
                        .checked_add(1)
                        .ok_or_else(|| BudgetError::overflow("regex work count overflow"))?;
                    Ok((
                        count.checked_mul(states_per_copy).ok_or_else(|| {
                            BudgetError::overflow("regex repeat state count overflow")
                        })?,
                        count.checked_mul(edges_per_copy).ok_or_else(|| {
                            BudgetError::overflow("regex repeat edge count overflow")
                        })?,
                        count.checked_mul(work_per_copy).ok_or_else(|| {
                            BudgetError::overflow("regex repeat work count overflow")
                        })?,
                    ))
                }
                None => {
                    let copies = min.checked_add(1).ok_or_else(|| {
                        BudgetError::overflow("regex repeat count overflow")
                    })?;
                    let extra_states = copies
                        .checked_mul(inner_states)
                        .and_then(|n| n.checked_add(1))
                        .ok_or_else(|| BudgetError::overflow("regex repeat state count overflow"))?;
                    let edges = copies
                        .checked_mul(inner_edges)
                        .and_then(|n| n.checked_add(2))
                        .ok_or_else(|| BudgetError::overflow("regex repeat edge count overflow"))?;
                    let work_per_copy = inner_work
                        .checked_add(1)
                        .ok_or_else(|| BudgetError::overflow("regex work count overflow"))?;
                    let work = copies
                        .checked_mul(work_per_copy)
                        .and_then(|n| n.checked_add(1))
                        .ok_or_else(|| BudgetError::overflow("regex repeat work count overflow"))?;
                    Ok((extra_states, edges, work))
                }
            }
        }
        _ => Ok((1, 1, 1)),
    }
}

fn regex_nfa_bounds(root: &RegexNode, budget: &InvocationBudget) -> Result<RegexNfaBounds, BudgetError> {
    budget.ensure_ok()?;
    let result: Result<RegexNfaBounds, BudgetError> = (|| {
        let (extra_states, edges, build_work) = regex_nfa_bounds_at(root, 1, budget)?;
        // regex_nfa starts with one outer state before lowering the root.
        let states = extra_states.checked_add(1).ok_or_else(|| {
            BudgetError::overflow("regex state count overflow")
        })?;
        Ok(RegexNfaBounds { states, edges, work: build_work })
    })();
    if let Err(error) = &result {
        budget.record_failure(error.clone());
    }
    result
}

fn regex_nfa(root: &RegexNode) -> (Vec<Vec<Edge>>, usize) {
    fn state(g: &mut Vec<Vec<Edge>>) -> usize { let i = g.len(); g.push(Vec::new()); i }
    fn build(n: &RegexNode, exit: usize, g: &mut Vec<Vec<Edge>>) -> usize {
        match n {
            RegexNode::Empty => exit,
            RegexNode::Seq(ns) => ns.iter().rev().fold(exit, |k,n| build(n,k,g)),
            RegexNode::Alt(a,b) => {
                let a = build(a,exit,g); let b = build(b,exit,g);
                let me = state(g); g[me] = vec![Edge::Eps(a), Edge::Eps(b)]; me
            }
            RegexNode::Repeat { inner, min, max } => {
                let mut k = exit;
                if let Some(max) = max {
                    for _ in *min..*max {
                        let take = build(inner,k,g); let me = state(g);
                        g[me] = vec![Edge::Eps(take), Edge::Eps(k)]; k = me;
                    }
                } else {
                    let loop_state = state(g);
                    let take = build(inner,loop_state,g);
                    g[loop_state] = vec![Edge::Eps(take), Edge::Eps(exit)]; k = loop_state;
                }
                for _ in 0..*min { k = build(inner,k,g); }
                k
            }
            _ => {
                let me = state(g);
                g[me].push(match n { RegexNode::AnchorStart => Edge::Start(exit), RegexNode::AnchorEnd => Edge::End(exit), _ => Edge::Byte(n.clone(),exit) }); me
            }
        }
    }
    let mut g = vec![Vec::new()];
    let entry = build(root, 0, &mut g);
    (g, entry)
}

#[derive(Default)]
struct RegexCountWriter {
    len: usize,
}

impl std::fmt::Write for RegexCountWriter {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.len = self.len.checked_add(text.len()).ok_or(std::fmt::Error)?;
        Ok(())
    }
}

/// A formatting writer which measures first, charges the resulting capacity
/// growth, and only then reserves and writes.  The compatibility path uses the
/// same formatting operations without an invocation budget.
struct RegexSourceWriter<'a> {
    output: String,
    budget: Option<&'a InvocationBudget>,
}

impl<'a> RegexSourceWriter<'a> {
    fn new(budget: Option<&'a InvocationBudget>) -> Self {
        Self { output: String::new(), budget }
    }

    fn write(&mut self, args: std::fmt::Arguments<'_>) -> Result<(), BudgetError> {
        let result: Result<(), BudgetError> = (|| {
            let Some(budget) = self.budget else {
                std::fmt::Write::write_fmt(&mut self.output, args)
                    .map_err(|_| BudgetError::allocation_failed("cannot write regex source"))?;
                return Ok(());
            };
            budget.ensure_ok()?;
            let mut counter = RegexCountWriter::default();
            std::fmt::Write::write_fmt(&mut counter, args)
                .map_err(|_| BudgetError::overflow("regex source length overflow"))?;
            let amount = counter.len;
            let needed = self.output.len().checked_add(amount).ok_or_else(|| {
                BudgetError::overflow("regex source byte count overflow")
            })?;
            let grow = needed.saturating_sub(self.output.capacity());
            budget.charge_allocation_bytes(grow)?;
            budget.charge_ctfe_work(amount)?;
            self.output.try_reserve_exact(amount).map_err(|_| {
                BudgetError::allocation_failed("cannot grow generated regex source")
            })?;
            std::fmt::Write::write_fmt(&mut self.output, args)
                .map_err(|_| BudgetError::allocation_failed("cannot write regex source"))?;
            Ok(())
        })();
        if let (Some(budget), Err(error)) = (self.budget, &result) {
            budget.record_failure(error.clone());
        }
        result
    }

    fn push_str(&mut self, text: &str) -> Result<(), BudgetError> {
        self.write(format_args!("{}", text))
    }
}

fn charge_regex_source_nfa(
    bounds: &RegexNfaBounds,
    budget: &InvocationBudget,
) -> Result<(), BudgetError> {
    let build_work = bounds
        .work
        .checked_add(bounds.states)
        .and_then(|value| value.checked_add(bounds.edges))
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| BudgetError::overflow("regex lowering work overflow"))?;
    budget.charge_ctfe_work(build_work)?;

    // Cover the outer/inner graph vectors and cloned Byte nodes before the
    // legacy lowering allocates them.  Generated source itself is charged by
    // RegexSourceWriter as each formatted fragment is emitted.
    let state_slot_bytes = std::mem::size_of::<Vec<Edge>>()
        .checked_mul(2)
        .ok_or_else(|| BudgetError::overflow("regex state slot size overflow"))?;
    let edge_slot_bytes = std::mem::size_of::<Edge>()
        .checked_mul(2)
        .ok_or_else(|| BudgetError::overflow("regex edge slot size overflow"))?;
    let graph_states = bounds
        .states
        .checked_mul(state_slot_bytes)
        .ok_or_else(|| BudgetError::overflow("regex state allocation overflow"))?;
    let graph_edges = bounds
        .edges
        .checked_mul(edge_slot_bytes)
        .ok_or_else(|| BudgetError::overflow("regex edge allocation overflow"))?;
    let cloned_nodes = bounds
        .edges
        .checked_mul(std::mem::size_of::<RegexNode>())
        .ok_or_else(|| BudgetError::overflow("regex node clone overflow"))?;
    let total = graph_states
        .checked_add(graph_edges)
        .and_then(|n| n.checked_add(cloned_nodes))
        .ok_or_else(|| BudgetError::overflow("regex allocation total overflow"))?;
    budget.charge_allocation_bytes(total)
}

fn write_regex_merge(
    src: &mut RegexSourceWriter<'_>,
    arr: &str,
    dest: usize,
    value: &str,
    changed: bool,
) -> Result<(), BudgetError> {
    src.write(format_args!(
        "if {arr}[{dest}] == 0 or {value} < {arr}[{dest}] {{\n{arr}[{dest}] = {value}\n"
    ))?;
    if changed {
        src.push_str("changed = true")?;
    }
    src.push_str("\n}\n")
}

fn write_regex_condition(
    src: &mut RegexSourceWriter<'_>,
    atom: &RegexNode,
) -> Result<(), BudgetError> {
    match atom {
        RegexNode::AnyByte => src.push_str("c != 10"),
        RegexNode::Byte(byte) => src.write(format_args!("c == {byte}")),
        RegexNode::CharClass { bitmap, negated } => {
            if *negated {
                src.push_str("not (")?;
            } else {
                src.push_str("(")?;
            }
            let mut first = true;
            for (q, word) in bitmap.iter().enumerate() {
                if *word == 0 {
                    continue;
                }
                if !first {
                    src.push_str(" or ")?;
                }
                src.write(format_args!(
                    "((c >> 6) == {q} and ((0x{word:016x} >> (c & 63)) & 1) != 0)"
                ))?;
                first = false;
            }
            if first {
                src.push_str("false")?;
            }
            src.push_str(")")
        }
        _ => unreachable!(),
    }
}

fn synthesize_regex_golda_fns_impl(
    prefix: &str,
    root: &RegexNode,
    budget: Option<&InvocationBudget>,
) -> Result<String, BudgetError> {
    if let Some(budget) = budget {
        let bounds = regex_nfa_bounds(root, budget)?;
        let charge = charge_regex_source_nfa(&bounds, budget);
        if let Err(error) = charge {
            budget.record_failure(error.clone());
            return Err(error);
        }
    }

    let (g, entry) = regex_nfa(root);
    let len = g.len();
    let mut src = RegexSourceWriter::new(budget);
    src.write(format_args!("pure fn {prefix}_find(s: str) -> int {{\nlet n = str_len(s)\nlet mut cur = [0; {len}]\nlet mut nxt = [0; {len}]\nlet mut p = 0\nlet mut best = -1\nwhile p <= n {{\nif cur[{entry}] == 0 {{ cur[{entry}] = p + 1 }}\nlet mut changed = true\nwhile changed {{\nchanged = false\n"))?;
    for (i, edges) in g.iter().enumerate() {
        for e in edges {
            let (to, guard) = match e {
                Edge::Eps(k) => (*k, "true"),
                Edge::Start(k) => (*k, "p == 0"),
                Edge::End(k) => (*k, "p == n"),
                Edge::Byte(_, _) => continue,
            };
            src.write(format_args!(
                "if cur[{i}] != 0 and {guard} {{\nlet v = cur[{i}]\n"
            ))?;
            write_regex_merge(&mut src, "cur", to, "v", true)?;
            src.push_str(" }\n")?;
        }
    }
    src.push_str("}\nif cur[0] != 0 {\nlet hit = cur[0] - 1\nif best == -1 or hit < best { best = hit }\n}\nif p == n { break }\nlet c = str_byte_at(s, p)\n")?;
    for (i, edges) in g.iter().enumerate() {
        for e in edges {
            if let Edge::Byte(atom, to) = e {
                src.write(format_args!("if cur[{i}] != 0 and ("))?;
                write_regex_condition(&mut src, atom)?;
                src.write(format_args!(") {{\nlet v = cur[{i}]\n"))?;
                write_regex_merge(&mut src, "nxt", *to, "v", false)?;
                src.push_str(" }\n")?;
            }
        }
    }
    // Constant indices make bounds checks trivial and let SROA scalarize small NFAs.
    for i in 0..len {
        src.write(format_args!("cur[{i}] = nxt[{i}]\nnxt[{i}] = 0\n"))?;
    }
    src.write(format_args!("p = p + 1\n}}\nreturn best\n}}\npure fn {prefix}_match(s: str) -> bool {{ return {prefix}_find(s) >= 0 }}\n"))?;
    Ok(src.output)
}

/// Compatibility source generator.  Compiler paths with an invocation budget
/// must use [`synthesize_regex_golda_fns_with_budget`].
pub fn synthesize_regex_golda_fns(prefix: &str, root: &RegexNode) -> String {
    synthesize_regex_golda_fns_impl(prefix, root, None)
        .expect("infallible regex source generation failed")
}

/// Generate the same helper source while charging NFA lowering, formatting
/// work, and every owned output-string growth against the shared budget.
pub fn synthesize_regex_golda_fns_with_budget(
    prefix: &str,
    root: &RegexNode,
    budget: &InvocationBudget,
) -> Result<String, BudgetError> {
    synthesize_regex_golda_fns_impl(prefix, root, Some(budget))
}

#[cfg(test)]
mod phase3_perfect_hash_tests {
    use super::*;

    fn keys(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn perfect_hash_key_count_accepts_exact_limit_and_rejects_one_more() {
        let mut limits = InvocationBudgetLimits::default();
        limits.perfect_hash_keys = 2;
        limits.perfect_hash_key_bytes = 16;

        assert!(validate_perfect_hash_keys(&keys(&["a", "b"]), &limits).is_ok());
        let error = validate_perfect_hash_keys(&keys(&["a", "b", "c"]), &limits)
            .expect_err("one key over the injected count limit must fail");
        assert_eq!(error.kind, BudgetErrorKind::PerfectHashKeys);
    }

    #[test]
    fn perfect_hash_key_bytes_accept_exact_limit_and_reject_one_more() {
        let mut limits = InvocationBudgetLimits::default();
        limits.perfect_hash_keys = 8;
        limits.perfect_hash_key_bytes = 3;

        assert!(validate_perfect_hash_keys(&keys(&["ab", "c"]), &limits).is_ok());
        let error = validate_perfect_hash_keys(&keys(&["ab", "c", "d"]), &limits)
            .expect_err("one byte over the injected aggregate limit must fail");
        assert_eq!(error.kind, BudgetErrorKind::PerfectHashKeyBytes);
    }

    #[test]
    fn perfect_hash_resource_validation_precedes_duplicate_detection() {
        let mut limits = InvocationBudgetLimits::default();
        limits.perfect_hash_keys = 1;
        let budget = InvocationBudget::with_limits(limits);
        let error = synthesize_perfect_hash_with_budget(&keys(&["same", "same"]), &budget)
            .expect_err("the count limit must be checked before the duplicate prepass");
        assert!(matches!(
            error,
            PerfectHashError::Resource(BudgetError {
                kind: BudgetErrorKind::PerfectHashKeys,
                ..
            })
        ));
        assert_eq!(
            budget.failure().map(|error| error.kind),
            Some(BudgetErrorKind::PerfectHashKeys)
        );
    }

    #[test]
    fn legacy_capacity_is_checked_before_duplicate_detection() {
        let keys = keys(&["same"; 65]);
        let error = synthesize_perfect_hash(&keys).expect_err("65 keys exceed the table capacity");
        assert!(error.contains("up to 64 keys"), "unexpected error: {error}");
        assert!(!error.contains("duplicate"), "duplicate prepass ran first: {error}");
    }
}
