//! OpenGL storage for usage-aware material textures.
use crate::{
    gl_transfer::measure_transfer, GlTransferKind, RenderSurface, SurfaceTextureKey,
    SurfaceTextureSet,
};
use gana_core::{Mesh, Scene, Texture, TextureUsage};
use std::{
    collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque},
    ffi::c_void,
    marker::PhantomData,
    rc::Rc,
};

const TEXTURE_2D: u32 = 0x0de1;
const RGBA: u32 = 0x1908;
const UNSIGNED_BYTE: u32 = 0x1401;
const RGBA8: i32 = 0x8058;
const SRGB8_ALPHA8: i32 = 0x8c43;

// Select the finest complete chain representable by GL and the payload budget.
fn resident_chain(mut width: u32, mut height: u32, budget: usize) -> Option<(u8, usize)> {
    let mut dimensions = Vec::new();
    loop {
        dimensions.push((width, height));
        if width == 1 && height == 1 {
            break;
        }
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
    let mut bytes = Some(0usize);
    let mut selected = None;
    for (level, &(width, height)) in dimensions.iter().enumerate().rev() {
        bytes = bytes.and_then(|tail| {
            (width as usize)
                .checked_mul(height as usize)?
                .checked_mul(4)?
                .checked_add(tail)
        });
        if width <= i32::MAX as u32 && height <= i32::MAX as u32 {
            if let Some(bytes) = bytes.filter(|bytes| *bytes <= budget) {
                selected = Some((level as u8, bytes));
            }
        }
    }
    selected
}

// Select complete chains for all missing maps together. Reduce the largest
// chain first so a single map cannot consume the entire surface budget.
fn surface_chain_budgets(
    images: &[(SurfaceTextureKey, &Texture)],
    available: usize,
) -> Option<Vec<usize>> {
    let mut costs: Vec<_> = images
        .iter()
        .map(|(_, image)| {
            resident_chain(image.width(), image.height(), available).map(|(_, bytes)| bytes)
        })
        .collect::<Option<_>>()?;
    let mut total: u128 = costs.iter().map(|&bytes| bytes as u128).sum();
    let mut largest: BinaryHeap<_> = costs
        .iter()
        .enumerate()
        .filter(|(_, bytes)| **bytes > 4)
        .map(|(i, &bytes)| (bytes, i))
        .collect();
    while total > available as u128 {
        let (_, index) = largest.pop()?;
        let image = images[index].1;
        let (_, smaller) = resident_chain(image.width(), image.height(), costs[index] - 1)?;
        total -= (costs[index] - smaller) as u128;
        costs[index] = smaller;
        if smaller > 4 {
            largest.push((smaller, index));
        }
    }
    Some(costs)
}

#[path = "gl_mip_texture_device.rs"]
mod mip;
pub use mip::GlMipTextureDevice;
#[path = "gl_virtual_page_device.rs"]
mod virtual_pages;
pub use virtual_pages::GlVirtualPageDevice;
#[path = "gl_virtual_atlas.rs"]
mod virtual_atlas;
pub use virtual_atlas::{GlTexSubImage2D, GlVirtualAtlas};

#[derive(Clone, Copy)]
pub struct GlTextureApi {
    pub gen_textures: unsafe extern "system" fn(i32, *mut u32),
    pub delete_textures: unsafe extern "system" fn(i32, *const u32),
    pub bind_texture: unsafe extern "system" fn(u32, u32),
    pub tex_image_2d:
        unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    pub tex_parameter_i: unsafe extern "system" fn(u32, u32, i32),
    pub active_texture: unsafe extern "system" fn(u32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

struct Entry {
    name: u32,
    bytes: usize,
    base_mip: u8,
    selected_budget: usize,
    source: Texture,
    frame: Option<u64>,
    last_use: u64,
    usage_slot: usize,
}

/// Payload accounting for the complete-chain texture cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlTextureMemory {
    pub resident_bytes: usize,
    pub budget_bytes: usize,
    pub resident_textures: usize,
    pub evictions: u64,
    pub pressure_failures: u64,
    pub reduced_textures: usize,
    pub promotions: u64,
    pub demotions: u64,
}

/// Textures newly pinned by a scoped submission. Release after issuing all
/// draws that use their names. Nested scopes must be released in reverse order.
#[must_use = "Release texture pins after submitting the draws"]
pub struct GlTexturePins {
    owner: Rc<()>,
    frame: u64,
    keys: Vec<SurfaceTextureKey>,
}

/// Owns mip chains. Oversized chains start at the finest mip that fits the
/// device budget. Budget counts RGBA payload bytes across resident levels.
pub struct GlTextureDevice {
    api: GlTextureApi,
    anisotropy: crate::GlAnisotropy,
    entries: BTreeMap<SurfaceTextureKey, Entry>,
    /// Oldest first. Superseded stamps are discarded during compaction.
    usage_order: VecDeque<(u64, SurfaceTextureKey, usize)>,
    /// Stable slots make stale-record checks constant time, including after
    /// a texture is removed and its slot is reused.
    usage_slots: Vec<u64>,
    free_usage_slots: Vec<usize>,
    bytes: usize,
    budget: usize,
    frame: Option<u64>,
    frame_bytes: usize,
    pin_owner: Rc<()>,
    clock: u64,
    evictions: u64,
    pressure_failures: u64,
    reduced_textures: usize,
    promotions: u64,
    demotions: u64,
    _thread: PhantomData<Rc<()>>,
}

impl GlTextureDevice {
    /// # Safety
    /// The API must belong to the current context on this thread throughout
    /// operations and destruction. Texture upload uses the current active unit
    /// and leaves its 2D binding at zero. Pixel unpack state must be default.
    pub unsafe fn new(api: GlTextureApi, budget: usize) -> Self {
        unsafe { Self::new_with_anisotropy(api, budget, 8) }
    }

    /// As `new`, with an explicit maximum material anisotropy. Values of one
    /// or zero use isotropic filtering. The driver may clamp larger values.
    ///
    /// # Safety
    /// The same context requirements as `new` apply.
    pub unsafe fn new_with_anisotropy(api: GlTextureApi, budget: usize, requested: u16) -> Self {
        Self {
            api,
            anisotropy: crate::GlAnisotropy::new(requested),
            entries: BTreeMap::new(),
            usage_order: VecDeque::new(),
            usage_slots: Vec::new(),
            free_usage_slots: Vec::new(),
            bytes: 0,
            budget,
            frame: None,
            frame_bytes: 0,
            pin_owner: Rc::new(()),
            clock: 0,
            evictions: 0,
            pressure_failures: 0,
            reduced_textures: 0,
            promotions: 0,
            demotions: 0,
            _thread: PhantomData,
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// None means no material texture has yet probed the current context.
    pub fn anisotropy_supported(&self) -> Option<bool> {
        self.anisotropy.supported()
    }

    /// Begin a frame shared by all consumers of this device. Textures used in
    /// this frame are protected from automatic eviction until the next frame.
    /// Without this call, uploads retain the original strict budget behavior.
    pub fn begin_frame(&mut self) {
        let next = self.frame.unwrap_or(0).wrapping_add(1);
        if next == 0 {
            for entry in self.entries.values_mut() {
                entry.frame = None;
            }
        }
        self.frame = Some(next);
        self.frame_bytes = 0;
    }

    pub fn memory(&self) -> GlTextureMemory {
        GlTextureMemory {
            resident_bytes: self.bytes,
            budget_bytes: self.budget,
            resident_textures: self.entries.len(),
            evictions: self.evictions,
            pressure_failures: self.pressure_failures,
            reduced_textures: self.reduced_textures,
            promotions: self.promotions,
            demotions: self.demotions,
        }
    }

    /// Change the payload budget without invalidating resident texture names.
    /// Release excess entries before reducing it below current residency.
    /// Larger budgets allow reduced entries to promote on their next safe use.
    pub fn set_budget(&mut self, budget: usize) -> Result<(), String> {
        if budget < self.bytes {
            return Err("Resident texture payload exceeds the new budget".into());
        }
        self.budget = budget;
        Ok(())
    }

    /// The authored mip currently uploaded as GL level zero, if resident.
    pub fn resident_base_mip(&self, key: SurfaceTextureKey) -> Option<u8> {
        self.entries.get(&key).map(|entry| entry.base_mip)
    }
    pub fn name(&self, key: SurfaceTextureKey) -> Option<u32> {
        self.entries.get(&key).map(|e| e.name)
    }

    fn next_use(&mut self) -> u64 {
        if self.clock == u64::MAX {
            let previous = std::mem::take(&mut self.usage_order);
            for (old, key, slot) in previous {
                if self.usage_slots[slot] != old {
                    continue;
                }
                let Some(entry) = self.entries.get_mut(&key) else {
                    continue;
                };
                if entry.last_use != old {
                    continue;
                }
                let stamp = self.usage_order.len() as u64 + 1;
                entry.last_use = stamp;
                self.usage_slots[slot] = stamp;
                self.usage_order.push_back((stamp, key, slot));
            }
            self.clock = self.entries.len() as u64;
        }
        self.clock += 1;
        self.clock
    }

    fn touch(&mut self, key: SurfaceTextureKey) {
        let entry = &self.entries[&key];
        if self.frame.is_some() && entry.frame == self.frame {
            return;
        }
        let stamp = self.next_use();
        let entry = self.entries.get_mut(&key).expect("cached texture");
        if self.frame.is_some() {
            self.frame_bytes += entry.bytes;
        }
        entry.frame = self.frame;
        entry.last_use = stamp;
        self.usage_slots[entry.usage_slot] = stamp;
        self.usage_order.push_back((stamp, key, entry.usage_slot));
        self.compact_order();
    }

    fn compact_order(&mut self) {
        if self.usage_order.len() > self.entries.len().saturating_mul(2).saturating_add(64) {
            let slots = &self.usage_slots;
            self.usage_order
                .retain(|(stamp, _, slot)| slots[*slot] == *stamp);
        }
    }

    fn eviction_plan(
        &mut self,
        bytes_needed: usize,
        protected: &BTreeSet<SurfaceTextureKey>,
    ) -> Option<Vec<SurfaceTextureKey>> {
        while self
            .usage_order
            .front()
            .is_some_and(|(stamp, _, slot)| self.usage_slots[*slot] != *stamp)
        {
            self.usage_order.pop_front();
        }
        let mut freed = 0usize;
        let mut remove = Vec::new();
        for (stamp, key, slot) in &self.usage_order {
            if self.usage_slots[*slot] != *stamp {
                continue;
            }
            let Some(entry) = self.entries.get(key) else {
                continue;
            };
            if entry.last_use != *stamp {
                continue;
            }
            if self.frame.is_none() || entry.frame == self.frame || protected.contains(key) {
                continue;
            }
            freed = freed.saturating_add(entry.bytes);
            remove.push(*key);
            if freed >= bytes_needed {
                return Some(remove);
            }
        }
        None
    }

    pub fn ensure(&mut self, key: SurfaceTextureKey, source: &Texture) -> Result<bool, String> {
        self.ensure_protected(key, source, &BTreeSet::new())
    }

    /// Plan and pin the union of visible material textures before drawing.
    /// Call `begin_frame` once per frame before preparing multiple consumers.
    /// If no frame has begun, this starts the first one. Earlier consumers'
    /// current-frame entries remain pinned and count against the budget.
    pub fn prepare_frame_textures<'a>(
        &mut self,
        sources: impl IntoIterator<Item = (SurfaceTextureKey, &'a Texture)>,
    ) -> Result<(), String> {
        let mut images = BTreeMap::new();
        for (key, image) in sources {
            if key.content != image.content_id() {
                return Err("Texture content key mismatch".into());
            }
            if images.insert(key, image).is_some_and(|old| old != image)
                || self
                    .entries
                    .get(&key)
                    .is_some_and(|entry| entry.source != *image)
            {
                return Err("Texture content ID collision".into());
            }
        }
        if self.frame.is_none() {
            self.begin_frame();
        }
        let protected: BTreeSet<_> = images.keys().copied().collect();
        let adjustable: Vec<_> = images
            .into_iter()
            .filter(|(key, _)| {
                self.entries
                    .get(key)
                    .is_none_or(|entry| entry.frame != self.frame)
            })
            .collect();
        let available = self.budget.saturating_sub(self.frame_bytes);
        let budgets = surface_chain_budgets(&adjustable, available).ok_or_else(|| {
            self.pressure_failures = self.pressure_failures.saturating_add(1);
            "Visible texture roots exceed the remaining frame budget".to_owned()
        })?;
        let mut plan: Vec<_> = adjustable
            .into_iter()
            .zip(budgets)
            .map(|((key, image), budget)| {
                let level = resident_chain(image.width(), image.height(), budget)
                    .unwrap()
                    .0;
                let demoting = self
                    .entries
                    .get(&key)
                    .is_some_and(|entry| level > entry.base_mip);
                (demoting, key, image, budget)
            })
            .collect();
        plan.sort_by_key(|(demoting, _, _, _)| !demoting);
        for (_, key, image, budget) in plan {
            self.ensure_at_budget(key, image, &protected, budget, true)?;
        }
        Ok(())
    }

    /// Prepare textures for one submission. Earlier frame pins remain owned
    /// by their original consumer. Release the returned pins after drawing.
    pub fn prepare_scoped_textures<'a>(
        &mut self,
        sources: impl IntoIterator<Item = (SurfaceTextureKey, &'a Texture)>,
    ) -> Result<GlTexturePins, String> {
        if self.frame.is_none() {
            self.begin_frame();
        }
        let frame = self.frame.unwrap();
        let sources: Vec<_> = sources.into_iter().collect();
        let keys: BTreeSet<_> = sources
            .iter()
            .map(|(key, _)| *key)
            .filter(|key| {
                self.entries
                    .get(key)
                    .is_none_or(|entry| entry.frame != Some(frame))
            })
            .collect();
        let pins = GlTexturePins {
            owner: Rc::clone(&self.pin_owner),
            frame,
            keys: keys.into_iter().collect(),
        };
        if let Err(error) = self.prepare_frame_textures(sources) {
            self.release_texture_pins(pins);
            return Err(error);
        }
        Ok(pins)
    }

    /// Release only pins acquired by this scope. GL retains resources needed
    /// by already submitted commands. Callers must not retain texture names
    /// after releasing their pins, and must release nested scopes in LIFO order.
    pub fn release_texture_pins(&mut self, pins: GlTexturePins) {
        if !Rc::ptr_eq(&self.pin_owner, &pins.owner) || self.frame != Some(pins.frame) {
            return;
        }
        for key in pins.keys {
            if let Some(entry) = self.entries.get_mut(&key) {
                if entry.frame == self.frame {
                    entry.frame = None;
                    self.frame_bytes -= entry.bytes;
                }
            }
        }
    }

    fn ensure_protected(
        &mut self,
        key: SurfaceTextureKey,
        source: &Texture,
        protected: &BTreeSet<SurfaceTextureKey>,
    ) -> Result<bool, String> {
        self.ensure_at_budget(key, source, protected, self.budget, false)
    }

    fn ensure_at_budget(
        &mut self,
        key: SurfaceTextureKey,
        source: &Texture,
        protected: &BTreeSet<SurfaceTextureKey>,
        chain_budget: usize,
        allow_demotion: bool,
    ) -> Result<bool, String> {
        if source.content_id() != key.content {
            return Err("Texture content key mismatch".into());
        }
        let mut replaced_bytes = 0;
        let mut replaced_mip = None;
        if let Some(entry) = self.entries.get(&key) {
            if entry.source != *source {
                return Err("Texture content ID collision".into());
            }
            let target =
                if allow_demotion || (entry.base_mip > 0 && chain_budget > entry.selected_budget) {
                    resident_chain(source.width(), source.height(), chain_budget)
                        .map(|(level, _)| level)
                } else {
                    None
                };
            let change = target.is_some_and(|level| {
                level < entry.base_mip || (allow_demotion && level > entry.base_mip)
            });
            if !change && chain_budget > entry.selected_budget {
                self.entries.get_mut(&key).unwrap().selected_budget = chain_budget;
            }
            if !change || (self.frame.is_some() && self.entries[&key].frame == self.frame) {
                self.touch(key);
                return Ok(false);
            }
            replaced_bytes = self.entries[&key].bytes;
            replaced_mip = Some(self.entries[&key].base_mip);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let Some((base_mip, bytes)) = resident_chain(source.width(), source.height(), chain_budget)
        else {
            self.pressure_failures = self.pressure_failures.saturating_add(1);
            return Err("Texture exceeds device budget".into());
        };
        let occupied = self.bytes - replaced_bytes;
        let remove = if occupied > self.budget - bytes {
            let needed = occupied - (self.budget - bytes);
            let mut protected = protected.clone();
            protected.insert(key);
            let Some(remove) = self.eviction_plan(needed, &protected) else {
                if replaced_bytes > 0 {
                    // Keep the usable lower-resolution entry when promotion
                    // would displace textures protected by this frame.
                    self.touch(key);
                    return Ok(false);
                }
                self.pressure_failures = self.pressure_failures.saturating_add(1);
                return Err("Texture device budget exceeded by current frame".into());
            };
            remove
        } else {
            Vec::new()
        };
        let levels = source
            .mip_level(key.usage, base_mip)
            .ok_or("Invalid texture mip")?
            .mipmaps(key.usage);
        let mut name = 0;
        unsafe {
            (self.api.gen_textures)(1, &mut name);
        }
        if name == 0 {
            return Err("OpenGL failed to create texture".into());
        }
        let format = if key.usage == TextureUsage::Color {
            SRGB8_ALPHA8
        } else {
            RGBA8
        };
        measure_transfer(GlTransferKind::Texture, bytes, || unsafe {
            (self.api.bind_texture)(TEXTURE_2D, name);
            for (level, image) in levels.iter().enumerate() {
                (self.api.tex_image_2d)(
                    TEXTURE_2D,
                    level as i32,
                    format,
                    image.width() as i32,
                    image.height() as i32,
                    0,
                    RGBA,
                    UNSIGNED_BYTE,
                    image.pixels().as_ptr().cast(),
                );
            }
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2703); // trilinear minification
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2800, 0x2601);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2802, 0x2901);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2803, 0x2901);
        });
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(format!("OpenGL texture upload error 0x{error:04x}"));
        }
        let filtering = unsafe {
            self.anisotropy
                .apply(self.api.tex_parameter_i, self.api.get_error)
        };
        unsafe {
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        if let Err(error) = filtering {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(error);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(format!("OpenGL texture filtering error 0x{error:04x}"));
        }
        // Keep the old cache usable if allocation or upload fails. The upload
        // can temporarily require one additional chain of driver storage.
        for key in remove {
            self.remove(key);
            self.evictions = self.evictions.saturating_add(1);
        }
        if replaced_bytes > 0 {
            self.remove(key);
            if replaced_mip.is_some_and(|level| base_mip > level) {
                self.demotions = self.demotions.saturating_add(1);
            } else {
                self.promotions = self.promotions.saturating_add(1);
            }
        }
        let total = self.bytes + bytes;
        let last_use = self.next_use();
        let usage_slot = match self.free_usage_slots.pop() {
            Some(slot) => {
                self.usage_slots[slot] = last_use;
                slot
            }
            None => {
                self.usage_slots.push(last_use);
                self.usage_slots.len() - 1
            }
        };
        self.entries.insert(
            key,
            Entry {
                name,
                bytes,
                base_mip,
                selected_budget: chain_budget,
                source: source.clone(),
                frame: self.frame,
                last_use,
                usage_slot,
            },
        );
        self.reduced_textures += usize::from(base_mip > 0);
        if self.frame.is_some() {
            self.frame_bytes += bytes;
        }
        self.usage_order.push_back((last_use, key, usage_slot));
        self.compact_order();
        self.bytes = total;
        Ok(true)
    }

    /// Upload missing images, then bind the five material units in shader
    /// order. Missing maps bind zero. The active unit is reset to zero.
    /// A failed upload may leave earlier images cached for a retry.
    pub fn bind_surface(
        &mut self,
        mesh: &Mesh,
        surface: RenderSurface,
    ) -> Result<SurfaceTextureSet, String> {
        let keys = SurfaceTextureSet::resolve(mesh, surface)?;
        let protected: BTreeSet<_> = keys.units().into_iter().flatten().collect();
        let sources = SurfaceTextureSet::images(mesh, surface)?;
        if protected.iter().all(|key| self.entries.contains_key(key)) {
            for (key, image) in sources {
                self.ensure_protected(key, image, &protected)?;
            }
        } else {
            let mut images = BTreeMap::new();
            for (key, image) in sources {
                if images.insert(key, image).is_some_and(|old| old != image)
                    || self
                        .entries
                        .get(&key)
                        .is_some_and(|entry| entry.source != *image)
                {
                    return Err("Texture content ID collision".into());
                }
            }
            if images.keys().any(|key| !self.entries.contains_key(key)) {
                // Reserve all current-frame and surface entries before choosing
                // mips for new maps. Unused cache entries can be evicted by ensure.
                let locked = if self.frame.is_none() {
                    self.bytes
                } else {
                    self.frame_bytes
                };
                let available = self.budget.saturating_sub(locked);
                let adjustable: Vec<_> = images
                    .iter()
                    .filter(|(key, _)| {
                        self.entries
                            .get(key)
                            .is_none_or(|entry| self.frame.is_some() && entry.frame != self.frame)
                    })
                    .map(|(&key, &image)| (key, image))
                    .collect();
                let budgets = surface_chain_budgets(&adjustable, available).ok_or_else(|| {
                    self.pressure_failures = self.pressure_failures.saturating_add(1);
                    "Texture device budget exceeded by current frame".to_owned()
                })?;
                let mut plan: Vec<_> = adjustable
                    .into_iter()
                    .zip(budgets)
                    .map(|((key, image), budget)| {
                        let level = resident_chain(image.width(), image.height(), budget)
                            .unwrap()
                            .0;
                        let demoting = self
                            .entries
                            .get(&key)
                            .is_some_and(|entry| level > entry.base_mip);
                        (demoting, key, image, budget)
                    })
                    .collect();
                // Release payload through safe demotions before installing or
                // promoting other maps. Current-frame entries remain pinned.
                plan.sort_by_key(|(demoting, _, _, _)| !demoting);
                for (_, key, image, budget) in plan {
                    self.ensure_at_budget(key, image, &protected, budget, true)?;
                }
            }
            for key in images.keys().copied() {
                // The plan already selected the quality of adjustable maps.
                // Pin remaining entries without promoting them again.
                self.touch(key);
            }
        }
        let mut names = [0; 5];
        for (name, key) in names.iter_mut().zip(keys.units()) {
            if let Some(key) = key {
                *name = self.name(key).ok_or("Missing uploaded texture")?;
            }
        }
        self.bind_units(names)?;
        Ok(keys)
    }

    /// Clear the material units and restore active unit zero.
    pub fn unbind_surface(&self) -> Result<(), String> {
        self.bind_units([0; 5])
    }

    fn bind_units(&self, names: [u32; 5]) -> Result<(), String> {
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        unsafe {
            for (unit, name) in names.into_iter().enumerate() {
                (self.api.active_texture)(0x84c0 + unit as u32);
                (self.api.bind_texture)(TEXTURE_2D, name);
            }
            (self.api.active_texture)(0x84c0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("OpenGL material binding error 0x{error:04x}"))
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Release textures outside the caller's complete set of live keys.
    /// A shared device requires the union of all consumers' keys.
    pub fn retain(&mut self, live: impl IntoIterator<Item = SurfaceTextureKey>) -> usize {
        let live: BTreeSet<_> = live.into_iter().collect();
        let removed: Vec<_> = self
            .entries
            .keys()
            .copied()
            .filter(|key| !live.contains(key))
            .collect();
        let count = removed.len();
        for key in removed {
            self.remove(key);
        }
        count
    }

    /// Release cached textures not referenced by any material in `scene`.
    /// Use this convenience method only when this device is dedicated to the
    /// scene renderer. Shared devices must call [`Self::retain`] with the union
    /// of scene and other consumers' live keys.
    pub fn retain_scene(&mut self, scene: &Scene) -> Result<usize, String> {
        let mut live = BTreeSet::new();
        for asset in &scene.assets {
            let mesh = &asset.mesh;
            for slot in 0..mesh.materials().len() {
                let surface = crate::resolve_render_surface(mesh, Some(slot as u32), None);
                live.extend(
                    SurfaceTextureSet::resolve(mesh, surface)?
                        .units()
                        .into_iter()
                        .flatten(),
                );
            }
        }
        Ok(self.retain(live))
    }

    pub fn remove(&mut self, key: SurfaceTextureKey) {
        if let Some(entry) = self.entries.remove(&key) {
            if self.frame.is_some() && entry.frame == self.frame {
                self.frame_bytes -= entry.bytes;
            }
            self.reduced_textures -= usize::from(entry.base_mip > 0);
            self.usage_slots[entry.usage_slot] = 0;
            self.free_usage_slots.push(entry.usage_slot);
            self.compact_order();
            unsafe {
                (self.api.delete_textures)(1, &entry.name);
            }
            self.bytes -= entry.bytes;
        }
    }
}

impl Drop for GlTextureDevice {
    fn drop(&mut self) {
        for entry in self.entries.values() {
            unsafe {
                (self.api.delete_textures)(1, &entry.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    #[derive(Default)]
    struct Mock {
        next: u32,
        error: u32,
        fail: bool,
        live: Vec<u32>,
        levels: Vec<(i32, i32, i32)>,
        active: u32,
        bindings: BTreeMap<u32, u32>,
    }
    thread_local! { static GL: RefCell<Mock> = RefCell::new(Mock::default()); }
    unsafe extern "system" fn gen(_: i32, p: *mut u32) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            s.next += 1;
            let n = s.next;
            s.live.push(n);
            unsafe {
                *p = n;
            }
        });
    }
    unsafe extern "system" fn delete(_: i32, p: *const u32) {
        GL.with(|s| s.borrow_mut().live.retain(|n| *n != unsafe { *p }));
    }
    unsafe extern "system" fn bind(_: u32, name: u32) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            let unit = s.active;
            s.bindings.insert(unit, name);
        });
    }
    unsafe extern "system" fn image(
        _: u32,
        level: i32,
        format: i32,
        _: i32,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
        _: *const c_void,
    ) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            s.levels.push((level, format, 0));
            if s.fail {
                s.error = 0x0505;
            }
        });
    }
    unsafe extern "system" fn param(_: u32, _: u32, _: i32) {}
    unsafe extern "system" fn active(unit: u32) {
        GL.with(|s| s.borrow_mut().active = unit);
    }
    unsafe extern "system" fn error() -> u32 {
        GL.with(|s| std::mem::take(&mut s.borrow_mut().error))
    }

    #[test]
    fn scoped_pins_preserve_outer_consumers_and_allow_later_eviction() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let a = Texture::new(2, 2, vec![1; 16]).unwrap();
        let b = Texture::new(2, 2, vec![2; 16]).unwrap();
        let key = |t: &Texture| SurfaceTextureKey {
            content: t.content_id(),
            usage: TextureUsage::Color,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 20) };
        device.begin_frame();
        let outer = device.prepare_scoped_textures([(key(&a), &a)]).unwrap();
        let inner = device.prepare_scoped_textures([(key(&a), &a)]).unwrap();
        device.release_texture_pins(inner);
        assert!(device.prepare_scoped_textures([(key(&b), &b)]).is_err());
        assert!(device.name(key(&a)).is_some());
        device.release_texture_pins(outer);
        let next = device.prepare_scoped_textures([(key(&b), &b)]).unwrap();
        assert!(device.name(key(&a)).is_none());
        assert!(device.name(key(&b)).is_some());
        device.begin_frame();
        let current = device.prepare_scoped_textures([(key(&b), &b)]).unwrap();
        device.release_texture_pins(next);
        assert!(device.prepare_scoped_textures([(key(&a), &a)]).is_err());
        device.release_texture_pins(current);
    }

    #[test]
    fn frame_plan_shares_budget_across_surfaces_and_pins_consumers() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let images: Vec<_> = (0..3)
            .map(|i| Texture::new(4, 4, vec![i; 64]).unwrap())
            .collect();
        let keys: Vec<_> = images
            .iter()
            .map(|image| SurfaceTextureKey {
                content: image.content_id(),
                usage: TextureUsage::Color,
            })
            .collect();
        let mut device = unsafe { GlTextureDevice::new(api, 40) };
        device.begin_frame();
        device
            .prepare_frame_textures(keys[..2].iter().copied().zip(&images))
            .unwrap();
        assert_eq!(device.bytes(), 40);
        assert_eq!(device.resident_base_mip(keys[0]), Some(1));
        assert_eq!(device.resident_base_mip(keys[1]), Some(1));
        let names = [device.name(keys[0]), device.name(keys[1])];
        device
            .prepare_frame_textures(keys[..2].iter().copied().zip(&images))
            .unwrap();
        assert!(device
            .prepare_frame_textures([(keys[2], &images[2])])
            .is_err());
        assert_eq!([device.name(keys[0]), device.name(keys[1])], names);
        device.begin_frame();
        device
            .prepare_frame_textures([(keys[2], &images[2])])
            .unwrap();
        assert!(device.name(keys[2]).is_some());
        assert!(device.bytes() <= 40);
    }

    #[test]
    fn surface_maps_share_the_available_frame_budget() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let image = Texture::new(4, 4, vec![128; 64]).unwrap();
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(vec![[0.; 2]; 3], vec![image.clone()], vec![Some(0)])
            .unwrap()
            .with_normal_textures(vec![Some(gana_core::NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let mut device = unsafe { GlTextureDevice::new(api, 44) };
        device.begin_frame();
        let other = Texture::new(1, 1, vec![1; 4]).unwrap();
        let other_key = SurfaceTextureKey {
            content: other.content_id(),
            usage: TextureUsage::Data,
        };
        device.ensure(other_key, &other).unwrap();
        let keys = device.bind_surface(&mesh, surface).unwrap();
        assert_eq!(device.resident_base_mip(keys.base.unwrap()), Some(1));
        assert_eq!(device.resident_base_mip(keys.normal.unwrap()), Some(1));
        assert_eq!(device.bytes(), 44);
        assert!(device.name(other_key).is_some());
        device.bind_surface(&mesh, surface).unwrap();
        assert_eq!(device.memory().promotions, 0);

        let mut too_small = unsafe { GlTextureDevice::new(api, 7) };
        too_small.begin_frame();
        assert!(too_small.bind_surface(&mesh, surface).is_err());
        assert!(too_small.is_empty());
    }

    #[test]
    fn previous_frame_maps_can_demote_to_fit_a_surface() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let image = Texture::new(4, 4, vec![128; 64]).unwrap();
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(vec![[0.; 2]; 3], vec![image.clone()], vec![Some(0)])
            .unwrap()
            .with_normal_textures(vec![Some(gana_core::NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let key = SurfaceTextureKey {
            content: image.content_id(),
            usage: TextureUsage::Color,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 84) };
        device.begin_frame();
        device.ensure(key, &image).unwrap();
        let original = device.name(key);
        assert!(device.bind_surface(&mesh, surface).is_err());
        assert_eq!(device.name(key), original);
        device.begin_frame();
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.bind_surface(&mesh, surface).is_err());
        assert_eq!(device.name(key), original);
        assert_eq!(device.resident_base_mip(key), Some(0));
        GL.with(|s| s.borrow_mut().fail = false);
        let keys = device.bind_surface(&mesh, surface).unwrap();
        assert_eq!(device.resident_base_mip(key), Some(1));
        assert_eq!(device.resident_base_mip(keys.normal.unwrap()), Some(1));
        assert_eq!(device.memory().demotions, 1);
        assert_eq!(device.bytes(), 40);
    }

    #[test]
    fn budget_growth_promotes_only_after_the_current_frame() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 20) };
        let source = Texture::new(4, 4, vec![128; 64]).unwrap();
        let key = SurfaceTextureKey {
            content: source.content_id(),
            usage: TextureUsage::Color,
        };
        device.begin_frame();
        device.ensure(key, &source).unwrap();
        let old_name = device.name(key).unwrap();
        assert!(device.set_budget(19).is_err());
        device.set_budget(84).unwrap();
        assert!(!device.ensure(key, &source).unwrap());
        assert_eq!(device.name(key), Some(old_name));
        device.begin_frame();
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.ensure(key, &source).is_err());
        assert_eq!(device.name(key), Some(old_name));
        assert_eq!(device.resident_base_mip(key), Some(1));
        GL.with(|s| s.borrow_mut().fail = false);
        assert!(device.ensure(key, &source).unwrap());
        assert_ne!(device.name(key), Some(old_name));
        assert_eq!(device.resident_base_mip(key), Some(0));
        assert_eq!(device.memory().promotions, 1);
        assert_eq!(device.memory().reduced_textures, 0);
        assert_eq!(device.bytes(), 84);
    }

    #[test]
    fn promotion_preserves_current_frame_working_set() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 20) };
        let large = Texture::new(4, 4, vec![1; 64]).unwrap();
        let small = Texture::new(2, 2, vec![2; 16]).unwrap();
        let a = SurfaceTextureKey {
            content: large.content_id(),
            usage: TextureUsage::Data,
        };
        let b = SurfaceTextureKey {
            content: small.content_id(),
            ..a
        };
        device.begin_frame();
        device.ensure(a, &large).unwrap();
        device.set_budget(40).unwrap();
        device.ensure(b, &small).unwrap();
        device.set_budget(84).unwrap();
        device.begin_frame();
        device.ensure(b, &small).unwrap();
        assert!(!device.ensure(a, &large).unwrap());
        assert_eq!(device.resident_base_mip(a), Some(1));
        assert!(device.name(b).is_some());
        device.begin_frame();
        assert!(device.ensure(a, &large).unwrap());
        assert_eq!(device.resident_base_mip(a), Some(0));
        assert!(device.name(b).is_none());
        assert_eq!(device.memory().evictions, 1);
    }

    #[test]
    fn oversized_chains_keep_the_finest_resident_mip() {
        assert_eq!(resident_chain(4, 4, 84), Some((0, 84)));
        assert_eq!(resident_chain(4, 4, 20), Some((1, 20)));
        assert_eq!(resident_chain(8, 1, 12), Some((2, 12)));
        assert_eq!(resident_chain(9, 3, 4), Some((3, 4)));
        assert_eq!(resident_chain(4, 4, 3), None);
        assert!(resident_chain(u32::MAX, u32::MAX, 4).is_some());
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 20) };
        let source = Texture::new(4, 4, vec![128; 64]).unwrap();
        let key = SurfaceTextureKey {
            content: source.content_id(),
            usage: TextureUsage::Color,
        };
        device.ensure(key, &source).unwrap();
        assert_eq!(device.resident_base_mip(key), Some(1));
        assert_eq!(device.memory().reduced_textures, 1);
        assert_eq!(device.bytes(), 20);
        assert_eq!(source.width(), 4);
        GL.with(|s| assert_eq!(s.borrow().levels.len(), 2));
        device.remove(key);
        assert_eq!(device.memory().reduced_textures, 0);
    }

    #[test]
    fn failed_upload_preserves_planned_evictions() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 20) };
        let first = Texture::new(2, 2, vec![1; 16]).unwrap();
        let second = Texture::new(2, 2, vec![2; 16]).unwrap();
        let key = SurfaceTextureKey {
            content: first.content_id(),
            usage: TextureUsage::Data,
        };
        let other = SurfaceTextureKey {
            content: second.content_id(),
            ..key
        };
        device.begin_frame();
        device.ensure(key, &first).unwrap();
        device.begin_frame();
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.ensure(other, &second).is_err());
        assert!(device.name(key).is_some());
        assert!(device.name(other).is_none());
        assert_eq!(device.memory().evictions, 0);
        assert_eq!(device.bytes(), 20);
        GL.with(|s| s.borrow_mut().fail = false);
        device.ensure(other, &second).unwrap();
        assert!(device.name(key).is_none());
        assert_eq!(device.memory().evictions, 1);
    }

    #[test]
    fn virtual_pages_preserve_gpu_slots_on_failed_upload() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let old = crate::TexturePage {
            texture: 1,
            mip: 1,
            x: 0,
            y: 0,
        };
        let fine = crate::TexturePage { mip: 0, ..old };
        let texture = Texture::new(32, 32, [128, 128, 255, 255].repeat(32 * 32)).unwrap();
        let root = crate::VirtualPageUpload {
            page: old,
            install: crate::PageInstall {
                slot: 0,
                evicted: None,
            },
            usage: TextureUsage::Normal,
            image: texture.clone(),
        };
        let replacement = crate::VirtualPageUpload {
            page: fine,
            install: crate::PageInstall {
                slot: 0,
                evicted: Some(old),
            },
            usage: TextureUsage::Normal,
            image: texture,
        };
        let mut device = unsafe { GlVirtualPageDevice::new(api) };
        device.install(&root).unwrap();
        let name = device.name(0, old).unwrap();
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.install(&replacement).is_err());
        assert_eq!(device.name(0, old), Some(name));
        assert_eq!(device.name(0, fine), None);
        GL.with(|s| s.borrow_mut().fail = false);
        device.install(&replacement).unwrap();
        assert_eq!(device.name(0, old), None);
        assert!(device.name(0, fine).is_some());
        drop(device);
        GL.with(|s| assert!(s.borrow().live.is_empty()));
    }

    #[test]
    fn streamed_mips_bind_fallback_and_retry_failed_uploads() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(4, 4, vec![255; 64]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let mut stream = crate::SurfaceMipStream::new(80);
        let roots = stream.register(&mesh, surface).unwrap();
        let mut device = unsafe { GlMipTextureDevice::new(api, 80) };
        device.install(&roots[0]).unwrap();
        let root_name = device.name(roots[0].key).unwrap();
        stream.begin_frame();
        stream.request(&mesh, surface, [4., 4.], 1.).unwrap();
        let uploads = stream.update(1);
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.install(&uploads[0]).is_err());
        assert_eq!(device.bytes(), 4);
        device
            .bind_surface(&stream, &mesh, surface, [0; 5])
            .unwrap();
        GL.with(|s| assert_eq!(s.borrow().bindings[&0x84c0], root_name));
        GL.with(|s| s.borrow_mut().fail = false);
        device.install(&uploads[0]).unwrap();
        device
            .bind_surface(&stream, &mesh, surface, [0; 5])
            .unwrap();
        GL.with(|s| {
            let s = s.borrow();
            assert_eq!(s.bindings[&0x84c0], device.name(uploads[0].key).unwrap());
            assert_eq!(s.levels.last().unwrap().1, SRGB8_ALPHA8);
            assert_eq!(s.active, 0x84c0);
        });
        assert_eq!(device.bytes(), 68);
        device.unbind_surface().unwrap();
        drop(device);
        GL.with(|s| assert!(s.borrow().live.is_empty()));
    }

    #[test]
    fn coordinated_stream_retries_in_order_and_releases_after_drain() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(4, 4, vec![255; 64]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let key = SurfaceTextureSet::resolve(&mesh, surface)
            .unwrap()
            .base
            .unwrap();
        let mut stream = unsafe { crate::GlSurfaceMipStream::new(api, 80) };
        stream.register(&mesh, surface).unwrap();
        assert_eq!(stream.pending_uploads(), 1);
        assert_eq!(stream.update_budgeted(1, 0).unwrap().uploads, 0);
        assert!(stream.unregister(key).is_err());
        assert!(stream.set_budget(4).is_err());
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(stream.update(1).is_err());
        assert_eq!(stream.pending_uploads(), 1);
        GL.with(|s| s.borrow_mut().fail = false);
        assert_eq!(stream.update(1).unwrap(), 1);
        stream.begin_frame();
        stream.request(&mesh, surface, [4., 4.], 1.).unwrap();
        let stats = stream.update_budgeted(1, 4).unwrap();
        assert_eq!((stats.uploads, stats.bytes), (1, 64));
        assert_eq!(stream.gpu_bytes(), 68);
        assert!(stream.set_budget(3).is_err());
        assert_eq!(stream.gpu_bytes(), 68);
        assert_eq!(stream.set_budget(4).unwrap(), 1);
        assert_eq!(stream.gpu_bytes(), 4);
        stream.unregister(key).unwrap();
        assert_eq!(stream.gpu_bytes(), 0);
        stream.register(&mesh, surface).unwrap();
        stream.update(1).unwrap();
        assert_eq!(stream.retain([key]).unwrap(), 0);
        assert_eq!(stream.retain_scene(&Scene::default()).unwrap(), 1);
        assert_eq!(stream.gpu_bytes(), 0);
        GL.with(|s| assert!(s.borrow().live.is_empty()));
    }

    #[test]
    fn upload_byte_budget_preserves_queue_order() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(2, 2, vec![255; 16]).unwrap()],
                vec![Some(0)],
            )
            .unwrap()
            .with_normal_textures(vec![Some(gana_core::NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let mut stream = unsafe { crate::GlSurfaceMipStream::new(api, 64) };
        stream.register(&mesh, surface).unwrap();
        let first = stream.update_budgeted(8, 4).unwrap();
        assert_eq!((first.uploads, first.bytes, first.queued), (1, 4, 1));
        let second = stream.update_budgeted(8, 4).unwrap();
        assert_eq!((second.uploads, second.bytes, second.queued), (1, 4, 0));
        assert_eq!(stream.gpu_bytes(), 8);
    }

    #[test]
    fn new_texture_reclaims_old_gpu_mips_before_root_install() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mesh = |value| {
            Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
                .unwrap()
                .with_materials(vec![Default::default()], vec![0])
                .unwrap()
                .with_textures(
                    vec![[0.; 2]; 3],
                    vec![Texture::new(4, 4, vec![value; 64]).unwrap()],
                    vec![Some(0)],
                )
                .unwrap()
        };
        let a = mesh(255);
        let b = mesh(128);
        let sa = crate::resolve_render_surface(&a, Some(0), None);
        let sb = crate::resolve_render_surface(&b, Some(0), None);
        let mut stream = unsafe { crate::GlSurfaceMipStream::new(api, 68) };
        stream.register(&a, sa).unwrap();
        stream.update(1).unwrap();
        stream.begin_frame();
        stream.request(&a, sa, [4., 4.], 1.).unwrap();
        stream.update(1).unwrap();
        assert_eq!(stream.gpu_bytes(), 68);
        stream.register(&b, sb).unwrap();
        stream.update(1).unwrap();
        assert_eq!(stream.gpu_bytes(), 8);
        let (device, cpu) = stream.bindings();
        device.bind_surface(cpu, &a, sa, [0; 5]).unwrap();
        device.unbind_surface().unwrap();
    }

    #[test]
    fn retain_releases_only_unused_usage_variants() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 1024) };
        let source = Texture::new(1, 1, vec![255; 4]).unwrap();
        let color = SurfaceTextureKey {
            content: source.content_id(),
            usage: TextureUsage::Color,
        };
        let data = SurfaceTextureKey {
            usage: TextureUsage::Data,
            ..color
        };
        device.ensure(color, &source).unwrap();
        device.ensure(data, &source).unwrap();
        assert_eq!(device.retain([color]), 1);
        assert_eq!(device.len(), 1);
        assert_eq!(device.bytes(), 4);
        assert!(device.name(color).is_some());
        assert!(device.name(data).is_none());
        assert_eq!(device.retain([]), 1);
        assert!(device.is_empty());
    }

    #[test]
    fn binds_material_units_and_clears_missing_maps() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 1024) };
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let capture = crate::GlTransferCapture::start().unwrap();
        let keys = device.bind_surface(&mesh, surface).unwrap();
        device.bind_surface(&mesh, surface).unwrap();
        let stats = capture.finish();
        assert_eq!(stats.calls, [0, 0, 1, 0]);
        assert_eq!(stats.bytes[2], 4);
        let name = device.name(keys.base.unwrap()).unwrap();
        GL.with(|s| {
            let s = s.borrow();
            assert_eq!(s.active, 0x84c0);
            assert_eq!(s.bindings[&0x84c0], name);
            for unit in 1..5 {
                assert_eq!(s.bindings[&(0x84c0 + unit)], 0);
            }
        });
        device.unbind_surface().unwrap();
        GL.with(|s| assert_eq!(s.borrow().bindings[&0x84c0], 0));
    }

    #[test]
    fn frame_retention_evicts_old_textures_and_preserves_current_uses() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 40) };
        let images: Vec<_> = (0..4)
            .map(|i| Texture::new(2, 2, vec![i; 16]).unwrap())
            .collect();
        let keys: Vec<_> = images
            .iter()
            .map(|image| SurfaceTextureKey {
                content: image.content_id(),
                usage: TextureUsage::Color,
            })
            .collect();
        device.begin_frame();
        device.ensure(keys[0], &images[0]).unwrap();
        device.ensure(keys[1], &images[1]).unwrap();
        device.begin_frame();
        device.ensure(keys[1], &images[1]).unwrap();
        device.ensure(keys[2], &images[2]).unwrap();
        assert!(device.name(keys[0]).is_none());
        assert!(device.ensure(keys[3], &images[3]).is_err());
        assert!(device.name(keys[1]).is_some() && device.name(keys[2]).is_some());
        assert_eq!(device.memory().evictions, 1);
        assert_eq!(device.memory().pressure_failures, 1);
        device.begin_frame();
        // A surface can protect a key even before it has been bound this frame.
        let protected = BTreeSet::from([keys[1]]);
        device
            .ensure_protected(keys[0], &images[0], &protected)
            .unwrap();
        assert!(device.name(keys[1]).is_some());
        assert!(device.name(keys[2]).is_none());
        assert_eq!(device.memory().resident_bytes, 40);
        assert_eq!(device.memory().evictions, 2);
        GL.with(|s| assert_eq!(s.borrow().live.len(), 2));
    }

    fn synthetic_cache(count: u64) -> GlTextureDevice {
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, count as usize * 4) };
        let source = Texture::new(1, 1, vec![0; 4]).unwrap();
        for i in 0..count {
            let key = SurfaceTextureKey {
                content: i,
                usage: TextureUsage::Color,
            };
            device.entries.insert(
                key,
                Entry {
                    name: 0,
                    bytes: 4,
                    base_mip: 0,
                    selected_budget: 0,
                    source: source.clone(),
                    frame: if i % 7 == 0 { Some(1) } else { None },
                    last_use: i + 1,
                    usage_slot: i as usize,
                },
            );
            device.usage_slots.push(i + 1);
            device.usage_order.push_back((i + 1, key, i as usize));
        }
        device.frame = Some(1);
        device.frame_bytes = (0..count).filter(|i| i % 7 == 0).count() * 4;
        device.clock = count;
        device.bytes = count as usize * 4;
        device
    }

    fn reference_eviction(
        device: &GlTextureDevice,
        needed: usize,
        protected: &BTreeSet<SurfaceTextureKey>,
    ) -> Option<Vec<SurfaceTextureKey>> {
        let mut candidates: Vec<_> = device
            .entries
            .iter()
            .filter(|(key, entry)| {
                device.frame.is_some() && entry.frame != device.frame && !protected.contains(key)
            })
            .map(|(&key, entry)| (entry.last_use, key, entry.bytes))
            .collect();
        candidates.sort_unstable();
        let mut freed = 0;
        let mut result = Vec::new();
        for (_, key, bytes) in candidates {
            freed += bytes;
            result.push(key);
            if freed >= needed {
                return Some(result);
            }
        }
        None
    }

    #[test]
    fn indexed_eviction_matches_reference_after_touch_remove_and_rollover() {
        let mut device = synthetic_cache(128);
        let key = |content| SurfaceTextureKey {
            content,
            usage: TextureUsage::Color,
        };
        let protected = BTreeSet::from([key(1), key(3), key(11)]);
        for needed in [1, 4, 5, 128, 400, 512] {
            assert_eq!(
                device.eviction_plan(needed, &protected),
                reference_eviction(&device, needed, &protected)
            );
        }
        device.remove(key(2));
        device.clock = u64::MAX;
        device.touch(key(4));
        assert_eq!(
            device
                .usage_order
                .iter()
                .filter(|(stamp, _, slot)| device.usage_slots[*slot] == *stamp)
                .count(),
            device.entries.len()
        );
        assert_eq!(device.entries[&key(4)].frame, Some(1));
        for needed in [1, 4, 5, 128, 400, 512] {
            assert_eq!(
                device.eviction_plan(needed, &protected),
                reference_eviction(&device, needed, &protected)
            );
        }
        device.frame = None;
        assert!(device.eviction_plan(4, &protected).is_none());
    }

    #[test]
    fn disjoint_frame_traversal_reloads_without_evicting_shared_passes() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 12) };
        let images: Vec<_> = (0..6)
            .map(|n| Texture::new(1, 1, vec![n; 4]).unwrap())
            .collect();
        let keys: Vec<_> = images
            .iter()
            .map(|image| SurfaceTextureKey {
                content: image.content_id(),
                usage: TextureUsage::Color,
            })
            .collect();
        for start in [0, 3, 0] {
            device.begin_frame();
            // Shadow and main passes share the same device and frame.
            device.ensure(keys[start], &images[start]).unwrap();
            for i in start..start + 3 {
                device.ensure(keys[i], &images[i]).unwrap();
            }
            for key in &keys[start..start + 3] {
                assert!(device.name(*key).is_some());
            }
            assert_eq!(device.memory().resident_bytes, 12);
        }
        assert_eq!(device.memory().evictions, 6);
        assert_eq!(device.memory().pressure_failures, 0);
        GL.with(|s| assert_eq!(s.borrow().live.len(), 3));
    }

    #[test]
    #[ignore = "Synthetic CPU eviction planner benchmark"]
    fn indexed_texture_eviction_benchmark() {
        use std::{hint::black_box, time::Instant};
        let mut device = synthetic_cache(50_000);
        let protected = BTreeSet::new();
        let start = Instant::now();
        for _ in 0..100 {
            black_box(reference_eviction(&device, 16, &protected));
        }
        let reference = start.elapsed();
        let start = Instant::now();
        for _ in 0..100 {
            black_box(device.eviction_plan(16, &protected));
        }
        eprintln!(
            "50k textures, 100 four-entry plans: full scan {reference:?}, indexed {:?}",
            start.elapsed()
        );
        let mut indexed = synthetic_cache(50_000);
        let mut baseline = synthetic_cache(50_000);
        let keys: Vec<_> = indexed.entries.keys().copied().collect();
        let start = Instant::now();
        for _ in 0..5 {
            baseline.begin_frame();
            for key in &keys {
                baseline.clock += 1;
                let entry = baseline.entries.get_mut(key).unwrap();
                entry.frame = baseline.frame;
                entry.last_use = baseline.clock;
            }
        }
        let reference = start.elapsed();
        let start = Instant::now();
        for _ in 0..5 {
            indexed.begin_frame();
            for &key in &keys {
                indexed.touch(key);
            }
        }
        eprintln!(
            "50k touches over 5 frames: map only {reference:?}, indexed {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn uploads_usage_specific_mips_and_preserves_cache_on_failure() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 1024) };
        let source = Texture::new(2, 2, vec![128; 16]).unwrap();
        let color = SurfaceTextureKey {
            content: source.content_id(),
            usage: TextureUsage::Color,
        };
        let normal = SurfaceTextureKey {
            usage: TextureUsage::Normal,
            ..color
        };
        assert!(device.ensure(color, &source).unwrap());
        assert!(!device.ensure(color, &source).unwrap());
        assert_eq!(device.bytes(), 20);
        GL.with(|s| {
            assert_eq!(
                s.borrow().levels,
                [(0, SRGB8_ALPHA8, 0), (1, SRGB8_ALPHA8, 0)]
            );
            s.borrow_mut().fail = true;
        });
        assert!(device.ensure(normal, &source).is_err());
        assert!(device.name(color).is_some());
        assert!(device.name(normal).is_none());
        GL.with(|s| assert_eq!(s.borrow().live.len(), 1));
        device.remove(color);
        assert_eq!(device.bytes(), 0);
    }
}
