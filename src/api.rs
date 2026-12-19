pub mod capabilities;
pub mod documents;
pub mod edit;
pub mod events;
pub mod explore;
pub mod heads;
pub mod history;
#[cfg(test)]
mod live;
pub mod metrics;
pub mod network;
pub mod profile;
pub mod query;
pub mod ranking;
pub mod record;
pub mod relations;
mod schema_change;
mod schema_view;
pub mod studio;
pub mod topology;
pub mod transaction;
pub mod transfer;
pub mod updates;

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Response, StatusCode, redirect, retry};
use serde::Serialize;
use serde_json::Value;

use crate::config::Node;

const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_QUERY: usize = 256 * 1024;

#[derive(Debug)]
pub struct Item {
    pub name: String,
    pub detail: String,
}

pub(crate) fn client_builder() -> reqwest::ClientBuilder {
    Client::builder()
        .connect_timeout(Duration::from_secs(2))
        .redirect(redirect::Policy::none())
        .retry(retry::never())
}

pub fn client() -> Result<Client> {
    Ok(client_builder().timeout(Duration::from_secs(10)).build()?)
}

async fn json(response: Response) -> Result<Value> {
    let mut remaining = MAX_BODY;
    json_budget(response, &mut remaining).await
}

async fn json_budget(response: Response, remaining: &mut usize) -> Result<Value> {
    decode(response.status(), &body(response, remaining).await?)
}

async fn body(mut response: Response, remaining: &mut usize) -> Result<Vec<u8>> {
    let size = response.content_length().unwrap_or(0);
    ensure!(size <= *remaining as u64, "Response exceeds 2 MiB");
    let mut body = Vec::with_capacity(size as usize);
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            body.len() + chunk.len() <= *remaining,
            "Response exceeds 2 MiB"
        );
        body.extend_from_slice(&chunk);
    }
    *remaining -= body.len();
    Ok(body)
}

fn decode(status: StatusCode, body: &[u8]) -> Result<Value> {
    let value = serde_json::from_slice(body);
    if !status.is_success() {
        match value {
            Ok(value) => bail!("HTTP {status}: {}", serde_json::to_string_pretty(&value)?),
            Err(_) => bail!("HTTP {status}: {:?}", String::from_utf8_lossy(body)),
        }
    }
    value.context("Invalid DefraDB JSON response")
}

async fn get(client: &Client, node: &Node, path: &str) -> Result<(&'static str, Value)> {
    let request = |api| client.get(format!("{}/api/{api}/{path}", node.url)).send();
    let response = request("v1").await?;
    if response.status() == StatusCode::NOT_FOUND {
        Ok(("v0", json(request("v0").await?).await?))
    } else {
        Ok(("v1", json(response).await?))
    }
}

pub async fn health(client: &Client, node: &Node) -> Result<String> {
    let response = client
        .get(format!("{}/health-check", node.url))
        .timeout(Duration::from_secs(3))
        .send()
        .await?;
    ensure!(
        json(response).await? == "Healthy",
        "Unexpected health response"
    );

    // Some nodes expose the health check but restrict the version endpoint.
    let version = tokio::time::timeout(Duration::from_secs(2), get(client, node, "version")).await;
    if let Ok(Ok((_, info))) = version
        && let Some(text) = info
            .get("release")
            .or_else(|| info.get("version"))
            .and_then(Value::as_str)
        && !text.is_empty()
        && !text.contains(char::is_control)
    {
        return Ok(text.chars().take(48).collect());
    }
    Ok("Healthy".into())
}

