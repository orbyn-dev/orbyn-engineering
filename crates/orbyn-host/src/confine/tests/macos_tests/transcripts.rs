use super::super::super::macos;
use super::super::claude_folder;
use super::{base_of, checkout, claude_worker, project_of, run, setup};

#[test]
fn the_lead_s_transcript_cannot_be_read_or_changed_but_the_workers_own_session_can() {
    let s = setup();
    let config = std::fs::canonicalize(claude_folder(&base_of(&s))).unwrap();
    let rules = claude_worker(&s, &config, Some("own"));
    let cwd = std::fs::canonicalize(&s.data)
        .unwrap()
        .join("workspace/repo/p");
    let app = config.join("projects/-work-app");
    for denied in ["lead.jsonl", "../-work-other/x.jsonl", "memory/MEMORY.md"] {
        let out = run(
            &rules,
            &cwd,
            &format!("cat '{}'", app.join(denied).display()),
        );
        assert!(!out.status.success(), "{denied} was readable");
        assert!(out.stdout.is_empty(), "{denied}");
    }
    // Not listed either: the other session ids are not shown.
    for folder in [app.clone(), config.join("projects")] {
        let out = run(&rules, &cwd, &format!("ls '{}'", folder.display()));
        assert!(!out.status.success(), "{} was listed", folder.display());
    }
    let out = run(
        &rules,
        &cwd,
        &format!("echo x >> '{}'", app.join("lead.jsonl").display()),
    );
    assert!(!out.status.success());
    assert_eq!(
        std::fs::read(app.join("lead.jsonl")).unwrap(),
        b"lead thread text"
    );
    // The prompt history is denied, the rest of the configuration folder is not.
    let out = run(
        &rules,
        &cwd,
        &format!("cat '{}'", config.join("history.jsonl").display()),
    );
    assert!(!out.status.success() && out.stdout.is_empty());
    let out = run(
        &rules,
        &cwd,
        &format!("cat '{}'", config.join(".claude.json").display()),
    );
    assert_eq!(out.stdout, b"login state");
    // Its own session: read, append, a subagent file, a new file under its folder.
    let own = app.join("own.jsonl");
    let out = run(
        &rules,
        &cwd,
        &format!(
            "cat '{o}' && echo more >> '{o}' && cat '{a}/own/subagents/a.jsonl' \
             && mkdir -p '{a}/own/tool-results' && echo r > '{a}/own/tool-results/1'",
            o = own.display(),
            a = app.display()
        ),
    );
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("ownsub"));
    assert_eq!(std::fs::read(&own).unwrap(), b"ownmore\n");
}

