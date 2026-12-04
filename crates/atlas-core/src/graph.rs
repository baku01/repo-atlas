//! Commit ordering and lane assignment for the commit graph.
//!
//! Remote APIs return plain commit logs. [`order_commits`] merges several logs into one
//! topologically sorted list (children before parents, newest first) and [`layout`] assigns
//! every commit to a column and computes the line segments needed to draw it.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use crate::model::Commit;

/// Number of distinct lane colors (matches the theme palette length).
pub const LANE_COLORS: usize = 10;

/// A line from `(from, edge)` to `(to, center)` for the top half of a row, or from
/// `(from, center)` to `(to, edge)` for the bottom half.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seg {
    pub from: usize,
    pub to: usize,
    pub color: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRow {
    pub column: usize,
    pub color: usize,
    pub top: Vec<Seg>,
    pub bottom: Vec<Seg>,
    /// Number of columns this row needs.
    pub width: usize,
    pub is_merge: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Graph {
    pub rows: Vec<GraphRow>,
    pub max_width: usize,
}

/// Merges commit logs (for example one per selected branch) into a single list where every
/// commit appears before its parents. Duplicates are removed; ties are broken by author time.
pub fn order_commits(logs: Vec<Vec<Commit>>) -> Vec<Commit> {
    let mut unique: Vec<Commit> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for log in logs {
        for commit in log {
            if seen.insert(commit.sha.clone()) {
                unique.push(commit);
            }
        }
    }
    let index: HashMap<&str, usize> = unique
        .iter()
        .enumerate()
        .map(|(i, c)| (c.sha.as_str(), i))
        .collect();
    let mut pending_children = vec![0usize; unique.len()];
    for commit in &unique {
        let mut counted: Vec<usize> = Vec::new();
        for parent in &commit.parents {
            if let Some(&p) = index.get(parent.as_str())
                && !counted.contains(&p)
            {
                counted.push(p);
                pending_children[p] += 1;
            }
        }
    }
    let mut heap: BinaryHeap<(i64, Reverse<usize>)> = BinaryHeap::new();
    for (i, commit) in unique.iter().enumerate() {
        if pending_children[i] == 0 {
            heap.push((commit.time, Reverse(i)));
        }
    }
    let mut order: Vec<usize> = Vec::with_capacity(unique.len());
    while let Some((_, Reverse(i))) = heap.pop() {
        order.push(i);
        let mut visited: Vec<usize> = Vec::new();
        for parent in &unique[i].parents {
            if let Some(&p) = index.get(parent.as_str()) {
                if visited.contains(&p) {
                    continue;
                }
                visited.push(p);
                pending_children[p] -= 1;
                if pending_children[p] == 0 {
                    heap.push((unique[p].time, Reverse(p)));
                }
            }
        }
    }
    let mut slots: Vec<Option<Commit>> = unique.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

struct Lane {
    sha: String,
    color: usize,
}

fn first_free(lanes: &mut Vec<Option<Lane>>) -> usize {
    if let Some(position) = lanes.iter().position(|l| l.is_none()) {
        position
    } else {
        lanes.push(None);
        lanes.len() - 1
    }
}

/// Computes the lane layout of an ordered commit list (see [`order_commits`]).
pub fn layout(commits: &[Commit]) -> Graph {
    let mut lanes: Vec<Option<Lane>> = Vec::new();
    let mut next_color = 0usize;
    let mut rows: Vec<GraphRow> = Vec::with_capacity(commits.len());
    let mut max_width = 1usize;

    for commit in commits {
        let before_len = lanes.len();
        let expecting: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| matches!(lane, Some(l) if l.sha == commit.sha))
            .map(|(i, _)| i)
            .collect();

        let (column, color) = match expecting.first() {
            Some(&first) => {
                let color = lanes[first].as_ref().map(|l| l.color).unwrap_or(0);
                (first, color)
            }
            None => {
                let column = first_free(&mut lanes);
                let color = next_color % LANE_COLORS;
                next_color += 1;
                (column, color)
            }
        };

        let mut top: Vec<Seg> = Vec::new();
        for (i, lane) in lanes.iter().enumerate() {
            if let Some(lane) = lane {
                if expecting.contains(&i) {
                    top.push(Seg {
                        from: i,
                        to: column,
                        color: lane.color,
                    });
                } else {
                    top.push(Seg {
                        from: i,
                        to: i,
                        color: lane.color,
                    });
                }
            }
        }
        for &i in &expecting {
            lanes[i] = None;
        }

        let mut bottom: Vec<Seg> = Vec::new();
        for (i, lane) in lanes.iter().enumerate() {
            if let Some(lane) = lane {
                bottom.push(Seg {
                    from: i,
                    to: i,
                    color: lane.color,
                });
            }
        }
        for (position, parent) in commit.parents.iter().enumerate() {
            let existing = lanes
                .iter()
                .position(|l| l.as_ref().map(|l| l.sha == *parent).unwrap_or(false));
            if let Some(k) = existing {
                let lane_color = lanes[k].as_ref().map(|l| l.color).unwrap_or(color);
                bottom.push(Seg {
                    from: column,
                    to: k,
                    color: if position == 0 { color } else { lane_color },
                });
            } else if position == 0 {
                lanes[column] = Some(Lane {
                    sha: parent.clone(),
                    color,
                });
                bottom.push(Seg {
                    from: column,
                    to: column,
                    color,
                });
            } else {
                let slot = first_free(&mut lanes);
                let slot_color = next_color % LANE_COLORS;
                next_color += 1;
                lanes[slot] = Some(Lane {
                    sha: parent.clone(),
                    color: slot_color,
                });
                bottom.push(Seg {
                    from: column,
                    to: slot,
                    color: slot_color,
                });
            }
        }

        let mut width = before_len.max(lanes.len()).max(column + 1);
        for seg in top.iter().chain(bottom.iter()) {
            width = width.max(seg.from + 1).max(seg.to + 1);
        }
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }
        max_width = max_width.max(width);
        rows.push(GraphRow {
            column,
            color,
            top,
            bottom,
            width,
            is_merge: commit.parents.len() > 1,
        });
    }
    Graph { rows, max_width }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(sha: &str, parents: &[&str], time: i64) -> Commit {
        Commit {
            sha: sha.to_string(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            time,
            ..Default::default()
        }
    }

    #[test]
    fn linear_history_stays_in_column_zero() {
        let commits = [c("c", &["b"], 3), c("b", &["a"], 2), c("a", &[], 1)];
        let graph = layout(&commits);
        assert!(graph.rows.iter().all(|r| r.column == 0));
        assert_eq!(graph.max_width, 1);
        assert!(graph.rows[0].top.is_empty());
        assert!(graph.rows[2].bottom.is_empty());
    }

    #[test]
    fn merge_commit_opens_and_closes_a_lane() {
        let commits = [
            c("m", &["a", "b"], 4),
            c("a", &["r"], 3),
            c("b", &["r"], 2),
            c("r", &[], 1),
        ];
        let graph = layout(&commits);
        let columns: Vec<usize> = graph.rows.iter().map(|r| r.column).collect();
        assert_eq!(columns, vec![0, 0, 1, 0]);
        assert!(graph.rows[0].is_merge);
        // b's lane merges back into column 0
        assert!(
            graph.rows[2]
                .bottom
                .iter()
                .any(|s| s.from == 1 && s.to == 0)
        );
        // r receives lane 0 only (lane 1 was closed)
        assert_eq!(graph.rows[3].top.len(), 1);
        assert_eq!(graph.max_width, 2);
    }

    #[test]
    fn ordering_puts_children_before_parents() {
        let log1 = vec![c("b", &["a"], 2), c("a", &[], 1)];
        let log2 = vec![c("x", &["a"], 5), c("a", &[], 1)];
        let ordered = order_commits(vec![log1, log2]);
        let shas: Vec<&str> = ordered.iter().map(|c| c.sha.as_str()).collect();
        assert_eq!(shas, vec!["x", "b", "a"]);
    }

    #[test]
    fn ordering_handles_clock_skew() {
        // child has an older timestamp than its parent: still child first.
        let log = vec![c("child", &["parent"], 1), c("parent", &[], 9)];
        let ordered = order_commits(vec![log]);
        assert_eq!(ordered[0].sha, "child");
    }

    #[test]
    fn dangling_parents_keep_their_lane() {
        let commits = [c("b", &["missing"], 2), c("a", &["missing"], 1)];
        let graph = layout(&commits);
        assert_eq!(graph.rows[0].column, 0);
        // a is unrelated to lane 0's expectation of "missing" → new lane
        assert_eq!(graph.rows[1].column, 1);
    }
}
