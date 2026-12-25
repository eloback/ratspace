//! Subsequence matching with a score that favors runs and word starts.

/// Scores `text` for `query` (already lowercase); `None` when it doesn't match.
pub(super) fn score(query: &str, text: &str) -> Option<i64> {
    let query: Vec<char> = query.chars().collect();
    let Some(first) = query.first() else {
        return Some(0);
    };
    let text: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    // Greedy from each place the first character occurs; keep the best.
    (0..text.len())
        .filter(|start| text[*start] == *first)
        .filter_map(|start| greedy(&query, &text, start))
        .max()
        .map(|score| score - text.len() as i64 / 16)
}

fn greedy(query: &[char], text: &[char], start: usize) -> Option<i64> {
    let mut score = 0i64;
    let mut position = start;
    let mut previous: Option<usize> = None;
    for wanted in query {
        let found = text[position..].iter().position(|c| c == wanted)? + position;
        score += 1;
        if found == 0 || !text[found - 1].is_alphanumeric() {
            score += 6;
        }
        if previous.is_some_and(|p| p + 1 == found) {
            score += 10;
        } else if previous.is_some() {
            score -= ((found - position) as i64 * 2).min(20);
        }
        previous = Some(found);
        position = found + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn prefers_runs_then_word_starts() {
        assert!(score("rat", "ratspace") > score("rat", "r-a-t"));
        assert!(score("rs", "rust-src") > score("rs", "ratspace"));
        assert!(score("api", "my-api") > score("api", "a-long-path-i"));
        assert!(score("web", "the-website") > score("web", "w-e-b-cache-x"));
        assert_eq!(score("xyz", "ratspace"), None);
        assert_eq!(score("", "anything"), Some(0));
    }
}
