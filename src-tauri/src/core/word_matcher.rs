use crate::core::t2s::to_simplified;
use crate::core::whisper::Segment;
use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use lazy_static::lazy_static;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViolationHit {
    pub word: String,
    pub category: Option<String>,
    pub context: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub seg_index: usize,
}

#[derive(Clone)]
struct MatcherCache {
    words_hash: String,
    words: Vec<String>,
    matcher: AhoCorasick,
}

lazy_static! {
    static ref MATCHER_CACHE: Mutex<Option<MatcherCache>> = Mutex::new(None);
}

pub fn extract_context(text: &str, word: &str) -> String {
    if let Some(byte_start) = text.find(word) {
        let prefix = &text[..byte_start];
        let start_chars = prefix.chars().count().saturating_sub(20);
        let hit_chars = word.chars().count();
        let end_chars = (prefix.chars().count() + hit_chars + 20).min(text.chars().count());
        text.chars()
            .skip(start_chars)
            .take(end_chars - start_chars)
            .collect()
    } else {
        text.chars().take(40).collect()
    }
}

pub fn match_violations(segments: &[Segment], words: &[String]) -> Vec<ViolationHit> {
    if words.is_empty() {
        return Vec::new();
    }

    if use_naive_engine() {
        return match_violations_naive(segments, words);
    }

    match get_or_build_matcher(words) {
        Some(cache) => match_violations_aho(segments, &cache),
        None => match_violations_naive(segments, words),
    }
}

fn use_naive_engine() -> bool {
    std::env::var("VD_MATCH_ENGINE")
        .map(|v| v.eq_ignore_ascii_case("naive"))
        .unwrap_or(false)
}

fn match_violations_naive(segments: &[Segment], words: &[String]) -> Vec<ViolationHit> {
    let mut hits = Vec::new();
    for (idx, seg) in segments.iter().enumerate() {
        let simplified = to_simplified(&seg.text);
        for word in words {
            if simplified.contains(word.as_str()) {
                hits.push(ViolationHit {
                    word: word.clone(),
                    context: extract_context(&simplified, word),
                    start_ms: seg.offsets.from,
                    end_ms: seg.offsets.to,
                    seg_index: idx,
                    category: None,
                });
            }
        }
    }
    hits
}

fn match_violations_aho(segments: &[Segment], cache: &MatcherCache) -> Vec<ViolationHit> {
    let mut hits = Vec::new();
    for (idx, seg) in segments.iter().enumerate() {
        let simplified = to_simplified(&seg.text);
        let mut seen = HashSet::new();

        for m in cache.matcher.find_overlapping_iter(&simplified) {
            seen.insert(m.pattern().as_usize());
        }

        let mut matched_idx = seen.into_iter().collect::<Vec<_>>();
        matched_idx.sort_unstable();
        for pid in matched_idx {
            if let Some(word) = cache.words.get(pid) {
                hits.push(ViolationHit {
                    word: word.clone(),
                    context: extract_context(&simplified, word),
                    start_ms: seg.offsets.from,
                    end_ms: seg.offsets.to,
                    seg_index: idx,
                    category: None,
                });
            }
        }
    }
    hits
}

fn get_or_build_matcher(words: &[String]) -> Option<MatcherCache> {
    let words_hash = hash_words(words);
    if let Some(cached) = MATCHER_CACHE.lock().expect("matcher cache lock poisoned").clone() {
        if cached.words_hash == words_hash {
            return Some(cached);
        }
    }

    let matcher = AhoCorasickBuilder::new()
        .match_kind(MatchKind::Standard)
        .build(words)
        .ok()?;
    let cache = MatcherCache {
        words_hash,
        words: words.to_vec(),
        matcher,
    };
    *MATCHER_CACHE.lock().expect("matcher cache lock poisoned") = Some(cache.clone());
    Some(cache)
}

fn hash_words(words: &[String]) -> String {
    let mut hasher = Sha256::new();
    for word in words {
        hasher.update(word.as_bytes());
        hasher.update([0]);
    }
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::whisper::Offsets;

    #[test]
    fn test_exact_substring_match() {
        let segments = vec![Segment {
            text: "这个产品是全网最好的效果".into(),
            offsets: Offsets { from: 0, to: 3000 },
        }];
        let words = vec!["最好".to_string()];
        let hits = match_violations_naive(&segments, &words);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].word, "最好");
    }

    #[test]
    fn test_no_match() {
        let segments = vec![Segment {
            text: "这是一段正常的文字".into(),
            offsets: Offsets { from: 0, to: 2000 },
        }];
        let words = vec!["违规词".to_string()];
        let hits = match_violations_naive(&segments, &words);
        assert_eq!(hits.len(), 0);
    }

    #[test]
    fn test_multiple_words_in_one_segment() {
        let segments = vec![Segment {
            text: "最高品质，第一名，独家销售".into(),
            offsets: Offsets { from: 0, to: 5000 },
        }];
        let words = vec!["最高".to_string(), "第一".to_string(), "独家".to_string()];
        let hits = match_violations_aho(
            &segments,
            &MatcherCache {
                words_hash: hash_words(&words),
                matcher: AhoCorasickBuilder::new()
                    .match_kind(MatchKind::Standard)
                    .build(&words)
                    .expect("build matcher"),
                words,
            },
        );
        assert_eq!(hits.len(), 3);
    }
}
