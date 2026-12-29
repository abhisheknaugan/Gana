//! Versioned local saves with validated reads, atomic replacement and explicit recovery.
use std::{
    collections::BTreeSet,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const HEADER_BYTES: usize = 16;
const EXTENDED_HEADER_BYTES: usize = 20;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb88320 & (0_u32.wrapping_sub(crc & 1)));
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

fn checksum(data: &[u8]) -> u32 {
    !checksum_update(!0_u32, data)
}

fn checksum_update(mut crc: u32, data: &[u8]) -> u32 {
    for &byte in data {
        crc = (crc >> 8) ^ CRC_TABLE[((crc ^ u32::from(byte)) & 255) as usize];
    }
    crc
}

fn copy_payload(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<(u64, u32)> {
    let mut buffer = [0; 65536];
    let mut size = 0u64;
    let mut crc = !0_u32;
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        size = size
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::other("Save size overflow"))?;
        crc = checksum_update(crc, &buffer[..count]);
        writer.write_all(&buffer[..count])?;
    }
    Ok((size, !crc))
}

struct PayloadWriter<'a> {
    file: &'a mut File,
    size: u64,
    crc: u32,
}

impl Write for PayloadWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let size = self
            .size
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| io::Error::other("Save size overflow"))?;
        self.file.write_all(bytes)?;
        self.size = size;
        self.crc = checksum_update(self.crc, bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn valid_slot(slot: &str) -> bool {
    if slot.is_empty()
        || slot.len() > 64
        || !slot
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return false;
    }
    // Windows reserves these names even when a file extension is present.
    let upper = slot.to_ascii_uppercase();
    !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'))
}

fn validate_world_identity(line: &str, world_id: u128) -> Result<(), String> {
    let identity = line
        .strip_prefix("world ")
        .ok_or("Invalid world save identity")?;
    if identity.len() != 32 || !identity.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Invalid world save identity".into());
    }
    let stored_id = u128::from_str_radix(identity, 16).map_err(|error| error.to_string())?;
    if stored_id != world_id {
        return Err("Save belongs to a different world".into());
    }
    Ok(())
}

enum ReadError {
    Io(io::Error),
    Invalid,
}
impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Invalid => f.write_str("Corrupt save data"),
        }
    }
}
impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl ReadError {
    fn unavailable_or_corrupt(&self) -> bool {
        matches!(self, Self::Invalid)
            || matches!(self, Self::Io(e) if e.kind() == io::ErrorKind::NotFound)
    }
}

fn read_exact(file: &mut File, bytes: &mut [u8]) -> Result<(), ReadError> {
    file.read_exact(bytes).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            ReadError::Invalid
        } else {
            ReadError::Io(e)
        }
    })
}

fn read_record(path: &Path, collect: bool) -> Result<(u32, usize, Vec<u8>), ReadError> {
    let mut file = File::open(path)?;
    read_record_from(&mut file, collect)
}

fn read_record_from(file: &mut File, collect: bool) -> Result<(u32, usize, Vec<u8>), ReadError> {
    let file_size = file.metadata()?.len();
    let mut header = [0; HEADER_BYTES];
    read_exact(file, &mut header)?;
    let version = u32::from_le_bytes(header[4..8].try_into().unwrap());
    let (size, crc, header_size) = match &header[..4] {
        b"GSAV" => (
            u64::from(u32::from_le_bytes(header[8..12].try_into().unwrap())),
            u32::from_le_bytes(header[12..16].try_into().unwrap()),
            HEADER_BYTES,
        ),
        b"GS64" => {
            let mut tail = [0; 4];
            read_exact(file, &mut tail)?;
            let mut length = [0; 8];
            length[..4].copy_from_slice(&header[8..12]);
            length[4..].copy_from_slice(&header[12..16]);
            (
                u64::from_le_bytes(length),
                u32::from_le_bytes(tail),
                EXTENDED_HEADER_BYTES,
            )
        }
        _ => return Err(ReadError::Invalid),
    };
    if version == 0 || size.checked_add(header_size as u64) != Some(file_size) {
        return Err(ReadError::Invalid);
    }
    let size = usize::try_from(size).map_err(|_| ReadError::Invalid)?;
    let mut data = Vec::new();
    let mut buffer = [0; 65536];
    let mut remaining = size;
    let mut state = !0_u32;
    while remaining != 0 {
        let count = remaining.min(buffer.len());
        read_exact(file, &mut buffer[..count])?;
        state = checksum_update(state, &buffer[..count]);
        if collect {
            data.try_reserve(count)
                .map_err(|e| ReadError::Io(io::Error::other(e)))?;
            data.extend_from_slice(&buffer[..count]);
        }
        remaining -= count;
    }
    let mut trailing = [0];
    if file.read(&mut trailing)? != 0 || !state != crc {
        return Err(ReadError::Invalid);
    }
    Ok((version, size, data))
}

fn read_save(path: &Path) -> Result<(u32, Vec<u8>), ReadError> {
    let (version, _, data) = read_record(path, true)?;
    Ok((version, data))
}

// Protect a newer backup even when the primary was lost or replaced.
// Inspect the bounded header only, so normal saves do not reread the payload.
fn backup_may_be_newer(path: &Path, version: u32) -> Result<bool, ReadError> {
    let mut file = File::open(path)?;
    let mut header = [0; HEADER_BYTES];
    read_exact(&mut file, &mut header)?;
    if &header[..4] != b"GSAV" && &header[..4] != b"GS64" {
        return Err(ReadError::Invalid);
    }
    Ok(u32::from_le_bytes(header[4..8].try_into().unwrap()) > version)
}

fn sync_directory(root: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(root)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        Ok(())
    }
}

// The temporary file shares the destination directory, so rename stays on the
// same filesystem. A failed directory sync can occur after the rename commits.
fn write_atomic(root: &Path, path: &Path, version: u32, data: &[u8]) -> io::Result<()> {
    write_atomic_with(root, path, None, |file| {
        if let Ok(size) = u32::try_from(data.len()) {
            file.write_all(b"GSAV")?;
            file.write_all(&version.to_le_bytes())?;
            file.write_all(&size.to_le_bytes())?;
        } else {
            file.write_all(b"GS64")?;
            file.write_all(&version.to_le_bytes())?;
            file.write_all(&(data.len() as u64).to_le_bytes())?;
        }
        file.write_all(&checksum(data).to_le_bytes())?;
        file.write_all(data)
    })
}

