use super::*;
use std::collections::HashMap;

// One bit per row in the bounded 64-composite page. Iterate in display order,
// independently of the order the server stored a merge's parent links in.
fn indices(mut set: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if set == 0 {
            return None;
        }
        let index = set.trailing_zeros() as usize;
        set &= set - 1;
        Some(index)
    })
}

#[derive(Debug, Default, Clone)]
struct Vertex {
    parents: u64,
    children: u64,
    descendants: u64,
    steps: Option<usize>,
    gap: bool,
}

#[derive(Debug)]
pub struct Graph {
    pub rows: Vec<String>,
    pub complete: bool,
    vertices: Vec<Vertex>,
    cropped: bool,
}

impl Graph {
    pub(super) fn build(commits: &[Commit], cropped: bool) -> Result<Self> {
        let by_cid: HashMap<_, _> = commits
            .iter()
            .enumerate()
            .map(|(i, c)| (c.cid.as_str(), i))
            .collect();
        let mut vertices = vec![Vertex::default(); commits.len()];
        let mut genesis = false;
        // Children precede parents: all paths from the reported heads to this
        // row have already contributed by the time we visit it.
        for (i, commit) in commits.iter().enumerate() {
            if commit.head {
                ensure!(
                    vertices[i].children == 0,
                    "A reported head has a child; refresh history"
                );
                vertices[i].steps = Some(0);
            }
            if commit.height == 1 {
                ensure!(
                    commit.parents.is_empty() && !genesis,
                    "Inconsistent document genesis"
                );
                genesis = true;
            } else if commit.parents.is_empty() {
                vertices[i].gap = true;
            }
            let descendants = vertices[i].descendants | (1 << i);
            let steps = vertices[i].steps;
            for cid in &commit.parents {
                let Some(&p) = by_cid.get(cid.as_str()) else {
                    vertices[i].gap = true;
                    continue;
                };
                ensure!(
                    commits[p].height < commit.height,
                    "Parent height must be below child height"
                );
                vertices[i].parents |= 1 << p;
                let parent = &mut vertices[p];
                parent.children |= 1 << i;
                parent.descendants |= descendants;
                if let Some(n) = steps {
                    parent.steps = Some(parent.steps.map_or(n + 1, |old| old.min(n + 1)));
                }
            }
        }
        let complete = !cropped && genesis && vertices.iter().all(|v| !v.gap && v.steps.is_some());
        let mut graph = Self {
            rows: Vec::with_capacity(commits.len()),
            complete,
            vertices,
            cropped,
        };
        let mut lanes = vec![None; commits.len()];
        for (i, commit) in commits.iter().enumerate() {
            let v = &graph.vertices[i];
            let mut row = format!("#{:<2} ", i + 1);
            draw(&mut row, &mut lanes, i, v.parents);
            if commit.head {
                row.push_str(" head");
            } else if v.steps.is_none() {
                row.push_str(" unlinked");
            }
            if commit.height == 1 {
                row.push_str(" genesis");
            } else if commit.parents.len() > 1 {
                row.push_str(" merge");
            } else if !v.gap {
                row.push_str(" update");
            }
            if v.gap {
                row.push_str(" gap");
            }
            if v.children.count_ones() > 1 {
                row.push_str(" branch");
            }
            if complete && graph.peers(i).next().is_some() {
                row.push_str(" concurrent");
            }
            let short = &commit.cid[commit.cid.len().saturating_sub(8)..];
            write!(row, " h{} {short}", commit.height)?;
            graph.rows.push(row);
        }
        Ok(graph)
    }

    pub fn relation(&self, a: usize, b: usize) -> &'static str {
        if a == b {
            "same"
        } else if self.vertices[a].descendants & (1 << b) != 0 {
            "ancestor"
        } else if self.vertices[b].descendants & (1 << a) != 0 {
            "descendant"
        } else if self.complete {
            "concurrent"
        } else {
            // A missing path is not evidence that no path exists.
            "unknown"
        }
    }

    fn peers(&self, index: usize) -> impl Iterator<Item = usize> {
        (0..self.vertices.len())
            .filter(move |&i| matches!(self.relation(index, i), "concurrent" | "unknown"))
    }

    pub fn path(&self, selected: usize) -> Option<Vec<usize>> {
        let mut steps = self.vertices.get(selected)?.steps?;
        let mut path = Vec::with_capacity(steps + 1);
        let mut i = selected;
        path.push(i);
        while steps > 0 {
            steps -= 1;
            i = indices(self.vertices[i].children)
                .find(|&c| self.vertices[c].steps == Some(steps))?;
            path.push(i);
        }
        path.reverse();
        Some(path)
    }

    pub fn describe(&self, index: usize) -> String {
        let v = &self.vertices[index];
        let mut text = String::from("parents");
        numbers(&mut text, indices(v.parents), v.gap);
        text.push_str(" · children");
        numbers(&mut text, indices(v.children), false);
        text.push_str(if self.complete {
            " · concurrent"
        } else {
            " · unknown"
        });
        numbers(&mut text, self.peers(index), false);
        if self.cropped {
            text.push_str(" · cropped");
        }
        if v.steps.is_none() {
            text.push_str(" · no head path");
        }
        text
    }
}

fn numbers(text: &mut String, rows: impl Iterator<Item = usize>, gap: bool) {
    let start = text.len();
    for i in rows {
        let _ = write!(text, " #{}", i + 1);
    }
    if gap {
        text.push_str(" ?");
    } else if text.len() == start {
        text.push_str(" -");
    }
}

