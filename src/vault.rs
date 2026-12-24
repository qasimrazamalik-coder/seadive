//! The vault: passwords, PINs and authenticator (TOTP) seeds, encrypted on
//! this computer, so SeaDive can sign in with no hands and no questions.
//!
//! - The file is sealed with ChaCha20-Poly1305 under a random data key.
//! - The data key is wrapped twice: by your master passphrase (Argon2id), and
//!   optionally by a device key, which a verifier releases: Windows Hello,
//!   a fingerprint, your face, or a spoken passphrase.
//! - Every entry is bound to the sites or apps it belongs to. A saved
//!   password is never typed into a page or window that does not match, so a
//!   look-alike page or text on the screen cannot get it.
//! - The model only ever sees entry names, never a value.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Password,
    Pin,
    /// An authenticator seed: SeaDive makes the 6-digit codes itself.
    Totp,
    Text,
}

impl std::str::FromStr for Kind {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "password" | "pass" | "pw" => Kind::Password,
            "pin" => Kind::Pin,
            "totp" | "otp" | "2fa" | "mfa" | "authenticator" => Kind::Totp,
            "text" | "secret" | "key" => Kind::Text,
            o => bail!("unknown kind {o:?}: use password, pin, totp or text"),
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub secret: String,
    #[serde(default)]
    pub username: Option<String>,
    /// Hosts this entry may be typed into, e.g. `github.com` (subdomains match).
    #[serde(default)]
    pub sites: Vec<String>,
    /// Words in the window title of desktop apps it may be typed into.
    #[serde(default)]
    pub apps: Vec<String>,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("secret", &"***")
            .field("sites", &self.sites)
            .field("apps", &self.apps)
            .finish()
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

/// What the model and the UI may see about an entry.
#[derive(Debug, Clone, Serialize)]
pub struct EntryInfo {
    pub name: String,
    pub kind: Kind,
    pub username: Option<String>,
    pub sites: Vec<String>,
    pub apps: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Sealed {
    nonce: String,
    data: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct VaultFile {
    version: u32,
    salt: String,
    by_passphrase: Sealed,
    #[serde(default)]
    by_device: Option<Sealed>,
    body: Sealed,
}

struct Open {
    key: Zeroizing<[u8; 32]>,
    entries: Vec<Entry>,
    until: Option<Instant>,
}

pub struct Vault {
    path: PathBuf,
    file: VaultFile,
    open: Option<Open>,
}

/// Where an entry may go, given what is in front of SeaDive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding {
    /// The page or window matches the entry.
    Match,
    /// It is bound elsewhere: never type it here.
    Mismatch(String),
    /// The entry has no sites or apps yet.
    Unbound,
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("the system random source failed");
    b
}

fn seal(key: &[u8; 32], plain: &[u8]) -> Result<Sealed> {
    let nonce = random::<12>();
    let data = ChaCha20Poly1305::new(Key::from_slice(key))
        .encrypt(Nonce::from_slice(&nonce), plain)
        .map_err(|_| anyhow!("encryption failed"))?;
    Ok(Sealed { nonce: B64.encode(nonce), data: B64.encode(data) })
}

fn unseal(key: &[u8; 32], s: &Sealed) -> Result<Zeroizing<Vec<u8>>> {
    let nonce = B64.decode(&s.nonce)?;
    let data = B64.decode(&s.data)?;
    if nonce.len() != 12 {
        bail!("damaged vault file");
    }
    ChaCha20Poly1305::new(Key::from_slice(key))
        .decrypt(Nonce::from_slice(&nonce), data.as_ref())
        .map(Zeroizing::new)
        .map_err(|_| anyhow!("wrong passphrase or damaged vault"))
}

fn derive(passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::default()
        .hash_password_into(normalise_phrase(passphrase).as_bytes(), salt, out.as_mut())
        .map_err(|e| anyhow!("key derivation failed: {e}"))?;
    Ok(out)
}

/// Passphrases are compared the way speech-to-text writes them: case, spaces
/// and punctuation do not matter, so a spoken passphrase unlocks too.
pub fn normalise_phrase(p: &str) -> String {
    p.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_array(v: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let mut k = Zeroizing::new([0u8; 32]);
    if v.len() != 32 {
        bail!("damaged key");
    }
    k.copy_from_slice(v);
    Ok(k)
}

impl Vault {
    pub fn default_path() -> PathBuf {
        crate::config::Config::data_dir().join("vault.sdv")
    }

    pub fn device_key_path(vault: &Path) -> PathBuf {
        vault.with_extension("key")
    }

    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    /// Makes a new, empty vault. With `device_unlock` a device key is created so
    /// a verifier (Windows Hello, fingerprint, face, voice) can open it later.
    pub fn create(path: &Path, passphrase: &str, device_unlock: bool) -> Result<Vault> {
        if path.exists() {
            bail!("a vault already exists at {}", path.display());
        }
        if normalise_phrase(passphrase).chars().count() < 8 {
            bail!("use a passphrase of at least 8 letters; a few spoken words work well");
        }
        let salt = random::<16>();
        let data_key = Zeroizing::new(random::<32>());
        let pass_key = derive(passphrase, &salt)?;
        let by_device = if device_unlock { Some(make_device_wrap(path, &data_key)?) } else { None };
        let file = VaultFile {
            version: 1,
            salt: B64.encode(salt),
            by_passphrase: seal(&pass_key, data_key.as_ref())?,
            by_device,
            body: seal(&data_key, b"[]")?,
        };
        let v =
            Vault { path: path.to_path_buf(), file, open: Some(Open { key: data_key, entries: vec![], until: None }) };
        v.write_file()?;
        Ok(v)
    }

    pub fn load(path: &Path) -> Result<Vault> {
        let text = std::fs::read_to_string(path).with_context(|| format!("no vault at {}", path.display()))?;
        let file: VaultFile = serde_json::from_str(&text).context("damaged vault file")?;
        if file.version != 1 {
            bail!("vault version {} is newer than this SeaDive", file.version);
        }
        Ok(Vault { path: path.to_path_buf(), file, open: None })
    }

    pub fn has_device_unlock(&self) -> bool {
        self.file.by_device.is_some()
    }

    fn finish_open(&mut self, key: Zeroizing<[u8; 32]>, minutes: u64) -> Result<()> {
        let body = unseal(&key, &self.file.body)?;
        let entries: Vec<Entry> = serde_json::from_slice(&body).context("damaged vault contents")?;
        let until = (minutes > 0).then(|| Instant::now() + Duration::from_secs(minutes * 60));
        self.open = Some(Open { key, entries, until });
        Ok(())
    }

    pub fn unlock_with_passphrase(&mut self, passphrase: &str, minutes: u64) -> Result<()> {
        let salt = B64.decode(&self.file.salt)?;
        let pass_key = derive(passphrase, &salt)?;
        let data_key = key_array(&unseal(&pass_key, &self.file.by_passphrase)?)?;
        self.finish_open(data_key, minutes)
    }

    /// Opens with the device key. Call this only after a verifier said yes.
    pub fn unlock_with_device(&mut self, minutes: u64) -> Result<()> {
        let wrap = self.file.by_device.clone().ok_or_else(|| anyhow!("device unlock is not set up"))?;
        let device = read_device_key(&self.path)?;
        let data_key = key_array(&unseal(&device, &wrap)?)?;
        self.finish_open(data_key, minutes)
    }

    /// Turns device unlock on (needs the vault open) or off.
    pub fn set_device_unlock(&mut self, on: bool) -> Result<()> {
        if on {
            let key = self.key()?.clone();
            self.file.by_device = Some(make_device_wrap(&self.path, &key)?);
        } else {
            self.file.by_device = None;
            let _ = std::fs::remove_file(Self::device_key_path(&self.path));
        }
        self.write_file()
    }

    pub fn change_passphrase(&mut self, new: &str) -> Result<()> {
        if normalise_phrase(new).chars().count() < 8 {
            bail!("use a passphrase of at least 8 letters");
        }
        let key = self.key()?.clone();
        let salt = random::<16>();
        let pass_key = derive(new, &salt)?;
        self.file.salt = B64.encode(salt);
        self.file.by_passphrase = seal(&pass_key, key.as_ref())?;
        self.write_file()
    }

    pub fn lock(&mut self) {
        self.open = None;
    }

    pub fn is_unlocked(&mut self) -> bool {
        if let Some(o) = &self.open {
            if o.until.is_some_and(|u| Instant::now() >= u) {
                self.open = None;
            }
        }
        self.open.is_some()
    }

    fn key(&self) -> Result<&Zeroizing<[u8; 32]>> {
        self.open.as_ref().map(|o| &o.key).ok_or_else(|| anyhow!("the vault is locked"))
    }

    fn entries(&mut self) -> Result<&mut Vec<Entry>> {
        if !self.is_unlocked() {
            bail!("the vault is locked");
        }
        Ok(&mut self.open.as_mut().unwrap().entries)
    }

    pub fn list(&mut self) -> Result<Vec<EntryInfo>> {
        Ok(self
            .entries()?
            .iter()
            .map(|e| EntryInfo {
                name: e.name.clone(),
                kind: e.kind,
                username: e.username.clone(),
                sites: e.sites.clone(),
                apps: e.apps.clone(),
            })
            .collect())
    }

    /// Finds an entry by its name, or by a label such as "GitHub password".
    pub fn find(&mut self, label: &str, want: Option<Kind>) -> Result<Option<Entry>> {
        let l = label.to_lowercase();
        let entries = self.entries()?;
        let fits = |e: &&Entry| want.is_none_or(|k| e.kind == k);
        let exact = entries.iter().filter(fits).find(|e| e.name.to_lowercase() == l);
        let hit = exact.or_else(|| {
            // "GitHub password" finds "github"; the longest name wins.
            entries.iter().filter(fits).filter(|e| l.contains(&e.name.to_lowercase())).max_by_key(|e| e.name.len())
        });
        Ok(hit.cloned())
    }

    /// Entries that may be typed where SeaDive is now, best first.
    pub fn for_place(&mut self, url: Option<&str>, window: Option<&str>, want: Option<Kind>) -> Result<Vec<Entry>> {
        Ok(self
            .entries()?
            .iter()
            .filter(|e| want.is_none_or(|k| e.kind == k))
            .filter(|e| binding(e, url, window) == Binding::Match)
            .cloned()
            .collect())
    }

    pub fn upsert(&mut self, entry: Entry) -> Result<()> {
        let entries = self.entries()?;
        let name = entry.name.to_lowercase();
        if let Some(e) = entries.iter_mut().find(|e| e.name.to_lowercase() == name && e.kind == entry.kind) {
            *e = entry;
        } else {
            entries.push(entry);
        }
        self.save()
    }

    pub fn remove(&mut self, name: &str) -> Result<bool> {
        let n = name.to_lowercase();
        let entries = self.entries()?;
        let before = entries.len();
        entries.retain(|e| e.name.to_lowercase() != n);
        let removed = entries.len() != before;
        self.save()?;
        Ok(removed)
    }

    fn save(&mut self) -> Result<()> {
        let o = self.open.as_ref().ok_or_else(|| anyhow!("the vault is locked"))?;
        let plain = Zeroizing::new(serde_json::to_vec(&o.entries)?);
        self.file.body = seal(&o.key, &plain)?;
        self.write_file()
    }

    fn write_file(&self) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("sdv.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.file)?)?;
        owner_only(&tmp);
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

/// The device key is random. On Windows it is kept encrypted by your Windows
/// account (DPAPI); elsewhere in a file only your account can read.
fn make_device_wrap(vault: &Path, data_key: &[u8; 32]) -> Result<Sealed> {
    let device = Zeroizing::new(random::<32>());
    let path = Vault::device_key_path(vault);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, protect(device.as_ref())?)?;
    owner_only(&path);
    seal(&device, data_key)
}

fn read_device_key(vault: &Path) -> Result<Zeroizing<[u8; 32]>> {
    let raw = std::fs::read(Vault::device_key_path(vault))
        .context("the device key is missing; unlock with your passphrase")?;
    key_array(&unprotect(&raw)?)
}

/// Windows DPAPI: encrypted by your Windows account, no PowerShell needed.
#[cfg(windows)]
fn dpapi(input: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let inb = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let none = std::ptr::null_mut();
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &inb,
                std::ptr::null(),
                std::ptr::null(),
                none,
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &inb,
                none as _,
                std::ptr::null(),
                none,
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            bail!(
                "Windows could not {} the device key: {}",
                if encrypt { "protect" } else { "open" },
                std::io::Error::last_os_error()
            );
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        LocalFree(out.pbData as _);
        Ok(v)
    }
}

#[cfg(windows)]
pub(crate) fn protect(key: &[u8]) -> Result<Vec<u8>> {
    Ok([b"DPAPI1".as_slice(), &dpapi(key, true)?].concat())
}

#[cfg(windows)]
pub(crate) fn unprotect(raw: &[u8]) -> Result<Vec<u8>> {
    match raw.strip_prefix(b"DPAPI1".as_slice()) {
        Some(enc) => dpapi(enc, false),
        None => Ok(raw.to_vec()),
    }
}

#[cfg(not(windows))]
pub(crate) fn protect(key: &[u8]) -> Result<Vec<u8>> {
    Ok(key.to_vec())
}

#[cfg(not(windows))]
pub(crate) fn unprotect(raw: &[u8]) -> Result<Vec<u8>> {
    Ok(raw.to_vec())
}

fn owner_only(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
    }
    let _ = p;
}

/// The host of a URL, lower case, without `www.`.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = host.split(':').next()?.trim_end_matches('.').to_lowercase();
    if host.is_empty() {
        return None;
    }
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

fn site_matches(site: &str, host: &str) -> bool {
    let s = host_of(site).unwrap_or_else(|| site.to_lowercase());
    host == s || host.ends_with(&format!(".{s}"))
}

/// Whether `e` may be typed into this page (`url`) or window (`window`).
/// A page decides when there is one: a window title is only words.
pub fn binding(e: &Entry, url: Option<&str>, window: Option<&str>) -> Binding {
    if e.sites.is_empty() && e.apps.is_empty() {
        return Binding::Unbound;
    }
    if let Some(url) = url {
        let Some(host) = host_of(url) else { return Binding::Mismatch("a page with no address".into()) };
        if !url.starts_with("https://")
            && !matches!(host.as_str(), "localhost" | "127.0.0.1")
            && !url.starts_with("file:")
        {
            return Binding::Mismatch(format!("{host} is not using https"));
        }
        if e.sites.iter().any(|s| site_matches(s, &host)) {
            return Binding::Match;
        }
        return Binding::Mismatch(format!("this page is {host}, but {:?} belongs to {}", e.name, describe(e)));
    }
    if let Some(title) = window {
        if is_browser_window(title) {
            return Binding::Mismatch(
                "a web page chooses its own window title, so it proves nothing: open the site with browser_open and sign in there".into(),
            );
        }
        let t = title.to_lowercase();
        if e.apps.iter().any(|a| !a.trim().is_empty() && t.contains(&a.to_lowercase())) {
            return Binding::Match;
        }
        return Binding::Mismatch(format!("the window {title:?} is not one of {}", describe(e)));
    }
    Binding::Mismatch("SeaDive cannot tell which page or app has the focus".into())
}

/// Whether a window (title, or "title [program]") belongs to a web browser.
pub fn is_browser_window(title: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(google[- ]chrome|chrome|chromium|firefox|mozilla|msedge|microsoft\W*edge|brave|opera|vivaldi|safari|librewolf|epiphany|zen browser|arc)\b").unwrap()
    });
    RE.is_match(title)
}

