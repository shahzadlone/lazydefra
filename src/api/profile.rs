use super::*;
use std::{
    fmt::{self, Write as _},
    time::Instant,
};

pub struct Comparison {
    original: String,
    explain: String,
    variables: Value,
    variable_text: String,
}

impl Comparison {
    pub fn prepare(query: &str, variables: Value) -> Result<Self> {
        ensure!(variables.is_object(), "Variables must be a JSON object");
        crate::editor::validate(query)?;
        let (_, explain) = query::prepare(query, true)?;
        // The shared rewriter leaves an existing operation directive untouched.
        ensure!(explain != query, "Remove @explain before comparing queries");
        // The rewritten request is strictly larger, including after JSON escaping.
        query::body(&explain, &variables)?;
        ensure!(
            explain.lines().all(|line| line.len() <= MAX_LINE),
            "Query preview exceeds 65535 bytes on one line; split long lines"
        );
        let mut variable_text = String::new();
        write!(
            Limited::new(&mut variable_text, MAX_BODY / 2),
            "{variables:#}"
        )
        .context("Variable preview exceeds 1 MiB or 65535 bytes per line")?;
        Ok(Self {
            original: query.to_owned(),
            explain,
            variables,
            variable_text,
        })
    }

    pub fn preview(&self) -> String {
        format!(
            "Query\n{}\n\nExplain\n{}\n\nVariables\n{}",
            self.original, self.explain, self.variable_text
        )
    }

    pub async fn run(self, client: &Client, nodes: &[Node; 2]) -> Result<String> {
        ensure!(
            nodes.iter().all(|node| !node.readonly),
            "Query comparison is disabled on read-only nodes"
        );
        let (a, b) = tokio::join!(
            self.observe(client, &nodes[0]),
            self.observe(client, &nodes[1])
        );
        Ok(report(nodes, [a, b]))
    }

    async fn observe(&self, client: &Client, node: &Node) -> Result<Reading> {
        let api = query::route(client, node).await?;
        // One route probe, then independent samples. Do not contend with the
        // plan request while timing the query, or lose either outcome.
        let sample = async |document: &str, plan| {
            let start = Instant::now();
            let response = query::post(client, node, api, document, &self.variables).await;
            Sample {
                elapsed: start.elapsed(),
                data: response.and_then(|value| decode_sample(value, plan)),
            }
        };
        Ok(Reading {
            query: sample(&self.original, false).await,
            plan: sample(&self.explain, true).await,
        })
    }
}

struct Reading {
    query: Sample,
    plan: Sample,
}

struct Sample {
    elapsed: Duration,
    data: Result<Value>,
}

fn decode_sample(response: Value, plan: bool) -> Result<Value> {
    let warnings = &response["extensions"]["warnings"];
    ensure!(
        warnings.is_null() || warnings.as_array().is_some_and(Vec::is_empty),
        "Not compared: GraphQL warnings: {warnings}"
    );
    let partial = response["data"].is_object();
    let mut data = query_data(response).map_err(|err| {
        if partial {
            err.context("Partial data not compared")
        } else {
            err
        }
    })?;
    if !plan {
        return Ok(data);
    }
    ensure!(
        data["explain"]["operationNode"]
            .as_array()
            .is_some_and(|nodes| { !nodes.is_empty() && nodes.iter().all(Value::is_object) }),
        "Missing or invalid explain.operationNode plan"
    );
    Ok(data["explain"].take())
}

