use crate::editor;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub query: String,
    pub variables: String,
}

impl Draft {
    pub fn variables(&self) -> Result<Value> {
        let text = self.variables.trim();
        let value: Value = serde_json::from_str(if text.is_empty() { "{}" } else { text })
            .context("Invalid JSON variables")?;
        ensure!(value.is_object(), "Variables must be a JSON object");
        Ok(value)
    }
}

pub struct Library {
    path: PathBuf,
    source: Option<Vec<u8>>,
    pub entries: BTreeMap<String, Draft>,
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    ensure!(!path.is_symlink(), "Refusing a symlinked query library");
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT, "Query library exceeds 4 MiB");
    Ok(Some(bytes))
}

fn validate(name: &str, draft: &Draft) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && name.len() <= 100 && !name.chars().any(char::is_control),
        "Choose a name of 1–100 bytes"
    );
    ensure!(
        !draft.query.trim().is_empty(),
        "Enter a GraphQL operation first"
    );
    editor::validate(&draft.query)?;
    editor::validate(&draft.variables)?;
    draft.variables()?;
    Ok(())
}

impl Library {
    pub fn load(workspace: &Path) -> Result<Self> {
        let path = workspace.with_added_extension("lazydefra-queries.json");
        let source = read(&path)?;
        let entries = match &source {
            None => BTreeMap::new(),
            Some(bytes) => serde_json::from_slice::<BTreeMap<String, Draft>>(bytes)
                .context("Invalid query library")?,
        };
        for (name, draft) in &entries {
            validate(name, draft)?;
        }
        Ok(Self {
            path,
            source,
            entries,
        })
    }

    // Names are keys, never paths. Only explicit saves persist variables.
    pub fn save(mut self, name: String, draft: Draft) -> Result<()> {
        validate(&name, &draft)?;
        self.entries.insert(name, draft);
        let data = serde_json::to_vec_pretty(&self.entries)?;
        ensure!(data.len() <= LIMIT, "Query library would exceed 4 MiB");
        let parent = self
            .path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&data)?;
        if self.source.is_some() {
            ensure!(
                read(&self.path)? == self.source,
                "Query library changed; reopen before saving"
            );
            tmp.persist(self.path)?;
        } else {
            tmp.persist_noclobber(self.path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_multiline_and_reject_stale_overwrite() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let cfg = tmp.path().join("nodes.toml");
        let draft = Draft {
            query: "query Books($q: String!) {\n  Book(filter: {title: {_eq: $q}}) { title }\n}"
                .into(),
            variables: r#"{"q":"三体"}"#.into(),
        };
        Library::load(&cfg)?.save("books".into(), draft.clone())?;
        let stale = Library::load(&cfg)?;
        assert_eq!(stale.entries["books"], draft);
        Library::load(&cfg)?.save("copy".into(), draft.clone())?;
        assert!(stale.save("overwrite".into(), draft.clone()).is_err());
        assert_eq!(Library::load(&cfg)?.entries["copy"], draft);
        assert!(
            Library::load(&tmp.path().join("other.toml"))?
                .entries
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn variables_must_be_an_object() {
        for variables in ["[]", "null", "42", "{bad}"] {
            let draft = Draft {
                query: "{ Book { title } }".into(),
                variables: variables.into(),
            };
            assert!(draft.variables().is_err());
        }
    }
}
