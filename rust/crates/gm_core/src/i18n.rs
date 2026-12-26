//! Live EN / `zh-CN` translator matching `assets/web/language.js` and `assets/web/translations.json`.
//!
//! Lookup semantics:
//! - For [`Locale::En`], returns the English key with `{name}` placeholder interpolation.
//! - For [`Locale::ZhCn`], looks up the exact English key in `translations.json`; if not found
//!   verbatim and no explicit interpolation arguments were supplied, tries template-key pattern
//!   matching ordered by longest literal text first (matching `language.js`), then falls back to
//!   the English key verbatim.

use crate::appearance::Locale;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Embedded `assets/web/translations.json` bundled directly from the GoodMorning repository.
pub const EMBEDDED_TRANSLATIONS_JSON: &str =
    include_str!("../../../../assets/web/translations.json");

#[derive(Debug, Clone)]
struct PatternEntry {
    /// Alternating literal segments: `literals.len() == names.len() + 1`.
    literals: Vec<String>,
    names: Vec<String>,
    literal_len: usize,
    key: String,
    template: String,
}

impl PatternEntry {
    fn parse(key: &str, value: &str) -> Option<Self> {
        let mut literals = Vec::new();
        let mut names = Vec::new();
        let bytes = key.as_bytes();
        let mut cursor = 0;
        let mut segment_start = 0;

        while cursor < bytes.len() {
            if bytes[cursor] == b'{'
                && let Some(rel_end) = key[cursor + 1..].find('}')
            {
                let name = &key[cursor + 1..cursor + 1 + rel_end];
                if !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase()) {
                    literals.push(key[segment_start..cursor].to_string());
                    names.push(name.to_string());
                    cursor = cursor + 1 + rel_end + 1;
                    segment_start = cursor;
                    continue;
                }
            }
            cursor += 1;
        }

        if names.is_empty() {
            return None;
        }
        literals.push(key[segment_start..].to_string());
        let literal_len: usize = literals.iter().map(String::len).sum();
        Some(Self {
            literals,
            names,
            literal_len,
            key: key.to_string(),
            template: value.to_string(),
        })
    }

    fn match_input<'a>(&'a self, input: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
        let mut rest = input.strip_prefix(self.literals[0].as_str())?;
        let mut captured = Vec::with_capacity(self.names.len());
        let last_idx = self.names.len() - 1;

        for idx in 0..last_idx {
            let delim = self.literals[idx + 1].as_str();
            // Non-empty lazy match (.+?): require at least one UTF-8 character before delimiter.
            let first_char_len = rest.chars().next()?.len_utf8();
            let pos = if delim.is_empty() {
                first_char_len
            } else {
                let rel = rest[first_char_len..].find(delim)?;
                first_char_len + rel
            };
            captured.push((self.names[idx].as_str(), &rest[..pos]));
            rest = &rest[pos + delim.len()..];
        }

        let suffix = self.literals[last_idx + 1].as_str();
        let tail = rest.strip_suffix(suffix)?;
        if tail.is_empty() {
            return None;
        }
        captured.push((self.names[last_idx].as_str(), tail));
        Some(captured)
    }
}

/// Live EN / `zh-CN` translator backed by `translations.json`.
#[derive(Debug, Clone)]
pub struct Translator {
    catalog: BTreeMap<String, String>,
    patterns: Vec<PatternEntry>,
}

