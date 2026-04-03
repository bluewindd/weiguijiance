use lazy_static::lazy_static;
use std::collections::HashMap;

lazy_static! {
    static ref T2S_MAP: HashMap<char, char> = {
        include_str!("../../resources/t2s_table.txt")
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                let mut parts = line.split_whitespace();
                let t = parts.next()?.chars().next()?;
                let s = parts.next()?.chars().next()?;
                Some((t, s))
            })
            .collect()
    };
}

pub fn to_simplified(input: &str) -> String {
    input
        .chars()
        .map(|c| *T2S_MAP.get(&c).unwrap_or(&c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_traditional_to_simplified() {
        assert_eq!(to_simplified("這個產品"), "这个产品");
        assert_eq!(to_simplified("已經確認"), "已经确认");
    }

    #[test]
    fn test_already_simplified_unchanged() {
        let text = "这是简体中文";
        assert_eq!(to_simplified(text), text);
    }
}
