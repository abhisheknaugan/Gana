use gana_runtime::{UiContent, UiDocument, UiLayout, UiLength, UiNode, UiTree};

#[derive(Clone)]
struct Snapshot {
    document: UiDocument,
    selected: u64,
}

struct Drag {
    before: Snapshot,
    start: [f32; 2],
    offset: [f32; 2],
}

/// Editable copy. Binding takes a validated snapshot into the scene.
pub struct UiEditor {
    pub document: UiDocument,
    pub selected: u64,
    pub active: bool,
    preview: Option<UiTree>,
    localization_preview: Option<(gana_runtime::LocalizationCatalog, String)>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    drag: Option<Drag>,
}

impl Default for UiEditor {
    fn default() -> Self {
        let mut root = UiNode::panel(1, None);
        root.layout = UiLayout::Column;
        root.color = [0.; 4];
        Self {
            document: UiDocument { nodes: vec![root] },
            selected: 1,
            active: false,
            preview: None,
            localization_preview: None,
            undo: Vec::new(),
            redo: Vec::new(),
            drag: None,
        }
    }
}

impl UiEditor {
    pub fn from_document(document: UiDocument) -> Result<Self, String> {
        document.validate()?;
        let selected = document
            .nodes
            .iter()
            .find(|n| n.parent.is_none())
            .ok_or("Missing UI root")?
            .id;
        Ok(Self {
            document,
            selected,
            active: true,
            preview: None,
            localization_preview: None,
            undo: Vec::new(),
            redo: Vec::new(),
            drag: None,
        })
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            document: self.document.clone(),
            selected: self.selected,
        }
    }

    fn record(&mut self, before: Snapshot) {
        if before.document == self.document {
            return;
        }
        if self.undo.len() == 32 {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
        self.preview = None;
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.document = snapshot.document;
        self.selected = snapshot.selected;
        self.preview = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(previous);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(next);
        true
    }

    pub fn begin_drag(&mut self, point: [f32; 2]) -> bool {
        if self.drag.is_some() || self.select_at(point).is_none() {
            return false;
        }
        let Some(node) = self.selected_node().filter(|node| node.parent.is_some()) else {
            return false;
        };
        self.drag = Some(Drag {
            before: self.snapshot(),
            start: point,
            offset: node.offset,
        });
        true
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn drag_to(&mut self, point: [f32; 2]) {
        let Some(drag) = &self.drag else { return };
        if !point.iter().all(|v| v.is_finite()) {
            return;
        }
        if let Some(node) = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
        {
            node.offset = std::array::from_fn(|i| {
                (drag.offset[i] + point[i] - drag.start[i]).clamp(-1e6, 1e6)
            });
            self.preview = None;
        }
    }

    pub fn end_drag(&mut self, cancel: bool) {
        let Some(drag) = self.drag.take() else { return };
        if cancel {
            self.restore(drag.before);
        } else {
            self.record(drag.before);
        }
    }

    pub fn layout_preview(&mut self, width: f32, height: f32) -> Result<(), String> {
        if self.preview.is_none() {
            let mut tree = self.document.tree()?;
            if let Some((catalog, locale)) = &self.localization_preview {
                tree.localize(catalog, locale)?;
            }
            self.preview = Some(tree);
        }
        self.preview.as_mut().unwrap().layout(width, height)?;
        Ok(())
    }

    /// Preview a snapshot of the catalog without modifying the UI document.
    pub fn preview_localization(
        &mut self,
        catalog: &gana_runtime::LocalizationCatalog,
        locale: &str,
    ) -> Result<usize, String> {
        let mut tree = self.document.tree()?;
        let missing = tree.localize(catalog, locale)?;
        self.localization_preview = Some((catalog.clone(), locale.to_string()));
        self.preview = Some(tree);
        Ok(missing)
    }

    pub fn clear_localization_preview(&mut self) {
        self.localization_preview = None;
        self.preview = None;
    }

    pub fn preview(&self) -> Option<&UiTree> {
        self.preview.as_ref()
    }

    pub fn select_at(&mut self, point: [f32; 2]) -> Option<u64> {
        let id = self.preview.as_ref()?.node_at(point)?;
        self.selected = id;
        Some(id)
    }

    pub fn selected_node(&self) -> Option<&UiNode> {
        self.document.nodes.iter().find(|n| n.id == self.selected)
    }

    pub fn add(&mut self, content: UiContent) -> Result<u64, String> {
        let before = self.snapshot();
        let selected = self.selected_node().ok_or("Select a UI node")?;
        let parent = if matches!(selected.content, UiContent::Panel) {
            selected.id
        } else {
            selected.parent.ok_or("Select a panel")?
        };
        let id = self
            .document
            .nodes
            .iter()
            .map(|n| n.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("UI node ID limit reached")?;
        let mut node = UiNode::panel(id, Some(parent));
        node.size = match content {
            UiContent::Panel => [UiLength::Pixels(300.), UiLength::Pixels(160.)],
            UiContent::Label(_) => [UiLength::Pixels(240.), UiLength::Pixels(32.)],
            UiContent::Button(_) => [UiLength::Pixels(160.), UiLength::Pixels(40.)],
            UiContent::Image(_) => [UiLength::Pixels(128.); 2],
        };
        node.color = [0.2, 0.25, 0.32, 1.];
        if matches!(content, UiContent::Label(_)) {
            node.color = [1.; 4];
        }
        node.content = content;
        self.document.nodes.push(node);
        if let Err(error) = self.document.validate() {
            self.document.nodes.pop();
            return Err(error);
        }
        self.selected = id;
        self.record(before);
        Ok(id)
    }

    pub fn next(&mut self) {
        let nodes = &self.document.nodes;
        if let Some(index) = nodes.iter().position(|n| n.id == self.selected) {
            self.selected = nodes[(index + 1) % nodes.len()].id;
        }
    }

    pub fn parent(&mut self) {
        if let Some(parent) = self.selected_node().and_then(|n| n.parent) {
            self.selected = parent;
        }
    }

    pub fn delete(&mut self) -> Result<(), String> {
        let before = self.snapshot();
        let parent = self
            .selected_node()
            .and_then(|n| n.parent)
            .ok_or("Cannot delete the UI root")?;
        let mut removed = std::collections::HashSet::from([self.selected]);
        loop {
            let before = removed.len();
            for n in &self.document.nodes {
                if n.parent.is_some_and(|p| removed.contains(&p)) {
                    removed.insert(n.id);
                }
            }
            if before == removed.len() {
                break;
            }
        }
        self.document.nodes.retain(|n| !removed.contains(&n.id));
        self.selected = parent;
        self.record(before);
        Ok(())
    }

    pub fn cycle_layout(&mut self) -> Result<(), String> {
        let before = self.snapshot();
        let node = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
            .ok_or("Select a UI node")?;
        if !matches!(node.content, UiContent::Panel) {
            return Err("Select a UI panel".into());
        }
        node.layout = match node.layout {
            UiLayout::Overlay => UiLayout::Row,
            UiLayout::Row => UiLayout::Column,
            UiLayout::Column => UiLayout::Overlay,
        };
        self.record(before);
        Ok(())
    }

    pub fn text(&self) -> Option<&str> {
        match &self.selected_node()?.content {
            UiContent::Label(s) | UiContent::Button(s) => Some(s),
            _ => None,
        }
    }

    pub fn image(&self) -> Option<u64> {
        match self.selected_node()?.content {
            UiContent::Image(id) => Some(id),
            _ => None,
        }
    }

    pub fn set_image(&mut self, id: u64) -> Result<(), String> {
        if id == 0 {
            return Err("Enter a positive texture ID".into());
        }
        let before = self.snapshot();
        let node = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
            .ok_or("Select a UI node")?;
        if !matches!(node.content, UiContent::Image(_)) {
            return Err("Select a UI image".into());
        }
        node.content = UiContent::Image(id);
        self.record(before);
        Ok(())
    }

    pub fn set_localization_key(&mut self, key: Option<String>) -> Result<(), String> {
        if key
            .as_ref()
            .is_some_and(|key| key.is_empty() || key.len() > 1024)
        {
            return Err("Invalid UI translation key".into());
        }
        let before = self.snapshot();
        let node = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
            .ok_or("Select a UI node")?;
        if !matches!(node.content, UiContent::Label(_) | UiContent::Button(_)) {
            return Err("Select a UI label or button".into());
        }
        node.localization_key = key;
        self.record(before);
        Ok(())
    }

    pub fn set_text(&mut self, text: String) -> Result<(), String> {
        let before = self.snapshot();
        let node = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
            .ok_or("Select a UI node")?;
        let old = node.content.clone();
        match &mut node.content {
            UiContent::Label(s) | UiContent::Button(s) => *s = text,
            _ => return Err("Select a UI label or button".into()),
        }
        if let Err(error) = self.document.validate() {
            self.document
                .nodes
                .iter_mut()
                .find(|n| n.id == self.selected)
                .unwrap()
                .content = old;
            return Err(error);
        }
        self.record(before);
        Ok(())
    }

    pub fn value(&self, field: usize) -> Option<f32> {
        let node = self.selected_node()?;
        match field {
            0 | 1 => match node.size[field] {
                UiLength::Pixels(v) => Some(v),
                _ => None,
            },
            2 | 3 => Some(node.offset[field - 2]),
            4 => Some(node.padding),
            5 => Some(node.gap),
            6..=9 => Some(node.color[field - 6]),
            10 | 11 => Some(node.anchor[field - 10]),
            12 | 13 => match node.size[field - 12] {
                UiLength::Fraction(v) => Some(v),
                _ => Some(0.5),
            },
            _ => None,
        }
    }

    pub fn set_value(&mut self, field: usize, value: f32) -> Result<(), String> {
        let before = self.snapshot();
        let node = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
            .ok_or("Select a UI node")?;
        let old = node.clone();
        match field {
            0 | 1 => node.size[field] = UiLength::Pixels(value),
            2 | 3 => node.offset[field - 2] = value,
            4 => node.padding = value,
            5 => node.gap = value,
            6..=9 => node.color[field - 6] = value,
            10 | 11 => node.anchor[field - 10] = value,
            12 | 13 => node.size[field - 12] = UiLength::Fraction(value),
            _ => return Err("Invalid UI field".into()),
        }
        if let Err(error) = self.document.validate() {
            *self
                .document
                .nodes
                .iter_mut()
                .find(|n| n.id == self.selected)
                .unwrap() = old;
            return Err(error);
        }
        self.record(before);
        Ok(())
    }

    pub fn toggle(&mut self, enabled: bool) -> Result<(), String> {
        let before = self.snapshot();
        let node = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
            .ok_or("Select a UI node")?;
        if enabled {
            node.enabled = !node.enabled;
        } else {
            node.visible = !node.visible;
        }
        self.record(before);
        Ok(())
    }

    pub fn fill(&mut self, axis: usize) -> Result<(), String> {
        if axis > 1 {
            return Err("Invalid UI axis".into());
        }
        let before = self.snapshot();
        let node = self
            .document
            .nodes
            .iter_mut()
            .find(|n| n.id == self.selected)
            .ok_or("Select a UI node")?;
        node.size[axis] = UiLength::Fill;
        self.record(before);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn author_ui_hierarchy_and_validate_edits() {
        let mut editor = UiEditor::default();
        let panel = editor.add(UiContent::Panel).unwrap();
        let button = editor.add(UiContent::Button("Start".into())).unwrap();
        assert_eq!(editor.selected, button);
        editor.set_text("Play".into()).unwrap();
        assert!(editor.set_text("x".repeat(4097)).is_err());
        assert_eq!(editor.text(), Some("Play"));
        editor.parent();
        assert_eq!(editor.selected, panel);
        editor.cycle_layout().unwrap();
        editor.delete().unwrap();
        assert_eq!(editor.document.nodes.len(), 1);
        assert!(editor.delete().is_err());
        editor.document.validate().unwrap();
    }

    #[test]
    fn localized_preview_preserves_document_and_refreshes_after_edits() {
        use gana_runtime::{LocalizationCatalog, PluralForm};
        let mut ui = UiEditor::default();
        ui.add(UiContent::Button("Start".into())).unwrap();
        ui.set_localization_key(Some("start".into())).unwrap();
        let original = ui.document.clone();
        let mut catalog = LocalizationCatalog::new("en").unwrap();
        catalog
            .insert("fr", "start", PluralForm::Other, "Jouer".into())
            .unwrap();
        assert_eq!(ui.preview_localization(&catalog, "fr").unwrap(), 0);
        ui.layout_preview(500., 300.).unwrap();
        assert!(ui
            .preview()
            .unwrap()
            .draws()
            .iter()
            .any(|d| d.content == UiContent::Button("Jouer".into())));
        assert_eq!(ui.document, original);
        ui.set_text("Play".into()).unwrap();
        ui.layout_preview(500., 300.).unwrap();
        assert!(ui
            .preview()
            .unwrap()
            .draws()
            .iter()
            .any(|d| d.content == UiContent::Button("Jouer".into())));
        ui.clear_localization_preview();
        ui.layout_preview(500., 300.).unwrap();
        assert!(ui
            .preview()
            .unwrap()
            .draws()
            .iter()
            .any(|d| d.content == UiContent::Button("Play".into())));
        assert!(ui.preview_localization(&catalog, "bad tag").is_err());
    }

    #[test]
    fn preview_selects_visible_nodes_and_refreshes_after_edits() {
        let mut editor = UiEditor::default();
        let button = editor.add(UiContent::Button("Play".into())).unwrap();
        editor.layout_preview(500., 300.).unwrap();
        assert_eq!(editor.select_at([10., 10.]), Some(button));
        editor.set_value(0, 40.).unwrap();
        assert!(editor.preview().is_none());
        editor.layout_preview(500., 300.).unwrap();
        assert_eq!(editor.select_at([80., 10.]), Some(1));
    }

    #[test]
    fn drag_is_one_undo_step_and_cancel_restores_document() {
        let mut editor = UiEditor::default();
        editor.add(UiContent::Button("Play".into())).unwrap();
        editor.layout_preview(500., 300.).unwrap();
        assert!(editor.begin_drag([10., 10.]));
        editor.drag_to([20., 20.]);
        editor.drag_to([40., 30.]);
        editor.end_drag(false);
        assert_eq!(editor.value(2), Some(30.));
        assert_eq!(editor.value(3), Some(20.));
        assert!(editor.undo());
        assert_eq!(editor.value(2), Some(0.));
        assert!(editor.redo());
        editor.layout_preview(500., 300.).unwrap();
        assert!(editor.begin_drag([40., 30.]));
        editor.drag_to([80., 70.]);
        editor.end_drag(true);
        assert_eq!(editor.value(2), Some(30.));
    }

    #[test]
    fn responsive_sizes_and_image_ids_validate_and_undo() {
        let mut editor = UiEditor::default();
        editor.add(UiContent::Image(123)).unwrap();
        editor.fill(0).unwrap();
        assert_eq!(editor.selected_node().unwrap().size[0], UiLength::Fill);
        editor.set_value(12, 0.5).unwrap();
        editor.set_value(10, 0.25).unwrap();
        assert!(editor.set_value(13, 1.1).is_err());
        assert!(editor.set_value(11, f32::NAN).is_err());
        assert!(editor.set_image(0).is_err());
        editor.set_image(u64::MAX).unwrap();
        assert_eq!(editor.image(), Some(u64::MAX));
        assert!(editor.undo());
        assert_eq!(editor.image(), Some(123));
        editor.layout_preview(400., 200.).unwrap();
    }
}
