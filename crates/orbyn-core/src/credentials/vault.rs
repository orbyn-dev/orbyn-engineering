//! 100% local encrypted Vault (#4638): XChaCha20-Poly1305 AEAD over SQLite with a 32-byte
//! master key in OS Keychain (falling back to a `0600` local keyfile or in-memory test provider).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use orbyn_contracts::{
    VaultCreateItemInput, VaultItemCategory, VaultItemSummary, VaultListResponse,
    VaultRevealResponse, VaultStorageBackend, VaultUpdateItemInput,
};
use serde_json::json;
use zeroize::Zeroizing;

use super::backend::{Failure, SecretBackend};
use super::{EnvSecret, KeyProblem, check_key_name};
use crate::error::{CoreError, Result};
use crate::store::{AuditRecord, Store, VaultItemRecord, VaultRedactionNeedle};
use crate::util::{new_id, now};

pub const VAULT_DEV_SERVICE: &str = "app.orbyn.engineering.local-vault.dev";
const ACCOUNT: &str = "master-key-v1";
const CIPHER: &str = "XChaCha20-Poly1305";

pub const fn default_vault_service() -> &'static str {
    if cfg!(debug_assertions) {
        VAULT_DEV_SERVICE
    } else {
        "app.orbyn.engineering.local-vault"
    }
}

pub trait VaultKeyProvider: Send + Sync {
    fn load_or_create_master_key(&self) -> Result<(Zeroizing<[u8; 32]>, VaultStorageBackend)>;
    fn backend_kind(&self) -> VaultStorageBackend;
    fn clear_cached_key(&self) {}
}

fn err_int(m: &str) -> CoreError {
    CoreError::Internal(m.into())
}

fn rand_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| CoreError::Internal(format!("RNG failed: {e}")))?;
    Ok(b)
}

fn key32(bytes: &[u8], msg: &str) -> Result<Zeroizing<[u8; 32]>> {
    let k: [u8; 32] = bytes.try_into().map_err(|_| err_int(msg))?;
    Ok(Zeroizing::new(k))
}

fn write_0600(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    #[cfg(unix)]
    let _ = std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600));
    Ok(())
}

pub struct KeychainOrFileKeyProvider {
    backend: Arc<dyn SecretBackend>,
    service: String,
    keyfile_path: PathBuf,
    cached: Mutex<Option<(Zeroizing<[u8; 32]>, VaultStorageBackend)>>,
}

impl KeychainOrFileKeyProvider {
    pub fn new(
        backend: Arc<dyn SecretBackend>,
        service: impl Into<String>,
        keyfile_path: PathBuf,
    ) -> Self {
        Self {
            backend,
            service: service.into(),
            keyfile_path,
            cached: Mutex::new(None),
        }
    }

    fn keyfile(&self) -> Result<Zeroizing<[u8; 32]>> {
        if self.keyfile_path.exists() {
            let raw = Zeroizing::new(std::fs::read(&self.keyfile_path)?);
            return key32(raw.as_slice(), "Vault keyfile corrupted.");
        }
        let k = Zeroizing::new(rand_bytes::<32>()?);
        write_0600(&self.keyfile_path, k.as_ref())?;
        Ok(k)
    }

    fn on_err(&self, err: Failure) -> Result<(Zeroizing<[u8; 32]>, VaultStorageBackend)> {
        match err {
            Failure::Unusable => Ok((self.keyfile()?, VaultStorageBackend::LocalKeyfile)),
            Failure::Blocked => Err(CoreError::Refused {
                status: 409,
                code: "keychain_blocked",
                message: "OS Keychain is locked or denied access to the local Vault key.".into(),
                detail: serde_json::Value::Null,
            }),
            Failure::Other => Err(err_int(
                "OS Keychain failed accessing the Vault master key.",
            )),
        }
    }
}