fn describe(e: &Entry) -> String {
    let mut v: Vec<String> = e.sites.clone();
    v.extend(e.apps.iter().map(|a| format!("app \"{a}\"")));
    v.join(", ")
}

/// A strong random password: letters, digits and symbols most sites accept.
pub fn generate_password(len: usize) -> String {
    const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const DIGIT: &[u8] = b"23456789";
    const SYM: &[u8] = b"!@#$%*-_+=?";
    let len = len.clamp(12, 128);
    let all: Vec<u8> = [LOWER, UPPER, DIGIT, SYM].concat();
    let pick = |set: &[u8]| -> u8 {
        // Rejection sampling keeps every character equally likely.
        loop {
            let b = random::<1>()[0] as usize;
            if b < 256 - 256 % set.len() {
                return set[b % set.len()];
            }
        }
    };
    let mut out: Vec<u8> = vec![pick(LOWER), pick(UPPER), pick(DIGIT), pick(SYM)];
    while out.len() < len {
        out.push(pick(&all));
    }
    // Shuffle so the required classes are not always first.
    for i in (1..out.len()).rev() {
        let j = loop {
            let r = u16::from_le_bytes(random::<2>()) as usize;
            if r < 65536 - 65536 % (i + 1) {
                break r % (i + 1);
            }
        };
        out.swap(i, j);
    }
    String::from_utf8(out).unwrap()
}

