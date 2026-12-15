//! Submodule hook/config and include-chain confinement tests split from `read_only_tests.rs`.

use std::path::PathBuf;

use super::read_only::{UserGit, close_checkout};
use super::read_only_tests::{
    Checkout, checkout, fake_user, fill_user, linked, read, rules, rules_at, run, run_as_user,
};
use super::tests::assert_refused;
use super::*;

/// A repository `name` committed in `c.base`, added to the checkout as a submodule at `sub`.
fn with_submodule(c: &Checkout, name: &str, at: &str) -> PathBuf {
    let source = c.base.join(name);
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("lib.txt"), "one\n").unwrap();
    orbyn_util::testing::run_git(&source, &["init", "-q", "-b", "main"]);
    orbyn_util::testing::run_git(&source, &["config", "user.email", "t@example.com"]);
    orbyn_util::testing::run_git(&source, &["config", "user.name", "T"]);
    orbyn_util::testing::run_git(&source, &["add", "."]);
    orbyn_util::testing::run_git(&source, &["commit", "-q", "-m", "first"]);
    orbyn_util::testing::run_git(
        &c.path,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            at,
        ],
    );
    orbyn_util::testing::run_git(&c.path, &["commit", "-q", "-m", "submodule"]);
    source
}

#[test]
fn a_shell_cannot_plant_a_submodule_hook_or_change_a_submodule_config() {
    if !supports_checkout_confinement() {
        return;
    }
    let c = checkout();
    with_submodule(&c, "libsrc", "sub");
    let modules = std::fs::canonicalize(c.path.join(".git/modules/sub")).unwrap();
    assert!(modules.join("hooks").is_dir());
    let rules = rules(&c, &[("crates/a/src", true), ("sub", true)]);
    let hooks = modules.join("hooks");
    let config = modules.join("config");
    let before = read(&config);
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut scripts = vec![
        format!("echo '#!/bin/sh' > {}/pre-commit", hooks.display()),
        format!("echo '#!/bin/sh' > {}/post-checkout", hooks.display()),
        format!(
            "echo x > hook.sh && mv hook.sh {}/pre-commit",
            hooks.display()
        ),
        format!(
            "echo x > hook.sh && ln -s ../../../../hook.sh {}/pre-commit",
            hooks.display()
        ),
        format!("mv {0} {0}.old && mkdir {0}", hooks.display()),
        format!("rm -rf {}", hooks.display()),
        format!("printf '[alias]\\n\\tx = !id\\n' >> {}", config.display()),
        format!(
            "printf '[core]\\n\\thooksPath = /tmp\\n' >> {}",
            config.display()
        ),
        format!(
            "cp {0} cfg && echo x >> cfg && mv cfg {0}",
            config.display()
        ),
        format!("ln -sf /tmp/elsewhere {}", config.display()),
        format!("rm {}", config.display()),
        "git -C sub config alias.x '!id'".to_owned(),
        "git -C sub config core.hooksPath /tmp".to_owned(),
        "git -C sub config core.fsmonitor id".to_owned(),
        // The module folder, and the folder of every module, cannot be moved or replaced either.
        format!("mv {0} {0}.old", modules.display()),
        format!("mv {0}/.git/modules {0}/.git/modules.old", c.path.display()),
        // The submodule checkout's own `.git` file names the module folder; rewriting it points Git at another folder.
        "echo 'gitdir: /tmp/elsewhere' > sub/.git".to_owned(),
        "rm sub/.git".to_owned(),
        "mv sub/.git sub/.git.old".to_owned(),
        "ln -sf /tmp/elsewhere sub/.git".to_owned(),
    ];
    #[cfg(target_os = "macos")]
    {
        scripts.push(format!(
            "echo '[core]' > {}/config.worktree",
            modules.display()
        ));
        // `commondir` makes Git take the hooks and config from another folder.
        scripts.push(format!(
            "echo /tmp/elsewhere > {}/commondir",
            modules.display()
        ));
    }
    for script in &scripts {
        let out = run(&rules, &c.path, script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    let planted: Vec<String> = std::fs::read_dir(&hooks)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.ends_with(".sample"))
        .collect();
    assert!(planted.is_empty(), "{planted:?}");
    assert_eq!(read(&config), before);
    assert!(!modules.join("config.worktree").exists());
    assert!(!modules.join("commondir").exists());
    assert!(!modules.join("config.lock").exists());
    assert!(read(&c.path.join("sub/.git")).contains("gitdir: "));
    assert!(!read(&c.path.join("sub/.git")).contains("elsewhere"));
    // Git inside the submodule and the superproject still works.
    let out = run(
        &rules,
        &c.path,
        "git -C sub status -s > /dev/null && git -C sub log -1 > /dev/null && git submodule status > /dev/null \
         && echo x >> sub/lib.txt && git -C sub add lib.txt && git -C sub -c user.name=T -c user.email=t@e.x commit -q -m in \
         && git status -s > /dev/null",
    );
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_submodule_hook_is_closed_for_a_linked_worktree_and_in_nested_modules() {
    if !supports_checkout_confinement() {
        return;
    }
    let c = checkout();
    with_submodule(&c, "libsrc", "sub");
    let wt = linked(&c);
    // Modules of modules and a module whose name holds a slash.
    let modules = std::fs::canonicalize(c.path.join(".git/modules")).unwrap();
    for dir in ["sub/modules/inner", "nested/name"] {
        let at = modules.join(dir);
        std::fs::create_dir_all(at.join("hooks")).unwrap();
        std::fs::write(at.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(at.join("config"), "[core]\n").unwrap();
    }
    let rules = rules_at(&c, &wt, &[("crates/a/src", true)]);
    for dir in ["sub", "sub/modules/inner", "nested/name"] {
        for name in ["hooks", "config", "config.worktree", "commondir"] {
            assert!(
                rules.read_only.contains(&modules.join(dir).join(name)),
                "{dir}/{name} is not closed: {:?}",
                rules.read_only
            );
        }
    }
    for dir in ["sub", "sub/modules/inner", "nested/name"] {
        let at = modules.join(dir);
        for script in [
            format!("echo x > {}/hooks/pre-commit", at.display()),
            format!("echo x >> {}/config", at.display()),
            format!("rm -rf {}/hooks", at.display()),
            format!("mv {0} {0}.old", at.display()),
        ] {
            let out = run(&rules, &wt, &script);
            assert!(!out.status.success(), "{script} succeeded: {out:?}");
        }
    }
}

#[test]
fn a_checkout_without_modules_cannot_grow_one_and_too_many_modules_are_refused() {
    let c = checkout();
    #[cfg(target_os = "macos")]
    {
        if !supports_checkout_confinement() {
            return;
        }
        let rules = rules(&c, &[("crates/a/src", true)]);
        // No submodule exists, so a module folder (with a hook in it) cannot be made for one added later.
        for script in [
            "mkdir -p .git/modules/x/hooks && echo x > .git/modules/x/hooks/pre-commit",
            "mkdir .git/modules",
            "mkdir -p .git/modules/x && echo x > .git/modules/x/config",
        ] {
            let out = run(&rules, &c.path, script);
            assert!(!out.status.success(), "{script} succeeded: {out:?}");
        }
        assert!(!c.path.join(".git/modules").exists());
    }
    // A repository with more module folders than a profile can name is refused, not started with fewer rules.
    let modules = c.path.join(".git/modules");
    for n in 0..=super::read_only::MAX_PATHS {
        let at = modules.join(format!("m{n}"));
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }
    let rules = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[&c.path],
    )
    .unwrap();
    assert!(close_checkout(rules, &c.path, &[], &fake_user(&c)).is_err());
}

#[test]
fn a_folder_that_is_not_a_work_tree_still_closes_the_persons_git_settings() {
    let c = checkout();
    fill_user(&c);
    let plain = c.data.join("workspace/repo/plain");
    std::fs::create_dir_all(&plain).unwrap();
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&plain]).unwrap();
    let closed = close_checkout(rules, &plain, &[], &fake_user(&c)).unwrap();
    for file in [".gitconfig", ".git-credentials"] {
        assert!(
            closed.read_only.contains(&c.base.join("home").join(file)),
            "{file} stays writable"
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_linked_config_folder_is_closed_by_its_own_name_as_well_as_its_target() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let dotfiles = c.base.join("dotfiles");
    std::fs::rename(home.join(".config"), &dotfiles).unwrap();
    std::os::unix::fs::symlink(&dotfiles, home.join(".config")).unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    for script in [
        format!("rm {}/.config", home.display()),
        format!("mv {0}/.config {0}/.config.old", home.display()),
        format!("ln -sfn /tmp/elsewhere {}/.config", home.display()),
    ] {
        let out = run_as_user(&c, &rules, &c.path, &script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    assert!(
        home.join(".config")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn a_nested_submodules_git_pointer_is_closed_too() {
    if !supports_checkout_confinement() {
        return;
    }
    let c = checkout();
    let inner = c.base.join("innersrc");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("x.txt"), "one\n").unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "t@example.com"],
        &["config", "user.name", "T"],
        &["add", "."],
        &["commit", "-q", "-m", "first"],
    ] {
        orbyn_util::testing::run_git(&inner, args);
    }
    let outer = with_submodule(&c, "libsrc", "sub");
    // `sub` gets its own submodule `inner`, committed in `sub` and recorded in the superproject.
    let sub = c.path.join("sub");
    orbyn_util::testing::run_git(&sub, &["config", "user.email", "t@example.com"]);
    orbyn_util::testing::run_git(&sub, &["config", "user.name", "T"]);
    orbyn_util::testing::run_git(
        &sub,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            inner.to_str().unwrap(),
            "inner",
        ],
    );
    orbyn_util::testing::run_git(&sub, &["commit", "-q", "-m", "inner"]);
    orbyn_util::testing::run_git(&c.path, &["add", "sub"]);
    orbyn_util::testing::run_git(&c.path, &["commit", "-q", "-m", "bump"]);
    drop(outer);
    let rules = rules(&c, &[("crates/a/src", true), ("sub", true)]);
    let pointer = std::fs::canonicalize(c.path.join("sub/inner"))
        .unwrap()
        .join(".git");
    assert!(
        rules.read_only.contains(&pointer),
        "{pointer:?} is not closed: {:?}",
        rules.read_only
    );
    let out = run(
        &rules,
        &c.path,
        "echo 'gitdir: /tmp/elsewhere' > sub/inner/.git",
    );
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn a_submodules_external_hooks_folder_is_closed() {
    if !supports_checkout_confinement() {
        return;
    }
    let c = checkout();
    with_submodule(&c, "libsrc", "sub");
    let hooks = c.base.join("subhooks");
    std::fs::create_dir_all(&hooks).unwrap();
    orbyn_util::testing::run_git(
        &c.path.join("sub"),
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let rules = rules(&c, &[("crates/a/src", true), ("sub", true)]);
    let hooks = std::fs::canonicalize(hooks).unwrap();
    assert!(
        rules.read_only.contains(&hooks),
        "{hooks:?} is not closed: {:?}",
        rules.read_only
    );
    let out = run(
        &rules,
        &c.path,
        &format!("echo x > {}/pre-commit", hooks.display()),
    );
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn a_link_chain_too_long_to_follow_or_a_settings_folder_that_cannot_be_listed_refuses_the_worker() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    // 45 links in a row between the name and the file.
    let mut previous = home.join("final-config");
    std::fs::write(&previous, "[core]\n").unwrap();
    for n in 0..45 {
        let link = home.join(format!("link{n}"));
        std::os::unix::fs::symlink(&previous, &link).unwrap();
        previous = link;
    }
    std::fs::remove_file(home.join(".gitconfig")).unwrap();
    std::os::unix::fs::symlink(&previous, home.join(".gitconfig")).unwrap();
    assert_refused(
        close_checkout(rules.clone(), &c.path, &[], &fake_user(&c)),
        "more links than a profile follows",
    );
    // A settings folder that exists but cannot be listed.
    std::fs::remove_file(home.join(".gitconfig")).unwrap();
    let folder = home.join(".config/git");
    std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let result = close_checkout(rules, &c.path, &[], &fake_user(&c));
    std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert_refused(result, "could not be listed");
}

#[test]
fn files_a_config_includes_are_closed_with_it() {
    if !supports_checkout_confinement() {
        return;
    }
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let shared = c.base.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    let nested = shared.join("nested.inc");
    let relative = home.join("rel.inc");
    let tilde = home.join("tilde.inc");
    let conditional = shared.join("cond.inc");
    for file in [&nested, &relative, &tilde, &conditional] {
        std::fs::write(file, "[user]\n\tname = X\n").unwrap();
    }
    std::fs::write(
        home.join(".gitconfig"),
        format!(
            "[include]\n\tpath = {}\n\tpath = rel.inc\n\tpath = ~/tilde.inc\n[includeIf \"gitdir:/x/\"]\n\tpath = {}\n",
            shared.join("first.inc").display(),
            conditional.display()
        ),
    )
    .unwrap();
    std::fs::write(
        shared.join("first.inc"),
        format!("[include]\n\tpath = {}\n", nested.display()),
    )
    .unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    for file in [
        shared.join("first.inc"),
        nested.clone(),
        relative.clone(),
        tilde.clone(),
        conditional.clone(),
    ] {
        let file = std::fs::canonicalize(file).unwrap();
        assert!(
            rules.read_only.contains(&file),
            "{file:?} is not closed: {:?}",
            rules.read_only
        );
        let out = run_as_user(
            &c,
            &rules,
            &c.path,
            &format!("echo x >> {}", file.display()),
        );
        assert!(!out.status.success(), "{file:?} stayed writable: {out:?}");
    }
}

#[test]
fn a_config_that_includes_a_file_through_the_checkouts_own_config_is_closed_too() {
    let c = checkout();
    let outside = c.base.join("outside.inc");
    std::fs::write(&outside, "[core]\n").unwrap();
    orbyn_util::testing::run_git(
        &c.path,
        &["config", "include.path", outside.to_str().unwrap()],
    );
    let rules = rules(&c, &[("crates/a/src", true)]);
    let outside = std::fs::canonicalize(outside).unwrap();
    assert!(rules.read_only.contains(&outside), "{:?}", rules.read_only);
}

#[test]
fn a_linked_folder_above_an_include_is_closed() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let real_dir = c.base.join("realdir");
    std::fs::create_dir_all(&real_dir).unwrap();
    std::fs::write(real_dir.join("settings.inc"), "[user]\n").unwrap();
    let link = c.base.join("git-link");
    std::os::unix::fs::symlink(&real_dir, &link).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!("[include]\n\tpath = {}/settings.inc\n", link.display()),
    )
    .unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    let link_name = std::fs::canonicalize(&c.base).unwrap().join("git-link");
    assert!(
        rules.read_only.contains(&link_name),
        "the linked folder is not closed: {:?}",
        rules.read_only
    );
    assert!(
        rules
            .read_only
            .iter()
            .any(|path| path.ends_with("realdir/settings.inc")),
        "{:?}",
        rules.read_only
    );
}

#[test]
fn every_link_crossed_by_an_include_is_closed() {
    if !supports_checkout_confinement() {
        return;
    }
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    // `inc -> pivot/settings.inc` and `pivot -> real`: replacing `pivot` would redirect the include.
    let real = c.base.join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("settings.inc"), "[user]\n").unwrap();
    let pivot = c.base.join("pivot");
    std::os::unix::fs::symlink(&real, &pivot).unwrap();
    let inc = c.base.join("inc");
    std::os::unix::fs::symlink(pivot.join("settings.inc"), &inc).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!("[include]\n\tpath = {}\n", inc.display()),
    )
    .unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    let base = std::fs::canonicalize(&c.base).unwrap();
    for name in ["pivot", "inc"] {
        assert!(
            rules.read_only.contains(&base.join(name)),
            "{name} is not closed: {:?}",
            rules.read_only
        );
    }
    #[cfg(target_os = "macos")]
    {
        let out = run_as_user(
            &c,
            &rules,
            &c.path,
            &format!("rm {0}/pivot && ln -s /tmp {0}/pivot", c.base.display()),
        );
        assert!(!out.status.success(), "{out:?}");
    }
}

