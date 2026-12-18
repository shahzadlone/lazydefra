use crate::{
    api::{self, query},
    app::State,
    config::Node,
    library::Draft,
    process,
};
use anyhow::{Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

pub(crate) const CONCURRENCY: usize = 4;
const MAX_TARGETS: usize = 32;

pub(crate) fn mark_members(marked: &mut [bool], nodes: &[Node], members: &[String]) {
    for (mark, node) in marked.iter_mut().zip(nodes) {
        *mark = members.contains(&node.name);
    }
}

pub(crate) enum Action {
    Collections,
    Command(String),
    Graphql(String, Value),
}

pub(crate) struct Target<'a> {
    pub index: usize,
    pub node: &'a Node,
    pub skip: Option<&'static str>,
    pub args: Vec<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum Output {
    Collections(Vec<String>),
    Command(String),
    Graphql(Value),
}

impl Output {
    pub(super) fn display(self) -> Result<String> {
        match self {
            Self::Command(text) => Ok(text),
            _ => Ok(serde_json::to_string_pretty(&self)?),
        }
    }
}

impl Action {
    pub(crate) fn draft(draft: Draft) -> Result<Self> {
        let variables = draft.variables()?;
        let op = query::operation(&draft.query)?;
        ensure!(
            !op.operation_type()
                .is_some_and(|ty| ty.subscription_token().is_some()),
            "Subscriptions require a single node"
        );
        query::body(&draft.query, &variables)?;
        Ok(Self::Graphql(draft.query, variables))
    }

    pub(crate) fn may_write(&self) -> bool {
        !matches!(self, Self::Collections)
    }

    // Session-only exclusions and aliases do not exist in a fresh headless run.
    pub(crate) fn targets<'a>(
        &self,
        nodes: &'a [Node],
        marked: &[bool],
        session: Option<&[State]>,
    ) -> Result<Vec<Target<'a>>> {
        let count = marked.iter().filter(|m| **m).count();
        ensure!(
            count <= MAX_TARGETS,
            "Choose at most {MAX_TARGETS} profiles"
        );
        if let Self::Command(input) = self {
            ensure!(!input.contains('\0'), "Invalid client argument");
            if shell_words::split(input)?
                .iter()
                .any(|s| s == "--identity-name" || s.starts_with("--identity-name="))
            {
                bail!("Choose each profile's identity separately before batching");
            }
        }
        let mut targets = Vec::with_capacity(count);
        let mut seen = HashSet::new();
        for (index, (node, selected)) in nodes.iter().zip(marked).enumerate() {
            if !selected {
                continue;
            }
            let state = session.map(|states| &states[index]);
            let endpoint = match node.url.strip_prefix("http://localhost") {
                Some(port) if port.is_empty() || port.starts_with(':') => {
                    std::borrow::Cow::Owned(format!("http://127.0.0.1{port}"))
                }
                _ => std::borrow::Cow::Borrowed(node.url.as_str()),
            };
            let skip = if state.is_some_and(|s| s.busy) {
                Some("busy")
            } else if node.readonly && self.may_write() {
                Some("read-only")
            } else if matches!(self, Self::Graphql(..))
                && state.is_some_and(|s| s.advanced.transaction.is_some())
            {
                Some("transaction")
            } else if matches!(self, Self::Graphql(..)) && state.is_some_and(|s| s.query.signed) {
                Some("signed mode")
            } else if !seen.insert(endpoint) {
                Some("duplicate endpoint")
            } else {
                None
            };
            let args = match (self, skip) {
                (Self::Command(input), None) => {
                    process::command_args(node, state.and_then(|s| s.identity.as_deref()), input)
                        .map_err(|e| anyhow::anyhow!("{}: {e:#}", node.name))?
                }
                _ => vec![],
            };
            targets.push(Target {
                index,
                node,
                skip,
                args,
            });
        }
        Ok(targets)
    }

    pub(crate) async fn run(
        &self,
        client: &reqwest::Client,
        binary: &str,
        node: &Node,
        args: &[String],
    ) -> Result<Output> {
        match self {
            Self::Collections => {
                let names = api::collections(client, node)
                    .await?
                    .into_iter()
                    .map(|item| item.name)
                    .collect();
                Ok(Output::Collections(names))
            }
            Self::Command(_) => {
                ensure!(!node.readonly, "CLI disabled for read-only nodes");
                let mut text = process::checked(binary, args).await?;
                text.retain(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'));
                Ok(Output::Command(text))
            }
            Self::Graphql(query, vars) => {
                let body = query::response(client, node, query, vars).await?;
                if body
                    .get("errors")
                    .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
                {
                    bail!("GraphQL reported errors:\n{body:#}");
                }
                ensure!(body["data"].is_object(), "Missing GraphQL data");
                Ok(Output::Graphql(body))
            }
        }
    }
}
