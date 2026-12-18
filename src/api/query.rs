use super::*;
use apollo_parser::{Parser, cst::Definition};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use std::borrow::Cow;
use tokio::{sync::mpsc, time};

pub(super) const SSE: &str = "text/event-stream";

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Kind {
    Run,
    Explain,
    Subscribe,
}

pub(crate) fn operation(query: &str) -> Result<apollo_parser::cst::OperationDefinition> {
    ensure!(query.len() <= MAX_QUERY, "GraphQL query exceeds 256 KiB");
    let tree = Parser::new(query).recursion_limit(64).parse();
    if let Some(error) = tree.errors().next() {
        bail!("GraphQL at byte {}: {}", error.index(), error.message());
    }
    let mut operation = None;
    for definition in tree.document().definitions() {
        match definition {
            Definition::OperationDefinition(op) => {
                ensure!(operation.is_none(), "Choose a single GraphQL operation");
                operation = Some(op);
            }
            Definition::FragmentDefinition(_) => {}
            _ => bail!("Expected a GraphQL operation, not a schema definition"),
        }
    }
    operation.context("Missing GraphQL operation")
}

/// Return the exact document to review and send, without reprinting the AST.
pub fn prepare(query: &str, explain: bool) -> Result<(Kind, String)> {
    let op = operation(query)?;
    let ty = op.operation_type();
    if !explain {
        let kind = if ty.is_some_and(|t| t.subscription_token().is_some()) {
            Kind::Subscribe
        } else {
            Kind::Run
        };
        return Ok((kind, query.to_owned()));
    }
    ensure!(
        ty.as_ref().is_none_or(|t| t.query_token().is_some()),
        "Explain is only available for queries"
    );
    if op.directives().is_some_and(|directives| {
        directives
            .directives()
            .any(|d| d.name().is_some_and(|name| name.text() == "explain"))
    }) {
        return Ok((Kind::Explain, query.to_owned()));
    }

    // Braces can also occur in fragments, strings, comments and variable defaults.
    let brace = op
        .selection_set()
        .and_then(|set| set.l_curly_token())
        .context("Missing query selection")?;
    let (before, after) = query.split_at(usize::from(brace.text_range().start()));
    let directive = if ty.is_none() {
        "query @explain "
    } else if before.ends_with(char::is_whitespace) {
        "@explain "
    } else {
        " @explain "
    };
    ensure!(
        query.len() + directive.len() <= MAX_QUERY,
        "GraphQL query with @explain exceeds 256 KiB"
    );
    Ok((Kind::Explain, [before, directive, after].concat()))
}

/// Probe without a query. Never replay a potentially mutating POST.
pub(super) async fn route(client: &Client, node: &Node) -> Result<&'static str> {
    let probe = client
        .head(format!("{}/api/v1/graphql", node.url))
        .send()
        .await?;
    Ok(if probe.status() == StatusCode::NOT_FOUND {
        "v0"
    } else {
        "v1"
    })
}

async fn free_form_route(client: &Client, node: &Node, variables: &Value) -> Result<&'static str> {
    ensure!(
        !node.readonly,
        "Free-form GraphQL is disabled on read-only nodes"
    );
    ensure!(variables.is_object(), "Variables must be a JSON object");
    route(client, node).await
}

pub(super) fn body(query: &str, variables: &Value) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Request<'a> {
        query: &'a str,
        #[serde(skip_serializing_if = "Value::is_null")]
        variables: &'a Value,
    }

    ensure!(query.len() <= MAX_QUERY, "GraphQL query exceeds 256 KiB");
    let bytes = serde_json::to_vec(&Request { query, variables })?;
    ensure!(bytes.len() <= 512 * 1024, "GraphQL request exceeds 512 KiB");
    Ok(bytes)
}

fn request(
    client: &Client,
    node: &Node,
    api: &str,
    query: &str,
    variables: &Value,
) -> Result<reqwest::RequestBuilder> {
    Ok(encoded_request(client, node, api, body(query, variables)?))
}

