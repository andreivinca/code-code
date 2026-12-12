//! Matching typed letters against file paths, the way file pickers do.

/// Score how well `query` (no spaces) matches a file, VS Code-style: its letters
/// must appear in order in "dir/name". Letters inside the file name, at word starts
/// and in runs score higher; the best placement is found exactly (a small DP).
/// Returns the score and the matched char positions in "dir/name".
pub fn fuzzy_match(query: &str, dir: &str, name: &str) -> Option<(i64, Vec<usize>)> {
    let query: Vec<char> = query.to_lowercase().chars().collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let full: Vec<char> = if dir.is_empty() {
        name.chars().collect()
    } else {
        format!("{dir}/{name}").chars().collect()
    };
    let name_start = full.len() - name.chars().count();
    let lower: Vec<char> = full.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let (m, n) = (query.len(), full.len());
    if m > n {
        return None;
    }
    let letter = |i: usize| 1 + 4 * i64::from(i >= name_start) + 8 * i64::from(is_word_start(&full, i));

    // best[q][i]: best score with query[..=q] matched and query[q] at i; from[q][i]: where query[q-1] went.
    const NONE: i64 = i64::MIN;
    let mut best = vec![vec![NONE; n]; m];
    let mut from = vec![vec![0usize; n]; m];
    for i in 0..n {
        if lower[i] == query[0] {
            best[0][i] = letter(i);
        }
    }
    for q in 1..m {
        // Running best of row q-1 over positions < i-1, and where it was.
        let (mut run, mut run_at) = (NONE, 0);
        for i in 1..n {
            if i >= 2 && best[q - 1][i - 2] > run {
                (run, run_at) = (best[q - 1][i - 2], i - 2);
            }
            if lower[i] != query[q] {
                continue;
            }
            let adjacent = if best[q - 1][i - 1] == NONE {
                NONE
            } else {
                best[q - 1][i - 1] + 6
            };
            let (prev, at) = if adjacent >= run {
                (adjacent, i - 1)
            } else {
                (run, run_at)
            };
            if prev != NONE {
                best[q][i] = prev + letter(i);
                from[q][i] = at;
            }
        }
    }
    let (end, &score) = best[m - 1].iter().enumerate().filter(|(_, s)| **s != NONE).max_by_key(|(i, s)| (**s, *i))?;
    let mut positions = vec![end; m];
    for q in (1..m).rev() {
        positions[q - 1] = from[q][positions[q]];
    }

    let mut score = score;
    let query_str: String = query.iter().collect();
    let name_lower: String = lower[name_start..].iter().collect();
    let stem = name_lower.split('.').next().unwrap_or_default();
    if stem == query_str || name_lower == query_str {
        score += 100;
    } else if name_lower.starts_with(&query_str) {
        score += 40;
    }
    Some((score, positions))
}

fn is_word_start(text: &[char], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let (prev, cur) = (text[i - 1], text[i]);
    matches!(prev, '/' | '\\' | '.' | '_' | '-' | ' ') || (prev.is_lowercase() && cur.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match;

    fn score(query: &str, dir: &str, name: &str) -> i64 {
        fuzzy_match(query, dir, name).map(|(s, _)| s).unwrap_or(i64::MIN)
    }

    #[test]
    fn letters_must_appear_in_order() {
        assert!(fuzzy_match("prg", "src/Api", "Program.cs").is_some());
        assert!(fuzzy_match("gpr", "src/Api", "Program.cs").is_none());
        assert!(fuzzy_match("apiprog", "src/Api", "Program.cs").is_some());
    }

    #[test]
    fn prefers_names_exact_matches_and_word_starts() {
        assert!(score("program", "Api", "Program.cs") > score("program", "Programs/Api", "Startup.cs"));
        assert!(score("startup", "Api", "Startup.cs") > score("startup", "Api", "StartupExtensions.cs"));
        assert!(score("ps", "Api", "ProductService.cs") > score("ps", "Api", "apps.cs"));
    }

    #[test]
    fn positions_cover_dir_and_name() {
        let (_, positions) = fuzzy_match("apiprog", "Api", "Program.cs").unwrap();
        assert_eq!(positions, vec![0, 1, 2, 4, 5, 6, 7]);
    }
}
