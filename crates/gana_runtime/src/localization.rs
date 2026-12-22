use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralForm {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluralRule {
    English,
    Hindi,
    Slavic,
    Arabic,
    Other,
}
impl PluralRule {
    pub fn form(self, n: i64) -> PluralForm {
        use PluralForm::*;
        let n = n.unsigned_abs();
        match self {
            Self::English if n == 1 => One,
            Self::Hindi if n <= 1 => One,
            Self::Slavic if n % 10 == 1 && n % 100 != 11 => One,
            Self::Slavic if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => Few,
            Self::Slavic => Many,
            Self::Arabic if n == 0 => Zero,
            Self::Arabic if n == 1 => One,
            Self::Arabic if n == 2 => Two,
            Self::Arabic if (3..=10).contains(&(n % 100)) => Few,
            Self::Arabic if (11..=99).contains(&(n % 100)) => Many,
            _ => Other,
        }
    }
}

pub(crate) fn locale(s: &str) -> Result<String, String> {
    if s.is_empty()
        || s.len() > 32
        || s.split('-')
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err("Invalid locale tag".into());
    }
    Ok(s.to_ascii_lowercase())
}

/// Stable identifier for a normalized locale tag, suitable for graph references.
pub fn locale_id(tag: &str) -> Result<u64, String> {
    let tag = locale(tag)?;
    Ok(tag.bytes().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    }))
}

/// Localized strings with explicit plural rules and language fallback.
#[derive(Clone)]
pub struct LocalizationCatalog {
    fallback: String,
    entries: HashMap<(String, String, PluralForm), String>,
    rules: HashMap<String, PluralRule>,
}
impl LocalizationCatalog {
    pub fn new(fallback: &str) -> Result<Self, String> {
        Ok(Self {
            fallback: locale(fallback)?,
            entries: HashMap::new(),
            rules: HashMap::new(),
        })
    }
    pub fn set_fallback(&mut self, tag: &str) -> Result<(), String> {
        self.fallback = locale(tag)?;
        Ok(())
    }

    pub fn rule(&self, tag: &str) -> Result<Option<PluralRule>, String> {
        Ok(self.rules.get(&locale(tag)?).copied())
    }

    pub fn entry(&self, tag: &str, key: &str, form: PluralForm) -> Result<Option<&str>, String> {
        Ok(self
            .entries
            .get(&(locale(tag)?, key.into(), form))
            .map(String::as_str))
    }

    pub fn remove(&mut self, tag: &str, key: &str, form: PluralForm) -> Result<bool, String> {
        Ok(self
            .entries
            .remove(&(locale(tag)?, key.into(), form))
            .is_some())
    }

    pub fn set_rule(&mut self, tag: &str, rule: PluralRule) -> Result<(), String> {
        let tag = locale(tag)?;
        if self.rules.len() >= MAX_CATALOG_RULES && !self.rules.contains_key(&tag) {
            return Err("Too many localization rules".into());
        }
        self.rules.insert(tag, rule);
        Ok(())
    }
    pub fn insert(
        &mut self,
        tag: &str,
        key: &str,
        form: PluralForm,
        text: String,
    ) -> Result<(), String> {
        if key.is_empty() || key.len() > 1024 || text.len() > 1_000_000 {
            return Err("Invalid localization entry".into());
        }
        let entry = (locale(tag)?, key.into(), form);
        if self.entries.len() >= MAX_CATALOG_ENTRIES && !self.entries.contains_key(&entry) {
            return Err("Too many localization entries".into());
        }
        self.entries.insert(entry, text);
        Ok(())
    }
    pub fn translate(&self, tag: &str, key: &str, count: Option<i64>) -> Result<&str, String> {
        let tag = locale(tag)?;
        let language = tag.split('-').next().unwrap();
        let fallback_language = self.fallback.split('-').next().unwrap();
        for candidate in [
            tag.as_str(),
            language,
            self.fallback.as_str(),
            fallback_language,
        ] {
            let rule = self
                .rules
                .get(candidate)
                .or_else(|| self.rules.get(candidate.split('-').next().unwrap()))
                .copied()
                .unwrap_or(PluralRule::Other);
            let form = count.map_or(PluralForm::Other, |n| rule.form(n));
            if let Some(text) = self
                .entries
                .get(&(candidate.into(), key.into(), form))
                .or_else(|| {
                    self.entries
                        .get(&(candidate.into(), key.into(), PluralForm::Other))
                })
            {
                return Ok(text);
            }
        }
        Err(format!("Missing translation: {key}"))
    }
}

