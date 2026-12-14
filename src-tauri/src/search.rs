//! 1:1 Rust port of `public/javascript/utils/search.js` for accent-folded,
//! tokenized, compound-word, and bounded Damerau-Levenshtein matching.

#[derive(Debug, Clone, Copy)]
pub struct SearchOptions {
    pub fuzzy: bool,
    pub min_fuzzy_length: usize,
    pub two_edit_min_length: usize,
    pub min_compact_join_length: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            fuzzy: true,
            min_fuzzy_length: 6,
            two_edit_min_length: 9,
            min_compact_join_length: 6,
        }
    }
}

fn fold_special_char(c: char) -> Option<&'static str> {
    match c {
        'ß' | 'ẞ' => Some("ss"),
        'ø' | 'Ø' => Some("o"),
        'ł' | 'Ł' => Some("l"),
        'đ' | 'Đ' => Some("d"),
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ă' | 'ą'
        | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' | 'Ă' | 'Ą' => Some("a"),
        'é' | 'è' | 'ê' | 'ë' | 'ě' | 'ę'
        | 'É' | 'È' | 'Ê' | 'Ë' | 'Ě' | 'Ę' => Some("e"),
        'í' | 'ì' | 'î' | 'ï' | 'į'
        | 'Í' | 'Ì' | 'Î' | 'Ï' | 'Į' => Some("i"),
        'ó' | 'ò' | 'ô' | 'ö' | 'ő' | 'õ'
        | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Ő' | 'Õ' => Some("o"),
        'ú' | 'ù' | 'û' | 'ü' | 'ű' | 'ů' | 'ų'
        | 'Ú' | 'Ù' | 'Û' | 'Ü' | 'Ű' | 'Ů' | 'Ų' => Some("u"),
        'ç' | 'č' | 'ć' | 'Ç' | 'Č' | 'Ć' => Some("c"),
        'ñ' | 'ň' | 'ń' | 'Ñ' | 'Ň' | 'Ń' => Some("n"),
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => Some("y"),
        'ž' | 'ź' | 'ż' | 'Ž' | 'Ź' | 'Ż' => Some("z"),
        'š' | 'ś' | 'ş' | 'ș' | 'Š' | 'Ś' | 'Ş' | 'Ș' => Some("s"),
        'ř' | 'ŕ' | 'Ř' | 'Ŕ' => Some("r"),
        'ď' | 'Ď' => Some("d"),
        'ť' | 'ţ' | 'ț' | 'Ť' | 'Ţ' | 'Ț' => Some("t"),
        'ľ' | 'ĺ' | 'Ľ' | 'Ĺ' => Some("l"),
        'ğ' | 'Ğ' => Some("g"),
        _ => None,
    }
}

/// Normalizes text identically to `SearchUtils.normalizeText`:
/// folds special characters (`ß`, `ø`, `ł`, `đ`) and diacritics, lowercases, and trims,
/// preserving non-alphanumeric punctuation/whitespace for direct substring checks.
pub fn normalize_text(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if let Some(folded) = fold_special_char(c) {
            out.push_str(folded);
        } else {
            for lc in c.to_lowercase() {
                // Skip combining diacritical marks (U+0300..=U+036F) if decomposed input appears
                if !('\u{0300}'..='\u{036f}').contains(&lc) {
                    out.push(lc);
                }
            }
        }
    }
    out.trim().to_string()
}

