#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl UiRect {
    fn contains(self, p: [f32; 2]) -> bool {
        p[0] >= self.x
            && p[1] >= self.y
            && p[0] < self.x + self.width
            && p[1] < self.y + self.height
    }
    fn intersection(self, b: Self) -> Self {
        let x = self.x.max(b.x);
        let y = self.y.max(b.y);
        Self {
            x,
            y,
            width: (self.x + self.width).min(b.x + b.width).max(x) - x,
            height: (self.y + self.height).min(b.y + b.height).max(y) - y,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiLength {
    Pixels(f32),
    Fraction(f32),
    Fill,
}
impl UiLength {
    fn valid(self) -> bool {
        match self {
            Self::Pixels(v) => v.is_finite() && v >= 0.,
            Self::Fraction(v) => v.is_finite() && (0. ..=1.).contains(&v),
            Self::Fill => true,
        }
    }
    fn resolve(self, available: f32) -> f32 {
        match self {
            Self::Pixels(v) => v,
            Self::Fraction(v) => available * v,
            Self::Fill => available,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiLayout {
    Overlay,
    Row,
    Column,
}
#[derive(Clone, Debug, PartialEq)]
pub enum UiContent {
    Panel,
    Label(String),
    Button(String),
    Image(u64),
}
#[derive(Clone, Debug, PartialEq)]
pub struct UiNode {
    pub id: u64,
    pub parent: Option<u64>,
    pub content: UiContent,
    /// Optional translation key for label and button text.
    pub localization_key: Option<String>,
    pub size: [UiLength; 2],
    /// Overlay anchor and pixel offset within the parent content rectangle.
    pub anchor: [f32; 2],
    pub offset: [f32; 2],
    pub layout: UiLayout,
    pub padding: f32,
    pub gap: f32,
    pub clip: bool,
    pub visible: bool,
    pub enabled: bool,
    pub color: [f32; 4],
}
impl UiNode {
    pub fn panel(id: u64, parent: Option<u64>) -> Self {
        Self {
            id,
            parent,
            content: UiContent::Panel,
            localization_key: None,
            size: [UiLength::Fill; 2],
            anchor: [0.; 2],
            offset: [0.; 2],
            layout: UiLayout::Overlay,
            padding: 0.,
            gap: 0.,
            clip: true,
            visible: true,
            enabled: true,
            color: [0., 0., 0., 1.],
        }
    }
}
#[derive(Clone, Debug)]
pub struct UiDraw {
    pub id: u64,
    pub rect: UiRect,
    pub clip: UiRect,
    pub content: UiContent,
    pub color: [f32; 4],
    pub focused: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Click(u64),
    Focus(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiInput {
    PointerDown([f32; 2]),
    PointerUp([f32; 2]),
    FocusNext,
    Activate,
    CancelPointer,
}

/// Retained UI layout and input. Node order determines sibling draw order.
#[derive(Clone)]
pub struct UiTree {
    nodes: Vec<UiNode>,
    source_text: std::collections::HashMap<u64, String>,
    indices: std::collections::HashMap<u64, usize>,
    children: Vec<Vec<usize>>,
    root: usize,
    draws: Vec<UiDraw>,
    viewport: Option<[f32; 2]>,
    focus: Option<u64>,
    capture: Option<u64>,
    enabled_ids: std::collections::HashSet<u64>,
}
impl UiTree {
    pub fn new(nodes: Vec<UiNode>) -> Result<Self, String> {
        use std::collections::HashMap;
        if nodes.is_empty() || nodes.len() > 16_384 {
            return Err("Invalid UI size".into());
        }
        let mut ids = HashMap::new();
        for (i, n) in nodes.iter().enumerate() {
            if n.id == 0
                || n.localization_key.as_ref().is_some_and(|key| {
                    key.is_empty()
                        || key.len() > 1024
                        || !matches!(n.content, UiContent::Label(_) | UiContent::Button(_))
                })
                || matches!(n.content, UiContent::Image(0))
                || ids.insert(n.id, i).is_some()
                || !n.size.iter().all(|v| v.valid())
                || !n
                    .anchor
                    .iter()
                    .all(|v| v.is_finite() && (0. ..=1.).contains(v))
                || !n.offset.iter().all(|v| v.is_finite())
                || !n.padding.is_finite()
                || n.padding < 0.
                || !n.gap.is_finite()
                || n.gap < 0.
                || !n
                    .color
                    .iter()
                    .all(|v| v.is_finite() && (0. ..=1.).contains(v))
            {
                return Err("Invalid UI node".into());
            }
        }
        let roots: Vec<_> = nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.parent.is_none())
            .map(|(i, _)| i)
            .collect();
        if roots.len() != 1 {
            return Err("UI requires one root".into());
        }
        let root = roots[0];
        let mut children = vec![Vec::new(); nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            if let Some(parent) = n.parent {
                let p = *ids.get(&parent).ok_or("Missing UI parent")?;
                children[p].push(i);
            }
        }
        let mut seen = vec![false; nodes.len()];
        let mut stack = vec![(root, 0)];
        while let Some((i, d)) = stack.pop() {
            if seen[i] || d > 64 {
                return Err("Invalid UI hierarchy".into());
            }
            seen[i] = true;
            stack.extend(children[i].iter().map(|&c| (c, d + 1)));
        }
        if seen.iter().any(|v| !v) {
            return Err("Unreachable UI node".into());
        }
        let source_text = nodes
            .iter()
            .filter_map(|node| {
                node.localization_key.as_ref()?;
                match &node.content {
                    UiContent::Label(text) | UiContent::Button(text) => {
                        Some((node.id, text.clone()))
                    }
                    _ => None,
                }
            })
            .collect();
        Ok(Self {
            nodes,
            source_text,
            indices: ids,
            children,
            root,
            draws: Vec::new(),
            viewport: None,
            focus: None,
            capture: None,
            enabled_ids: std::collections::HashSet::new(),
        })
    }
    pub fn layout(&mut self, width: f32, height: f32) -> Result<&[UiDraw], String> {
        if !width.is_finite()
            || !height.is_finite()
            || width < 0.
            || height < 0.
            || width > 1e6
            || height > 1e6
        {
            return Err("Invalid UI viewport".into());
        }
        if self.viewport == Some([width, height]) {
            return Ok(&self.draws);
        }
        self.draws.clear();
        self.enabled_ids.clear();
        let viewport = UiRect {
            x: 0.,
            y: 0.,
            width,
            height,
        };
        self.place(self.root, viewport, viewport, true);
        if self
            .focus
            .is_some_and(|id| !self.draws.iter().any(|d| d.id == id))
        {
            self.focus = None;
        }
        if self
            .capture
            .is_some_and(|id| !self.draws.iter().any(|d| d.id == id))
        {
            self.capture = None;
        }
        for d in &mut self.draws {
            d.focused = self.focus == Some(d.id);
        }
        self.viewport = Some([width, height]);
        Ok(&self.draws)
    }
    /// Apply translations while retaining authored text as the missing-key fallback.
    /// Returns the number of keys without a translation. Focus and visibility are retained.
    pub fn localize(
        &mut self,
        catalog: &crate::LocalizationCatalog,
        locale: &str,
    ) -> Result<usize, String> {
        let locale = crate::localization::locale(locale)?;
        let mut updates = Vec::new();
        let mut missing = 0;
        for (index, node) in self.nodes.iter().enumerate() {
            let Some(key) = &node.localization_key else {
                continue;
            };
            let text = match catalog.translate(&locale, key, None) {
                Ok(text) => text,
                Err(_) => {
                    missing += 1;
                    &self.source_text[&node.id]
                }
            };
            if text.len() > 4096 {
                return Err("Localized UI text exceeds size limit".into());
            }
            updates.push((index, text.to_owned()));
        }
        for (index, text) in updates {
            match &mut self.nodes[index].content {
                UiContent::Label(value) | UiContent::Button(value) => *value = text,
                _ => unreachable!(),
            }
        }
        self.viewport = None;
        self.draws.clear();
        Ok(missing)
    }

    pub fn draws(&self) -> &[UiDraw] {
        &self.draws
    }

    pub fn has_button(&self, id: u64) -> bool {
        self.indices
            .get(&id)
            .is_some_and(|&i| matches!(self.nodes[i].content, UiContent::Button(_)))
    }

    pub fn has_node(&self, id: u64) -> bool {
        self.indices.contains_key(&id)
    }

    pub(crate) fn set_visible(&mut self, id: u64, visible: bool) {
        if let Some(&index) = self.indices.get(&id) {
            let node = &mut self.nodes[index];
            if node.visible != visible {
                node.visible = visible;
                self.viewport = None;
                self.draws.clear();
                self.enabled_ids.clear();
                self.capture = None;
            }
        }
    }

    pub fn node_at(&self, point: [f32; 2]) -> Option<u64> {
        self.draws
            .iter()
            .rev()
            .find(|draw| draw.clip.contains(point))
            .map(|draw| draw.id)
    }

    pub fn cancel_pointer(&mut self) {
        self.capture = None;
    }

    fn update_focus(&mut self) {
        for draw in &mut self.draws {
            draw.focused = self.focus == Some(draw.id);
        }
    }
    fn place(&mut self, i: usize, rect: UiRect, clip: UiRect, enabled: bool) {
        let n = &self.nodes[i];
        if !n.visible {
            return;
        }
        let enabled = enabled && n.enabled;
        if enabled {
            self.enabled_ids.insert(n.id);
        }
        let child_clip = if n.clip {
            clip.intersection(rect)
        } else {
            clip
        };
        self.draws.push(UiDraw {
            id: n.id,
            rect,
            clip: clip.intersection(rect),
            content: n.content.clone(),
            color: n.color,
            focused: self.focus == Some(n.id),
        });
        let pad = n.padding.min(rect.width * 0.5).min(rect.height * 0.5);
        let area = UiRect {
            x: rect.x + pad,
            y: rect.y + pad,
            width: (rect.width - 2. * pad).max(0.),
            height: (rect.height - 2. * pad).max(0.),
        };
        let layout = n.layout;
        let gap = n.gap;
        let children: Vec<_> = self.children[i]
            .iter()
            .copied()
            .filter(|&c| self.nodes[c].visible)
            .collect();
        let axis = match layout {
            UiLayout::Overlay => None,
            UiLayout::Row => Some(0),
            UiLayout::Column => Some(1),
        };
        let dimensions = [area.width, area.height];
        let mut fill = 0.;
        if let Some(axis) = axis {
            let mut used = gap * children.len().saturating_sub(1) as f32;
            let mut fills = 0;
            for &c in &children {
                match self.nodes[c].size[axis] {
                    UiLength::Fill => fills += 1,
                    v => used += v.resolve(dimensions[axis]),
                }
            }
            if fills > 0 {
                fill = (dimensions[axis] - used).max(0.) / fills as f32;
            }
        }
        let mut cursor = 0.;
        for c in children {
            let child = &self.nodes[c];
            let mut size = [
                child.size[0].resolve(area.width),
                child.size[1].resolve(area.height),
            ];
            let mut pos = [
                area.x + child.anchor[0] * area.width + child.offset[0],
                area.y + child.anchor[1] * area.height + child.offset[1],
            ];
            if let Some(axis) = axis {
                if matches!(child.size[axis], UiLength::Fill) {
                    size[axis] = fill;
                }
                pos = [area.x + child.offset[0], area.y + child.offset[1]];
                pos[axis] += cursor;
                cursor += size[axis] + gap;
            }
            self.place(
                c,
                UiRect {
                    x: pos[0],
                    y: pos[1],
                    width: size[0],
                    height: size[1],
                },
                child_clip,
                enabled,
            );
        }
    }
    fn hit(&self, point: [f32; 2]) -> Option<u64> {
        self.draws
            .iter()
            .rev()
            .find(|d| {
                d.clip.contains(point)
                    && matches!(d.content, UiContent::Button(_))
                    && self.enabled(d.id)
            })
            .map(|d| d.id)
    }
    fn enabled(&self, id: u64) -> bool {
        self.enabled_ids.contains(&id)
    }
    pub fn pointer_down(&mut self, point: [f32; 2]) -> Option<UiEvent> {
        self.capture = self.hit(point);
        if let Some(id) = self.capture {
            self.focus = Some(id);
            self.update_focus();
            return Some(UiEvent::Focus(id));
        }
        None
    }
    pub fn pointer_up(&mut self, point: [f32; 2]) -> Option<UiEvent> {
        let captured = self.capture.take()?;
        (self.hit(point) == Some(captured)).then_some(UiEvent::Click(captured))
    }
    pub fn focus_next(&mut self) -> Option<UiEvent> {
        let buttons: Vec<_> = self
            .draws
            .iter()
            .filter(|d| matches!(d.content, UiContent::Button(_)) && self.enabled(d.id))
            .map(|d| d.id)
            .collect();
        if buttons.is_empty() {
            self.focus = None;
            return None;
        }
        let next = self
            .focus
            .and_then(|id| buttons.iter().position(|&v| v == id))
            .map_or(0, |i| (i + 1) % buttons.len());
        self.focus = Some(buttons[next]);
        self.update_focus();
        Some(UiEvent::Focus(buttons[next]))
    }
    pub fn activate_focus(&self) -> Option<UiEvent> {
        self.focus
            .filter(|&id| self.enabled(id))
            .map(UiEvent::Click)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_layout_clips_and_captures_buttons() {
        let mut root = UiNode::panel(1, None);
        root.layout = UiLayout::Row;
        root.gap = 10.;
        let mut a = UiNode::panel(2, Some(1));
        a.content = UiContent::Button("A".into());
        a.size[0] = UiLength::Pixels(40.);
        let mut b = UiNode::panel(3, Some(1));
        b.content = UiContent::Button("B".into());
        let mut ui = UiTree::new(vec![root, a, b]).unwrap();
        let draws = ui.layout(100., 30.).unwrap();
        assert_eq!(
            draws[2].rect,
            UiRect {
                x: 50.,
                y: 0.,
                width: 50.,
                height: 30.
            }
        );
        assert_eq!(ui.pointer_down([10., 10.]), Some(UiEvent::Focus(2)));
        assert_eq!(ui.pointer_up([60., 10.]), None);
        assert_eq!(ui.focus_next(), Some(UiEvent::Focus(3)));
        assert_eq!(ui.activate_focus(), Some(UiEvent::Click(3)));
    }
}
