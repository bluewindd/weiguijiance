use crate::core::t2s::to_simplified;
use crate::core::whisper::Segment;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViolationHit {
    pub word: String,
    pub category: Option<String>,
    pub context: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub seg_index: usize,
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
        let hits = match_violations(&segments, &words);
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
        let hits = match_violations(&segments, &words);
        assert_eq!(hits.len(), 0);
    }

    #[test]
    fn test_multiple_words_in_one_segment() {
        let segments = vec![Segment {
            text: "最高品质，第一名，独家销售".into(),
            offsets: Offsets { from: 0, to: 5000 },
        }];
        let words = vec!["最高".to_string(), "第一".to_string(), "独家".to_string()];
        let hits = match_violations(&segments, &words);
        assert_eq!(hits.len(), 3);
    }
}