pub(super) fn encoded_request(
    client: &Client,
    node: &Node,
    api: &str,
    body: Vec<u8>,
) -> reqwest::RequestBuilder {
    client
        .post(format!("{}/api/{api}/graphql", node.url))
        .header(CONTENT_TYPE, "application/json")
        .body(body)
}

pub(super) async fn post(
    client: &Client,
    node: &Node,
    api: &str,
    query: &str,
    variables: &Value,
) -> Result<Value> {
    json(request(client, node, api, query, variables)?.send().await?).await
}

pub async fn response(
    client: &Client,
    node: &Node,
    query: &str,
    variables: &Value,
) -> Result<Value> {
    let api = free_form_route(client, node, variables).await?;
    post(client, node, api, query, variables).await
}

pub async fn run(client: &Client, node: &Node, query: &str, variables: &Value) -> Result<String> {
    let response = response(client, node, query, variables).await?;
    // Preserve partial data alongside GraphQL errors.
    Ok(serde_json::to_string_pretty(&response)?)
}

async fn open(client: &Client, node: &Node, query: &str, variables: &Value) -> Result<Response> {
    let api = free_form_route(client, node, variables).await?;
    // The normal client has a total timeout, including time waiting for updates.
    let stream = client_builder().build()?;
    let response = request(&stream, node, api, query, variables)?
        .header(ACCEPT, SSE)
        .send()
        .await?;
    if !response.status().is_success() || !is_sse(&response) {
        bail!("Expected a subscription stream: {}", json(response).await?);
    }
    Ok(response)
}

pub(super) fn is_sse(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case(SSE))
}

/// An empty first message signals readiness. Dropping this future closes the stream.
pub async fn subscribe(
    client: &Client,
    node: &Node,
    query: &str,
    variables: &Value,
    events: mpsc::Sender<String>,
) -> Result<()> {
    let response = time::timeout(
        Duration::from_secs(10),
        open(client, node, query, variables),
    )
    .await
    .context("Timed out opening subscription")??;
    stream(response, events, graphql).await
}

fn graphql(_: &str, data: &str) -> Result<Option<String>> {
    if data.is_empty() {
        return Ok(None);
    }
    let value: Value = serde_json::from_str(data).context("Invalid subscription JSON")?;
    Ok(Some(serde_json::to_string_pretty(&value)?))
}

// Both endpoints use the same framing. Render directly from each borrowed
// payload before the decoder reuses its buffer, skipping irrelevant events.
type Render = fn(&str, &str) -> Result<Option<String>>;

pub(super) async fn stream(
    mut response: Response,
    events: mpsc::Sender<String>,
    render: Render,
) -> Result<()> {
    if events.send(String::new()).await.is_err() {
        return Ok(());
    }
    let mut decoder = Decoder::default();
    loop {
        let chunk = tokio::select! {
            _ = events.closed() => return Ok(()),
            chunk = response.chunk() => chunk?.context("Subscription disconnected before completion")?,
        };
        for &byte in &chunk {
            match decoder.push(byte, render)? {
                Some(Event::Next(text)) => {
                    if events.send(text).await.is_err() {
                        return Ok(());
                    }
                }
                Some(Event::Complete) => return Ok(()),
                None => {}
            }
        }
    }
}

enum Event {
    Next(String),
    Complete,
}

#[derive(Default)]
struct Decoder {
    frame: Vec<u8>,
    cr: bool,
}

impl Decoder {
    // Chunks may split UTF-8, CRLF or an event, or contain several events.
    fn push(&mut self, byte: u8, render: Render) -> Result<Option<Event>> {
        let after_cr = std::mem::replace(&mut self.cr, byte == b'\r');
        if after_cr && byte == b'\n' {
            return Ok(None);
        }
        let byte = if self.cr { b'\n' } else { byte };
        if byte == b'\n' && self.frame.ends_with(b"\n") {
            let event = parse_event(std::str::from_utf8(&self.frame)?, render)?;
            self.frame.clear();
            return Ok(event);
        }
        ensure!(
            self.frame.len() < MAX_BODY,
            "Subscription event exceeds 2 MiB"
        );
        self.frame.push(byte);
        Ok(None)
    }
}

