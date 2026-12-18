use super::{Scenario, Topology, cluster::Cluster};
use crate::{
    api::{
        self, heads, history,
        network::{self, Action::*},
        query, studio,
        topology::{self, Owner},
    },
    config::Node,
};
use anyhow::{Context, Result, ensure};
use reqwest::Client;
use serde_json::json;
use std::time::Duration;
use tokio::time::{sleep, timeout};

const SETTLE: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Isolated,
    Diverged,
    Merged,
}

pub struct Run {
    cluster: Cluster,
    client: Client,
    pub phase: Phase,
    ids: Vec<String>,
    pub tips: Vec<Vec<String>>,
    pub branches: Option<[String; 2]>,
}

impl Run {
    pub fn new(binary: &str) -> Result<Self> {
        let client = api::client_builder()
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()?;
        Ok(Self {
            cluster: Cluster::new(binary)?,
            client,
            phase: Phase::Ready,
            ids: vec![],
            tips: vec![],
            branches: None,
        })
    }

    pub fn nodes(&self) -> &[Node] {
        &self.cluster.nodes
    }
    pub fn document(&self) -> &str {
        &self.ids[0]
    }
    pub async fn close(self) -> Result<()> {
        self.cluster.close().await
    }

    fn check(&self) -> Result<()> {
        ensure!(
            self.cluster.healthy(),
            "A playground child exited; stopping this run"
        );
        Ok(())
    }

    async fn link(&self, source: usize, action: network::Action, target: usize) -> Result<()> {
        self.check()?;
        let address = &self.cluster.addresses[target];
        let target = if matches!(action, RemoveReplicator) {
            network::peer_id(address).context("Missing peer ID")?
        } else {
            address
        };
        network::apply(&self.client, &self.nodes()[source], action, target, "Note").await?;
        Ok(())
    }

    async fn topics(&self, action: network::Action) -> Result<()> {
        for node in self.nodes() {
            self.check()?;
            network::apply(&self.client, node, action, "", "Note").await?;
        }
        Ok(())
    }

    async fn sample(&self) -> Result<Vec<Vec<String>>> {
        self.check()?;
        heads::single_tips(&self.client, self.nodes(), "Note", &self.ids).await
    }

    async fn agreed(&self) -> Result<Vec<Vec<String>>> {
        timeout(SETTLE, async {
            loop {
                self.check()?;
                if let Ok(tips) = self.sample().await
                    && tips[1..].iter().all(|row| row == &tips[0])
                {
                    return Ok(tips);
                }
                sleep(Duration::from_millis(150)).await;
            }
        })
        .await
        .context("Inconclusive: not all fixture heads matched within 15s")?
    }

    pub async fn start(&mut self, scenario: &Scenario) -> Result<()> {
        self.cluster.start(&self.client, scenario).await?;
        for node in self.nodes() {
            self.check()?;
            studio::prepare(
                &self.client,
                node,
                studio::Kind::Add,
                scenario.schema.clone(),
            )
            .await?
            .plan
            .context("Cannot create Note")?
            .apply(&self.client, node)
            .await?;
        }
        for peer in 1..scenario.nodes {
            self.link(0, Connect, peer).await?;
        }
        if scenario.topology == Topology::Hub {
            self.topics(Subscribe).await?;
            // Subscription acknowledgement is local. Allow the hub to install
            // routes; only the subsequent head reads count as delivery.
            sleep(Duration::from_millis(850)).await;
        }
        self.check()?;
        let inputs = (0..scenario.fixtures)
            .map(|i| json!({"text":scenario.fixture(i),"revision":0}))
            .collect::<Vec<_>>();
        let mutation = "mutation Seed($rows: [NoteMutationInputArg!]!) { add_Note(input: $rows) { _docID text } }";
        let data = api::query_data(
            query::response(
                &self.client,
                &self.nodes()[0],
                mutation,
                &json!({"rows":inputs}),
            )
            .await?,
        )?;
        let rows = data["add_Note"]
            .as_array()
            .context("Missing fixture receipts")?;
        ensure!(
            rows.len() == scenario.fixtures,
            "Incomplete fixture receipts"
        );
        for i in 0..scenario.fixtures {
            let text = scenario.fixture(i);
            let id = rows
                .iter()
                .find(|row| row["text"] == text)
                .and_then(|row| row["_docID"].as_str())
                .filter(|id| api::document_id(id))
                .context("Unexpected fixture receipt")?;
            ensure!(!self.ids.iter().any(|x| x == id), "Duplicate fixture ID");
            self.ids.push(id.to_owned());
        }
        if scenario.topology == Topology::Star {
            for peer in 1..scenario.nodes {
                self.link(0, AddReplicator, peer).await?;
            }
        }
        self.tips = self.agreed().await?;
        Ok(())
    }

    // The last node must be isolated on both sides, including any links
    // formed during gossip. Missing evidence never counts as an empty list.
    async fn cut_verified(&self) -> Result<()> {
        self.check()?;
        let rows = topology::snapshot(&self.client, self.nodes()).await;
        let last = rows.len() - 1;
        for (i, row) in rows.iter().enumerate() {
            ensure!(
                row.active_error.is_none()
                    && row.push_error.is_none()
                    && row
                        .addresses
                        .as_ref()
                        .is_ok_and(|v| v.contains(&self.cluster.addresses[i]))
                    && row.collections.as_ref().is_ok_and(Vec::is_empty)
                    && row.documents.as_ref().is_ok_and(Vec::is_empty)
                    && row.links.iter().all(|link| !link.push
                        && i != last
                        && matches!(link.owner,Owner::Profile(j) if j!=last)),
                "Partition unconfirmed at n{}: routes or missing evidence",
                i + 1
            );
        }
        Ok(())
    }

