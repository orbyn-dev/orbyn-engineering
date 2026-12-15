use super::ops::parse_grep;
use super::scope_guard::{inside, open_inside};
use crate::governance::approvals::WriteScope;

#[cfg(unix)]
#[test]
fn read_open_rejects_a_fifo_without_waiting_for_a_writer() {
    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    let fifo = root.join("image.png");
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: name owns a NUL-terminated path for the duration of mkfifo.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let scope = WriteScope {
        checkout: root.clone(),
        engine_cwd: root,
        excluded: Vec::new(),
        data_dir: None,
    };
    assert!(open_inside(&scope, "image.png", &fifo).is_err());
}

#[test]
fn grep_fields_keep_colons_in_paths_and_text() {
    let hits = parse_grep(b"a:b.rs\x007\x00let x: u8\nc.rs\x001\x00y\n");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].path, "a:b.rs");
    assert_eq!(hits[0].line, 7);
    assert_eq!(hits[0].text, "let x: u8");
}

#[test]
fn git_metadata_is_out_of_reach() {
    let dir = crate::testing::TempDir::new();
    let scope = WriteScope {
        checkout: dir.path().to_path_buf(),
        engine_cwd: dir.path().to_path_buf(),
        excluded: Vec::new(),
        data_dir: None,
    };
    for bad in [
        ".git/config",
        ".GIT/config",
        "src/.Git/hooks/x",
        "/etc/hosts",
        "../x",
    ] {
        assert!(inside(&scope, bad).is_err(), "{bad}");
    }
    assert!(inside(&scope, "src/a.rs").is_ok());
}

#[test]
fn protected_account_files_are_refused_by_checkout_reads() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("workspace/repo/p")).unwrap();
    let protected = data.join("account-keys-default.store");
    std::fs::write(&protected, "secret").unwrap();
    let scope = WriteScope {
        checkout: crate::util::canonicalize(dir.path()).unwrap(),
        engine_cwd: crate::util::canonicalize(dir.path()).unwrap(),
        excluded: Vec::new(),
        data_dir: Some(data.clone()),
    };
    let relative = "data/account-keys-default.store";
    assert!(inside(&scope, relative).is_err());
    assert!(open_inside(&scope, relative, &protected).is_err());
    assert!(inside(&scope, "data/workspace/repo/p/file.txt").is_ok());
}

#[cfg(unix)]
#[test]
fn a_link_into_git_metadata_is_refused() {
    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/config"), "secret").unwrap();
    std::os::unix::fs::symlink(".git", root.join("meta")).unwrap();
    std::os::unix::fs::symlink(".git/config", root.join("cfg")).unwrap();
    let scope = WriteScope {
        checkout: root.clone(),
        engine_cwd: root,
        excluded: Vec::new(),
        data_dir: None,
    };
    assert!(inside(&scope, "meta/config").is_err());
    assert!(inside(&scope, "cfg").is_err());
}

#[cfg(unix)]
#[test]
fn a_final_link_is_judged_where_it_lands_and_never_followed() {
    use super::scope_guard::link_lands_inside;

    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    let checkout = root.join("checkout");
    for folder in ["repo", ".git"] {
        std::fs::create_dir_all(checkout.join(folder)).unwrap();
    }
    std::fs::write(checkout.join(".git/config"), "secret").unwrap();
    std::fs::write(checkout.join("a.txt"), "in").unwrap();
    std::fs::write(checkout.join("repo/x.txt"), "x").unwrap();
    std::fs::write(root.join("outside.txt"), "out").unwrap();
    let scope = WriteScope {
        checkout: checkout.clone(),
        engine_cwd: checkout.clone(),
        excluded: vec![checkout.join("repo")],
        data_dir: None,
    };
    use std::os::unix::fs::symlink;
    // A link out of the checkout, absolute or relative to its own folder.
    symlink(root.join("outside.txt"), checkout.join("outside-link")).unwrap();
    symlink("../outside.txt", checkout.join("relative-outside")).unwrap();
    // A link that lands inside, through Git's folder, in the excluded folder, or nowhere.
    symlink("a.txt", checkout.join("inside-link")).unwrap();
    symlink(".git/config", checkout.join("git-link")).unwrap();
    symlink("repo/x.txt", checkout.join("repo-link")).unwrap();
    symlink("missing.txt", checkout.join("broken-link")).unwrap();
    for (link, lands) in [
        ("inside-link", true),
        ("outside-link", false),
        ("relative-outside", false),
        ("git-link", false),
        ("repo-link", false),
        ("broken-link", false),
    ] {
        assert_eq!(
            link_lands_inside(&scope, &checkout.join(link)),
            lands,
            "{link}"
        );
    }
}
