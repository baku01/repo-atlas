//! Unified-diff parsing plus helpers for inline (unified) and side-by-side presentation.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
    /// `\ No newline at end of file`
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// Raw `@@ -a,b +c,d @@ section` line.
    pub header: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedPatch {
    pub hunks: Vec<Hunk>,
    pub additions: u32,
    pub deletions: u32,
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let new = rest.split(" @@").next()?;
    let start = |text: &str| -> Option<u32> { text.split(',').next()?.trim().parse().ok() };
    Some((start(old)?, start(new)?))
}

/// Parses the textual patch returned by GitHub / GitLab (starts at the first `@@`).
/// Header lines such as `diff --git`, `index`, `---` and `+++` before the first hunk are ignored.
pub fn parse_patch(patch: &str) -> ParsedPatch {
    let mut parsed = ParsedPatch::default();
    let mut old_no = 0u32;
    let mut new_no = 0u32;
    for raw in patch.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("@@")
            && let Some((old_start, new_start)) = parse_hunk_header(line)
        {
            old_no = old_start;
            new_no = new_start;
            parsed.hunks.push(Hunk {
                header: line.to_string(),
                old_start,
                new_start,
                lines: Vec::new(),
            });
            continue;
        }
        let Some(hunk) = parsed.hunks.last_mut() else {
            continue;
        };
        let mut chars = line.chars();
        let marker = chars.next();
        let text = chars.as_str().to_string();
        match marker {
            Some('+') => {
                hunk.lines.push(DiffLine {
                    kind: LineKind::Add,
                    old_no: None,
                    new_no: Some(new_no),
                    text,
                });
                new_no += 1;
                parsed.additions += 1;
            }
            Some('-') => {
                hunk.lines.push(DiffLine {
                    kind: LineKind::Del,
                    old_no: Some(old_no),
                    new_no: None,
                    text,
                });
                old_no += 1;
                parsed.deletions += 1;
            }
            Some('\\') => hunk.lines.push(DiffLine {
                kind: LineKind::Note,
                old_no: None,
                new_no: None,
                text: line.to_string(),
            }),
            Some(' ') | None => {
                hunk.lines.push(DiffLine {
                    kind: LineKind::Context,
                    old_no: Some(old_no),
                    new_no: Some(new_no),
                    text,
                });
                old_no += 1;
                new_no += 1;
            }
            Some(_) => {
                // Unknown marker: treat the whole line as context so nothing is lost.
                hunk.lines.push(DiffLine {
                    kind: LineKind::Context,
                    old_no: Some(old_no),
                    new_no: Some(new_no),
                    text: line.to_string(),
                });
                old_no += 1;
                new_no += 1;
            }
        }
    }
    parsed
}

/// Returns `(additions, deletions)` of a patch.
pub fn count_changes(patch: &str) -> (u32, u32) {
    let parsed = parse_patch(patch);
    (parsed.additions, parsed.deletions)
}

/// One displayable row of a side-by-side diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitRow {
    /// Set for hunk header rows (both sides are `None`).
    pub header: Option<String>,
    pub left: Option<DiffLine>,
    pub right: Option<DiffLine>,
}

/// Aligns deletions with additions to build side-by-side rows.
pub fn split_rows(parsed: &ParsedPatch) -> Vec<SplitRow> {
    let mut rows = Vec::new();
    for hunk in &parsed.hunks {
        rows.push(SplitRow {
            header: Some(hunk.header.clone()),
            left: None,
            right: None,
        });
        let mut index = 0;
        while index < hunk.lines.len() {
            let line = &hunk.lines[index];
            match line.kind {
                LineKind::Context => {
                    rows.push(SplitRow {
                        header: None,
                        left: Some(line.clone()),
                        right: Some(line.clone()),
                    });
                    index += 1;
                }
                LineKind::Note => {
                    rows.push(SplitRow {
                        header: None,
                        left: None,
                        right: Some(line.clone()),
                    });
                    index += 1;
                }
                LineKind::Del | LineKind::Add => {
                    let mut dels: Vec<&DiffLine> = Vec::new();
                    let mut adds: Vec<&DiffLine> = Vec::new();
                    while index < hunk.lines.len() && hunk.lines[index].kind == LineKind::Del {
                        dels.push(&hunk.lines[index]);
                        index += 1;
                    }
                    while index < hunk.lines.len() && hunk.lines[index].kind == LineKind::Add {
                        adds.push(&hunk.lines[index]);
                        index += 1;
                    }
                    let count = dels.len().max(adds.len());
                    for i in 0..count {
                        rows.push(SplitRow {
                            header: None,
                            left: dels.get(i).copied().cloned(),
                            right: adds.get(i).copied().cloned(),
                        });
                    }
                }
            }
        }
    }
    rows
}