/// The rule is on the folder, so a transcript that appears after the worker started, such
/// as the lead's next session, is denied too.
#[test]
fn a_transcript_created_after_the_worker_started_is_denied() {
    let s = setup();
    let config = std::fs::canonicalize(claude_folder(&base_of(&s))).unwrap();
    let rules = claude_worker(&s, &config, Some("own"));
    let cwd = std::fs::canonicalize(&s.data)
        .unwrap()
        .join("workspace/repo/p");
    let app = config.join("projects/-work-app");
    let flag = config.join("flag");
    let late = app.join("lead-next.jsonl");
    let script = format!(
        "i=0; while [ ! -f '{f}' ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i+1)); done; \
         cat '{l}' && echo READ",
        f = flag.display(),
        l = late.display()
    );
    let mut command = crate::process::resolve("sh").unwrap();
    rules.wrap(&mut command).unwrap();
    let child = std::process::Command::new(&command.program)
        .args(&command.prefix)
        .args(["-c", &script])
        .current_dir(&cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::fs::write(&late, "the lead's next thread").unwrap();
    std::fs::write(&flag, "go").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
}

/// A first turn has no session file: Claude makes it under the id the rules chose, in the
/// project folder the core made, and cannot make any other folder or reach a lead's
/// transcript beside it.
#[test]
fn a_first_turn_creates_its_own_session_in_the_prepared_folder_and_nothing_else() {
    let s = setup();
    let base = base_of(&s);
    let config = base.join("fresh");
    std::fs::create_dir_all(&config).unwrap();
    let config = std::fs::canonicalize(&config).unwrap();
    let rules = claude_worker(&s, &config, None);
    let id = rules.fresh_session().unwrap().to_owned();
    let cwd = checkout(&s);
    // `projects` and the project folder were made, private to the person.
    let folder = project_of(&s, &config);
    assert!(folder.is_dir());
    use std::os::unix::fs::PermissionsExt;
    for dir in [config.join("projects"), folder.clone()] {
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{dir:?} {mode:o}");
    }
    let out = run(
        &rules,
        &cwd,
        &format!(
            "echo one > '{f}/{id}.jsonl' && mkdir '{f}/{id}' && echo two > '{f}/{id}/x' \
             && mkdir '{f}/{id}/subagents' && echo s > '{f}/{id}/subagents/a.jsonl' \
             && cat '{f}/{id}.jsonl'",
            f = folder.display()
        ),
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"one\n");
    // No other folder, file or session may be created, and another thread's is unreadable.
    std::fs::write(folder.join("lead.jsonl"), "lead").unwrap();
    for script in [
        format!("cat '{}/lead.jsonl'", folder.display()),
        format!("echo x > '{}/someone-else.jsonl'", folder.display()),
        format!("mkdir '{}/projects/-other'", config.display()),
        format!("mkdir '{}/-other'", config.join("projects").display()),
        format!("mkdir '{}/other'", folder.display()),
    ] {
        let out = run(&rules, &cwd, &script);
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{script}: {out:?}"
        );
    }
}

/// The lead's file cannot be reached by moving a folder above it, by linking to it or by
/// copying it.
#[test]
fn the_transcript_folder_cannot_be_reached_by_a_rename_or_a_link() {
    let s = setup();
    let base = base_of(&s);
    let config = std::fs::canonicalize(claude_folder(&base)).unwrap();
    let real = config.join("projects");
    let rules = claude_worker(&s, &config, Some("own"));
    let cwd = std::fs::canonicalize(&s.data)
        .unwrap()
        .join("workspace/repo/p");
    let lead = real.join("-work-app/lead.jsonl");
    let mine = real.join("-work-app/own.jsonl");
    for script in [
        format!("mv '{}' '{}-moved'", config.display(), config.display()),
        format!("mv '{0}' '{0}-moved'", real.display()),
        format!(
            "mv '{0}' '{1}'",
            lead.display(),
            config.join("stolen").display()
        ),
        format!("ln '{}' '{}'", lead.display(), cwd.join("copy").display()),
        format!(
            "ln -s '{}' '{}' && cat '{}'",
            lead.display(),
            cwd.join("sym").display(),
            cwd.join("sym").display()
        ),
        format!("cp '{}' '{}'", lead.display(), cwd.join("copy2").display()),
        // The history file is replaced by a link, or removed.
        format!(
            "rm '{0}/history.jsonl' && ln -s '{1}' '{0}/history.jsonl'",
            config.display(),
            cwd.display()
        ),
        format!("mv '{0}/history.jsonl' '{0}/h2'", config.display()),
    ] {
        let out = run(&rules, &cwd, &script);
        assert!(!out.status.success(), "{script}: {out:?}");
    }
    assert!(lead.exists() && config.exists() && !cwd.join("copy").exists());
    assert!(!cwd.join("copy2").exists() && config.join("history.jsonl").is_file());
    // The worker's own file may be copied out.
    let out = run(
        &rules,
        &cwd,
        &format!("cp '{}' '{}'", mine.display(), cwd.join("mine").display()),
    );
    assert!(out.status.success(), "{out:?}");
}