// A lane stays in its column until the parent it points to is reached. A
// merge opens lanes (┐); branches converge on an existing lane (├). The
// numbered edges in describe remain exact even when the lanes overflow.
fn draw(row: &mut String, lanes: &mut [Option<usize>], index: usize, parents: u64) {
    let vacant = |lanes: &[Option<usize>]| lanes.iter().position(Option::is_none).unwrap();
    let here = lanes
        .iter()
        .position(|&p| p == Some(index))
        .unwrap_or_else(|| vacant(lanes));
    lanes[here] = None;
    let mut cells = [' '; 7];
    let mut left = here;
    let mut right = here;
    let mut overflow = here > 3;
    for (col, lane) in lanes.iter().enumerate() {
        if lane.is_some() {
            if col <= 3 {
                cells[2 * col] = '│';
            } else {
                overflow = true;
            }
        }
    }
    for parent in indices(parents) {
        let col = lanes
            .iter()
            .position(|&p| p == Some(parent))
            .unwrap_or_else(|| {
                if lanes[here].is_none() {
                    here
                } else {
                    vacant(lanes)
                }
            });
        if col <= 3 {
            cells[2 * col] = if lanes[col].is_some() { '┼' } else { '┬' };
        } else {
            overflow = true;
        }
        lanes[col] = Some(parent);
        left = left.min(col);
        right = right.max(col);
    }
    for (x, cell) in cells.iter_mut().enumerate() {
        *cell = match *cell {
            _ if x == here * 2 => '●',
            '┼' if x == left * 2 => '├',
            '┼' if x == right * 2 => '┤',
            '┬' if x == left * 2 => '┌',
            '┬' if x == right * 2 => '┐',
            ' ' if x > left * 2 && x < right * 2 => '─',
            other => other,
        };
    }
    if overflow {
        cells[5] = '…';
        cells[6] = if here >= 3 { '●' } else { ' ' };
    }
    row.extend(cells);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(cid: &str, height: u64, head: bool, parents: &[&str]) -> Commit {
        Commit {
            cid: cid.into(),
            version: String::new(),
            height,
            head,
            parents: parents.iter().map(|s| (*s).into()).collect(),
            fields: vec![],
        }
    }

    #[test]
    fn unequal_branches_are_concurrent_and_the_shorter_path_wins() {
        let graph = Graph::build(
            &[
                commit("merge", 4, true, &["short", "long"]),
                commit("long", 3, false, &["edit"]),
                commit("short", 2, false, &["root"]),
                commit("edit", 2, false, &["root"]),
                commit("root", 1, false, &[]),
            ],
            false,
        )
        .unwrap();
        assert!(graph.complete);
        assert_eq!(graph.path(4), Some(vec![0, 2, 4]));
        assert_eq!(graph.path(0), Some(vec![0]));
        assert_eq!(graph.relation(2, 1), "concurrent");
        assert_eq!(graph.relation(0, 4), "descendant");
        assert_eq!(graph.relation(4, 1), "ancestor");
        assert_eq!(graph.relation(1, 1), "same");
        assert!(graph.rows[0].contains("●─┐"));
        assert!(graph.rows[4].contains("genesis branch"));
        assert!(
            graph
                .describe(2)
                .contains("parents #5 · children #1 · concurrent #2 #4")
        );
    }

    #[test]
    fn partial_history_retains_edges_but_cannot_prove_concurrency() {
        let commits = [
            commit("a", 3, true, &["missing"]),
            commit("b", 2, true, &["root"]),
            commit("root", 1, false, &[]),
        ];
        let graph = Graph::build(&commits, false).unwrap();
        assert!(!graph.complete);
        assert_eq!(graph.relation(0, 1), "unknown");
        assert_eq!(graph.relation(1, 2), "descendant");
        assert_eq!(graph.path(2), Some(vec![1, 2]));
        assert!(graph.describe(0).contains("parents ?"));
        assert!(!graph.rows.iter().any(|s| s.contains("concurrent")));

        let cropped = Graph::build(&commits[1..], true).unwrap();
        assert!(!cropped.complete);
        assert!(cropped.describe(1).contains("cropped"));
    }

    #[test]
    fn missing_links_do_not_invent_a_root_or_a_path() {
        let graph = Graph::build(
            &[commit("tip", 3, true, &[]), commit("root", 1, false, &[])],
            false,
        )
        .unwrap();
        assert!(graph.rows[0].contains("gap"));
        assert!(!graph.rows[0].contains("genesis"));
        assert_eq!(graph.path(1), None);
        assert_eq!(graph.relation(0, 1), "unknown");
    }

    #[test]
    fn folded_lanes_keep_all_edges_and_head_paths_on_a_full_page() {
        let mut commits: Vec<_> = (0..63)
            .map(|i| commit(&format!("tip{i}"), 2, true, &["root"]))
            .collect();
        commits.push(commit("root", 1, false, &[]));
        let heads = Graph::build(&commits, false).unwrap();
        assert_eq!(heads.relation(0, 62), "concurrent");
        assert_eq!(heads.path(63), Some(vec![0, 63]));

        let mut merge = commit("merge", 3, true, &[]);
        for tip in &mut commits[1..63] {
            tip.head = false;
            merge.parents.push(tip.cid.clone());
        }
        commits[0] = merge;
        let graph = Graph::build(&commits, false).unwrap();
        assert!(graph.rows[0].contains('…'));
        assert!(graph.rows[62].contains('●'));
        assert_eq!(graph.path(62), Some(vec![0, 62]));
        assert!(graph.describe(62).contains("parents #64 · children #1"));
    }

    #[test]
    fn contradictory_edges_and_heads_are_rejected() {
        let tip = commit("tip", 2, true, &["root"]);
        assert!(Graph::build(&[tip, commit("root", 1, true, &[])], false).is_err());
        assert!(Graph::build(&[commit("loop", 2, true, &["loop"])], false).is_err());
    }
}
