//! Unified protected-app blocklist shared across Computer Use capture, store grants,
//! desktop preview masking, and Snap Shot exclusions.

const PROTECTED_EXACT_LEAVES: &[&str] = &["passwords", "keychain", "keeper", "exodus"];
const PROTECTED_WHOLE_WORDS: &[&str] = &["bank", "banking", "wallet", "keychain"];

// Pipe-delimited canonical lowercase markers for password managers, OS auth prompts,
// crypto wallets, and financial/banking apps.
const PROTECTED_SUBSTRINGS: &str = concat!(
    "com.apple.keychainaccess|keychainaccess|com.apple.passwords|",
    "com.agilebits.onepassword|com.1password|1password|onepassword|",
    "com.bitwarden|bitwarden|org.keepassxc.keepassxc|keepassxc|keepass|",
    "com.dashlane|dashlane|com.lastpass|lastpass|in.sinew.enpass|enpass|",
    "com.keepersecurity|keepersecurity|keeperpassword|keepervault|",
    "ch.protonmail.pass|me.proton.pass|protonpass|com.siber.roboform|roboform|",
    "com.apple.securityagent|securityagent|com.apple.localauthentication|localauthentication|",
    "com.apple.coreservicesuiagent|coreservicesuiagent|authhost|",
    "consent.exe|credentialuibroker|polkit|policykit|",
    "coinbase|metamask|com.ledger.live|ledgerlive|trezor|",
    "com.exodus|com.electron.exodus|exoduswallet|electrum|",
    "sparrowwallet|wasabiwallet|atomicwallet|trustwallet|com.wallet.crypto.trustapp|",
    "rabbywallet|com.debank.rabby|solflare|keplr|myetherwallet|bitboxapp|",
    "monerowallet|monero-wallet|org.bitcoincore|bitcoincore|com.apple.wallet|",
    "app.phantom|phantomwallet|io.iohk.daedalus|",
    "com.chase|jpmorgan|wellsfargo|bankofamerica|citibank|capitalone|",
    "americanexpress|com.paypal|revolut|schwab|fidelity|vanguard|robinhood",
);

fn matches_builtin(raw: &str) -> bool {
    let lower = raw
        .trim()
        .trim_end_matches(['/', '\\'])
        .trim()
        .to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    let trimmed = compact.trim_end_matches(['/', '\\']);
    let path_leaf = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches(".app")
        .trim_end_matches(".exe");
    let dot_leaf = path_leaf.rsplit('.').next().unwrap_or(path_leaf);

    PROTECTED_EXACT_LEAVES.contains(&path_leaf)
        || PROTECTED_EXACT_LEAVES.contains(&dot_leaf)
        || PROTECTED_SUBSTRINGS
            .split('|')
            .any(|m| lower.contains(m) || trimmed.contains(m))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| PROTECTED_WHOLE_WORDS.contains(&tok))
}

/// Returns `true` when `app_id` or `app_name` identifies a protected password manager, OS
/// authentication prompt, crypto wallet, banking/financial app, or a case-insensitive exact match
/// in `user_excluded`.
pub fn is_protected_app(app_id: &str, app_name: &str, user_excluded: &[String]) -> bool {
    let id = app_id.trim();
    let name = app_name.trim();
    if user_excluded.iter().any(|entry| {
        let candidate = entry.trim();
        !candidate.is_empty()
            && ((!id.is_empty() && candidate.eq_ignore_ascii_case(id))
                || (!name.is_empty() && candidate.eq_ignore_ascii_case(name)))
    }) {
        return true;
    }
    matches_builtin(id) || matches_builtin(name)
}

#[cfg(test)]
mod tests {
    use super::is_protected_app;

    #[test]
    fn blocks_password_managers_os_auth_prompts_wallets_and_banks() {
        let protected = concat!(
            "com.1password.1password|com.agilebits.onepassword7|/Applications/1Password.app|",
            "1Password|com.apple.keychainaccess|Keychain Access|com.apple.Passwords|",
            "/Applications/Passwords.app/|Passwords|com.bitwarden.desktop|Bitwarden|",
            "org.keepassxc.keepassxc|KeePassXC|KeePass|in.sinew.enpass|Enpass|",
            "com.keepersecurity.passwordmanager|Keeper|ch.protonmail.pass|Proton Pass|",
            "com.siber.roboform|RoboForm|com.lastpass.LastPass|LastPass|",
            "com.dashlane.Dashlane|Dashlane|com.apple.SecurityAgent|SecurityAgent|",
            "com.apple.LocalAuthentication.UIAgent|LocalAuthentication|com.apple.AuthHost|",
            "AuthHost|consent.exe|CredentialUIBroker.exe|CredentialUIBroker|",
            "polkit-gnome-authentication-agent-1|com.ledger.live|Ledger Live|",
            "io.trezor.TrezorSuite|Trezor Suite|com.electron.exodus|Exodus|MetaMask|",
            "Coinbase|Electrum|Phantom Wallet|com.chase.banking|Chase Banking|My Bank",
        );
        for raw in protected.split('|') {
            assert!(is_protected_app(raw, "", &[]), "app_id not blocked: {raw}");
            assert!(
                is_protected_app("", raw, &[]),
                "app_name not blocked: {raw}"
            );
        }
    }

    #[test]
    fn avoids_false_positives_and_enforces_user_excluded_matching() {
        for (app_id, app_name) in [
            ("com.microsoft.VSCode", "Visual Studio Code"),
            ("com.example.MemoryBank", "MemoryBank"),
            ("com.example.timekeeper", "Timekeeper"),
            ("com.axosoft.gitkraken", "GitKraken"),
            ("com.apple.Safari", "Safari"),
            ("com.apple.Notes", "Notes"),
            ("com.kinqsradio.orbyn.engineering", "Orbyn Engineering"),
            ("", ""),
        ] {
            assert!(
                !is_protected_app(app_id, app_name, &[]),
                "false positive: ({app_id:?}, {app_name:?})"
            );
        }
        let excluded = vec![
            "com.example.secret".into(),
            "Private App".into(),
            " ".into(),
        ];
        assert!(is_protected_app("COM.EXAMPLE.SECRET", "Other", &excluded));
        assert!(is_protected_app("other.id", "private app", &excluded));
        assert!(!is_protected_app("other.id", "SECRET", &excluded));
        assert!(!is_protected_app("", "", &excluded));
        assert!(is_protected_app(
            "com.1password.1password",
            "1Password",
            &excluded
        ));
    }
}