pub fn tokenize(norm_str: &str) -> Vec<&str> {
    if norm_str.is_empty() {
        return Vec::new();
    }
    norm_str
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Optimal String Alignment (restricted Damerau-Levenshtein) over Unicode scalar chars
/// with `max_dist` early exit and thread-local reusable scratch buffers (`PERF-03`).
pub fn damerau_levenshtein(a: &str, b: &str, max_dist: usize) -> usize {
    if a == b {
        return 0;
    }
    if a.is_empty() {
        return b.chars().count();
    }
    if b.is_empty() {
        return a.chars().count();
    }

    struct DlScratch {
        a_chars: Vec<char>,
        b_chars: Vec<char>,
        prev_prev: Vec<usize>,
        prev: Vec<usize>,
        curr: Vec<usize>,
    }

    impl DlScratch {
        fn new() -> Self {
            Self {
                a_chars: Vec::with_capacity(64),
                b_chars: Vec::with_capacity(64),
                prev_prev: Vec::with_capacity(65),
                prev: Vec::with_capacity(65),
                curr: Vec::with_capacity(65),
            }
        }
    }

    fn run_with_buffers(
        a: &str,
        b: &str,
        max_dist: usize,
        scratch: &mut DlScratch,
    ) -> usize {
        let DlScratch {
            a_chars,
            b_chars,
            prev_prev,
            prev,
            curr,
        } = scratch;
        a_chars.clear();
        a_chars.extend(a.chars());
        b_chars.clear();
        b_chars.extend(b.chars());

        let la = a_chars.len();
        let lb = b_chars.len();
        if la == 0 {
            return lb;
        }
        if lb == 0 {
            return la;
        }
        if la.abs_diff(lb) > max_dist {
            return max_dist + 1;
        }

        let row_len = lb + 1;
        prev_prev.clear();
        prev_prev.resize(row_len, 0);
        prev.clear();
        prev.extend(0..=lb);
        curr.clear();
        curr.resize(row_len, 0);

        for i in 1..=la {
            curr[0] = i;
            let mut row_min = curr[0];
            let a_ch = a_chars[i - 1];
            let a_prev = if i > 1 { Some(a_chars[i - 2]) } else { None };

            for j in 1..=lb {
                let b_ch = b_chars[j - 1];
                let cost = usize::from(a_ch != b_ch);
                let mut val = (prev[j] + 1)
                    .min(curr[j - 1] + 1)
                    .min(prev[j - 1] + cost);

                if i > 1 && j > 1 && a_ch == b_chars[j - 2] && a_prev == Some(b_ch) {
                    val = val.min(prev_prev[j - 2] + 1);
                }
                curr[j] = val;
                if val < row_min {
                    row_min = val;
                }
            }

            if row_min > max_dist {
                return max_dist + 1;
            }

            std::mem::swap(prev_prev, prev);
            std::mem::swap(prev, curr);
        }

        prev[lb]
    }

    thread_local! {
        static DL_SCRATCH: std::cell::RefCell<DlScratch> = std::cell::RefCell::new(DlScratch::new());
    }

    DL_SCRATCH.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            run_with_buffers(a, b, max_dist, &mut guard)
        } else {
            let mut scratch = DlScratch::new();
            run_with_buffers(a, b, max_dist, &mut scratch)
        }
    })
}

#[derive(Debug, Clone)]
pub struct PreparedQuery {
    pub is_empty: bool,
    pub n_query: String,
    pub tokens: Vec<(String, usize)>,
    pub options: SearchOptions,
}

impl PreparedQuery {
    pub fn new(query: &str, options: SearchOptions) -> Self {
        let n_query = normalize_text(query);
        if n_query.is_empty() {
            return Self {
                is_empty: true,
                n_query: String::new(),
                tokens: Vec::new(),
                options,
            };
        }
        let tokens: Vec<(String, usize)> = tokenize(&n_query)
            .into_iter()
            .map(|t| (t.to_string(), t.chars().count()))
            .collect();
        Self {
            is_empty: false,
            n_query,
            tokens,
            options,
        }
    }

    fn token_matches(&self, t_tok: &str, t_len: usize, q_tok: &str, q_len: usize) -> bool {
        if q_len == 1 {
            return t_tok == q_tok;
        }
        if q_len == 2 {
            return t_tok.starts_with(q_tok);
        }
        if t_tok.contains(q_tok) {
            return true;
        }
        if self.options.fuzzy
            && q_len >= self.options.min_fuzzy_length
            && t_len >= self.options.min_fuzzy_length.saturating_sub(1)
        {
            let max_allowed = if q_len >= self.options.two_edit_min_length {
                2
            } else {
                1
            };
            if q_len.abs_diff(t_len) <= max_allowed {
                return damerau_levenshtein(q_tok, t_tok, max_allowed) <= max_allowed;
            }
        }
        false
    }

