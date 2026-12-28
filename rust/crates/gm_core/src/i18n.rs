//! Live EN / `zh-CN` translator matching `assets/web/language.js` and `assets/web/translations.json`.
//!
//! Lookup semantics:
//! - For [`Locale::En`], returns the English key with `{name}` placeholder interpolation.
//! - For [`Locale::ZhCn`], looks up the exact English key in `translations.json`; if not found
//!   verbatim, tries template-key pattern matching ordered by longest literal text in UTF-16 code
//!   units (preserving JSON file order on equal lengths, matching JavaScript `language.js`), then
//!   falls back to the English key with placeholder interpolation.

use crate::appearance::Locale;
use serde::de::{Deserializer, MapAccess, Visitor};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;

/// Embedded `assets/web/translations.json` bundled directly from the GoodMorning repository.
pub const EMBEDDED_TRANSLATIONS_JSON: &str =
    include_str!("../../../../assets/web/translations.json");

#[derive(Debug, Clone)]
struct PatternEntry {
    /// Alternating literal segments: `literals.len() == names.len() + 1`.
    literals: Vec<String>,
    names: Vec<String>,
    /// Literal length measured in UTF-16 code units, matching JS `String.prototype.length`.
    literal_utf16_len: usize,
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
        let literal_utf16_len: usize = literals.iter().map(|s| s.encode_utf16().count()).sum();
        Some(Self {
            literals,
            names,
            literal_utf16_len,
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

struct OrderedCatalog(Vec<(String, String)>);

impl<'de> serde::Deserialize<'de> for OrderedCatalog {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct CatalogVisitor;

        impl<'de> Visitor<'de> for CatalogVisitor {
            type Value = OrderedCatalog;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object mapping English keys to translated strings")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut entries: Vec<(String, String)> = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, String>()? {
                    if let Some((_, existing)) = entries.iter_mut().find(|(ek, _)| ek == &k) {
                        *existing = v;
                    } else {
                        entries.push((k, v));
                    }
                }
                Ok(OrderedCatalog(entries))
            }
        }

        deserializer.deserialize_map(CatalogVisitor)
    }
}

/// Live EN / `zh-CN` translator backed by `translations.json`.
#[derive(Debug, Clone)]
pub struct Translator {
    catalog: BTreeMap<String, String>,
    patterns: Vec<PatternEntry>,
}

impl Translator {
    /// Parses a `translations.json` object mapping English strings to Simplified Chinese strings,
    /// preserving JSON entry order for equal-length pattern tie-breaking.
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let OrderedCatalog(entries) = serde_json::from_str(raw)?;
        Ok(Self::from_entries(entries))
    }

    /// Builds a translator from ordered `(english, zh_cn)` pairs, preserving tie-breaking order.
    pub fn from_entries(entries: Vec<(String, String)>) -> Self {
        let mut patterns: Vec<PatternEntry> = entries
            .iter()
            .filter_map(|(k, v)| PatternEntry::parse(k, v))
            .collect();
        // Most literal text first (UTF-16 code units, stable sort preserving JSON file order on
        // ties, matching `assets/web/language.js`).
        patterns.sort_by_key(|entry| std::cmp::Reverse(entry.literal_utf16_len));
        let catalog: BTreeMap<String, String> = entries.into_iter().collect();
        Self { catalog, patterns }
    }

    /// Builds a translator from an in-memory map.
    pub fn from_catalog(catalog: BTreeMap<String, String>) -> Self {
        Self::from_entries(catalog.into_iter().collect())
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
    ///
    /// Matches `assets/web/language.js::goodmorningT`: for `Locale::ZhCn`, exact catalog hits use
    /// `args`; otherwise template pattern lookup still runs even when `args` is non-empty,
    /// replacing `args` with the captured values from `key`.
    pub fn t_args(&self, locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
        if locale == Locale::En {
            return interpolate(key, args);
        }
        if let Some(exact) = self.catalog.get(key) {
            return interpolate(exact, args);
        }
        for pattern in &self.patterns {
            if let Some(matched) = pattern.match_input(key) {
                return interpolate(&pattern.template, &matched);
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
            if !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase()) {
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
        // Only ASCII lowercase `[a-z]+` placeholders match `assets/web/language.js`.
        assert_eq!(
            interpolate("Keep {snake_case} and {UPPER}, replace {name}", &[
                ("snake_case", "nope"),
                ("UPPER", "nope"),
                ("name", "ok"),
            ]),
            "Keep {snake_case} and {UPPER}, replace ok"
        );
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
        // Even with explicit args, unmatched key still runs pattern fallback like `language.js`.
        assert_eq!(
            tr.t_args(Locale::ZhCn, "Ask Ada", &[("name", "Eva")]),
            "问问 Ada"
        );
        assert_eq!(tr.t(Locale::ZhCn, "Checked at 08:30"), "08:30 已检查");
        assert_eq!(
            tr.t(Locale::ZhCn, "Missing key stays verbatim"),
            "Missing key stays verbatim"
        );
    }

    #[test]
    fn equal_length_patterns_preserve_json_file_order_and_utf16_length() {
        // Both patterns have equal literal UTF-16 length (3: "Go " / "Go "), and "Z" is listed
        // first in JSON before "A" — JSON file order must win on ties, not alphabetical order.
        let tr = Translator::from_json(
            r#"{
                "{first} ok": "FIRST:{first}",
                "{second} ok": "SECOND:{second}"
            }"#,
        )
        .unwrap();
        assert_eq!(tr.t(Locale::ZhCn, "hello ok"), "FIRST:hello");

        // UTF-16 code unit length: "✨" is 1 code unit (3 UTF-8 bytes), "ab" is 2 code units
        // (2 UTF-8 bytes) — JS `.length` prefers "ab {x}" (2) over "✨ {x}" (1).
        let utf16_tr = Translator::from_json(
            r#"{
                "✨{x}": "STAR:{x}",
                "ab{x}": "AB:{x}"
            }"#,
        )
        .unwrap();
        assert_eq!(utf16_tr.patterns[0].template, "AB:{x}");
        assert_eq!(utf16_tr.patterns[1].template, "STAR:{x}");
    }
}
