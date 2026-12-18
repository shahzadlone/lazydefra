//! Portable, create-only transfers, independent of the CLI's whole-node backup format.
mod bundle;
mod export;
mod flat;
mod import;

use super::{
    Client, Context, Node, Result, Value, bail, documents, edit, ensure, execute, identifier,
    query_data, schema_view, studio,
};
use crate::process::backup;
use flat::Format;
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use tokio::task::spawn_blocking;

const MAX_ROWS: usize = 10_000;
const MAX_ROW: usize = 128 * 1024;

struct Limited<W>(W, usize);
impl<W: io::Write> io::Write for Limited<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.1 {
            return Err(io::Error::other("Transfer size limit exceeded"));
        }
        let written = self.0.write(bytes)?;
        self.1 -= written;
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn check_size(values: &Value) -> Result<()> {
    serde_json::to_writer(Limited(io::sink(), MAX_ROW), values).context("Document exceeds 128 KiB")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Export,
    Import,
    Generate,
    Backup,
    Restore,
}

impl Kind {
    pub fn writes_node(self) -> bool {
        matches!(self, Self::Import | Self::Restore)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Export => "Export collection",
            Self::Import => "Import rows",
            Self::Generate => "Generate fixtures",
            Self::Backup => "Back up selection",
            Self::Restore => "Restore selection",
        }
    }
}

pub struct Request {
    pub kind: Kind,
    pub collection: String,
    pub path: PathBuf,
    pub options: String,
    pub ids: Vec<String>,
}

enum Plan {
    Publish(NamedTempFile, PathBuf),
    Create(Box<import::Batch>),
}

pub struct Review {
    pub text: String,
    name: String,
    url: String,
    plan: Plan,
}

fn format(path: &Path) -> Result<Format> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("csv") => Ok(Format::Csv),
        Some("json") => Ok(Format::Json),
        _ => bail!("Choose a .csv or .json file"),
    }
}

fn collection(name: &str) -> Result<()> {
    ensure!(
        name.len() <= 256 && identifier(name) && !name.starts_with('_'),
        "Enter a valid collection name"
    );
    Ok(())
}

fn flat_schema(catalog: &studio::Catalog, name: &str) -> Result<BTreeMap<String, u64>> {
    collection(name)?;
    let definition = catalog
        .definitions
        .get(name)
        .with_context(|| format!("Create collection {name} first"))?;
    let target = edit::Target::from_schema(catalog.api, name, definition)?;
    let mut kinds = BTreeMap::new();
    for (field, definition) in target.fields {
        let kind = definition["Kind"].as_u64().unwrap();
        ensure!(
            kind != 1,
            "{name}.{field} is a relation ID; use selection backup and restore"
        );
        ensure!(
            !field.starts_with('_') && definition["Typ"] == 1 && matches!(kind,2..=15|18..=31),
            "Unsupported stored field {name}.{field}"
        );
        kinds.insert(field.to_owned(), kind);
    }
    ensure!(!kinds.is_empty(), "No stored fields in {name}");
    Ok(kinds)
}

fn describe(name: &str, kinds: &BTreeMap<String, u64>, text: &mut String) -> Result<()> {
    writeln!(text, "{name} · stored fields")?;
    for (field, kind) in kinds {
        writeln!(text, "  {field}: {}", schema_view::scalar_type(*kind))?;
    }
    Ok(())
}

pub async fn prepare(client: &Client, node: &Node, request: Request) -> Result<Review> {
    ensure!(
        !request.kind.writes_node() || !node.readonly,
        "Read-only profile · import disabled"
    );
    let mut text = format!(
        "{} · {} · unsigned HTTP\n{}\n{}\n",
        request.kind.label(),
        node.name,
        node.url,
        request.path.display()
    );
    let catalog = studio::catalog(client, node).await?;
    let plan = if request.kind.writes_node() {
        let mut batch = spawn_blocking(move || import::stage(request, catalog)).await??;
        batch.preflight(client, node).await?;
        batch.preview(0, &mut text).await?;
        Plan::Create(batch)
    } else {
        let (file, path) = export::stage(client, node, request, &catalog, &mut text).await?;
        Plan::Publish(file, path)
    };
    Ok(Review {
        text,
        name: node.name.clone(),
        url: node.url.clone(),
        plan,
    })
}

impl Review {
    pub async fn turn(&mut self, delta: isize) -> Result<()> {
        if let Plan::Create(batch) = &mut self.plan {
            batch.preview(delta, &mut self.text).await?;
        }
        Ok(())
    }
    pub async fn apply(self, client: &Client, node: &Node) -> Result<String> {
        ensure!(
            node.url == self.url && node.name == self.name,
            "Reviewed profile changed"
        );
        match self.plan {
            Plan::Create(batch) => batch.apply(client, node).await,
            Plan::Publish(file, path) => {
                spawn_blocking(move || {
                    backup::check_path(&path)?;
                    file.persist_noclobber(&path)
                        .context("Cannot publish without overwriting; choose a new path")?;
                    Ok(format!(
                        "Saved {}\nPlaintext · keep private",
                        path.display()
                    ))
                })
                .await?
            }
        }
    }
}