    pub fn matches(&self, target: &str) -> bool {
        if self.is_empty {
            return true;
        }
        if target.is_empty() {
            return false;
        }

        let n_target = normalize_text(target);
        if n_target.is_empty() {
            return false;
        }

        // 1. Direct normalized substring match
        if n_target.contains(&self.n_query) {
            return true;
        }

        // Punctuation-only queries must not match everything
        if self.tokens.is_empty() {
            return false;
        }

        let t_tokens: Vec<(&str, usize)> = tokenize(&n_target)
            .into_iter()
            .map(|t| (t, t.chars().count()))
            .collect();
        if t_tokens.is_empty() {
            return false;
        }

        // 2. Adjacent-token join for compound/hyphenated single-word queries (e.g. "Spiderman" -> "Spider-Man")
        if self.tokens.len() == 1 && self.tokens[0].1 >= 4 {
            let (ref q_tok, q_len) = self.tokens[0];
            let allow_substr = q_len >= self.options.min_compact_join_length;
            let mut joined = String::new();
            for pair in t_tokens.windows(2) {
                joined.clear();
                joined.push_str(pair[0].0);
                joined.push_str(pair[1].0);
                if allow_substr {
                    if joined.contains(q_tok.as_str()) {
                        return true;
                    }
                } else if joined == *q_tok {
                    return true;
                }
            }
        }

        // 3. Token-level matching (every query token must match at least one target token)
        self.tokens.iter().all(|(q_tok, q_len)| {
            t_tokens
                .iter()
                .any(|(t_tok, t_len)| self.token_matches(t_tok, *t_len, q_tok, *q_len))
        })
    }
}

