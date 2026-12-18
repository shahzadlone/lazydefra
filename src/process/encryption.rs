use super::{Node, checked, scoped_args, signed};
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::fmt::Write;

pub fn collection(input: &str) -> Result<&str> {
    let name = input.trim();
    ensure!(
        name.len() <= 256 && crate::api::identifier(name) && !name.starts_with('_'),
        "Enter one collection name"
    );
    Ok(name)
}

// Report only explicit profile switches. The server can also read environment,
// config and keyring state; these switches do not prove encryption is active.
fn setting(args: &[String], flag: &str) -> &'static str {
    let mut values = args.iter().filter_map(|arg| {
        let (key, value) = arg.split_once('=').unwrap_or((arg, "true"));
        (key == flag).then_some(value)
    });
    match (values.next(), values.next()) {
        (Some("true"), None) => "true",
        (Some("false"), None) => "false",
        (None, _) => "not specified",
        _ => "unknown",
    }
}

#[derive(Deserialize)]
struct Index<'a> {
    #[serde(rename = "FieldName")]
    field: &'a str,
    #[serde(rename = "Type")]
    kind: &'a str,
}

fn indexes(output: &str) -> Option<String> {
    let rows: Vec<Index> = serde_json::from_str(output).ok()?;
    if rows.is_empty() {
        return Some("none reported".into());
    }
    let mut summary = String::new();
    for row in rows {
        if row.kind != "equality" || !crate::api::identifier(row.field) || row.field.len() > 256 {
            return None;
        }
        writeln!(summary, "  {} · equality", row.field).ok()?;
    }
    Some(summary)
}

pub async fn inspect(binary: &str, node: &Node, alias: &str, name: &str) -> Result<String> {
    let name = collection(name)?;
    let args = scoped_args(
        node,
        Some(alias),
        &[
            "encrypted-index".into(),
            "list".into(),
            "--collection".into(),
            name.into(),
        ],
    )?;
    let (result, access) = tokio::join!(
        checked(binary, &args),
        signed::visibility(binary, node, alias, name, None)
    );
    let mut text = format!("{name} · {alias}\nDocument sample: {}\n", access?);
    match result.as_deref().ok().and_then(indexes) {
        Some(summary) => writeln!(text, "Encrypted indexes:\n{summary}")?,
        None => writeln!(text, "Encrypted indexes: unavailable")?,
    }
    text.push_str("\nProfile flags · not live state\n");
    for flag in [
        "--at-rest-encryption",
        "--no-encryption",
        "--no-searchable-encryption",
    ] {
        writeln!(text, "{flag}: {}", setting(&node.start_args, flag))?;
    }
    text.push_str(
        "Live at-rest state: unknown\nVisibility does not prove decryption.\nNo keys requested.",
    );
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unexpected_metadata_is_not_echoed_or_treated_as_no_indexes() {
        let response = r#"[{"FieldName":"title","Type":"equality","extra":"private"}]"#;
        assert_eq!(indexes(response).unwrap(), "  title · equality\n");
        assert!(indexes(&response.replace("equality", "private")).is_none());
        assert!(indexes(&response.replace("title", "bad field")).is_none());
        assert!(indexes("{}").is_none());
        assert_eq!(indexes("[]").unwrap(), "none reported");
        let args = [
            "--at-rest-encryption=private".into(),
            "--no-encryption=false".into(),
        ];
        assert_eq!(setting(&args, "--at-rest-encryption"), "unknown");
        assert_eq!(setting(&args, "--no-encryption"), "false");
        assert_eq!(
            setting(&args, "--no-searchable-encryption"),
            "not specified"
        );
    }
}
