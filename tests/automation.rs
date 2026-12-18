use serde_json::{Value, json};
use std::{fs, io::ErrorKind, net::TcpListener, path::Path, process::Command};

fn run(path: &Path, args: &[&str], expected: i32) -> Vec<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_lazydefra"))
        .arg("-c")
        .arg(path)
        .arg("run")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(expected), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn preflight_never_contacts_a_target_or_runs_a_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let path = tmp.path().join("test.toml");
    fs::write(
        &path,
        format!(
            r#"binary = "missing-defradb"
[groups]
team = ["alias", "one", "observer"]
[[nodes]]
name="one"
url="http://127.0.0.1:{port}"
[[nodes]]
name="observer"
url="http://localhost:{port}"
readonly=true
[[nodes]]
name="alias"
url="http://localhost:{port}"
"#
        ),
    )
    .unwrap();
    fs::write(path.with_added_extension("lazydefra-queries.json"),json!({"add":{"query":"mutation Add($t: String!) { add_Book(input:{title:$t}) { title } }","variables":r#"{"t":"private"}"#}}).to_string()).unwrap();
    let file = tmp.path().join("flow.toml");
    let name = file.to_str().unwrap();
    let flow = r#"version = 1
[[steps]]
action = "collections"
[[steps]]
action = "query"
name = "add"
[[steps]]
action = "client"
command = "collection list"
"#;
    fs::write(&file, flow).unwrap();
    let rows = run(
        &path,
        &["--group", "team", "--dry-run", "workflow", name],
        0,
    );
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[0]["name"], "one");
    assert_eq!(rows[1]["reason"], "duplicate endpoint");
    assert_eq!(rows[3]["status"], "planned");
    assert_eq!(rows[4]["reason"], "read-only");
    assert_eq!(rows[5]["reason"], "duplicate endpoint");
    assert_eq!(rows[6]["status"], "planned");
    assert!(!json!(rows).to_string().contains("private"));
    let preview = run(
        &path,
        &[
            "--target",
            "one",
            "--dry-run",
            "--show-data",
            "query",
            "add",
        ],
        0,
    );
    assert_eq!(preview[0]["data"]["variables"]["t"], "private");
    let blocked = run(&path, &["--all", "workflow", name], 2);
    assert_eq!(blocked[0]["status"], "blocked");
    assert_eq!(blocked[3]["reason"], "requires --approve-writes");
    let skipped = run(
        &path,
        &["--target", "observer", "--approve-writes", "workflow", name],
        2,
    );
    assert_eq!(skipped[0]["status"], "blocked");
    assert_eq!(skipped[1]["status"], "skipped");
    for tail in [
        "action='query'\nname='absent'",
        "action='graphql'\nquery='subscription { Book { title } }'",
        "action='client'\ncommand='collection list --url=localhost:1'",
        "action='collections'\napprove_writes=true",
        "action='client'\ncommand='collection list --identity-name=x'",
    ] {
        fs::write(&file, format!("{flow}\n[[steps]]\n{tail}\n")).unwrap();
        let invalid = run(&path, &["--all", "--approve-writes", "workflow", name], 2);
        assert_eq!(invalid[0]["status"], "invalid");
    }
    for args in [
        vec!["collections"],
        vec!["--target", "one", "--target", "one", "collections"],
        vec!["--group", "missing", "collections"],
        vec![
            "--all",
            "graphql",
            "{ Book { title } }",
            "--variables",
            "[]",
        ],
    ] {
        assert_eq!(run(&path, &args, 2)[0]["status"], "invalid");
    }
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn replay_requires_approval_and_never_accepts_a_workspace_target() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test.toml");
    fs::write(
        &path,
        "binary='missing-defradb'\n[[nodes]]\nname='local'\nurl='http://127.0.0.1:9181'",
    )
    .unwrap();
    let file = "examples/scenarios/star.toml";
    assert_eq!(
        run(&path, &["--dry-run", "replay", file], 0)[0]["status"],
        "planned"
    );
    assert_eq!(run(&path, &["replay", file], 2)[0]["status"], "blocked");
    assert_eq!(
        run(&path, &["--all", "--approve-writes", "replay", file], 2)[0]["status"],
        "invalid"
    );
}