#[allow(dead_code)]
pub fn fuzzy_match(target: &str, query: &str) -> bool {
    PreparedQuery::new(query, SearchOptions::default()).matches(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fuzzy_with(target: &str, query: &str, options: SearchOptions) -> bool {
        PreparedQuery::new(query, options).matches(target)
    }

    #[test]
    fn test_szuperzsaru_regression() {
        assert!(fuzzy_match("Szuperzsaru", "Szuperzsaru"));
        assert!(fuzzy_match("Szuperzsaru 2.", "szuperzsaru"));
        assert!(fuzzy_match("Szuper zsaru", "Szuperzsaru"));
        assert!(fuzzy_match("Szuperzsaru", "Szuper zsaru"));
        assert!(fuzzy_match("Szuperzsaru", "Szuprezsaru"));
        assert!(fuzzy_match("Szuperzsaru", "Szuperzsaaru"));
        assert!(fuzzy_match("Szuperzsaru", "Szuperzsar"));

        let false_positives = [
            "A mi kis falunk",
            "21 Jump Street - A kopasz osztag",
            "24 óra a halálig",
            "\"Amiről a kövek mesélnek\"",
            "A szupercsapat",
            "A belleville-i zsaru",
            "Az utolsó zsaru",
            "Pay-Per-View",
            "Smile of a child (English)",
            "a.tv",
            "2026 FIFA U-17 World Cup",
        ];
        for title in false_positives {
            assert!(
                !fuzzy_match(title, "Szuperzsaru"),
                "Expected \"{}\" NOT to match \"Szuperzsaru\"",
                title
            );
        }
    }

    #[test]
    fn test_diacritics_and_special_chars() {
        assert!(fuzzy_match("Híradó", "hirado"));
        assert!(fuzzy_match("ATV Híradó Extra", "hirado"));
        assert!(fuzzy_match("Dűne", "dune"));
        assert!(fuzzy_match("Weiß", "weiss"));
        assert!(fuzzy_match("Łódź", "lodz"));
        assert!(fuzzy_match("Đakovo", "dakovo"));
    }

    #[test]
    fn test_short_token_and_fuzzy_thresholds() {
        assert!(!fuzzy_match("Duna TV", "Dűne"));
        assert!(!fuzzy_match("Duna World", "Dűne"));
        assert!(!fuzzy_match("A Duna - Árral szemben", "Dűne"));
        assert!(!fuzzy_match("A természet dühe", "Dűne"));
        assert!(!fuzzy_match("Des matériaux vivants sur la Lune", "Dűne"));
        assert!(fuzzy_match("Dune: Part Two", "Dűne"));

        assert!(fuzzy_match("Fargo", "Fargo"));
        assert!(fuzzy_match("Tales of Wells Fargo", "Fargo"));
        assert!(!fuzzy_match("ABC - duckBC, Margo és Félix", "Fargo"));
        assert!(!fuzzy_match("Argo", "Fargo"));
        assert!(!fuzzy_match("Beszélgetés Faragó Andrással", "Fargo"));

        assert!(fuzzy_with(
            "Fargo",
            "Fagro",
            SearchOptions {
                min_fuzzy_length: 5,
                ..Default::default()
            }
        ));

        assert!(fuzzy_match("Mátrix", "Matirx"));
        assert!(fuzzy_match("Keresztapa", "Keresztpaa"));

        assert!(!fuzzy_with(
            "Szuperzsaru",
            "Szuprezsaru",
            SearchOptions {
                fuzzy: false,
                ..Default::default()
            }
        ));
    }

    #[test]
    fn test_tokenization_and_punctuation() {
        assert!(fuzzy_match("Spider Man: Hazatérés", "Spider-Man Hazatérés"));
        assert!(fuzzy_match("Spider-Man: No Way Home", "Spider Man"));
        assert!(fuzzy_match("Spider-Man: No Way Home", "Spiderman"));
        assert!(fuzzy_match("X-Men: Az elsők", "xmen"));
        assert!(fuzzy_match(
            "\"Amiről a kövek mesélnek\" - Történelmi városok",
            "Amiről a kövek"
        ));
        assert!(fuzzy_match("28 évvel később – A csonttemplom", "csonttemplom"));
        assert!(fuzzy_match("Vigyázat, csalok!", "csalok"));
        assert!(!fuzzy_match("A Mancs őrjárat V./2.", "TV2"));

        assert!(!fuzzy_match("Híradó", "---"));
        assert!(!fuzzy_match("Híradó", "???"));
        assert!(fuzzy_match("Mozi+", "+"));
    }

    #[test]
    fn test_short_tokens_in_multi_word_queries() {
        assert!(fuzzy_match("Piedone, a zsaru", "a zsaru"));
        assert!(fuzzy_match("A belleville-i zsaru", "a zsaru"));
        assert!(!fuzzy_match("Csapat zsaru", "a zsaru"));
        assert!(fuzzy_match("Az utolsó zsaru", "az zsaru"));
        assert!(!fuzzy_match("Ház és zsaru", "az zsaru"));
    }

    #[test]
    fn test_prepared_query_and_edge_cases() {
        let empty = PreparedQuery::new("   ", SearchOptions::default());
        assert!(empty.is_empty);
        assert!(empty.matches("Bármi"));
        assert!(empty.matches(""));

        let prep = PreparedQuery::new("Szuperzsaru", SearchOptions::default());
        assert!(!prep.matches(""));
        assert!(prep.matches("Szuperzsaru"));
        assert!(!prep.matches("A mi kis falunk"));

        assert_eq!(damerau_levenshtein("szuprezsaru", "szuperzsaru", 2), 1);
        assert_eq!(damerau_levenshtein("abcdef", "a", 2), 3);
    }

    #[test]
    fn test_shared_search_vectors() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SearchCase {
            text: String,
            query: String,
            expected: bool,
            fuzzy: Option<bool>,
            min_fuzzy_length: Option<usize>,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Fixture {
            search_cases: Vec<SearchCase>,
        }

        let fixture: Fixture =
            serde_json::from_str(include_str!("../tests/fixtures/search_and_titles.json"))
                .expect("valid search_and_titles.json");
        for case in fixture.search_cases {
            let mut opts = SearchOptions::default();
            if let Some(fuzzy) = case.fuzzy {
                opts.fuzzy = fuzzy;
            }
            if let Some(min_len) = case.min_fuzzy_length {
                opts.min_fuzzy_length = min_len;
            }
            let actual = PreparedQuery::new(&case.query, opts).matches(&case.text);
            assert_eq!(
                actual, case.expected,
                "Mismatch for text={:?}, query={:?}",
                case.text, case.query
            );
        }
    }
}