/// Seatbelt cannot tell a directory made by `mkdir` from one moved in by `rename`, so
/// nothing may be created at `projects` or directly under it, however it is made. Each
/// attempt prepares a tree outside, with a link inside it, and moves it in.
#[test]
fn a_prepared_tree_cannot_be_moved_into_the_claude_folder_under_any_name() {
    let s = setup();
    let base = base_of(&s);
    let config = std::fs::canonicalize(claude_folder(&base)).unwrap();
    let rules = claude_worker(&s, &config, Some("own"));
    let cwd = checkout(&s);
    let out_dir = cwd.join("out");
    let evil = out_dir.join("evil");
    std::fs::create_dir_all(&evil).unwrap();
    let projects = config.join("projects");
    let folder = project_of(&s, &config);
    let future = projects.join("-future-worktree");
    let prep = |name: &str, link: &str| {
        format!(
            "mkdir -p '{o}/{name}' && ln -s '{e}' '{o}/{name}/{link}'",
            o = out_dir.display(),
            e = evil.display()
        )
    };
    let tries = [
        // Under a future project name: a plain link, a directory, a prepared tree.
        format!("ln -s '{}' '{}'", evil.display(), future.display()),
        format!("mkdir '{}'", future.display()),
        format!(
            "{} && mv '{}/p1' '{}'",
            prep("p1", "memory"),
            out_dir.display(),
            future.display()
        ),
        // Over the prepared folder, which is not empty, and under it.
        format!(
            "{} && mv '{}/p2' '{}/-more'",
            prep("p2", "memory"),
            out_dir.display(),
            folder.display()
        ),
        // From inside the allowance: the worker's own dir renamed to another name.
        format!(
            "mkdir -p '{f}/own2' && ln -s '{e}' '{f}/own2/memory' && mv '{f}/own2' '{p}/-Users-x-e'",
            f = folder.display(),
            e = evil.display(),
            p = projects.display()
        ),
        format!(
            "mkdir -p '{f}/own/memory2' && mv '{f}/own' '{f}/-elsewhere'",
            f = folder.display()
        ),
        // The prepared folder itself and `projects` moved aside, or replaced.
        format!("mv '{}' '{}-x'", folder.display(), folder.display()),
        format!("mv '{}' '{}-x'", projects.display(), projects.display()),
        format!("rmdir '{}'", folder.display()),
    ];
    for script in tries {
        let out = run(&rules, &cwd, &script);
        assert!(!out.status.success(), "{script}: {out:?}");
    }
    assert!(std::fs::symlink_metadata(&future).is_err());
    assert!(!folder.join("-more").exists() && !projects.join("-Users-x-e").exists());
    // A write by anyone else under a would-be new folder, or the prepared one, stays unread.
    std::fs::write(folder.join("lead-next.jsonl"), "later").unwrap();
    let out = run(
        &rules,
        &cwd,
        &format!("cat '{}/lead-next.jsonl'", folder.display()),
    );
    assert!(!out.status.success() && out.stdout.is_empty());
    // The worker's own session still works.
    let out = run(
        &rules,
        &cwd,
        &format!(
            "echo ok > '{f}/own.jsonl' && mkdir -p '{f}/own/memory' && cat '{f}/own.jsonl'",
            f = folder.display()
        ),
    );
    assert!(out.status.success(), "{out:?}");
}

/// `projects` absent at launch is made by the core, so a worker has no gap to move a
/// prepared tree into.
#[test]
fn a_missing_projects_folder_is_made_by_the_core_and_cannot_be_replaced() {
    let s = setup();
    let base = base_of(&s);
    let fresh = base.join("fresh2");
    std::fs::create_dir_all(&fresh).unwrap();
    let fresh = std::fs::canonicalize(&fresh).unwrap();
    assert!(!fresh.join("projects").exists());
    let rules = claude_worker(&s, &fresh, Some("own"));
    assert!(fresh.join("projects").is_dir());
    let cwd = checkout(&s);
    let evil = cwd.join("evil");
    std::fs::create_dir_all(&evil).unwrap();
    let name = project_of(&s, &fresh);
    let name = name.file_name().unwrap().to_string_lossy().into_owned();
    for script in [
        format!(
            "mkdir -p '{c}/prep' && ln -s '{e}' '{c}/prep/{name}' && mv '{c}/prep' '{p}'",
            c = cwd.display(),
            e = evil.display(),
            p = fresh.join("projects").display()
        ),
        format!(
            "rmdir '{}/projects/{name}' && ln -s '{}' '{}/projects/{name}'",
            fresh.display(),
            evil.display(),
            fresh.display()
        ),
        format!(
            "ln -s '{}' '{}/projects/-x'",
            evil.display(),
            fresh.display()
        ),
    ] {
        let out = run(&rules, &cwd, &script);
        assert!(!out.status.success(), "{script}: {out:?}");
    }
}

