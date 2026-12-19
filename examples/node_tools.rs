//! Companion to examples/extensions/desk.toml. Reads one v1 request, writes one v1 reply.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    time::{Duration, Instant},
};

fn pulse(status: &Value, budget: u64) -> String {
    let reachability = match status["online"].as_bool() {
        Some(true) => "Online",
        Some(false) => "Health check failed",
        None => "Waiting for first probe",
    };
    let timing = match status["latency_ms"].as_u64() {
        Some(ms) => format!(
            "{ms} ms · {} budget",
            if ms <= budget { "within" } else { "over" }
        ),
        None => "Unavailable".into(),
    };
    let access = if status["readonly"] == true {
        "Read only"
    } else {
        "Read / write"
    };
    let source = if status["managed"] == true {
        "Managed profile"
    } else {
        "External profile"
    };
    format!(
        "NODE PULSE    /    last workspace probe\n\nHealth       {reachability}\nLatency      {timing}\nBudget       {budget} ms\n\nProfile      {source}\nAccess       {access}\n\nNo request sent. Refresh for a newer snapshot."
    )
}

async fn probe(endpoint: &str) -> Result<String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()?;
    let start = Instant::now();
    let mut response = client
        .get(format!("{endpoint}/health-check"))
        .send()
        .await?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            body.len() + chunk.len() <= 1024,
            "Unexpected health response"
        );
        body.extend_from_slice(&chunk);
    }
    let healthy = response.status().is_success()
        && serde_json::from_slice::<String>(&body).is_ok_and(|s| s == "Healthy");
    Ok(format!(
        "DIRECT PROBE    /    unsigned GET\n\n{endpoint}/health-check\n\nHTTP         {}\nHealth       {}\nElapsed      {} ms",
        response.status(),
        if healthy { "Healthy" } else { "Not confirmed" },
        start.elapsed().as_millis()
    ))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let input: Value = serde_json::from_reader(io::stdin().lock().take(65537))?;
    ensure!(input["version"] == 1, "Unsupported interface");
    let args: Vec<_> = std::env::args().skip(1).collect();
    let text = match args.as_slice() {
        [tool, budget] if tool == "pulse" && input["kind"] == "panel" => pulse(
            input.get("status").context("Status required")?,
            budget.parse()?,
        ),
        [tool] if tool == "probe" && input["kind"] == "command" => {
            probe(input["endpoint"].as_str().context("Endpoint required")?).await?
        }
        _ => bail!("Use pulse <budget-ms> or probe"),
    };
    println!("{}", json!({"version":1,"text":text}));
    Ok(())
}