fn report(nodes: &[Node; 2], readings: [Result<Reading>; 2]) -> String {
    let rows = readings.each_ref().map(|reading| reading.as_ref().ok());
    let results = rows.map(|row| row?.query.data.as_ref().ok());
    let plans = rows.map(|row| row?.plan.data.as_ref().ok());
    let mut out = String::new();
    let mut differences = String::new();
    for (kind, values) in [("Results", results), ("Plans", plans)] {
        let status = match values {
            [Some(a), Some(b)] if a == b => "equal",
            [Some(a), Some(b)] => {
                section(&mut differences, |s| {
                    writeln!(s, "\n{kind} · differences")?;
                    diff(s, &mut String::from("$"), Some(a), Some(b))
                });
                "different"
            }
            _ => "unavailable",
        };
        writeln!(out, "{kind}: {status}").unwrap();
    }
    for ((label, node), reading) in ["A", "B"].into_iter().zip(nodes).zip(&readings) {
        section(&mut out, |s| {
            writeln!(s, "{label} · {} · {}", node.name, node.url)
        });
        match reading {
            Ok(row) => {
                for (title, sample) in [("Query", &row.query), ("Explain", &row.plan)] {
                    let status = if sample.data.is_ok() { "OK" } else { "FAILED" };
                    writeln!(
                        out,
                        "  {title} {status} · {:.3} ms",
                        sample.elapsed.as_secs_f64() * 1000.0
                    )
                    .unwrap();
                }
            }
            Err(_) => out.push_str("  Route FAILED · query and explain not sent\n"),
        }
    }
    out.push_str("Client POST times · arrays compared by position\nIndependent reads, not a shared snapshot.\n");
    out.push_str(&differences);
    for (label, reading) in ["A", "B"].into_iter().zip(&readings) {
        match reading {
            Ok(row) => {
                for (title, sample) in [("Plan", &row.plan), ("Result", &row.query)] {
                    section(&mut out, |s| match &sample.data {
                        Ok(value) => writeln!(s, "\n{label} · {title}\n{value:#}"),
                        Err(err) => writeln!(s, "\n{label} · {title} FAILED\n{err:#}"),
                    });
                }
            }
            Err(err) => section(&mut out, |s| {
                writeln!(s, "\n{label} · Route FAILED\n{err:#}")
            }),
        }
    }
    out
}

// Object keys are unordered, array positions are significant. Missing is
// distinct from a JSON null, including when a whole subtree is absent.
fn diff(
    out: &mut Limited<'_>,
    path: &mut String,
    a: Option<&Value>,
    b: Option<&Value>,
) -> fmt::Result {
    let base = path.len();
    match (a, b) {
        (Some(Value::Object(left)), Some(Value::Object(right))) => {
            for key in left
                .keys()
                .chain(right.keys().filter(|k| !left.contains_key(*k)))
            {
                if identifier(key) {
                    write!(path, ".{key}")?;
                } else {
                    write!(path, "[{key:?}]")?;
                }
                diff(out, path, left.get(key), right.get(key))?;
                path.truncate(base);
            }
        }
        (Some(Value::Array(left)), Some(Value::Array(right))) => {
            for index in 0..left.len().max(right.len()) {
                write!(path, "[{index}]")?;
                diff(out, path, left.get(index), right.get(index))?;
                path.truncate(base);
            }
        }
        _ if a != b => {
            writeln!(out, "{path}")?;
            for (label, value) in [("A", a), ("B", b)] {
                match value {
                    Some(value) => writeln!(out, "  {label}: {value}")?,
                    None => writeln!(out, "  {label}: <missing>")?,
                }
            }
        }
        _ => {}
    }
    Ok(())
}

const MAX_LINE: usize = u16::MAX as usize;

// Two labels, two diffs and four payloads at most. Reserve space for fixed
// headings and timing lines, and never let one payload hide its peer.
fn section(text: &mut String, render: impl FnOnce(&mut Limited<'_>) -> fmt::Result) {
    if render(&mut Limited::new(text, MAX_BODY / 9)).is_err() {
        text.push_str("\n[truncated]\n");
    }
}

struct Limited<'a> {
    text: &'a mut String,
    remaining: usize,
    line: usize,
}

impl<'a> Limited<'a> {
    fn new(text: &'a mut String, remaining: usize) -> Self {
        Self {
            text,
            remaining,
            line: 0,
        }
    }
}