    pub async fn partition(&mut self, scenario: &Scenario) -> Result<()> {
        ensure!(self.phase == Phase::Ready, "Start a fresh run first");
        let last = scenario.nodes - 1;
        if scenario.topology == Topology::Hub {
            // This hub carries topics only, not peer relays. Remove all
            // receivers instead of killing the hub: pinc can time out on
            // direct redial after losing both its hub and its last peer.
            self.topics(Unsubscribe).await?;
        } else {
            for peer in 1..=last {
                self.link(0, RemoveReplicator, peer).await?;
            }
        }
        let rows = topology::snapshot(&self.client, self.nodes()).await;
        for (i, row) in rows[..last].iter().enumerate() {
            if row
                .links
                .iter()
                .any(|l| l.active && l.owner == Owner::Profile(last))
            {
                self.link(i, Disconnect, last).await?;
            }
        }
        timeout(Duration::from_secs(5), async {
            loop {
                if self.cut_verified().await.is_ok() {
                    break;
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("Partition not observed; no writes sent")?;
        sleep(Duration::from_millis(250)).await;
        self.cut_verified().await?;
        ensure!(
            self.sample().await? == self.tips,
            "Fixture changed before partition"
        );
        self.phase = Phase::Isolated;
        Ok(())
    }

    async fn update(&self, index: usize, fields: &str) -> Result<()> {
        self.check()?;
        let id = self.document();
        let mutation =
            format!("mutation {{update_Note(docID:\"{id}\",input:{{{fields}}}){{_docID}}}}");
        let data = api::query_data(
            query::response(&self.client, &self.nodes()[index], &mutation, &json!({})).await?,
        )?;
        ensure!(
            data["update_Note"][0]["_docID"] == id,
            "Unexpected update receipt"
        );
        Ok(())
    }

    pub async fn write(&mut self) -> Result<()> {
        ensure!(self.phase == Phase::Isolated, "Partition first");
        self.cut_verified().await?;
        ensure!(
            self.sample().await? == self.tips,
            "Unexpected changes during partition"
        );
        let last = self.nodes().len() - 1;
        let (left, right) = tokio::join!(
            self.update(0, "text:\"west\""),
            self.update(last, "text:\"east\"")
        );
        left.context("West outcome uncertain; no retry")?;
        right.context("East outcome uncertain; no retry")?;
        self.cut_verified().await?;
        let tips = self.sample().await?;
        ensure!(
            tips[0][0] != tips[last][0]
                && tips[0][0] != self.tips[0][0]
                && tips[last][0] != self.tips[0][0],
            "Distinct branches not observed"
        );
        for (i, row) in tips.iter().enumerate() {
            ensure!(
                row[1..] == self.tips[i][1..] && (i == 0 || i == last || row[0] == self.tips[i][0]),
                "Unexpected delivery during partition at n{}",
                i + 1
            );
        }
        self.branches = Some([tips[0][0].clone(), tips[last][0].clone()]);
        self.tips = tips;
        self.phase = Phase::Diverged;
        Ok(())
    }

    pub async fn reconnect(&mut self, scenario: &Scenario) -> Result<()> {
        let [west, east] = self
            .branches
            .as_ref()
            .context("Write both branches first")?;
        ensure!(
            self.phase == Phase::Diverged && self.sample().await? == self.tips,
            "Branches changed before reconnect"
        );
        self.cut_verified().await?;
        let last = scenario.nodes - 1;
        // Only an explicit dial from the disconnecting side lifts the cut.
        // Keep topics unsubscribed until direct replay is complete.
        self.link(0, Connect, last)
            .await
            .context("Reopen west to east")?;
        self.link(last, AddReplicator, 0)
            .await
            .context("Replay east to west")?;
        let load = || {
            history::load(
                &self.client,
                &self.nodes()[0],
                "Note".into(),
                self.document().into(),
            )
        };
        timeout(SETTLE, async {
            loop {
                self.check()?;
                if let Ok(h) = load().await
                    && h.graph.complete
                    && h.commits.len() == 3
                    && [west, east].iter().all(|cid| {
                        h.commits
                            .iter()
                            .any(|c| c.head && &c.cid == *cid && c.parents.len() == 1)
                    })
                {
                    return Ok::<_, anyhow::Error>(());
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("Both concurrent tips were not observed; no merge submitted")??;
        self.link(last, RemoveReplicator, 0).await?;
        self.update(0, "revision:1")
            .await
            .context("Merge outcome uncertain; no retry")?;
        let h = load().await?;
        let merge = h.commits.first().context("Missing merge")?;
        ensure!(
            h.graph.complete
                && h.commits.len() == 4
                && merge.head
                && merge.parents.len() == 2
                && merge.parents.contains(west)
                && merge.parents.contains(east),
            "Could not verify both parents"
        );
        for peer in 1..=last {
            self.link(0, AddReplicator, peer).await?;
        }
        let tips = self.agreed().await?;
        ensure!(
            tips[0][0] == merge.cid && tips[0][1..] == self.tips[0][1..],
            "Unexpected heads after merge"
        );
        if scenario.topology == Topology::Hub {
            self.topics(Subscribe).await?;
        }
        self.tips = tips;
        self.phase = Phase::Merged;
        Ok(())
    }
}
