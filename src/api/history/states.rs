use super::*;
use crate::api::{
    documents::{Action, Review},
    edit::Target,
};
use std::sync::Arc;

fn crdt(field: &Value) -> &'static str {
    match field["Typ"].as_u64() {
        Some(1) => "LWW",
        Some(4) => "PN-counter",
        Some(5) => "P-counter",
        Some(6) => "Text",
        Some(7) => "JSON",
        _ => "other CRDT",
    }
}

impl History {
    fn target(&self) -> Result<Target<'_>> {
        Target::from_schema(self.api, &self.collection, &self.definition)
    }

    // A cid argument alone is not evidence that a server honored it. Both
    // supported engines start _version at the requested composite; they may
    // return ancestors too, even with limit:1. Reject a different tip.
    async fn state(&self, client: &Client, node: &Node, index: usize) -> Result<Value> {
        let commit = &self.commits[index];
        let target = self.target()?;
        let mut query = format!(
            "query {{ {}(docID:\"{}\",cid:\"{}\") {{ _docID _version(limit:1,order:{{height:DESC}}) {{ cid docID fieldName collectionID height }}",
            self.collection, self.id, commit.cid
        );
        for name in target.fields.keys() {
            write!(query, " {name}")?;
        }
        query.push_str(" } }");
        let mut data = data(execute(client, node, self.api, &query).await?)?;
        let [row] = data
            .get_mut(&self.collection)
            .and_then(Value::as_array_mut)
            .context("Missing historical result")?
            .as_mut_slice()
        else {
            bail!("Expected exactly one visible historical document")
        };
        let versions = row
            .as_object_mut()
            .and_then(|r| r.remove("_version"))
            .context("No historical version evidence")?;
        let tip = &versions[0];
        ensure!(
            tip["cid"] == commit.cid
                && tip["docID"] == self.id
                && tip["fieldName"] == "_C"
                && tip["height"] == commit.height
                && tip["collectionID"] == self.definition["CollectionID"]
                && target.snapshot(row)? == self.id,
            "Historical read does not match the requested commit and document"
        );
        Ok(row.take())
    }

    pub async fn compare(
        &self,
        client: &Client,
        node: &Node,
        a: usize,
        b: usize,
    ) -> Result<String> {
        ensure!(a != b, "Choose a different row from the pinned commit");
        let (left, right) =
            tokio::try_join!(self.state(client, node, a), self.state(client, node, b))?;
        let mut out = format!(
            "#{} → #{} · {} · node-reported values\n- {}\n+ {}\n",
            a + 1,
            b + 1,
            self.graph.relation(a, b),
            self.commits[a].cid,
            self.commits[b].cid
        );
        let mut changed = false;
        for (name, field) in self.target()?.fields {
            if left[name] != right[name] {
                changed = true;
                writeln!(
                    out,
                    "\n{name} · {}\n- {}\n+ {}",
                    crdt(field),
                    left[name],
                    right[name]
                )?;
            }
        }
        if !changed {
            out.push_str("\nNo differences in the visible stored fields");
        }
        Ok(out)
    }

    pub async fn inspect(&self, client: &Client, node: &Node, index: usize) -> Result<String> {
        let commit = &self.commits[index];
        let mut out = format!(
            "#{} · height {} · node-reported state\n{}\n{}\n",
            index + 1,
            commit.height,
            commit.cid,
            self.graph.describe(index)
        );
        let target = self.target()?;
        for field in &commit.fields {
            let kind = target
                .fields
                .get(field.name.as_str())
                .map_or("unknown", |f| crdt(f));
            writeln!(
                out,
                "{} · {kind} · field height {}\n  {}",
                field.name, field.height, field.cid
            )?;
        }
        writeln!(out, "\nCollection version: {}", commit.version)?;
        for cid in &commit.parents {
            writeln!(out, "Parent: {cid}")?;
        }
        let selected = match self.state(client, node, index).await {
            Ok(row) => row,
            Err(e) => {
                writeln!(out, "State unavailable: {e:#}")?;
                return Ok(out);
            }
        };
        // Inspect both inputs of a binary merge. Do not silently choose a
        // subset as an explanation of an n-way merge.
        let mut inputs = Vec::new();
        if commit.parents.len() <= 2 {
            for cid in &commit.parents {
                if let Some(i) = self.commits.iter().position(|c| c.cid == *cid)
                    && let Ok(row) = self.state(client, node, i).await
                {
                    inputs.push((i, row));
                }
            }
        }
        if inputs.len() != commit.parents.len() {
            writeln!(
                out,
                "Parent comparison incomplete · pin individual rows to compare"
            )?;
        }
        writeln!(out, "\nStored fields · current schema")?;
        for (name, field) in target.fields {
            let value = &selected[name];
            let direct = commit.fields.iter().any(|f| f.name == name);
            writeln!(
                out,
                "{name} · {}{}",
                crdt(field),
                if direct { " · written here" } else { "" }
            )?;
            for (i, row) in &inputs {
                writeln!(out, "- #{} {}", i + 1, row[name])?;
            }
            writeln!(out, "+ #{} {value}", index + 1)?;
            if let [(a, left), (b, right)] = inputs.as_slice()
                && left[name] != right[name]
                && !direct
            {
                let matching = if value == &left[name] {
                    Some(*a)
                } else if value == &right[name] {
                    Some(*b)
                } else {
                    None
                };
                if let Some(i) = matching {
                    writeln!(out, "  Result matches #{}", i + 1)?;
                    let priority = |i: usize| {
                        self.commits[i]
                            .fields
                            .iter()
                            .find(|f| f.name == name)
                            .map(|f| f.height)
                    };
                    if field["Typ"] == 1
                        && self.definition["VersionID"] == commit.version
                        && self.commits[*a].version == commit.version
                        && self.commits[*b].version == commit.version
                        && let (Some(x), Some(y)) = (priority(*a), priority(*b))
                    {
                        if x == y {
                            writeln!(out, "  LWW tie at {x} · greater canonical bytes win")?;
                        } else if (x > y) == (i == *a) {
                            writeln!(out, "  LWW · higher field priority wins ({x} vs {y})")?;
                        }
                    }
                } else {
                    writeln!(out, "  Result differs from both parents")?;
                }
            }
        }
        Ok(out)
    }

    pub fn candidates(&self, index: usize) -> Result<Vec<String>> {
        ensure!(self.graph.complete, "Incomplete history · restore disabled");
        ensure!(
            self.definition["VersionID"] == self.commits[index].version,
            "Collection version changed · restore disabled"
        );
        let fields = self
            .target()?
            .fields
            .into_iter()
            .filter(|(name, f)| {
                !name.starts_with('_')
                    && f["Typ"] == 1
                    && matches!(
                        f["Kind"].as_u64(),
                        Some(2 | 4 | 6 | 8 | 10 | 11 | 15 | 23..=27)
                    )
            })
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        ensure!(
            !fields.is_empty(),
            "No supported last-write-wins scalar fields"
        );
        Ok(fields)
    }

    pub async fn restore(
        &self,
        client: &Client,
        node: &Node,
        index: usize,
        name: &str,
    ) -> Result<Review> {
        ensure!(!node.readonly, "Read-only profile · restore disabled");
        ensure!(
            self.candidates(index)?.iter().any(|n| n == name),
            "Unsupported field"
        );
        let proof = self.proof(client, node, index).await?;
        ensure!(proof.verified, "Restore blocked · {}", proof.text);
        let mut source = self.state(client, node, index).await?;
        let value = source[name].take();
        ensure!(!value.is_null(), "Cannot restore a null or hidden value");
        let current = self.target()?.read(client, node, &self.id).await?;
        let patch = serde_json::Value::Object([(name.to_owned(), value)].into_iter().collect());
        let mut review = documents::prepare(
            client,
            node,
            &self.collection,
            Action::Update,
            Arc::new(vec![current]),
            patch,
        )
        .await?;
        ensure!(
            review.definition == self.definition,
            "Schema changed; reopen Time Travel"
        );
        self.unchanged(client, node).await?;
        review.text = format!(
            "Restore {name} from #{} as a NEW commit\n{}\nVerified path · value supplied by node, not proven\n{}",
            index + 1,
            self.commits[index].cid,
            review.text
        );
        Ok(review)
    }

    pub async fn apply(&self, client: &Client, node: &Node, review: Review) -> Result<String> {
        ensure!(!node.readonly, "Read-only profile · restore disabled");
        self.unchanged(client, node).await?;
        review.apply(client, node).await
    }
}
