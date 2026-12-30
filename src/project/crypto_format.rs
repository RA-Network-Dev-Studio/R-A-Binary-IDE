use super::crypto;
use std::collections::BTreeMap;
use std::path::Path;

const BIN_MAGIC: &[u8] = b"RABIN01\0";
const PROJ_MAGIC: &[u8] = b"RAPROJ01";
const ROUNDS: u32 = 100_000;
pub const MAX_NODES: usize = 1024;
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_LINES: usize = 50_000;
pub const MAX_PROJECT_BYTES: usize = 32 * 1024 * 1024;
const MAX_PATH_BYTES: usize = 4096;
const MAX_FIELD_BYTES: usize = 65536;

/// Used when no password is given. It ships in the binary, so it only obscures.
pub const DEFAULT_KEY: &str = "ra-binary-ide-workspace";

#[derive(Debug, PartialEq)]
pub enum FormatError {
    Corrupt,
    Auth,
    BadPath,
    Exists,
    Missing,
    Io(String),
}
type Res<T> = Result<T, FormatError>;
fn io(e: std::io::Error) -> FormatError {
    FormatError::Io(e.to_string())
}

fn put_num(out: &mut Vec<u8>, n: u64) {
    out.extend_from_slice(&n.to_le_bytes());
}
fn put(out: &mut Vec<u8>, b: &[u8]) {
    put_num(out, b.len() as u64);
    out.extend_from_slice(b);
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        if n > self.0.len() {
            return Err(FormatError::Corrupt);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn num(&mut self) -> Res<u64> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().map_err(|_| FormatError::Corrupt)?,
        ))
    }
    fn count(&mut self, limit: usize, minimum_bytes: usize) -> Res<usize> {
        let count = usize::try_from(self.num()?).map_err(|_| FormatError::Corrupt)?;
        if count > limit || count > self.0.len() / minimum_bytes {
            return Err(FormatError::Corrupt);
        }
        Ok(count)
    }
    fn bytes(&mut self, limit: usize) -> Res<&'a [u8]> {
        let n = usize::try_from(self.num()?).map_err(|_| FormatError::Corrupt)?;
        if n > limit {
            return Err(FormatError::Corrupt);
        }
        self.take(n)
    }
    fn text(&mut self, limit: usize) -> Res<String> {
        std::str::from_utf8(self.bytes(limit)?)
            .map(str::to_owned)
            .map_err(|_| FormatError::Corrupt)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RaBinFile {
    pub name: String,
    pub arch: String,
    pub breakpoints: Vec<u64>,
    /// (address, binary text)
    pub lines: Vec<(u64, String)>,
}

impl RaBinFile {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            arch: "x86-64".into(),
            breakpoints: Vec::new(),
            lines: Vec::new(),
        }
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = BIN_MAGIC.to_vec();
        put(&mut o, self.name.as_bytes());
        put(&mut o, self.arch.as_bytes());
        put_num(&mut o, self.breakpoints.len() as u64);
        for b in &self.breakpoints {
            put_num(&mut o, *b);
        }
        put_num(&mut o, self.lines.len() as u64);
        for (a, t) in &self.lines {
            put_num(&mut o, *a);
            put(&mut o, t.as_bytes());
        }
        o
    }
    pub fn from_bytes(data: &[u8]) -> Res<Self> {
        if data.len() > MAX_FILE_BYTES {
            return Err(FormatError::Corrupt);
        }
        let mut r = Reader(data);
        if r.take(8)? != BIN_MAGIC {
            return Err(FormatError::Corrupt);
        }
        let name = r.text(MAX_PATH_BYTES)?;
        validate_workspace_path(&name)?;
        let mut f = Self::new(&name);
        f.arch = r.text(MAX_FIELD_BYTES)?;
        let count = r.count(MAX_LINES, 8)?;
        for _ in 0..count {
            f.breakpoints.push(r.num()?);
        }
        let count = r.count(MAX_LINES, 16)?;
        for _ in 0..count {
            f.lines.push((r.num()?, r.text(MAX_FILE_BYTES)?));
        }
        if !r.0.is_empty() {
            return Err(FormatError::Corrupt);
        }
        Ok(f)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectNode {
    Folder,
    File(Vec<u8>),
}

/// Tree keyed by `/`-separated relative paths; BTreeMap keeps children after parents.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectWorkspace {
    pub name: String,
    pub nodes: BTreeMap<String, ProjectNode>,
    pub settings: BTreeMap<String, String>,
    pub active: Option<String>,
}

