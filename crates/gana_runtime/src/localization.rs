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
#[derive(Clone, Copy, Debug)]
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

fn locale(s: &str) -> Result<String, String> {
    if s.is_empty()
        || s.len() > 32
        || s.split('-')
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err("Invalid locale tag".into());
    }
    Ok(s.to_ascii_lowercase())
}

/// Localized strings with explicit plural rules and language fallback.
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
    pub fn set_rule(&mut self, tag: &str, rule: PluralRule) -> Result<(), String> {
        self.rules.insert(locale(tag)?, rule);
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
        self.entries.insert((locale(tag)?, key.into(), form), text);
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
