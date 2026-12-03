//! UI translations. The English text in the code is the key; `locales/<lang>.json`
//! maps it to the translation. Missing entries fall back to English.
//! The language is picked once from the OS locale.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

/// (locale prefix, file). Add a language here and drop its JSON into `locales/`.
const LOCALES: &[(&str, &str)] = &[("de", include_str!("../locales/de.json"))];

fn table() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let locale = sys_locale::get_locale().unwrap_or_default().to_ascii_lowercase();
        let Some((lang, json)) = LOCALES.iter().find(|(l, _)| locale.starts_with(l)) else { return HashMap::new() };
        match serde_json::from_str::<HashMap<String, String>>(json) {
            // Leaked once at startup so lookups can hand out &'static str.
            Ok(m) => m.into_iter().map(|(k, v)| (&*k.leak(), &*v.leak())).collect(),
            Err(e) => {
                log::warn!("locales/{}.json is invalid, using English: {}", lang, e);
                HashMap::new()
            }
        }
    })
}

/// Translate `en`, or return it unchanged when there is no translation.
pub fn t(en: &'static str) -> &'static str {
    table().get(en).copied().unwrap_or(en)
}

/// Replace each `{}` in `pattern` with the next argument.
pub fn fill(pattern: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut args = args.iter();
    let mut parts = pattern.split("{}");
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some(a) = args.next() {
            out.push_str(&a.to_string());
        }
        out.push_str(part);
    }
    out
}

/// Translated `format!`. Only plain `{}` placeholders; format numbers before passing them.
#[macro_export]
macro_rules! tf {
    ($en:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::t($en), &[$(&$arg as &dyn std::fmt::Display),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_in_order() {
        assert_eq!(fill("{} of {}", &[&1, &"two"]), "1 of two");
        assert_eq!(fill("no args", &[]), "no args");
    }

    /// Every string literal passed to `t(...)` or `tf!(...)` in src/.
    fn keys_in_source() -> Vec<String> {
        let mut keys = Vec::new();
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        for entry in walkdir::WalkDir::new(src).into_iter().flatten() {
            if entry.path().extension().is_none_or(|e| e != "rs") || entry.file_name() == "i18n.rs" {
                continue;
            }
            let text = std::fs::read_to_string(entry.path()).unwrap();
            for opener in ["t(", "tf!("] {
                for (i, _) in text.match_indices(opener) {
                    let before = text[..i].chars().last().unwrap_or(' ');
                    if before.is_alphanumeric() || before == '_' {
                        continue;
                    }
                    let rest = text[i + opener.len()..].trim_start();
                    if let Some(lit) = rest.strip_prefix('"') {
                        keys.push(read_literal(lit));
                    }
                }
            }
        }
        keys
    }

    fn read_literal(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some(o) => out.push(o),
                    None => break,
                },
                c => out.push(c),
            }
        }
        out
    }

    #[test]
    fn every_locale_is_complete_and_consistent() {
        let keys = keys_in_source();
        assert!(keys.len() > 100, "scanner found only {} keys", keys.len());
        for (lang, json) in LOCALES {
            let map: HashMap<String, String> = serde_json::from_str(json).unwrap_or_else(|e| panic!("locales/{}.json: {}", lang, e));
            let missing: Vec<_> = keys.iter().filter(|k| !map.contains_key(*k)).collect();
            assert!(missing.is_empty(), "locales/{}.json is missing: {:#?}", lang, missing);
            for (k, v) in &map {
                assert_eq!(k.matches("{}").count(), v.matches("{}").count(), "locales/{}.json: placeholder count differs for {:?}", lang, k);
            }
        }
    }
}
