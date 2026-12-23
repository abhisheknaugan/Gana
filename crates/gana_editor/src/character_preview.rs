use crate::{
    editor::Editor,
    math::{Camera, V3},
};
use gana_assets::ImportedCharacter;
use gana_core::{
    AnimationEvent, AnimationEventDocument, FacialExpression, JointRotationOffsets, MeshAsset,
    Rotation, SceneObject, Transform,
};
use gana_runtime::{morph_vertices, skin_vertices};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Instant,
};

const PREVIEW_MESH: u64 = u64::MAX - 1;

/// Traverse forward events across the preview's optional loop range.
fn preview_crossed_events(
    clip: &gana_core::AnimationClip,
    time: f64,
    delta: f64,
    range: Option<(f64, f64)>,
) -> Result<Vec<AnimationEvent>, String> {
    use gana_runtime::{AnimationPlayer, PlaybackMode};
    if !time.is_finite() || !delta.is_finite() || delta < 0. {
        return Err("Invalid preview playback time".into());
    }
    let (start, end) = range.unwrap_or((0., f64::from(clip.duration())));
    if end <= start || delta == 0. || clip.events().is_empty() {
        return Ok(Vec::new());
    }
    let mut current = if range.is_some() {
        start + (time - start).rem_euclid(end - start)
    } else {
        time
    };
    let mut remaining = delta;
    let mut hits = Vec::new();
    let mut player = AnimationPlayer::default();
    player.set_mode(PlaybackMode::Once);
    for _ in 0..4096 {
        let step = remaining.min((end - current).max(0.));
        player.seek(current, clip)?;
        hits.extend(player.advance_with_events(step, clip)?);
        if hits.len() > 65_536 {
            return Err("Too many preview events".into());
        }
        remaining -= step;
        if step < end - current || range.is_none() {
            return Ok(hits);
        }
        let events = clip.events();
        let first = events.partition_point(|e| f64::from(e.time) < start);
        let last = events.partition_point(|e| f64::from(e.time) <= start);
        hits.extend_from_slice(&events[first..last]);
        if hits.len() > 65_536 {
            return Err("Too many preview events".into());
        }
        current = start;
        if remaining <= 0. {
            return Ok(hits);
        }
    }
    Err("Too many preview loop cycles".into())
}

/// Shared screen rectangles for drawing and clicking the preview controls.
pub fn controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 4] {
    let left = (width - 332) / 2;
    std::array::from_fn(|i| (left + i as i32 * 84, height - 72, 78, 32))
}

pub fn control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn timeline_rect(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2, height - 108, 330, 18)
}

pub fn transport_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 5] {
    let left = (width - 332) / 2;
    [
        (left, height - 158, 78, 24),
        (left + 84, height - 158, 78, 24),
        (left + 168, height - 158, 78, 24),
        (left + 252, height - 158, 36, 24),
        (left + 292, height - 158, 36, 24),
    ]
}

pub fn transport_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    transport_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn skeleton_control_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let left = (width - 332) / 2 + 252;
    x >= left && x < left + 78 && y >= height - 188 && y < height - 164
}

pub fn offset_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 2] {
    let left = (width - 332) / 2;
    [
        (left, height - 220, 100, 24),
        (left + 106, height - 220, 100, 24),
    ]
}

pub fn offset_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    offset_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn animation_export_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2 + 212, height - 220, 116, 24)
}

pub fn animation_export_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_export_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn animation_import_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2 + 212, height - 250, 116, 24)
}

pub fn animation_import_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_import_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn animation_retarget_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2 + 212, height - 280, 116, 24)
}

pub fn animation_retarget_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_retarget_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn animation_retarget_root_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2 + 106, height - 280, 100, 24)
}

pub fn animation_retarget_root_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_retarget_root_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn animation_retarget_map_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2, height - 280, 100, 24)
}

pub fn animation_retarget_map_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_retarget_map_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn animation_save_map_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2, height - 400, 150, 24)
}

pub fn animation_save_map_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_save_map_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn facial_expression_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 3] {
    let left = (width - 332) / 2;
    [
        (left, height - 430, 100, 24),
        (left + 106, height - 430, 100, 24),
        (left + 212, height - 430, 116, 24),
    ]
}

const FACE_PAGE_SIZE: usize = 8;

pub fn face_picker_rect(width: i32) -> (i32, i32, i32, i32) {
    ((width - 252).max(0), 76, 240, 24)
}

pub fn face_key_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2, height - 460, 150, 24)
}

pub fn face_key_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = face_key_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn morph_file_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 2] {
    let left = (width - 332) / 2;
    [
        (left + 156, height - 460, 84, 24),
        (left + 244, height - 460, 88, 24),
    ]
}

pub fn morph_file_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    morph_file_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn take_file_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 2] {
    let left = (width - 332) / 2;
    [
        (left, height - 490, 150, 24),
        (left + 156, height - 490, 176, 24),
    ]
}

pub fn take_file_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    take_file_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub struct FacePickerRow<'a> {
    pub name: &'a str,
    pub weight: f32,
    pub selected: bool,
    pub overridden: bool,
}

pub struct FacePickerPage<'a> {
    pub page: usize,
    pub pages: usize,
    pub rows: Vec<FacePickerRow<'a>>,
}

pub fn facial_expression_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    facial_expression_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn animation_remove_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2, height - 250, 100, 24)
}

pub fn animation_remove_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_remove_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn animation_duplicate_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2 + 106, height - 250, 100, 24)
}

pub fn animation_duplicate_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_duplicate_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn animation_rename_control(width: i32, height: i32) -> (i32, i32, i32, i32) {
    ((width - 332) / 2, height - 220, 100, 24)
}

pub fn animation_rename_at(width: i32, height: i32, x: i32, y: i32) -> bool {
    let (left, top, w, h) = animation_rename_control(width, height);
    x >= left && x < left + w && y >= top && y < top + h
}

pub fn loop_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 3] {
    let left = (width - 332) / 2;
    std::array::from_fn(|i| (left + i as i32 * 110, height - 310, 104, 24))
}

pub fn loop_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    loop_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn event_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 4] {
    let left = (width - 332) / 2;
    std::array::from_fn(|i| (left + i as i32 * 83, height - 340, 78, 24))
}

pub fn event_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    event_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn event_file_controls(width: i32, height: i32) -> [(i32, i32, i32, i32); 4] {
    let left = (width - 332) / 2;
    std::array::from_fn(|i| (left + i as i32 * 83, height - 370, 78, 24))
}

pub fn event_file_control_at(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    event_file_controls(width, height)
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn event_log_control_at(x: i32, y: i32) -> bool {
    (12..122).contains(&x) && (12..36).contains(&y)
}

pub fn key_joint_control_at(x: i32, y: i32) -> bool {
    (128..242).contains(&x) && (12..36).contains(&y)
}

pub fn joint_key_controls() -> [(i32, i32, i32, i32); 3] {
    [(248, 12, 66, 24), (320, 12, 66, 24), (392, 12, 70, 24)]
}

pub fn joint_key_control_at(x: i32, y: i32) -> Option<usize> {
    joint_key_controls()
        .iter()
        .position(|&(a, b, w, h)| x >= a && x < a + w && y >= b && y < b + h)
}

pub fn interpolation_control_at(x: i32, y: i32) -> bool {
    (468..590).contains(&x) && (12..36).contains(&y)
}

pub fn smooth_rotation_control_at(x: i32, y: i32) -> bool {
    (596..686).contains(&x) && (12..36).contains(&y)
}

pub const TAKE_PICKER_PAGE_SIZE: usize = 8;

pub fn take_picker_toggle_at(x: i32, y: i32) -> bool {
    (692..792).contains(&x) && (12..36).contains(&y)
}

pub fn take_picker_rect(width: i32) -> (i32, i32, i32, i32) {
    ((width - 252).max(0), 44, 240, 24)
}

pub fn timeline_fraction(width: i32, height: i32, x: i32, y: i32) -> Option<f64> {
    let (left, top, width, height) = timeline_rect(width, height);
    (x >= left && x < left + width && y >= top && y < top + height)
        .then(|| f64::from(x - left) / f64::from(width - 1))
}

/// Clamp a captured drag to the timeline endpoints, even outside the control.
pub fn timeline_drag_fraction(width: i32, x: i32) -> f64 {
    let (left, _, span, _) = timeline_rect(width, 0);
    f64::from(x.saturating_sub(left)).clamp(0., f64::from(span - 1)) / f64::from(span - 1)
}

#[derive(Debug)]
struct Take {
    name: String,
    skeletal: Option<usize>,
    morph: Option<usize>,
    duration: f64,
    session: bool,
}

pub struct TakePickerRow<'a> {
    pub name: &'a str,
    pub selected: bool,
    pub session: bool,
    pub focused: bool,
}

pub struct TakePickerPage<'a> {
    pub page: usize,
    pub pages: usize,
    pub rows: Vec<TakePickerRow<'a>>,
}

#[derive(Clone, Copy)]
struct JointEdit {
    index: usize,
    before: Option<Rotation>,
    after: Option<Rotation>,
}

