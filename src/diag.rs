use crate::input_budgets::{BudgetError, InvocationBudget};
use crate::span::{SourceFile, Span};

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub code: &'static str,
    pub title: String,
    pub span: Span,
    pub label: String,
    pub why: Option<String>,
    pub fix: Option<String>,
    // An error from a deferred body in the original source must not be
    // attributed to the generated expansion that happened to request it.
    #[doc(hidden)]
    pub original_source_span: bool,
}

impl Diagnostic {
    pub fn error(
        code: &'static str,
        title: impl Into<String>,
        span: Span,
        label: impl Into<String>,
    ) -> Self {
        Self {
            code,
            title: title.into(),
            span,
            label: label.into(),
            why: None,
            fix: None,
            original_source_span: false,
        }
    }

    pub(crate) fn remap_expansion(mut self, span: Span, code: Option<&'static str>) -> Self {
        if !self.original_source_span {
            self.span = span;
            // Resource exhaustion is invocation-wide, not a macro syntax or
            // intrinsic error.  Never let an expansion remap it to E0803,
            // E0804, E0404, or another ordinary diagnostic.
            if self.code != crate::input_budgets::RESOURCE_DIAGNOSTIC_CODE {
                if let Some(code) = code { self.code = code; }
            }
        }
        self
    }

    pub fn with_why(mut self, why: impl Into<String>) -> Self {
        self.why = Some(why.into());
        self
    }

    pub fn with_fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    pub fn render(&self, file: &SourceFile, color: bool) -> String {
        let loc = file.resolve_span(self.span);
        let line_text = &file.src[loc.line_start..loc.line_end];
        let span_len = if self.span.end > self.span.start {
            let end_in_line = (self.span.end as usize)
                .min(loc.line_end)
                .saturating_sub(self.span.start as usize);
            end_in_line.max(1)
        } else {
            1
        };

        let (red, blue, cyan, green, bold, reset) = if color {
            (
                "\x1b[31;1m",
                "\x1b[34;1m",
                "\x1b[36;1m",
                "\x1b[32;1m",
                "\x1b[1m",
                "\x1b[0m",
            )
        } else {
            ("", "", "", "", "", "")
        };

        let line_no_str = loc.line.to_string();
        let gutter = " ".repeat(line_no_str.len());
        let caret_pad = " ".repeat(loc.col.saturating_sub(1));
        let carets = "^".repeat(span_len);

        let mut out = String::with_capacity(320);
        out.push_str(&format!(
            "{red}error[{}]{reset}: {bold}{}{reset}\n",
            self.code, self.title
        ));
        out.push_str(&format!(
            "  {blue}-->{reset} {}:{}:{}\n",
            file.name, loc.line, loc.col
        ));
        out.push_str(&format!("   {blue}{gutter} |{reset}\n"));
        out.push_str(&format!(
            "   {blue}{line_no_str} |{reset} {line_text}\n"
        ));
        out.push_str(&format!(
            "   {blue}{gutter} |{reset} {caret_pad}{red}{carets} {}{reset}\n",
            self.label
        ));

        if self.why.is_some() || self.fix.is_some() {
            out.push_str(&format!("   {blue}{gutter} |{reset}\n"));
        }
        if let Some(why) = &self.why {
            out.push_str(&format!(
                "   {blue}{gutter} ={reset} {cyan}why:{reset} {why}\n"
            ));
        }
        if let Some(fix) = &self.fix {
            let mut lines = fix.lines();
            if let Some(first) = lines.next() {
                out.push_str(&format!(
                    "   {blue}{gutter} ={reset} {green}fix:{reset} {first}\n"
                ));
                for rest in lines {
                    out.push_str(&format!("   {gutter}        {rest}\n"));
                }
            }
        }
        out
    }
}

/// Computes bounded Damerau-Levenshtein distance to find the best typo correction
/// without noise (only suggests when edit distance <= max_dist).
pub fn suggest_closest<'a>(
    needle: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    // Compatibility callers retain the original infallible API.  Budgeted
    // compiler paths use `suggest_closest_with_budget` below.
    suggest_closest_impl(needle, candidates, None).unwrap_or(None)
}

