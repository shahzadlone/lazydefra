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

// Both supported servers default to this limit for inline imports.
const MAX_BYTES: u64 = 100 * 1024 * 1024;
const PREVIEW: usize = 20;
const CHECK_TARGET: &str = "Some documents may have been created. Inspect the target before retrying; check matching schemas, permissions and development mode.";

#[derive(Debug)]
pub struct Restore {
    pub summary: String,
    snapshot: NamedTempFile,
    bytes: u64,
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

fn check_path(path: &Path) -> Result<()> {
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
        "{}\n{bytes} bytes · {} collections · {} documents",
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
    file: &NamedTempFile,
) -> Result<()> {
    // v0.20 requires development mode on the client as well as the node.
    let path = file.path().to_str().context("Use a UTF-8 temp directory")?;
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

fn stage(path: &Path) -> Result<NamedTempFile> {
    check_path(path)?;
    ensure!(!path.try_exists()?, "Choose a new file; backup path exists");
    // The CLI truncates its argument. Give it only a private sibling file.
    NamedTempFile::new_in(path.parent().context("Missing backup directory")?)
        .context("Cannot create a private backup in this directory")
}

fn publish(path: &Path, staged: NamedTempFile) -> Result<String> {
    check_path(staged.path())?;
    let file = staged.reopen()?;
    let summary = describe(path, &file, size(&file)?)?;
    file.sync_all()?;
    staged
        .persist_noclobber(path)
        .context("Cannot publish backup without overwriting; choose a new writable path")?;
    Ok(format!("Exported documents to {summary}"))
}

pub async fn export(
    binary: &str,
    node: &Node,
    identity: Option<&str>,
    path: &Path,
) -> Result<String> {
    ensure!(!node.readonly, "Backup disabled for read-only nodes");
    let path = path.to_owned();
    let (path, staged) = spawn_blocking(move || stage(&path).map(|file| (path, file))).await??;
    cli(binary, node, identity, "export", &staged).await?;
    spawn_blocking(move || publish(&path, staged)).await?
}

pub async fn prepare(path: &Path) -> Result<Restore> {
    let path = path.to_owned();
    spawn_blocking(move || {
        check_path(&path)?;
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let source = options.read(true).open(&path).context("Cannot open backup")?;
        let bytes = size(&source)?;
        let mut snapshot = NamedTempFile::new()?;
        let copied = std::io::copy(&mut source.take(MAX_BYTES + 1), &mut snapshot)?;
        ensure!(copied == bytes, "Backup changed while reading; review again");
        snapshot.rewind()?;
        let mut summary = describe(&path, snapshot.as_file(), bytes)?;
        snapshot.rewind()?;
        summary.push_str(
            "\nImport this snapshot into matching schemas. IDs can change; failures can leave partial writes.\nWith a named identity the v0.20 CLI may retry internally.",
        );
        Ok(Restore {
            summary,
            snapshot,
            bytes,
        })
    })
    .await?
}

pub async fn restore(
    binary: &str,
    node: &Node,
    identity: Option<&str>,
    restore: Restore,
) -> Result<String> {
    ensure!(!node.readonly, "Restore disabled for read-only nodes");
    if identity.is_some() {
        cli(binary, node, identity, "import", &restore.snapshot).await?;
    } else {
        // Avoid the release CLI's internal POST retries. Use the very handle
        // reviewed above, never a second open of the user's source path.
        let file = tokio::fs::File::from_std(restore.snapshot.into_file());
        let response = crate::api::client()?
            .post(format!("{}/api/v1/backup/import", node.url))
            .timeout(CLIENT_TIMEOUT)
            .header(CONTENT_TYPE, "application/json")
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
    use std::io::Write;

    const DATA: &str = r#"{"Book":[{"_docID":"original","_docIDNew":"alias","title":"private title"},{"title":"second"}],"Paper":[]}"#;

    #[test]
    fn export_never_clobbers_even_if_destination_appears_during_export() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("new.json");
        let mut staged = stage(&path)?;
        staged.write_all(DATA.as_bytes())?;
        fs::write(&path, "keep me")?;
        assert!(publish(&path, staged).is_err());
        assert_eq!(fs::read_to_string(&path)?, "keep me");
        assert!(stage(&path).is_err());
        Ok(())
    }

    #[test]
    fn export_only_publishes_valid_private_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("new.json");
        let mut staged = stage(&path)?;
        staged.write_all(b"not a backup")?;
        assert!(publish(&path, staged).is_err());
        assert!(!path.exists());
        let mut staged = stage(&path)?;
        staged.write_all(DATA.as_bytes())?;
        publish(&path, staged)?;
        assert_eq!(fs::read_to_string(&path)?, DATA);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
        }
        Ok(())
    }

    #[tokio::test]
    async fn review_pins_original_bytes_until_used_or_cancelled() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("snapshot source.json");
        fs::write(&path, DATA)?;
        let restore = prepare(&path).await?;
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
        ] {
            fs::write(&path, bad)?;
            let error = prepare(&path).await.unwrap_err();
            assert!(!format!("{error:#}").contains("private title"));
        }
        File::create(&path)?.set_len(MAX_BYTES + 1)?;
        assert!(prepare(&path).await.is_err());
        assert!(prepare(Path::new("relative.json")).await.is_err());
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
        assert!(prepare(&link).await.is_err());
        Ok(())
    }
}