fn copy_atomic(root: &Path, path: &Path, source: &Path, max_version: u32) -> io::Result<()> {
    write_atomic_with(root, path, Some(max_version), |file| {
        io::copy(&mut File::open(source)?, file)?;
        Ok(())
    })
}

fn write_atomic_with(
    root: &Path,
    path: &Path,
    validate_version: Option<u32>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_staged(root, path, validate_version, write, || Ok(()))
}

fn write_atomic_staged(
    root: &Path,
    path: &Path,
    validate_version: Option<u32>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    before_publish: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let mut temporary = None;
    for _ in 0..32 {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let candidate = root.join(format!(".save-{}-{id}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temporary = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let (temp, mut file) = temporary.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Could not create temporary save",
        )
    })?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        if let Some(max_version) = validate_version {
            let (version, _, _) =
                read_record(&temp, false).map_err(|e| io::Error::other(e.to_string()))?;
            if version > max_version {
                return Err(io::Error::other("Refusing to copy a newer save"));
            }
        }
        before_publish()?;
        fs::rename(&temp, path)?;
        sync_directory(root)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// Which copy supplied a successfully loaded save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveSource {
    Primary,
    Backup,
}

/// Backup reads are opt-in and never rewrite the primary file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveRecovery {
    PrimaryOnly,
    AllowBackup,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LoadedSave {
    pub source: SaveSource,
    pub original_version: u32,
    pub version: u32,
    pub data: Vec<u8>,
}

impl LoadedSave {
    /// Split an optional layer envelope from an origin-aware play checkpoint.
    /// Legacy checkpoints pass through unchanged.
    pub fn split_world_layers(mut self) -> Result<(Self, Option<String>), String> {
        let text = std::str::from_utf8(&self.data).map_err(|e| e.to_string())?;
        let Some(mut rest) = text.strip_prefix("gana-layered-play 1\n") else {
            if text.starts_with("gana-layered-play ") {
                return Err("Unsupported layered checkpoint".into());
            }
            return Ok((self, None));
        };
        let layers = session_section(&mut rest, "layers")?.to_owned();
        let play = session_section(&mut rest, "play")?;
        if !rest.is_empty() || !play.starts_with("gana-origin-play 1\n") {
            return Err("Invalid layered checkpoint".into());
        }
        self.data = play.as_bytes().to_vec();
        Ok((self, Some(layers)))
    }
}

/// A decoded world overlay. Applying it to individual cells still validates
/// their source transforms and ownership against the loaded world.
pub struct LoadedWorldChanges {
    pub source: SaveSource,
    pub original_version: u32,
    pub version: u32,
    pub changes: crate::WorldChanges,
}

/// A validated world overlay and restored scene behavior state.
pub struct LoadedGameSession {
    pub source: SaveSource,
    pub original_version: u32,
    pub version: u32,
    pub changes: crate::WorldChanges,
}

pub(crate) fn session_section<'a>(rest: &mut &'a str, label: &str) -> Result<&'a str, String> {
    let (line, tail) = rest.split_once('\n').ok_or("Incomplete game session")?;
    let length: usize = line
        .strip_prefix(label)
        .and_then(|s| s.strip_prefix(' '))
        .ok_or("Invalid game session section")?
        .parse()
        .map_err(|_| "Invalid session length")?;
    if !tail.is_char_boundary(length) {
        return Err("Invalid session length".into());
    }
    let (data, tail) = tail.split_at(length);
    *rest = tail;
    Ok(data)
}

pub(crate) fn checkpoint_line(reader: &mut dyn BufRead) -> Result<String, String> {
    let mut line = String::new();
    reader
        .take(257)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > 256 || !line.ends_with('\n') {
        return Err("Invalid checkpoint header".into());
    }
    Ok(line)
}

pub(crate) fn checkpoint_section<T>(
    reader: &mut dyn BufRead,
    label: &str,
    decode: impl FnOnce(&mut dyn BufRead) -> Result<T, String>,
) -> Result<T, String> {
    let line = checkpoint_line(reader)?;
    let length: u64 = line
        .strip_prefix(label)
        .and_then(|s| s.strip_prefix(' '))
        .and_then(|s| s.strip_suffix('\n'))
        .ok_or("Invalid checkpoint section")?
        .parse()
        .map_err(|_| "Invalid checkpoint length")?;
    let mut section = reader.take(length);
    let result = decode(&mut section)?;
    if section.limit() != 0 {
        return Err("Truncated checkpoint section".into());
    }
    Ok(result)
}

pub(crate) fn read_game_payload(
    reader: &mut dyn BufRead,
    world_id: u128,
    catalog: &gana_core::WorldCellCatalog,
) -> Result<(crate::WorldChanges, Option<String>), String> {
    if world_id == 0 || checkpoint_line(reader)? != "gana-game-session 1\n" {
        return Err("Invalid game session".into());
    }
    validate_world_identity(checkpoint_line(reader)?.trim_end_matches('\n'), world_id)?;
    let changes = checkpoint_section(reader, "world-changes", |section| {
        crate::WorldChanges::decode_reader(section)
    })?;
    let behavior = checkpoint_section(reader, "behavior", |section| {
        let mut text = String::new();
        section
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Ok(text)
    })?;
    if !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
        return Err("Unexpected game session data".into());
    }
    changes.validate_catalog(catalog)?;
    Ok((changes, (!behavior.is_empty()).then_some(behavior)))
}

#[derive(Clone, Copy)]
pub(crate) struct SaveInfo {
    pub source: SaveSource,
    pub original_version: u32,
    pub version: u32,
}

#[derive(Default)]
pub(crate) struct ByteCount(pub u64);

impl Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| io::Error::other("Checkpoint size overflow"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) struct GamePayload<'a> {
    header: String,
    changes: &'a crate::WorldChanges,
    behavior: String,
    changes_size: u64,
}

