//! Encrypted local Vault SQLite persistence (#4638); stores ciphertext, nonce, and metadata only.

use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Row, params};
use zeroize::Zeroizing;

use crate::Store;
use crate::audit::{AuditRecord, insert_audit};
use crate::error::{CoreError, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultItemRecord {
    pub id: String,
    pub name: String,
    pub category: String,
    pub env_var_name: Option<String>,
    pub username_or_hint: Option<String>,
    pub url_or_scope: Option<String>,
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub last4_preview: String,
    pub project_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone)]
pub struct VaultRedactionNeedle {
    pub label: String,
    pub value: Zeroizing<String>,
}

#[derive(Default)]
pub(crate) struct VaultRedactionCache(RwLock<(u64, Vec<VaultRedactionNeedle>)>);
static NEXT_REV: AtomicU64 = AtomicU64::new(1);

impl VaultRedactionCache {
    pub(crate) fn replace(&self, needles: Vec<VaultRedactionNeedle>) {
        let mut g = self.0.write().unwrap_or_else(|e| e.into_inner());
        g.0 = if needles.is_empty() {
            0
        } else {
            NEXT_REV.fetch_add(1, Ordering::Relaxed)
        };
        g.1 = needles;
    }
    pub(crate) fn snapshot(&self) -> (u64, Vec<VaultRedactionNeedle>) {
        let g = self.0.read().unwrap_or_else(|e| e.into_inner());
        (g.0, g.1.clone())
    }
}

fn row_of(r: &Row<'_>) -> rusqlite::Result<VaultItemRecord> {
    Ok(VaultItemRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        category: r.get(2)?,
        env_var_name: r.get(3)?,
        username_or_hint: r.get(4)?,
        url_or_scope: r.get(5)?,
        ciphertext: r.get(6)?,
        nonce: r.get(7)?,
        last4_preview: r.get(8)?,
        project_id: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
    })
}

const COLS: &str = "id,name,category,env_var_name,username_or_hint,url_or_scope,ciphertext,nonce,last4_preview,project_id,created_at,updated_at";

impl Store {
    fn query_vault(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<VaultItemRecord>> {
        let db = self.reader();
        let mut st = db.prepare(sql)?;
        let rows = st.query_map(p, row_of)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn list_vault_items(
        &self,
        cat: Option<&str>,
        proj: Option<&str>,
    ) -> Result<Vec<VaultItemRecord>> {
        self.query_vault(&format!("SELECT {COLS} FROM vault_items WHERE (?1 IS NULL OR category=?1) AND (?2 IS NULL OR project_id IS NULL OR project_id=?2) ORDER BY updated_at DESC, id DESC"), params![cat, proj])
    }

    pub fn get_vault_item(&self, id: &str) -> Result<VaultItemRecord> {
        let mut rows = self.query_vault(
            &format!("SELECT {COLS} FROM vault_items WHERE id=?1"),
            params![id],
        )?;
        rows.pop()
            .ok_or_else(|| CoreError::NotFound(format!("vault item {id}")))
    }

    pub fn list_vault_env_items(&self, proj: Option<&str>) -> Result<Vec<VaultItemRecord>> {
        self.query_vault(&format!("SELECT {COLS} FROM vault_items WHERE env_var_name IS NOT NULL AND env_var_name!='' AND category IN ('env_secret','api_token') AND (project_id IS NULL OR project_id=?1) ORDER BY CASE WHEN project_id IS NULL THEN 0 ELSE 1 END, updated_at ASC, id ASC"), params![proj])
    }

    pub fn upsert_vault_item(
        &self,
        r: &VaultItemRecord,
        audit: &AuditRecord,
        is_update: bool,
    ) -> Result<()> {
        let mut db = self.writer();
        let tx = db.transaction()?;
        insert_audit(&tx, audit)?;
        let sql = if is_update {
            "UPDATE vault_items SET name=?2,category=?3,env_var_name=?4,username_or_hint=?5,url_or_scope=?6,ciphertext=?7,nonce=?8,last4_preview=?9,project_id=?10,updated_at=?12 WHERE id=?1".to_owned()
        } else {
            format!(
                "INSERT INTO vault_items ({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)"
            )
        };
        if tx.execute(
            &sql,
            params![
                r.id,
                r.name,
                r.category,
                r.env_var_name,
                r.username_or_hint,
                r.url_or_scope,
                r.ciphertext,
                r.nonce,
                r.last4_preview,
                r.project_id,
                r.created_at,
                r.updated_at
            ],
        )? == 0
            && is_update
        {
            return Err(CoreError::NotFound(format!("vault item {}", r.id)));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_vault_item(&self, id: &str, audit: &AuditRecord) -> Result<bool> {
        let mut db = self.writer();
        let tx = db.transaction()?;
        let n = tx.execute("DELETE FROM vault_items WHERE id=?1", params![id])?;
        if n > 0 {
            insert_audit(&tx, audit)?;
        }
        tx.commit()?;
        Ok(n > 0)
    }

    pub fn set_vault_redaction_needles(&self, needles: Vec<VaultRedactionNeedle>) {
        self.vault_needles.replace(needles);
    }
    pub fn vault_redaction_needles(&self) -> (u64, Vec<VaultRedactionNeedle>) {
        self.vault_needles.snapshot()
    }
}