/// Validate relative virtual paths against both archive traversal and Windows
/// naming rules. No normalization is performed on ambiguous input.
pub fn validate_workspace_path(path: &str) -> Res<()> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES || path.split('/').count() > 16 {
        return Err(FormatError::BadPath);
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.ends_with(['.', ' '])
            || part.encode_utf16().count() > 255
            || part.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
            return Err(FormatError::BadPath);
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ')
            .to_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return Err(FormatError::BadPath);
        }
    }
    Ok(())
}

fn under(path: &str, root: &str) -> bool {
    path == root || path.strip_prefix(root).is_some_and(|r| r.starts_with('/'))
}

impl ProjectWorkspace {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    fn check_new(&self, path: &str) -> Res<()> {
        validate_workspace_path(path)?;
        if self
            .nodes
            .keys()
            .any(|existing| existing.to_lowercase() == path.to_lowercase())
        {
            return Err(FormatError::Exists);
        }
        match path.rsplit_once('/') {
            Some((dir, _)) if self.nodes.get(dir) != Some(&ProjectNode::Folder) => {
                Err(FormatError::Missing)
            }
            _ => Ok(()),
        }
    }
    pub fn create_folder(&mut self, path: &str) -> Res<()> {
        self.check_new(path)?;
        if self.nodes.len() >= MAX_NODES {
            return Err(FormatError::Corrupt);
        }
        self.nodes.insert(path.into(), ProjectNode::Folder);
        Ok(())
    }
    pub fn create_file(&mut self, path: &str, data: Vec<u8>) -> Res<()> {
        self.check_new(path)?;
        if self.nodes.len() >= MAX_NODES
            || data.len() > MAX_FILE_BYTES
            || self.file_bytes().saturating_add(data.len()) > MAX_PROJECT_BYTES
        {
            return Err(FormatError::Corrupt);
        }
        self.nodes.insert(path.into(), ProjectNode::File(data));
        Ok(())
    }
    pub fn read(&self, path: &str) -> Res<&[u8]> {
        match self.nodes.get(path) {
            Some(ProjectNode::File(d)) => Ok(d),
            _ => Err(FormatError::Missing),
        }
    }
    fn file_bytes(&self) -> usize {
        self.nodes.values().fold(0usize, |total, node| {
            total.saturating_add(match node {
                ProjectNode::File(data) => data.len(),
                _ => 0,
            })
        })
    }
    pub fn write(&mut self, path: &str, data: Vec<u8>) -> Res<()> {
        let old = self.read(path)?.len();
        if data.len() > MAX_FILE_BYTES
            || self
                .file_bytes()
                .saturating_sub(old)
                .saturating_add(data.len())
                > MAX_PROJECT_BYTES
        {
            return Err(FormatError::Corrupt);
        }
        match self.nodes.get_mut(path) {
            Some(ProjectNode::File(d)) => {
                *d = data;
                Ok(())
            }
            _ => Err(FormatError::Missing),
        }
    }
    pub fn open_file(&mut self, path: &str) -> Res<()> {
        self.read(path)?;
        self.active = Some(path.into());
        Ok(())
    }
    pub fn delete(&mut self, path: &str) -> Res<()> {
        if !self.nodes.contains_key(path) {
            return Err(FormatError::Missing);
        }
        self.nodes.retain(|p, _| !under(p, path));
        if self.active.as_deref().is_some_and(|a| under(a, path)) {
            self.active = None;
        }
        Ok(())
    }
    pub fn rename(&mut self, from: &str, to: &str) -> Res<()> {
        if !self.nodes.contains_key(from) {
            return Err(FormatError::Missing);
        }
        if under(to, from) {
            return Err(FormatError::BadPath);
        }
        self.check_new(to)?;
        let moved: Vec<String> = self
            .nodes
            .keys()
            .filter(|p| under(p, from))
            .cloned()
            .collect();
        for old in &moved {
            let new = format!("{to}{}", &old[from.len()..]);
            validate_workspace_path(&new)?;
            if self.nodes.keys().any(|existing| {
                !under(existing, from) && existing.to_lowercase() == new.to_lowercase()
            }) {
                return Err(FormatError::Exists);
            }
        }
        for old in moved {
            let new = format!("{to}{}", &old[from.len()..]);
            if let Some(node) = self.nodes.remove(&old) {
                self.nodes.insert(new.clone(), node);
            }
            if self.active.as_ref() == Some(&old) {
                self.active = Some(new);
            }
        }
        Ok(())
    }

