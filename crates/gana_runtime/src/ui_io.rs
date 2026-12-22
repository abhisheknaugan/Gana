//! Versioned, bounded UI documents for editor and runtime use.
use crate::{UiContent, UiLayout, UiLength, UiNode, UiTree};
use std::fmt::Write;

const HEADER: &str = "gana-ui 2";
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_NODES: usize = 16_384;
const MAX_TEXT_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub struct UiDocument {
    pub nodes: Vec<UiNode>,
}

impl UiDocument {
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.iter().any(|n| {
            matches!(&n.content, UiContent::Label(s) | UiContent::Button(s) if s.len() > MAX_TEXT_BYTES)
        }) {
            return Err("UI text exceeds the size limit".into());
        }
        UiTree::new(self.nodes.clone()).map(|_| ())
    }

    pub fn tree(&self) -> Result<UiTree, String> {
        self.validate()?;
        UiTree::new(self.nodes.clone())
    }

    pub fn encode(&self) -> Result<String, String> {
        self.validate()?;
        let mut out = format!("{HEADER}\n");
        let length = |v: UiLength| match v {
            UiLength::Pixels(n) => format!("p{n}"),
            UiLength::Fraction(n) => format!("f{n}"),
            UiLength::Fill => "fill".into(),
        };
        for n in &self.nodes {
            let parent = n.parent.map_or_else(|| "-".into(), |id| id.to_string());
            let (kind, payload) = match &n.content {
                UiContent::Panel => ("panel", "-".into()),
                UiContent::Image(id) => ("image", id.to_string()),
                UiContent::Label(s) | UiContent::Button(s) => {
                    let mut hex = String::new();
                    for byte in s.as_bytes() {
                        write!(&mut hex, "{byte:02x}").map_err(|e| e.to_string())?;
                    }
                    let kind = if matches!(n.content, UiContent::Label(_)) {
                        "label"
                    } else {
                        "button"
                    };
                    (kind, if hex.is_empty() { "-".into() } else { hex })
                }
            };
            let layout = match n.layout {
                UiLayout::Overlay => "overlay",
                UiLayout::Row => "row",
                UiLayout::Column => "column",
            };
            let key = n.localization_key.as_ref().map_or_else(
                || "-".into(),
                |key| {
                    key.bytes()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>()
                },
            );
            writeln!(
                &mut out,
                "node {} {parent} {kind} {payload} {} {} {} {} {} {} {layout} {} {} {} {} {} {} {} {} {} {}",
                n.id, length(n.size[0]), length(n.size[1]),
                n.anchor[0], n.anchor[1], n.offset[0], n.offset[1],
                n.padding, n.gap, u8::from(n.clip), u8::from(n.visible), u8::from(n.enabled),
                n.color[0], n.color[1], n.color[2], n.color[3], key
            ).map_err(|e| e.to_string())?;
            if out.len() > MAX_BYTES {
                return Err("UI document exceeds the size limit".into());
            }
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("UI document exceeds the size limit".into());
        }
        let mut lines = text.lines();
        let version = match lines.next() {
            Some(HEADER) => 2,
            Some("gana-ui 1") => 1,
            _ => return Err("Unsupported UI document".into()),
        };
        let invalid = || "Invalid UI record".to_string();
        let number = |s: &str| s.parse::<f32>().map_err(|_| invalid());
        let flag = |s: &str| match s {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err(invalid()),
        };
        let length = |s: &str| -> Result<UiLength, String> {
            if s == "fill" {
                Ok(UiLength::Fill)
            } else if let Some(n) = s.strip_prefix('p') {
                Ok(UiLength::Pixels(number(n)?))
            } else if let Some(n) = s.strip_prefix('f') {
                Ok(UiLength::Fraction(number(n)?))
            } else {
                Err(invalid())
            }
        };
        let mut nodes = Vec::new();
        for line in lines.filter(|line| !line.trim().is_empty()) {
            if nodes.len() >= MAX_NODES {
                return Err("Too many UI nodes".into());
            }
            let p: Vec<_> = line.split_whitespace().collect();
            if p.len() != 20 + version || p[0] != "node" {
                return Err(invalid());
            }
            let content = match p[3] {
                "panel" if p[4] == "-" => UiContent::Panel,
                "image" => UiContent::Image(p[4].parse().map_err(|_| invalid())?),
                "label" | "button" => {
                    let hex = if p[4] == "-" { "" } else { p[4] };
                    if !hex.bytes().all(|b| b.is_ascii_hexdigit())
                        || hex.len() % 2 != 0
                        || hex.len() / 2 > MAX_TEXT_BYTES
                    {
                        return Err(invalid());
                    }
                    let bytes: Result<Vec<_>, _> = hex
                        .as_bytes()
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16))
                        .collect();
                    let value =
                        String::from_utf8(bytes.map_err(|_| invalid())?).map_err(|_| invalid())?;
                    if p[3] == "label" {
                        UiContent::Label(value)
                    } else {
                        UiContent::Button(value)
                    }
                }
                _ => return Err(invalid()),
            };
            nodes.push(UiNode {
                id: p[1].parse().map_err(|_| invalid())?,
                parent: if p[2] == "-" {
                    None
                } else {
                    Some(p[2].parse().map_err(|_| invalid())?)
                },
                content,
                localization_key: if version == 1 || p[21] == "-" {
                    None
                } else {
                    let hex = p[21];
                    if !hex.len().is_multiple_of(2)
                        || hex.len() > 2048
                        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return Err(invalid());
                    }
                    let bytes = hex
                        .as_bytes()
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|_| invalid())?;
                    Some(String::from_utf8(bytes).map_err(|_| invalid())?)
                },
                size: [length(p[5])?, length(p[6])?],
                anchor: [number(p[7])?, number(p[8])?],
                offset: [number(p[9])?, number(p[10])?],
                layout: match p[11] {
                    "overlay" => UiLayout::Overlay,
                    "row" => UiLayout::Row,
                    "column" => UiLayout::Column,
                    _ => return Err(invalid()),
                },
                padding: number(p[12])?,
                gap: number(p[13])?,
                clip: flag(p[14])?,
                visible: flag(p[15])?,
                enabled: flag(p[16])?,
                color: [
                    number(p[17])?,
                    number(p[18])?,
                    number(p[19])?,
                    number(p[20])?,
                ],
            });
        }
        let document = Self { nodes };
        document.validate()?;
        Ok(document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_ui_keys_round_trip_and_switch_without_losing_fallback() {
        use crate::{LocalizationCatalog, PluralForm, UiEvent};
        let root = UiNode::panel(1, None);
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Start".into());
        button.localization_key = Some("menu.start".into());
        let doc = UiDocument {
            nodes: vec![root, button],
        };
        let encoded = doc.encode().unwrap();
        assert_eq!(UiDocument::decode(&encoded).unwrap(), doc);
        let mut catalog = LocalizationCatalog::new("en").unwrap();
        catalog
            .insert("fr", "menu.start", PluralForm::Other, "Demarrer".into())
            .unwrap();
        let mut tree = doc.tree().unwrap();
        assert_eq!(tree.localize(&catalog, "fr-CA").unwrap(), 0);
        assert!(tree
            .layout(800., 600.)
            .unwrap()
            .iter()
            .any(|d| d.content == UiContent::Button("Demarrer".into())));
        assert_eq!(tree.focus_next(), Some(UiEvent::Focus(2)));
        assert_eq!(tree.localize(&catalog, "de").unwrap(), 1);
        let draws = tree.layout(800., 600.).unwrap();
        assert!(draws
            .iter()
            .any(|d| d.content == UiContent::Button("Start".into()) && d.focused));
        assert!(tree.localize(&catalog, "bad tag").is_err());
        let legacy = encoded
            .lines()
            .map(|line| {
                if line == "gana-ui 2" {
                    "gana-ui 1".to_string()
                } else {
                    line.rsplit_once(' ').unwrap().0.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(UiDocument::decode(&legacy).unwrap().nodes[1]
            .localization_key
            .is_none());
    }

    #[test]
    fn documents_round_trip_and_reject_invalid_data() {
        let root = UiNode::panel(1, None);
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Start 世界".into());
        button.size = [UiLength::Pixels(120.), UiLength::Fraction(0.5)];
        let document = UiDocument {
            nodes: vec![root, button],
        };
        let encoded = document.encode().unwrap();
        assert_eq!(UiDocument::decode(&encoded).unwrap(), document);
        assert_eq!(
            document.tree().unwrap().layout(800., 600.).unwrap().len(),
            2
        );
        assert!(UiDocument::decode(&encoded.replace("node 2 1", "node 2 9")).is_err());
        assert!(UiDocument::decode(&encoded.replace("p120", "pNaN")).is_err());
        assert!(UiDocument::decode(&encoded.replace("537461", "zz7461")).is_err());
        assert!(UiDocument::decode("gana-ui 2\n").is_err());
    }
}
