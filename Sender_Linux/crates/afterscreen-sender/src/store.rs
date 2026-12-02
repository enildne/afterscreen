//! Pairing keys and the sender id, kept in `$XDG_CONFIG_HOME/afterscreen-sender` (mode 0600).

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    key: String,
    name: String,
}

pub struct PairingStore {
    dir: PathBuf,
}

impl PairingStore {
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        Ok(Self { dir })
    }

    pub fn default_dir() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("afterscreen-sender")
    }

    fn path(&self) -> PathBuf { self.dir.join("paired.json") }

    fn load(&self) -> BTreeMap<String, Entry> {
        fs::read(self.path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save_map(&self, map: &BTreeMap<String, Entry>) -> io::Result<()> {
        write_private(&self.path(), &serde_json::to_vec(map).expect("serializable"))
    }

    pub fn key(&self, peer: &str) -> Option<Vec<u8>> {
        self.load().get(peer).and_then(|e| B64.decode(&e.key).ok())
    }

    pub fn save(&self, key: &[u8], peer: &str, name: &str) -> io::Result<()> {
        let mut m = self.load();
        m.insert(peer.to_string(), Entry { key: B64.encode(key), name: name.to_string() });
        self.save_map(&m)
    }

    pub fn remove(&self, peer: &str) -> io::Result<()> {
        let mut m = self.load();
        m.remove(peer);
        self.save_map(&m)
    }

    /// (id, name) of every pairing.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self.load().into_iter().map(|(k, e)| (k, e.name)).collect();
        v.sort_by(|a, b| a.1.cmp(&b.1));
        v
    }

    /// A random id for this sender, made once.
    pub fn sender_id(&self) -> io::Result<String> {
        let p = self.dir.join("sender-id");
        if let Ok(s) = fs::read_to_string(&p) {
            let s = s.trim().to_string();
            if !s.is_empty() {
                return Ok(s);
            }
        }
        let mut b = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut b);
        // UUID v4 layout, as the Mac and Windows senders use UUID-shaped ids.
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let h: String = b.iter().map(|x| format!("{x:02X}")).collect();
        let id = format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32]);
        write_private(&p, id.as_bytes())?;
        Ok(id)
    }
}

fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(tmp, path)
}
