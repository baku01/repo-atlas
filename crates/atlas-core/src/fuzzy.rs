//! Tiny fuzzy matcher used by the command palette and quick file finder.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    /// Matched character positions (indexes into `candidate.chars()`).
    pub positions: Vec<usize>,
}

fn is_boundary(prev: Option<char>, current: char) -> bool {
    match prev {
        None => true,
        Some(p) => {
            matches!(p, '/' | '\\' | '_' | '-' | '.' | ' ' | ':')
                || (p.is_lowercase() && current.is_uppercase())
        }
    }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Greedy subsequence match starting at `start`; returns score and positions.
fn match_from(query: &[char], cand: &[char], start: usize) -> Option<(i32, Vec<usize>)> {
    let mut positions = Vec::with_capacity(query.len());
    let mut score = 0i32;
    let mut cursor = start;
    let mut last: Option<usize> = None;
    for &q in query {
        let ql = lower(q);
        let mut found = None;
        let mut i = cursor;
        while i < cand.len() {
            if lower(cand[i]) == ql {
                found = Some(i);
                break;
            }
            i += 1;
        }
        let at = found?;
        let prev = if at == 0 { None } else { Some(cand[at - 1]) };
        if is_boundary(prev, cand[at]) {
            score += 12;
        }
        if at == start && start == 0 {
            score += 8;
        }
        match last {
            Some(l) if at == l + 1 => score += 16,
            Some(l) => score -= ((at - l - 1) as i32).min(6),
            None => {}
        }
        if cand[at] == q {
            score += 1;
        }
        positions.push(at);
        last = Some(at);
        cursor = at + 1;
    }
    Some((score, positions))
}

/// Matches `query` against `candidate` (case-insensitive subsequence). An empty query matches
/// everything with score 0. Matches inside the file name (after the last `/`) get a bonus.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<Match> {
    let query: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if query.is_empty() {
        return Some(Match {
            score: 0,
            positions: Vec::new(),
        });
    }
    let cand: Vec<char> = candidate.chars().collect();
    if query.len() > cand.len() {
        return None;
    }
    let mut best: Option<(i32, Vec<usize>)> = None;
    let base_start = cand
        .iter()
        .rposition(|c| *c == '/' || *c == '\\')
        .map(|i| i + 1)
        .unwrap_or(0);
    if base_start > 0
        && let Some((score, positions)) = match_from(&query, &cand, base_start)
    {
        best = Some((score + 30, positions));
    }
    if let Some((score, positions)) = match_from(&query, &cand, 0) {
        let better = best.as_ref().map(|(s, _)| score > *s).unwrap_or(true);
        if better {
            best = Some((score, positions));
        }
    }
    let (score, positions) = best?;
    // Prefer shorter candidates when everything else is equal.
    let score = score * 4 - (cand.len() as i32).min(200) / 8;
    Some(Match { score, positions })
}

/// Ranks `items` by match quality. Returns `(index, match)` pairs, best first.
pub fn rank<T>(
    query: &str,
    items: &[T],
    key: impl Fn(&T) -> &str,
    limit: usize,
) -> Vec<(usize, Match)> {
    let mut scored: Vec<(usize, Match)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| fuzzy_match(query, key(item)).map(|m| (i, m)))
        .collect();
    if !query.trim().is_empty() {
        scored.sort_by(|a, b| b.1.score.cmp(&a.1.score).then(a.0.cmp(&b.0)));
    }
    scored.truncate(limit);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsequence_required() {
        assert!(fuzzy_match("abc", "a_b_c").is_some());
        assert!(fuzzy_match("abc", "acb").is_none());
        assert!(fuzzy_match("", "anything").is_some());
        assert!(fuzzy_match("toolong", "tl").is_none());
    }

    #[test]
    fn basename_matches_win() {
        let files = [
            "src/server/handler_main.rs".to_string(),
            "src/main.rs".to_string(),
            "docs/maintenance/notes.md".to_string(),
        ];
        let ranked = rank("main.rs", &files, |s| s.as_str(), 10);
        assert_eq!(ranked[0].0, 1);
    }

    #[test]
    fn word_boundaries_beat_scattered() {
        let a = fuzzy_match("gv", "graph_view.rs").unwrap();
        let b = fuzzy_match("gv", "gigantic_removal.rs").unwrap();
        assert!(a.score > b.score);
        assert_eq!(a.positions, vec![0, 6]);
    }

    #[test]
    fn empty_query_keeps_order() {
        let items = ["b".to_string(), "a".to_string()];
        let ranked = rank("", &items, |s| s.as_str(), 5);
        assert_eq!(ranked.iter().map(|r| r.0).collect::<Vec<_>>(), vec![0, 1]);
    }
}
