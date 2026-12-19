use std::{fs, net::TcpListener, path::Path, process::Command};

fn cli(path: &Path, args: &[&str], success: bool) {
    let result = Command::new(env!("CARGO_BIN_EXE_lazydefra"))
        .arg("-c")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(result.status.success(), success, "{args:?}: {result:?}");
}

#[test]
fn upgrade_is_explicit_offline_and_preserves_legacy_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("my nodes.toml");
    let backup = path.with_added_extension("v0.bak");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let original = format!(
        "\u{feff}# My settings\r\ntheme = 'mono'\r\n[bindings]\r\nquery='G'\r\n[groups]\r\nteam=['dev']\r\n[[nodes]]\r\nname='dev'\r\nurl='http://{}'\r\nreadonly=true",
        listener.local_addr().unwrap()
    );
    fs::write(&path, &original).unwrap();
    cli(&path, &["--check"], true);
    cli(
        &path,
        &["--migrate-config", "run", "--all", "collections"],
        false,
    );
    assert!(!backup.exists());
    fs::write(&backup, "another copy").unwrap();
    cli(&path, &["--migrate-config"], false);
    assert_eq!(fs::read_to_string(&backup).unwrap(), "another copy");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    fs::remove_file(&backup).unwrap();
    cli(&path, &["--migrate-config"], true);
    cli(&path, &["--migrate-config"], true);
    cli(&path, &["--check", "-n", "dev"], true);
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        original.replacen('\u{feff}', "\u{feff}format_version = 1\r\n", 1)
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn unsupported_or_invalid_workspaces_never_get_replaced() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    cli(&path, &["--migrate-config"], false);
    assert!(!path.exists());
    cli(&path, &["--init"], true);
    let starter = fs::read_to_string(&path).unwrap();
    assert_eq!(
        starter.parse::<toml::Table>().unwrap()["format_version"].as_integer(),
        Some(1)
    );
    for version in ["0", "-1", "2", "'1'", "1.5"] {
        let text =
            format!("format_version = {version}\n[[nodes]]\nname='a'\nurl='http://localhost:9181'");
        fs::write(&path, &text).unwrap();
        for args in [
            &["--check"][..],
            &["--migrate-config"],
            &["--init"],
            &["run", "--all", "--dry-run", "collections"],
        ] {
            cli(&path, args, false);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(!path.with_added_extension("v0.bak").exists());
    }
}

#[cfg(unix)]
#[test]
fn migration_does_not_follow_a_symlink_for_writes() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("original");
    let path = temp.path().join("linked");
    let legacy = "[[nodes]]\nname='a'\nurl='http://localhost:9181'";
    fs::write(&target, legacy).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    cli(&path, &["--migrate-config"], false);
    assert!(path.is_symlink() && !path.with_added_extension("v0.bak").exists());
    assert_eq!(fs::read_to_string(target).unwrap(), legacy);
}