    fn plain(&self) -> Vec<u8> {
        let mut o = Vec::new();
        put(&mut o, self.name.as_bytes());
        put(&mut o, self.active.as_deref().unwrap_or("").as_bytes());
        put_num(&mut o, self.settings.len() as u64);
        for (k, v) in &self.settings {
            put(&mut o, k.as_bytes());
            put(&mut o, v.as_bytes());
        }
        put_num(&mut o, self.nodes.len() as u64);
        for (p, n) in &self.nodes {
            put(&mut o, p.as_bytes());
            match n {
                ProjectNode::Folder => put_num(&mut o, 0),
                ProjectNode::File(d) => {
                    put_num(&mut o, 1);
                    put(&mut o, d);
                }
            }
        }
        o
    }
    fn from_plain(data: &[u8]) -> Res<Self> {
        if data.len() > MAX_PROJECT_BYTES {
            return Err(FormatError::Corrupt);
        }
        let mut r = Reader(data);
        let mut w = Self::new(&r.text(MAX_FIELD_BYTES)?);
        let active = r.text(MAX_PATH_BYTES)?;
        for _ in 0..r.count(MAX_NODES, 16)? {
            let k = r.text(MAX_FIELD_BYTES)?;
            if w.settings.insert(k, r.text(MAX_FIELD_BYTES)?).is_some() {
                return Err(FormatError::Corrupt);
            }
        }
        for _ in 0..r.count(MAX_NODES, 16)? {
            let path = r.text(MAX_PATH_BYTES)?;
            match r.num()? {
                0 => w.create_folder(&path)?,
                1 => w.create_file(&path, r.bytes(MAX_FILE_BYTES)?.to_vec())?,
                _ => return Err(FormatError::Corrupt),
            }
        }
        if !active.is_empty() {
            w.open_file(&active)?;
        }
        if !r.0.is_empty() {
            return Err(FormatError::Corrupt);
        }
        Ok(w)
    }

