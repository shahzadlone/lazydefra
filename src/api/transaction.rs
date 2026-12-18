#[cfg(test)]
mod tests;

use super::{Client, Node, Result, StatusCode, Value, body, ensure, json, query};
use anyhow::{Context, bail};
use reqwest::{
    RequestBuilder,
    header::{AUTHORIZATION, HeaderValue},
};
use serde::Deserialize;
use std::fmt::Write;

// Keep the original authorization for the lifetime of the handle. Resolving a
// mutable keyring alias again could silently switch callers mid-transaction.
pub struct Transaction {
    node: Node,
    api: &'static str,
    auth: Option<HeaderValue>,
    actor: String,
    id: u64,
    journal: String,
    uncertain_statement: bool,
    finalizing: bool,
}

pub struct Statement {
    body: Vec<u8>,
    preview: String,
    mutation: bool,
}

#[derive(Deserialize)]
struct Handle {
    id: u64,
}

#[derive(Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Open,
    Committing,
    Committed,
    Aborted,
    Indeterminate,
    Unknown,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    outcome: Outcome,
}

pub enum Action {
    Run(Statement),
    Inspect,
    Commit,
    Discard,
}

impl Transaction {
    pub async fn begin(
        client: &Client,
        node: Node,
        binary: &str,
        alias: Option<String>,
    ) -> Result<Self> {
        ensure!(!node.readonly, "Read-only profile · transactions disabled");
        let auth = match &alias {
            Some(name) => Some(crate::process::transaction_auth(binary, &node, name).await?),
            None => None,
        };
        let api = query::route(client, &node).await?;
        let mut request = client.post(format!("{}/api/{api}/tx", node.url));
        if let Some(header) = &auth {
            request = request.header(AUTHORIZATION, header);
        }
        let response = request
            .send()
            .await
            .context("Begin outcome unknown; no retry")?;
        let handle: Handle = serde_json::from_value(json(response).await?)
            .context("Missing transaction ID; no retry")?;
        Ok(Self {
            node,
            api,
            auth,
            actor: alias.map_or_else(|| "Unsigned HTTP".into(), |a| format!("Signed · {a}")),
            id: handle.id,
            journal: String::new(),
            uncertain_statement: false,
            finalizing: false,
        })
    }

    pub fn label(&self) -> String {
        format!("Tx {} · {}", self.id, self.actor)
    }

    pub fn pending(&self) -> &str {
        if self.journal.is_empty() {
            "No mutations submitted here."
        } else {
            &self.journal
        }
    }
    pub fn locked(&self) -> bool {
        self.finalizing
    }
    pub fn can_commit(&self) -> bool {
        !self.finalizing && !self.uncertain_statement
    }

    pub fn prepare(&self, query: String, variables: Value) -> Result<Statement> {
        ensure!(!self.finalizing, "Finalization unresolved · inspect only");
        let op = query::operation(&query)?;
        let ty = op.operation_type();
        ensure!(
            !ty.as_ref()
                .is_some_and(|t| t.subscription_token().is_some()),
            "No subscriptions inside transactions"
        );
        let mutation = ty.is_some_and(|t| t.mutation_token().is_some());
        ensure!(variables.is_object(), "Expected an object for variables");
        ensure!(
            !mutation || !self.uncertain_statement,
            "Earlier mutation uncertain · read or discard only"
        );
        let body = query::body(&query, &variables)?;
        let preview = format!(
            "{}\n{query}\nVariables: {variables}",
            if mutation { "Mutation" } else { "Read" }
        );
        ensure!(
            !mutation || self.journal.len() + preview.len() + 128 <= 256 * 1024,
            "Pending review exceeds 256 KiB"
        );
        Ok(Statement {
            body,
            preview,
            mutation,
        })
    }

    fn authorize(&self, request: RequestBuilder) -> RequestBuilder {
        if let Some(auth) = &self.auth {
            request.header(AUTHORIZATION, auth)
        } else {
            request
        }
    }

    fn url(&self) -> String {
        format!("{}/api/{}/tx/{}", self.node.url, self.api, self.id)
    }