fn parse_event(frame: &str, render: Render) -> Result<Option<Event>> {
    let mut name = "";
    let mut data = Cow::Borrowed("");
    for line in frame.trim_start_matches('\u{feff}').lines() {
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => name = value,
            "data" if data.is_empty() => data = Cow::Borrowed(value),
            "data" => {
                let text = data.to_mut();
                text.push('\n');
                text.push_str(value);
            }
            _ => {}
        }
    }
    if name == "complete" {
        return Ok(Some(Event::Complete));
    }
    if name.is_empty() && data.is_empty() {
        return Ok(None); // keep-alive or comment
    }
    Ok(render(name, &data)?.map(Event::Next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explain_inserts_only_at_the_operation_selection() {
        let prefix = "fragment F on Book { title }\n# 雪 {\r\nquery Q($x: Input = {a: \"{\"})";
        let query = format!("{prefix}{{ Book {{ ...F }} }}");
        let (kind, plan) = prepare(&query, true).unwrap();
        assert_eq!(kind, Kind::Explain);
        assert_eq!(plan, format!("{prefix} @explain {{ Book {{ ...F }} }}"));
        assert_eq!(prepare(&plan, true).unwrap().1, plan);
        assert_eq!(
            prepare("# note\n{ Book { title } }", true).unwrap().1,
            "# note\nquery @explain { Book { title } }"
        );
    }

    #[test]
    fn classify_operations_not_keywords_in_comments_or_fields() {
        let subscription =
            "# query\nfragment F on Book { title }\nsubscription S { Book { ...F } }";
        let mutation = "mutation { add_Book(input: {title: \"subscription\"}) { title } }";
        assert_eq!(prepare(subscription, false).unwrap().0, Kind::Subscribe);
        assert_eq!(prepare(mutation, false).unwrap().0, Kind::Run);
        for query in [subscription, mutation, "query A { a } query B { b }", "{ a"] {
            assert!(prepare(query, true).is_err());
        }
        assert!(prepare("query A { a } subscription B { b }", false).is_err());
    }

    #[test]
    fn bound_the_encoded_request_including_variable_escapes() {
        let large = json!({"text": "\n".repeat(MAX_QUERY)});
        assert!(body("{ a }", &large).is_err());
    }

    #[test]
    fn fragmented_events_preserve_partial_results_and_ignore_keepalives() {
        let stream = concat!(
            "\u{feff}: ping\r\n\r\nevent: next\r\n",
            "data: {\"data\":\"雪\",\r\ndata:\"errors\":[{\"message\":\"denied\"}]}\r\n\r\n",
            "event: next\ndata: {\"data\":false}\n\nevent: complete\rdata: {}\r\r"
        );
        let mut decoder = Decoder::default();
        let mut events = stream
            .bytes()
            .filter_map(|byte| decoder.push(byte, graphql).unwrap());
        let Some(Event::Next(partial)) = events.next() else {
            panic!("missing partial response");
        };
        let value: Value = serde_json::from_str(&partial).unwrap();
        assert_eq!(value["errors"][0]["message"], "denied");
        assert_eq!(value["data"], "雪");
        assert!(matches!(events.next(), Some(Event::Next(s)) if s.contains("false")));
        assert!(matches!(events.next(), Some(Event::Complete)));
        assert!(events.next().is_none());
    }

    #[test]
    fn reject_unterminated_oversize_frames_and_malformed_payloads() {
        let mut decoder = Decoder {
            frame: vec![b'x'; MAX_BODY],
            cr: false,
        };
        assert!(decoder.push(b'x', graphql).is_err());
        assert!(parse_event("event: next\ndata: {broken\n", graphql).is_err());
    }
}