/// Substitute named placeholders. Double braces produce literal braces.
pub fn format_message(template: &str, values: &BTreeMap<String, String>) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(v) if v.is_ascii_alphanumeric() || v == '_' => name.push(v),
                        _ => return Err("Invalid message placeholder".into()),
                    }
                }
                if name.is_empty() {
                    return Err("Empty message placeholder".into());
                }
                out.push_str(
                    values
                        .get(&name)
                        .ok_or_else(|| format!("Missing placeholder: {name}"))?,
                );
            }
            '}' => return Err("Unmatched closing brace".into()),
            _ => out.push(c),
        }
        if out.len() > 4_000_000 {
            return Err("Formatted message exceeds limit".into());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locale_ids_resolve_declared_normalized_tags() {
        let mut catalog = LocalizationCatalog::new("en-US").unwrap();
        catalog.set_rule("hi-IN", PluralRule::Hindi).unwrap();
        catalog
            .insert("fr", "hello", PluralForm::Other, "Bonjour".into())
            .unwrap();
        assert_eq!(catalog.locales(), vec!["en-us", "fr", "hi-in"]);
        assert_eq!(
            catalog.locale_for_id(locale_id("HI-in").unwrap()).unwrap(),
            "hi-in"
        );
        assert!(catalog.locale_for_id(locale_id("de").unwrap()).is_err());
        assert!(locale_id("bad tag").is_err());
    }
    #[test]
    fn regional_entries_inherit_language_plural_rules() {
        let mut catalog = LocalizationCatalog::new("en-US").unwrap();
        catalog.set_rule("en", PluralRule::English).unwrap();
        catalog
            .insert("en-US", "item", PluralForm::One, "one".into())
            .unwrap();
        catalog
            .insert("en-US", "item", PluralForm::Other, "many".into())
            .unwrap();
        assert_eq!(catalog.translate("fr", "item", Some(1)).unwrap(), "one");
        assert_eq!(catalog.translate("en-US", "item", Some(2)).unwrap(), "many");
    }
    #[test]
    fn falls_back_by_language_and_formats_named_values() {
        let mut c = LocalizationCatalog::new("en").unwrap();
        c.set_rule("en", PluralRule::English).unwrap();
        c.insert("en", "items", PluralForm::One, "{n} item".into())
            .unwrap();
        c.insert("en", "items", PluralForm::Other, "{n} items".into())
            .unwrap();
        assert_eq!(c.translate("fr-CA", "items", Some(2)).unwrap(), "{n} items");
        let values = BTreeMap::from([("n".into(), "2".into())]);
        assert_eq!(
            format_message(c.translate("en-US", "items", Some(2)).unwrap(), &values).unwrap(),
            "2 items"
        );
        assert_eq!(format_message("{{{n}}}", &values).unwrap(), "{2}");
    }
}

const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;
const MAX_CATALOG_ENTRIES: usize = 16_384;
const MAX_CATALOG_RULES: usize = 256;

impl LocalizationCatalog {
    pub fn fallback_locale(&self) -> &str {
        &self.fallback
    }

    /// Tags explicitly declared by the fallback, rules, or translations.
    pub fn locales(&self) -> Vec<&str> {
        let mut tags = std::collections::BTreeSet::from([self.fallback.as_str()]);
        tags.extend(self.rules.keys().map(String::as_str));
        tags.extend(self.entries.keys().map(|(tag, _, _)| tag.as_str()));
        tags.into_iter().collect()
    }

    /// Resolve a graph reference, rejecting ambiguous identifiers.
    pub fn locale_for_id(&self, id: u64) -> Result<&str, String> {
        let mut found = None;
        for tag in self.locales() {
            if locale_id(tag)? == id && found.replace(tag).is_some() {
                return Err("Ambiguous locale identifier".into());
            }
        }
        found.ok_or_else(|| format!("Unknown locale identifier {id}"))
    }