fn items(list: &Value) -> Result<Vec<Item>> {
    let mut items = list
        .as_array()
        .context("Expected an array from DefraDB")?
        .iter()
        .map(|entry| {
            let name = entry
                .as_str()
                .or_else(|| entry["Name"].as_str())
                .filter(|name| !name.is_empty() && !name.contains(char::is_control))
                .context("Missing or invalid item name")?;
            Ok(Item {
                name: name.to_owned(),
                detail: serde_json::to_string_pretty(entry)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    items.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(items)
}

pub async fn collections(client: &Client, node: &Node) -> Result<Vec<Item>> {
    let (_, list) = get(client, node, "collections").await?;
    // v0.20 returns {"collections":["Book"]}, even on its /api/v1 alias.
    items(list.get("collections").unwrap_or(&list))
}

pub async fn peers(client: &Client, node: &Node) -> Result<Vec<Item>> {
    let (_, list) = get(client, node, "p2p/active-peers").await?;
    items(&list)
}

async fn execute(client: &Client, node: &Node, api: &str, query: &str) -> Result<Value> {
    query::post(client, node, api, query, &Value::Null).await
}

pub type Completions = std::collections::BTreeMap<String, Vec<String>>;

pub async fn completions(client: &Client, node: &Node) -> Result<Completions> {
    const INTROSPECT: &str =
        "{ __schema { queryType { fields { name } } types { name fields { name } } } }";
    let api = query::route(client, node).await?;
    let data = query_data(execute(client, node, api, INTROSPECT).await?)?;
    let schema = &data["__schema"];
    let roots = schema["queryType"]["fields"]
        .as_array()
        .context("Missing query roots")?
        .iter()
        .filter_map(|field| field["name"].as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut entries = Completions::new();
    for ty in schema["types"]
        .as_array()
        .context("Missing GraphQL types")?
    {
        let Some(name) = ty["name"].as_str() else {
            continue;
        };
        if !roots.contains(name) || !identifier(name) {
            continue;
        }
        let Some(fields) = ty["fields"].as_array() else {
            continue;
        };
        let names = fields
            .iter()
            .filter_map(|field| field["name"].as_str())
            .filter(|name| identifier(name))
            .map(str::to_owned)
            .collect();
        entries.insert(name.to_owned(), names);
    }
    Ok(entries)
}

pub(crate) fn document_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(crate) fn query_data(mut response: Value) -> Result<Value> {
    if let Some(errors) = response.get("errors")
        && !errors.is_null()
        && !errors.as_array().is_some_and(Vec::is_empty)
    {
        bail!("GraphQL errors: {errors}");
    }
    ensure!(response["data"].is_object(), "Missing GraphQL data");
    Ok(response["data"].take())
}

pub(crate) fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'a'..=b'z' | b'_'))
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

async fn schema(client: &Client, node: &Node, collection: &str) -> Result<(&'static str, Value)> {
    ensure!(identifier(collection), "Invalid GraphQL collection name");
    let (api, list) = get(client, node, &format!("collections?name={collection}")).await?;
    let definition = if list.get("collections").is_some() {
        let url = format!("{}/api/{api}/collections/{collection}/describe", node.url);
        json(client.get(url).send().await?).await?
    } else {
        select_definition(list, collection)?
    };
    Ok((api, definition))
}

fn select_definition(list: Value, collection: &str) -> Result<Value> {
    let Value::Array(definitions) = list else {
        bail!("Expected collection definitions");
    };
    definitions
        .into_iter()
        .find(|item| item["Name"] == collection)
        .context("Collection no longer available")
}

pub async fn inspect_collection(client: &Client, node: &Node, collection: &str) -> Result<String> {
    Ok(serde_json::to_string_pretty(
        &schema(client, node, collection).await?.1,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn collection_names_are_queryable_and_details_preserve_schema() {
        let schema = json!({"Name": "Book", "Fields": [{"Name": "title", "Kind": 11}]});
        let entries = items(&json!([schema])).unwrap();
        assert_eq!(entries[0].name, "Book");
        assert_eq!(
            serde_json::from_str::<Value>(&entries[0].detail).unwrap(),
            schema
        );
        assert_eq!(items(&json!(["Book"])).unwrap()[0].name, "Book");
        assert!(items(&json!([{"VersionID": "unknown"}])).is_err());
    }

    #[test]
    fn collection_lookup_ignores_unrelated_definitions() {
        let list = json!([{"Name":"Author"},{"Name":"Book","Fields":[]}]);
        assert_eq!(select_definition(list, "Book").unwrap()["Name"], "Book");
        assert!(select_definition(json!([{"Name":"Author"}]), "Book").is_err());
        assert!(!identifier("1Book"));
        assert!(!identifier("Book { title } } mutation { delete_Book"));
    }

    #[test]
    fn graphql_errors_survive_both_http_success_and_failure() {
        let body = br#"{"data":{"Book":[]},"errors":[{"message":"denied"}]}"#;
        let result = decode(StatusCode::OK, body).unwrap();
        assert!(
            query_data(result.clone())
                .unwrap_err()
                .to_string()
                .contains("denied")
        );
        assert_eq!(result["errors"][0]["message"], "denied");
        assert_eq!(result["data"]["Book"], json!([]));
        let error = decode(StatusCode::FORBIDDEN, body).unwrap_err().to_string();
        assert!(error.contains("403") && error.contains("denied"));
    }
}
