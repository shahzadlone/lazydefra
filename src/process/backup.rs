use std::collections::BTreeMap;
use std::fmt::{self, Write};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use anyhow::anyhow;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, Visitor};
use tempfile::NamedTempFile;
use tokio::task::spawn_blocking;

use super::*;

// Local limit, independent of server-side import limits.
pub(crate) const MAX_BYTES: u64 = 100 * 1024 * 1024;
const PREVIEW: usize = 20;
const CHECK_TARGET: &str = "Restore may be partial. Inspect the target before retrying; check format, permissions and development mode.";
const CAR: &str = "application/vnd.ipld.car+zstd";

#[derive(Debug)]
pub struct Restore {
    pub summary: String,
    snapshot: NamedTempFile,
    bytes: u64,
    content_type: &'static str,
}

// Retain counts, not payloads. Vec<Document> counts these zero-sized elements
// without allocating storage for the collection or keeping previous documents.
struct Document;

impl<'de> Deserialize<'de> for Document {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        if !value.is_object()
            || ["_docID", "_docIDNew"].iter().any(|key| {
                value
                    .get(*key)
                    .is_some_and(|id| id.as_str().is_none_or(str::is_empty))
            })
        {
            return Err(D::Error::custom("invalid document"));
        }
        Ok(Self)
    }
}

struct Collections;

impl<'de> Visitor<'de> for Collections {
    type Value = BTreeMap<String, usize>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object mapping collection names to arrays of documents")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut counts = BTreeMap::new();
        while let Some(name) = map.next_key::<String>()? {
            if !crate::api::identifier(&name) {
                return Err(M::Error::custom("invalid collection name"));
            }
            let count = map.next_value::<Vec<Document>>()?.len();
            if counts.insert(name, count).is_some() {
                return Err(M::Error::custom("duplicate collection"));
            }
        }
        Ok(counts)
    }
}

pub(crate) fn check_path(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && path.file_name().is_some(),
        "Enter an absolute backup file path"
    );
    ensure!(
        path.to_str().is_some_and(|s| !s.contains(char::is_control)),
        "Use a UTF-8 path without control characters"
    );
    ensure!(
        !path.ancestors().any(Path::is_symlink),
        "Refusing a symlink in the backup path"
    );
    Ok(())
}

fn size(file: &File) -> Result<u64> {
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Select a regular backup file");
    ensure!(metadata.len() <= MAX_BYTES, "Backup exceeds 100 MiB");
    Ok(metadata.len())
}

fn describe(path: &Path, file: &File, bytes: u64) -> Result<String> {
    let mut json = serde_json::Deserializer::from_reader(BufReader::new(file.take(MAX_BYTES + 1)));
    // Deserialization errors can quote document values. Only report location.
    let counts = json
        .deserialize_map(Collections)
        .and_then(|counts| json.end().map(|()| counts))
        .map_err(|e| {
            anyhow!(
                "Invalid backup at line {}, column {}. Expected unique collection names mapped to arrays of JSON documents.",
                e.line(),
                e.column()
            )
        })?;
    ensure!(!counts.is_empty(), "No collections in this backup");
    let mut summary = format!(
        "{}\nJSON · {bytes} bytes · {} collections · {} documents",
        path.display(),
        counts.len(),
        counts.values().sum::<usize>()
    );
    for (name, count) in counts.iter().take(PREVIEW) {
        let suffix = if name.len() > 80 { "…" } else { "" };
        write!(summary, "\n{name:.80}{suffix}: {count}")?;
    }
    if counts.len() > PREVIEW {
        write!(summary, "\n… {} more collections", counts.len() - PREVIEW)?;
    }
    Ok(summary)
}

async fn cli(
    binary: &str,
    node: &Node,
    identity: Option<&str>,
    action: &str,
    file: &Path,
) -> Result<()> {
    // v0.20 requires development mode on the client as well as the node.
    let path = file.to_str().context("Use a UTF-8 temp directory")?;
    let args = scoped_args(
        node,
        identity,
        &[
            "--development".into(),
            "backup".into(),
            action.into(),
            path.into(),
        ],
    )?;
    // A failed command may echo server diagnostics containing field values.
    if let Err(error) = checked(binary, &args).await {
        let error = if error.is::<std::io::Error>() || error.is::<tokio::time::error::Elapsed>() {
            error
        } else {
            anyhow!(
                "Backup {action} failed. Check the CLI, node, development mode and identity permissions."
            )
        };
        return Err(if action == "import" {
            error.context(CHECK_TARGET)
        } else {
            error
        });
    }
    Ok(())
}