impl VaultKeyProvider for KeychainOrFileKeyProvider {
    fn load_or_create_master_key(&self) -> Result<(Zeroizing<[u8; 32]>, VaultStorageBackend)> {
        let mut g = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((ref k, b)) = *g {
            return Ok((Zeroizing::new(**k), b));
        }
        let res = match self.backend.get(&self.service, ACCOUNT) {
            Ok(Some(b)) => (
                key32(b.as_slice(), "Keychain key corrupted.")?,
                VaultStorageBackend::Keychain,
            ),
            Ok(None) => {
                let k = Zeroizing::new(rand_bytes::<32>()?);
                match self.backend.set(&self.service, ACCOUNT, k.as_ref()) {
                    Ok(()) => (k, VaultStorageBackend::Keychain),
                    Err(e) => self.on_err(e)?,
                }
            }
            Err(e) => self.on_err(e)?,
        };
        *g = Some((Zeroizing::new(*res.0), res.1));
        Ok(res)
    }

    fn backend_kind(&self) -> VaultStorageBackend {
        if let Some((_, k)) = *self.cached.lock().unwrap_or_else(|e| e.into_inner()) {
            return k;
        }
        match self.backend.get(&self.service, ACCOUNT) {
            Ok(_) | Err(Failure::Blocked | Failure::Other) => VaultStorageBackend::Keychain,
            Err(Failure::Unusable) => VaultStorageBackend::LocalKeyfile,
        }
    }

    fn clear_cached_key(&self) {
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[derive(Default)]
pub struct MemoryVaultKeyProvider(Mutex<Option<Zeroizing<[u8; 32]>>>);
impl MemoryVaultKeyProvider {
    pub fn new() -> Self {
        Self::default()
    }
}

impl VaultKeyProvider for MemoryVaultKeyProvider {
    fn load_or_create_master_key(&self) -> Result<(Zeroizing<[u8; 32]>, VaultStorageBackend)> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(Zeroizing::new(rand_bytes::<32>()?));
        }
        Ok((
            Zeroizing::new(**g.as_ref().unwrap()),
            VaultStorageBackend::Memory,
        ))
    }
    fn backend_kind(&self) -> VaultStorageBackend {
        VaultStorageBackend::Memory
    }
    fn clear_cached_key(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn aad_for(id: &str, cat: VaultItemCategory) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + id.len());
    for p in [
        b"orbyn/local-vault/v1".as_slice(),
        id.as_bytes(),
        cat.as_str().as_bytes(),
    ] {
        out.extend_from_slice(&(p.len() as u64).to_be_bytes());
        out.extend_from_slice(p);
    }
    out
}

pub(crate) fn encrypt_secret(
    key: &[u8; 32],
    id: &str,
    cat: VaultItemCategory,
    pt: &str,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let (nonce, aad) = (rand_bytes::<24>()?, aad_for(id, cat));
    let ct = XChaCha20Poly1305::new(key.into())
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: pt.as_bytes(),
                aad: &aad,
            },
        )
        .map_err(|_| err_int("Vault encryption failed."))?;
    Ok((ct, nonce.to_vec()))
}

pub(crate) fn decrypt_secret(
    key: &[u8; 32],
    id: &str,
    cat: VaultItemCategory,
    nonce: &[u8],
    ct: &[u8],
) -> Result<Zeroizing<String>> {
    let n: [u8; 24] = nonce
        .try_into()
        .map_err(|_| err_int("Invalid Vault nonce length."))?;
    let aad = aad_for(id, cat);
    let raw = Zeroizing::new(
        XChaCha20Poly1305::new(key.into())
            .decrypt(&XNonce::from(n), Payload { msg: ct, aad: &aad })
            .map_err(|_| err_int("Vault decryption failed (wrong key or tampered data)."))?,
    );
    Ok(Zeroizing::new(
        String::from_utf8(raw.to_vec()).map_err(|_| err_int("Invalid Vault UTF-8."))?,
    ))
}

pub(crate) fn format_masked_preview(secret: &str) -> String {
    let c: Vec<char> = secret.chars().collect();
    if c.len() >= 8 {
        format!("••••{}", c[c.len() - 4..].iter().collect::<String>())
    } else {
        "••••".into()
    }
}

fn text(f: &str, raw: &str, max: usize) -> Result<String> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > max || t.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!(
            "{f}: use 1 to {max} printable characters."
        )));
    }
    Ok(t.into())
}

