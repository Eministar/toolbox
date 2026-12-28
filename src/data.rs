//! Gespeicherte Daten und die Suche.
use crate::convert::Format;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Serialize, Deserialize)]
pub struct Snippet {
    pub trigger: String,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
pub struct Store {
    pub collection: Vec<String>,
    pub snippets: Vec<Snippet>,
    #[serde(default = "yes")]
    pub auto_update: bool,
    #[serde(default)]
    pub format: Format,
}

fn yes() -> bool {
    true
}

impl Default for Store {
    fn default() -> Self {
        let snippet = |t: &str, x: &str| Snippet { trigger: t.into(), text: x.into() };
        Self {
            auto_update: true,
            format: Format::default(),
            collection: ["•", "·", "→", "—", "|", "✦", "────────────", "═══════ ✦ ═══════", r"¯\_(ツ)_/¯"]
                .map(String::from)
                .to_vec(),
            snippets: vec![
                snippet(";mail", "deine@adresse.de"),
                snippet(";datum", "{datum}"),
                snippet(";zeit", "{zeit}"),
                snippet(";mfg", "Mit freundlichen Grüßen"),
            ],
        }
    }
}

pub fn folder() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("Toolbox")
}

fn path() -> PathBuf {
    folder().join("data.json")
}

fn load() -> Store {
    let Ok(json) = std::fs::read_to_string(path()) else {
        return Store::default();
    };
    serde_json::from_str(&json).unwrap_or_else(|_| {
        // Kaputte Datei aufheben, statt sie beim nächsten Speichern zu überschreiben.
        let _ = std::fs::copy(path(), path().with_extension("json.defekt"));
        Store::default()
    })
}

pub static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(load()));

pub fn save(store: &Store) -> std::io::Result<()> {
    let path = path();
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
    std::fs::rename(tmp, path)
}

/// Zeichen -> (deutscher Name, deutsche Suchwörter), aus dem Unicode-CLDR.
static GERMAN: LazyLock<HashMap<&str, (&str, String)>> = LazyLock::new(|| {
    include_str!("../assets/de.tsv")
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (ch, name, words) = (parts.next()?, parts.next()?, parts.next()?);
            Some((ch, (name, words.to_lowercase())))
        })
        .collect()
});

pub struct Found {
    pub value: String,
    pub label: String,
}

fn found(value: &str, name: &str) -> Found {
    let code: Vec<String> = value.chars().map(|c| format!("U+{:04X}", c as u32)).collect();
    Found {
        value: value.into(),
        label: format!("{value}    {name}    ({})", code.join(" ")),
    }
}

fn german(value: &str) -> Option<&'static (&'static str, String)> {
    GERMAN
        .get(value)
        .or_else(|| GERMAN.get(value.replace('\u{FE0F}', "").as_str()))
}

const LIMIT: usize = 200;

pub fn search_emojis(query: &str) -> Vec<Found> {
    let query = query.trim().to_lowercase();
    emojis::iter()
        .filter_map(|emoji| {
            let de = german(emoji.as_str());
            let name = de.map_or(emoji.name(), |d| d.0);
            let hit = name.to_lowercase().contains(&query)
                || emoji.name().contains(&query)
                || de.is_some_and(|d| d.1.contains(&query));
            hit.then(|| Found {
                value: emoji.as_str().into(),
                label: format!("{}    {name}", emoji.as_str()),
            })
        })
        .take(LIMIT)
        .collect()
}

static NAMES: LazyLock<Vec<(char, String)>> = LazyLock::new(|| {
    (0x21..=0x1FFFF)
        .filter_map(char::from_u32)
        .filter_map(|c| Some((c, unicode_names2::name(c)?.to_string())))
        .filter(|(_, name)| !name.starts_with("CJK"))
        .collect()
});

/// Sucht nach Name (deutsch oder englisch), nach Code wie `U+2500` oder nach dem Zeichen selbst.
pub fn search_unicode(query: &str) -> Vec<Found> {
    let query = query.trim();
    if query.is_empty() {
        return "•·…–—→←↑↓↔✓✗★☆♥©®™€°±×÷≈≠≤≥∞√π─│┌┐└┘═║█▓▒░"
            .chars()
            .map(describe)
            .collect();
    }
    if let Some(hex) = query.strip_prefix("U+").or_else(|| query.strip_prefix("u+")) {
        let c = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
        return c.map(describe).into_iter().collect();
    }
    let mut chars = query.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return vec![describe(c)];
    }

    let lower = query.to_lowercase();
    let mut german_hits: Vec<_> = GERMAN
        .iter()
        .filter(|(_, (name, words))| name.to_lowercase().contains(&lower) || words.contains(&lower))
        .map(|(ch, (name, _))| found(ch, name))
        .collect();
    german_hits.sort_by(|a, b| a.value.cmp(&b.value));

    let upper = query.to_uppercase();
    let english_hits = NAMES
        .iter()
        .filter(|(c, name)| name.contains(&upper) && !GERMAN.contains_key(c.to_string().as_str()))
        .map(|(c, name)| found(&c.to_string(), name));

    german_hits.into_iter().chain(english_hits).take(LIMIT).collect()
}

fn describe(c: char) -> Found {
    let value = c.to_string();
    match german(&value) {
        Some((name, _)) => found(&value, name),
        None => {
            let name = unicode_names2::name(c).map(|n| n.to_string()).unwrap_or_default();
            found(&value, &name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suche() {
        assert!(search_emojis("herz").iter().any(|f| f.value.starts_with('❤')));
        assert_eq!(search_unicode("U+2500")[0].value, "─");
        assert_eq!(search_unicode("→")[0].value, "→");
        assert!(!search_unicode("box drawings").is_empty());
    }
}
