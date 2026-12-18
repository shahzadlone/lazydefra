use super::{Node, OUTPUT_LIMIT, operations, output, scoped_args};
use crate::api;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::fmt::Write;

const ARG_LIMIT: usize = 64 * 1024;
const DENIED: &str = "denied";
const TRANSPORT: &str = "transport failure";
const SIGNING: &str = "signing failure";
const UNKNOWN: &str = "unknown failure";

fn inputs(query: &str, variables: &Value) -> Result<(String, bool)> {
    ensure!(query.len() <= ARG_LIMIT, "Signed query exceeds 64 KiB");
    ensure!(variables.is_object(), "Variables must be a JSON object");
    let variables = serde_json::to_string(variables)?;
    ensure!(
        variables.len() <= ARG_LIMIT,
        "Signed variables exceed 64 KiB"
    );
    let ty = api::query::operation(query)?.operation_type();
    ensure!(
        !ty.as_ref()
            .is_some_and(|op| op.subscription_token().is_some()),
        "Signed subscriptions are not supported"
    );
    Ok((
        variables,
        ty.is_some_and(|op| op.mutation_token().is_some()),
    ))
}

pub fn validate(query: &str, variables: &Value) -> Result<()> {
    inputs(query, variables).map(drop)
}

fn args(node: &Node, alias: &str, query: String, variables: String) -> Result<Vec<String>> {
    ensure!(alias.len() <= 128, "Identity alias exceeds 128 bytes");
    let mut args = scoped_args(node, Some(alias), &[])?;
    args.extend([
        "query".into(),
        "--variables".into(),
        variables,
        "--".into(),
        query,
    ]);
    Ok(args)
}

pub async fn query(
    binary: &str,
    node: &Node,
    alias: &str,
    query: &str,
    variables: &Value,
) -> Result<String> {
    let (variables, mutation) = inputs(query, variables)?;
    let args = args(node, alias, query.into(), variables)?;
    match execute(binary, &args, mutation).await {
        Ok((text, _)) => Ok(text),
        Err(reason) if mutation => bail!(
            "Signed mutation not confirmed: {reason}. Check the node before repeating a write."
        ),
        Err(reason) => bail!("Signed GraphQL: {reason}"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    data: Option<Map<String, Value>>,
    #[serde(default)]
    errors: Vec<Value>,
    #[serde(rename = "extensions")]
    _extensions: Option<Map<String, Value>>,
}

fn denied(message: &str) -> bool {
    matches!(
        message,
        "permission denied" | "access denied" | "not authorized to perform operation"
    ) || message.starts_with("not authorized to perform operation. Permission: ")
        || message.starts_with("permission denied: ")
}

// Older CLIs print failures only to stderr. Match the final diagnostic, not
// arbitrary words in paths, aliases, server messages or local OS errors.
fn failure(stderr: &[u8]) -> &'static str {
    let Some(error) = std::str::from_utf8(stderr)
        .ok()
        .and_then(|s| s.lines().next_back())
        .and_then(|line| line.strip_prefix("Error: "))
    else {
        return UNKNOWN;
    };
    if error.starts_with("HTTP request failed: ") {
        TRANSPORT
    } else if ["keyring error: ", "invalid identity: ", "identity error: "]
        .iter()
        .any(|prefix| error.starts_with(prefix))
    {
        SIGNING
    } else if let Some(message) = error.strip_prefix("server returned error: ") {
        if denied(message) {
            DENIED
        } else {
            "server error"
        }
    } else {
        UNKNOWN
    }
}

fn decode(
    success: bool,
    text: &str,
    stderr: &[u8],
    mutation: bool,
) -> Result<Map<String, Value>, &'static str> {
    if text.len() > OUTPUT_LIMIT || stderr.len() > OUTPUT_LIMIT {
        return Err("CLI output exceeds 256 KiB");
    }
    if !success && text.trim().is_empty() {
        return Err(failure(stderr));
    }
    let envelope: Envelope = serde_json::from_str(text).map_err(|_| "invalid GraphQL response")?;
    if !envelope.errors.is_empty() {
        let refused = envelope.errors.iter().all(|error| {
            let Some(message) = error["message"].as_str() else {
                return false;
            };
            match error["extensions"].get("code") {
                Some(code) => matches!(code.as_str(), Some("PERMISSION_DENIED" | "FORBIDDEN")),
                None => denied(message),
            }
        });
        return Err(if refused { DENIED } else { "GraphQL errors" });
    }
    if !success {
        return Err(failure(stderr));
    }
    let data = envelope
        .data
        .filter(|data| !data.is_empty())
        .ok_or("missing GraphQL data")?;
    // DefraDB can return exit 0 and an empty array for an inaccessible update.
    // An empty branch in a multi-field mutation cannot confirm the whole write.
    if mutation
        && !data.values().all(|value| {
            value.as_array().is_some_and(|rows| {
                !rows.is_empty()
                    && rows
                        .iter()
                        .all(|row| row.as_object().is_some_and(|fields| !fields.is_empty()))
            })
        })
    {
        return Err("missing or empty mutation result");
    }
    Ok(data)
}

