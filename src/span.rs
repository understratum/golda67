#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    #[inline]
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    #[inline]
    pub const fn merge(self, other: Span) -> Self {
        let start = if self.start < other.start {
            self.start
        } else {
            other.start
        };
        let end = if self.end > other.end {
            self.end
        } else {
            other.end
        };
        Self { start, end }
    }
}

#[derive(Debug, Clone)]
pub struct SourceFile {
    pub name: String,
    pub src: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineCol {
    pub line: usize,      // 1-based
    pub col: usize,       // 1-based char column
    pub line_start: usize,
    pub line_end: usize,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, src: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            src: src.into(),
        }
    }

    /// Computes line/column info lazily only when an error is actually formatted,
    /// keeping happy-path single-pass compilation zero-overhead.
    pub fn resolve_span(&self, span: Span) -> LineCol {
        let bytes = self.src.as_bytes();
        let pos = (span.start as usize).min(bytes.len());
        let mut line = 1usize;
        let mut line_start = 0usize;
        for (i, &b) in bytes.iter().enumerate().take(pos) {
            if b == b'\n' {
                line += 1;
                line_start = i + 1;
            }
        }
        let mut line_end = pos;
        while line_end < bytes.len() && bytes[line_end] != b'\n' && bytes[line_end] != b'\r' {
            line_end += 1;
        }
        let col = self.src[line_start..pos].chars().count() + 1;
        LineCol {
            line,
            col,
            line_start,
            line_end,
        }
    }
}