/// A worker that is not Claude gets the folder closed whole: no session of its own.
#[test]
fn a_worker_of_another_engine_gets_no_claude_session_at_all() {
    let s = setup();
    let base = base_of(&s);
    let config = std::fs::canonicalize(claude_folder(&base)).unwrap();
    let rules = s
        .rules
        .clone()
        .with_closed_claude_folder(&config.join("projects"))
        .unwrap();
    assert_eq!(rules.fresh_session(), None);
    let cwd = std::fs::canonicalize(&s.data)
        .unwrap()
        .join("workspace/repo/p");
    for path in [
        "projects/-work-app/lead.jsonl",
        "projects/-work-app/own.jsonl",
        "history.jsonl",
    ] {
        let out = run(
            &rules,
            &cwd,
            &format!("cat '{}'", config.join(path).display()),
        );
        assert!(!out.status.success() && out.stdout.is_empty(), "{path}");
    }
    let out = run(
        &rules,
        &cwd,
        &format!("mkdir '{}/projects/-x'", config.display()),
    );
    assert!(!out.status.success());
    let out = run(
        &rules,
        &cwd,
        &format!("cat '{}'", config.join(".claude.json").display()),
    );
    assert_eq!(out.stdout, b"login state");
    // A Claude folder that is not there yet is named as given and cannot be made a link.
    let fresh = base.join("fresh3");
    std::fs::create_dir_all(&fresh).unwrap();
    let fresh = std::fs::canonicalize(&fresh).unwrap();
    let rules = s
        .rules
        .clone()
        .with_closed_claude_folder(&fresh.join("projects"))
        .unwrap();
    let out = run(
        &rules,
        &cwd,
        &format!("ln -s '{}' '{}/projects'", cwd.display(), fresh.display()),
    );
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn the_profile_with_transcripts_still_names_no_path_and_protects_the_folders_above() {
    let s = setup();
    let config = std::fs::canonicalize(claude_folder(&base_of(&s))).unwrap();
    let rules = claude_worker(&s, &config, Some("own"));
    let text = macos::profile(&rules);
    assert!(!text.contains(config.to_str().unwrap()));
    assert!(!text.contains("own\""), "the id travels as a parameter");
    assert!(text.contains("param \"TR\"") && text.contains("param \"TS\""));
    let distinct: std::collections::BTreeSet<_> = rules
        .data
        .ancestors()
        .chain(rules.transcripts.as_ref().unwrap().root.ancestors())
        .collect();
    assert_eq!(macos::above_len(&rules), distinct.len());
}

/// The worker's normal work in its folders keeps working: absolute `cd`, and the renames
/// and removals a tool such as git does with lock files.
#[test]
fn work_inside_the_checkout_and_run_folder_still_renames_and_removes() {
    let s = setup();
    let data = std::fs::canonicalize(&s.data).unwrap();
    let checkout = data.join("workspace/repo/p");
    let out = run(
        &s.rules,
        &data,
        &format!(
            "cd '{c}' && mkdir -p .git && touch .git/index.lock && mv .git/index.lock .git/index \\
             && rm .git/index && cd '{r}' && touch a.lock && mv a.lock b && rm b",
            c = checkout.display(),
            r = data.join("runs/mine").display()
        ),
    );
    assert!(out.status.success(), "{out:?}");
}