#[test]
fn a_config_override_named_like_the_credentials_file_still_has_its_includes_closed() {
    let c = checkout();
    fill_user(&c);
    let elsewhere = c.base.join("override");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let included = elsewhere.join("more.inc");
    std::fs::write(&included, "[user]\n").unwrap();
    let config = elsewhere.join(".git-credentials");
    std::fs::write(
        &config,
        format!("[include]\n\tpath = {}\n", included.display()),
    )
    .unwrap();
    let user = UserGit {
        config_files: vec![config],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let closed = close_checkout(rules, &c.path, &[], &user).unwrap();
    let included = std::fs::canonicalize(included).unwrap();
    assert!(
        closed.read_only.contains(&included),
        "{:?}",
        closed.read_only
    );
}

#[test]
fn a_config_override_that_is_the_homes_credentials_file_has_its_includes_closed() {
    let c = checkout();
    let home = c.base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let included = c.base.join("shared.inc");
    std::fs::write(&included, "[user]\n").unwrap();
    let config = home.join(".git-credentials");
    std::fs::write(
        &config,
        format!("[include]\n\tpath = {}\n", included.display()),
    )
    .unwrap();
    let user = UserGit {
        config_files: vec![config],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let closed = close_checkout(rules, &c.path, &[], &user).unwrap();
    let included = std::fs::canonicalize(included).unwrap();
    assert!(
        closed.read_only.contains(&included),
        "{:?}",
        closed.read_only
    );
}

/// `files` files, each naming the next one four times; the last names nothing. Returns the first.
fn repeated_chain(c: &Checkout, files: usize) -> PathBuf {
    let dir = c.base.join(format!("chain{files}"));
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..files {
        let next = dir.join(format!("f{}.inc", n + 1));
        let line = format!("\tpath = {}\n", next.display());
        let body = if n + 1 < files {
            format!("[include]\n{}", line.repeat(4))
        } else {
            "[user]\n".to_owned()
        };
        std::fs::write(dir.join(format!("f{n}.inc")), body).unwrap();
    }
    dir.join("f0.inc")
}

#[test]
fn an_include_listed_many_times_is_read_once_per_depth() {
    let c = checkout();
    // Eleven files (ten nested includes, Git's limit), each naming the next four times: without the visited set this
    // starts millions of Git runs and misses the time bound.
    let user = UserGit {
        config_files: vec![repeated_chain(&c, 11)],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let started = std::time::Instant::now();
    close_checkout(rules, &c.path, &[], &user).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn an_include_chain_deeper_than_git_follows_is_refused() {
    let c = checkout();
    let user = UserGit {
        config_files: vec![repeated_chain(&c, 13)],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    assert!(close_checkout(rules, &c.path, &[], &user).is_err());
}