// Keep the CLI's bounded, pretty-printed JSON only for successful editor runs.
// No process errors, server diagnostics or partial responses reach the UI.
async fn execute(
    binary: &str,
    args: &[String],
    mutation: bool,
) -> Result<(String, Map<String, Value>), &'static str> {
    let (status, out, err) = output(binary, args)
        .await
        .map_err(|_| "CLI launch, I/O or timeout failure")?;
    let text = String::from_utf8(out).map_err(|_| "invalid CLI output")?;
    let data = decode(status.success(), &text, &err, mutation)?;
    Ok((text, data))
}

fn resource(collection: &str, id: Option<&str>) -> Result<()> {
    ensure!(
        collection.len() <= 256 && api::identifier(collection) && !collection.starts_with('_'),
        "Expected a collection name (up to 256 bytes)"
    );
    ensure!(
        id.is_none_or(|id| id.len() <= 256 && api::document_id(id)),
        "Invalid document ID (up to 256 bytes)"
    );
    Ok(())
}

fn observation(data: &Map<String, Value>, collection: &str, id: Option<&str>) -> &'static str {
    if data.len() != 1 {
        return UNKNOWN;
    }
    let Some(rows) = data.get(collection).and_then(Value::as_array) else {
        return UNKNOWN;
    };
    match rows.as_slice() {
        [] => "hidden/empty",
        [Value::Object(row)]
            if row.len() == 1
                && row
                    .get("_docID")
                    .and_then(Value::as_str)
                    .is_some_and(|actual| {
                        api::document_id(actual) && id.is_none_or(|expected| expected == actual)
                    }) =>
        {
            "visible"
        }
        _ => UNKNOWN,
    }
}

pub(super) async fn visibility(
    binary: &str,
    node: &Node,
    alias: &str,
    collection: &str,
    id: Option<&str>,
) -> Result<&'static str> {
    resource(collection, id)?;
    let query = match id {
        Some(id) => format!(r#"{{ {collection}(docID: "{id}", limit: 1) {{ _docID }} }}"#),
        None => format!("{{ {collection}(limit: 1) {{ _docID }} }}"),
    };
    let args = args(node, alias, query, "{}".into())?;
    Ok(match execute(binary, &args, false).await {
        Ok((_, data)) => observation(&data, collection, id),
        Err(label @ (DENIED | TRANSPORT | SIGNING)) => label,
        Err(_) => UNKNOWN,
    })
}

pub struct Matrix {
    aliases: Vec<String>,
    resources: Vec<(String, Option<String>)>,
}

impl Matrix {
    pub fn parse(input: &str) -> Result<Self> {
        ensure!(input.len() <= 8192, "Matrix input exceeds 8 KiB");
        let mut lines = input.lines();
        let actors = lines.next().context("Enter 2–4 comma-separated aliases")?;
        let mut aliases = Vec::new();
        for name in actors.split(',').map(str::trim) {
            operations::validate_identity(name)?;
            ensure!(name.len() <= 128, "Identity alias exceeds 128 bytes");
            ensure!(
                aliases.len() < 4 && !aliases.iter().any(|alias| alias == name),
                "Enter 2–4 distinct aliases"
            );
            aliases.push(name.to_owned());
        }
        ensure!(aliases.len() >= 2, "Enter 2–4 distinct aliases");
        let mut resources = Vec::new();
        for line in lines {
            let mut parts = line.split_whitespace();
            let collection = parts
                .next()
                .context("Expected Collection or Collection DOC_ID")?;
            let id = parts.next();
            ensure!(
                parts.next().is_none(),
                "Expected Collection or Collection DOC_ID"
            );
            resource(collection, id)?;
            let entry = (collection.to_owned(), id.map(str::to_owned));
            ensure!(
                resources.len() < 6 && !resources.contains(&entry),
                "Enter 1–6 distinct resources"
            );
            resources.push(entry);
        }
        ensure!(!resources.is_empty(), "Enter 1–6 resources, one per line");
        Ok(Self { aliases, resources })
    }

    pub fn preview(&self) -> String {
        let mut text = format!(
            "Actors: {}\nSigned reads · _docID only · limit 1",
            self.aliases.join(", ")
        );
        for (i, (collection, id)) in self.resources.iter().enumerate() {
            write!(
                text,
                "\n#{} {collection} · {}",
                i + 1,
                id.as_deref().unwrap_or("sample")
            )
            .unwrap();
        }
        text
    }

