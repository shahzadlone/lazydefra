use super::*;
use ring::digest::{SHA256, digest};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::{self, BufWriter, Read, Write},
};
use tokio::io::{AsyncBufReadExt, AsyncSeekExt};

const PAGE: usize = 10;
type Rows = tokio::io::BufReader<tokio::fs::File>;

// Keep values on an anonymous file, not in memory or at a user-controlled path.
// The small selection format additionally carries source aliases for remapping.
struct Alias {
    collection: String,
    id: String,
    links: BTreeMap<String, String>,
}

pub(super) struct Batch {
    summary: String,
    header_len: usize,
    catalog: studio::Catalog,
    counts: BTreeMap<String, usize>,
    aliases: Vec<Alias>,
    rows: Rows,
    offsets: Vec<u64>,
    start: usize,
}

#[derive(Default)]
struct Index {
    offsets: Vec<u64>,
    size: u64,
    seen: HashMap<[u8; 32], usize>,
    counts: BTreeMap<String, usize>,
    buffer: Vec<u8>,
}

impl Index {
    fn push(&mut self, out: &mut impl Write, name: &str, values: &Value) -> Result<()> {
        ensure!(self.offsets.len() < MAX_ROWS, "More than {MAX_ROWS} rows");
        ensure!(
            values.as_object().is_some_and(|o| !o.is_empty()),
            "No stored values"
        );
        self.buffer.clear();
        self.buffer.extend_from_slice(name.as_bytes());
        serde_json::to_writer(&mut self.buffer, values)?;
        let key = digest(&SHA256, &self.buffer).as_ref().try_into().unwrap();
        if let Some(first) = self.seen.insert(key, self.offsets.len() + 1) {
            bail!("Duplicate input: same values as row {first}");
        }
        let bytes = &self.buffer[name.len()..];
        ensure!(bytes.len() <= MAX_ROW, "Document exceeds 128 KiB");
        self.offsets.push(self.size);
        self.size += bytes.len() as u64 + 1;
        ensure!(
            self.size <= backup::MAX_BYTES,
            "Staged data exceeds 100 MiB"
        );
        *self.counts.entry(name.to_owned()).or_default() += 1;
        out.write_all(bytes)?;
        out.write_all(b"\n")?;
        Ok(())
    }
}

pub(super) fn stage(request: Request, mut catalog: studio::Catalog) -> Result<Box<Batch>> {
    let Request {
        kind,
        collection: name,
        path,
        options,
        ..
    } = request;
    let format = format(&path)?;
    let (source, size) = backup::open(&path, &mut OpenOptions::new())?;
    let mut input = source.take(size + 1);
    let mut summary = String::new();
    let mut index = Index::default();
    let mut aliases = Vec::new();
    let mut output = BufWriter::new(tempfile::tempfile()?);
    if kind == Kind::Restore {
        ensure!(
            matches!(format, Format::Json) && size <= super::super::MAX_BODY as u64,
            "Choose a selection .json file up to 2 MiB"
        );
        let bundle = bundle::Bundle::read(&mut input, &catalog)?;
        for (i, row) in bundle.rows().iter().enumerate() {
            collection(&row.collection)?;
            index
                .push(&mut output, &row.collection, &row.values)
                .with_context(|| format!("Row {}", i + 1))?;
            aliases.push(Alias {
                collection: row.collection.clone(),
                id: row.id.clone(),
                links: row.links.clone(),
            });
        }
        writeln!(summary, "Stored links use new IDs in dependency order.")?;
    } else {
        let kinds = flat_schema(&catalog, &name)?;
        let target = edit::Target::from_schema(catalog.api, &name, &catalog.definitions[&name])?;
        flat::read(&mut input, format, &kinds, &options, |values| {
            target.validate(&values)?;
            for (key, kind) in &kinds {
                ensure!(
                    values.get(key).is_some() || edit::compatible(*kind, &Value::Null),
                    "Missing required field {key}"
                );
            }
            index.push(&mut output, &name, &values)
        })?;
        if !options.trim().is_empty() {
            writeln!(summary, "Field mapping: {options}")?;
        }
        describe(&name, &kinds, &mut summary)?;
    }
    ensure!(
        input.limit() == 1,
        "Source changed while reading; review again"
    );
    ensure!(!index.offsets.is_empty(), "No documents in file");
    catalog
        .definitions
        .retain(|name, _| index.counts.contains_key(name));
    let mut header = format!(
        "Create {} · IDs may change · not atomic\nNo visible conflicts · concurrent writes still possible\n",
        index.offsets.len()
    );
    for (name, count) in &index.counts {
        writeln!(header, "{name}: {count} · schema checked")?;
    }
    header.push_str(&summary);
    let file: File = output.into_inner().map_err(|error| error.into_error())?;
    Ok(Box::new(Batch {
        summary: header,
        header_len: 0,
        catalog,
        counts: index.counts,
        aliases,
        rows: Rows::new(tokio::fs::File::from_std(file)),
        offsets: index.offsets,
        start: 0,
    }))
}

impl Batch {
    fn collection(&self, index: usize) -> &str {
        self.aliases.get(index).map_or_else(
            || self.counts.first_key_value().unwrap().0.as_str(),
            |a| &a.collection,
        )
    }