    /// Encode rules and translations in deterministic order.
    pub fn encode(&self) -> Result<String, String> {
        fn hex(text: &str) -> String {
            use std::fmt::Write;
            let mut out = String::new();
            for byte in text.bytes() {
                write!(&mut out, "{byte:02x}").expect("String writes cannot fail");
            }
            if out.is_empty() {
                "-".into()
            } else {
                out
            }
        }
        let mut out = format!("gana-localization 1\nfallback {}\n", self.fallback);
        let mut rules: Vec<_> = self.rules.iter().collect();
        rules.sort_by_key(|(tag, _)| *tag);
        for (tag, rule) in rules {
            let rule = match rule {
                PluralRule::English => "english",
                PluralRule::Hindi => "hindi",
                PluralRule::Slavic => "slavic",
                PluralRule::Arabic => "arabic",
                PluralRule::Other => "other",
            };
            out.push_str(&format!("rule {tag} {rule}\n"));
        }
        let mut entries: Vec<_> = self.entries.iter().collect();
        entries.sort_by_key(|((tag, key, form), _)| (tag, key, *form as u8));
        for ((tag, key, form), text) in entries {
            let form = match form {
                PluralForm::Zero => "zero",
                PluralForm::One => "one",
                PluralForm::Two => "two",
                PluralForm::Few => "few",
                PluralForm::Many => "many",
                PluralForm::Other => "other",
            };
            out.push_str(&format!("entry {tag} {form} {} {}\n", hex(key), hex(text)));
            if out.len() > MAX_CATALOG_BYTES {
                return Err("Localization catalog exceeds size limit".into());
            }
        }
        if out.len() > MAX_CATALOG_BYTES {
            return Err("Localization catalog exceeds size limit".into());
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        fn unhex(text: &str, max: usize) -> Result<String, String> {
            if text == "-" {
                return Ok(String::new());
            }
            if !text.len().is_multiple_of(2)
                || text.len() / 2 > max
                || !text.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid localization text".into());
            }
            let bytes = text
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ())?, 16)
                        .map_err(|_| ())
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Invalid localization text")?;
            String::from_utf8(bytes).map_err(|_| "Invalid localization UTF-8".into())
        }
        if text.len() > MAX_CATALOG_BYTES {
            return Err("Localization catalog exceeds size limit".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-localization 1") {
            return Err("Unsupported localization catalog".into());
        }
        let fallback = lines
            .next()
            .and_then(|line| line.strip_prefix("fallback "))
            .ok_or("Missing localization fallback")?;
        let mut catalog = Self::new(fallback)?;
        for line in lines {
            let parts: Vec<_> = line.split_whitespace().collect();
            match parts.as_slice() {
                ["rule", tag, rule] => {
                    let tag = locale(tag)?;
                    if catalog.rules.len() >= MAX_CATALOG_RULES || catalog.rules.contains_key(&tag)
                    {
                        return Err("Duplicate or excessive localization rule".into());
                    }
                    let rule = match *rule {
                        "english" => PluralRule::English,
                        "hindi" => PluralRule::Hindi,
                        "slavic" => PluralRule::Slavic,
                        "arabic" => PluralRule::Arabic,
                        "other" => PluralRule::Other,
                        _ => return Err("Invalid localization rule".into()),
                    };
                    catalog.set_rule(&tag, rule)?;
                }
                ["entry", tag, form, key, value] => {
                    let tag = locale(tag)?;
                    let form = match *form {
                        "zero" => PluralForm::Zero,
                        "one" => PluralForm::One,
                        "two" => PluralForm::Two,
                        "few" => PluralForm::Few,
                        "many" => PluralForm::Many,
                        "other" => PluralForm::Other,
                        _ => return Err("Invalid localization plural form".into()),
                    };
                    let key = unhex(key, 1024)?;
                    let value = unhex(value, 1_000_000)?;
                    if catalog.entries.len() >= MAX_CATALOG_ENTRIES
                        || catalog
                            .entries
                            .contains_key(&(tag.clone(), key.clone(), form))
                    {
                        return Err("Duplicate or excessive localization entry".into());
                    }
                    catalog.insert(&tag, &key, form, value)?;
                }
                _ => return Err("Invalid localization record".into()),
            }
        }
        Ok(catalog)
    }
}

#[cfg(test)]
mod catalog_codec_tests {
    use super::*;

    #[test]
    fn catalog_round_trips_and_rejects_duplicate_records() {
        let mut catalog = LocalizationCatalog::new("en-US").unwrap();
        catalog.set_rule("en", PluralRule::English).unwrap();
        catalog
            .insert("en", "hello", PluralForm::Other, "Hello 世界".into())
            .unwrap();
        catalog
            .insert("en", "items", PluralForm::One, "one".into())
            .unwrap();
        let text = catalog.encode().unwrap();
        let restored = LocalizationCatalog::decode(&text).unwrap();
        assert_eq!(restored.encode().unwrap(), text);
        assert_eq!(
            restored.translate("en-GB", "hello", None).unwrap(),
            "Hello 世界"
        );
        let entry = text
            .lines()
            .find(|line| line.starts_with("entry "))
            .unwrap();
        assert!(LocalizationCatalog::decode(&format!("{text}{entry}\n")).is_err());
        assert!(LocalizationCatalog::decode(
            "gana-localization 1\nfallback en\nentry en other zz 61\n"
        )
        .is_err());
        assert!(LocalizationCatalog::decode("gana-localization 2\nfallback en\n").is_err());
    }
}
