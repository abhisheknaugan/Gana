//! Best effort cache for driver-specific program binaries.
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"GANAGLB1";
const MAX_BYTES: usize = 8 * 1024 * 1024;

pub fn fingerprint(parts: &[&[u8]]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for part in parts {
        for b in (part.len() as u64).to_le_bytes().iter().chain(part.iter()) {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

fn encode(key: u64, format: u32, binary: &[u8]) -> Option<Vec<u8>> {
    if binary.is_empty() || binary.len() > MAX_BYTES {
        return None;
    }
    let mut out = Vec::with_capacity(28 + binary.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&key.to_le_bytes());
    out.extend_from_slice(&format.to_le_bytes());
    out.extend_from_slice(&fingerprint(&[binary]).to_le_bytes());
    out.extend_from_slice(binary);
    Some(out)
}

fn decode(key: u64, bytes: &[u8]) -> Option<(u32, Vec<u8>)> {
    if bytes.len() <= 28 || bytes.len() > MAX_BYTES + 28 || &bytes[..8] != MAGIC {
        return None;
    }
    let stored_key = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let format = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    let checksum = u64::from_le_bytes(bytes[20..28].try_into().ok()?);
    if key != stored_key || fingerprint(&[&bytes[28..]]) != checksum {
        return None;
    }
    Some((format, bytes[28..].to_vec()))
}

pub fn directory() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GANA_SHADER_CACHE") {
        return Some(PathBuf::from(path));
    }
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Gana")
            .join("cache")
            .join("shaders"),
    )
}

pub fn load(dir: &Path, key: u64) -> Option<(u32, Vec<u8>)> {
    let path = dir.join(format!("{key:016x}.bin"));
    if fs::metadata(&path).ok()?.len() > (MAX_BYTES + 28) as u64 {
        return None;
    }
    decode(key, &fs::read(path).ok()?)
}

pub fn store(dir: &Path, key: u64, format: u32, binary: &[u8]) -> bool {
    let Some(bytes) = encode(key, format, binary) else {
        return false;
    };
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let path = dir.join(format!("{key:016x}.bin"));
    let temp = dir.join(format!("{key:016x}.{}.tmp", std::process::id()));
    if fs::write(&temp, bytes).is_err() {
        return false;
    }
    if fs::rename(&temp, &path).is_ok() {
        return true;
    }
    // Windows does not replace an existing file on rename.
    if path.exists() && fs::remove_file(&path).is_ok() && fs::rename(&temp, &path).is_ok() {
        return true;
    }
    let _ = fs::remove_file(temp);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_include_part_boundaries_and_binary_integrity() {
        assert_ne!(fingerprint(&[b"ab", b"c"]), fingerprint(&[b"a", b"bc"]));
        let key = fingerprint(&[b"driver", b"shader"]);
        let mut bytes = encode(key, 42, b"binary").unwrap();
        assert_eq!(decode(key, &bytes), Some((42, b"binary".to_vec())));
        assert!(decode(key + 1, &bytes).is_none());
        *bytes.last_mut().unwrap() ^= 1;
        assert!(decode(key, &bytes).is_none());
        assert!(encode(key, 42, &[]).is_none());
    }

    #[test]
    fn cache_round_trip_and_replace() {
        let dir = std::env::temp_dir().join(format!("gana-shader-test-{}", std::process::id()));
        assert!(store(&dir, 1, 2, b"first"));
        assert!(store(&dir, 1, 3, b"second"));
        assert_eq!(load(&dir, 1), Some((3, b"second".to_vec())));
        let _ = fs::remove_file(dir.join("0000000000000001.bin"));
        let _ = fs::remove_dir(dir);
    }
}