/// Byte ranges of the differing middle part of two lines (common prefix and suffix removed).
pub fn inline_diff(old: &str, new: &str) -> (Range<usize>, Range<usize>) {
    let a: Vec<(usize, char)> = old.char_indices().collect();
    let b: Vec<(usize, char)> = new.char_indices().collect();
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix].1 == b[prefix].1 {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix].1 == b[b.len() - 1 - suffix].1
    {
        suffix += 1;
    }
    let byte_at = |items: &[(usize, char)], index: usize, total: usize| -> usize {
        if index >= items.len() {
            total
        } else {
            items[index].0
        }
    };
    (
        byte_at(&a, prefix, old.len())..byte_at(&a, a.len() - suffix, old.len()),
        byte_at(&b, prefix, new.len())..byte_at(&b, b.len() - suffix, new.len()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "@@ -1,4 +1,5 @@ fn main\n keep\n-old line\n+new line\n+extra\n tail\n\\ No newline at end of file\n@@ -20 +21 @@\n-x\n+y";

    #[test]
    fn parses_hunks_and_numbers() {
        let parsed = parse_patch(PATCH);
        assert_eq!(parsed.hunks.len(), 2);
        assert_eq!((parsed.additions, parsed.deletions), (3, 2));
        let first = &parsed.hunks[0];
        assert_eq!((first.old_start, first.new_start), (1, 1));
        assert_eq!(first.lines[0].kind, LineKind::Context);
        assert_eq!(
            (first.lines[0].old_no, first.lines[0].new_no),
            (Some(1), Some(1))
        );
        assert_eq!(first.lines[1].kind, LineKind::Del);
        assert_eq!(first.lines[1].old_no, Some(2));
        assert_eq!(first.lines[2].new_no, Some(2));
        assert_eq!(first.lines[3].new_no, Some(3));
        assert_eq!(first.lines[4].new_no, Some(4));
        assert_eq!(first.lines[5].kind, LineKind::Note);
        let second = &parsed.hunks[1];
        assert_eq!((second.old_start, second.new_start), (20, 21));
    }

    #[test]
    fn ignores_git_headers_before_first_hunk() {
        let patch =
            "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!(count_changes(patch), (1, 1));
    }

    #[test]
    fn side_by_side_pairs_changes() {
        let rows = split_rows(&parse_patch(PATCH));
        assert!(rows[0].header.is_some());
        // context
        assert_eq!(rows[1].left.as_ref().unwrap().text, "keep");
        // 1 deletion paired with first of 2 additions
        assert_eq!(rows[2].left.as_ref().unwrap().text, "old line");
        assert_eq!(rows[2].right.as_ref().unwrap().text, "new line");
        assert!(rows[3].left.is_none());
        assert_eq!(rows[3].right.as_ref().unwrap().text, "extra");
    }

    #[test]
    fn inline_ranges() {
        // No shared trailing digit, otherwise the common suffix would shrink the ranges.
        let (a, b) = inline_diff("let value = 10;", "let value = 251;");
        assert_eq!(&"let value = 10;"[a], "10");
        assert_eq!(&"let value = 251;"[b], "251");
        let (a, b) = inline_diff("same", "same");
        assert!(a.is_empty() && b.is_empty());
        let (a, _) = inline_diff("héllo", "hállo");
        assert_eq!(&"héllo"[a], "é");
    }
}
