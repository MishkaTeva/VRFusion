//! Offline profile catalog. Caller supplies a trusted, stable application-private
//! directory and serializes selection changes with the final commit guard.
//! No global settings, live devices, defaults, or automatic migration.
use crate::profile_identity::{
    self as identity, DecisionCategory, IdentityPair, PreviewToken, ProfileCandidate,
};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub(crate) const NAME: &str = "vrfusion_profiles.bin";
const LOCK: &str = "vrfusion_profiles.lock";
const STAGE: &str = "vrfusion_profiles.new";
const VERSION: u32 = 1;
const LIMIT: usize = 8;
// Magic + version + generation + count + 8 maximal entries + CRC32.
const MAX: usize = 4 + 4 + 8 + 1 + LIMIT * (36 + 1 + 32 + 16 + 1 + 16) + 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Invalid,
    Unsupported,
    Missing,
    Conflict,
    Full,
    Exhausted,
    Stale,
    Busy,
    Io,
}
type Result<T> = std::result::Result<T, Error>;
impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Pair(String, String);
impl Pair {
    pub(crate) fn new(install: &str, slug: &str) -> Result<Self> {
        let valid = install.len() == 36
            && install.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                14 => b == b'4',
                19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
                _ => matches!(b,b'0'..=b'9'|b'a'..=b'f'),
            });
        if !valid
            || !(1..=32).contains(&slug.len())
            || !slug
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(Error::Invalid);
        }
        Ok(Self(install.into(), slug.into()))
    }
    /// Local display name only; never expose or format the installation UUID.
    pub(crate) fn profile_slug(&self) -> &str {
        &self.1
    }
    fn id(&self) -> IdentityPair<'_> {
        IdentityPair {
            install_id: &self.0,
            profile_id: &self.1,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Selection {
    pair: Pair,
    epoch: u64,
}
impl Selection {
    pub(crate) fn new(pair: Pair, epoch: u64) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Stale);
        }
        Ok(Self { pair, epoch })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Optics {
    pub ipd_mm_x10: i16,
    pub neck_cm_x10: i16,
    pub scale_x100: i16,
    pub y: i16,
    pub divider: i16,
    pub ipd_shift: i16,
    pub hud_x100: i16,
    pub flip: bool,
    pub roll: bool,
}
impl Optics {
    fn fields(self) -> [i16; 7] {
        [
            self.ipd_mm_x10,
            self.neck_cm_x10,
            self.scale_x100,
            self.y,
            self.divider,
            self.ipd_shift,
            self.hud_x100,
        ]
    }
    pub(crate) fn checked(self) -> Result<Self> {
        let bounds = [
            500..=800,
            0..=150,
            50..=150,
            -400..=400,
            0..=200,
            -100..=100,
            50..=160,
        ];
        if !bounds
            .into_iter()
            .zip(self.fields())
            .all(|(range, n)| range.contains(&n))
        {
            return Err(Error::Invalid);
        }
        Ok(self)
    }
    fn encode(self, out: &mut Vec<u8>) {
        for value in self.fields() {
            out.extend(value.to_le_bytes())
        }
        out.extend([self.flip as u8, self.roll as u8]);
    }
    fn read(input: &mut &[u8]) -> Result<Self> {
        let mut fields = [0; 7];
        for n in &mut fields {
            *n = i16::from_le_bytes(take(input)?)
        }
        let [ipd_mm_x10, neck_cm_x10, scale_x100, y, divider, ipd_shift, hud_x100] = fields;
        Self {
            ipd_mm_x10,
            neck_cm_x10,
            scale_x100,
            y,
            divider,
            ipd_shift,
            hud_x100,
            flip: flag(input)?,
            roll: flag(input)?,
        }
        .checked()
    }
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes).map_err(|_| Error::Invalid)?;
    Ok(bytes)
}
fn flag(input: &mut &[u8]) -> Result<bool> {
    match take(input)? {
        [0] => Ok(false),
        [1] => Ok(true),
        _ => Err(Error::Invalid),
    }
}
// Accidental corruption check only. Commit compares complete bytes.
fn checksum(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb88320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[derive(Clone)]
struct Entry {
    pair: Pair,
    active: Optics,
    lkg: Option<Optics>,
}
impl Entry {
    fn candidate(&self, generation: u64, rollback: bool) -> ProfileCandidate<'_> {
        let mut bytes = Vec::new();
        self.active.encode(&mut bytes);
        ProfileCandidate {
            pair: self.pair.id(),
            generation,
            schema_version: VERSION,
            content_fingerprint: u64::from(checksum(&bytes)) + 1,
            is_rollback_target: rollback,
        }
    }
}

