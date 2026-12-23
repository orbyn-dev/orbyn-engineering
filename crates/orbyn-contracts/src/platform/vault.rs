//! 100% local encrypted Vault wire contracts (#4638).
//! List responses (`VaultItemSummary`) NEVER carry raw plaintext secret values.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroize;

wire_enum! {
pub enum VaultItemCategory {
    EnvSecret,
    ApiToken,
    Login,
    ContactInfo,
}
}

impl VaultItemCategory {
    const MAP: &[(Self, &str)] = &[
        (Self::EnvSecret, "env_secret"),
        (Self::ApiToken, "api_token"),
        (Self::Login, "login"),
        (Self::ContactInfo, "contact_info"),
    ];
    pub fn as_str(self) -> &'static str {
        Self::MAP.iter().find(|(c, _)| *c == self).unwrap().1
    }
    pub fn parse(value: &str) -> Option<Self> {
        Self::MAP.iter().find(|(_, s)| *s == value).map(|(c, _)| *c)
    }
}

wire_enum! {
pub enum VaultStorageBackend {
    Keychain,
    LocalKeyfile,
    Memory,
}
}

wire! {
pub struct VaultItemSummary {
    pub id: String,
    pub name: String,
    pub category: VaultItemCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub env_var_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub username_or_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub url_or_scope: Option<String>,
    pub masked_preview: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
pub struct VaultListResponse {
    pub items: Vec<VaultItemSummary>,
    pub backend: VaultStorageBackend,
    pub cipher: String,
}
}

macro_rules! vault_secret_struct {
    ($name:ident, [$($der:ident),*], { $($req:ident : $rty:ty),* }, { $($opt:ident : $oty:ty),* }, $drop_fn:expr) => {
        #[derive(Clone, PartialEq, Serialize, Deserialize, TS $(, $der)*)]
        #[ts(export, export_to = "../../../web/src/generated/")]
        pub struct $name {
            $(pub $req: $rty,)*
            $(#[serde(default)] #[ts(optional)] pub $opt: Option<$oty>,)*
        }
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
        impl Drop for $name {
            fn drop(&mut self) {
                let clear: fn(&mut Self) = $drop_fn;
                clear(self);
            }
        }
    };
}

vault_secret_struct!(
    VaultCreateItemInput, [],
    { name: String, category: VaultItemCategory, secret_value: String },
    { env_var_name: String, username_or_hint: String, url_or_scope: String, project_id: String },
    |s| s.secret_value.zeroize()
);
vault_secret_struct!(
    VaultUpdateItemInput, [Default],
    {},
    { name: String, category: VaultItemCategory, secret_value: String, env_var_name: String, username_or_hint: String, url_or_scope: String, project_id: String },
    |s| if let Some(v) = s.secret_value.as_mut() { v.zeroize(); }
);
vault_secret_struct!(
    VaultRevealResponse, [],
    { id: String, secret_value: String }, {},
    |s| s.secret_value.zeroize()
);
