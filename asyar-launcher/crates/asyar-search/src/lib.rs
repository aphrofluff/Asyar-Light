use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;

/// Construct the launcher's deliberately case-insensitive fuzzy matcher.
/// Smart case (the library default) makes uppercase queries lose results,
/// contradicting the exact and prefix tiers' lowercase comparisons.
/// Reuse one instance across a batch to retain its thread-local scratch buffers.
pub fn fuzzy_matcher() -> SkimMatcherV2 {
    SkimMatcherV2::default().ignore_case()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Pinned = 0,
    ExactTitle = 1,
    TitlePrefix = 2,
    TitleFuzzy = 3,
    SubtitleOrKeyword = 4,
    FrecencyOnly = 5,
}

#[derive(Clone, Debug)]
pub struct RankKey {
    pub tier: Tier,
    pub frecency: f32,
    pub fuzzy_score: i64,
    pub name_lower: String,
}

/// Classify a result into the appropriate tier given a user query.
/// `pinned`: result has declared itself a synthetic answer (priority: "top").
/// `frecency`: precomputed frecency score (used as within-tier tiebreaker).
pub fn classify(
    query: &str,
    title: &str,
    subtitle: Option<&str>,
    keywords: &[&str],
    frecency: f32,
    pinned: bool,
) -> RankKey {
    Query::new(query).classify(title, subtitle, keywords, frecency, pinned)
}

/// Prepare once per search so all candidates share the lowercase query and
/// the fuzzy matcher's scratch buffers.
pub struct Query<'a> {
    text: &'a str,
    lower: String,
    ascii: bool,
    matcher: SkimMatcherV2,
}

impl<'a> Query<'a> {
    pub fn new(text: &'a str) -> Self {
        let text = if text.trim().is_empty() { "" } else { text };
        Self {
            text,
            lower: text.to_lowercase(),
            ascii: text.is_ascii(),
            matcher: fuzzy_matcher(),
        }
    }

    /// A title-only match requires the query characters in order. Leave
    /// Unicode to the full classifier: lowercasing can change character count.
    pub fn could_match_title(&self, title: &str) -> bool {
        if !self.ascii || !title.is_ascii() {
            return true;
        }
        let mut bytes = title.bytes();
        self.lower
            .bytes()
            .all(|q| bytes.any(|b| b.to_ascii_lowercase() == q))
    }

    /// Rank one candidate, including secondary matches from its metadata.
    pub fn classify(
        &self,
        title: &str,
        subtitle: Option<&str>,
        keywords: &[&str],
        frecency: f32,
        pinned: bool,
    ) -> RankKey {
        let name_lower = title.to_lowercase();
        let (tier, fuzzy_score) = if pinned {
            (Tier::Pinned, 0)
        } else if self.text.is_empty() {
            (Tier::FrecencyOnly, 0)
        } else if name_lower == self.lower {
            (Tier::ExactTitle, 0)
        } else if name_lower.starts_with(&self.lower) {
            (Tier::TitlePrefix, 0)
        } else if let Some(score) = self.matcher.fuzzy_match(title, self.text) {
            (Tier::TitleFuzzy, score)
        } else if let Some(score) = self.match_metadata(subtitle, keywords) {
            (Tier::SubtitleOrKeyword, score)
        } else {
            (Tier::FrecencyOnly, 0)
        };

        RankKey {
            tier,
            frecency,
            fuzzy_score,
            name_lower,
        }
    }