    async fn run(&mut self, client: &Client, statement: Statement) -> Result<String> {
        ensure!(
            !self.finalizing && (!statement.mutation || self.can_commit()),
            "Transaction locked"
        );
        let request = query::encoded_request(client, &self.node, self.api, statement.body)
            .header("x-defradb-tx", self.id);
        if statement.mutation {
            self.uncertain_statement = true;
            writeln!(self.journal, "\n{}", statement.preview)?;
        }
        let response = json(self.authorize(request).send().await?).await?;
        let data = response["data"].as_object();
        let ok = response
            .get("errors")
            .is_none_or(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty))
            && data.is_some_and(|obj| {
                !obj.is_empty()
                    && obj.values().all(|v| {
                        !v.is_null()
                            && (!statement.mutation || !v.as_array().is_some_and(Vec::is_empty))
                    })
            });
        if statement.mutation && ok {
            self.uncertain_statement = false;
            self.journal.push_str("Data returned · not committed\n");
        }
        let label = if !ok {
            "Unconfirmed · check errors and data"
        } else if statement.mutation {
            "Mutation response · not committed"
        } else {
            "Transaction read"
        };
        let text = format!("{label}\n{response:#}");
        ensure!(
            text.len() <= super::MAX_BODY
                && text.lines().all(|line| line.len() <= u16::MAX as usize),
            "{label} · result too large to display"
        );
        Ok(text)
    }

    async fn inspect(&self, client: &Client) -> Result<Outcome> {
        let reply = self.authorize(client.get(self.url())).send().await?;
        ensure!(
            reply.status() == StatusCode::OK,
            "Outcome unavailable (HTTP {})",
            reply.status()
        );
        let mut budget = super::MAX_BODY;
        Ok(
            serde_json::from_slice::<Receipt>(&body(reply, &mut budget).await?)
                .context("Unrecognized outcome receipt")?
                .outcome,
        )
    }

    // Only a complete empty 200 or an explicit decision is evidence. Never
    // resend a finalization, even when a racing GET still reports Open.
    async fn finish(&self, client: &Client, commit: bool) -> Result<Outcome> {
        let request = if commit {
            client.post(self.url())
        } else {
            client.delete(self.url())
        };
        let reply = self.authorize(request).send().await?;
        let status = reply.status();
        let mut budget = super::MAX_BODY;
        let bytes = body(reply, &mut budget).await?;
        if status == StatusCode::OK && bytes.is_empty() {
            return Ok(if commit {
                Outcome::Committed
            } else {
                Outcome::Aborted
            });
        }
        if status.is_client_error()
            && commit
            && serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v["outcome"] == "aborted")
        {
            return Ok(Outcome::Aborted);
        }
        bail!("No final receipt (HTTP {status})")
    }

    pub async fn apply(&mut self, client: &Client, action: Action) -> Result<(bool, String)> {
        if let Action::Run(statement) = action {
            let mutation = statement.mutation;
            let result = self.run(client, statement).await;
            if mutation && self.uncertain_statement {
                self.journal.push_str("Unconfirmed · discard only\n");
                return result
                    .map(|text| (false, format!("Mutation uncertain · discard only\n{text}")))
                    .context("Mutation uncertain · discard only; do not replay");
            }
            return Ok((false, result?));
        }
        let mut prefix = "";
        let result = if matches!(action, Action::Inspect) {
            self.inspect(client).await
        } else {
            let commit = matches!(action, Action::Commit);
            ensure!(
                !self.finalizing && (!commit || self.can_commit()),
                "Finalization blocked · inspect the transaction"
            );
            self.finalizing = true;
            match self.finish(client, commit).await {
                Ok(outcome) => Ok(outcome),
                Err(_) => {
                    prefix = "Final reply uncertain · checked outcome once\n";
                    self.inspect(client).await
                }
            }
        };
        let outcome = match result {
            Ok(value) => value,
            Err(error) => {
                return Ok((
                    false,
                    format!(
                        "{prefix}Outcome unknown · {error:#}\nCheck the original node. Do not replay writes."
                    ),
                ));
            }
        };
        let closed = matches!(outcome, Outcome::Committed | Outcome::Aborted);
        self.finalizing |= !matches!(outcome, Outcome::Open);
        let advice = if closed {
            ""
        } else if self.finalizing {
            "\nInspect only · do not resubmit. Verify data on the node."
        } else {
            "\nNo final decision yet."
        };
        Ok((closed, format!("{prefix}Outcome: {outcome:?}{advice}")))
    }
}

impl Statement {
    pub fn preview(&self) -> &str {
        &self.preview
    }
}