    pub(super) async fn preflight(&self, client: &Client, node: &Node) -> Result<()> {
        for name in self.counts.keys() {
            let query = format!("{{ {name}(limit:1, showDeleted:true) {{ _docID }} }}");
            let data = query_data(execute(client, node, self.catalog.api, &query).await?)?;
            let rows = data[name]
                .as_array()
                .context("Could not establish destination visibility")?;
            ensure!(
                rows.is_empty(),
                "Destination conflict: {name} contains visible documents or tombstones. Use a fresh collection."
            );
        }
        Ok(())
    }

    pub(super) async fn preview(&mut self, delta: isize, text: &mut String) -> Result<()> {
        let start = self.start.saturating_add_signed(delta * PAGE as isize);
        if start >= self.offsets.len() {
            return Ok(());
        }
        self.start = start;
        self.rows
            .seek(io::SeekFrom::Start(self.offsets[start]))
            .await?;
        let end = (start + PAGE).min(self.offsets.len());
        if delta == 0 {
            text.push_str(&self.summary);
            self.header_len = text.len();
        }
        text.truncate(self.header_len);
        writeln!(
            text,
            "\nRows {}–{} of {} · [ previous / ] next",
            start + 1,
            end,
            self.offsets.len()
        )?;
        let mut line = String::new();
        for i in start..end {
            line.clear();
            ensure!(
                self.rows.read_line(&mut line).await? > 0,
                "Cannot read snapshot"
            );
            let name = self.collection(i);
            let alias = self.aliases.get(i).map_or("", |a| a.id.as_str());
            write!(text, "#{} {name} {alias} ", i + 1)?;
            let mut part = line.trim_end();
            while !part.is_empty() {
                let (chunk, rest) = part.split_at(part.floor_char_boundary(4096));
                writeln!(text, "{chunk}")?;
                part = rest;
            }
        }
        Ok(())
    }

    pub(super) async fn apply(mut self, client: &Client, node: &Node) -> Result<String> {
        ensure!(!node.readonly, "Read-only profile · import disabled");
        let current = studio::catalog(client, node).await?;
        ensure!(
            current.api == self.catalog.api
                && self
                    .catalog
                    .definitions
                    .iter()
                    .all(|(name, def)| current.definitions.get(name) == Some(def)),
            "Destination schema changed; review again"
        );
        self.preflight(client, node).await?;
        self.rows.rewind().await?;
        let total = self.offsets.len();
        let mut receipts = BTreeMap::new();
        let mut report = String::new();
        let mut line = String::new();
        for i in 0..total {
            line.clear();
            let result = async {
                self.rows
                    .read_line(&mut line)
                    .await
                    .context("Snapshot read failed")?;
                let mut values: Value = serde_json::from_str(&line).context("Snapshot damaged")?;
                let name = self.collection(i);
                let alias = self.aliases.get(i);
                if let Some(source) = alias {
                    for (field, target) in &source.links {
                        let id = values[field].as_str().context("Missing relation ID")?;
                        let actual: &String = receipts
                            .get(&(target.clone(), id.to_owned()))
                            .context("Missing dependency receipt")?;
                        values[field] = Value::String(actual.clone());
                    }
                }
                let target = edit::Target::from_schema(
                    self.catalog.api,
                    name,
                    &self.catalog.definitions[name],
                )?;
                let id = documents::add(client, node, self.catalog.api, name, &values)
                    .await
                    .map_err(|error| anyhow::anyhow!("{name}: {}", error.label()))?;
                let after = target
                    .read(client, node, &id)
                    .await
                    .map_err(|_| anyhow::anyhow!("{name} {id}: accepted but readback failed"))?;
                for (field, value) in values.as_object().unwrap() {
                    ensure!(
                        after.get(field) == Some(value),
                        "{name} {id}: accepted but {field} differs"
                    );
                }
                if let Some(source) = alias {
                    writeln!(report, "{name}: {} → {id}", source.id)?;
                    receipts.insert((source.collection.clone(), source.id.clone()), id);
                }
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = result {
                bail!(
                    "Import stopped · {i}/{total} verified\nRow {}: {error:#}\n{} not attempted. Partial writes possible.\nInspect before retrying.\n{report}",
                    i + 1,
                    total - i - 1
                );
            }
        }
        Ok(format!(
            "{total}/{total} verified · {}\nNew documents · IDs may change\n{report}",
            node.name
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn staging_rejects_duplicates_after_mapping_and_missing_required_fields() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().canonicalize()?.join("rows.json");
        let definition = json!({"Fields":[{"Name":"title","Kind":26,"Typ":1},{"Name":"pages","Kind":4,"Typ":1}]});
        for (input, reason) in [
            (
                r#"[{"label":"one","pages":1},{"pages":1,"label":"one"}]"#,
                "row 2: Duplicate",
            ),
            (r#"[{"label":"one"},{"label":null}]"#, "row 2"),
            (r#"[{"label":"one"},{}]"#, "row 2"),
        ] {
            std::fs::write(&path, input)?;
            let request = Request {
                kind: Kind::Import,
                collection: "Book".into(),
                path: path.clone(),
                options: r#"{"label":"title"}"#.into(),
                ids: vec![],
            };
            let catalog = studio::Catalog {
                api: "v1",
                definitions: BTreeMap::from([("Book".into(), definition.clone())]),
            };
            let error = stage(request, catalog).err().context("Bad data accepted")?;
            assert!(error.to_string().contains(reason), "{error:#}");
        }
        Ok(())
    }
}
