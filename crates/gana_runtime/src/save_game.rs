use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_BYTES: usize = 16 * 1024 * 1024;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn checksum(data: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & (0_u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

/// Versioned local save slots with corruption detection and atomic replacement.
pub struct SaveStore {
    root: PathBuf,
    version: u32,
}
impl SaveStore {
    pub fn new(root: PathBuf, version: u32) -> Result<Self, String> {
        if version == 0 {
            return Err("Save version must be nonzero".into());
        }
        Ok(Self { root, version })
    }
    fn path(&self, slot: &str) -> Result<PathBuf, String> {
        if slot.is_empty()
            || slot.len() > 64
            || !slot
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("Invalid save slot name".into());
        }
        Ok(self.root.join(format!("{slot}.gana-save")))
    }
    pub fn save(&self, slot: &str, data: &[u8]) -> Result<(), String> {
        let path = self.path(slot)?;
        if data.len() > MAX_BYTES {
            return Err("Save exceeds size limit".into());
        }
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let mut temp = None;
        for _ in 0..16 {
            let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let candidate = self
                .root
                .join(format!(".save-{}-{id}.tmp", std::process::id()));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => {
                    temp = Some((candidate, file));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let (temp, mut file) = temp.ok_or("Could not create temporary save")?;
        let result = (|| -> std::io::Result<()> {
            file.write_all(b"GSAV")?;
            file.write_all(&self.version.to_le_bytes())?;
            file.write_all(&(data.len() as u32).to_le_bytes())?;
            file.write_all(&checksum(data).to_le_bytes())?;
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result.map_err(|e| e.to_string())
    }
    pub fn load(&self, slot: &str) -> Result<(u32, Vec<u8>), String> {
        let path = self.path(slot)?;
        read_save(&path)
    }
    pub fn current_version(&self) -> u32 {
        self.version
    }
}
fn read_save(path: &Path) -> Result<(u32, Vec<u8>), String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 17) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() < 16 || &bytes[..4] != b"GSAV" {
        return Err("Invalid save header".into());
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let crc = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
    if version == 0 || size > MAX_BYTES || bytes.len() != size + 16 || checksum(&bytes[16..]) != crc
    {
        return Err("Corrupt save data".into());
    }
    Ok((version, bytes.split_off(16)))
}

/// Apply explicit, sequential migrations to an older save payload.
pub fn migrate_save(
    mut version: u32,
    target: u32,
    mut data: Vec<u8>,
    mut migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    if version == 0 || version > target || target - version > 1024 || data.len() > MAX_BYTES {
        return Err("Unsupported save version".into());
    }
    while version < target {
        data = migrate(version, &data)?;
        if data.len() > MAX_BYTES {
            return Err("Migrated save exceeds size limit".into());
        }
        version += 1;
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saves_replace_and_detect_corruption() {
        let root = std::env::temp_dir().join(format!(
            "gana-save-test-{}-{}",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let store = SaveStore::new(root.clone(), 2).unwrap();
        store.save("slot1", b"first").unwrap();
        store.save("slot1", b"second").unwrap();
        assert_eq!(store.load("slot1").unwrap(), (2, b"second".to_vec()));
        assert!(store.save("../escape", b"x").is_err());
        let path = store.path("slot1").unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[16] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(store.load("slot1").is_err());
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn migrations_run_in_order() {
        let data = migrate_save(1, 3, vec![], |v, data| {
            let mut out = data.to_vec();
            out.push(v as u8);
            Ok(out)
        })
        .unwrap();
        assert_eq!(data, [1, 2]);
    }
}
