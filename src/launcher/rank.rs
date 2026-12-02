//! Fuzzy matching (nucleo, the matcher behind the Helix editor) and learned
//! ranking: things you pick often and recently float up.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::{Deserialize, Serialize};

use crate::util::home;

pub struct Fuzzy {
    matcher: Matcher,
    buf: Vec<char>,
    pattern: Pattern,
}

impl Fuzzy {
    pub fn new(query: &str) -> Self {
        Fuzzy {
            matcher: Matcher::new(Config::DEFAULT),
            buf: Vec::new(),
            pattern: Pattern::parse(query, CaseMatching::Smart, Normalization::Smart),
        }
    }

    pub fn score(&mut self, haystack: &str) -> Option<u32> {
        self.pattern.score(Utf32Str::new(haystack, &mut self.buf), &mut self.matcher)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Use {
    count: u32,
    last: u64,
}

/// How often and how recently each item was picked.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Frecency {
    uses: HashMap<String, Use>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("papershell/launcher.json")
}

impl Frecency {
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string(self) {
            let _ = std::fs::write(p, s);
        }
    }

    pub fn record(&mut self, key: &str) {
        let u = self.uses.entry(key.to_owned()).or_default();
        u.count = u.count.saturating_add(1);
        u.last = now();
        self.save();
    }

    /// Ranking bonus: frequency, faded by age.
    pub fn bonus(&self, key: &str) -> i64 {
        let Some(u) = self.uses.get(key) else { return 0 };
        let age_h = now().saturating_sub(u.last) / 3600;
        let fade = match age_h {
            0..24 => 1.0,
            24..168 => 0.6,
            168..720 => 0.3,
            _ => 0.1,
        };
        (u.count.min(50) as f64 * 14.0 * fade) as i64
    }

    /// Keys with the highest bonus, best first.
    pub fn top(&self, n: usize) -> Vec<String> {
        let mut v: Vec<(&String, i64)> = self.uses.keys().map(|k| (k, self.bonus(k))).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        v.into_iter().take(n).map(|(k, _)| k.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_prefers_tight_matches() {
        let mut f = Fuzzy::new("fx");
        let ff = f.score("Firefox").unwrap();
        assert!(f.score("Files").is_none());
        let mut g = Fuzzy::new("fire");
        assert!(g.score("Firefox").unwrap() > g.score("Microsoft Edge Fire").unwrap_or(0) / 2);
        assert!(ff > 0);
    }

    #[test]
    fn recent_use_ranks_higher() {
        let mut f = Frecency::default();
        f.uses.insert("a".into(), Use { count: 3, last: now() });
        f.uses.insert("b".into(), Use { count: 3, last: now() - 40 * 24 * 3600 });
        assert!(f.bonus("a") > f.bonus("b"));
        assert_eq!(f.top(1), vec!["a".to_string()]);
    }
}
