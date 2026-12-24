//! Unified protected-app blocklist shared across Computer Use capture, store grants,
//! desktop preview masking, and Snap Shot exclusions.

struct Rules(
    &'static [&'static str],
    &'static str,
    &'static [&'static str],
);

// Password managers and OS auth prompts (used for credential/policy/grant checks and capture).
const CREDENTIAL: Rules = Rules(
    &["passwords", "keychain", "keeper"],
    concat!(
        "com.apple.keychainaccess|keychainaccess|com.apple.passwords|",
        "com.agilebits.onepassword|com.1password|1password|onepassword|",
        "com.bitwarden|bitwarden|org.keepassxc.keepassxc|keepassxc|keepass|",
        "com.dashlane|dashlane|com.lastpass|lastpass|in.sinew.enpass|enpass|",
        "com.keepersecurity|keepersecurity|keeperpassword|keepervault|keeperfill|keeperdesktop|",
        "ch.protonmail.pass|me.proton.pass|protonpass|com.siber.roboform|roboform|",
        "com.apple.securityagent|securityagent|com.apple.localauthentication|localauthentication|",
        "com.apple.coreservicesuiagent|coreservicesuiagent|authhost|",
        "consent.exe|credentialuibroker|polkit|policykit",
    ),
    &["keychain", "keeper"],
);

// Additional crypto-wallet and financial/banking rules applied only to screen/preview capture.
const FINANCIAL: Rules = Rules(
    &["exodus"],
    concat!(
        "coinbase|metamask|com.ledger.live|ledgerlive|trezor|",
        "com.exodus|com.electron.exodus|exoduswallet|electrum|",
        "sparrowwallet|wasabiwallet|atomicwallet|trustwallet|com.wallet.crypto.trustapp|",
        "rabbywallet|com.debank.rabby|solflare|keplr|myetherwallet|bitboxapp|",
        "monerowallet|monero-wallet|org.bitcoincore|bitcoincore|com.apple.wallet|",
        "app.phantom|phantomwallet|io.iohk.daedalus|",
        "com.chase|jpmorgan|wellsfargo|bankofamerica|citibank|capitalone|",
        "americanexpress|com.paypal|revolut|schwab|fidelity|vanguard|robinhood",
    ),
    &["bank", "banking", "wallet"],
);

fn matches_rules(raw: &str, rules: &Rules) -> bool {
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
    let leaf = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches(".app")
        .trim_end_matches(".exe");
    let dot = leaf.rsplit('.').next().unwrap_or(leaf);
    let has_sub = rules
        .1
        .split('|')
        .any(|m| lower.contains(m) || trimmed.contains(m));
    let has_word = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| rules.2.contains(&t));
    rules.0.contains(&leaf) || rules.0.contains(&dot) || has_sub || has_word
}

/// Returns `true` when `app_id` or `app_name` identifies a password manager, OS auth prompt, or
/// exact case-insensitive entry in `user_excluded`. Excludes generic banking/wallet words so
/// free-form text/window-title checks (`policy.rs`, `risk/mod.rs`) do not false-positive.
pub fn is_protected_credential_app(app_id: &str, app_name: &str, user_excluded: &[String]) -> bool {
    let (id, name) = (app_id.trim(), app_name.trim());
    let excluded = user_excluded.iter().any(|entry| {
        let c = entry.trim();
        !c.is_empty()
            && ((!id.is_empty() && c.eq_ignore_ascii_case(id))
                || (!name.is_empty() && c.eq_ignore_ascii_case(name)))
    });
    excluded || matches_rules(id, &CREDENTIAL) || matches_rules(name, &CREDENTIAL)
}

/// Returns `true` when `app_id` or `app_name` should be excluded from screen/preview capture:
/// all credential/auth apps (`is_protected_credential_app`) plus crypto wallets and banking apps.
pub fn is_protected_app(app_id: &str, app_name: &str, user_excluded: &[String]) -> bool {
    is_protected_credential_app(app_id, app_name, user_excluded)
        || matches_rules(app_id, &FINANCIAL)
        || matches_rules(app_name, &FINANCIAL)
}

#[cfg(test)]
mod tests {
    use super::{is_protected_app, is_protected_credential_app};

    #[test]
    fn blocks_credential_apps_on_both_and_financial_apps_on_capture_only() {
        let cred =
            |s| is_protected_credential_app(s, "", &[]) && is_protected_credential_app("", s, &[]);
        let cap = |s| is_protected_app(s, "", &[]) && is_protected_app("", s, &[]);
        let credential = concat!(
            "com.1password.1password|com.agilebits.onepassword7|/Applications/1Password.app|1Password|",
            "com.apple.keychainaccess|Keychain Access|com.apple.Passwords|/Applications/Passwords.app/|",
            "Passwords|com.bitwarden.desktop|Bitwarden|org.keepassxc.keepassxc|KeePassXC|KeePass|",
            "in.sinew.enpass|Enpass|com.keepersecurity.passwordmanager|Keeper|Keeper Desktop|KeeperFill|",
            "ch.protonmail.pass|Proton Pass|com.siber.roboform|RoboForm|com.lastpass.LastPass|LastPass|",
            "com.dashlane.Dashlane|Dashlane|com.apple.SecurityAgent|SecurityAgent|",
            "com.apple.LocalAuthentication.UIAgent|LocalAuthentication|com.apple.AuthHost|AuthHost|",
            "consent.exe|CredentialUIBroker.exe|CredentialUIBroker|polkit-gnome-authentication-agent-1",
        );
        for raw in credential.split('|') {
            assert!(cred(raw) && cap(raw), "credential app not blocked: {raw}");
        }
        let capture_only = concat!(
            "com.ledger.live|Ledger Live|io.trezor.TrezorSuite|Trezor Suite|com.electron.exodus|Exodus|",
            "MetaMask|Coinbase|Electrum|Phantom Wallet|com.chase.banking|Chase Banking|My Bank",
        );
        for raw in capture_only.split('|') {
            assert!(cap(raw), "capture app not blocked: {raw}");
        }
        for txt in [
            "high fidelity audio",
            "bank_parser.rs — Visual Studio Code",
            "wallet-service",
        ] {
            assert!(!is_protected_credential_app(txt, "", &[]), "cred fp: {txt}");
            assert!(!is_protected_credential_app("", txt, &[]), "cred fp: {txt}");
        }
    }

    #[test]
    fn avoids_false_positives_and_enforces_user_excluded_matching() {
        for (id, name) in [
            ("com.microsoft.VSCode", "Visual Studio Code"),
            ("com.example.MemoryBank", "MemoryBank"),
            ("com.example.timekeeper", "Timekeeper"),
            ("com.example.bookkeeper", "Bookkeeper"),
            ("com.axosoft.gitkraken", "GitKraken"),
            ("com.apple.Safari", "Safari"),
            ("com.kinqsradio.orbyn.engineering", "Orbyn Engineering"),
            ("", ""),
        ] {
            assert!(
                !is_protected_app(id, name, &[]) && !is_protected_credential_app(id, name, &[]),
                "fp: {id}/{name}"
            );
        }
        let ex: Vec<String> = ["com.example.secret", "Private App", " "]
            .map(str::to_owned)
            .into();
        assert!(is_protected_credential_app("COM.EXAMPLE.SECRET", "X", &ex));
        assert!(is_protected_app("other.id", "private app", &ex));
        assert!(!is_protected_app("other.id", "SECRET", &ex));
        assert!(!is_protected_credential_app("", "", &ex));
    }
}