fn stage(path: &Path) -> Result<tempfile::TempDir> {
    check_path(path)?;
    ensure!(!path.try_exists()?, "Choose a new file; backup path exists");
    // The release truncates FILE; new CLIs write FILE.temp and rename it.
    // Keep both names private, even when the CLI creates them with mode 0644.
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder
        .tempdir_in(path.parent().context("Missing backup directory")?)
        .context("Cannot stage a private backup in this directory")
}

pub(crate) fn open(path: &Path, options: &mut OpenOptions) -> Result<(File, u64)> {
    check_path(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .read(true)
        .open(path)
        .context("Cannot open backup")?;
    let bytes = size(&file)?;
    Ok((file, bytes))
}

fn json_summary(path: &Path, mut file: &File, bytes: u64) -> Result<Option<String>> {
    let mut magic = [0; 4];
    file.read_exact(&mut magic).context("Incomplete backup")?;
    file.rewind()?;
    if magic == 0xfd2f_b528u32.to_le_bytes() {
        return Ok(None);
    }
    ensure!(
        magic != *b"age-",
        "Encrypted backups require the DefraDB CLI outside LazyDefra"
    );
    let summary = describe(path, file, bytes)?;
    file.rewind()?;
    Ok(Some(summary))
}

async fn car_summary(binary: &str, file: &Path, path: &Path, bytes: u64) -> Result<String> {
    let file = file.to_str().context("Use a UTF-8 temp directory")?;
    let command = |action: &str| ["backup".into(), action.into(), file.into()];
    // Do not echo diagnostics or arbitrary archive header fields.
    let receipt = checked(binary, &command("verify")).await.map_err(|_| {
        anyhow!(
            "CAR verification failed. Use a complete full archive and a CLI with backup verify."
        )
    })?;
    let report = checked(binary, &command("inspect"))
        .await
        .map_err(|_| anyhow!("Cannot inspect CAR archive with this CLI"))?;
    car_report(path, bytes, &receipt, &report)
}

fn car_report(path: &Path, bytes: u64, receipt: &str, report: &str) -> Result<String> {
    // Older CLIs omit the seal in both commands. Never accept a partial
    // upgrade, multiple receipts or a signer from an unrelated inspection.
    let mut receipts = receipt.lines();
    let verified = receipts
        .next()
        .filter(|_| receipts.next().is_none())
        .and_then(|line| line.strip_prefix("ok "))
        .context("Unexpected CAR verification receipt")?;
    let (cid, seal) = match verified.split_once(' ') {
        None => (verified, None),
        Some((cid, "unsealed")) => (cid, Some("none")),
        Some((cid, status)) => {
            let did = status
                .strip_prefix("sealed by ")
                .filter(|did| {
                    did.strip_prefix("did:key:z").is_some_and(|key| {
                        !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric())
                    })
                })
                .context("Unexpected CAR seal receipt")?;
            (cid, Some(did))
        }
    };
    let mut lines = report.lines();
    if let Some(expected) = seal {
        ensure!(
            lines
                .next_back()
                .and_then(|line| line.strip_prefix("sealed by: "))
                == Some(expected),
            "Expected a matching CAR seal"
        );
    }
    ensure!(
        !cid.is_empty()
            && cid.bytes().all(|b| b.is_ascii_alphanumeric())
            && lines
                .next_back()
                .and_then(|line| line.strip_prefix("trailer: "))
                == Some(cid)
            && lines
                .next()
                .is_some_and(|line| line.starts_with("format: "))
            && lines.next() == Some("kind: full")
            && !lines.any(|line| line.starts_with("trailer:")
                || line.starts_with("sealed by:")
                || line.starts_with("kind:")),
        "Expected a full CAR archive matching the verified trailer and seal"
    );
    let status = match seal {
        None => "not reported",
        Some("none") => "unsealed",
        Some(_) => "present · signer not pinned",
    };
    let mut summary = format!(
        "{}\nCAR + zstd · {bytes} bytes · blocks verified\nSeal: {status} · block signatures not checked\nTrailer: {cid}",
        path.display()
    );
    let mut count = 0;
    for row in report.lines().filter_map(|s| s.strip_prefix("collection ")) {
        let (name, rest) = row.split_once(' ').context("Missing CAR collection")?;
        let (_, totals) = rest.split_once(": ").context("Missing CAR counts")?;
        let (docs, blocks) = totals
            .split_once(" documents, ")
            .context("Invalid CAR counts")?;
        let docs: u64 = docs.parse()?;
        let blocks: u64 = blocks
            .strip_suffix(" blocks")
            .context("Missing block count")?
            .parse()?;
        ensure!(crate::api::identifier(name), "Invalid CAR collection name");
        count += 1;
        if count <= PREVIEW {
            write!(summary, "\n{name:.80}: {docs} documents, {blocks} blocks")?;
        }
    }
    if count > PREVIEW {
        write!(summary, "\n… {} more collections", count - PREVIEW)?;
    }
    Ok(summary)
}

