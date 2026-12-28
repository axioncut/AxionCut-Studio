//! Directed Acyclic Graph (DAG) for per-clip and per-track GPU/compositing effects.
//! Enforces strict acyclicity via Kahn's topological sort.

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DagError {
    #[error("duplicate effect node id: {0}")]
    DuplicateNode(String),
    #[error("edge references unknown node id: {0}")]
    UnknownNode(String),
    #[error("effect graph contains a cycle involving node(s): {0:?}")]
    CycleDetected(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectOp {
    ColorSpaceTransform,
    GpuChromaKey,
    PresenterAutoPlace,
    ColorGradePrimary,
    Lut3d,
    BlurKawase,
    Glow,
    Sharpen,
    MosaicRedact,
    DropShadow,
    Transform2d,
    CustomWgsl,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectNode {
    pub id: String,
    pub op: EffectOp,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub params: serde_json::Value,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EffectEdge {
    pub from: String,
    pub to: String,
}

/// Directed acyclic effect graph. Special virtual endpoints `"source"` and `"output"`
/// are always valid edge endpoints.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EffectDag {
    #[serde(default)]
    pub nodes: Vec<EffectNode>,
    #[serde(default)]
    pub edges: Vec<EffectEdge>,
}

impl EffectDag {
    pub const SOURCE: &'static str = "source";
    pub const OUTPUT: &'static str = "output";

    /// Validate uniqueness, edge references, and acyclicity, returning topological execution order
    /// of user nodes (excluding virtual `source`/`output`).
    pub fn topological_order(&self) -> Result<Vec<String>, DagError> {
        let mut node_map: IndexMap<&str, usize> = IndexMap::new();
        for (idx, node) in self.nodes.iter().enumerate() {
            if node.id == Self::SOURCE || node.id == Self::OUTPUT {
                return Err(DagError::DuplicateNode(node.id.clone()));
            }
            if node_map.insert(node.id.as_str(), idx).is_some() {
                return Err(DagError::DuplicateNode(node.id.clone()));
            }
        }

        let is_valid = |id: &str| {
            id == Self::SOURCE || id == Self::OUTPUT || node_map.contains_key(id)
        };

        let mut indegree: HashMap<&str, usize> = HashMap::new();
        let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
        for id in node_map.keys() {
            indegree.insert(*id, 0);
            adj.insert(*id, Vec::new());
        }

        for edge in &self.edges {
            if !is_valid(&edge.from) {
                return Err(DagError::UnknownNode(edge.from.clone()));
            }
            if !is_valid(&edge.to) {
                return Err(DagError::UnknownNode(edge.to.clone()));
            }
            if edge.from == edge.to {
                return Err(DagError::CycleDetected(vec![edge.from.clone()]));
            }
            if node_map.contains_key(edge.from.as_str()) && node_map.contains_key(edge.to.as_str())
            {
                adj.entry(edge.from.as_str())
                    .or_default()
                    .push(edge.to.as_str());
                *indegree.entry(edge.to.as_str()).or_insert(0) += 1;
            }
        }

        let mut queue: VecDeque<&str> = VecDeque::new();
        for id in node_map.keys() {
            if indegree[id] == 0 {
                queue.push_back(*id);
            }
        }

        let mut order = Vec::with_capacity(self.nodes.len());
        let mut visited: HashSet<&str> = HashSet::new();
        while let Some(u) = queue.pop_front() {
            visited.insert(u);
            order.push(u.to_string());
            if let Some(neighbors) = adj.get(u) {
                for &v in neighbors {
                    let deg = indegree.get_mut(v).unwrap();
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }

        if order.len() != self.nodes.len() {
            let cycle_nodes: Vec<String> = self
                .nodes
                .iter()
                .filter(|n| !visited.contains(n.id.as_str()))
                .map(|n| n.id.clone())
                .collect();
            return Err(DagError::CycleDetected(cycle_nodes));
        }

        Ok(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_dag_resolves_in_topological_order() {
        let dag = EffectDag {
            nodes: vec![
                EffectNode {
                    id: "key".into(),
                    op: EffectOp::GpuChromaKey,
                    enabled: true,
                    params: serde_json::json!({}),
                },
                EffectNode {
                    id: "place".into(),
                    op: EffectOp::PresenterAutoPlace,
                    enabled: true,
                    params: serde_json::json!({}),
                },
            ],
            edges: vec![
                EffectEdge { from: "source".into(), to: "key".into() },
                EffectEdge { from: "key".into(), to: "place".into() },
                EffectEdge { from: "place".into(), to: "output".into() },
            ],
        };
        assert_eq!(dag.topological_order().unwrap(), vec!["key", "place"]);
    }

    #[test]
    fn cycle_is_rejected() {
        let dag = EffectDag {
            nodes: vec![
                EffectNode { id: "a".into(), op: EffectOp::BlurKawase, enabled: true, params: serde_json::json!({}) },
                EffectNode { id: "b".into(), op: EffectOp::Glow, enabled: true, params: serde_json::json!({}) },
            ],
            edges: vec![
                EffectEdge { from: "a".into(), to: "b".into() },
                EffectEdge { from: "b".into(), to: "a".into() },
            ],
        };
        assert!(matches!(dag.topological_order(), Err(DagError::CycleDetected(_))));
    }
}
