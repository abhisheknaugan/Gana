//! Headless, deterministic scheduling of streamed world layer operations.
use crate::world::StreamedGame;
use gana_runtime::{
    PlaySession, SaveRecovery, SaveStore, WorldChangeHistory, WorldChangeLayers, WorldLayerEdit,
    WorldLayerHistory,
};
use std::{io::Read, path::Path};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_EVENTS: usize = 4096;
const MAX_EDITS: usize = 4096;

enum Action {
    Edit(Vec<WorldLayerEdit>),
    Undo,
    Redo,
    Expect { id: u64, enabled: bool },
    Save(String),
    Load(String),
}

struct Event {
    tick: u32,
    action: Action,
}

/// A bounded sequence of operations applied before the specified simulation ticks.
pub struct LayerScript {
    events: Vec<Event>,
}

impl LayerScript {
    /// Read a versioned script. Edit blocks are validated as one transaction at execution.
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut text = String::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Self::decode(&text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Layer script exceeds size limit".into());
        }
        let mut lines = text.lines().enumerate().filter_map(|(i, line)| {
            let line = line.trim();
            (!line.is_empty() && !line.starts_with('#')).then_some((i + 1, line))
        });
        if lines.next().map(|(_, line)| line) != Some("gana-layer-script 1") {
            return Err("Unsupported layer script".into());
        }
        let mut events: Vec<Event> = Vec::new();
        let mut edits_total = 0usize;
        while let Some((line_number, line)) = lines.next() {
            let error = || format!("Invalid layer script at line {line_number}");
            let mut fields = line.split_whitespace();
            if fields.next() != Some("at") {
                return Err(error());
            }
            let tick = fields
                .next()
                .ok_or_else(error)?
                .parse::<u32>()
                .map_err(|_| error())?;
            if tick > 1_000_000
                || events.last().is_some_and(|event| tick < event.tick)
                || events.len() >= MAX_EVENTS
            {
                return Err(error());
            }
            let command = fields.next().ok_or_else(error)?;
            let argument = fields.next();
            if fields.next().is_some() {
                return Err(error());
            }
            let action = match (command, argument) {
                ("edit", None) => {
                    let mut edits = Vec::new();
                    loop {
                        let (number, line) = lines.next().ok_or("Unterminated layer edit block")?;
                        if line == "end" {
                            break;
                        }
                        edits_total += 1;
                        if edits_total > MAX_EDITS {
                            return Err("Too many layer edits".into());
                        }
                        let invalid = || format!("Invalid layer edit at line {number}");
                        let (op, tail) =
                            line.split_once(char::is_whitespace).ok_or_else(invalid)?;
                        let tail = tail.trim_start();
                        let (id, rest) = match tail.split_once(char::is_whitespace) {
                            Some((id, rest)) => (id, Some(rest.trim()).filter(|s| !s.is_empty())),
                            None => (tail, None),
                        };
                        let id = id.parse::<u64>().map_err(|_| invalid())?;
                        if id == 0 {
                            return Err(invalid());
                        }
                        edits.push(match (op, rest) {
                            ("enable", None) => WorldLayerEdit::SetEnabled { id, enabled: true },
                            ("disable", None) => WorldLayerEdit::SetEnabled { id, enabled: false },
                            ("move", Some(index)) => WorldLayerEdit::Move {
                                id,
                                index: index.parse().map_err(|_| invalid())?,
                            },
                            ("rename", Some(name)) => WorldLayerEdit::Rename {
                                id,
                                name: name.into(),
                            },
                            ("remove", None) => WorldLayerEdit::Remove { id },
                            _ => return Err(invalid()),
                        });
                    }
                    if edits.is_empty() {
                        return Err(error());
                    }
                    Action::Edit(edits)
                }
                ("undo", None) => Action::Undo,
                ("redo", None) => Action::Redo,
                ("expect-enabled" | "expect-disabled", Some(id)) => {
                    let id = id.parse::<u64>().map_err(|_| error())?;
                    if id == 0 {
                        return Err(error());
                    }
                    Action::Expect {
                        id,
                        enabled: command == "expect-enabled",
                    }
                }
                ("save" | "load", Some(slot)) => {
                    if !SaveStore::is_valid_slot(slot) {
                        return Err(error());
                    }
                    if command == "save" {
                        Action::Save(slot.into())
                    } else {
                        Action::Load(slot.into())
                    }
                }
                _ => return Err(error()),
            };
            events.push(Event { tick, action });
        }
        Ok(Self { events })
    }

    /// Run events before each tick, including events at the final tick boundary.
    pub fn run(
        &self,
        game: &mut StreamedGame,
        session: &mut PlaySession,
        layers: &mut Option<WorldChangeLayers>,
        ticks: u32,
        checkpoint: Option<(&SaveStore, u128)>,
    ) -> Result<usize, String> {
        if ticks > 1_000_000 || self.events.last().is_some_and(|event| event.tick > ticks) {
            return Err("Layer script exceeds the requested tick range".into());
        }
        if checkpoint.is_none()
            && self
                .events
                .iter()
                .any(|e| matches!(e.action, Action::Save(_) | Action::Load(_)))
        {
            return Err(
                "Layer script save and load require a checkpoint directory and world ID".into(),
            );
        }
        if layers.is_none() {
            return Err("Layer script requires a loaded layer stack".into());
        }
        let mut history = WorldLayerHistory::new(32, 16 * 1024 * 1024)?;
        let mut transforms = WorldChangeHistory::new(32)?;
        let mut tick = 0;
        for event in &self.events {
            game.advance_ticks(session, event.tick - tick)?;
            tick = event.tick;
            let result = (|| -> Result<(), String> {
                match &event.action {
                    Action::Edit(edits) => game.edit_world_layers(
                        layers.as_mut().ok_or("No active layers")?,
                        &mut history,
                        &mut transforms,
                        edits,
                    )?,
                    Action::Undo => {
                        if !game.undo_world_layers(
                            layers.as_mut().ok_or("No active layers")?,
                            &mut history,
                            &mut transforms,
                        )? {
                            return Err("No layer edit to undo".into());
                        }
                    }
                    Action::Redo => {
                        if !game.redo_world_layers(
                            layers.as_mut().ok_or("No active layers")?,
                            &mut history,
                            &mut transforms,
                        )? {
                            return Err("No layer edit to redo".into());
                        }
                    }
                    Action::Expect { id, enabled } => {
                        let layer = layers
                            .as_ref()
                            .ok_or("No active layers")?
                            .layers()
                            .iter()
                            .find(|layer| layer.id() == *id)
                            .ok_or_else(|| format!("Unknown layer {id}"))?;
                        if layer.enabled() != *enabled {
                            return Err(format!("Layer {id} enabled state did not match"));
                        }
                    }
                    Action::Save(slot) => {
                        let (store, id) = checkpoint.ok_or("Missing checkpoint store")?;
                        game.save_checkpoint_with_layers(
                            session,
                            store,
                            slot,
                            id,
                            layers.as_ref().ok_or("No active layers")?,
                        )?;
                    }
                    Action::Load(slot) => {
                        let (store, id) = checkpoint.ok_or("Missing checkpoint store")?;
                        game.load_headless_checkpoint_with_layers(
                            session,
                            store,
                            slot,
                            id,
                            SaveRecovery::PrimaryOnly,
                            &mut transforms,
                            layers,
                            Some(&mut history),
                        )?;
                    }
                }
                game.wait_for_session(session)
            })();
            result.map_err(|e| format!("Layer script at tick {tick}: {e}"))?;
        }
        game.advance_ticks(session, ticks - tick)?;
        Ok(self.events.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_scripts_before_execution() {
        for text in [
            "",
            "gana-layer-script 2",
            "gana-layer-script 1\nat 2 undo\nat 1 redo",
            "gana-layer-script 1\nat 0 edit\nend",
            "gana-layer-script 1\nat 0 edit\nenable 0\nend",
            "gana-layer-script 1\nat 0 edit\nmove 1 nope\nend",
            "gana-layer-script 1\nat 0 save ../escape",
            "gana-layer-script 1\nat 0 edit\nenable 1",
            "gana-layer-script 1\nat 1000001 undo",
        ] {
            assert!(LayerScript::decode(text).is_err(), "{text}");
        }
        assert!(LayerScript::decode("gana-layer-script 1\nat 0 edit\nrename 1 Arrival platform\ndisable 1\nend\nat 0 undo\nat 1 redo").is_ok());
    }
}