fn opt(f: &str, raw: Option<&str>) -> Result<Option<String>> {
    raw.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| text(f, t, 256))
        .transpose()
}

fn env_name(raw: Option<&str>) -> Result<Option<String>> {
    let Some(t) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    check_key_name(t).map_err(|problem| match problem {
        KeyProblem::Malformed => {
            CoreError::Invalid("env_var_name: use an uppercase POSIX identifier.".into())
        }
        KeyProblem::Refused => {
            CoreError::Invalid("env_var_name: that variable name or prefix is reserved.".into())
        }
    })?;
    Ok(Some(t.into()))
}

fn check_sec(s: &str) -> Result<()> {
    if s.is_empty() || s.len() > 16 * 1024 || s.contains('\0') {
        return Err(CoreError::Invalid(
            "secret_value: use 1 to 16384 non-NUL bytes.".into(),
        ));
    }
    Ok(())
}

fn cat_of(raw: &str) -> Result<VaultItemCategory> {
    VaultItemCategory::parse(raw)
        .ok_or_else(|| CoreError::Internal(format!("unknown category: {raw}")))
}

fn summary(r: VaultItemRecord) -> Result<VaultItemSummary> {
    Ok(VaultItemSummary {
        id: r.id,
        name: r.name,
        category: cat_of(&r.category)?,
        env_var_name: r.env_var_name,
        username_or_hint: r.username_or_hint,
        url_or_scope: r.url_or_scope,
        masked_preview: r.last4_preview,
        project_id: r.project_id,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

fn audit(actor: &str, action: &str, target: &str, detail: serde_json::Value) -> AuditRecord {
    AuditRecord {
        actor: actor.into(),
        action: action.into(),
        target: target.into(),
        decision: None,
        source: "person".into(),
        thread_id: None,
        run_id: None,
        detail,
    }
}

pub struct VaultService {
    store: Arc<Store>,
    keys: Arc<dyn VaultKeyProvider>,
}

impl VaultService {
    pub fn new(store: Arc<Store>, keys: Arc<dyn VaultKeyProvider>) -> Self {
        Self { store, keys }
    }

    fn open(&self, k: &[u8; 32], r: &VaultItemRecord) -> Result<Zeroizing<String>> {
        decrypt_secret(k, &r.id, cat_of(&r.category)?, &r.nonce, &r.ciphertext)
    }

    pub fn list(
        &self,
        cat: Option<VaultItemCategory>,
        proj: Option<&str>,
    ) -> Result<VaultListResponse> {
        Ok(VaultListResponse {
            items: self
                .store
                .list_vault_items(cat.map(VaultItemCategory::as_str), proj)?
                .into_iter()
                .map(summary)
                .collect::<Result<Vec<_>>>()?,
            backend: self.keys.backend_kind(),
            cipher: CIPHER.into(),
        })
    }

    pub fn create(&self, actor: &str, i: &VaultCreateItemInput) -> Result<VaultItemSummary> {
        if self.store.list_vault_items(None, None)?.len() >= 500 {
            return Err(CoreError::Invalid("Vault holds at most 500 items.".into()));
        }
        check_sec(&i.secret_value)?;
        let (name, env) = (
            text("name", &i.name, 120)?,
            env_name(i.env_var_name.as_deref())?,
        );
        let ((k, _), id, ts) = (self.keys.load_or_create_master_key()?, new_id(), now());
        let (ciphertext, nonce) = encrypt_secret(&k, &id, i.category, &i.secret_value)?;
        let rec = VaultItemRecord {
            id: id.clone(),
            name,
            category: i.category.as_str().into(),
            env_var_name: env.clone(),
            username_or_hint: opt("username_or_hint", i.username_or_hint.as_deref())?,
            url_or_scope: opt("url_or_scope", i.url_or_scope.as_deref())?,
            ciphertext,
            nonce,
            last4_preview: format_masked_preview(&i.secret_value),
            project_id: opt("project_id", i.project_id.as_deref())?,
            created_at: ts.clone(),
            updated_at: ts,
        };
        let d = json!({"category": i.category.as_str(), "has_env_var": env.is_some()});
        self.store
            .upsert_vault_item(&rec, &audit(actor, "vault.create", &id, d), false)?;
        let _ = self.sync_redaction_needles();
        summary(rec)
    }

    pub fn update(
        &self,
        actor: &str,
        id: &str,
        i: &VaultUpdateItemInput,
    ) -> Result<VaultItemSummary> {
        let mut r = self.store.get_vault_item(id)?;
        let old_cat = cat_of(&r.category)?;
        let cat = i.category.unwrap_or(old_cat);
        if let Some(v) = i.name.as_deref() {
            r.name = text("name", v, 120)?;
        }
        if let Some(v) = i.env_var_name.as_deref() {
            r.env_var_name = env_name(Some(v))?;
        }
        for (dst, src, f) in [
            (
                &mut r.username_or_hint,
                i.username_or_hint.as_deref(),
                "username_or_hint",
            ),
            (
                &mut r.url_or_scope,
                i.url_or_scope.as_deref(),
                "url_or_scope",
            ),
            (&mut r.project_id, i.project_id.as_deref(), "project_id"),
        ] {
            if let Some(v) = src {
                *dst = opt(f, Some(v))?;
            }
        }
        let rot = i.secret_value.as_deref().filter(|v| !v.is_empty());
        if rot.is_some() || cat != old_cat {
            let (k, _) = self.keys.load_or_create_master_key()?;
            if let Some(sec) = rot {
                check_sec(sec)?;
                (r.ciphertext, r.nonce) = encrypt_secret(&k, id, cat, sec)?;
                r.last4_preview = format_masked_preview(sec);
            } else {
                let pt = self.open(&k, &r)?;
                (r.ciphertext, r.nonce) = encrypt_secret(&k, id, cat, &pt)?;
            }
        }
        r.category = cat.as_str().into();
        r.updated_at = now();
        let detail = json!({ "category": cat.as_str(), "secret_rotated": rot.is_some() });
        self.store
            .upsert_vault_item(&r, &audit(actor, "vault.update", id, detail), true)?;
        let _ = self.sync_redaction_needles();
        summary(r)
    }

    pub fn delete(&self, actor: &str, id: &str) -> Result<bool> {
        let ok = self
            .store
            .delete_vault_item(id, &audit(actor, "vault.delete", id, json!({})))?;
        if ok && let Err(error) = self.sync_redaction_needles() {
            tracing::warn!(%error, "could not refresh redaction needles after vault delete");
        }
        Ok(ok)
    }

    pub fn reveal(&self, actor: &str, id: &str) -> Result<VaultRevealResponse> {
        let r = self.store.get_vault_item(id)?;
        let d = json!({ "category": cat_of(&r.category)?.as_str() });
        self.store
            .append_audit(&audit(actor, "vault.reveal", id, d))?;
        let (k, _) = self.keys.load_or_create_master_key()?;
        Ok(VaultRevealResponse {
            id: r.id.clone(),
            secret_value: self.open(&k, &r)?.to_string(),
        })
    }

    pub fn clear_cached_key(&self) {
        self.keys.clear_cached_key();
    }

    pub fn runtime_env_keys(&self, proj: Option<&str>) -> Result<Vec<String>> {
        let mut keys = Vec::new();
        for r in self.store.list_vault_env_items(proj)? {
            if let Some(k) = r.env_var_name.filter(|k| check_key_name(k).is_ok())
                && !keys.contains(&k)
            {
                keys.push(k);
            }
        }
        Ok(keys)
    }

    pub fn resolve_runtime_env(&self, proj: Option<&str>) -> Result<Vec<EnvSecret>> {
        let rows = self.store.list_vault_env_items(proj)?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let (k, _) = self.keys.load_or_create_master_key()?;
        let mut out: Vec<EnvSecret> = Vec::new();
        for r in rows {
            if let Some(key_name) = r.env_var_name.as_deref()
                && check_key_name(key_name).is_ok()
            {
                let val = self.open(&k, &r)?;
                out.retain(|e| e.key != key_name);
                out.push(EnvSecret::new(key_name.into(), val));
            }
        }
        Ok(out)
    }

    pub fn resolve_vault_reference(
        &self,
        r: &str,
        proj: Option<&str>,
    ) -> Result<Option<Zeroizing<String>>> {
        let Some(k) = r.strip_prefix("vault://") else {
            return Ok(None);
        };
        Ok(self
            .resolve_runtime_env(proj)?
            .into_iter()
            .find(|e| e.key == k)
            .map(|e| Zeroizing::new(e.expose().into())))
    }

    /// Validates `vault://KEY` without echoing raw input; returns `None` for plain values.
    pub fn parse_vault_ref(raw: &str) -> Result<Option<&str>> {
        let msg = "Invalid vault reference; expected vault://UPPER_SNAKE_KEY.";
        let Some(k) = raw.strip_prefix("vault://") else {
            return Ok(None);
        };
        check_key_name(k).map_err(|_| CoreError::Invalid(msg.into()))?;
        Ok(Some(k))
    }

    /// Resolves `vault://KEY` from Vault (fails closed if invalid/missing); passes plain values through.
    pub fn resolve_env_value(&self, raw: &str, proj: Option<&str>) -> Result<Zeroizing<String>> {
        let Some(k) = Self::parse_vault_ref(raw)? else {
            return Ok(Zeroizing::new(raw.into()));
        };
        let miss = || CoreError::Invalid(format!("Vault secret `{k}` was not found."));
        self.resolve_vault_reference(raw, proj)?.ok_or_else(miss)
    }

    pub fn sync_redaction_needles(&self) -> Result<usize> {
        let has_items: bool =
            self.store
                .reader()
                .query_row("SELECT EXISTS(SELECT 1 FROM vault_items)", [], |r| r.get(0))?;
        if !has_items {
            self.store.set_vault_redaction_needles(Vec::new());
            return Ok(0);
        }
        let rows = self.store.list_vault_items(None, None)?;
        let (k, _) = self.keys.load_or_create_master_key()?;
        let needles: Vec<_> = rows.into_iter().filter_map(|r| {
            self.open(&k, &r).map(|value| VaultRedactionNeedle { label: r.env_var_name.unwrap_or(r.name), value })
                .map_err(|error| tracing::warn!(item_id = %r.id, %error, "skipping unreadable vault item"))
                .ok()
        }).collect();
        let n = needles.len();
        self.store.set_vault_redaction_needles(needles);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn env_name_distinguishes_malformed_and_reserved_errors() {
        let check = |err: CoreError, want: &str| {
            assert!(
                matches!(&err, CoreError::Invalid(m) if m == want),
                "{err:?}"
            );
        };
        let bad = "env_var_name: use an uppercase POSIX identifier.";
        let res = "env_var_name: that variable name or prefix is reserved.";
        check(env_name(Some("bad key")).unwrap_err(), bad);
        check(env_name(Some("ORBYN_TEST_KEY")).unwrap_err(), res);
        assert_eq!(
            env_name(Some("MY_API_KEY")).unwrap().as_deref(),
            Some("MY_API_KEY")
        );

        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e").unwrap());
        let vault = VaultService::new(store, Arc::new(MemoryVaultKeyProvider::new()));
        let mk = |env: &str| VaultCreateItemInput {
            name: "Test Key".into(),
            category: VaultItemCategory::EnvSecret,
            secret_value: "sk-live-secret-1234".into(),
            env_var_name: Some(env.into()),
            username_or_hint: None,
            url_or_scope: None,
            project_id: None,
        };
        check(vault.create("person", &mk("bad key")).unwrap_err(), bad);
        check(
            vault.create("person", &mk("ORBYN_TEST_KEY")).unwrap_err(),
            res,
        );
        vault.create("person", &mk("MY_KEY")).unwrap();
        let r = |v| vault.resolve_env_value(v, None);
        assert_eq!(r("plain").unwrap().as_str(), "plain");
        assert_eq!(r("vault://MY_KEY").unwrap().as_str(), "sk-live-secret-1234");
        assert!(matches!(r("vault://MISSING"), Err(CoreError::Invalid(_))));
        let bad = r("vault://sk-secret-leak bad").unwrap_err();
        assert!(matches!(&bad, CoreError::Invalid(m) if !m.contains("sk-secret-leak")));
    }
}
