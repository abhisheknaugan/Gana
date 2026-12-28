//! OpenGL atlas and page-table storage for virtual material sampling.
use super::{GlTextureApi, RGBA, RGBA8, SRGB8_ALPHA8, TEXTURE_2D, UNSIGNED_BYTE};
use crate::{TexturePage, VirtualMaterialMap, VirtualPageTable, VirtualPageUpload};
use gana_core::TextureUsage;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    marker::PhantomData,
    rc::Rc,
};

pub type GlTexSubImage2D =
    unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);

/// A fixed-size physical atlas and one current virtual page table.
pub struct GlVirtualAtlas {
    api: GlTextureApi,
    sub_image: GlTexSubImage2D,
    atlas: u32,
    tables: BTreeMap<u64, u32>,
    valid_tables: BTreeSet<u64>,
    tile: u32,
    slots: usize,
    columns: u32,
    max_side: u32,
    usage: TextureUsage,
    pages: BTreeMap<usize, TexturePage>,
    _thread: PhantomData<Rc<()>>,
}

impl GlVirtualAtlas {
    /// # Safety
    /// The API and context must remain valid on this thread through destruction.
    /// Pixel unpack state must be default. Supply the device's maximum texture side.
    pub unsafe fn new(
        api: GlTextureApi,
        sub_image: GlTexSubImage2D,
        tile: u32,
        slots: usize,
        columns: u32,
        max_side: u32,
        usage: TextureUsage,
    ) -> Result<Self, String> {
        if !tile.is_power_of_two()
            || !(4..=1024).contains(&tile)
            || slots == 0
            || slots > 65536
            || columns == 0
            || columns as usize > slots
            || max_side > i32::MAX as u32
        {
            return Err("Invalid virtual atlas layout".into());
        }
        let rows = (slots as u32).div_ceil(columns);
        let width = columns
            .checked_mul(tile)
            .filter(|&n| n <= max_side)
            .ok_or("Atlas width exceeds device limit")?;
        let height = rows
            .checked_mul(tile)
            .filter(|&n| n <= max_side)
            .ok_or("Atlas height exceeds device limit")?;
        let error = unsafe { (api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let mut names = [0u32; 1];
        unsafe {
            (api.gen_textures)(1, names.as_mut_ptr());
        }
        if names.contains(&0) {
            unsafe {
                (api.delete_textures)(1, names.as_ptr());
            }
            return Err("OpenGL failed to create virtual atlas textures".into());
        }
        let format = if usage == TextureUsage::Color {
            SRGB8_ALPHA8
        } else {
            RGBA8
        };
        unsafe {
            (api.bind_texture)(TEXTURE_2D, names[0]);
            (api.tex_image_2d)(
                TEXTURE_2D,
                0,
                format,
                width as i32,
                height as i32,
                0,
                RGBA,
                UNSIGNED_BYTE,
                std::ptr::null(),
            );
            for name in names {
                (api.bind_texture)(TEXTURE_2D, name);
                (api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2600);
                (api.tex_parameter_i)(TEXTURE_2D, 0x2800, 0x2600);
                (api.tex_parameter_i)(TEXTURE_2D, 0x2802, 0x812f);
                (api.tex_parameter_i)(TEXTURE_2D, 0x2803, 0x812f);
            }
            (api.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (api.get_error)() };
        if error != 0 {
            unsafe {
                (api.delete_textures)(1, names.as_ptr());
            }
            return Err(format!(
                "OpenGL virtual atlas allocation error 0x{error:04x}"
            ));
        }
        Ok(Self {
            api,
            sub_image,
            atlas: names[0],
            tables: BTreeMap::new(),
            valid_tables: BTreeSet::new(),
            tile,
            slots,
            columns,
            max_side,
            usage,
            pages: BTreeMap::new(),
            _thread: PhantomData,
        })
    }

    pub fn columns(&self) -> u32 {
        self.columns
    }

    pub fn install(&mut self, upload: &VirtualPageUpload) -> Result<(), String> {
        let slot = upload.install.slot;
        if slot >= self.slots
            || upload.usage != self.usage
            || upload.image.width() != self.tile
            || upload.image.height() != self.tile
            || self.pages.get(&slot).copied() != upload.install.evicted
        {
            return Err("Virtual atlas upload does not match its slot or format".into());
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let x = (slot as u32 % self.columns) * self.tile;
        let y = (slot as u32 / self.columns) * self.tile;
        unsafe {
            (self.api.bind_texture)(TEXTURE_2D, self.atlas);
            (self.sub_image)(
                TEXTURE_2D,
                0,
                x as i32,
                y as i32,
                self.tile as i32,
                self.tile as i32,
                RGBA,
                UNSIGNED_BYTE,
                upload.image.pixels().as_ptr().cast(),
            );
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("OpenGL virtual page upload error 0x{error:04x}"));
        }
        self.pages.insert(slot, upload.page);
        self.valid_tables.remove(&upload.page.texture);
        if let Some(evicted) = upload.install.evicted {
            self.valid_tables.remove(&evicted.texture);
        }
        Ok(())
    }

    /// Upload a table only when all referenced physical slots have been installed.
    pub fn set_table(&mut self, table: &VirtualPageTable) -> Result<(), String> {
        if !table.info.valid()
            || table.info.tile != self.tile
            || table.width == 0
            || table.height == 0
            || table.width > self.max_side
            || table.height > self.max_side
            || (table.width as usize)
                .checked_mul(table.height as usize)
                .and_then(|n| n.checked_mul(4))
                != Some(table.pixels.len())
        {
            return Err("Invalid virtual atlas page table".into());
        }
        let info = table.info;
        let expected_width = info.width.div_ceil(info.tile);
        let expected_height: u32 = (0..=info.root())
            .map(|m| info.height.div_ceil(info.tile << m))
            .sum();
        if table.width != expected_width || table.height != expected_height {
            return Err("Virtual page table layout mismatch".into());
        }
        let mut row = 0;
        for mip in 0..=info.root() {
            let cols = info.width.div_ceil(info.tile << mip);
            let rows = info.height.div_ceil(info.tile << mip);
            for y in 0..rows {
                for x in 0..cols {
                    let index = ((row + y) as usize * table.width as usize + x as usize) * 4;
                    let pixel = &table.pixels[index..index + 4];
                    if pixel[3] == 0 {
                        continue;
                    }
                    if pixel[3] != 255 || pixel[2] < mip || pixel[2] > info.root() {
                        return Err("Invalid virtual page table entry".into());
                    }
                    let slot = usize::from(u16::from_le_bytes([pixel[0], pixel[1]]));
                    let shift = pixel[2] - mip;
                    let expected = TexturePage {
                        texture: table.texture,
                        mip: pixel[2],
                        x: x >> shift,
                        y: y >> shift,
                    };
                    if self.pages.get(&slot) != Some(&expected) {
                        return Err("Virtual page table references an unavailable GPU slot".into());
                    }
                }
            }
            row += rows;
        }
        self.upload_table(table)
    }

    /// Upload a table produced by the scene registry after all root pages were
    /// installed successfully. The caller owns the matching atlas and registry.
    pub(crate) fn upload_prepared_table(&mut self, table: &VirtualPageTable) -> Result<(), String> {
        self.upload_table(table)
    }

    /// Update a rectangle generated from the matching scene registry. The
    /// table remains unavailable for binding until all rectangles succeed.
    pub(crate) fn upload_table_region(
        &mut self,
        region: &crate::virtual_texture::VirtualPageTableRegion,
        info: crate::VirtualTextureInfo,
    ) -> Result<(), String> {
        let width = info.width.div_ceil(info.tile);
        let height: u32 = (0..=info.root())
            .map(|m| info.height.div_ceil(info.tile << m))
            .sum();
        if info.tile != self.tile
            || region.width == 0
            || region.height == 0
            || region.x.checked_add(region.width).is_none_or(|n| n > width)
            || region
                .y
                .checked_add(region.height)
                .is_none_or(|n| n > height)
            || (region.width as usize)
                .checked_mul(region.height as usize)
                .and_then(|n| n.checked_mul(4))
                != Some(region.pixels.len())
        {
            return Err("Invalid virtual page table region".into());
        }
        let name = *self
            .tables
            .get(&region.texture)
            .ok_or("Missing virtual page table")?;
        self.valid_tables.remove(&region.texture);
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        unsafe {
            (self.api.bind_texture)(TEXTURE_2D, name);
            (self.sub_image)(
                TEXTURE_2D,
                0,
                region.x as i32,
                region.y as i32,
                region.width as i32,
                region.height as i32,
                RGBA,
                UNSIGNED_BYTE,
                region.pixels.as_ptr().cast(),
            );
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("OpenGL page table region error 0x{error:04x}"));
        }
        Ok(())
    }

    pub(crate) fn finish_table_regions(&mut self, texture: u64) {
        self.valid_tables.insert(texture);
    }

    fn upload_table(&mut self, table: &VirtualPageTable) -> Result<(), String> {
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let name = if let Some(&name) = self.tables.get(&table.texture) {
            name
        } else {
            let mut name = 0;
            unsafe {
                (self.api.gen_textures)(1, &mut name);
            }
            if name == 0 {
                return Err("OpenGL failed to create a virtual page table".into());
            }
            unsafe {
                (self.api.bind_texture)(TEXTURE_2D, name);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2600);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2800, 0x2600);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2802, 0x812f);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2803, 0x812f);
            }
            self.tables.insert(table.texture, name);
            name
        };
        self.valid_tables.remove(&table.texture);
        unsafe {
            (self.api.bind_texture)(TEXTURE_2D, name);
            (self.api.tex_image_2d)(
                TEXTURE_2D,
                0,
                RGBA8,
                table.width as i32,
                table.height as i32,
                0,
                RGBA,
                UNSIGNED_BYTE,
                table.pixels.as_ptr().cast(),
            );
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("OpenGL page table upload error 0x{error:04x}"));
        }
        self.valid_tables.insert(table.texture);
        Ok(())
    }

    pub fn bind(&self, texture: u64) -> Result<(), String> {
        self.bind_channel(texture, VirtualMaterialMap::BaseColor)
    }

    fn bind_channel(&self, texture: u64, map: VirtualMaterialMap) -> Result<(), String> {
        self.bind_channel_at(texture, map.index() as u32, 10 + map.index() as u32)
    }

    fn bind_channel_at(
        &self,
        texture: u64,
        atlas_unit: u32,
        table_unit: u32,
    ) -> Result<(), String> {
        let Some(&table) = self
            .tables
            .get(&texture)
            .filter(|_| self.valid_tables.contains(&texture))
        else {
            return Err("Virtual page table is not current".into());
        };
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        unsafe {
            (self.api.active_texture)(0x84c0 + atlas_unit);
            (self.api.bind_texture)(TEXTURE_2D, self.atlas);
            (self.api.active_texture)(0x84c0 + table_unit);
            (self.api.bind_texture)(TEXTURE_2D, table);
            (self.api.active_texture)(0x84c0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("OpenGL virtual atlas binding error 0x{error:04x}"))
        }
    }

    /// Bind a current table only when its atlas has the channel's color space.
    pub fn bind_map(&self, texture: u64, map: VirtualMaterialMap) -> Result<(), String> {
        if self.usage != map.usage() {
            return Err("Virtual atlas usage does not match the material channel".into());
        }
        self.bind_channel(texture, map)
    }

    /// Bind to caller-selected units. The caller validates device unit limits.
    pub fn bind_map_at(
        &self,
        texture: u64,
        map: VirtualMaterialMap,
        atlas_unit: u32,
        table_unit: u32,
    ) -> Result<(), String> {
        if self.usage != map.usage()
            || atlas_unit == table_unit
            || atlas_unit > 31
            || table_unit > 31
        {
            return Err("Invalid virtual atlas binding units or usage".into());
        }
        self.bind_channel_at(texture, atlas_unit, table_unit)
    }

    pub fn remove(&mut self, slot: usize) {
        if let Some(page) = self.pages.remove(&slot) {
            self.valid_tables.remove(&page.texture);
        }
    }
}

impl Drop for GlVirtualAtlas {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_textures)(1, &self.atlas);
            for name in self.tables.values() {
                (self.api.delete_textures)(1, name);
            }
        }
    }
}