fn redirect(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    root: PathBuf,
    generation: u64,
    entries: Vec<Entry>,
}
impl Snapshot {
    pub(crate) fn load(root: &Path) -> Result<Self> {
        if !root.is_absolute()
            || root
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(Error::Invalid);
        }
        for dir in root.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let meta = fs::symlink_metadata(dir)?;
            if !meta.is_dir() || redirect(&meta) {
                return Err(Error::Invalid);
            }
        }
        let root = root.to_owned();
        let path = root.join(NAME);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    root,
                    generation: 0,
                    entries: Vec::new(),
                })
            }
            Err(_) => return Err(Error::Io),
            Ok(meta) if redirect(&meta) || !meta.is_file() || meta.len() > MAX as u64 => {
                return Err(Error::Invalid)
            }
            _ => {}
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX as u64 + 1)
            .read_to_end(&mut bytes)?;
        Self::decode(root, &bytes)
    }

    // Canonical v1: little-endian integers, sorted unique pairs, length-prefixed
    // ASCII slug, active optics and optional inline previous optics per pair.
    fn decode(root: PathBuf, bytes: &[u8]) -> Result<Self> {
        if !(21..=MAX).contains(&bytes.len()) {
            return Err(Error::Invalid);
        }
        let (mut input, tail) = bytes.split_at(bytes.len() - 4);
        if take::<4>(&mut input)? != *b"VRPF" {
            return Err(Error::Invalid);
        }
        if u32::from_le_bytes(take(&mut input)?) != VERSION {
            return Err(Error::Unsupported);
        }
        if checksum(&bytes[..bytes.len() - 4]).to_le_bytes() != tail {
            return Err(Error::Invalid);
        }
        let generation = u64::from_le_bytes(take(&mut input)?);
        let [count] = take(&mut input)?;
        if generation == 0 || !(1..=LIMIT).contains(&(count as usize)) {
            return Err(Error::Invalid);
        }
        let mut entries: Vec<Entry> = Vec::new();
        for _ in 0..count {
            let uuid = take::<36>(&mut input)?;
            let [len] = take(&mut input)?;
            let slug = input.get(..len as usize).ok_or(Error::Invalid)?;
            let pair = Pair::new(
                std::str::from_utf8(&uuid).map_err(|_| Error::Invalid)?,
                std::str::from_utf8(slug).map_err(|_| Error::Invalid)?,
            )?;
            input = &input[len as usize..];
            if entries.last().is_some_and(|e| e.pair >= pair) {
                return Err(Error::Conflict);
            }
            let active = Optics::read(&mut input)?;
            let lkg = if flag(&mut input)? {
                Some(Optics::read(&mut input)?)
            } else {
                None
            };
            entries.push(Entry { pair, active, lkg });
        }
        if !input.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(Self {
            root,
            generation,
            entries,
        })
    }

    fn encode(&self) -> Vec<u8> {
        if self.generation == 0 {
            return Vec::new();
        }
        let mut out = b"VRPF".to_vec();
        out.extend(VERSION.to_le_bytes());
        out.extend(self.generation.to_le_bytes());
        out.push(self.entries.len() as u8);
        for e in &self.entries {
            out.extend(e.pair.0.as_bytes());
            out.push(e.pair.1.len() as u8);
            out.extend(e.pair.1.as_bytes());
            e.active.encode(&mut out);
            out.push(e.lkg.is_some() as u8);
            if let Some(previous) = e.lkg {
                previous.encode(&mut out)
            }
        }
        out.extend(checksum(&out).to_le_bytes());
        out
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    fn entry(&self, pair: &Pair) -> Result<&Entry> {
        let candidates: Vec<_> = self
            .entries
            .iter()
            .map(|e| e.candidate(self.generation, false))
            .collect();
        if identity::decide_selection(&[VERSION], pair.id(), &candidates)
            != DecisionCategory::AutoSelect
        {
            return Err(Error::Missing);
        }
        self.entries
            .iter()
            .find(|e| &e.pair == pair)
            .ok_or(Error::Missing)
    }
    pub(crate) fn selected(&self, selection: &Selection) -> Result<Optics> {
        Ok(self.entry(&selection.pair)?.active)
    }

    pub(crate) fn prepare_save(
        &self,
        selection: &Selection,
        values: Optics,
        intent: Intent,
    ) -> Result<Pending> {
        self.prepare(selection, values, intent, None)
    }
    /// Opaque source keys from this exact captured catalog, in canonical order.
    /// A later ordinal selection must use this snapshot, not a freshly read list.
    pub(crate) fn import_sources(&self, selection: &Selection) -> Vec<Pair> {
        self.entries
            .iter()
            .filter(|entry| entry.pair != selection.pair)
            .map(|entry| entry.pair.clone())
            .collect()
    }

    pub(crate) fn prepare_import(
        &self,
        selection: &Selection,
        source: &Pair,
        intent: Intent,
    ) -> Result<Pending> {
        if &selection.pair == source {
            return Err(Error::Conflict);
        }
        self.prepare(
            selection,
            self.entry(source)?.active,
            intent,
            Some(source.clone()),
        )
    }
    pub(crate) fn prepare_rollback(&self, selection: &Selection) -> Result<Pending> {
        let entry = self.entry(&selection.pair)?;
        let previous = entry.lkg.ok_or(Error::Missing)?;
        if identity::decide_rollback(
            &[VERSION],
            selection.pair.id(),
            entry.candidate(self.generation, true),
        ) != DecisionCategory::AutoSelect
        {
            return Err(Error::Conflict);
        }
        self.prepare(selection, previous, Intent::Overwrite, None)
    }
    fn prepare(
        &self,
        selection: &Selection,
        values: Optics,
        intent: Intent,
        source: Option<Pair>,
    ) -> Result<Pending> {
        let mut next = self.clone();
        next.generation = self.generation.checked_add(1).ok_or(Error::Exhausted)?;
        let active = values.checked()?;
        let index = next
            .entries
            .binary_search_by(|e| e.pair.cmp(&selection.pair));
        match (index, intent) {
            (Ok(i), Intent::Overwrite) => {
                let entry = &mut next.entries[i];
                if active == entry.active {
                    return Err(Error::Conflict);
                }
                entry.lkg = Some(entry.active);
                entry.active = active;
            }
            (Err(i), Intent::Create) => {
                if next.entries.len() >= LIMIT {
                    return Err(Error::Full);
                }
                next.entries.insert(
                    i,
                    Entry {
                        pair: selection.pair.clone(),
                        active,
                        lkg: None,
                    },
                );
            }
            _ => return Err(Error::Conflict),
        }
        Ok(Pending {
            before: self.clone(),
            selection: selection.clone(),
            source,
            next,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Intent {
    Create,
    Overwrite,
}

/// The UI displays preview() and explicitly confirms this exact pending change.
/// No serialized token or caller-supplied replacement payload is accepted.
pub(crate) struct Pending {
    before: Snapshot,
    selection: Selection,
    source: Option<Pair>,
    next: Snapshot,
}

impl Pending {
    pub(crate) fn selection(&self) -> &Selection {
        &self.selection
    }
    pub(crate) fn preview(&self) -> Result<Optics> {
        self.next.selected(&self.selection)
    }
    fn verify(&self) -> Result<()> {
        let current = Snapshot::load(&self.before.root)?;
        if current.root != self.before.root || current.encode() != self.before.encode() {
            return Err(Error::Stale);
        }
        if let Some(source) = &self.source {
            let prior = self
                .before
                .entry(source)?
                .candidate(self.before.generation, false);
            let token = PreviewToken {
                source_pair: prior.pair,
                target_pair: self.selection.pair.id(),
                schema_version: prior.schema_version,
                content_fingerprint: prior.content_fingerprint,
                generation: prior.generation,
            };
            let actual = current.entry(source)?.candidate(current.generation, false);
            if identity::confirm_explicit_import(
                &[VERSION],
                self.selection.pair.id(),
                token,
                actual,
            ) != DecisionCategory::AllowExplicitImport
            {
                return Err(Error::Stale);
            }
        }
        Ok(())
    }

    /// The caller must invalidate this shared selection on expiry, pause or route
    /// change and use a new epoch on reselect. Hold the guard across publication.
    /// Recheck selection/epoch before consuming a completion in another thread.
    pub(crate) fn commit(self, current: &std::sync::Mutex<Option<Selection>>) -> Result<Snapshot> {
        self.commit_with(
            current,
            || true,
            |file, bytes| {
                file.write_all(bytes)?;
                file.sync_all()
            },
        )
    }

    #[cfg(test)]
    pub(super) fn simulate_write(
        self,
        current: &std::sync::Mutex<Option<Selection>>,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> Result<Snapshot> {
        self.commit_with(current, || true, write)
    }
    /// Live operations must capture the original request deadline at enqueue.
    /// Later refreshes of the same selection cannot extend this operation.
    pub(crate) fn commit_with_deadline(
        self,
        current: &std::sync::Mutex<Option<Selection>>,
        deadline: std::time::Instant,
    ) -> Result<Snapshot> {
        self.commit_until(current, deadline, std::time::Instant::now)
    }
    pub(super) fn commit_until(
        self,
        current: &std::sync::Mutex<Option<Selection>>,
        deadline: std::time::Instant,
        now: impl Fn() -> std::time::Instant,
    ) -> Result<Snapshot> {
        self.commit_with(
            current,
            || now() < deadline,
            |file, bytes| {
                file.write_all(bytes)?;
                file.sync_all()
            },
        )
    }
    fn commit_with(
        self,
        current: &std::sync::Mutex<Option<Selection>>,
        fresh: impl Fn() -> bool,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> Result<Snapshot> {
        let root = &self.before.root;
        self.verify()?;
        let _lock = OwnedFile::create(root.join(LOCK))?;
        self.verify()?;
        {
            let guard = current.lock().map_err(|_| Error::Stale)?;
            if guard.as_ref() != Some(&self.selection) || !fresh() {
                return Err(Error::Stale);
            }
        }
        let mut stage = OwnedFile::create(root.join(STAGE))?;
        let mut file = stage.file.take().ok_or(Error::Io)?;
        let expected=self.next.encode();
        write(&mut file,&expected)?;
        // A successful write callback is not itself proof of the staged bytes.
        // Verify the exact bounded content through the owned handle before
        // making any replacement of the currently durable catalog.
        file.seek(SeekFrom::Start(0))?;
        let mut readback=Vec::new();
        (&mut file).take(MAX as u64+1).read_to_end(&mut readback)?;
        if readback!=expected {return Err(Error::Io);}
        drop(file);
        self.verify()?;
        let guard = current.lock().map_err(|_| Error::Stale)?;
        if guard.as_ref() != Some(&self.selection) || !fresh() {
            return Err(Error::Stale);
        }
        fs::rename(&stage.path, root.join(NAME))?;
        stage.remove = false;
        drop(guard);
        Ok(self.next)
    }
}

// Only create_new success confers cleanup ownership. A crashed writer's lock
// or orphan stage requires manual inspection; neither is promoted or removed.
struct OwnedFile {
    path: PathBuf,
    file: Option<File>,
    remove: bool,
}
impl OwnedFile {
    fn create(path: PathBuf) -> Result<Self> {
        let file = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    Error::Busy
                } else {
                    Error::Io
                }
            })?;
        Ok(Self {
            path,
            file: Some(file),
            remove: true,
        })
    }
}
impl Drop for OwnedFile {
    fn drop(&mut self) {
        drop(self.file.take());
        if self.remove {
            let _ = fs::remove_file(&self.path);
        }
    }
}