    fn match_metadata(&self, subtitle: Option<&str>, keywords: &[&str]) -> Option<i64> {
        if subtitle.is_none() && keywords.is_empty() {
            return None;
        }
        let parts: Vec<_> = subtitle
            .into_iter()
            .chain(keywords.iter().copied())
            .collect();
        self.matcher.fuzzy_match(&parts.join(" "), self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_filter_skips_impossible_matches_without_losing_unicode_prefixes() {
        let query = Query::new("CoD");
        assert!(query.could_match_title("Visual Studio Code"));
        assert!(!query.could_match_title("Control Panel"));
        assert!(!query.could_match_title("Doc"));
        assert!(!Query::new("oo").could_match_title("Code"));
        assert!(Query::new("k").could_match_title("Kelvin"));
        assert!(Query::new("K").could_match_title("Kelvin"));
    }

    #[test]
    fn case_policy_is_consistent_across_tiers() {
        for query in ["saf", "SAF", "SaF"] {
            for (title, subtitle, keywords, tier) in [
                ("saf", None, vec![], Tier::ExactTitle),
                ("safari", None, vec![], Tier::TitlePrefix),
                ("unsafe", None, vec![], Tier::TitleFuzzy),
                ("zzz", Some("safe"), vec![], Tier::SubtitleOrKeyword),
                ("zzz", None, vec!["safe"], Tier::SubtitleOrKeyword),
            ] {
                assert_eq!(
                    classify(query, title, subtitle, &keywords, 0.0, false).tier,
                    tier,
                    "query {query}, title {title}, subtitle {subtitle:?}, keywords {keywords:?}"
                );
            }
        }
    }

    #[test]
    fn tier0_pinned_overrides_query() {
        let key = classify("zzz", "NoMatchAtAll", None, &[], 0.0, true);
        assert_eq!(key.tier, Tier::Pinned);
    }

    #[test]
    fn tier0_pinned_beats_tier1_via_ord() {
        assert!(Tier::Pinned < Tier::ExactTitle);
    }

    #[test]
    fn tier1_exact_title_match() {
        let key = classify("Safari", "Safari", None, &[], 0.0, false);
        assert_eq!(key.tier, Tier::ExactTitle);
    }

    #[test]
    fn tier1_case_insensitive() {
        let key = classify("safari", "Safari", None, &[], 0.0, false);
        assert_eq!(key.tier, Tier::ExactTitle);
    }

    #[test]
    fn tier2_title_prefix() {
        let key = classify("saf", "Safari", None, &[], 0.0, false);
        assert_eq!(key.tier, Tier::TitlePrefix);
    }

    #[test]
    fn tier2_case_insensitive_prefix() {
        let key = classify("SAF", "Safari", None, &[], 0.0, false);
        assert_eq!(key.tier, Tier::TitlePrefix);
    }

    #[test]
    fn tier3_title_fuzzy_non_prefix() {
        let key = classify("fri", "Safari", None, &[], 0.0, false);
        assert_eq!(key.tier, Tier::TitleFuzzy);
    }

    #[test]
    fn tier4_subtitle_only() {
        let key = classify("team", "Slack", Some("Team chat"), &[], 0.0, false);
        assert_eq!(key.tier, Tier::SubtitleOrKeyword);
    }

    #[test]
    fn tier4_keyword_match() {
        let key = classify("apple", "Safari", None, &["com.apple.safari"], 0.0, false);
        assert_eq!(key.tier, Tier::SubtitleOrKeyword);
    }

    #[test]
    fn tier5_empty_query_not_pinned() {
        let key = classify("", "Safari", None, &[], 0.0, false);
        assert_eq!(key.tier, Tier::FrecencyOnly);
    }

    #[test]
    fn tier5_no_match_anywhere() {
        let key = classify("zzz", "Safari", None, &[], 0.0, false);
        assert_eq!(key.tier, Tier::FrecencyOnly);
    }

    #[test]
    fn tier_full_ordering_holds() {
        assert!(Tier::Pinned < Tier::ExactTitle);
        assert!(Tier::ExactTitle < Tier::TitlePrefix);
        assert!(Tier::TitlePrefix < Tier::TitleFuzzy);
        assert!(Tier::TitleFuzzy < Tier::SubtitleOrKeyword);
        assert!(Tier::SubtitleOrKeyword < Tier::FrecencyOnly);
        assert_eq!(Tier::FrecencyOnly as u8, 5);
    }

    #[test]
    fn frecency_carried_through() {
        let key = classify("safari", "Safari", None, &[], 1.5, false);
        assert_eq!(key.frecency, 1.5_f32);
    }

    #[test]
    fn name_lower_carried_through() {
        let key = classify("Safari", "Safari", None, &[], 0.0, false);
        assert_eq!(key.name_lower, "safari");
    }
}
