//! Fuzzy-search engine (fzf-style).
//!
//! `score` performs a subsequence match and returns the score and the
//! character positions that were matched so renderers can highlight them.

/// Try to match `query` as a subsequence of `text`.
/// Returns `(score, matched_positions)` or `None` if no match.
pub fn score(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, vec![]));
    }

    let q: Vec<char> = query.chars().flat_map(|c| c.to_lowercase()).collect();
    let t: Vec<char> = text.chars().collect();
    let tl: Vec<char> = text.chars().flat_map(|c| c.to_lowercase()).collect();

    // Forward pass: greedily find first subsequence match.
    let mut positions: Vec<usize> = Vec::with_capacity(q.len());
    let mut qi = 0;
    for (ti, &tc) in tl.iter().enumerate() {
        if qi < q.len() && tc == q[qi] {
            positions.push(ti);
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }

    // Score the match.
    let mut s = 0i32;
    for (i, &pos) in positions.iter().enumerate() {
        // Bonus for consecutive characters.
        if i > 0 && pos == positions[i - 1] + 1 {
            s += 10;
        }
        // Bonus for matching at a word boundary (start of word).
        let prev = if pos > 0 { t[pos - 1] } else { ' ' };
        if prev == ' ' || prev == '-' || prev == '_' || prev == '/' || prev == '.' || pos == 0 {
            s += 5;
        }
        // Small bonus for matching earlier in the string.
        s += (100_usize.saturating_sub(pos)) as i32 / 20;
    }

    Some((s, positions))
}

/// Filter `items` by `query`, returning `(score, match_positions, original_index)`
/// sorted best-first.  Empty query returns all items with index order preserved.
pub fn filter<T>(
    items: &[T],
    query: &str,
    get_text: impl Fn(&T) -> &str,
) -> Vec<(i32, Vec<usize>, usize)> {
    let mut out: Vec<(i32, Vec<usize>, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            score(query, get_text(item)).map(|(s, pos)| (s, pos, i))
        })
        .collect();

    if !query.is_empty() {
        // Highest score first; ties broken by original order.
        out.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));
    }
    out
}