/// An authenticator seed with its settings, from a bare base32 key or an
/// `otpauth://totp/...` link (what the QR code holds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotpSpec {
    pub secret: Vec<u8>,
    pub digits: u32,
    pub period: u64,
    pub algorithm: String,
}

pub fn parse_totp(input: &str) -> Result<TotpSpec> {
    let s = input.trim();
    let (mut secret, mut digits, mut period, mut algorithm) = (s.to_string(), 6, 30, "SHA1".to_string());
    if let Some(rest) = s.strip_prefix("otpauth://") {
        if !rest.to_lowercase().starts_with("totp/") {
            bail!("only time-based codes (totp) are supported");
        }
        let query = rest.split_once('?').map(|(_, q)| q).unwrap_or("");
        secret.clear();
        for pair in query.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let v = percent_decode(v);
            match k.to_lowercase().as_str() {
                "secret" => secret = v,
                "digits" => digits = v.parse().context("bad digits")?,
                "period" => period = v.parse().context("bad period")?,
                "algorithm" => algorithm = v.to_uppercase(),
                _ => {}
            }
        }
    }
    let secret = base32_decode(&secret)?;
    if secret.len() < 10 {
        bail!("that authenticator key is too short");
    }
    if !(6..=8).contains(&digits) || period == 0 || !matches!(algorithm.as_str(), "SHA1" | "SHA256" | "SHA512") {
        bail!("unsupported authenticator settings");
    }
    Ok(TotpSpec { secret, digits, period, algorithm })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn base32_decode(s: &str) -> Result<Vec<u8>> {
    let mut bits: u64 = 0;
    let mut n = 0;
    let mut out = vec![];
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '=') {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u64 - 'A' as u64,
            c @ '2'..='7' => c as u64 - '2' as u64 + 26,
            _ => bail!("that is not an authenticator key (base32)"),
        };
        bits = (bits << 5) | v;
        n += 5;
        if n >= 8 {
            out.push((bits >> (n - 8)) as u8);
            n -= 8;
            bits &= (1 << n) - 1;
        }
    }
    Ok(out)
}