    /// magic | salt(16) | nonce(12) | ciphertext+tag; the header is authenticated.
    pub fn encrypt(&self, password: &str) -> Res<Vec<u8>> {
        if self.nodes.len() > MAX_NODES
            || self.settings.len() > MAX_NODES
            || self.file_bytes() > MAX_PROJECT_BYTES
            || self.name.len() > MAX_FIELD_BYTES
        {
            return Err(FormatError::Corrupt);
        }
        for (path, node) in &self.nodes {
            validate_workspace_path(path)?;
            if matches!(node, ProjectNode::File(data) if data.len() > MAX_FILE_BYTES) {
                return Err(FormatError::Corrupt);
            }
            if let Some((parent, _)) = path.rsplit_once('/') {
                if self.nodes.get(parent) != Some(&ProjectNode::Folder) {
                    return Err(FormatError::BadPath);
                }
            }
        }
        if self
            .settings
            .iter()
            .any(|(key, value)| key.len() > MAX_FIELD_BYTES || value.len() > MAX_FIELD_BYTES)
        {
            return Err(FormatError::Corrupt);
        }
        if let Some(active) = &self.active {
            self.read(active)?;
        }
        let metadata_size = self
            .nodes
            .keys()
            .fold(0usize, |sum, path| sum.saturating_add(path.len() + 24))
            .saturating_add(self.settings.iter().fold(0usize, |sum, (key, value)| {
                sum.saturating_add(key.len())
                    .saturating_add(value.len())
                    .saturating_add(16)
            }))
            .saturating_add(self.name.len())
            .saturating_add(self.active.as_ref().map_or(0, String::len))
            .saturating_add(32);
        if self.file_bytes().saturating_add(metadata_size) > MAX_PROJECT_BYTES {
            return Err(FormatError::Corrupt);
        }
        let plain = self.plain();
        if plain.len() > MAX_PROJECT_BYTES {
            return Err(FormatError::Corrupt);
        }
        let (mut salt, mut nonce) = ([0u8; 16], [0u8; 12]);
        crypto::random_bytes(&mut salt).map_err(io)?;
        crypto::random_bytes(&mut nonce).map_err(io)?;
        let mut out = [PROJ_MAGIC, &salt, &nonce].concat();
        let key = crypto::SecretKey(crypto::pbkdf2(password.as_bytes(), &salt, ROUNDS));
        let sealed = crypto::seal(&key.0, &nonce, &out, &plain);
        drop(key);
        out.extend(sealed);
        Ok(out)
    }
    pub fn decrypt(data: &[u8], password: &str) -> Res<Self> {
        if data.len() < 52 || data.len() > MAX_PROJECT_BYTES + 52 || &data[..8] != PROJ_MAGIC {
            return Err(FormatError::Corrupt);
        }
        let nonce: [u8; 12] = data[24..36].try_into().map_err(|_| FormatError::Corrupt)?;
        let key = crypto::SecretKey(crypto::pbkdf2(password.as_bytes(), &data[8..24], ROUNDS));
        let plain = crypto::open(&key.0, &nonce, &data[..36], &data[36..]);
        drop(key);
        let plain = plain.ok_or(FormatError::Auth)?;
        Self::from_plain(&plain)
    }
    /// Writes through a temporary file so a failed save keeps the old project.
    pub fn save(&self, path: &Path, password: &str) -> Res<()> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(FormatError::BadPath)?;
        crate::auth::write_local_file(parent, name, &self.encrypt(password)?)
            .map_err(|e| FormatError::Io(e.to_string()))
    }
    pub fn load(path: &Path, password: &str) -> Res<Self> {
        Self::decrypt(
            &crate::security::read_bounded(path, MAX_PROJECT_BYTES + 52).map_err(io)?,
            password,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn rfc_vectors() {
        assert_eq!(
            hex(&crypto::sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&crypto::hmac_sha256(
                b"Jefe",
                b"what do ya want for nothing?"
            )),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&crypto::pbkdf2(b"password", b"salt", 1)),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        let key: [u8; 32] = std::array::from_fn(|i| 0x80 + i as u8);
        let nonce = [7, 0, 0, 0, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47];
        let aad = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let msg = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let sealed = crypto::seal(&key, &nonce, &aad, msg);
        assert_eq!(
            hex(&sealed[sealed.len() - 16..]),
            "1ae10b594f09e26a7e902ecbd0600691"
        );
        assert_eq!(
            crypto::open(&key, &nonce, &aad, &sealed).as_deref(),
            Some(&msg[..])
        );
    }

    fn sample() -> RaBinFile {
        let mut f = RaBinFile::new("main.ra-bin");
        f.lines = vec![(0, "10111000".into()), (1, "11000011".into())];
        f.breakpoints = vec![1];
        f
    }

    #[test]
    fn ra_bin_roundtrip() {
        assert_eq!(RaBinFile::from_bytes(&sample().to_bytes()), Ok(sample()));
        assert_eq!(RaBinFile::from_bytes(b"nope"), Err(FormatError::Corrupt));
    }

    #[test]
    fn encrypted_project_and_tree() {
        let mut w = ProjectWorkspace::new("MY-PROJECT");
        w.create_folder("src").unwrap();
        w.create_file("src/main.ra-bin", sample().to_bytes())
            .unwrap();
        w.create_file(
            "src/utils.ra-bin",
            RaBinFile::new("utils.ra-bin").to_bytes(),
        )
        .unwrap();
        w.create_file("README.md", b"hi".to_vec()).unwrap();
        w.open_file("src/main.ra-bin").unwrap();
        w.write("README.md", b"edited".to_vec()).unwrap();
        w.rename("src", "code").unwrap();
        assert_eq!(w.active.as_deref(), Some("code/main.ra-bin"));
        assert_eq!(w.create_file("../x", vec![]), Err(FormatError::BadPath));

        let mut data = w.encrypt("secret").unwrap();
        assert_eq!(ProjectWorkspace::decrypt(&data, "secret"), Ok(w.clone()));
        assert_eq!(
            ProjectWorkspace::decrypt(&data, "wrong"),
            Err(FormatError::Auth)
        );
        *data.last_mut().unwrap() ^= 1;
        assert_eq!(
            ProjectWorkspace::decrypt(&data, "secret"),
            Err(FormatError::Auth)
        );

        w.delete("code").unwrap();
        assert_eq!((w.nodes.len(), w.active), (1, None));
    }
}