impl<'a> GamePayload<'a> {
    pub(crate) fn new(
        world_id: u128,
        changes: &'a crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
        behavior: Option<&crate::SceneBehaviorRuntime>,
    ) -> Result<Self, String> {
        if world_id == 0 {
            return Err("World identity must be nonzero".into());
        }
        changes.validate_catalog(catalog)?;
        let mut count = ByteCount::default();
        changes.write_to(&mut count)?;
        let behavior = behavior
            .map(|b| b.encode_checkpoint())
            .transpose()?
            .unwrap_or_default();
        let header = format!(
            "gana-game-session 1\nworld {world_id:032x}\nworld-changes {}\n",
            count.0
        );
        Ok(Self {
            header,
            changes,
            behavior,
            changes_size: count.0,
        })
    }

    pub(crate) fn write_to(&self, writer: &mut (impl Write + ?Sized)) -> io::Result<()> {
        writer.write_all(self.header.as_bytes())?;
        self.changes.write_to(writer).map_err(io::Error::other)?;
        writeln!(writer, "behavior {}", self.behavior.len())?;
        writer.write_all(self.behavior.as_bytes())
    }

    pub(crate) fn len(&self) -> u64 {
        self.header.len() as u64
            + self.changes_size
            + format!("behavior {}\n", self.behavior.len()).len() as u64
            + self.behavior.len() as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveSlotState {
    Missing,
    Corrupt,
    Valid { version: u32, bytes: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveSlotInfo {
    pub slot: String,
    pub primary: SaveSlotState,
    pub backup: SaveSlotState,
}

/// Versioned local save slots. The root must be a trusted local directory.
/// Writers serialize per slot using an OS file lock. Readers see complete
/// replacements. The previous valid primary is retained as a backup.
pub struct SaveStore {
    root: PathBuf,
    version: u32,
}
impl SaveStore {
    /// Check whether a slot name is portable across supported platforms.
    pub fn is_valid_slot(slot: &str) -> bool {
        valid_slot(slot)
    }

    /// Store a layer document and origin-aware play payload in one atomic slot.
    pub fn save_layered_checkpoint(
        &self,
        slot: &str,
        play: &str,
        layers: &crate::WorldChangeLayers,
    ) -> Result<(), String> {
        if !play.starts_with("gana-origin-play 1\n") {
            return Err("Layered checkpoints require an origin play payload".into());
        }
        self.save_layered_checkpoint_with(slot, layers, play.len() as u64, |writer| {
            writer.write_all(play.as_bytes())
        })
    }

    pub(crate) fn save_layered_checkpoint_with(
        &self,
        slot: &str,
        layers: &crate::WorldChangeLayers,
        play_len: u64,
        write_play: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> Result<(), String> {
        let mut count = ByteCount::default();
        layers.write_to(&mut count)?;
        self.save_with_writer(slot, |writer| {
            writeln!(writer, "gana-layered-play 1\nlayers {}", count.0)?;
            layers.write_to(writer).map_err(io::Error::other)?;
            writeln!(writer, "play {play_len}")?;
            write_play(writer)
        })
    }

    /// Decode layer sections directly from a verified slot. The play payload
    /// remains materialized for the session restoration API. Legacy slots use
    /// the supplied migration function before their layers are decoded.
    pub fn load_layered_checkpoint<T>(
        &self,
        slot: &str,
        recovery: SaveRecovery,
        decode_layers: impl FnOnce(&mut dyn BufRead) -> Result<T, String>,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<(LoadedSave, Option<T>), String> {
        fn header(reader: &mut impl BufRead) -> Result<String, String> {
            let mut line = String::new();
            (&mut *reader)
                .take(129)
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            if line.len() > 128 || !line.ends_with('\n') {
                return Err("Invalid layered checkpoint header".into());
            }
            Ok(line)
        }
        fn length(line: &str, label: &str) -> Result<u64, String> {
            line.strip_prefix(label)
                .and_then(|s| s.strip_suffix('\n'))
                .ok_or("Invalid layered checkpoint section")?
                .parse()
                .map_err(|_| "Invalid layered checkpoint length".into())
        }
        {
            let _lock = self.lock(slot)?;
            let (source, mut file, version, size) = self.validated_record(slot, recovery)?;
            if version == self.version {
                Self::payload_header(&mut file).map_err(|e| e.to_string())?;
                let mut reader = io::BufReader::new(file.take(size as u64));
                let mut first = Vec::new();
                (&mut reader)
                    .take(128)
                    .read_until(b'\n', &mut first)
                    .map_err(|e| e.to_string())?;
                let (data, layers) = if first == b"gana-layered-play 1\n" {
                    let layer_len = length(&header(&mut reader)?, "layers ")?;
                    let mut section = (&mut reader).take(layer_len);
                    let layers = decode_layers(&mut section)?;
                    if section.limit() != 0 {
                        return Err("Truncated layered checkpoint section".into());
                    }
                    let play_len = length(&header(&mut reader)?, "play ")?;
                    let mut data = Vec::new();
                    let copied = (&mut reader)
                        .take(play_len)
                        .read_to_end(&mut data)
                        .map_err(|e| e.to_string())?;
                    if copied as u64 != play_len {
                        return Err("Truncated layered checkpoint play payload".into());
                    }
                    (data, Some(layers))
                } else {
                    if first.starts_with(b"gana-layered-play ") {
                        return Err("Unsupported layered checkpoint".into());
                    }
                    let mut data = first;
                    reader.read_to_end(&mut data).map_err(|e| e.to_string())?;
                    (data, None)
                };
                if !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
                    return Err("Unexpected layered checkpoint data".into());
                }
                return Ok((
                    LoadedSave {
                        source,
                        original_version: version,
                        version,
                        data,
                    },
                    layers,
                ));
            }
        }
        let (loaded, document) = self
            .load_migrated(slot, recovery, migrate)?
            .split_world_layers()?;
        let layers = document
            .map(|text| decode_layers(&mut text.as_bytes()))
            .transpose()?;
        Ok((loaded, layers))
    }
    pub fn new(root: PathBuf, version: u32) -> Result<Self, String> {
        if version == 0 {
            return Err("Save version must be nonzero".into());
        }
        Ok(Self { root, version })
    }
    fn path(&self, slot: &str) -> Result<PathBuf, String> {
        if !valid_slot(slot) {
            return Err("Invalid save slot name".into());
        }
        Ok(self.root.join(format!("{slot}.gana-save")))
    }
    fn backup_path(&self, slot: &str) -> PathBuf {
        self.root.join(format!("{slot}.gana-save.bak"))
    }
    fn lock(&self, slot: &str) -> Result<File, String> {
        self.path(slot)?;
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(format!(".{slot}.gana-lock")))
            .map_err(|e| e.to_string())?;
        file.lock().map_err(|e| e.to_string())?;
        Ok(file)
    }

    fn prepare_backup(&self, slot: &str, path: &Path) -> Result<(), String> {
        match backup_may_be_newer(&self.backup_path(slot), self.version) {
            Ok(true) => return Err("Refusing to overwrite a newer save backup".into()),
            Ok(false) => {}
            Err(error) if error.unavailable_or_corrupt() => {}
            Err(error) => return Err(error.to_string()),
        }
        match read_record(path, false) {
            Ok((version, _, _)) if version > self.version => {
                return Err("Refusing to overwrite a newer save version".into())
            }
            Ok(_) => copy_atomic(&self.root, &self.backup_path(slot), path, self.version)
                .map_err(|e| format!("Could not preserve save backup: {e}"))?,
            Err(error) if error.unavailable_or_corrupt() => {}
            Err(error) => return Err(error.to_string()),
        }
        Ok(())
    }

    /// Commit a new primary after preserving the previous valid primary.
    /// A corrupt primary never replaces an existing backup.
    pub fn save(&self, slot: &str, data: &[u8]) -> Result<(), String> {
        let path = self.path(slot)?;
        let _lock = self.lock(slot)?;
        self.prepare_backup(slot, &path)?;
        write_atomic(&self.root, &path, self.version, data).map_err(|e| e.to_string())
    }

    /// Stream a payload into an atomic slot without retaining it in memory.
    /// The previous backup is untouched if reading or staging the payload fails.
    pub fn save_from_reader(&self, slot: &str, reader: &mut impl Read) -> Result<(), String> {
        self.save_with_writer(slot, |writer| io::copy(reader, writer).map(|_| ()))
    }

    /// Generate a payload directly into a staged slot. The producer may fail
    /// without replacing either the primary or its backup.
    pub fn save_with_writer(
        &self,
        slot: &str,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> Result<(), String> {
        let path = self.path(slot)?;
        let _lock = self.lock(slot)?;
        write_atomic_staged(
            &self.root,
            &path,
            None,
            |file| {
                file.write_all(b"GS64")?;
                file.write_all(&self.version.to_le_bytes())?;
                file.write_all(&[0; 12])?;
                let mut payload = PayloadWriter {
                    file,
                    size: 0,
                    crc: !0,
                };
                {
                    let mut buffered = io::BufWriter::with_capacity(65536, &mut payload);
                    write(&mut buffered)?;
                    buffered.flush()?;
                }
                let (size, crc) = (payload.size, !payload.crc);
                file.seek(SeekFrom::Start(8))?;
                file.write_all(&size.to_le_bytes())?;
                file.write_all(&crc.to_le_bytes())?;
                Ok(())
            },
            || self.prepare_backup(slot, &path).map_err(io::Error::other),
        )
        .map_err(|error| error.to_string())
    }

    pub fn load(&self, slot: &str) -> Result<(u32, Vec<u8>), String> {
        read_save(&self.path(slot)?).map_err(|e| e.to_string())
    }

    fn validated_record(
        &self,
        slot: &str,
        recovery: SaveRecovery,
    ) -> Result<(SaveSource, File, u32, usize), String> {
        let path = self.path(slot)?;
        let open = |path: &Path| -> Result<(File, u32, usize), ReadError> {
            let mut file = File::open(path)?;
            let (version, size, _) = read_record_from(&mut file, false)?;
            Ok((file, version, size))
        };
        let (source, (file, version, size)) = match open(&path) {
            Ok(record) => (SaveSource::Primary, record),
            Err(error)
                if recovery == SaveRecovery::AllowBackup && error.unavailable_or_corrupt() =>
            {
                let record = open(&self.backup_path(slot))
                    .map_err(|backup| format!("Primary: {error}; backup: {backup}"))?;
                (SaveSource::Backup, record)
            }
            Err(error) => return Err(error.to_string()),
        };
        Ok((source, file, version, size))
    }

    /// Decode a verified slot through a bounded reader. Older versions are
    /// migrated in memory before decoding. The decoder must consume the payload.
    pub(crate) fn read_verified<T>(
        &self,
        slot: &str,
        recovery: SaveRecovery,
        decode: impl FnOnce(&mut dyn BufRead, SaveInfo) -> Result<T, String>,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<T, String> {
        {
            let _lock = self.lock(slot)?;
            let (source, mut file, version, size) = self.validated_record(slot, recovery)?;
            if version == self.version {
                Self::payload_header(&mut file).map_err(|e| e.to_string())?;
                let mut reader = io::BufReader::new(file.take(size as u64));
                let result = decode(
                    &mut reader,
                    SaveInfo {
                        source,
                        original_version: version,
                        version,
                    },
                )?;
                if !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
                    return Err("Unread checkpoint data".into());
                }
                return Ok(result);
            }
        }
        let loaded = self.load_migrated(slot, recovery, migrate)?;
        let info = SaveInfo {
            source: loaded.source,
            original_version: loaded.original_version,
            version: loaded.version,
        };
        let mut reader = io::Cursor::new(loaded.data);
        let result = decode(&mut reader, info)?;
        if !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
            return Err("Unread checkpoint data".into());
        }
        Ok(result)
    }

    fn payload_header(file: &mut File) -> io::Result<(usize, u32)> {
        file.seek(SeekFrom::Start(0))?;
        let mut magic = [0; 4];
        file.read_exact(&mut magic)?;
        let header_size = match &magic {
            b"GSAV" => HEADER_BYTES,
            b"GS64" => EXTENDED_HEADER_BYTES,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid save header",
                ))
            }
        };
        file.seek(SeekFrom::Start((header_size - 4) as u64))?;
        let mut crc = [0; 4];
        file.read_exact(&mut crc)?;
        Ok((header_size, u32::from_le_bytes(crc)))
    }

    /// Validate a slot before streaming its payload to the writer. Backup
    /// recovery is attempted only for missing or corrupt primary records.
    /// Writer errors can leave partial output and never trigger recovery.
    pub fn load_to_writer(
        &self,
        slot: &str,
        recovery: SaveRecovery,
        writer: &mut impl Write,
    ) -> Result<(SaveSource, u32, u64), String> {
        let _lock = self.lock(slot)?;
        let (source, mut file, version, size) = self.validated_record(slot, recovery)?;
        let copy = (|| -> io::Result<u64> {
            let (_, crc) = Self::payload_header(&mut file)?;
            let (copied, actual) = copy_payload(&mut (&mut file).take(size as u64), writer)?;
            if copied != size as u64 || actual != crc {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Save changed while reading",
                ));
            }
            Ok(copied)
        })()
        .map_err(|error| error.to_string())?;
        Ok((source, version, copy))
    }

    /// Try the backup only for a missing or corrupt primary. Permission and
    /// other filesystem errors are reported to the caller.
    pub fn load_with_recovery(
        &self,
        slot: &str,
        recovery: SaveRecovery,
    ) -> Result<LoadedSave, String> {
        let path = self.path(slot)?;
        let (source, (version, data)) = match read_save(&path) {
            Ok(record) => (SaveSource::Primary, record),
            Err(error)
                if recovery == SaveRecovery::AllowBackup && error.unavailable_or_corrupt() =>
            {
                let record = read_save(&self.backup_path(slot))
                    .map_err(|backup| format!("Primary: {error}; backup: {backup}"))?;
                (SaveSource::Backup, record)
            }
            Err(error) => return Err(error.to_string()),
        };
        Ok(LoadedSave {
            source,
            original_version: version,
            version,
            data,
        })
    }

    /// Load and migrate in memory. Neither copy is rewritten by a migration.
    pub fn load_migrated(
        &self,
        slot: &str,
        recovery: SaveRecovery,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<LoadedSave, String> {
        let mut loaded = self.load_with_recovery(slot, recovery)?;
        loaded.data = migrate_save(loaded.version, self.version, loaded.data, migrate)?;
        loaded.version = self.version;
        Ok(loaded)
    }

    /// Save the persistent world overlay after checking its cell references.
    pub fn save_world_changes(
        &self,
        slot: &str,
        world_id: u128,
        changes: &crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<(), String> {
        if world_id == 0 {
            return Err("World identity must be nonzero".into());
        }
        changes.validate_catalog(catalog)?;
        self.save_with_writer(slot, |writer| {
            writeln!(writer, "gana-world-save 1\nworld {world_id:032x}")?;
            changes.write_to(writer).map_err(io::Error::other)
        })
    }

    /// Decode a migrated overlay and validate its catalog before returning it.
    /// This does not mutate the world or rewrite either save copy.
    pub fn load_world_changes(
        &self,
        slot: &str,
        world_id: u128,
        recovery: SaveRecovery,
        catalog: &gana_core::WorldCellCatalog,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<LoadedWorldChanges, String> {
        if world_id == 0 {
            return Err("World identity must be nonzero".into());
        }
        {
            let _lock = self.lock(slot)?;
            let (source, mut file, version, size) = self.validated_record(slot, recovery)?;
            if version == self.version {
                Self::payload_header(&mut file).map_err(|error| error.to_string())?;
                let mut reader = io::BufReader::new(file.take(size as u64));
                let mut line = String::new();
                (&mut reader)
                    .take(128)
                    .read_line(&mut line)
                    .map_err(|error| error.to_string())?;
                if line != "gana-world-save 1\n" {
                    return Err("Invalid world save envelope".into());
                }
                line.clear();
                (&mut reader)
                    .take(128)
                    .read_line(&mut line)
                    .map_err(|error| error.to_string())?;
                validate_world_identity(line.trim_end_matches('\n'), world_id)?;
                let changes = crate::WorldChanges::decode_reader(reader)?;
                changes.validate_catalog(catalog)?;
                return Ok(LoadedWorldChanges {
                    source,
                    original_version: version,
                    version,
                    changes,
                });
            }
        }
        let loaded = self.load_migrated(slot, recovery, migrate)?;
        let text = std::str::from_utf8(&loaded.data).map_err(|e| e.to_string())?;
        let body = text
            .strip_prefix("gana-world-save 1\nworld ")
            .ok_or("Invalid world save envelope")?;
        let (identity, overlay) = body.split_once('\n').ok_or("Invalid world save identity")?;
        validate_world_identity(&format!("world {identity}"), world_id)?;
        let changes = crate::WorldChanges::decode(overlay)?;
        changes.validate_catalog(catalog)?;
        Ok(LoadedWorldChanges {
            source: loaded.source,
            original_version: loaded.original_version,
            version: loaded.version,
            changes,
        })
    }

    /// Save world changes and scene behavior progress as one atomic slot.
    pub fn save_game_session(
        &self,
        slot: &str,
        world_id: u128,
        changes: &crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
        behavior: &crate::SceneBehaviorRuntime,
    ) -> Result<(), String> {
        let payload = GamePayload::new(world_id, changes, catalog, Some(behavior))?;
        self.save_with_writer(slot, |writer| payload.write_to(writer))
    }

    /// Validate the world and restore behavior atomically. The caller applies
    /// returned changes to cells and restores other gameplay systems separately.
    pub fn load_game_session(
        &self,
        slot: &str,
        world_id: u128,
        recovery: SaveRecovery,
        catalog: &gana_core::WorldCellCatalog,
        behavior: &mut crate::SceneBehaviorRuntime,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<LoadedGameSession, String> {
        if world_id == 0 {
            return Err("World identity must be nonzero".into());
        }
        let (info, changes, checkpoint) = self.read_verified(
            slot,
            recovery,
            |reader, info| {
                let (changes, checkpoint) = read_game_payload(reader, world_id, catalog)?;
                Ok((info, changes, checkpoint))
            },
            migrate,
        )?;
        let checkpoint = checkpoint.ok_or("Game session has no behavior checkpoint")?;
        behavior.restore_checkpoint(&checkpoint)?;
        Ok(LoadedGameSession {
            source: info.source,
            original_version: info.original_version,
            version: info.version,
            changes,
        })
    }

    /// Restore a verified backup only if the primary is missing or corrupt.
    pub fn restore_backup(&self, slot: &str) -> Result<(), String> {
        let path = self.path(slot)?;
        let _lock = self.lock(slot)?;
        match read_record(&path, false) {
            Ok(_) => return Err("Primary save is valid; restoration refused".into()),
            Err(error) if error.unavailable_or_corrupt() => {}
            Err(error) => return Err(error.to_string()),
        }
        let backup = self.backup_path(slot);
        read_record(&backup, false).map_err(|e| e.to_string())?;
        copy_atomic(&self.root, &path, &backup, u32::MAX).map_err(|e| e.to_string())
    }

    /// List validated slots and backups, including corrupt entries for recovery UI.
    /// Payload checksums are verified in chunks without loading full saves.
    pub fn list_slots(&self) -> Result<Vec<SaveSlotInfo>, String> {
        self.list_slots_with_limit(u64::MAX)
    }

    /// Limit the total file bytes read while verifying the slot catalog.
    pub fn list_slots_with_limit(&self, max_bytes: u64) -> Result<Vec<SaveSlotInfo>, String> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.to_string()),
        };
        let mut slots = BTreeSet::new();
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let slot = name
                .strip_suffix(".gana-save.bak")
                .or_else(|| name.strip_suffix(".gana-save"));
            if let Some(slot) = slot.filter(|slot| valid_slot(slot)) {
                slots.insert(slot.to_owned());
            }
        }
        let mut remaining = max_bytes;
        let mut inspect = |path: &Path| -> Result<SaveSlotState, String> {
            let size = match fs::metadata(path) {
                Ok(metadata) => metadata.len(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(SaveSlotState::Missing),
                Err(e) => return Err(e.to_string()),
            };
            remaining = remaining
                .checked_sub(size)
                .ok_or("Save catalog verification byte limit exceeded")?;
            match read_record(path, false) {
                Ok((version, bytes, _)) => Ok(SaveSlotState::Valid { version, bytes }),
                Err(ReadError::Invalid) => Ok(SaveSlotState::Corrupt),
                Err(ReadError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
                    Ok(SaveSlotState::Missing)
                }
                Err(error) => Err(error.to_string()),
            }
        };
        slots
            .into_iter()
            .map(|slot| {
                Ok(SaveSlotInfo {
                    primary: inspect(&self.path(&slot)?)?,
                    backup: inspect(&self.backup_path(&slot))?,
                    slot,
                })
            })
            .collect()
    }

    pub fn current_version(&self) -> u32 {
        self.version
    }
}

