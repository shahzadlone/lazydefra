use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Inspect {
    Node,
    Policy,
    Storage,
}

pub fn validate_identity(name: &str) -> Result<()> {
    // Defra accepts raw, 0x-prefixed and type-prefixed hex private keys. Never
    // echo rejected input, even as part of a validation error.
    let has_key = name
        .split(|c: char| !c.is_ascii_hexdigit())
        .any(|part| part.len() >= 64);
    ensure!(
        !name.is_empty()
            && name.trim() == name
            && !name.starts_with('-')
            && !matches!(
                name,
                "." | ".."
                    | "peer-key"
                    | "node-identity-key"
                    | "encryption-key"
                    | "encryption-key-previous"
                    | "searchable-encryption-key"
            )
            && !has_key
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " ._-@".contains(c)),
        "Enter a keyring alias (letters, digits, spaces, . _ - @), not a flag or private key"
    );
    Ok(())
}

// `keyring list` prints names only, not key types. Exclude Defra's own
// service keys; the CLI checks the selected identity when it signs a request.
fn aliases(output: &str) -> Result<Vec<String>> {
    let mut lines = output.lines();
    match lines.next() {
        Some("No keys found in the keyring.") if lines.next().is_none() => return Ok(Vec::new()),
        Some("Keys in the keyring:") => {}
        _ => bail!("Unknown keyring listing; enter a keyring alias manually"),
    }
    let mut names = Vec::new();
    for line in lines {
        let name = line
            .strip_prefix("- ")
            .context("Unknown keyring entry; enter a keyring alias manually")?;
        if validate_identity(name).is_err() {
            continue;
        }
        names.push(name.to_owned());
    }
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

pub async fn identities(binary: &str, node: &Node) -> Result<Vec<String>> {
    let mut args = target(node, "keyring", &[])?;
    args.push("list".into());
    let output = checked(binary, &args)
        .await
        .map_err(|e| anyhow::anyhow!("Cannot list keyring; enter an alias manually. {e:#}"))?;
    aliases(&output)
}

// The CLI exposes document policy writes but no policy-get command. Newer
// `collection describe` reports active bindings, not the policy definitions.
#[derive(Deserialize, Serialize)]
struct Collection {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Policy")]
    policy: Option<Binding>,
}

#[derive(Deserialize, Serialize)]
struct Binding {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "ResourceName")]
    resource: String,
}

fn bindings(output: &str, subject: &str) -> Result<String> {
    let mut rows: Vec<Collection> = serde_json::from_str(output)
        .context("Expected collection metadata; upgrade DefraDB and its CLI for policy bindings")?;
    rows.retain(|row| {
        row.policy
            .as_ref()
            .is_some_and(|p| subject.is_empty() || row.name == subject || p.id == subject)
    });
    if rows.is_empty() {
        return Ok("No matching document policy bindings on visible active collections.".into());
    }
    Ok(serde_json::to_string_pretty(&rows)?)
}

pub async fn inspect(
    binary: &str,
    node: &Node,
    identity: Option<&str>,
    kind: Inspect,
    subject: &str,
) -> Result<String> {
    let mut args = scoped_args(node, identity, &[])?;
    match kind {
        Inspect::Node => {
            let prefix = args.len();
            args.extend(["acp", "node", "status"].map(String::from));
            let status = checked(binary, &args).await?;
            args.truncate(prefix);
            args.push("node-identity".into());
            let did = checked(binary, &args)
                .await
                .unwrap_or_else(|e| format!("Unavailable: {e:#}"));
            Ok(format!("Node ACP\n{status}\n\nNode identity\n{did}"))
        }
        Inspect::Policy => {
            args.extend(["collection", "describe"].map(String::from));
            let output = checked(binary, &args).await.map_err(|e| {
                anyhow::anyhow!(
                    "Policy bindings require a CLI with unfiltered collection describe (upgrade v0.20.0). {e:#}"
                )
            })?;
            bindings(&output, subject.trim())
        }
        Inspect::Storage => {
            args.extend(["storage", "stats"].map(String::from));
            checked(binary, &args).await.map_err(|e| {
                anyhow::anyhow!(
                    "Storage stats require DefraDB and a CLI supporting client storage stats (upgrade v0.20.0). {e:#}"
                )
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_flags_paths_and_keys_without_echoing_secrets() {
        for name in [
            "",
            " ",
            ".",
            "..",
            "../a",
            "--url",
            "-i",
            "a\nb",
            "a\0",
            "encryption-key",
            "searchable-encryption-key",
            "node-identity-key",
        ] {
            assert!(validate_identity(name).is_err());
        }
        let hex = "a".repeat(64);
        for prefix in ["", "0x", "secp256r1:", "--identity="] {
            let error = validate_identity(&format!("{prefix}{hex}")).unwrap_err();
            assert!(!error.to_string().contains(&hex));
        }
    }

    #[test]
    fn shows_only_alias_candidates_from_a_names_only_listing() {
        let output = "Keys in the keyring:\n- work.2\n- node-identity-key\n- peer-key\n\
                      - searchable-encryption-key\n- --url\n- Alice A\n- work.2\n";
        assert_eq!(aliases(output).unwrap(), ["Alice A", "work.2"]);
        assert!(
            aliases("No keys found in the keyring.\n")
                .unwrap()
                .is_empty()
        );
        assert!(aliases("Keys in the keyring:\n- Alice\nunexpected data").is_err());
    }

    #[test]
    fn distinguishes_visible_bindings_from_legacy_introspection() {
        let output = r#"[
            {"Name":"Book","Policy":{"ID":"p1","ResourceName":"books"}},
            {"Name":"Library","Policy":{"ID":"p1","ResourceName":"libraries"}},
            {"Name":"Card","Policy":{"ID":"p2","ResourceName":"cards"}},
            {"Name":"Unbound"}
        ]"#;
        let names = |subject| {
            serde_json::from_str::<Vec<Collection>>(&bindings(output, subject).unwrap())
                .unwrap()
                .into_iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["Book", "Library", "Card"]);
        assert_eq!(names("p1"), ["Book", "Library"]);
        assert_eq!(names("Card"), ["Card"]);
        assert!(bindings(output, "p").unwrap().contains("No matching"));
        assert!(bindings(r#"{"name":"Book","fields":[]}"#, "Book").is_err());
    }
}