/// Budgeted typo suggestion.  The complete character/DP allocation and work
/// are charged before the legacy solver allocates its vectors.
pub fn suggest_closest_with_budget<'a>(
    needle: &str,
    candidates: impl IntoIterator<Item = &'a str>,
    budget: &InvocationBudget,
) -> Result<Option<&'a str>, BudgetError> {
    budget.ensure_ok()?;
    suggest_closest_impl(needle, candidates, Some(budget))
}

fn suggest_closest_impl<'a>(
    needle: &str,
    candidates: impl IntoIterator<Item = &'a str>,
    budget: Option<&InvocationBudget>,
) -> Result<Option<&'a str>, BudgetError> {
    if needle.is_empty() {
        return Ok(None);
    }
    let max_dist = match needle.len() {
        1..=2 => 1,
        3..=5 => 2,
        _ => 3,
    };
    let mut best: Option<(&'a str, usize)> = None;
    for cand in candidates {
        if cand.len().abs_diff(needle.len()) > max_dist {
            continue;
        }
        let d = match budget {
            Some(budget) => edit_distance_with_budget(needle, cand, budget)?,
            None => edit_distance(needle, cand),
        };
        if d <= max_dist {
            match best {
                None => best = Some((cand, d)),
                Some((_, prev_d)) if d < prev_d => best = Some((cand, d)),
                _ => {}
            }
        }
    }
    Ok(best.map(|(s, _)| s))
}

fn edit_distance(a: &str, b: &str) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let m = ac.len();
    let n = bc.len();
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=n {
        dp[0][j] = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            let cost = usize::from(ac[i - 1] != bc[j - 1]);
            let mut val = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && ac[i - 1] == bc[j - 2] && ac[i - 2] == bc[j - 1] {
                val = val.min(dp[i - 2][j - 2] + 1);
            }
            dp[i][j] = val;
        }
    }
    dp[m][n]
}

fn edit_distance_with_budget(
    a: &str,
    b: &str,
    budget: &InvocationBudget,
) -> Result<usize, BudgetError> {
    let result: Result<usize, BudgetError> = (|| {
        let m = a.chars().count();
        let n = b.chars().count();
        let rows = m.checked_add(1).ok_or_else(|| {
            BudgetError::overflow("diagnostic DP row count overflow")
        })?;
        let cols = n.checked_add(1).ok_or_else(|| {
            BudgetError::overflow("diagnostic DP column count overflow")
        })?;
        let cells = rows.checked_mul(cols).ok_or_else(|| {
            BudgetError::overflow("diagnostic DP cell count overflow")
        })?;
        let char_bytes = m
            .checked_mul(std::mem::size_of::<char>())
            .and_then(|left| {
                n.checked_mul(std::mem::size_of::<char>())
                    .and_then(|right| left.checked_add(right))
            })
            .ok_or_else(|| BudgetError::overflow("diagnostic character allocation overflow"))?;
        let outer_bytes = rows
            .checked_mul(std::mem::size_of::<Vec<usize>>())
            .ok_or_else(|| BudgetError::overflow("diagnostic DP outer allocation overflow"))?;
        let dp_bytes = cells
            .checked_mul(std::mem::size_of::<usize>())
            .ok_or_else(|| BudgetError::overflow("diagnostic DP allocation overflow"))?;
        let total = char_bytes
            .checked_add(outer_bytes)
            .and_then(|amount| amount.checked_add(dp_bytes))
            .ok_or_else(|| BudgetError::overflow("diagnostic allocation total overflow"))?;
        budget.charge_ctfe_work(cells)?;
        budget.charge_allocation_bytes(total)?;
        Ok(edit_distance(a, b))
    })();
    if let Err(error) = &result {
        budget.record_failure(error.clone());
    }
    result
}