async fn publish(binary: &str, path: std::path::PathBuf, dir: tempfile::TempDir) -> Result<String> {
    let staged = dir.path().join("backup");
    let (path, staged, dir, bytes, json) = spawn_blocking(move || {
        // FlushFileBuffers (sync_all on Windows) requires write access.
        let (file, bytes) = open(&staged, OpenOptions::new().write(true))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        let json = json_summary(&path, &file, bytes)?;
        file.sync_all()?;
        Ok::<_, anyhow::Error>((path, staged, dir, bytes, json))
    })
    .await??;
    let summary = match json {
        Some(text) => text,
        None => car_summary(binary, &staged, &path, bytes).await?,
    };
    spawn_blocking(move || {
        let _dir = dir;
        check_path(&path)?;
        std::fs::hard_link(staged, path)
            .context("Cannot publish backup without overwriting; choose a new writable path")
    })
    .await??;
    Ok(format!("Exported backup to {summary}"))
}

pub async fn export(
    binary: &str,
    node: &Node,
    identity: Option<&str>,
    path: &Path,
) -> Result<String> {
    ensure!(!node.readonly, "Backup disabled for read-only nodes");
    // New CLIs encrypt and include document keys implicitly when this is set.
    // Never silently clear it and produce plaintext instead.
    ensure!(
        std::env::var_os("DEFRA_BACKUP_PASSPHRASE").is_none(),
        "DEFRA_BACKUP_PASSPHRASE set; use the DefraDB CLI for encrypted backups"
    );
    let path = path.to_owned();
    let (path, dir) = spawn_blocking(move || stage(&path).map(|dir| (path, dir))).await??;
    let staged = dir.path().join("backup");
    cli(binary, node, identity, "export", &staged).await?;
    publish(binary, path, dir).await
}

pub async fn prepare(binary: &str, path: &Path) -> Result<Restore> {
    let path = path.to_owned();
    let (path, snapshot, bytes, json) = spawn_blocking(move || {
        let (source, bytes) = open(&path, &mut OpenOptions::new())?;
        let mut snapshot = NamedTempFile::new()?;
        let copied = std::io::copy(&mut source.take(MAX_BYTES + 1), &mut snapshot)?;
        ensure!(
            copied == bytes,
            "Backup changed while reading; review again"
        );
        snapshot.rewind()?;
        let json = json_summary(&path, snapshot.as_file(), bytes)?;
        Ok::<_, anyhow::Error>((path, snapshot, bytes, json))
    })
    .await??;
    let (mut summary, content_type) = match json {
        Some(mut text) => {
            text.push_str("\nCreate matching schemas first. IDs can change.\nWith a named identity the v0.20 CLI may retry internally.");
            (text, "application/json")
        }
        None => {
            let mut text = car_summary(binary, snapshot.path(), &path, bytes).await?;
            text.push_str("\nRestores definitions, history, policies and relationships. Use a CAR-capable node.");
            (text, CAR)
        }
    };
    summary.push_str("\nFailures can leave partial writes.");
    Ok(Restore {
        summary,
        snapshot,
        bytes,
        content_type,
    })
}

