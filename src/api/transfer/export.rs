use super::*;
use std::io::Write;
use tokio::sync::mpsc;

fn destination(path: &Path) -> Result<NamedTempFile> {
    backup::check_path(path)?;
    ensure!(
        !path.try_exists()?,
        "File already exists; choose a new path"
    );
    Ok(NamedTempFile::new_in(
        path.parent().context("Missing directory")?,
    )?)
}

fn fixture(kinds: &BTreeMap<String, u64>, seed: u32, index: usize) -> Result<Value> {
    let mut values = serde_json::Map::new();
    for (i, (field, kind)) in kinds.iter().enumerate() {
        let n = seed
            .wrapping_mul(65537)
            .wrapping_add(i as u32)
            .wrapping_add(index as u32)
            & 0x7fffffff;
        let value = match kind {
            2 | 15 => Value::Bool(n % 2 == 1),
            4 | 23 => n.into(),
            6 | 8 | 24 | 25 => ((n % 1_000_000) as f64 + 0.5).into(),
            11 | 26 => format!("{field}-{seed}-{}", index + 1).into(),
            _ => bail!(
                "Cannot generate {field}: {}",
                schema_view::scalar_type(*kind)
            ),
        };
        values.insert(field.clone(), value);
    }
    Ok(values.into())
}

fn recipe(input: &str) -> Result<(usize, u32)> {
    let mut args = input.split_whitespace();
    let (Some(count), Some(seed), None) = (args.next(), args.next(), args.next()) else {
        bail!("Enter count and seed, e.g. 25 42")
    };
    let count = count.parse().context("Invalid count")?;
    ensure!((1..=MAX_ROWS).contains(&count), "Choose 1–{MAX_ROWS} rows");
    Ok((
        count,
        seed.parse().context("Expected unsigned 32-bit seed")?,
    ))
}

async fn pages(
    client: &Client,
    node: &Node,
    catalog: &studio::Catalog,
    name: &str,
    tx: mpsc::Sender<Vec<Value>>,
) -> Result<()> {
    let target = edit::Target::from_schema(catalog.api, name, &catalog.definitions[name])?;
    let fields = target.fields.keys().copied().collect::<Vec<_>>().join(" ");
    let mut offset = 0;
    let mut last = String::new();
    loop {
        let query = format!(
            "{{ {name}(limit:10, offset:{offset}, order:{{_docID:ASC}}) {{ _docID {fields} }} }}"
        );
        let mut data = query_data(execute(client, node, catalog.api, &query).await?)?;
        let rows = data[name].as_array_mut().context("Missing export page")?;
        ensure!(rows.len() <= 10, "Unexpected page size");
        if rows.is_empty() {
            break;
        }
        offset += rows.len();
        ensure!(
            offset <= MAX_ROWS,
            "More than {MAX_ROWS} rows; use a whole-node backup"
        );
        for row in &mut *rows {
            let id = target.snapshot(row)?;
            ensure!(
                id > last.as_str(),
                "Export order changed; check concurrent edits"
            );
            last.clear();
            last.push_str(id);
            row.as_object_mut().unwrap().remove("_docID");
            target.validate(row)?;
        }
        if tx.send(std::mem::take(rows)).await.is_err() {
            break;
        }
    }
    Ok(())
}

pub(super) async fn stage(
    client: &Client,
    node: &Node,
    request: Request,
    catalog: &studio::Catalog,
    text: &mut String,
) -> Result<(NamedTempFile, PathBuf)> {
    let Request {
        kind,
        collection: name,
        path,
        options,
        ids,
    } = request;
    let format = format(&path)?;
    let path_for_file = path.clone();
    let mut file = spawn_blocking(move || destination(&path_for_file)).await??;
    writeln!(text, "New plaintext file · no overwrite")?;
    let (file, count) = if kind == Kind::Backup {
        ensure!(
            matches!(format, Format::Json),
            "Use .json for a selection backup"
        );
        collection(&name)?;
        let bundle = bundle::collect(client, node, catalog, &name, &ids).await?;
        writeln!(
            text,
            "{} selected in {name} + stored dependencies",
            ids.len()
        )?;
        for row in bundle.rows() {
            writeln!(text, "  {} {}", row.collection, row.id)?;
        }
        spawn_blocking(move || {
            let mut output = io::BufWriter::new(&mut file);
            bundle.write(&mut output)?;
            output.flush()?;
            drop(output);
            finish(file, bundle.rows().len())
        })
        .await??
    } else {
        let kinds = flat_schema(catalog, &name)?;
        let recipe = if kind == Kind::Generate {
            let (count, seed) = recipe(&options)?;
            ensure!(
                count <= 2 || kinds.values().any(|kind| !matches!(kind, 2 | 15)),
                "Boolean-only fixtures repeat after two rows"
            );
            writeln!(
                text,
                "Seed {seed} · first row: {}",
                fixture(&kinds, seed, 0)?
            )?;
            Some((count, seed))
        } else {
            writeln!(
                text,
                "All visible rows · not the page or search filter\nNo IDs or history · not a point-in-time snapshot"
            )?;
            None
        };
        describe(&name, &kinds, text)?;
        let (tx, mut rx) = mpsc::channel::<Vec<Value>>(1);
        let worker = spawn_blocking(move || {
            let mut writer = flat::Writer::new(
                Limited(&mut file, backup::MAX_BYTES as usize),
                format,
                &kinds,
            )?;
            let mut count = 0;
            let mut write = |row: &Value| -> Result<()> {
                check_size(row)?;
                writer.row(row)?;
                count += 1;
                Ok(())
            };
            if let Some((rows, seed)) = recipe {
                for index in 0..rows {
                    write(&fixture(&kinds, seed, index)?)?;
                }
            } else {
                while let Some(page) = rx.blocking_recv() {
                    for row in page {
                        write(&row)?;
                    }
                }
            }
            writer.finish()?;
            finish(file, count)
        });
        if recipe.is_none() {
            pages(client, node, catalog, &name, tx).await?;
        }
        worker.await??
    };
    writeln!(text, "{count} documents")?;
    ensure!(count > 0, "No visible documents to export");
    Ok((file, path))
}

fn finish(file: NamedTempFile, count: usize) -> Result<(NamedTempFile, usize)> {
    file.as_file().sync_all()?;
    Ok((file, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixtures_are_repeatable_typed_and_bounded() {
        let kinds = BTreeMap::from([
            ("title".into(), 11),
            ("price".into(), 6),
            ("count".into(), 23),
            ("active".into(), 2),
        ]);
        let row = fixture(&kinds, u32::MAX, 9999).unwrap();
        for (name, kind) in &kinds {
            assert!(edit::compatible(*kind, &row[name]));
        }
        assert_eq!(row, fixture(&kinds, u32::MAX, 9999).unwrap());
        assert_ne!(row, fixture(&kinds, 1, 9999).unwrap());
        assert_ne!(row, fixture(&kinds, u32::MAX, 9998).unwrap());
        assert_eq!(recipe("10000 0").unwrap(), (10000, 0));
        for input in ["0 42", "10001 42", "2 -1", "1 42 2"] {
            assert!(recipe(input).is_err());
        }
    }
}