#[derive(Clone)]
enum PreviewEdit {
    Joints(Vec<JointEdit>),
    Expression {
        before: FacialExpression,
        after: FacialExpression,
    },
    Keyed {
        clip: usize,
        before: Box<gana_core::AnimationClip>,
        after: Box<gana_core::AnimationClip>,
        offsets: HashMap<usize, Rotation>,
    },
    RotationKeys {
        clip: usize,
        before: Box<gana_core::AnimationClip>,
        after: Box<gana_core::AnimationClip>,
    },
    RenameTake {
        clip: usize,
        before: String,
        after: String,
    },
    Events {
        clip: usize,
        before: Vec<AnimationEvent>,
        after: Vec<AnimationEvent>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RotationKeyOperation {
    Remove,
    Move,
    Duplicate,
}

/// A read-only, isolated view of an imported character.
pub struct CharacterPreview {
    source: ImportedCharacter,
    normals: Vec<[f32; 3]>,
    takes: Vec<Take>,
    take: usize,
    time: f64,
    speed: f64,
    looping: bool,
    loop_range: Option<(f64, f64)>,
    skeleton_visible: bool,
    bone_lines: Vec<[[f32; 3]; 2]>,
    joint_positions: Vec<[f32; 3]>,
    selected_joint: Option<usize>,
    selected_rotation_key: Option<(usize, usize, f32)>,
    take_picker_page: Option<usize>,
    take_picker_cursor: usize,
    joint_overrides: HashMap<usize, Rotation>,
    expression: FacialExpression,
    face_page: Option<usize>,
    face_target: Option<usize>,
    source_morph_count: usize,
    undo: Vec<PreviewEdit>,
    redo: Vec<PreviewEdit>,
    event_input: Option<Vec<u16>>,
    editing_event: Option<usize>,
    editing_take_name: bool,
    selected_event: Option<usize>,
    playback_events: Vec<AnimationEvent>,
    event_log_visible: bool,
    file_notice: Option<&'static str>,
    pub scrubbing: bool,
    last_tick: Instant,
    pub playing: bool,
    pub upload_pending: bool,
    pub view: Editor,
    pub saved_camera: Camera,
}

impl CharacterPreview {
    pub fn take_picker(&self) -> Option<TakePickerPage<'_>> {
        let page = self.take_picker_page?;
        let pages = self.takes.len().div_ceil(TAKE_PICKER_PAGE_SIZE).max(1);
        let start = page * TAKE_PICKER_PAGE_SIZE;
        let rows = self
            .takes
            .iter()
            .enumerate()
            .skip(start)
            .take(TAKE_PICKER_PAGE_SIZE)
            .map(|(index, take)| TakePickerRow {
                name: &take.name,
                selected: index == self.take,
                session: take.session,
                focused: index == self.take_picker_cursor,
            })
            .collect();
        Some(TakePickerPage { page, pages, rows })
    }

    pub fn toggle_take_picker(&mut self) {
        self.playing = false;
        self.face_page = None;
        self.take_picker_page = if self.take_picker_page.is_some() {
            None
        } else {
            self.take_picker_cursor = self.take;
            Some(self.take / TAKE_PICKER_PAGE_SIZE)
        };
    }

    pub fn dismiss_take_picker(&mut self) {
        self.take_picker_page = None;
    }

    /// Navigate the open take picker with arrows, Page Up/Down, Enter and Escape.
    pub fn take_picker_key(&mut self, key: usize) -> Result<bool, String> {
        if self.take_picker_page.is_none() {
            return Ok(false);
        }
        match key {
            27 => self.dismiss_take_picker(),
            13 => {
                self.select_take(self.take_picker_cursor)?;
                self.dismiss_take_picker();
            }
            38 => self.take_picker_cursor = self.take_picker_cursor.saturating_sub(1),
            40 => self.take_picker_cursor = (self.take_picker_cursor + 1).min(self.takes.len() - 1),
            33 => {
                self.take_picker_cursor = self
                    .take_picker_cursor
                    .saturating_sub(TAKE_PICKER_PAGE_SIZE)
            }
            34 => {
                self.take_picker_cursor =
                    (self.take_picker_cursor + TAKE_PICKER_PAGE_SIZE).min(self.takes.len() - 1)
            }
            _ => {}
        }
        if self.take_picker_page.is_some() {
            self.take_picker_page = Some(self.take_picker_cursor / TAKE_PICKER_PAGE_SIZE);
        }
        Ok(true)
    }

    /// Handle a click in the take picker, including its page controls.
    pub fn pick_take(&mut self, width: i32, x: i32, y: i32) -> Result<bool, String> {
        let Some(page) = self.take_picker_page else {
            return Ok(false);
        };
        let (left, top, span, row) = take_picker_rect(width);
        let height = row * (TAKE_PICKER_PAGE_SIZE as i32 + 2);
        if x < left || x >= left + span || y < top || y >= top + height {
            return Ok(false);
        }
        let line = ((y - top) / row) as usize;
        if line == TAKE_PICKER_PAGE_SIZE + 1 {
            let pages = self.takes.len().div_ceil(TAKE_PICKER_PAGE_SIZE).max(1);
            self.take_picker_page = Some(if x < left + span / 2 {
                page.saturating_sub(1)
            } else {
                (page + 1).min(pages - 1)
            });
            self.take_picker_cursor =
                (self.take_picker_page.unwrap() * TAKE_PICKER_PAGE_SIZE).min(self.takes.len() - 1);
        } else if line > 0 {
            let index = page * TAKE_PICKER_PAGE_SIZE + line - 1;
            if index < self.takes.len() {
                self.select_take(index)?;
                self.take_picker_page = None;
            }
        }
        Ok(true)
    }
    pub fn playback_event(&self) -> Option<&str> {
        self.playback_events.last().map(|event| event.name.as_str())
    }

    pub fn event_log(&self) -> Option<&[AnimationEvent]> {
        self.event_log_visible
            .then_some(self.playback_events.as_slice())
    }

    pub fn toggle_event_log(&mut self) {
        self.event_log_visible = !self.event_log_visible;
    }

    pub fn selected_event(&self) -> Option<usize> {
        self.selected_event
    }

    /// Select a timeline marker. Repeated clicks cycle events sharing a pixel.
    pub fn pick_event_marker(
        &mut self,
        width: i32,
        height: i32,
        x: i32,
        y: i32,
    ) -> Result<bool, String> {
        let (left, top, span, _) = timeline_rect(width, height);
        let duration = self.timeline().1;
        if duration <= 0. || y < top - 11 || y >= top || x < left - 4 || x > left + span + 4 {
            return Ok(false);
        }
        let pixel = |event: &AnimationEvent| {
            left + (f64::from(span) * (f64::from(event.time) / duration).clamp(0., 1.)).round()
                as i32
        };
        let events = self.events();
        let Some((nearest, _)) = events
            .iter()
            .enumerate()
            .map(|(i, e)| (i, (pixel(e) - x).abs()))
            .filter(|(_, distance)| *distance <= 4)
            .min_by_key(|(_, distance)| *distance)
        else {
            return Ok(false);
        };
        let marker = pixel(&events[nearest]);
        let target = events
            .iter()
            .enumerate()
            .filter(|(_, e)| pixel(e) == marker)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let index = self
            .selected_event
            .and_then(|i| target.iter().position(|&n| n == i))
            .map_or(target[0], |i| target[(i + 1) % target.len()]);
        let time = events[index].time;
        self.seek(f64::from(time))?;
        self.selected_event = Some(index);
        Ok(true)
    }

    fn event_at_playhead(&self) -> Option<usize> {
        let matches = |event: &AnimationEvent| (f64::from(event.time) - self.time).abs() < 0.00001;
        self.selected_event
            .filter(|&i| self.events().get(i).is_some_and(matches))
            .or_else(|| self.events().iter().position(matches))
    }

    pub fn events(&self) -> &[AnimationEvent] {
        self.selected_clip()
            .ok()
            .map_or(&[], |i| self.source.rig.clips[i].events())
    }

    pub fn event_input(&self) -> Option<&[u16]> {
        self.event_input.as_deref()
    }

    pub fn editing_take_name(&self) -> bool {
        self.editing_take_name
    }

    pub fn begin_take_rename(&mut self) -> Result<(), String> {
        if !self.takes.get(self.take).is_some_and(|take| take.session) {
            return Err("Only session takes can be renamed".into());
        }
        self.playing = false;
        self.event_input = Some(self.takes[self.take].name.encode_utf16().collect());
        self.editing_event = None;
        self.editing_take_name = true;
        Ok(())
    }

    pub fn begin_event_input(&mut self) -> Result<(), String> {
        self.selected_clip()?;
        self.playing = false;
        self.event_input = Some(Vec::new());
        self.editing_event = None;
        self.editing_take_name = false;
        Ok(())
    }

    pub fn begin_event_rename(&mut self) -> Result<(), String> {
        let index = self
            .event_at_playhead()
            .ok_or("Seek to an event before renaming it")?;
        self.event_input = Some(self.events()[index].name.encode_utf16().collect());
        self.editing_event = Some(index);
        self.editing_take_name = false;
        self.playing = false;
        Ok(())
    }

    pub fn type_event_char(&mut self, unit: u16) {
        if let Some(input) = &mut self.event_input {
            if unit == 8 {
                if input.pop().is_some_and(|u| (0xdc00..=0xdfff).contains(&u))
                    && input.last().is_some_and(|u| (0xd800..=0xdbff).contains(u))
                {
                    input.pop();
                }
            } else if unit >= 32 && input.len() < 1024 {
                input.push(unit);
            }
        }
    }

    pub fn finish_event_input(&mut self, commit: bool) -> Result<(), String> {
        let input = self
            .event_input
            .take()
            .ok_or("No event name being edited")?;
        let editing = self.editing_event.take();
        let renaming_take = std::mem::take(&mut self.editing_take_name);
        if commit {
            let name = String::from_utf16(&input).map_err(|_| "Invalid name")?;
            let name = name.trim().to_string();
            if renaming_take {
                if name.is_empty() || name.len() > 256 {
                    return Err("Take name must contain 1 to 256 UTF-8 bytes".into());
                }
                let clip = self.selected_clip()?;
                let before = self.source.rig.clips[clip].name.clone();
                if before != name {
                    self.source.rig.clips[clip].name = name.clone();
                    self.takes[self.take].name = name.clone();
                    self.record_edit(PreviewEdit::RenameTake {
                        clip,
                        before,
                        after: name,
                    });
                }
            } else if let Some(index) = editing {
                let mut events = self.event_document()?.events().to_vec();
                events.get_mut(index).ok_or("Event no longer exists")?.name = name;
                self.set_event_document(&AnimationEventDocument::new(events)?)?;
            } else {
                self.add_event(name)?;
            }
        }
        Ok(())
    }

    pub fn event_action(&mut self, action: usize) -> Result<(), String> {
        self.playing = false;
        match action {
            0 => self.begin_event_input(),
            1 => self.remove_event_at_playhead(),
            2 => self.seek_event(false),
            3 => self.seek_event(true),
            _ => Err("Invalid event action".into()),
        }
    }

    fn selected_clip(&self) -> Result<usize, String> {
        self.takes
            .get(self.take)
            .and_then(|take| take.skeletal)
            .ok_or_else(|| "This take has no skeletal animation".into())
    }

    /// Rotation keys for the selected joint in the current take.
    pub fn joint_rotation_keys(&self) -> &[gana_core::Keyframe] {
        let (Some(joint), Ok(clip)) = (self.selected_joint, self.selected_clip()) else {
            return &[];
        };
        self.source.rig.clips[clip]
            .tracks()
            .iter()
            .find(|track| {
                track.joint() == joint && track.property() == gana_core::TrackProperty::Rotation
            })
            .map_or(&[], |track| track.keys())
    }

    pub fn joint_rotation_interpolation(&self) -> Option<gana_core::Interpolation> {
        let joint = self.selected_joint?;
        let clip = self.selected_clip().ok()?;
        self.source.rig.clips[clip]
            .tracks()
            .iter()
            .find(|track| {
                track.joint() == joint && track.property() == gana_core::TrackProperty::Rotation
            })
            .map(|track| track.interpolation())
    }

    /// Cycle the selected session joint through step, linear and cubic interpolation.
    pub fn cycle_joint_interpolation(&mut self) -> Result<(), String> {
        let joint = self.selected_joint.ok_or("Select a skeleton joint first")?;
        let clip = self.selected_clip()?;
        if !self.takes[self.take].session {
            return Err("Key the joint into a session take before editing interpolation".into());
        }
        let next = match self
            .joint_rotation_interpolation()
            .ok_or("Joint has no rotation channel")?
        {
            gana_core::Interpolation::Step => gana_core::Interpolation::Linear,
            gana_core::Interpolation::Linear => gana_core::Interpolation::Cubic,
            gana_core::Interpolation::Cubic => gana_core::Interpolation::Step,
        };
        let after = self.source.rig.clips[clip].with_joint_rotation_interpolation(joint, next)?;
        self.apply_rotation_channel_edit(clip, after)
    }

    /// Fit cubic tangents for the selected joint in an editable session take.
    pub fn smooth_joint_rotation(&mut self) -> Result<(), String> {
        let joint = self.selected_joint.ok_or("Select a skeleton joint first")?;
        let clip = self.selected_clip()?;
        if !self.takes[self.take].session {
            return Err("Key the joint into a session take before smoothing".into());
        }
        let after = self.source.rig.clips[clip].with_smoothed_joint_rotation(joint)?;
        self.apply_rotation_channel_edit(clip, after)
    }

    fn apply_rotation_channel_edit(
        &mut self,
        clip: usize,
        after: gana_core::AnimationClip,
    ) -> Result<(), String> {
        let before = self.source.rig.clips[clip].clone();
        self.source.rig.clips[clip] = after.clone();
        if let Err(error) = self.pose() {
            self.source.rig.clips[clip] = before;
            return Err(error);
        }
        self.record_edit(PreviewEdit::RotationKeys {
            clip,
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    /// Seek to the next or previous rotation key without wrapping.
    pub fn seek_joint_key(&mut self, forward: bool) -> Result<(), String> {
        let keys = self.joint_rotation_keys();
        let time = if forward {
            keys.iter()
                .find(|key| f64::from(key.time) > self.time + 0.00001)
        } else {
            keys.iter()
                .rev()
                .find(|key| f64::from(key.time) < self.time - 0.00001)
        }
        .map(|key| f64::from(key.time))
        .ok_or("No further joint rotation key")?;
        self.seek(time)?;
        self.selected_rotation_key = Some((
            self.selected_clip()?,
            self.selected_joint.unwrap(),
            time as f32,
        ));
        Ok(())
    }

    pub fn selected_joint_key_time(&self) -> Option<f32> {
        let (clip, joint, time) = self.selected_rotation_key?;
        (self.selected_clip().ok() == Some(clip)
            && self.selected_joint == Some(joint)
            && self
                .joint_rotation_keys()
                .iter()
                .any(|key| key.time == time))
        .then_some(time)
    }

    pub fn can_edit_selected_joint_key(&self) -> bool {
        self.takes.get(self.take).is_some_and(|take| take.session)
            && self.selected_joint_key_time().is_some()
    }

    pub fn joint_key_control(&mut self, action: usize) -> Result<(), String> {
        match action {
            0 => self.edit_selected_joint_key(true),
            1 => self.duplicate_selected_joint_key(),
            2 => self.edit_selected_joint_key(false),
            _ => Err("Unknown rotation key action".into()),
        }
    }

    pub fn pick_joint_key_marker(
        &mut self,
        width: i32,
        height: i32,
        x: i32,
        y: i32,
    ) -> Result<bool, String> {
        let (left, top, span, bar_height) = timeline_rect(width, height);
        let duration = self.timeline().1;
        if duration <= 0.
            || y < top + bar_height - 5
            || y > top + bar_height + 3
            || x < left - 4
            || x > left + span + 4
        {
            return Ok(false);
        }
        let key = self
            .joint_rotation_keys()
            .iter()
            .min_by_key(|key| {
                let px = left + (f64::from(span) * f64::from(key.time) / duration).round() as i32;
                (px - x).abs()
            })
            .filter(|key| {
                let px = left + (f64::from(span) * f64::from(key.time) / duration).round() as i32;
                (px - x).abs() <= 4
            })
            .map(|key| key.time);
        let Some(time) = key else {
            return Ok(false);
        };
        self.seek(f64::from(time))?;
        self.selected_rotation_key =
            Some((self.selected_clip()?, self.selected_joint.unwrap(), time));
        Ok(true)
    }

    /// Remove or move the selected key in a session take. The playhead is the move destination.
    pub fn edit_selected_joint_key(&mut self, move_to_playhead: bool) -> Result<(), String> {
        self.edit_joint_key(if move_to_playhead {
            RotationKeyOperation::Move
        } else {
            RotationKeyOperation::Remove
        })
    }

    /// Copy the selected key to the playhead in the current session take.
    pub fn duplicate_selected_joint_key(&mut self) -> Result<(), String> {
        self.edit_joint_key(RotationKeyOperation::Duplicate)
    }

    fn edit_joint_key(&mut self, operation: RotationKeyOperation) -> Result<(), String> {
        let time = self
            .selected_joint_key_time()
            .ok_or("Select a rotation key first")?;
        if !self.takes[self.take].session {
            return Err("Key the joint into a session take before editing keys".into());
        }
        let clip = self.selected_clip()?;
        let joint = self.selected_joint.unwrap();
        let before = self.source.rig.clips[clip].clone();
        let after = match operation {
            RotationKeyOperation::Move => {
                before.with_retimed_joint_rotation_key(joint, time, self.time as f32)?
            }
            RotationKeyOperation::Duplicate => {
                before.with_duplicated_joint_rotation_key(joint, time, self.time as f32)?
            }
            RotationKeyOperation::Remove => before.without_joint_rotation_key(joint, time)?,
        };
        self.source.rig.clips[clip] = after.clone();
        if let Err(error) = self.pose() {
            self.source.rig.clips[clip] = before;
            return Err(error);
        }
        self.selected_rotation_key = if operation != RotationKeyOperation::Remove {
            Some((clip, joint, self.time as f32))
        } else {
            None
        };
        self.record_edit(PreviewEdit::RotationKeys {
            clip,
            before: Box::new(before),
            after: Box::new(after),
        });
        Ok(())
    }

    pub fn event_document(&self) -> Result<AnimationEventDocument, String> {
        let clip = self.selected_clip()?;
        AnimationEventDocument::new(self.source.rig.clips[clip].events().to_vec())
    }

    pub fn set_event_document(&mut self, document: &AnimationEventDocument) -> Result<(), String> {
        let clip = self.selected_clip()?;
        let source = &self.source.rig.clips[clip];
        let updated = document.apply(source)?;
        let before = source.events().to_vec();
        let after = updated.events().to_vec();
        if before != after {
            self.source.rig.clips[clip] = updated;
            self.selected_event = None;
            self.record_edit(PreviewEdit::Events {
                clip,
                before,
                after,
            });
        }
        Ok(())
    }

    pub fn add_event(&mut self, name: String) -> Result<(), String> {
        let mut events = self.event_document()?.events().to_vec();
        events.push(AnimationEvent {
            time: self.time as f32,
            name,
        });
        self.set_event_document(&AnimationEventDocument::new(events)?)
    }

    pub fn remove_event_at_playhead(&mut self) -> Result<(), String> {
        let mut events = self.event_document()?.events().to_vec();
        let index = self
            .event_at_playhead()
            .ok_or("Seek to an event before removing it")?;
        events.remove(index);
        self.set_event_document(&AnimationEventDocument::new(events)?)
    }

    pub fn seek_event(&mut self, forward: bool) -> Result<(), String> {
        let events = self.events();
        let current = self.selected_event.filter(|&i| {
            events
                .get(i)
                .is_some_and(|e| (f64::from(e.time) - self.time).abs() < 0.00001)
        });
        let index = if let Some(current) = current {
            if forward {
                current.checked_add(1).filter(|&i| i < events.len())
            } else {
                current.checked_sub(1)
            }
        } else if forward {
            events
                .iter()
                .position(|e| f64::from(e.time) >= self.time - 0.00001)
        } else {
            events
                .iter()
                .rposition(|e| f64::from(e.time) <= self.time + 0.00001)
        }
        .ok_or("No further animation event")?;
        let time = events[index].time;
        self.seek(f64::from(time))?;
        self.selected_event = Some(index);
        Ok(())
    }

    /// Move the selected event to the playhead, preserving equal-time ordering.
    pub fn move_event_to_playhead(&mut self) -> Result<(), String> {
        self.playing = false;
        let index = self
            .selected_event
            .ok_or("Select an event with Prev or Next first")?;
        let mut events = self.event_document()?.events().to_vec();
        let event = events.get_mut(index).ok_or("Event no longer exists")?;
        event.time = self.time as f32;
        let mut ordered: Vec<_> = events.into_iter().enumerate().collect();
        ordered.sort_by(|a, b| a.1.time.total_cmp(&b.1.time));
        let next = ordered.iter().position(|(old, _)| *old == index).unwrap();
        let document = AnimationEventDocument::new(ordered.into_iter().map(|(_, e)| e).collect())?;
        self.set_event_document(&document)?;
        self.selected_event = Some(next);
        self.seek(self.time)
    }

    /// Bake the current preview offsets into the selected skeletal take.
    pub fn baked_animation(&self) -> Result<gana_core::AnimationClip, String> {
        let index = self
            .takes
            .get(self.take)
            .and_then(|take| take.skeletal)
            .ok_or("This take has no skeletal animation to export")?;
        self.source.rig.clips[index]
            .with_joint_rotation_offsets(&self.source.rig.skeleton, &self.offset_document()?)
    }

    pub fn animation_document(&self) -> Result<String, String> {
        self.baked_animation()?
            .encode_for_skeleton(&self.source.rig.skeleton)
    }

    /// Add a rig-compatible document as a session-only take.
    pub fn load_animation_document(&mut self, text: &str) -> Result<(), String> {
        let clip = gana_core::AnimationClip::decode_for_skeleton(text, &self.source.rig.skeleton)?;
        self.add_session_clip(clip, 0., None)
    }

    pub fn retarget_map_template(&self) -> Result<String, String> {
        Ok(gana_runtime::RetargetMap::for_target(&self.source.rig.skeleton)?.encode())
    }

    pub fn facial_expression(&self) -> &FacialExpression {
        &self.expression
    }

    fn facial_weights(&self) -> Result<Vec<f32>, String> {
        let mut weights = match self.takes.get(self.take).and_then(|take| take.morph) {
            Some(i) => self.source.morph_animations[i].sample(self.time as f32)?,
            None => self.source.morph_weights.clone(),
        };
        for (target, weight) in self.source.morph_targets.iter().zip(&mut weights) {
            if let Some(&value) = self.expression.weights().get(&target.name) {
                *weight = value;
            }
        }
        Ok(weights)
    }

    pub fn toggle_face_picker(&mut self) {
        self.playing = false;
        self.take_picker_page = None;
        self.face_page = if self.face_page.is_some() {
            None
        } else {
            Some(self.face_target.unwrap_or(0) / FACE_PAGE_SIZE)
        };
    }

    pub fn face_picker(&self) -> Option<FacePickerPage<'_>> {
        let page = self.face_page?;
        let weights = self.facial_weights().ok()?;
        let rows = self
            .source
            .morph_targets
            .iter()
            .enumerate()
            .skip(page * FACE_PAGE_SIZE)
            .take(FACE_PAGE_SIZE)
            .map(|(i, target)| FacePickerRow {
                name: &target.name,
                weight: weights[i],
                selected: self.face_target == Some(i),
                overridden: self.expression.weights().contains_key(&target.name),
            })
            .collect();
        Some(FacePickerPage {
            page,
            pages: self
                .source
                .morph_targets
                .len()
                .div_ceil(FACE_PAGE_SIZE)
                .max(1),
            rows,
        })
    }

    pub fn pick_face(&mut self, width: i32, x: i32, y: i32) -> Result<bool, String> {
        let Some(page) = self.face_page else {
            return Ok(false);
        };
        let (left, top, span, row) = face_picker_rect(width);
        if x < left || x >= left + span || y < top || y >= top + row * 11 {
            return Ok(false);
        }
        match (y - top) / row {
            0 => self.face_page = None,
            1..=8 => {
                let index = page * FACE_PAGE_SIZE + ((y - top) / row - 1) as usize;
                if index < self.source.morph_targets.len() {
                    self.face_target = Some(index);
                }
            }
            9 => {
                let pages = self
                    .source
                    .morph_targets
                    .len()
                    .div_ceil(FACE_PAGE_SIZE)
                    .max(1);
                let next = if x < left + span / 2 {
                    page.saturating_sub(1)
                } else {
                    (page + 1).min(pages - 1)
                };
                if next != page {
                    self.face_target = None;
                }
                self.face_page = Some(next);
            }
            10 => {
                if let Some(index) = self.face_target {
                    let name = &self.source.morph_targets[index].name;
                    let mut weights = self.expression.weights().clone();
                    match (x - left) / (span / 4) {
                        0 | 1 => {
                            let current = self.facial_weights()?[index];
                            let delta = if x < left + span / 4 { -0.1 } else { 0.1 };
                            weights.insert(name.clone(), (current + delta).clamp(-1., 2.));
                        }
                        2 => {
                            weights.remove(name);
                        }
                        _ => weights.clear(),
                    }
                    self.set_facial_expression(&FacialExpression::new(weights)?)?;
                }
            }
            _ => {}
        }
        self.playing = false;
        Ok(true)
    }

    fn apply_facial_expression(&mut self, expression: &FacialExpression) -> Result<(), String> {
        for name in expression.weights().keys() {
            if self
                .source
                .morph_targets
                .iter()
                .filter(|target| &target.name == name)
                .count()
                != 1
            {
                return Err(format!("Missing or ambiguous facial target {name}"));
            }
        }
        let previous = std::mem::replace(&mut self.expression, expression.clone());
        if let Err(error) = self.pose() {
            self.expression = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn set_facial_expression(&mut self, expression: &FacialExpression) -> Result<(), String> {
        let before = self.expression.clone();
        self.apply_facial_expression(expression)?;
        self.record_edit(PreviewEdit::Expression {
            before,
            after: expression.clone(),
        });
        Ok(())
    }

    /// Bake the current facial overrides into a new session take at the playhead.
    pub fn key_facial_expression(&mut self) -> Result<(), String> {
        if self.expression.weights().is_empty() {
            return Err("Adjust a facial target before keying".into());
        }
        let mut clip = self.baked_animation()?;
        clip.name = format!("{} face", clip.name.chars().take(80).collect::<String>());
        let time = self.time as f32;
        let values = self.facial_weights()?;
        let morph = match self.takes[self.take].morph {
            Some(index) => self.source.morph_animations[index].with_weight_key(time, values)?,
            None => {
                let count = self.source.morph_targets.len();
                let initial = gana_core::MorphKey {
                    time: 0.,
                    values: self.source.morph_weights.clone(),
                    incoming: vec![0.; count],
                    outgoing: vec![0.; count],
                };
                let mut keys = vec![initial];
                if time == 0. {
                    keys[0].values = values;
                } else {
                    keys.push(gana_core::MorphKey {
                        time,
                        values,
                        incoming: vec![0.; count],
                        outgoing: vec![0.; count],
                    });
                }
                gana_core::MorphAnimation::new(
                    clip.name.clone(),
                    gana_core::Interpolation::Linear,
                    keys,
                    count,
                )?
            }
        };
        let before = self.expression.clone();
        self.apply_facial_expression(&FacialExpression::default())?;
        let index = self.source.morph_animations.len();
        self.source.morph_animations.push(morph);
        if let Err(error) = self.add_session_clip(clip, self.time, Some(index)) {
            self.source.morph_animations.pop();
            self.apply_facial_expression(&before)?;
            return Err(error);
        }
        self.record_edit(PreviewEdit::Expression {
            before,
            after: FacialExpression::default(),
        });
        Ok(())
    }

    pub fn morph_animation_document(&self) -> Result<String, String> {
        if !self.expression.weights().is_empty() {
            return Err("Key or clear facial overrides before exporting".into());
        }
        let index = self
            .takes
            .get(self.take)
            .and_then(|take| take.morph)
            .ok_or("This take has no morph animation")?;
        self.source.morph_animations[index].encode_for_targets(&self.source.morph_targets)
    }

    pub fn load_morph_animation_document(&mut self, text: &str) -> Result<(), String> {
        if !self.expression.weights().is_empty() {
            return Err("Clear facial overrides before loading a morph clip".into());
        }
        let morph =
            gana_core::MorphAnimation::decode_for_targets(text, &self.source.morph_targets)?;
        let mut clip = self.baked_animation()?;
        clip.name = morph.name.clone();
        let index = self.source.morph_animations.len();
        self.source.morph_animations.push(morph);
        if let Err(error) = self.add_session_clip(clip, 0., Some(index)) {
            self.source.morph_animations.pop();
            return Err(error);
        }
        Ok(())
    }

    pub fn character_take_document(&self) -> Result<String, String> {
        if !self.expression.weights().is_empty() {
            return Err("Key or clear facial overrides before exporting".into());
        }
        let skeletal = self.baked_animation()?;
        let morph = self
            .takes
            .get(self.take)
            .and_then(|take| take.morph)
            .map(|index| self.source.morph_animations[index].clone());
        gana_core::CharacterTake { skeletal, morph }
            .encode(&self.source.rig.skeleton, &self.source.morph_targets)
    }

    pub fn load_character_take_document(&mut self, text: &str) -> Result<(), String> {
        if !self.expression.weights().is_empty() {
            return Err("Clear facial overrides before loading a take".into());
        }
        let take = gana_core::CharacterTake::decode(
            text,
            &self.source.rig.skeleton,
            &self.source.morph_targets,
        )?;
        let morph = take.morph.map(|m| {
            let index = self.source.morph_animations.len();
            self.source.morph_animations.push(m);
            index
        });
        if let Err(error) = self.add_session_clip(take.skeletal, 0., morph) {
            if morph.is_some() {
                self.source.morph_animations.pop();
            }
            return Err(error);
        }
        Ok(())
    }

    /// Import skeletal takes from another character using exact joint names.
    /// The target keeps its proportions and does not import source morphs.
    pub fn retarget_character(
        &mut self,
        source: &ImportedCharacter,
        root_motion: bool,
        joint_map: Option<&gana_runtime::RetargetMap>,
    ) -> Result<(usize, usize), String> {
        let count = source.rig.clips.len();
        if count == 0 || count > 1024usize.saturating_sub(self.takes.len()) {
            return Err("No source clips or too many preview takes".into());
        }
        let map = match joint_map {
            Some(mapping) => mapping.resolve(&source.rig.skeleton, &self.source.rig.skeleton)?,
            None => gana_runtime::Retargeter::by_joint_name(
                &source.rig.skeleton,
                &self.source.rig.skeleton,
            )?,
        };
        let roots = if root_motion {
            let mut matches = source
                .rig
                .skeleton
                .joints()
                .iter()
                .enumerate()
                .filter(|(_, joint)| joint.parent.is_none())
                .flat_map(|(s, joint)| {
                    self.source
                        .rig
                        .skeleton
                        .joints()
                        .iter()
                        .enumerate()
                        .filter(move |(_, target)| {
                            target.parent.is_none()
                                && match joint_map {
                                    Some(map) => map
                                        .pairs()
                                        .iter()
                                        .any(|(s, t)| s == &joint.name && t == &target.name),
                                    None => target.name == joint.name,
                                }
                        })
                        .map(move |(t, _)| (s, t))
                });
            let root = matches
                .next()
                .ok_or("No matching root joint for root motion")?;
            if matches.next().is_some() {
                return Err("Root motion requires one matching root joint".into());
            }
            Some(root)
        } else {
            None
        };
        let clips = source
            .rig
            .clips
            .iter()
            .map(|clip| match roots {
                Some((s, t)) => {
                    map.retarget_clip_with_root_translation(clip, s, t, 1., Rotation::default())
                }
                None => map.retarget_clip(clip),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut clips = clips.into_iter();
        // Select and validate the first take before adding the remaining takes.
        self.add_session_clip(clips.next().unwrap(), 0., None)?;
        for clip in clips {
            let index = self.source.rig.clips.len();
            self.takes.push(Take {
                name: clip.name.clone(),
                skeletal: Some(index),
                morph: None,
                duration: f64::from(clip.duration()),
                session: true,
            });
            self.source.rig.clips.push(clip);
        }
        Ok((count, map.mapped_joint_count()))
    }

    /// Duplicate the selected skeletal take, baking pending joint offsets into the copy.
    pub fn duplicate_take(&mut self) -> Result<(), String> {
        let mut clip = self.baked_animation()?;
        clip.name = format!("{} copy", clip.name.chars().take(80).collect::<String>());
        let morph = self.takes[self.take].morph;
        self.add_session_clip(clip, self.time, morph)
    }

    /// Create a session take with the selected joint's current pose keyed at the playhead.
    pub fn key_selected_joint(&mut self) -> Result<(), String> {
        let joint = self.selected_joint.ok_or("Select a skeleton joint first")?;
        let index = self.selected_clip()?;
        let skeleton = &self.source.rig.skeleton;
        let source = &self.source.rig.clips[index];
        let time = self.time as f32;
        if time > source.duration() {
            return Err("Playhead is outside the skeletal clip".into());
        }
        let rotation = source
            .sample_joint(skeleton, joint, time)?
            .rotation
            .compose(
                self.joint_overrides
                    .get(&joint)
                    .copied()
                    .unwrap_or_default(),
            );
        let others = JointRotationOffsets::new(
            self.joint_overrides
                .iter()
                .filter(|(&i, _)| i != joint)
                .map(|(&i, &rotation)| (skeleton.joints()[i].name.clone(), rotation)),
        )?;
        let mut keyed = source
            .with_joint_rotation_offsets(skeleton, &others)?
            .with_joint_rotation_key(skeleton, joint, time, rotation)?;
        if self.takes[self.take].session {
            let before = self.source.rig.clips[index].clone();
            let offsets = std::mem::take(&mut self.joint_overrides);
            self.source.rig.clips[index] = keyed.clone();
            if let Err(error) = self.pose() {
                self.source.rig.clips[index] = before;
                self.joint_overrides = offsets;
                return Err(error);
            }
            self.record_edit(PreviewEdit::Keyed {
                clip: index,
                before: Box::new(before),
                after: Box::new(keyed),
                offsets,
            });
            return Ok(());
        }
        keyed.name = format!("{} keyed", keyed.name.chars().take(80).collect::<String>());
        let morph = self.takes.get(self.take).and_then(|take| take.morph);
        self.add_session_clip(keyed, self.time, morph)
    }

    fn add_session_clip(
        &mut self,
        clip: gana_core::AnimationClip,
        time: f64,
        morph: Option<usize>,
    ) -> Result<(), String> {
        if self.takes.len() >= 1024 {
            return Err("Too many preview takes".into());
        }
        let index = self.source.rig.clips.len();
        let take = Take {
            name: clip.name.clone(),
            skeletal: Some(index),
            morph,
            duration: f64::from(
                clip.duration()
                    .max(morph.map_or(0., |i| self.source.morph_animations[i].duration())),
            ),
            session: true,
        };
        let old_take = self.take;
        let old_time = self.time;
        let offsets = std::mem::take(&mut self.joint_overrides);
        self.source.rig.clips.push(clip);
        self.takes.push(take);
        self.take = self.takes.len() - 1;
        self.time = time;
        if let Err(error) = self.pose() {
            self.source.rig.clips.pop();
            self.takes.pop();
            self.take = old_take;
            self.time = old_time;
            self.joint_overrides = offsets;
            return Err(error);
        }
        self.playing = false;
        self.clear_loop_range();
        self.take_picker_page = None;
        self.selected_event = None;
        self.selected_rotation_key = None;
        self.playback_events.clear();
        self.record_joint_edits(
            offsets
                .into_iter()
                .map(|(index, rotation)| JointEdit {
                    index,
                    before: Some(rotation),
                    after: None,
                })
                .collect(),
        );
        Ok(())
    }

    pub fn remove_session_take(&mut self) -> Result<(), String> {
        let take = self.takes.get(self.take).ok_or("No take selected")?;
        if !take.session {
            return Err("Only loaded session clips can be removed".into());
        }
        let index = take.skeletal.ok_or("Missing session clip")?;
        let removed_take = self.takes.remove(self.take);
        let removed_clip = self.source.rig.clips.remove(index);
        for take in &mut self.takes {
            if let Some(i) = &mut take.skeletal {
                if *i > index {
                    *i -= 1;
                }
            }
        }
        let old_take = self.take;
        let old_time = self.time;
        self.take = self.take.min(self.takes.len().saturating_sub(1));
        self.time = 0.;
        if let Err(error) = self.pose() {
            for take in &mut self.takes {
                if let Some(i) = &mut take.skeletal {
                    if *i >= index {
                        *i += 1;
                    }
                }
            }
            self.source.rig.clips.insert(index, removed_clip);
            self.takes.insert(old_take, removed_take);
            self.take = old_take;
            self.time = old_time;
            return Err(error);
        }
        self.playing = false;
        self.clear_loop_range();
        self.take_picker_page = None;
        self.selected_event = None;
        self.playback_events.clear();
        if let Some(morph) = removed_take.morph {
            if morph >= self.source_morph_count
                && !self.takes.iter().any(|take| take.morph == Some(morph))
            {
                self.source.morph_animations.remove(morph);
                for take in &mut self.takes {
                    if let Some(index) = &mut take.morph {
                        if *index > morph {
                            *index -= 1;
                        }
                    }
                }
            }
        }
        for history in [&mut self.undo, &mut self.redo] {
            history.retain_mut(|edit| match edit {
                PreviewEdit::Events { clip, .. }
                | PreviewEdit::Keyed { clip, .. }
                | PreviewEdit::RenameTake { clip, .. }
                | PreviewEdit::RotationKeys { clip, .. }
                    if *clip == index =>
                {
                    false
                }
                PreviewEdit::Events { clip, .. }
                | PreviewEdit::Keyed { clip, .. }
                | PreviewEdit::RenameTake { clip, .. }
                | PreviewEdit::RotationKeys { clip, .. } => {
                    if *clip > index {
                        *clip -= 1;
                    }
                    true
                }
                PreviewEdit::Joints(_) | PreviewEdit::Expression { .. } => true,
            });
        }
        Ok(())
    }

    pub fn file_notice(&self) -> Option<&'static str> {
        self.file_notice
    }

    pub fn set_file_notice(&mut self, notice: &'static str) {
        self.file_notice = Some(notice);
    }
    pub fn offset_document(&self) -> Result<JointRotationOffsets, String> {
        let joints = self.source.rig.skeleton.joints();
        JointRotationOffsets::new(
            self.joint_overrides
                .iter()
                .map(|(&index, &rotation)| (joints[index].name.clone(), rotation)),
        )
    }

    /// Replace preview offsets by name. Unknown joints leave the preview unchanged.
    pub fn load_offsets(&mut self, document: &JointRotationOffsets) -> Result<(), String> {
        let names: HashMap<_, _> = self
            .source
            .rig
            .skeleton
            .joints()
            .iter()
            .enumerate()
            .map(|(index, joint)| (joint.name.as_str(), index))
            .collect();
        let mut next = HashMap::new();
        for (name, &rotation) in document.joints() {
            let index = *names
                .get(name.as_str())
                .ok_or_else(|| format!("Unknown joint {name}"))?;
            next.insert(index, rotation);
        }
        let previous = std::mem::replace(&mut self.joint_overrides, next);
        if let Err(error) = self.pose() {
            self.joint_overrides = previous;
            return Err(error);
        }
        let indices: BTreeSet<_> = previous
            .keys()
            .chain(self.joint_overrides.keys())
            .copied()
            .collect();
        let mut edits = Vec::new();
        for index in indices {
            let before = previous.get(&index).copied();
            let after = self.joint_overrides.get(&index).copied();
            if before != after {
                edits.push(JointEdit {
                    index,
                    before,
                    after,
                });
            }
        }
        self.record_joint_edits(edits);
        Ok(())
    }
    fn apply_joint_edit(&mut self, index: usize, value: Option<Rotation>) -> Result<(), String> {
        let previous = self.joint_overrides.get(&index).copied();
        match value {
            Some(rotation) => {
                self.joint_overrides.insert(index, rotation);
            }
            None => {
                self.joint_overrides.remove(&index);
            }
        }
        if let Err(error) = self.pose() {
            match previous {
                Some(rotation) => {
                    self.joint_overrides.insert(index, rotation);
                }
                None => {
                    self.joint_overrides.remove(&index);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    fn record_joint_edit(&mut self, edit: JointEdit) {
        self.record_joint_edits(vec![edit]);
    }

    fn record_joint_edits(&mut self, edits: Vec<JointEdit>) {
        if edits.is_empty() {
            return;
        }
        self.record_edit(PreviewEdit::Joints(edits));
    }

    fn record_edit(&mut self, edit: PreviewEdit) {
        self.file_notice = None;
        if self.undo.len() == 128 {
            self.undo.remove(0);
        }
        self.undo.push(edit);
        self.redo.clear();
    }

    fn apply_joint_edits(&mut self, edits: &[JointEdit], after: bool) -> Result<(), String> {
        let previous = self.joint_overrides.clone();
        for edit in edits {
            match if after { edit.after } else { edit.before } {
                Some(rotation) => {
                    self.joint_overrides.insert(edit.index, rotation);
                }
                None => {
                    self.joint_overrides.remove(&edit.index);
                }
            }
        }
        if let Err(error) = self.pose() {
            self.joint_overrides = previous;
            return Err(error);
        }
        Ok(())
    }

    fn apply_edit(&mut self, edit: &PreviewEdit, after: bool) -> Result<(), String> {
        match edit {
            PreviewEdit::Joints(edits) => self.apply_joint_edits(edits, after),
            PreviewEdit::Expression {
                before,
                after: next,
            } => self.apply_facial_expression(if after { next } else { before }),
            PreviewEdit::RenameTake {
                clip,
                before,
                after: next,
            } => {
                let take = self
                    .takes
                    .iter_mut()
                    .find(|take| take.session && take.skeletal == Some(*clip))
                    .ok_or("Session take no longer exists")?;
                let source = self
                    .source
                    .rig
                    .clips
                    .get_mut(*clip)
                    .ok_or("Animation clip no longer exists")?;
                let name = if after { next } else { before };
                source.name = name.clone();
                take.name = name.clone();
                Ok(())
            }
            PreviewEdit::Keyed {
                clip,
                before,
                after: next,
                offsets,
            } => {
                let current = self
                    .source
                    .rig
                    .clips
                    .get_mut(*clip)
                    .ok_or("Animation clip no longer exists")?;
                let previous = std::mem::replace(
                    current,
                    if after {
                        (**next).clone()
                    } else {
                        (**before).clone()
                    },
                );
                let previous_offsets = std::mem::replace(
                    &mut self.joint_overrides,
                    if after {
                        HashMap::new()
                    } else {
                        offsets.clone()
                    },
                );
                if let Err(error) = self.pose() {
                    self.source.rig.clips[*clip] = previous;
                    self.joint_overrides = previous_offsets;
                    return Err(error);
                }
                Ok(())
            }
            PreviewEdit::RotationKeys {
                clip,
                before,
                after: next,
            } => {
                let current = self
                    .source
                    .rig
                    .clips
                    .get_mut(*clip)
                    .ok_or("Animation clip no longer exists")?;
                let previous = std::mem::replace(
                    current,
                    if after {
                        (**next).clone()
                    } else {
                        (**before).clone()
                    },
                );
                if let Err(error) = self.pose() {
                    self.source.rig.clips[*clip] = previous;
                    return Err(error);
                }
                Ok(())
            }
            PreviewEdit::Events {
                clip,
                before,
                after: next,
            } => {
                let source = self
                    .source
                    .rig
                    .clips
                    .get(*clip)
                    .ok_or("Animation clip no longer exists")?;
                let updated = source.clone().with_events(if after {
                    next.clone()
                } else {
                    before.clone()
                })?;
                self.source.rig.clips[*clip] = updated;
                self.selected_event = None;
                Ok(())
            }
        }
    }

    pub fn undo_joint_edit(&mut self) -> Result<(), String> {
        if let Some(edit) = self.undo.last().cloned() {
            self.apply_edit(&edit, false)?;
            self.file_notice = None;
            self.undo.pop();
            self.redo.push(edit);
        }
        Ok(())
    }

    pub fn redo_joint_edit(&mut self) -> Result<(), String> {
        if let Some(edit) = self.redo.last().cloned() {
            self.apply_edit(&edit, true)?;
            self.file_notice = None;
            self.redo.pop();
            self.undo.push(edit);
        }
        Ok(())
    }
    /// Apply a temporary local rotation to the selected joint.
    pub fn rotate_selected(&mut self, axis: [f32; 3]) -> Result<(), String> {
        let index = self.selected_joint.ok_or("Select a skeleton joint first")?;
        let length = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !length.is_finite() || length < 1e-6 {
            return Err("Invalid joint rotation axis".into());
        }
        let (s, c) = 2.5_f32.to_radians().sin_cos();
        let delta = Rotation::from_xyzw([
            axis[0] / length * s,
            axis[1] / length * s,
            axis[2] / length * s,
            c,
        ])?;
        let previous = self.joint_overrides.get(&index).copied();
        let next = Some(previous.unwrap_or_default().compose(delta));
        self.apply_joint_edit(index, next)?;
        self.record_joint_edit(JointEdit {
            index,
            before: previous,
            after: next,
        });
        Ok(())
    }

    pub fn reset_selected_joint(&mut self) -> Result<(), String> {
        let index = self.selected_joint.ok_or("Select a skeleton joint first")?;
        let previous = self.joint_overrides.get(&index).copied();
        if previous.is_some() {
            self.apply_joint_edit(index, None)?;
            self.record_joint_edit(JointEdit {
                index,
                before: previous,
                after: None,
            });
        }
        Ok(())
    }
    pub fn skeleton_visible(&self) -> bool {
        self.skeleton_visible
    }

    pub fn bone_lines(&self) -> &[[[f32; 3]; 2]] {
        &self.bone_lines
    }

    pub fn selected_joint(&self) -> Option<([f32; 3], &str)> {
        let index = self.selected_joint?;
        Some((
            *self.joint_positions.get(index)?,
            &self.source.rig.skeleton.joints().get(index)?.name,
        ))
    }

    pub fn pick_joint(&mut self, camera: Camera, width: i32, height: i32, x: i32, y: i32) -> bool {
        if !self.skeleton_visible {
            return false;
        }
        let nearest = self
            .joint_positions
            .iter()
            .enumerate()
            .filter_map(|(i, &point)| {
                let (px, py) = camera.project(V3::from(point), width as f32, height as f32)?;
                Some((i, (px - x as f32).hypot(py - y as f32)))
            })
            .filter(|(_, distance)| *distance <= 10.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        let changed = self.selected_joint != nearest;
        self.selected_joint = nearest;
        changed
    }

    pub fn toggle_skeleton(&mut self) -> Result<(), String> {
        self.skeleton_visible = !self.skeleton_visible;
        if let Err(error) = self.pose() {
            self.skeleton_visible = !self.skeleton_visible;
            return Err(error);
        }
        Ok(())
    }
    pub fn take_info(&self) -> (&str, usize, usize) {
        match self.takes.get(self.take) {
            Some(take) => (&take.name, self.take + 1, self.takes.len()),
            None => ("Bind pose", 0, 0),
        }
    }
    pub fn looping(&self) -> bool {
        self.looping
    }

    pub fn toggle_loop(&mut self) {
        self.looping = !self.looping;
    }

    pub fn loop_range(&self) -> Option<(f64, f64)> {
        self.loop_range
    }

    /// Set the in or out point at the current playhead position.
    pub fn mark_loop(&mut self, start: bool) -> Result<(), String> {
        let duration = self.timeline().1;
        let (a, b) = self.loop_range.unwrap_or((0., duration));
        let range = if start {
            (self.time, b)
        } else {
            (a, self.time)
        };
        if duration <= 0. || range.1 - range.0 < 0.000001 {
            return Err("Loop out must be after loop in".into());
        }
        self.loop_range = Some(range);
        Ok(())
    }

    pub fn clear_loop_range(&mut self) {
        self.loop_range = None;
    }

    pub fn loop_action(&mut self, action: usize) -> Result<(), String> {
        match action {
            0 => self.mark_loop(true),
            1 => self.mark_loop(false),
            2 => {
                self.clear_loop_range();
                Ok(())
            }
            _ => Err("Invalid loop action".into()),
        }
    }
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Cycle through the preview's fixed playback speeds.
    pub fn change_speed(&mut self, faster: bool) {
        const SPEEDS: [f64; 5] = [0.25, 0.5, 1., 2., 4.];
        let index = SPEEDS.iter().position(|&s| s == self.speed).unwrap_or(2);
        self.speed = SPEEDS[if faster {
            (index + 1).min(4)
        } else {
            index.saturating_sub(1)
        }];
    }
    pub fn timeline(&self) -> (f64, f64) {
        (
            self.time,
            self.takes.get(self.take).map_or(0., |t| t.duration),
        )
    }

    /// Seek without wrapping at the endpoint and pause playback.
    pub fn seek(&mut self, seconds: f64) -> Result<(), String> {
        if !seconds.is_finite() {
            return Err("Invalid character preview time".into());
        }
        let duration = self.timeline().1;
        self.time = seconds.clamp(0., duration);
        self.playback_events.clear();
        self.playing = false;
        self.pose()
    }

    pub fn step_frame(&mut self, forward: bool) -> Result<(), String> {
        const FPS: f64 = 30.;
        let frame = self.time * FPS;
        let nearest = frame.round();
        let frame = if (frame - nearest).abs() < 1e-7 {
            nearest
        } else {
            frame
        };
        let next = if forward {
            frame.floor() + 1.
        } else {
            frame.ceil() - 1.
        };
        self.seek(next / FPS)
    }

    /// Jump to the full take's endpoints and pause playback.
    pub fn seek_endpoint(&mut self, end: bool) -> Result<(), String> {
        self.seek(if end { self.timeline().1 } else { 0. })
    }

    /// Jump to a loop marker, falling back to the take endpoint.
    pub fn seek_loop_boundary(&mut self, end: bool) -> Result<(), String> {
        match self.loop_range {
            Some((start, stop)) => self.seek(if end { stop } else { start }),
            None => self.seek_endpoint(end),
        }
    }
    pub fn new(source: ImportedCharacter, camera: Camera) -> Result<Self, String> {
        let indices: BTreeSet<_> = source
            .rig
            .clip_indices
            .iter()
            .chain(&source.morph_animation_indices)
            .copied()
            .collect();
        let mut takes = Vec::new();
        for index in indices {
            let skeletal = source.rig.clip_indices.iter().position(|&i| i == index);
            let morph = source
                .morph_animation_indices
                .iter()
                .position(|&i| i == index);
            let mut name = String::new();
            let mut duration = 0_f32;
            if let Some(i) = skeletal {
                name = source.rig.clips[i].name.clone();
                duration = duration.max(source.rig.clips[i].duration());
            }
            if let Some(i) = morph {
                name = source.morph_animations[i].name.clone();
                duration = duration.max(source.morph_animations[i].duration());
            }
            takes.push(Take {
                name,
                skeletal,
                morph,
                duration: f64::from(duration),
                session: false,
            });
        }
        let normals = source.mesh.mesh.smooth_normals();
        let mut view = Editor::default();
        view.scene = Default::default();
        view.selected = None;
        view.dock.toggle();
        view.camera = camera;
        view.scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(PREVIEW_MESH),
            material: None,
            name: source.mesh.name.clone(),
            transform: Transform::default(),
        });
        let source_morph_count = source.morph_animations.len();
        let mut preview = Self {
            source,
            normals,
            takes,
            take: 0,
            time: 0.,
            speed: 1.,
            looping: true,
            loop_range: None,
            skeleton_visible: false,
            bone_lines: Vec::new(),
            joint_positions: Vec::new(),
            selected_joint: None,
            selected_rotation_key: None,
            take_picker_page: None,
            take_picker_cursor: 0,
            joint_overrides: HashMap::new(),
            expression: FacialExpression::default(),
            face_page: None,
            face_target: None,
            source_morph_count,
            undo: Vec::new(),
            redo: Vec::new(),
            event_input: None,
            editing_event: None,
            editing_take_name: false,
            selected_event: None,
            playback_events: Vec::new(),
            event_log_visible: false,
            file_notice: None,
            scrubbing: false,
            playing: false,
            upload_pending: true,
            view,
            saved_camera: camera,
            last_tick: Instant::now(),
        };
        preview.pose()?;
        preview.view.scene.world_transforms()?;
        let bounds = preview.view.scene.assets[0].mesh.bounds();
        let center = V3::from(std::array::from_fn(|i| (bounds[0][i] + bounds[1][i]) * 0.5));
        let radius = V3::from(std::array::from_fn(|i| bounds[1][i] - bounds[0][i]))
            .length()
            .max(0.1);
        preview.view.camera.position = center - preview.view.camera.forward() * (radius * 1.8);
        Ok(preview)
    }

    fn pose(&mut self) -> Result<(), String> {
        let take = self.takes.get(self.take);
        let skeleton = &self.source.rig.skeleton;
        let mut pose = match take.and_then(|t| t.skeletal) {
            Some(i) => self.source.rig.clips[i].sample(skeleton, self.time as f32)?,
            None => skeleton.rest_pose(),
        };
        for (&index, &rotation) in &self.joint_overrides {
            pose[index].rotation = pose[index].rotation.compose(rotation);
        }
        let (bones, positions) = if self.skeleton_visible {
            let global = skeleton.global_pose(&pose)?;
            let bones = skeleton
                .joints()
                .iter()
                .enumerate()
                .filter_map(|(i, joint)| {
                    joint
                        .parent
                        .map(|parent| [global[parent].translation, global[i].translation])
                })
                .collect();
            (
                bones,
                global.iter().map(|matrix| matrix.translation).collect(),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let weights = self.facial_weights()?;
        let mesh = &self.source.mesh.mesh;
        let morphed = morph_vertices(
            mesh.vertices(),
            &self.normals,
            &self.source.morph_targets,
            &weights,
        )?;
        let skinned = skin_vertices(
            &morphed.positions,
            &morphed.normals,
            &self.source.weights,
            &skeleton.skin_matrices(&pose)?,
        )?;
        let deformed = mesh.deformed(skinned.positions, skinned.normals)?;
        self.bone_lines = bones;
        self.joint_positions = positions;
        if !self.skeleton_visible {
            self.selected_joint = None;
        }
        let asset = MeshAsset {
            id: PREVIEW_MESH,
            name: self.source.mesh.name.clone(),
            mesh: Arc::new(deformed),
        };
        if self.view.scene.assets.is_empty() {
            self.view.scene.assets.push(asset);
        } else {
            self.view.scene.assets[0] = asset;
        }
        let title = take.map_or("Bind pose", |t| t.name.as_str());
        self.view.status =
            format!("{title} | Space to play | Left and right to change clip | Esc to close");
        self.upload_pending = true;
        Ok(())
    }

    pub fn tick(&mut self, elapsed: f64) -> Result<bool, String> {
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid preview elapsed time".into());
        }
        if !self.playing {
            return Ok(false);
        }
        let Some(take) = self.takes.get(self.take) else {
            self.playing = false;
            return Ok(false);
        };
        if take.duration <= 0. {
            self.playing = false;
            return Ok(false);
        }
        let delta = elapsed.min(0.1) * self.speed;
        let range = self
            .looping
            .then_some(self.loop_range.unwrap_or((0., take.duration)));
        let crossed = match take.skeletal {
            Some(index) => {
                preview_crossed_events(&self.source.rig.clips[index], self.time, delta, range)?
            }
            None => Vec::new(),
        };
        let next = self.time + delta;
        self.time = if self.looping {
            let (start, end) = self.loop_range.unwrap_or((0., take.duration));
            start + (next - start).rem_euclid(end - start)
        } else {
            if next >= take.duration {
                self.playing = false;
            }
            next.min(take.duration)
        };
        self.pose()?;
        if !crossed.is_empty() {
            self.playback_events.extend(crossed);
            let excess = self.playback_events.len().saturating_sub(64);
            self.playback_events.drain(..excess);
        }
        Ok(true)
    }

    pub fn toggle(&mut self) {
        if !self.takes.is_empty() {
            if !self.playing && self.looping {
                if let Some((start, end)) = self.loop_range {
                    if self.time < start || self.time >= end {
                        self.time = start;
                    }
                }
            }
            if !self.playing && !self.looping && self.time >= self.timeline().1 {
                self.time = 0.;
            }
            self.playing = !self.playing;
            self.last_tick = Instant::now();
        }
    }
    pub fn tick_now(&mut self) -> Result<bool, String> {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        self.tick(elapsed)
    }
    pub fn change_take(&mut self, forward: bool) -> Result<(), String> {
        if self.takes.is_empty() {
            return Ok(());
        }
        let index = if forward {
            (self.take + 1) % self.takes.len()
        } else {
            (self.take + self.takes.len() - 1) % self.takes.len()
        };
        self.select_take(index)
    }

    pub fn select_take(&mut self, index: usize) -> Result<(), String> {
        if index >= self.takes.len() {
            return Err("Take no longer exists".into());
        }
        self.take = index;
        self.playing = false;
        self.take_picker_page = None;
        self.time = 0.;
        self.clear_loop_range();
        self.selected_event = None;
        self.selected_rotation_key = None;
        self.playback_events.clear();
        self.pose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn take_picker_pages_and_selects_without_changing_source() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let original = preview.take;
        for _ in 0..TAKE_PICKER_PAGE_SIZE {
            preview.duplicate_take().unwrap();
        }
        preview.toggle_take_picker();
        let picker = preview.take_picker().unwrap();
        assert_eq!(picker.page, 1);
        assert!(picker.rows.iter().any(|row| row.selected && row.session));
        let (left, top, width, row) = take_picker_rect(1000);
        assert!(preview
            .pick_take(1000, left + 2, top + row * 9 + 2)
            .unwrap());
        assert_eq!(preview.take_picker().unwrap().page, 0);
        assert!(preview.pick_take(1000, left + 2, top + row + 2).unwrap());
        assert_eq!(preview.take, original);
        assert!(preview.take_picker().is_none());
        assert!(!preview.pick_take(1000, left + width, top).unwrap());
        assert!(preview.select_take(usize::MAX).is_err());
        assert!(take_picker_toggle_at(692, 12));
        preview.toggle_take_picker();
        assert!(preview.take_picker_key(34).unwrap());
        assert_eq!(preview.take_picker().unwrap().page, 1);
        assert!(preview.take_picker().unwrap().rows[0].focused);
        assert!(preview.take_picker_key(27).unwrap());
        assert_eq!(preview.take, original);
        preview.toggle_take_picker();
        preview.take_picker_key(40).unwrap();
        preview.take_picker_key(13).unwrap();
        assert_eq!(preview.take, original + 1);
        assert!(preview.take_picker().is_none());
    }
    #[test]
    fn session_take_rename_is_validated_and_undoable() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        assert!(preview.begin_take_rename().is_err());
        preview.duplicate_take().unwrap();
        let before = preview.take_info().0.to_string();
        preview.begin_take_rename().unwrap();
        preview.finish_event_input(false).unwrap();
        assert_eq!(preview.take_info().0, before);
        preview.begin_take_rename().unwrap();
        preview.event_input = Some("Walk variation".encode_utf16().collect());
        preview.finish_event_input(true).unwrap();
        assert_eq!(preview.take_info().0, "Walk variation");
        assert_eq!(
            preview.source.rig.clips[preview.selected_clip().unwrap()].name,
            "Walk variation"
        );
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.take_info().0, before);
        preview.redo_joint_edit().unwrap();
        assert_eq!(preview.take_info().0, "Walk variation");
        preview.begin_take_rename().unwrap();
        preview.event_input = Some(Vec::new());
        assert!(preview.finish_event_input(true).is_err());
        preview.remove_session_take().unwrap();
        preview.undo_joint_edit().unwrap();
    }
    #[test]
    fn duplicate_take_bakes_offsets_without_changing_source() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let original = preview.selected_clip().unwrap();
        let original_doc = preview.animation_document().unwrap();
        let morph = preview.takes[preview.take].morph;
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.seek(preview.timeline().1 * 0.5).unwrap();
        preview.rotate_selected([1., 0., 0.]).unwrap();
        let expected = preview.animation_document().unwrap();
        preview.duplicate_take().unwrap();
        assert_ne!(preview.selected_clip().unwrap(), original);
        assert_eq!(preview.takes[preview.take].morph, morph);
        assert!(preview.joint_overrides.is_empty());
        let copy = preview.animation_document().unwrap();
        let skeleton = &preview.source.rig.skeleton;
        let expected = gana_core::AnimationClip::decode_for_skeleton(&expected, skeleton).unwrap();
        let copy = gana_core::AnimationClip::decode_for_skeleton(&copy, skeleton).unwrap();
        assert_eq!(expected.tracks()[0].keys(), copy.tracks()[0].keys());
        preview.remove_session_take().unwrap();
        assert_eq!(preview.animation_document().unwrap(), original_doc);
    }
    #[test]
    fn smoothing_rotation_in_preview_is_undoable() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        assert!(preview.smooth_joint_rotation().is_err());
        preview.seek(preview.timeline().1 * 0.5).unwrap();
        preview.key_selected_joint().unwrap();
        let before = preview.joint_rotation_interpolation();
        preview.smooth_joint_rotation().unwrap();
        assert_eq!(
            preview.joint_rotation_interpolation(),
            Some(gana_core::Interpolation::Cubic)
        );
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.joint_rotation_interpolation(), before);
        preview.redo_joint_edit().unwrap();
        assert_eq!(
            preview.joint_rotation_interpolation(),
            Some(gana_core::Interpolation::Cubic)
        );
        assert!(smooth_rotation_control_at(596, 12));
        assert!(!smooth_rotation_control_at(686, 12));
    }
    #[test]
    fn rotation_interpolation_cycles_in_session_with_undo() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        assert!(preview.cycle_joint_interpolation().is_err());
        preview.seek(preview.timeline().1 * 0.5).unwrap();
        preview.key_selected_joint().unwrap();
        let initial = preview.joint_rotation_interpolation().unwrap();
        preview.cycle_joint_interpolation().unwrap();
        let next = preview.joint_rotation_interpolation().unwrap();
        assert_ne!(initial, next);
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.joint_rotation_interpolation(), Some(initial));
        preview.redo_joint_edit().unwrap();
        assert_eq!(preview.joint_rotation_interpolation(), Some(next));
        assert!(interpolation_control_at(468, 12));
        assert!(!interpolation_control_at(590, 12));
    }
    #[test]
    fn joint_key_buttons_match_their_bounds_and_session_state() {
        assert_eq!(joint_key_control_at(248, 12), Some(0));
        assert_eq!(joint_key_control_at(320, 12), Some(1));
        assert_eq!(joint_key_control_at(392, 12), Some(2));
        assert_eq!(joint_key_control_at(314, 12), None);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        assert!(!preview.can_edit_selected_joint_key());
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        assert!(!preview.can_edit_selected_joint_key());
        preview.seek(preview.timeline().1 * 0.5).unwrap();
        preview.key_selected_joint().unwrap();
        preview.seek(0.).unwrap();
        preview.seek_joint_key(true).unwrap();
        assert!(preview.can_edit_selected_joint_key());
    }
    #[test]
    fn selected_rotation_keys_move_and_delete_with_undo() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let duration = preview.timeline().1;
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.seek(duration * 0.4).unwrap();
        preview.key_selected_joint().unwrap();
        let time = (duration * 0.4) as f32;
        let (left, top, span, height) = timeline_rect(1000, 700);
        let x = left + (f64::from(span) * f64::from(time) / duration).round() as i32;
        assert!(preview
            .pick_joint_key_marker(1000, 700, x, top + height - 2)
            .unwrap());
        assert_eq!(preview.selected_joint_key_time(), Some(time));
        preview.seek(duration * 0.6).unwrap();
        preview.edit_selected_joint_key(true).unwrap();
        let moved = preview.selected_joint_key_time().unwrap();
        assert_ne!(moved, time);
        preview.edit_selected_joint_key(false).unwrap();
        assert!(preview.selected_joint_key_time().is_none());
        preview.undo_joint_edit().unwrap();
        assert!(preview
            .joint_rotation_keys()
            .iter()
            .any(|key| key.time == moved));
        preview.undo_joint_edit().unwrap();
        assert!(preview
            .joint_rotation_keys()
            .iter()
            .any(|key| key.time == time));
        assert!(preview
            .pick_joint_key_marker(1000, 700, x, top + height - 2)
            .unwrap());
        preview.seek(duration * 0.8).unwrap();
        preview.duplicate_selected_joint_key().unwrap();
        let copied = preview.selected_joint_key_time().unwrap();
        assert!(preview
            .joint_rotation_keys()
            .iter()
            .any(|key| key.time == time));
        assert!(preview
            .joint_rotation_keys()
            .iter()
            .any(|key| key.time == copied));
        preview.undo_joint_edit().unwrap();
        assert!(!preview
            .joint_rotation_keys()
            .iter()
            .any(|key| key.time == copied));
        preview.redo_joint_edit().unwrap();
        assert!(preview
            .joint_rotation_keys()
            .iter()
            .any(|key| key.time == copied));
    }
    #[test]
    fn joint_key_navigation_stops_at_track_endpoints() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        assert!(preview.joint_rotation_keys().is_empty());
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        let duration = preview.timeline().1;
        preview.seek(duration * 0.25).unwrap();
        preview.key_selected_joint().unwrap();
        preview.seek(duration * 0.75).unwrap();
        preview.key_selected_joint().unwrap();
        let keys = preview.joint_rotation_keys().to_vec();
        assert!(keys.len() >= 2);
        let first = f64::from(keys.first().unwrap().time);
        let last = f64::from(keys.last().unwrap().time);
        preview.seek(first).unwrap();
        assert!(preview.seek_joint_key(false).is_err());
        preview.seek(last).unwrap();
        assert!(preview.seek_joint_key(true).is_err());
        preview.seek_joint_key(false).unwrap();
        assert!(preview.timeline().0 < last);
        preview.seek_joint_key(true).unwrap();
        assert!((preview.timeline().0 - last).abs() < 1e-5);
    }
    #[test]
    fn repeated_joint_keys_edit_one_session_take_with_undo() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let duration = preview.timeline().1;
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.seek(duration * 0.25).unwrap();
        preview.key_selected_joint().unwrap();
        let count = preview.takes.len();
        let clip = preview.selected_clip().unwrap();
        let before = preview.animation_document().unwrap();
        preview.seek(duration * 0.75).unwrap();
        preview.rotate_selected([0., 1., 0.]).unwrap();
        preview.key_selected_joint().unwrap();
        assert_eq!(preview.takes.len(), count);
        assert_eq!(preview.selected_clip().unwrap(), clip);
        assert!(preview.joint_overrides.is_empty());
        let after = preview.animation_document().unwrap();
        assert_ne!(before, after);
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.joint_overrides.len(), 1);
        preview.redo_joint_edit().unwrap();
        assert_eq!(preview.animation_document().unwrap(), after);
        preview.remove_session_take().unwrap();
        preview.undo_joint_edit().unwrap();
    }
    #[test]
    fn keying_joint_creates_session_take_without_changing_source() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let original = preview.selected_clip().unwrap();
        let duration = preview.timeline().1;
        preview.seek(duration * 0.5).unwrap();
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.rotate_selected([1., 0., 0.]).unwrap();
        let expected = preview.source.rig.clips[original]
            .sample_joint(&preview.source.rig.skeleton, 0, preview.time as f32)
            .unwrap()
            .rotation
            .compose(preview.joint_overrides[&0])
            .xyzw();
        preview.key_selected_joint().unwrap();
        assert!(preview.takes[preview.take].session);
        assert!(preview.joint_overrides.is_empty());
        let keyed = preview.selected_clip().unwrap();
        assert_ne!(keyed, original);
        let actual = preview.source.rig.clips[keyed]
            .sample_joint(&preview.source.rig.skeleton, 0, preview.time as f32)
            .unwrap()
            .rotation
            .xyzw();
        assert!(expected
            .iter()
            .zip(actual)
            .all(|(a, b)| (a - b).abs() < 1e-5));
        let exported = preview.animation_document().unwrap();
        assert!(gana_core::AnimationClip::decode_for_skeleton(
            &exported,
            &preview.source.rig.skeleton
        )
        .is_ok());
        preview.remove_session_take().unwrap();
        assert_eq!(preview.selected_clip().unwrap(), original);
        assert!(key_joint_control_at(128, 12));
    }
    #[test]
    fn playback_event_log_is_bounded_and_clears_on_seek() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let events = (0..70)
            .map(|i| AnimationEvent {
                time: 0.01,
                name: format!("event {i}"),
            })
            .collect();
        preview
            .set_event_document(&AnimationEventDocument::new(events).unwrap())
            .unwrap();
        preview.toggle_event_log();
        preview.toggle();
        preview.tick(0.1).unwrap();
        let log = preview.event_log().unwrap();
        assert_eq!(log.len(), 64);
        assert_eq!(log[0].name, "event 6");
        assert_eq!(preview.playback_event(), Some("event 69"));
        preview.seek(0.).unwrap();
        assert!(preview.event_log().unwrap().is_empty());
        assert!(event_log_control_at(12, 12));
        assert!(!event_log_control_at(122, 12));
    }
    #[test]
    fn preview_event_traversal_handles_loop_boundaries() {
        use gana_core::{AnimationClip, AnimationTrack, Interpolation, Keyframe, TrackProperty};
        let track = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![Keyframe::new(0., [0.; 4]), Keyframe::new(1., [1.; 4])],
        )
        .unwrap();
        let clip = AnimationClip::new("test".into(), 1, vec![track])
            .unwrap()
            .with_events(vec![
                AnimationEvent {
                    time: 0.25,
                    name: "in".into(),
                },
                AnimationEvent {
                    time: 0.5,
                    name: "middle".into(),
                },
                AnimationEvent {
                    time: 0.75,
                    name: "out".into(),
                },
            ])
            .unwrap();
        let crossed = preview_crossed_events(&clip, 0.5, 0.5, Some((0.25, 0.75))).unwrap();
        assert_eq!(
            crossed.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["out", "in", "middle"]
        );
        let once = preview_crossed_events(&clip, 0.5, 0.5, None).unwrap();
        assert_eq!(
            once.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["out"]
        );
        assert!(preview_crossed_events(&clip, 0., f64::NAN, None).is_err());
    }
    #[test]
    fn clicking_overlapping_event_markers_cycles_selection() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let time = (preview.timeline().1 * 0.5) as f32;
        preview
            .set_event_document(
                &AnimationEventDocument::new(vec![
                    AnimationEvent {
                        time,
                        name: "a".into(),
                    },
                    AnimationEvent {
                        time,
                        name: "b".into(),
                    },
                ])
                .unwrap(),
            )
            .unwrap();
        let (x, y, width, _) = timeline_rect(1000, 700);
        let marker = x + (f64::from(width) * 0.5).round() as i32;
        assert!(!preview.pick_event_marker(1000, 700, marker, y + 1).unwrap());
        assert!(preview.pick_event_marker(1000, 700, marker, y - 5).unwrap());
        assert_eq!(preview.selected_event(), Some(0));
        assert!(preview.pick_event_marker(1000, 700, marker, y - 5).unwrap());
        assert_eq!(preview.selected_event(), Some(1));
        assert!(preview.pick_event_marker(1000, 700, marker, y - 5).unwrap());
        assert_eq!(preview.selected_event(), Some(0));
    }
    #[test]
    fn duplicate_events_can_be_selected_and_retimed_individually() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let duration = preview.timeline().1;
        let at = (duration * 0.25) as f32;
        preview
            .set_event_document(
                &AnimationEventDocument::new(vec![
                    AnimationEvent {
                        time: at,
                        name: "left".into(),
                    },
                    AnimationEvent {
                        time: at,
                        name: "right".into(),
                    },
                ])
                .unwrap(),
            )
            .unwrap();
        preview.seek(0.).unwrap();
        preview.seek_event(true).unwrap();
        assert_eq!(preview.selected_event(), Some(0));
        preview.seek_event(true).unwrap();
        assert_eq!(preview.selected_event(), Some(1));
        preview.seek(duration * 0.75).unwrap();
        preview.move_event_to_playhead().unwrap();
        assert_eq!(preview.events()[0].name, "left");
        assert_eq!(preview.events()[1].name, "right");
        assert!((f64::from(preview.events()[1].time) - duration * 0.75).abs() < 1e-5);
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.events()[1].time, at);
    }
    #[test]
    fn renaming_event_preserves_time_and_supports_undo() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.seek(preview.timeline().1 * 0.5).unwrap();
        preview.add_event("step".into()).unwrap();
        let original = preview.events().to_vec();
        preview.begin_event_rename().unwrap();
        preview.finish_event_input(false).unwrap();
        assert_eq!(preview.events(), original);
        preview.begin_event_rename().unwrap();
        for _ in 0..4 {
            preview.type_event_char(8);
        }
        for unit in "contact".encode_utf16() {
            preview.type_event_char(unit);
        }
        preview.finish_event_input(true).unwrap();
        assert_eq!(preview.events()[0].name, "contact");
        assert_eq!(preview.events()[0].time, original[0].time);
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.events(), original);
    }
    #[test]
    fn removing_session_clip_prunes_only_its_event_history() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let document = preview.animation_document().unwrap();
        let first = preview.takes.len();
        preview.load_animation_document(&document).unwrap();
        preview.add_event("first".into()).unwrap();
        preview.load_animation_document(&document).unwrap();
        preview.add_event("second".into()).unwrap();
        preview.take = first;
        preview.remove_session_take().unwrap();
        preview.undo_joint_edit().unwrap();
        assert!(preview.events().is_empty());
        preview.redo_joint_edit().unwrap();
        assert!(preview.events().iter().any(|event| event.name == "second"));
    }
    #[test]
    fn loading_event_documents_is_atomic_and_undoable() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let original = preview.events().to_vec();
        let duration = preview.timeline().1 as f32;
        let invalid = AnimationEventDocument::new(vec![AnimationEvent {
            time: duration + 1.,
            name: "late".into(),
        }])
        .unwrap();
        assert!(preview.set_event_document(&invalid).is_err());
        assert_eq!(preview.events(), original);
        let document = AnimationEventDocument::new(vec![AnimationEvent {
            time: duration * 0.5,
            name: "contact".into(),
        }])
        .unwrap();
        let restored = AnimationEventDocument::decode(&document.encode().unwrap()).unwrap();
        preview.set_event_document(&restored).unwrap();
        assert_eq!(preview.events(), document.events());
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.events(), original);
        preview.redo_joint_edit().unwrap();
        assert_eq!(preview.events(), document.events());
        for (i, (x, y, _, _)) in event_file_controls(1000, 700).into_iter().enumerate() {
            assert_eq!(event_file_control_at(1000, 700, x, y), Some(i));
        }
    }
    #[test]
    fn preview_events_edit_export_and_undo_with_joint_edits() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let initial = preview.events().to_vec();
        preview.seek(preview.timeline().1 * 0.5).unwrap();
        preview.begin_event_input().unwrap();
        for unit in "footstep".encode_utf16() {
            preview.type_event_char(unit);
        }
        preview.finish_event_input(true).unwrap();
        assert!(preview.events().iter().any(|e| e.name == "footstep"));
        assert!(preview
            .baked_animation()
            .unwrap()
            .events()
            .iter()
            .any(|e| e.name == "footstep"));
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.rotate_selected([1., 0., 0.]).unwrap();
        preview.undo_joint_edit().unwrap();
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.events(), initial);
        preview.redo_joint_edit().unwrap();
        assert!(preview.events().iter().any(|e| e.name == "footstep"));
        preview.remove_event_at_playhead().unwrap();
        assert_eq!(preview.events(), initial);
    }
    #[test]
    fn endpoint_navigation_pauses_and_preserves_loop_marks() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let duration = preview.timeline().1;
        preview.seek(duration * 0.25).unwrap();
        preview.mark_loop(true).unwrap();
        let range = preview.loop_range();
        preview.toggle();
        preview.seek_endpoint(true).unwrap();
        assert!(!preview.playing);
        assert_eq!(preview.timeline().0, duration);
        preview.seek_endpoint(false).unwrap();
        assert_eq!(preview.timeline().0, 0.);
        assert_eq!(preview.loop_range(), range);
    }
    #[test]
    fn loop_boundary_navigation_uses_marks_or_take_endpoints() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let duration = preview.timeline().1;
        preview.seek_loop_boundary(true).unwrap();
        assert_eq!(preview.timeline().0, duration);
        preview.seek(duration * 0.25).unwrap();
        preview.mark_loop(true).unwrap();
        preview.seek(duration * 0.75).unwrap();
        preview.mark_loop(false).unwrap();
        preview.toggle();
        preview.seek_loop_boundary(false).unwrap();
        assert!(!preview.playing);
        assert_eq!(preview.timeline().0, duration * 0.25);
        preview.seek_loop_boundary(true).unwrap();
        assert_eq!(preview.timeline().0, duration * 0.75);
    }
    #[test]
    fn frame_steps_snap_to_the_next_grid_boundary() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.seek(0.05).unwrap();
        preview.step_frame(true).unwrap();
        assert!((preview.timeline().0 - 2. / 30.).abs() < 1e-9);
        preview.step_frame(false).unwrap();
        assert!((preview.timeline().0 - 1. / 30.).abs() < 1e-9);
        preview.seek(0.05).unwrap();
        preview.step_frame(false).unwrap();
        assert!((preview.timeline().0 - 1. / 30.).abs() < 1e-9);
        preview.seek(0.).unwrap();
        preview.step_frame(false).unwrap();
        assert_eq!(preview.timeline().0, 0.);
    }
    #[test]
    fn preview_loop_range_wraps_and_resets_on_take_change() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let duration = preview.timeline().1;
        assert!(duration > 0.);
        preview.seek(duration * 0.25).unwrap();
        preview.mark_loop(true).unwrap();
        preview.seek(duration * 0.75).unwrap();
        preview.mark_loop(false).unwrap();
        let range = preview.loop_range().unwrap();
        preview.seek(range.1).unwrap();
        assert!(preview.mark_loop(true).is_err());
        assert_eq!(preview.loop_range(), Some(range));
        preview.toggle();
        assert_eq!(preview.timeline().0, range.0);
        preview.tick(0.1).unwrap();
        assert!(preview.timeline().0 >= range.0 && preview.timeline().0 < range.1);
        preview.change_take(true).unwrap();
        assert!(preview.loop_range().is_none());
    }
    #[test]
    fn removing_session_takes_keeps_other_clip_indices_valid() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        assert!(preview.remove_session_take().is_err());
        let text = preview.animation_document().unwrap();
        let original_count = preview.takes.len();
        preview.load_animation_document(&text).unwrap();
        preview.load_animation_document(&text).unwrap();
        preview.take = original_count;
        preview.remove_session_take().unwrap();
        assert_eq!(preview.takes.len(), original_count + 1);
        assert!(preview.takes[preview.take].session);
        preview.seek(0.25).unwrap();
        preview.remove_session_take().unwrap();
        assert_eq!(preview.takes.len(), original_count);
        assert!(preview.remove_session_take().is_err());
    }
    #[test]
    fn character_take_document_preserves_skeletal_and_facial_tracks() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let name = source.morph_targets[0].name.clone();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.seek(0.25).unwrap();
        preview
            .set_facial_expression(&FacialExpression::new([(name, 0.65)]).unwrap())
            .unwrap();
        assert!(preview.character_take_document().is_err());
        preview.key_facial_expression().unwrap();
        let text = preview.character_take_document().unwrap();
        let count = preview.takes.len();
        assert!(preview.load_character_take_document("invalid").is_err());
        assert_eq!(preview.takes.len(), count);
        preview.load_character_take_document(&text).unwrap();
        preview.seek(0.25).unwrap();
        assert!((preview.facial_weights().unwrap()[0] - 0.65).abs() < 1e-5);
        assert!(preview.baked_animation().is_ok());
    }

    #[test]
    fn morph_documents_round_trip_through_preview_takes() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let name = source.morph_targets[0].name.clone();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.seek(0.25).unwrap();
        preview
            .set_facial_expression(&FacialExpression::new([(name, 0.7)]).unwrap())
            .unwrap();
        assert!(preview.morph_animation_document().is_err());
        preview.key_facial_expression().unwrap();
        let document = preview.morph_animation_document().unwrap();
        let count = preview.takes.len();
        assert!(preview.load_morph_animation_document("invalid").is_err());
        assert_eq!(preview.takes.len(), count);
        preview.load_morph_animation_document(&document).unwrap();
        preview.seek(0.25).unwrap();
        assert!((preview.facial_weights().unwrap()[0] - 0.7).abs() < 1e-5);
        assert_eq!(preview.takes.len(), count + 1);
    }

    #[test]
    fn keyed_face_takes_keep_shared_morphs_until_last_removal() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let name = source.morph_targets[0].name.clone();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let original_morphs = preview.source.morph_animations.len();
        preview.seek(0.25).unwrap();
        assert!(preview.key_facial_expression().is_err());
        preview
            .set_facial_expression(&FacialExpression::new([(name, 0.8)]).unwrap())
            .unwrap();
        preview.key_facial_expression().unwrap();
        assert!(preview.facial_expression().weights().is_empty());
        assert!((preview.facial_weights().unwrap()[0] - 0.8).abs() < 1e-5);
        assert_eq!(preview.source.morph_animations.len(), original_morphs + 1);
        preview.duplicate_take().unwrap();
        preview.remove_session_take().unwrap();
        assert_eq!(preview.source.morph_animations.len(), original_morphs + 1);
        preview.remove_session_take().unwrap();
        assert_eq!(preview.source.morph_animations.len(), original_morphs);
        let (x, y, _, _) = face_key_control(1000, 700);
        assert!(face_key_at(1000, 700, x, y));
    }

    #[test]
    fn face_picker_edits_and_resets_named_weights() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let name = source.morph_targets[0].name.clone();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.toggle_face_picker();
        let (x, y, width, row) = face_picker_rect(1000);
        assert!(preview.pick_face(1000, x + 5, y + row + 2).unwrap());
        assert!(preview.face_picker().unwrap().rows[0].selected);
        let original = preview.face_picker().unwrap().rows[0].weight;
        assert!(preview
            .pick_face(1000, x + width / 4 + 2, y + row * 10 + 2)
            .unwrap());
        assert!((preview.facial_expression().weights()[&name] - original - 0.1).abs() < 1e-5);
        assert!(preview
            .pick_face(1000, x + width / 2 + 2, y + row * 10 + 2)
            .unwrap());
        assert!(preview.facial_expression().weights().is_empty());
        preview.undo_joint_edit().unwrap();
        assert!(preview.facial_expression().weights().contains_key(&name));
        assert!(preview.pick_face(1000, x + 2, y + 2).unwrap());
        assert!(preview.face_picker().is_none());
    }

    #[test]
    fn facial_expression_preview_is_atomic_and_undoable() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let name = source.morph_targets[0].name.clone();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let expression = FacialExpression::new([(name.clone(), 0.8)]).unwrap();
        preview.set_facial_expression(&expression).unwrap();
        let invalid = FacialExpression::new([("missing".into(), 1.)]).unwrap();
        assert!(preview.set_facial_expression(&invalid).is_err());
        assert_eq!(preview.facial_expression().weights()[&name], 0.8);
        preview.undo_joint_edit().unwrap();
        assert!(preview.facial_expression().weights().is_empty());
        preview.redo_joint_edit().unwrap();
        assert_eq!(preview.facial_expression().weights()[&name], 0.8);
        let (x, y, _, _) = facial_expression_controls(1000, 700)[1];
        assert_eq!(facial_expression_control_at(1000, 700, x, y), Some(1));
    }

    #[test]
    fn retarget_preview_accepts_explicit_joint_maps() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut renamed = source.clone();
        let mut joints = renamed.rig.skeleton.joints().to_vec();
        let mut pairs = Vec::new();
        for joint in &mut joints {
            let target = joint.name.clone();
            joint.name = format!("source {target}");
            pairs.push((joint.name.clone(), target));
        }
        renamed.rig.skeleton = gana_core::Skeleton::new(joints).unwrap();
        let map = gana_runtime::RetargetMap::new(pairs).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let template =
            gana_runtime::RetargetMap::decode(&preview.retarget_map_template().unwrap()).unwrap();
        assert_eq!(
            template.pairs().len(),
            preview.source.rig.skeleton.joints().len()
        );
        assert!(template.pairs().iter().all(|(s, t)| s == t));
        let (x, y, _, _) = animation_save_map_control(1000, 700);
        assert!(animation_save_map_at(1000, 700, x, y));
        let before = preview.takes.len();
        assert!(preview.retarget_character(&renamed, false, None).is_err());
        let (clips, joints) = preview
            .retarget_character(&renamed, true, Some(&map))
            .unwrap();
        assert!(clips > 0 && joints > 0);
        assert_eq!(preview.takes.len(), before + clips);
        let (x, y, _, _) = animation_retarget_map_control(1000, 700);
        assert!(animation_retarget_map_at(1000, 700, x, y));
    }

    #[test]
    fn retargeting_adds_session_takes_and_rejects_unmatched_rigs() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source.clone(), Camera::default()).unwrap();
        let count = preview.takes.len();
        let mut unrelated = source.clone();
        let mut joints = unrelated.rig.skeleton.joints().to_vec();
        for joint in &mut joints {
            joint.name = format!("unrelated {}", joint.name);
        }
        unrelated.rig.skeleton = gana_core::Skeleton::new(joints).unwrap();
        assert!(preview.retarget_character(&unrelated, false, None).is_err());
        assert_eq!(preview.takes.len(), count);
        let mut no_root = source.clone();
        let mut joints = no_root.rig.skeleton.joints().to_vec();
        for joint in &mut joints {
            if joint.parent.is_none() {
                joint.name = format!("unmatched {}", joint.name);
            }
        }
        no_root.rig.skeleton = gana_core::Skeleton::new(joints).unwrap();
        assert!(preview.retarget_character(&no_root, true, None).is_err());
        assert_eq!(preview.takes.len(), count);
        let (clips, joints) = preview.retarget_character(&source, false, None).unwrap();
        assert_eq!(clips, source.rig.clips.len());
        assert_eq!(joints, source.rig.skeleton.joints().len());
        assert_eq!(preview.takes.len(), count + clips);
        assert!(preview.takes[count..]
            .iter()
            .all(|take| take.session && take.morph.is_none()));
        assert!(preview.animation_document().is_ok());
        let (root_clips, _) = preview.retarget_character(&source, true, None).unwrap();
        assert_eq!(root_clips, clips);
        assert_eq!(preview.takes.len(), count + clips * 2);
        let (x, y, _, _) = animation_retarget_root_control(1000, 700);
        assert!(animation_retarget_root_at(1000, 700, x, y));
        let (x, y, _, _) = animation_retarget_control(1000, 700);
        assert!(animation_retarget_at(1000, 700, x, y));
        assert!(!animation_import_at(1000, 700, x, y));
    }

    #[test]
    fn loading_bound_clip_adds_take_without_double_offsets() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.rotate_selected([1., 0., 0.]).unwrap();
        let text = preview.animation_document().unwrap();
        let expected = preview
            .baked_animation()
            .unwrap()
            .sample(&preview.source.rig.skeleton, 0.)
            .unwrap();
        let count = preview.takes.len();
        assert!(preview.load_animation_document("invalid").is_err());
        assert_eq!(preview.takes.len(), count);
        assert_eq!(preview.joint_overrides.len(), 1);
        preview.load_animation_document(&text).unwrap();
        assert_eq!(preview.takes.len(), count + 1);
        assert!(preview.joint_overrides.is_empty());
        let index = preview.takes[preview.take].skeletal.unwrap();
        let actual = preview.source.rig.clips[index]
            .sample(&preview.source.rig.skeleton, 0.)
            .unwrap();
        assert_eq!(expected, actual);
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.joint_overrides.len(), 1);
        let (x, y, _, _) = animation_import_control(1000, 700);
        assert!(animation_import_at(1000, 700, x, y));
    }
    #[test]
    fn exported_clip_matches_preview_joint_offsets() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.rotate_selected([1., 0., 0.]).unwrap();
        let baked = preview.baked_animation().unwrap();
        let restored = gana_core::AnimationClip::decode_for_skeleton(
            &preview.animation_document().unwrap(),
            &preview.source.rig.skeleton,
        )
        .unwrap();
        assert_eq!(baked.name, restored.name);
        let skeleton = &preview.source.rig.skeleton;
        let index = preview.takes[preview.take].skeletal.unwrap();
        for time in [0., 0.25, 0.5] {
            let expected = preview.source.rig.clips[index]
                .sample(skeleton, time)
                .unwrap()[0]
                .rotation
                .compose(preview.joint_overrides[&0])
                .xyzw();
            let actual = restored.sample(skeleton, time).unwrap()[0].rotation.xyzw();
            assert!(expected
                .iter()
                .zip(actual)
                .all(|(a, b)| (a - b).abs() < 1e-5));
        }
        let (x, y, w, h) = animation_export_control(1000, 700);
        assert!(animation_export_at(1000, 700, x, y));
        assert!(!animation_export_at(1000, 700, x + w, y + h));
    }
    #[test]
    fn loading_multiple_offsets_is_one_undoable_action() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let joints = preview.source.rig.skeleton.joints();
        assert!(joints.len() >= 2);
        let rotation = Rotation::from_xyzw([0., 0.2, 0., 1.]).unwrap();
        let document =
            JointRotationOffsets::new(joints.iter().take(2).map(|j| (j.name.clone(), rotation)))
                .unwrap();
        preview.load_offsets(&document).unwrap();
        assert_eq!(preview.joint_overrides.len(), 2);
        preview.set_file_notice("Loaded");
        preview.undo_joint_edit().unwrap();
        assert!(preview.file_notice().is_none());
        assert!(preview.joint_overrides.is_empty());
        preview.redo_joint_edit().unwrap();
        assert_eq!(preview.joint_overrides.len(), 2);
    }
    #[test]
    fn offset_buttons_match_their_hit_regions() {
        for (i, (x, y, width, height)) in offset_controls(1000, 700).into_iter().enumerate() {
            assert_eq!(offset_control_at(1000, 700, x, y), Some(i));
            assert_eq!(
                offset_control_at(1000, 700, x + width - 1, y + height - 1),
                Some(i)
            );
            assert_eq!(offset_control_at(1000, 700, x + width, y), None);
        }
    }
    #[test]
    fn named_offsets_round_trip_and_reject_unknown_joints_atomically() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        preview.rotate_selected([1., 0., 0.]).unwrap();
        let text = preview.offset_document().unwrap().encode().unwrap();
        let document = JointRotationOffsets::decode(&text).unwrap();
        preview.reset_selected_joint().unwrap();
        preview.load_offsets(&document).unwrap();
        assert_eq!(preview.joint_overrides.len(), 1);
        let before = preview.joint_overrides.clone();
        let invalid =
            JointRotationOffsets::new([("unknown joint".into(), Rotation::default())]).unwrap();
        assert!(preview.load_offsets(&invalid).is_err());
        assert_eq!(preview.joint_overrides, before);
        preview.undo_joint_edit().unwrap();
        assert!(preview.joint_overrides.is_empty());
    }
    #[test]
    fn temporary_joint_rotation_survives_scrubbing_and_resets() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        assert!(preview.rotate_selected([1., 0., 0.]).is_err());
        preview.toggle_skeleton().unwrap();
        preview.selected_joint = Some(0);
        assert!(preview.rotate_selected([0.; 3]).is_err());
        preview.rotate_selected([1., 0., 0.]).unwrap();
        let rotation = preview.joint_overrides[&0];
        assert_ne!(rotation, Rotation::default());
        preview.seek(0.5).unwrap();
        assert_eq!(preview.joint_overrides[&0], rotation);
        preview.reset_selected_joint().unwrap();
        assert!(preview.joint_overrides.is_empty());
        preview.undo_joint_edit().unwrap();
        assert_eq!(preview.joint_overrides[&0], rotation);
        preview.undo_joint_edit().unwrap();
        assert!(preview.joint_overrides.is_empty());
        preview.redo_joint_edit().unwrap();
        assert_eq!(preview.joint_overrides[&0], rotation);
        preview.rotate_selected([0., 1., 0.]).unwrap();
        preview.redo_joint_edit().unwrap();
        assert_ne!(preview.joint_overrides[&0], rotation);
    }
    #[test]
    fn skeleton_overlay_tracks_the_sampled_pose() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        assert!(preview.bone_lines().is_empty());
        preview.toggle_skeleton().unwrap();
        assert!(preview.skeleton_visible());
        let count = preview
            .source
            .rig
            .skeleton
            .joints()
            .iter()
            .filter(|j| j.parent.is_some())
            .count();
        assert!(count > 0);
        assert_eq!(preview.bone_lines().len(), count);
        preview.seek(0.5).unwrap();
        assert_eq!(preview.bone_lines().len(), count);
        preview.toggle_skeleton().unwrap();
        assert!(preview.bone_lines().is_empty());
        let (x, y, _, _) = timeline_rect(1000, 700);
        assert!(skeleton_control_at(1000, 700, x + 252, y - 80));
    }
    #[test]
    fn skeleton_joint_picking_selects_and_clears_projected_points() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.toggle_skeleton().unwrap();
        let camera = preview.view.camera;
        let (x, y) = camera
            .project(V3::from(preview.joint_positions[0]), 1000., 700.)
            .unwrap();
        assert!(preview.pick_joint(camera, 1000, 700, x as i32, y as i32));
        assert!(preview.selected_joint().is_some());
        preview.seek(0.5).unwrap();
        assert!(preview.selected_joint().is_some());
        assert!(preview.pick_joint(camera, 1000, 700, -1000, -1000));
        assert!(preview.selected_joint().is_none());
        preview.toggle_skeleton().unwrap();
        assert!(!preview.pick_joint(camera, 1000, 700, x as i32, y as i32));
    }
    #[test]
    fn one_shot_preview_holds_last_pose_and_restarts() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let duration = preview.timeline().1;
        assert!(duration > 0.);
        preview.toggle_loop();
        preview.seek((duration - 0.01).max(0.)).unwrap();
        preview.toggle();
        assert!(preview.tick(0.1).unwrap());
        assert_eq!(preview.timeline().0, duration);
        assert!(!preview.playing);
        preview.toggle();
        assert_eq!(preview.timeline().0, 0.);
        assert!(preview.playing);
    }
    #[test]
    fn preview_speed_changes_playback_without_exceeding_limits() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        preview.change_speed(true);
        assert_eq!(preview.speed(), 2.);
        preview.toggle();
        preview.tick(0.05).unwrap();
        assert!((preview.timeline().0 - 0.1).abs() < 1e-8);
        for _ in 0..10 {
            preview.change_speed(false);
        }
        assert_eq!(preview.speed(), 0.25);
        for _ in 0..10 {
            preview.change_speed(true);
        }
        assert_eq!(preview.speed(), 4.);
    }
    #[test]
    fn preview_timeline_scrubs_and_steps_without_playing() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let (name, index, count) = preview.take_info();
        assert!(!name.is_empty() && index == 1 && count >= 1);
        let (x, y, width, _) = timeline_rect(1000, 700);
        assert_eq!(timeline_fraction(1000, 700, x, y), Some(0.));
        assert_eq!(timeline_fraction(1000, 700, x + width - 1, y), Some(1.));
        assert_eq!(timeline_fraction(1000, 700, x - 1, y), None);
        for (index, (left, top, _, _)) in transport_controls(1000, 700).into_iter().enumerate() {
            assert_eq!(transport_control_at(1000, 700, left, top), Some(index));
        }
        assert_eq!(timeline_drag_fraction(1000, x - 100), 0.);
        assert_eq!(timeline_drag_fraction(1000, x + width + 100), 1.);
        assert!((timeline_drag_fraction(1000, x + 100) - 100. / 329.).abs() < 1e-8);
        preview.toggle();
        preview.seek(0.25).unwrap();
        assert!(!preview.playing);
        assert_eq!(preview.timeline().0, 0.25);
        preview.step_frame(true).unwrap();
        assert!((preview.timeline().0 - 8. / 30.).abs() < 1e-8);
        assert!(preview.seek(f64::NAN).is_err());
        preview.seek(-1.).unwrap();
        assert_eq!(preview.timeline().0, 0.);
    }
    #[test]
    fn example_character_poses_and_animates() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/animated-character.gltf");
        let source = gana_assets::import_first_gltf_character(&path).unwrap();
        let mut preview = CharacterPreview::new(source, Camera::default()).unwrap();
        let before = preview.view.scene.assets[0].mesh.vertices().to_vec();
        preview.toggle();
        assert!(preview.tick(0.1).unwrap());
        assert_ne!(before, preview.view.scene.assets[0].mesh.vertices());
        assert!(preview.upload_pending);
    }
}