pub async fn restore(
    binary: &str,
    node: &Node,
    identity: Option<&str>,
    restore: Restore,
) -> Result<String> {
    ensure!(!node.readonly, "Restore disabled for read-only nodes");
    if identity.is_some() {
        cli(binary, node, identity, "import", restore.snapshot.path()).await?;
    } else {
        // Avoid the release CLI's internal POST retries. Use the very handle
        // reviewed above, never a second open of the user's source path.
        let file = tokio::fs::File::from_std(restore.snapshot.into_file());
        let response = crate::api::client()?
            .post(format!("{}/api/v1/backup/import", node.url))
            .timeout(CLIENT_TIMEOUT)
            .header(CONTENT_TYPE, restore.content_type)
            .header(CONTENT_LENGTH, restore.bytes)
            .body(file)
            .send()
            .await
            .with_context(|| format!("Restore outcome unknown. {CHECK_TARGET}"))?;
        let status = response.status();
        ensure!(
            status.is_success(),
            "Restore returned HTTP {status}. {CHECK_TARGET}"
        );
    }
    Ok(
        "DefraDB accepted the backup. Verify document counts, values and relations on the target."
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const DATA: &str = r#"{"Book":[{"_docID":"original","_docIDNew":"alias","title":"private title"},{"title":"second"}],"Paper":[]}"#;

    #[test]
    fn full_car_review_requires_consistent_trailer_and_seal() -> Result<()> {
        let report = "format: 1.0\nkind: full\ncollection Book bafy1: 2 documents, 5 blocks\ntrailer: bafy2\n";
        let review = |receipt: &str, suffix: &str| {
            car_report(
                Path::new("books.car"),
                512,
                receipt,
                &format!("{report}{suffix}"),
            )
        };
        let signer = "sealed by: did:key:zAlice\n";
        let sealed = "ok bafy2 sealed by did:key:zAlice\r\n";
        for (receipt, suffix, status) in [
            ("ok bafy2\n", "", "not reported"),
            ("ok bafy2 unsealed", "sealed by: none\n", "unsealed"),
            (sealed, signer, "signer not pinned"),
        ] {
            let summary = review(receipt, suffix)?;
            assert!(summary.contains("Trailer: bafy2") && summary.contains(status));
            assert!(summary.contains("Book: 2 documents, 5 blocks"));
            assert!(!summary.contains("zAlice"));
        }
        for (receipt, suffix) in [
            ("ok bafy3", ""),
            ("ok bafy2", signer),
            ("ok bafy2 unsealed", ""),
            ("ok bafy2 unsealed", signer),
            (sealed, "sealed by: did:key:zBob\n"),
            (sealed, "trailer: bafy2\nsealed by: did:key:zAlice\n"),
            ("ok bafy2 sealed by none", "sealed by: none\n"),
            ("ok bafy2 sealed by did:key:zAlice extra", signer),
            ("ok bafy2\nok bafy2", ""),
            ("ok bafy2 unknown", ""),
        ] {
            let error = review(receipt, suffix).unwrap_err();
            assert!(!error.to_string().contains("zAlice"));
        }
        let incremental = report.replace("kind: full", "kind: incremental");
        assert!(car_report(Path::new("inc"), 512, "ok bafy2", &incremental).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn export_only_publishes_valid_private_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("new.json");
        let staged = stage(&path)?;
        fs::write(staged.path().join("backup"), "not a backup")?;
        assert!(publish("unused", path.clone(), staged).await.is_err());
        assert!(!path.exists());
        let staged = stage(&path)?;
        fs::write(staged.path().join("backup"), DATA)?;
        publish("unused", path.clone(), staged).await?;
        assert_eq!(fs::read_to_string(&path)?, DATA);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
        }
        Ok(())
    }

    #[tokio::test]
    async fn export_never_clobbers_even_if_destination_appears_during_export() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("new.json");
        let dir = stage(&path)?;
        let staged = dir.path().join("backup");
        fs::write(&staged, DATA)?;
        fs::write(&path, "keep me")?;
        assert!(publish("unused", path.clone(), dir).await.is_err());
        assert_eq!(fs::read_to_string(&path)?, "keep me");
        assert!(stage(&path).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn review_pins_original_bytes_until_used_or_cancelled() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("snapshot source.json");
        fs::write(&path, DATA)?;
        let restore = prepare("unused", &path).await?;
        fs::write(&path, r#"{"Other":[{}]}"#)?;
        assert!(restore.summary.contains(path.to_str().unwrap()));
        assert!(restore.summary.contains("2 collections · 2 documents"));
        assert!(restore.summary.contains("Book: 2"));
        assert!(!restore.summary.contains("private title"));
        let snapshot = restore.snapshot.path().to_owned();
        assert_eq!(fs::read_to_string(&snapshot)?, DATA);
        let mut upload = String::new();
        restore.snapshot.as_file().read_to_string(&mut upload)?;
        assert_eq!(upload, DATA);
        drop(restore);
        assert!(!snapshot.exists());
        Ok(())
    }

    #[tokio::test]
    async fn rejects_invalid_or_oversize_backups_without_quoting_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("invalid.json");
        for bad in [
            "{}",
            "[]",
            r#"{"Book":"private title"}"#,
            r#"{"Book":[null]}"#,
            r#"{"Book":[{}],"Book":[]}"#,
            r#"{"bad name":[{}]}"#,
            r#"{"Book":[{"_docID":4}]}"#,
            r#"{"Book":[{}]}{}"#,
            "age-encryption.org/v1\nprivate title",
        ] {
            fs::write(&path, bad)?;
            let error = prepare("unused", &path).await.unwrap_err();
            assert!(!format!("{error:#}").contains("private title"));
        }
        File::create(&path)?.set_len(MAX_BYTES + 1)?;
        assert!(prepare("unused", &path).await.is_err());
        assert!(prepare("unused", Path::new("relative.json")).await.is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinks_including_dangling_destinations() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let parent = dir.path().canonicalize()?;
        let file = parent.join("backup.json");
        let link = parent.join("alias.json");
        std::os::unix::fs::symlink(&file, &link)?;
        assert!(stage(&link).is_err());
        fs::write(file, DATA)?;
        assert!(prepare("unused", &link).await.is_err());
        Ok(())
    }
}