fn hotp<M: Mac + KeyInit>(key: &[u8], counter: u64) -> Result<u32> {
    let mut mac = <M as KeyInit>::new_from_slice(key).map_err(|_| anyhow!("bad key"))?;
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[h.len() - 1] & 0x0f) as usize;
    Ok(u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]))
}

/// The code for `unix_time` (RFC 6238).
pub fn totp_at(spec: &TotpSpec, unix_time: u64) -> Result<String> {
    let counter = unix_time / spec.period;
    let v = match spec.algorithm.as_str() {
        "SHA256" => hotp::<Hmac<sha2::Sha256>>(&spec.secret, counter)?,
        "SHA512" => hotp::<Hmac<sha2::Sha512>>(&spec.secret, counter)?,
        _ => hotp::<Hmac<sha1::Sha1>>(&spec.secret, counter)?,
    };
    Ok(format!("{:0w$}", v % 10u32.pow(spec.digits), w = spec.digits as usize))
}

/// The current code, and the seconds it stays valid. When fewer than 4 seconds
/// are left it gives the next code, so the site does not reject a stale one.
pub fn totp_now(spec: &TotpSpec) -> Result<(String, u64)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let left = spec.period - now % spec.period;
    if left < 4 {
        tokio_free_sleep(left);
        let now = now + left;
        return Ok((totp_at(spec, now)?, spec.period));
    }
    Ok((totp_at(spec, now)?, left))
}

