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

// A snapshot is not atomic: either endpoint can be first to report a new
// connection. Only return owned peers, always on the side that will redial.
fn crossing(rows: &[topology::Profile], addresses: &[String]) -> Result<Vec<usize>> {
    let last = rows.len() - 1;
    for (i, row) in rows.iter().enumerate() {
        ensure!(
            row.active_error.is_none()
                && row.push_error.is_none()
                && row.addresses.as_ref().is_ok_and(|v| v == &addresses[i..=i])
                && row.collections.as_ref().is_ok_and(Vec::is_empty)
                && row.documents.as_ref().is_ok_and(Vec::is_empty)
                && row.links.iter().all(|link| {
                    !link.push && matches!(link.owner, Owner::Profile(j) if j != i)
                }),
            "Partition unconfirmed at n{}: unexpected routes or missing evidence",
            i + 1
        );
    }
    let sees = |i: usize, j| {
        rows[i]
            .links
            .iter()
            .any(|link| link.active && link.owner == Owner::Profile(j))
    };
    Ok((0..last)
        .filter(|&i| sees(i, last) || sees(last, i))
        .collect())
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

    async fn agreed(&self, push: bool) -> Result<Vec<Vec<String>>> {
        // A replicator acknowledgement starts a background replay. Overlapping
        // replays can lose libp2p streams. Gate each new push on actual delivery,
        // keeping one deadline and a final sample of every node together.
        let last = self.nodes().len() - 1;
        let mut peer = if push { 1 } else { last };
        timeout(SETTLE, async {
            loop {
                if push {
                    self.link(0, AddReplicator, peer).await?;
                }
                loop {
                    self.check()?;
                    let nodes = &self.nodes()[..=peer];
                    if let Ok(tips) =
                        heads::single_tips(&self.client, nodes, "Note", &self.ids).await
                        && tips[1..].iter().all(|row| row == &tips[0])
                    {
                        if peer == last {
                            return Ok(tips);
                        }
                        peer += 1;
                        break;
                    }
                    sleep(Duration::from_millis(150)).await;
                }
            }
        })
        .await
        .with_context(|| {
            format!(
                "Inconclusive: delivery through n{} not verified within 15s; no replay repeated",
                peer + 1
            )
        })?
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
        self.tips = self.agreed(scenario.topology == Topology::Star).await?;
        Ok(())
    }

    async fn crossing_peers(&self) -> Result<Vec<usize>> {
        self.check()?;
        let rows = topology::snapshot(&self.client, self.nodes()).await;
        self.check()?;
        crossing(&rows, &self.cluster.addresses)
    }

    async fn cut_verified(&self) -> Result<()> {
        ensure!(
            self.crossing_peers().await?.is_empty(),
            "Partition lost: a peer reconnected"
        );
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
        // v0.20.0 removes Kademlia routes only on explicit local disconnect,
        // even for peers no longer active. Clear both ends of every possible
        // crossing, then observe past libp2p-kad's 500 ms automatic bootstrap.
        // Pinc disconnects are sticky: only the side that will redial may block.
        let libp2p = self.cluster.addresses[last].starts_with("/ip4/");
        let quiet = Duration::from_millis(if libp2p { 750 } else { 250 });
        timeout(Duration::from_secs(5), async {
            let mut purge_routes = libp2p;
            let mut clear = false;
            loop {
                let peers = self.crossing_peers().await?;
                if !purge_routes && peers.is_empty() {
                    if clear {
                        return Ok::<_, anyhow::Error>(());
                    }
                    clear = true;
                    sleep(quiet).await;
                    continue;
                }
                for peer in 0..last {
                    if purge_routes || peers.contains(&peer) {
                        self.link(peer, Disconnect, last).await?;
                        if libp2p {
                            self.link(last, Disconnect, peer).await?;
                        }
                    }
                }
                purge_routes = false;
                clear = false;
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("Partition not observed; no writes sent")??;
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
        let tips = self.agreed(true).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use topology::{Link, Profile};

    #[test]
    fn partition_tracks_asymmetric_links_but_never_targets_unknown_peers() {
        let addresses = ["a", "b", "c"].map(String::from);
        let mut rows = addresses.each_ref().map(|address| Profile {
            addresses: Ok(vec![address.clone()]),
            active_error: None,
            push_error: None,
            collections: Ok(vec![]),
            documents: Ok(vec![]),
            links: vec![],
        });
        let peer = |i: usize| Link {
            id: addresses[i].clone(),
            owner: Owner::Profile(i),
            active: true,
            push: false,
            collections: None,
            observers: 1,
        };
        rows[0].links.push(peer(1));
        assert!(crossing(&rows, &addresses).unwrap().is_empty());
        rows[2].links.push(peer(1));
        assert_eq!(crossing(&rows, &addresses).unwrap(), [1]);
        rows[0].links.push(peer(2));
        rows[1].links.push(peer(2));
        assert_eq!(crossing(&rows, &addresses).unwrap(), [0, 1]);
        rows[2].links[0].owner = Owner::External;
        assert!(crossing(&rows, &addresses).is_err());
        rows[2].links.clear();
        rows[1].active_error = Some("unavailable".into());
        assert!(crossing(&rows, &addresses).is_err());
        rows[1].active_error = None;
        rows[0].links[0].push = true;
        assert!(crossing(&rows, &addresses).is_err());
    }
}