/// Apply explicit, sequential migrations to an older save payload.
pub fn migrate_save(
    mut version: u32,
    target: u32,
    mut data: Vec<u8>,
    mut migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    if version == 0 || version > target || target - version > 1024 {
        return Err("Unsupported save version".into());
    }
    while version < target {
        data = migrate(version, &data)?;
        version += 1;
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitwise_checksum(data: &[u8]) -> u32 {
        let mut crc = !0_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & (0_u32.wrapping_sub(crc & 1)));
            }
        }
        !crc
    }

    #[test]
    fn table_checksum_matches_reference() {
        let data: Vec<_> = (0..65536).map(|i| (i * 31 + i / 11) as u8).collect();
        assert_eq!(checksum(&data), bitwise_checksum(&data));
        assert_eq!(checksum(&[]), 0);
    }

    #[test]
    fn streamed_slots_preserve_backups_on_producer_failure_and_recover() {
        struct FailingReader(bool);
        impl Read for FailingReader {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                if self.0 {
                    return Err(io::Error::other("producer failed"));
                }
                self.0 = true;
                bytes[0] = 42;
                Ok(1)
            }
        }
        struct FailingWriter;
        impl Write for FailingWriter {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("output failed"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (root, store) = store(3);
        store.save("slot", b"first").unwrap();
        store.save_from_reader("slot", &mut &b"second"[..]).unwrap();
        assert!(store
            .save_from_reader("slot", &mut FailingReader(false))
            .is_err());
        assert!(store
            .save_with_writer("slot", |writer| {
                writer.write_all(b"partial")?;
                Err(io::Error::other("producer failed"))
            })
            .is_err());
        assert_eq!(store.load("slot").unwrap().1, b"second");
        let mut output = Vec::new();
        assert_eq!(
            store
                .load_to_writer("slot", SaveRecovery::PrimaryOnly, &mut output)
                .unwrap(),
            (SaveSource::Primary, 3, 6)
        );
        assert_eq!(output, b"second");
        assert!(store
            .load_to_writer("slot", SaveRecovery::AllowBackup, &mut FailingWriter)
            .is_err());
        fs::write(store.path("slot").unwrap(), b"corrupt").unwrap();
        output.clear();
        assert_eq!(
            store
                .load_to_writer("slot", SaveRecovery::AllowBackup, &mut output)
                .unwrap(),
            (SaveSource::Backup, 3, 5)
        );
        assert_eq!(output, b"first");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "synthetic checksum benchmark, run in release mode"]
    fn save_checksum_benchmark() {
        use std::{hint::black_box, time::Instant};
        let data: Vec<_> = (0..4 * 1024 * 1024)
            .map(|i| (i * 31 + i / 11) as u8)
            .collect();
        for (name, hash) in [
            ("bitwise", bitwise_checksum as fn(&[u8]) -> u32),
            ("table", checksum as fn(&[u8]) -> u32),
        ] {
            let start = Instant::now();
            for _ in 0..8 {
                black_box(hash(black_box(&data)));
            }
            println!("{name}: 32 MiB in {:?}", start.elapsed());
        }
    }

    fn store(version: u32) -> (PathBuf, SaveStore) {
        let root = std::env::temp_dir().join(format!(
            "gana-save-test-{}-{}",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let store = SaveStore::new(root.clone(), version).unwrap();
        (root, store)
    }

    #[test]
    fn saves_replace_and_detect_corruption() {
        let (root, store) = store(2);
        store.save("slot1", b"first").unwrap();
        store.save("slot1", b"second").unwrap();
        assert_eq!(store.load("slot1").unwrap(), (2, b"second".to_vec()));
        assert!(store.save("../escape", b"x").is_err());
        let path = store.path("slot1").unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[16] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(store.load("slot1").is_err());
        let recovered = store
            .load_with_recovery("slot1", SaveRecovery::AllowBackup)
            .unwrap();
        assert_eq!(recovered.source, SaveSource::Backup);
        assert_eq!(recovered.data, b"first");
        assert!(store.load("slot1").is_err());
        store.restore_backup("slot1").unwrap();
        assert_eq!(store.load("slot1").unwrap().1, b"first");
        assert!(store.restore_backup("slot1").is_err());
        fs::remove_dir_all(root).unwrap();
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

    #[test]
    fn reads_reject_invalid_lengths_and_trailing_bytes() {
        assert_eq!(checksum(b"123456789"), 0xcbf43926);
        let (root, store) = store(1);
        store.save("slot", b"abc").unwrap();
        let path = store.path("slot").unwrap();
        let bytes = fs::read(&path).unwrap();
        for broken in [
            bytes[..8].to_vec(),
            {
                let mut b = bytes.clone();
                b[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
                b
            },
            {
                let mut b = bytes.clone();
                b.push(0);
                b
            },
            {
                let mut b = bytes.clone();
                b[4..8].fill(0);
                b
            },
        ] {
            fs::write(&path, broken).unwrap();
            assert!(store.load("slot").is_err());
        }
        assert!(store.save("CON", b"x").is_err());
        assert!(store.save("lpt1", b"x").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn large_save_round_trips_and_catalog_verifies_without_payload_residency() {
        let (root, store) = store(1);
        let data: Vec<_> = (0..16 * 1024 * 1024 + 1).map(|i| (i % 251) as u8).collect();
        store.save("large", &data).unwrap();
        assert_eq!(store.load("large").unwrap().1, data);
        let slots = store.list_slots().unwrap();
        assert_eq!(
            slots[0].primary,
            SaveSlotState::Valid {
                version: 1,
                bytes: data.len()
            }
        );
        assert!(store.list_slots_with_limit(1024).is_err());
        store.save("large", b"next").unwrap();
        let recovered = read_save(&store.backup_path("large")).ok().unwrap();
        assert_eq!(recovered.1, data);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn extended_save_headers_are_validated_and_recoverable() {
        let (root, store) = store(3);
        fs::create_dir_all(&root).unwrap();
        let path = store.path("extended").unwrap();
        let payload = b"extended payload";
        let mut record = Vec::new();
        record.extend_from_slice(b"GS64");
        record.extend_from_slice(&3_u32.to_le_bytes());
        record.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        record.extend_from_slice(&checksum(payload).to_le_bytes());
        record.extend_from_slice(payload);
        fs::write(&path, &record).unwrap();
        assert_eq!(store.load("extended").unwrap(), (3, payload.to_vec()));
        store.save("extended", b"replacement").unwrap();
        assert_eq!(
            read_save(&store.backup_path("extended")).ok().unwrap().1,
            payload
        );
        record[12..16].fill(255);
        fs::write(&path, record).unwrap();
        assert!(store.load("extended").is_err());
        assert_eq!(
            store
                .load_with_recovery("extended", SaveRecovery::AllowBackup)
                .unwrap()
                .data,
            payload
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn corrupt_primary_preserves_backup_and_catalog_reports_both() {
        let (root, store) = store(1);
        assert!(store.list_slots().unwrap().is_empty());
        store.save("alpha", b"one").unwrap();
        store.save("alpha", b"two").unwrap();
        fs::write(store.path("alpha").unwrap(), b"bad").unwrap();
        assert_eq!(
            store.list_slots().unwrap(),
            vec![SaveSlotInfo {
                slot: "alpha".into(),
                primary: SaveSlotState::Corrupt,
                backup: SaveSlotState::Valid {
                    version: 1,
                    bytes: 3
                },
            }]
        );
        assert!(store.list_slots_with_limit(1).is_err());
        assert_eq!(store.list_slots_with_limit(35).unwrap().len(), 1);
        store.save("alpha", b"three").unwrap();
        fs::remove_file(store.path("alpha").unwrap()).unwrap();
        let recovered = store
            .load_with_recovery("alpha", SaveRecovery::AllowBackup)
            .unwrap();
        assert_eq!(recovered.data, b"one");
        assert!(store
            .load_with_recovery("alpha", SaveRecovery::PrimaryOnly)
            .is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migrated_load_is_read_only_and_rejects_future_versions() {
        let (root, old) = store(1);
        old.save("slot", b"a").unwrap();
        let current = SaveStore::new(root.clone(), 3).unwrap();
        let loaded = current
            .load_migrated("slot", SaveRecovery::PrimaryOnly, |v, data| {
                let mut out = data.to_vec();
                out.push(b'0' + v as u8);
                Ok(out)
            })
            .unwrap();
        assert_eq!(
            loaded,
            LoadedSave {
                source: SaveSource::Primary,
                original_version: 1,
                version: 3,
                data: b"a12".to_vec()
            }
        );
        assert_eq!(old.load("slot").unwrap(), (1, b"a".to_vec()));
        current.save("slot", b"new").unwrap();
        assert!(old.save("slot", b"older").is_err());
        assert_eq!(current.load("slot").unwrap().1, b"new");
        assert!(old
            .load_migrated("slot", SaveRecovery::AllowBackup, |_, _| Ok(vec![]))
            .is_err());
        assert!(current
            .load_migrated("slot", SaveRecovery::PrimaryOnly, |_, _| Err(
                "failed".into()
            ))
            .is_ok());
        assert!(migrate_save(1, 2, vec![], |_, _| Err("failed".into())).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn older_store_preserves_newer_backup_when_primary_is_corrupt() {
        let (root, old) = store(1);
        let newer = SaveStore::new(root.clone(), 2).unwrap();
        newer.save("slot", b"first").unwrap();
        newer.save("slot", b"second").unwrap();
        fs::write(newer.path("slot").unwrap(), b"broken").unwrap();
        assert!(old.save("slot", b"old").is_err());
        assert_eq!(
            newer
                .load_with_recovery("slot", SaveRecovery::AllowBackup)
                .unwrap()
                .data,
            b"first"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_writers_leave_valid_primary_and_backup() {
        let (root, store) = store(1);
        store.save("slot", b"initial").unwrap();
        std::thread::scope(|scope| {
            for i in 0..8 {
                let store = &store;
                scope.spawn(move || {
                    store.save("slot", &[i; 64]).unwrap();
                });
            }
        });
        let primary = store.load("slot").unwrap().1;
        let backup = read_save(&store.backup_path("slot")).ok().unwrap().1;
        assert_eq!(primary.len(), 64);
        assert_eq!(backup.len(), 64);
        assert_ne!(primary, backup);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn game_session_recovers_world_and_resumes_behavior_without_partial_restore() {
        use crate::{
            BehaviorDocument, BehaviorMachineDocument, BehaviorNode, BehaviorStatus,
            EntityBehaviorContext, MachineDocumentState, SceneBehaviorDocument,
            SceneBehaviorRuntime, SimulationLodConfig, TimedBehaviorActions,
        };
        use gana_core::{Scene, SceneObject, Transform, WorldSceneCells};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Actor".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let mut document = SceneBehaviorDocument::default();
        document
            .set(
                1,
                BehaviorMachineDocument::new(
                    vec![MachineDocumentState {
                        name: "idle".into(),
                        behavior: BehaviorDocument::new(vec![BehaviorNode::Action("wait".into())])
                            .unwrap(),
                    }],
                    vec![],
                    0,
                )
                .unwrap(),
            )
            .unwrap();
        let mut runtime =
            SceneBehaviorRuntime::new(&document, &scene, SimulationLodConfig::default(), 0.25, 16)
                .unwrap();
        let mut timed = TimedBehaviorActions::default();
        timed.set_duration("wait", 1.).unwrap();
        runtime.set_timed_actions(Some(timed));
        for _ in 0..3 {
            runtime.tick(&scene, [0., 0.], None).unwrap();
        }
        let mut changes = crate::WorldChanges::default();
        changes
            .set_transform(
                &catalog,
                gana_core::CellCoord { x: 0, z: 0 },
                &scene,
                1,
                Transform {
                    position: [0., 2., 0.],
                    ..Default::default()
                },
            )
            .unwrap();
        let (root, store) = store(1);
        store
            .save_game_session("session", 42, &changes, &catalog, &runtime)
            .unwrap();
        store
            .save_game_session("session", 42, &changes, &catalog, &runtime)
            .unwrap();
        fs::write(store.path("session").unwrap(), b"corrupt").unwrap();
        runtime.tick(&scene, [0., 0.], None).unwrap();
        let before = runtime.encode_checkpoint().unwrap();
        assert!(store
            .load_game_session(
                "session",
                43,
                SaveRecovery::AllowBackup,
                &catalog,
                &mut runtime,
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        assert_eq!(runtime.encode_checkpoint().unwrap(), before);
        let loaded = store
            .load_game_session(
                "session",
                42,
                SaveRecovery::AllowBackup,
                &catalog,
                &mut runtime,
                |_, b| Ok(b.to_vec()),
            )
            .unwrap();
        assert_eq!(loaded.source, SaveSource::Backup);
        assert!(loaded.changes == changes);
        runtime.tick(&scene, [0., 0.], None).unwrap();
        assert_eq!(
            runtime.mailbox_mut().action(1, "wait", 0.),
            BehaviorStatus::Success
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn world_overlay_round_trip_recovers_and_validates_catalog() {
        use gana_core::{CellCoord, Scene, SceneObject, Transform, WorldSceneCells};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Object".into(),
                transform: Transform {
                    position: [2., 0., 2.],
                    ..Default::default()
                },
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let cell = CellCoord { x: 0, z: 0 };
        let mut changes = crate::WorldChanges::default();
        changes
            .set_transform(
                &catalog,
                cell,
                &scene,
                1,
                Transform {
                    position: [2., 3., 2.],
                    ..Default::default()
                },
            )
            .unwrap();
        let (root, old) = store(1);
        old.save_world_changes("world", 42, &changes, &catalog)
            .unwrap();
        let current = SaveStore::new(root.clone(), 2).unwrap();
        current
            .save_world_changes("world", 42, &changes, &catalog)
            .unwrap();
        fs::write(current.path("world").unwrap(), b"corrupt").unwrap();
        let loaded = current
            .load_world_changes(
                "world",
                42,
                SaveRecovery::AllowBackup,
                &catalog,
                |_, bytes| Ok(bytes.to_vec()),
            )
            .unwrap();
        assert_eq!(
            (loaded.source, loaded.original_version, loaded.version),
            (SaveSource::Backup, 1, 2)
        );
        assert!(loaded.changes == changes);
        let empty = WorldSceneCells::split(&Scene::default(), 10.)
            .unwrap()
            .catalog()
            .unwrap();
        assert!(current
            .load_world_changes(
                "world",
                42,
                SaveRecovery::AllowBackup,
                &empty,
                |_, bytes| Ok(bytes.to_vec())
            )
            .is_err());
        assert!(current
            .load_world_changes(
                "world",
                43,
                SaveRecovery::AllowBackup,
                &catalog,
                |_, bytes| { Ok(bytes.to_vec()) }
            )
            .is_err());
        assert!(current
            .save_world_changes("world", 0, &changes, &catalog)
            .is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