    pub async fn run(self, binary: &str, node: &Node) -> Result<String> {
        // Share one CLI budget across the entire matrix, including offline peers.
        let deadline = tokio::time::Instant::now() + super::CLIENT_TIMEOUT;
        let mut text = String::from("Signed reads · _docID only · limit 1");
        for (i, (collection, id)) in self.resources.iter().enumerate() {
            let scope = if id.is_some() { "by ID" } else { "sample" };
            write!(text, "\n#{} {collection} · {scope}", i + 1)?;
            for alias in &self.aliases {
                let label = tokio::time::timeout_at(
                    deadline,
                    visibility(binary, node, alias, collection, id.as_deref()),
                )
                .await
                .context("Matrix timed out · incomplete observations discarded")??;
                write!(text, "\n  {alias}: {label}")?;
            }
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn signed_inputs_reject_ambiguous_operations_and_invalid_variables() {
        let read = "{ Book { title } }";
        for query in [
            "subscription { Book { title } }",
            "query A {a} query B {b}",
            "fragment Book on Book { title }",
        ] {
            assert!(validate(query, &json!({})).is_err());
        }
        assert!(validate(read, &json!([])).is_err());
        assert!(validate(read, &json!({"name": "\n".repeat(ARG_LIMIT / 2)})).is_err());
        assert!(
            inputs(
                "# query\nmutation { add_Book(input:{title:\"t\"}) { title } }",
                &json!({})
            )
            .unwrap()
            .1
        );
    }

    #[test]
    fn successful_exit_does_not_confirm_partial_or_empty_writes() {
        for body in [
            "",
            "{}",
            r#"{"data":{}}"#,
            r#"{"data":null}"#,
            r#"{"data":{"update_Book":[]}}"#,
            r#"{"data":{"a":[{"title":"one"}],"b":[null]}}"#,
            r#"{"data":{"a":[{"title":"one"}]},"errors":[{"message":"partial"}]}"#,
            r#"{"data":{"a":[{"title":"one"}]},"errors":{}}"#,
        ] {
            assert!(decode(true, body, b"", true).is_err());
        }
        let body = r#"{"data":{"add_Book":[{"title":"one"}]}}"#;
        assert!(decode(false, body, b"", true).is_err());
        assert!(decode(true, body, b"", true).is_ok());
    }

    #[test]
    fn matrix_rejects_duplicates_extra_arguments_and_unbounded_inputs() {
        for input in [
            "alice\nBook",
            "alice, alice\nBook",
            "a,b,c,d,e\nBook",
            "a,,b\nBook",
            "a,--url\nBook",
            "a,b",
            "a,b\nBook abc\nBook  abc",
            "a,b\nBook a b",
            "a,b\nBook(limit:1)",
            "a,b\n_commits",
            "a,b\nBook a\"",
            "a,b\nA\nB\nC\nD\nE\nF\nG",
        ] {
            assert!(Matrix::parse(input).is_err());
        }
        let preview = Matrix::parse("alice smith, bob\nBook\nBook doc-1\n")
            .unwrap()
            .preview();
        assert!(preview.contains("alice smith, bob") && preview.contains("Book · doc-1"));
    }

    #[test]
    fn visible_requires_a_single_matching_id_and_no_errors() {
        let status = |body| match decode(true, body, b"", false) {
            Ok(data) => observation(&data, "Book", Some("expected")),
            Err(label) => label,
        };
        assert_eq!(status(r#"{"data":{"Book":[]}}"#), "hidden/empty");
        assert_eq!(
            status(r#"{"data":{"Book":[{"_docID":"expected"}]}}"#),
            "visible"
        );
        for body in [
            r#"{"data":{"Other":[]}}"#,
            r#"{"data":{"Book":null}}"#,
            r#"{"data":{"Book":[{"_docID":"different"}]}}"#,
            r#"{"data":{"Book":[{"_docID":"expected"},{}]}}"#,
            r#"{"data":{"Book":[{"_docID":"expected","title":"extra"}]}}"#,
        ] {
            assert_eq!(status(body), UNKNOWN);
        }
        assert_eq!(
            status(
                r#"{"data":{"Book":[]},"errors":[{"message":"not authorized to perform operation. Permission: get-collection"}]}"#
            ),
            DENIED
        );
        assert_eq!(
            status(
                r#"{"data":{"Book":[]},"errors":[{"message":"document not found or not authorized"}]}"#
            ),
            "GraphQL errors"
        );
    }

    #[test]
    fn stderr_is_not_evidence_of_policy_denial_without_a_server_refusal() {
        assert_eq!(
            failure(b"Error: keyring error: key not found: denied\n"),
            SIGNING
        );
        assert_eq!(
            failure(b"Error: HTTP request failed: cannot connect"),
            TRANSPORT
        );
        assert_eq!(failure(b"Error: IO error: permission denied"), UNKNOWN);
        assert_eq!(
            failure(b"Error: server returned error: permission denied: read"),
            DENIED
        );
    }
}