impl fmt::Write for Limited<'_> {
    fn write_str(&mut self, input: &str) -> fmt::Result {
        for piece in input.split_inclusive('\n') {
            let newline = piece.ends_with('\n');
            let space = self
                .remaining
                .min(MAX_LINE - self.line + usize::from(newline));
            if piece.len() > space {
                // The final newline, if any, falls outside the retained prefix.
                let end = piece.floor_char_boundary(space.min(MAX_LINE - self.line));
                self.text.push_str(&piece[..end]);
                return Err(fmt::Error);
            }
            self.remaining -= piece.len();
            self.line = if newline { 0 } else { self.line + piece.len() };
            self.text.push_str(piece);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) async fn exercise(client: &Client, nodes: &[Node]) -> Result<()> {
    let targets = nodes
        .first_chunk()
        .context("Expected two comparison nodes")?;
    let comparison = Comparison::prepare(
        "query Compare($r: Int!) { Note(filter: {revision: {_eq: $r}}, limit: 5) { text revision } }",
        serde_json::json!({"r": 7}),
    )?;
    let report = comparison.run(client, targets).await?;
    ensure!(
        report.starts_with("Results: equal\nPlans: equal\n")
            && report.matches("\"Note\": []").count() == 2
            && report.matches("\"operationNode\": [").count() == 2
            && report.matches("\"_eq\": 7").count() >= 2,
        "Unexpected variable-bound profile comparison: {report}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn review_preserves_the_original_and_rejects_unsafe_inputs() {
        let original =
            "# @explain\nquery Q($v: String!) { Note(filter: {text: {_eq: $v}}) { text } }";
        let review = Comparison::prepare(original, json!({"v": "a\nb"}))
            .unwrap()
            .preview();
        assert!(review.contains(original));
        assert!(review.contains("query Q($v: String!) @explain { Note"));
        assert!(review.contains(r#""v": "a\nb""#));
        for invalid in [
            "mutation { add_Note(input: {}) { text } }",
            "subscription { Note { text } }",
            "query @explain(type: execute) { Note { text } }",
            "{ a } mutation M { b }",
            "query {",
        ] {
            assert!(Comparison::prepare(invalid, json!({})).is_err());
        }
        assert!(Comparison::prepare(original, Value::Null).is_err());
        assert!(Comparison::prepare(original, json!({"v": "x".repeat(MAX_LINE)})).is_err());
    }

    #[test]
    fn compare_nested_arrays_and_distinguish_missing_from_null() {
        let a = json!({"Note":[{"a.b": null}, {"revision": 1}]});
        let b = json!({"Note":[{}, {"revision": 2}, false]});
        let mut out = String::new();
        section(&mut out, |s| {
            diff(s, &mut String::from("$"), Some(&a), Some(&b))
        });
        assert!(out.contains("$.Note[0][\"a.b\"]\n  A: null\n  B: <missing>"));
        assert!(out.contains("$.Note[1].revision\n  A: 1\n  B: 2"));
        assert!(out.contains("$.Note[2]\n  A: <missing>\n  B: false"));
    }

    #[test]
    fn partial_data_and_missing_plans_never_count_as_matches() {
        let partial = json!({"data":{"Note":[]}, "errors":[{"message":"denied"}]});
        let error = decode_sample(partial, false).unwrap_err();
        assert!(format!("{error:#}").contains("denied"));
        assert!(decode_sample(json!({"data":{"Note":[]}}), true).is_err());
        assert!(decode_sample(json!({"data":{"explain":{"operationNode":[]}}}), true).is_err());
    }

    fn targets() -> [Node; 2] {
        ["alpha", "beta"].map(|name| Node {
            name: name.into(),
            url: format!("http://{name}.invalid"),
            readonly: false,
            rootdir: None,
            start_args: vec![],
        })
    }

    #[tokio::test]
    async fn one_read_only_target_rejects_the_entire_comparison() {
        let mut nodes = targets();
        nodes[1].readonly = true;
        let comparison = Comparison::prepare("{ Note { text } }", json!({})).unwrap();
        let err = comparison
            .run(&client().unwrap(), &nodes)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("read-only"));
    }

    #[test]
    fn failed_query_and_long_multibyte_output_do_not_hide_plan_comparison() {
        let sample = |data| Sample {
            elapsed: Duration::from_millis(15),
            data,
        };
        let a = Reading {
            query: sample(Ok(json!({"Note":[{"text":"雪".repeat(MAX_LINE)}]}))),
            plan: sample(Ok(json!({"operationNode":[{"scan": true}]}))),
        };
        let b = Reading {
            query: sample(Err(anyhow::anyhow!("denied"))),
            plan: sample(Ok(json!({"operationNode":[{"scan": false}]}))),
        };
        let text = report(&targets(), [Ok(a), Ok(b)]);
        assert!(text.starts_with("Results: unavailable\nPlans: different\n"));
        assert!(text.contains("$.operationNode[0].scan\n  A: true\n  B: false"));
        assert!(text.contains("B · Result FAILED\ndenied"));
        assert!(text.lines().all(|line| line.len() <= MAX_LINE));
        assert!(text.contains("[truncated]\n\nB · Plan"));
    }
}