impl Translator {
    /// Parses a `translations.json` object mapping English strings to Simplified Chinese strings.
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let catalog: BTreeMap<String, String> = serde_json::from_str(raw)?;
        Ok(Self::from_catalog(catalog))
    }

    /// Builds a translator from an in-memory map.
    pub fn from_catalog(catalog: BTreeMap<String, String>) -> Self {
        let mut patterns: Vec<PatternEntry> = catalog
            .iter()
            .filter_map(|(k, v)| PatternEntry::parse(k, v))
            .collect();
        // Most literal text first, so "Ask {name} to change this" wins over "Ask {name}".
        patterns.sort_by(|a, b| {
            b.literal_len
                .cmp(&a.literal_len)
                .then_with(|| a.key.cmp(&b.key))
        });
        Self { catalog, patterns }
    }

    /// Returns a lazily initialized singleton loaded from GoodMorning's bundled `translations.json`.
    pub fn embedded() -> &'static Self {
        static INSTANCE: OnceLock<Translator> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            Translator::from_json(EMBEDDED_TRANSLATIONS_JSON)
                .expect("bundled assets/web/translations.json must be valid JSON")
        })
    }

    pub fn len(&self) -> usize {
        self.catalog.len()
    }

    pub fn is_empty(&self) -> bool {
        self.catalog.is_empty()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.catalog.contains_key(key)
    }

    /// Translates `key` into `locale` with no explicit interpolation arguments.
    pub fn t(&self, locale: Locale, key: &str) -> String {
        self.t_args(locale, key, &[])
    }

    /// Translates `key` into `locale`, interpolating `{name}` placeholders from `args`.
    pub fn t_args(&self, locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
        if locale == Locale::En {
            return interpolate(key, args);
        }
        if let Some(exact) = self.catalog.get(key) {
            return interpolate(exact, args);
        }
        if args.is_empty() {
            for pattern in &self.patterns {
                if let Some(matched) = pattern.match_input(key) {
                    return interpolate(&pattern.template, &matched);
                }
            }
        }
        interpolate(key, args)
    }
}

/// Replaces `{name}` placeholders using `args`, leaving unknown placeholders intact.
pub fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel_end) = template[i + 1..].find('}')
        {
            let name = &template[i + 1..i + 1 + rel_end];
            if !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                if let Some((_, val)) = args.iter().find(|(k, _)| *k == name) {
                    out.push_str(val);
                } else {
                    out.push_str(&template[i..=i + 1 + rel_end]);
                }
                i = i + 1 + rel_end + 1;
                continue;
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_translations_parse_and_translate_core_ui_labels() {
        let tr = Translator::embedded();
        assert!(tr.len() > 500, "expected full GoodMorning catalog");

        assert_eq!(tr.t(Locale::En, "Tasks"), "Tasks");
        assert_eq!(tr.t(Locale::ZhCn, "Tasks"), "待办任务");
        assert_eq!(tr.t(Locale::ZhCn, "Undo"), "撤销");
        assert_eq!(tr.t(Locale::ZhCn, "All day"), "全天");
        assert_eq!(tr.t(Locale::ZhCn, "TBC"), "时间待确认");
    }

    #[test]
    fn placeholder_interpolation_works_in_en_and_zh_cn() {
        let tr = Translator::embedded();
        assert_eq!(
            tr.t_args(Locale::En, "Due: {date}", &[("date", "Oct 12")]),
            "Due: Oct 12"
        );
        assert_eq!(
            tr.t_args(Locale::ZhCn, "Due: {date}", &[("date", "10月12日")]),
            "截止：10月12日"
        );
        assert_eq!(
            tr.t_args(Locale::ZhCn, "{count} events", &[("count", "3")]),
            "3 个日程"
        );
        // Unsupplied placeholder stays intact.
        assert_eq!(tr.t_args(Locale::En, "Hello {name}", &[]), "Hello {name}");
    }

    #[test]
    fn pattern_matching_matches_language_js_longest_literal_first() {
        let tr = Translator::from_json(
            r#"{
                "Ask {name}": "问问 {name}",
                "Ask {name} to change this": "让 {name} 帮忙修改",
                "Checked at {time}": "{time} 已检查"
            }"#,
        )
        .unwrap();

        assert_eq!(
            tr.t(Locale::ZhCn, "Ask Ada to change this"),
            "让 Ada 帮忙修改"
        );
        assert_eq!(tr.t(Locale::ZhCn, "Ask Ada"), "问问 Ada");
        assert_eq!(tr.t(Locale::ZhCn, "Checked at 08:30"), "08:30 已检查");
        assert_eq!(
            tr.t(Locale::ZhCn, "Missing key stays verbatim"),
            "Missing key stays verbatim"
        );
    }
}
