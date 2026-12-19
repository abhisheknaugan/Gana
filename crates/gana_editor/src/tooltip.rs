use crate::editor::{Command, TOP};

pub struct Tool {
    pub x: i32,
    pub width: i32,
    pub label: &'static str,
    pub hint: &'static str,
    pub command: Option<Command>,
}

pub const TOOLS: [Tool; 9] = [
    Tool {
        x: 100,
        width: 48,
        label: "New",
        hint: "New scene  --  Ctrl+N",
        command: Some(Command::New),
    },
    Tool {
        x: 154,
        width: 48,
        label: "Open",
        hint: "Open scene  --  Ctrl+O",
        command: Some(Command::Open),
    },
    Tool {
        x: 208,
        width: 48,
        label: "Save",
        hint: "Save scene  --  Ctrl+S",
        command: Some(Command::Save),
    },
    Tool {
        x: 268,
        width: 83,
        label: "+ Cube",
        hint: "Add a cube to the scene",
        command: Some(Command::AddCube),
    },
    Tool {
        x: 386,
        width: 64,
        label: "Move",
        hint: "Move selection  --  1",
        command: Some(Command::Move),
    },
    Tool {
        x: 455,
        width: 68,
        label: "Rotate",
        hint: "Rotate selection  --  2",
        command: Some(Command::Rotate),
    },
    Tool {
        x: 528,
        width: 63,
        label: "Scale",
        hint: "Scale selection  --  3",
        command: Some(Command::Scale),
    },
    Tool {
        x: 608,
        width: 66,
        label: "Snap",
        hint: "Toggle snapping  --  G",
        command: Some(Command::ToggleSnap),
    },
    Tool {
        x: 690,
        width: 82,
        label: "Search",
        hint: "Find a command  --  Ctrl+P",
        command: None,
    },
];

pub fn hit(x: i32, y: i32) -> Option<usize> {
    if !(10..41).contains(&y) || y >= TOP {
        return None;
    }
    TOOLS
        .iter()
        .position(|tool| (tool.x..tool.x + tool.width).contains(&x))
}

#[derive(Default)]
pub struct Hover {
    target: Option<usize>,
    pub visible: bool,
}

impl Hover {
    pub fn update(&mut self, x: i32, y: i32) -> bool {
        let target = hit(x, y);
        if target == self.target {
            return false;
        }
        self.target = target;
        self.visible = false;
        true
    }

    pub fn clear(&mut self) {
        self.target = None;
        self.visible = false;
    }

    pub fn reveal(&mut self, x: i32, y: i32) {
        self.visible = self.target.is_some() && self.target == hit(x, y);
    }

    pub fn current(&self) -> Option<&'static Tool> {
        self.target
            .filter(|_| self.visible)
            .map(|index| &TOOLS[index])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_hit_testing_respects_gaps_and_edges() {
        for (index, tool) in TOOLS.iter().enumerate() {
            assert_eq!(hit(tool.x, 10), Some(index));
            assert_eq!(hit(tool.x + tool.width - 1, 40), Some(index));
            assert_eq!(hit(tool.x + tool.width, 20), None);
            assert_eq!(hit(tool.x, 41), None);
        }
    }

    #[test]
    fn hover_reveals_only_the_current_tool() {
        let mut hover = Hover::default();
        assert!(hover.update(110, 20));
        assert!(hover.current().is_none());
        hover.reveal(110, 20);
        assert_eq!(hover.current().unwrap().label, "New");
        assert!(!hover.update(120, 20));
        assert!(hover.update(160, 20));
        hover.reveal(110, 20);
        assert!(hover.current().is_none());
        hover.reveal(160, 20);
        assert_eq!(hover.current().unwrap().label, "Open");
        hover.clear();
        assert!(hover.current().is_none());
    }
}