fn tokio_free_sleep(secs: u64) {
    std::thread::sleep(Duration::from_secs(secs) + Duration::from_millis(50));
}

/// Finds a one-time code in a text message or notification.
pub fn code_in_text(text: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:code|otp|pin|passcode|verification|verify|کوڈ)\D{0,40}?\b(\d{4,8})\b|\b(\d{4,8})\b\D{0,40}?(?:is your|code|otp)").unwrap()
    });
    RE.captures(text).and_then(|c| c.get(1).or(c.get(2))).map(|m| m.as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("seadive-vault-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("vault.sdv")
    }

    fn entry(name: &str, kind: Kind, secret: &str, sites: &[&str]) -> Entry {
        Entry {
            name: name.into(),
            kind,
            secret: secret.into(),
            username: None,
            sites: sites.iter().map(|s| s.to_string()).collect(),
            apps: vec![],
        }
    }

    #[test]
    fn rfc6238_vectors() {
        // RFC 6238 appendix B, SHA1, 8 digits.
        let spec =
            TotpSpec { secret: b"12345678901234567890".to_vec(), digits: 8, period: 30, algorithm: "SHA1".into() };
        assert_eq!(totp_at(&spec, 59).unwrap(), "94287082");
        assert_eq!(totp_at(&spec, 1111111109).unwrap(), "07081804");
        assert_eq!(totp_at(&spec, 2000000000).unwrap(), "69279037");
        let s256 = TotpSpec {
            secret: b"12345678901234567890123456789012".to_vec(),
            digits: 8,
            period: 30,
            algorithm: "SHA256".into(),
        };
        assert_eq!(totp_at(&s256, 59).unwrap(), "46119246");
    }

    #[test]
    fn otpauth_links_and_base32() {
        assert_eq!(base32_decode("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap(), b"12345678901234567890");
        let s = parse_totp("otpauth://totp/GitHub:me?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=GitHub&digits=6")
            .unwrap();
        assert_eq!(s.digits, 6);
        assert_eq!(totp_at(&s, 59).unwrap(), "287082");
        assert!(parse_totp("not a key!").is_err());
        assert!(parse_totp("otpauth://hotp/x?secret=GEZDGNBVGY3TQOJQ").is_err());
    }

    #[test]
    fn vault_round_trip_and_wrong_passphrase() {
        let p = tmp("rt");
        let mut v = Vault::create(&p, "blue river morning tea", true).unwrap();
        v.upsert(entry("github", Kind::Password, "hunter2-secret", &["github.com"])).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("hunter2"), "the value must not be stored in the clear");
        assert!(!text.contains("github"), "even names are encrypted");

        let mut v = Vault::load(&p).unwrap();
        assert!(!v.is_unlocked());
        assert!(v.unlock_with_passphrase("wrong words here", 0).is_err());
        // Spoken form: different case and punctuation still opens it.
        v.unlock_with_passphrase("Blue river, morning tea.", 0).unwrap();
        assert_eq!(v.find("GitHub password", Some(Kind::Password)).unwrap().unwrap().secret, "hunter2-secret");

        let mut v = Vault::load(&p).unwrap();
        v.unlock_with_device(0).unwrap();
        assert_eq!(v.list().unwrap().len(), 1);
        v.set_device_unlock(false).unwrap();
        let mut v = Vault::load(&p).unwrap();
        assert!(v.unlock_with_device(0).is_err());
    }

    #[test]
    fn unlock_window_expires() {
        let p = tmp("exp");
        let mut v = Vault::create(&p, "eight letters ok", false).unwrap();
        v.lock();
        v.unlock_with_passphrase("eight letters ok", 1).unwrap();
        assert!(v.is_unlocked());
        v.open.as_mut().unwrap().until = Some(Instant::now());
        assert!(!v.is_unlocked());
    }

    #[test]
    fn bindings_stop_look_alike_pages() {
        let e = entry("github", Kind::Password, "x", &["github.com"]);
        assert_eq!(binding(&e, Some("https://github.com/login"), None), Binding::Match);
        assert_eq!(binding(&e, Some("https://gist.github.com/"), None), Binding::Match);
        assert!(matches!(binding(&e, Some("https://github.com.evil.io/login"), None), Binding::Mismatch(_)));
        assert!(matches!(binding(&e, Some("https://githubb.com/login"), None), Binding::Mismatch(_)));
        assert!(matches!(binding(&e, Some("http://github.com/login"), None), Binding::Mismatch(_)));
        assert!(matches!(binding(&e, Some("https://evil.io/?u=https://github.com"), None), Binding::Mismatch(_)));
        assert!(matches!(binding(&e, None, Some("GitHub - Chrome")), Binding::Mismatch(_)));
        let mut app = entry("bank app", Kind::Pin, "1", &[]);
        app.apps = vec!["MyBank".into()];
        assert_eq!(binding(&app, None, Some("MyBank Desktop")), Binding::Match);
        for faked in [
            "MyBank - Google Chrome",
            "MyBank \u{2014} Mozilla Firefox",
            "MyBank - Personal - Microsoft\u{200b} Edge",
            "MyBank [chrome]",
        ] {
            assert!(matches!(binding(&app, None, Some(faked)), Binding::Mismatch(_)), "{faked}");
        }
        assert!(matches!(binding(&app, None, Some("Notepad")), Binding::Mismatch(_)));
        assert_eq!(binding(&entry("x", Kind::Pin, "1", &[]), None, None), Binding::Unbound);
        assert_eq!(host_of("https://user@WWW.GitHub.com:443/x"), Some("github.com".into()));
    }

    #[test]
    fn passwords_are_strong() {
        let a = generate_password(20);
        assert_eq!(a.len(), 20);
        assert!(a.chars().any(|c| c.is_ascii_digit()) && a.chars().any(|c| c.is_ascii_uppercase()));
        assert_ne!(a, generate_password(20));
    }

    #[test]
    fn codes_in_messages() {
        assert_eq!(code_in_text("Your GitHub verification code is 482913."), Some("482913".into()));
        assert_eq!(code_in_text("482913 is your Instagram code"), Some("482913".into()));
        assert_eq!(code_in_text("OTP: 5100 for your login"), Some("5100".into()));
        assert_eq!(code_in_text("Meeting at 1400 in room 2"), None);
    }

    #[test]
    fn debug_hides_values() {
        let e = entry("github", Kind::Password, "hunter2", &[]);
        assert!(!format!("{e:?}").contains("hunter2"));
    }
}
