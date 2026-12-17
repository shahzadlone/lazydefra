use super::*;
use crate::process;
use tokio::time::timeout;

type Outcome = &'static str;
const UNAVAILABLE: Outcome = "Unavailable";
const AVAILABLE: Outcome = "Available";
const LISTED: Outcome = "Listed";
const ABSENT: Outcome = "Not listed";

fn listed(found: bool) -> Outcome {
    if found { LISTED } else { ABSENT }
}

// Bound even a v1/v0 pair as one read. Errors, help text and server values
// never leave the probes: the same rows are used for diagnostic exports.
async fn bounded<T>(task: impl Future<Output = Result<T>>) -> Option<T> {
    timeout(Duration::from_secs(3), task).await.ok()?.ok()
}

async fn http(client: &Client, node: &Node, path: &str, valid: fn(&Value) -> bool) -> Outcome {
    let Some((api, value)) = bounded(get(client, node, path)).await else {
        return UNAVAILABLE;
    };
    if value["error"].is_null() && value["errors"].is_null() && valid(&value) {
        api
    } else {
        UNAVAILABLE
    }
}

fn version(value: &Value) -> bool {
    value
        .get("release")
        .or_else(|| value.get("version"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty() && !s.contains(char::is_control))
}

// Check both wire shapes without sorting or formatting every definition.
fn names(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items.iter().all(|item| {
            item.as_str()
                .or_else(|| item["Name"].as_str())
                .is_some_and(|name| !name.is_empty() && !name.contains(char::is_control))
        })
    })
}

fn fields(root: &Value) -> Option<&[Value]> {
    root["fields"]
        .as_array()
        .map(Vec::as_slice)
        .filter(|fields| {
            fields
                .iter()
                .all(|field| field["name"].as_str().is_some_and(identifier))
        })
}

fn schema_features(response: Value) -> Option<[Outcome; 4]> {
    let data = query_data(response).ok()?;
    let schema = &data["__schema"];
    let roots = fields(&schema["queryType"])?;
    if roots.is_empty() {
        return None;
    }
    let query = |name: &str| listed(roots.iter().any(|field| field["name"] == name));
    let subscriptions = match schema.get("subscriptionType") {
        Some(Value::Null) => ABSENT,
        Some(root) => fields(root).map_or(UNAVAILABLE, |fields| listed(!fields.is_empty())),
        None => UNAVAILABLE,
    };
    Some([
        AVAILABLE,
        query("_commits"),
        query("_documentUpdates"),
        subscriptions,
    ])
}

async fn graphql(client: &Client, node: &Node) -> (Outcome, [Outcome; 4]) {
    // Exercise a directive independently of schema access, even on empty nodes.
    const ALIAS: &str = "{ root: __typename hidden: __typename @skip(if: true) }";
    const SCHEMA: &str =
        "{ __schema { queryType { fields { name } } subscriptionType { fields { name } } } }";
    let Some(api) = bounded(query::route(client, node)).await else {
        return (UNAVAILABLE, [UNAVAILABLE; 4]);
    };
    let (alias, schema) = tokio::join!(
        bounded(execute(client, node, api, ALIAS)),
        bounded(execute(client, node, api, SCHEMA)),
    );
    let alias = match alias.and_then(|response| query_data(response).ok()) {
        Some(data) if data["root"] == "Query" && data.get("hidden").is_none() => AVAILABLE,
        _ => UNAVAILABLE,
    };
    let features = schema.and_then(schema_features).unwrap_or([UNAVAILABLE; 4]);
    (alias, features)
}

async fn help(binary: &str, path: &[&str]) -> Option<String> {
    let args: Vec<_> = path
        .iter()
        .copied()
        .chain(["--help"])
        .map(String::from)
        .collect();
    let text = bounded(process::checked(binary, &args)).await?;
    let usage = text.lines().find_map(|line| line.strip_prefix("Usage: "))?;
    let mut words = usage.split_ascii_whitespace();
    words.next()?; // executable name varies between distributions
    words
        .eq(path.iter().copied().chain(["[OPTIONS]", "<COMMAND>"]))
        .then_some(text)
}

fn command(text: &str, name: &str) -> Outcome {
    let mut lines = text.lines();
    if !lines.any(|line| line == "Commands:") {
        return UNAVAILABLE;
    }
    let mut commands = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.strip_prefix("  ")?.split_once(' ').map(|(cmd, _)| cmd))
        .filter(|cmd| !cmd.is_empty())
        .peekable();
    if commands.peek().is_none() {
        return UNAVAILABLE;
    }
    listed(commands.any(|word| word == name))
}

async fn cli(binary: &str, node: &Node) -> [Outcome; 3] {
    if node.readonly {
        return ["Skipped (read-only)"; 3];
    }
    let Some(root) = help(binary, &[]).await else {
        return [UNAVAILABLE; 3];
    };
    let client = command(&root, "client");
    let hub = command(&root, "hub");
    // Check the remote client command, not the similarly named offline tool.
    let mut stats = client;
    for (path, name) in [
        (&["client"][..], "storage"),
        (&["client", "storage"][..], "stats"),
    ] {
        if stats != LISTED {
            break;
        }
        stats = help(binary, path)
            .await
            .map_or(UNAVAILABLE, |text| command(&text, name));
    }
    [client, stats, hub]
}

pub async fn inspect(
    client: &Client,
    node: &Node,
    binary: &str,
) -> Vec<(&'static str, &'static str)> {
    let (version, collections, peers, (alias, schema), [client, stats, hub]) = tokio::join!(
        http(client, node, "version", version),
        http(client, node, "collections", |v| names(
            v.get("collections").unwrap_or(v)
        )),
        http(client, node, "p2p/active-peers", names),
        graphql(client, node),
        cli(binary, node),
    );
    let [introspection, commits, updates, subscriptions] = schema;
    vec![
        ("HTTP version", version),
        ("HTTP collections", collections),
        ("HTTP active peers", peers),
        ("GraphQL alias + @skip", alias),
        ("GraphQL introspection", introspection),
        ("GraphQL _commits", commits),
        ("GraphQL _documentUpdates", updates),
        ("GraphQL subscriptions", subscriptions),
        ("CLI client", client),
        ("CLI storage stats", stats),
        ("CLI hub", hub),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partial_schema_does_not_claim_support_or_absence() {
        let mut response = json!({"data":{"__schema":{
            "queryType":{"fields":[{"name":"_commits"}]}
        }}});
        assert_eq!(
            schema_features(response.clone()),
            Some([AVAILABLE, LISTED, ABSENT, UNAVAILABLE])
        );
        response["errors"] = json!([{"message":"denied"}]);
        assert_eq!(schema_features(response), None);
    }

    #[test]
    fn command_names_must_be_in_the_command_column() {
        let help = "Commands:\n  client  Connect via hub\n  storage-old  Inspect storage\n\nOptions:\n  hub\n";
        assert_eq!(command(help, "hub"), ABSENT);
        assert_eq!(command(help, "storage"), ABSENT);
        assert_eq!(command("permission denied", "client"), UNAVAILABLE);
    }
}
