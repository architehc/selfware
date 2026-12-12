//! Knowledge Graph Tools
//!
//! Tools for building and querying a knowledge graph of code entities,
//! relationships, and facts discovered during analysis.

use crate::config::SafetyConfig;
use crate::tools::file::{resolve_safety_config, validate_tool_path};
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use tokio::sync::RwLock;

use super::Tool;

// ============================================================================
// Knowledge Graph Data Structures
// ============================================================================

/// A node in the knowledge graph
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeNode {
    pub id: String,
    pub node_type: NodeType,
    pub name: String,
    pub description: Option<String>,
    pub properties: HashMap<String, String>,
    pub file_path: Option<String>,
    pub line_number: Option<u32>,
    pub created_at: String,
}

/// Types of nodes in the knowledge graph
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum NodeType {
    Function,
    Struct,
    Enum,
    Trait,
    Module,
    File,
    Crate,
    Test,
    Concept,
    Fact,
    Todo,
    Bug,
    Feature,
    Custom(String),
}

impl std::fmt::Display for NodeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NodeType::Custom(s) => write!(f, "{}", s),
            _ => write!(f, "{:?}", self).map(|_| ()).map(|_| ()),
        }
    }
}

/// A relationship between nodes
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeEdge {
    pub from_id: String,
    pub to_id: String,
    pub relation: RelationType,
    pub properties: HashMap<String, String>,
    pub created_at: String,
}

/// Types of relationships
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum RelationType {
    // Code relationships
    Calls,
    CalledBy,
    Uses,
    UsedBy,
    Implements,
    ImplementedBy,
    Extends,
    ExtendedBy,
    Contains,
    ContainedIn,
    Imports,
    ImportedBy,
    DependsOn,
    DependencyOf,
    Tests,
    TestedBy,

    // Semantic relationships
    RelatedTo,
    SimilarTo,
    Explains,
    ExplainedBy,
    FixedBy,
    Fixes,
    CausedBy,
    Causes,

    // Custom
    Custom(String),
}

/// The in-memory knowledge graph
#[derive(Debug, Default)]
pub struct KnowledgeGraph {
    nodes: HashMap<String, KnowledgeNode>,
    edges: Vec<KnowledgeEdge>,
    node_index_by_type: HashMap<NodeType, HashSet<String>>,
    node_index_by_name: HashMap<String, HashSet<String>>,
}

impl KnowledgeGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a node to the graph, returning `(id, inserted)` where `inserted`
    /// is `true` for a newly added ID and `false` when an existing node with
    /// the same ID was replaced.
    pub fn add_node_with_status(&mut self, node: KnowledgeNode) -> (String, bool) {
        let id = node.id.clone();

        if let Some(previous) = self.nodes.remove(&id) {
            if let Some(ids) = self.node_index_by_type.get_mut(&previous.node_type) {
                ids.remove(&id);
            }
            if let Some(ids) = self
                .node_index_by_name
                .get_mut(&previous.name.to_lowercase())
            {
                ids.remove(&id);
            }
            self.node_index_by_type
                .entry(node.node_type.clone())
                .or_default()
                .insert(id.clone());
            self.node_index_by_name
                .entry(node.name.to_lowercase())
                .or_default()
                .insert(id.clone());
            self.nodes.insert(id.clone(), node);
            return (id, false);
        }

        // Update indexes
        self.node_index_by_type
            .entry(node.node_type.clone())
            .or_default()
            .insert(id.clone());

        self.node_index_by_name
            .entry(node.name.to_lowercase())
            .or_default()
            .insert(id.clone());

        self.nodes.insert(id.clone(), node);
        (id, true)
    }

    /// Add a node to the graph
    pub fn add_node(&mut self, node: KnowledgeNode) -> String {
        self.add_node_with_status(node).0
    }

    /// Add an edge to the graph
    pub fn add_edge(&mut self, edge: KnowledgeEdge) {
        self.edges.push(edge);
    }

    /// Get a node by ID
    pub fn get_node(&self, id: &str) -> Option<&KnowledgeNode> {
        self.nodes.get(id)
    }

    /// Find nodes by type
    pub fn find_by_type(&self, node_type: &NodeType) -> Vec<&KnowledgeNode> {
        self.node_index_by_type
            .get(node_type)
            .map(|ids| ids.iter().filter_map(|id| self.nodes.get(id)).collect())
            .unwrap_or_default()
    }

    /// Find nodes by name (case-insensitive partial match)
    pub fn find_by_name(&self, name: &str) -> Vec<&KnowledgeNode> {
        let name_lower = name.to_lowercase();
        self.nodes
            .values()
            .filter(|node| node.name.to_lowercase().contains(&name_lower))
            .collect()
    }

    /// Find edges from a node
    pub fn edges_from(&self, node_id: &str) -> Vec<&KnowledgeEdge> {
        self.edges.iter().filter(|e| e.from_id == node_id).collect()
    }

    /// Find edges to a node
    pub fn edges_to(&self, node_id: &str) -> Vec<&KnowledgeEdge> {
        self.edges.iter().filter(|e| e.to_id == node_id).collect()
    }

    /// Get all nodes
    pub fn all_nodes(&self) -> Vec<&KnowledgeNode> {
        self.nodes.values().collect()
    }

    /// Get statistics
    pub fn stats(&self) -> GraphStats {
        let mut type_counts: HashMap<String, usize> = HashMap::new();
        for node in self.nodes.values() {
            *type_counts
                .entry(format!("{:?}", node.node_type))
                .or_default() += 1;
        }

        GraphStats {
            total_nodes: self.nodes.len(),
            total_edges: self.edges.len(),
            nodes_by_type: type_counts,
        }
    }

    /// Clear the graph
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.edges.clear();
        self.node_index_by_type.clear();
        self.node_index_by_name.clear();
    }

    /// Remove a node and its edges
    pub fn remove_node(&mut self, id: &str) -> Option<KnowledgeNode> {
        if let Some(node) = self.nodes.remove(id) {
            // Remove from indexes
            if let Some(ids) = self.node_index_by_type.get_mut(&node.node_type) {
                ids.remove(id);
            }
            if let Some(ids) = self.node_index_by_name.get_mut(&node.name.to_lowercase()) {
                ids.remove(id);
            }

            // Remove edges
            self.edges.retain(|e| e.from_id != id && e.to_id != id);

            Some(node)
        } else {
            None
        }
    }
}

#[derive(Debug, Serialize)]
pub struct GraphStats {
    pub total_nodes: usize,
    pub total_edges: usize,
    pub nodes_by_type: HashMap<String, usize>,
}

// Global knowledge graph instance
static KNOWLEDGE_GRAPH: LazyLock<RwLock<KnowledgeGraph>> =
    LazyLock::new(|| RwLock::new(KnowledgeGraph::new()));

// ============================================================================
// Knowledge Add Tool
// ============================================================================

/// Add a node to the knowledge graph
pub struct KnowledgeAdd;

#[async_trait]
impl Tool for KnowledgeAdd {
    fn name(&self) -> &str {
        "knowledge_add"
    }

    fn description(&self) -> &str {
        "Add a node (entity, fact, concept) to the knowledge graph"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Name of the entity"
                },
                "node_type": {
                    "type": "string",
                    "enum": ["function", "struct", "enum", "trait", "module", "file", "crate", "test", "concept", "fact", "todo", "bug", "feature"],
                    "description": "Type of node"
                },
                "description": {
                    "type": "string",
                    "description": "Description of the entity"
                },
                "properties": {
                    "type": "object",
                    "description": "Additional properties (key-value pairs)"
                },
                "file_path": {
                    "type": "string",
                    "description": "Source file path (for code entities)"
                },
                "line_number": {
                    "type": "integer",
                    "description": "Line number in source file"
                }
            },
            "required": ["name", "node_type"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let name = args
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("name is required"))?;

        let node_type_str = args
            .get("node_type")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("node_type is required"))?;

        let node_type = parse_node_type(node_type_str);

        let properties: HashMap<String, String> = args
            .get("properties")
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();

        let file_path = args
            .get("file_path")
            .and_then(|v| v.as_str())
            .map(String::from);
        let line_number = args
            .get("line_number")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32);

        let id = generate_node_id(name, &node_type, file_path.as_deref(), line_number);

        let node = KnowledgeNode {
            id: id.clone(),
            node_type: node_type.clone(),
            name: name.to_string(),
            description: args
                .get("description")
                .and_then(|v| v.as_str())
                .map(String::from),
            properties,
            file_path,
            line_number,
            created_at: chrono::Utc::now().to_rfc3339(),
        };

        let mut graph = KNOWLEDGE_GRAPH.write().await;
        let (_, inserted) = graph.add_node_with_status(node.clone());

        Ok(json!({
            "success": true,
            "id": id,
            "name": name,
            "node_type": format!("{:?}", node_type),
            "inserted": inserted,
            "replaced": !inserted,
            "message": if inserted {
                format!("Added {} '{}' to knowledge graph", node_type_str, name)
            } else {
                format!("Updated existing {} '{}' in knowledge graph", node_type_str, name)
            }
        }))
    }
}

// ============================================================================
// Knowledge Relate Tool
// ============================================================================

/// Create a relationship between nodes
pub struct KnowledgeRelate;

#[async_trait]
impl Tool for KnowledgeRelate {
    fn name(&self) -> &str {
        "knowledge_relate"
    }

    fn description(&self) -> &str {
        "Create a relationship between two nodes in the knowledge graph"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "from": {
                    "type": "string",
                    "description": "ID or name of the source node"
                },
                "to": {
                    "type": "string",
                    "description": "ID or name of the target node"
                },
                "relation": {
                    "type": "string",
                    "enum": ["calls", "called_by", "uses", "used_by", "implements", "implemented_by",
                             "extends", "extended_by", "contains", "contained_in", "imports", "imported_by",
                             "depends_on", "dependency_of", "tests", "tested_by", "related_to", "similar_to",
                             "explains", "explained_by", "fixed_by", "fixes", "caused_by", "causes"],
                    "description": "Type of relationship"
                },
                "properties": {
                    "type": "object",
                    "description": "Additional properties for the relationship"
                }
            },
            "required": ["from", "to", "relation"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let from = args
            .get("from")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("from is required"))?;

        let to = args
            .get("to")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("to is required"))?;

        let relation_str = args
            .get("relation")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("relation is required"))?;

        let relation = parse_relation_type(relation_str);

        let properties: HashMap<String, String> = args
            .get("properties")
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();

        let mut graph = KNOWLEDGE_GRAPH.write().await;

        // Resolve node IDs (by ID or by name)
        let from_id = resolve_node_id(&graph, from)?;
        let to_id = resolve_node_id(&graph, to)?;

        let edge = KnowledgeEdge {
            from_id: from_id.clone(),
            to_id: to_id.clone(),
            relation: relation.clone(),
            properties,
            created_at: chrono::Utc::now().to_rfc3339(),
        };

        graph.add_edge(edge);

        Ok(json!({
            "success": true,
            "from_id": from_id,
            "to_id": to_id,
            "relation": format!("{:?}", relation),
            "message": format!("Created relationship: {} --[{}]--> {}", from, relation_str, to)
        }))
    }
}

// ============================================================================
// Knowledge Query Tool
// ============================================================================

/// Query the knowledge graph
pub struct KnowledgeQuery;

#[async_trait]
impl Tool for KnowledgeQuery {
    fn name(&self) -> &str {
        "knowledge_query"
    }

    fn description(&self) -> &str {
        "Query the knowledge graph for nodes and relationships"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "node_id": {
                    "type": "string",
                    "description": "Get a specific node by ID"
                },
                "name": {
                    "type": "string",
                    "description": "Search nodes by name (partial match)"
                },
                "node_type": {
                    "type": "string",
                    "description": "Filter by node type"
                },
                "include_edges": {
                    "type": "boolean",
                    "description": "Include related edges (default: true)"
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum results to return (default: 50)"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let graph = KNOWLEDGE_GRAPH.read().await;

        let include_edges = args
            .get("include_edges")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;

        // Query by ID
        if let Some(node_id) = args.get("node_id").and_then(|v| v.as_str()) {
            if let Some(node) = graph.get_node(node_id) {
                let edges_from: Vec<_> = if include_edges {
                    graph
                        .edges_from(node_id)
                        .into_iter()
                        .map(|e| {
                            json!({
                                "to": e.to_id,
                                "relation": format!("{:?}", e.relation)
                            })
                        })
                        .collect()
                } else {
                    vec![]
                };

                let edges_to: Vec<_> = if include_edges {
                    graph
                        .edges_to(node_id)
                        .into_iter()
                        .map(|e| {
                            json!({
                                "from": e.from_id,
                                "relation": format!("{:?}", e.relation)
                            })
                        })
                        .collect()
                } else {
                    vec![]
                };

                return Ok(json!({
                    "success": true,
                    "node": node,
                    "outgoing_edges": edges_from,
                    "incoming_edges": edges_to
                }));
            } else {
                anyhow::bail!("Node not found: {}", node_id);
            }
        }

        // Query by name
        let mut results: Vec<&KnowledgeNode> =
            if let Some(name) = args.get("name").and_then(|v| v.as_str()) {
                graph.find_by_name(name)
            } else {
                graph.all_nodes()
            };

        // Filter by type
        if let Some(type_str) = args.get("node_type").and_then(|v| v.as_str()) {
            let node_type = parse_node_type(type_str);
            results.retain(|n| n.node_type == node_type);
        }

        // Limit results while reporting honest pre-limit match counts
        let total_matches = results.len();
        results.truncate(limit);
        let truncated = total_matches > results.len();

        let nodes_json: Vec<Value> = results.iter().map(|n| json!(n)).collect();

        Ok(json!({
            "success": true,
            "nodes": nodes_json,
            "count": nodes_json.len(),
            "total_matches": total_matches,
            "truncated": truncated,
            "total_in_graph": graph.all_nodes().len()
        }))
    }
}

// ============================================================================
// Knowledge Stats Tool
// ============================================================================

/// Get statistics about the knowledge graph
pub struct KnowledgeStats;

#[async_trait]
impl Tool for KnowledgeStats {
    fn name(&self) -> &str {
        "knowledge_stats"
    }

    fn description(&self) -> &str {
        "Get statistics about the knowledge graph"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {}
        })
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        let graph = KNOWLEDGE_GRAPH.read().await;
        let stats = graph.stats();

        Ok(json!({
            "success": true,
            "total_nodes": stats.total_nodes,
            "total_edges": stats.total_edges,
            "nodes_by_type": stats.nodes_by_type
        }))
    }
}

// ============================================================================
// Knowledge Clear Tool
// ============================================================================

/// Clear the knowledge graph
pub struct KnowledgeClear;

#[async_trait]
impl Tool for KnowledgeClear {
    fn name(&self) -> &str {
        "knowledge_clear"
    }

    fn description(&self) -> &str {
        "Clear all nodes and edges from the knowledge graph"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "confirm": {
                    "type": "boolean",
                    "description": "Must be true to confirm clearing"
                }
            },
            "required": ["confirm"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let confirm = args
            .get("confirm")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if !confirm {
            anyhow::bail!("Must set confirm: true to clear the knowledge graph");
        }

        let mut graph = KNOWLEDGE_GRAPH.write().await;
        let old_stats = graph.stats();
        graph.clear();

        Ok(json!({
            "success": true,
            "message": "Knowledge graph cleared",
            "cleared_nodes": old_stats.total_nodes,
            "cleared_edges": old_stats.total_edges
        }))
    }
}

// ============================================================================
// Knowledge Remove Tool
// ============================================================================

/// Remove a node from the knowledge graph
pub struct KnowledgeRemove;

#[async_trait]
impl Tool for KnowledgeRemove {
    fn name(&self) -> &str {
        "knowledge_remove"
    }

    fn description(&self) -> &str {
        "Remove a node and its edges from the knowledge graph"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "node_id": {
                    "type": "string",
                    "description": "ID of the node to remove"
                }
            },
            "required": ["node_id"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let node_id = args
            .get("node_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("node_id is required"))?;

        let mut graph = KNOWLEDGE_GRAPH.write().await;

        let removed = graph
            .remove_node(node_id)
            .ok_or_else(|| anyhow::anyhow!("Node not found: {}", node_id))?;

        Ok(json!({
            "success": true,
            "removed": removed,
            "message": format!("Removed node: {}", node_id)
        }))
    }
}

// ============================================================================
// Knowledge Export Tool
// ============================================================================

/// Export the knowledge graph to JSON
#[derive(Default)]
pub struct KnowledgeExport {
    /// Per-instance safety config for path-policy enforcement; falls back to
    /// the process-global config when `None`.
    pub safety_config: Option<SafetyConfig>,
}

impl KnowledgeExport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

#[async_trait]
impl Tool for KnowledgeExport {
    fn name(&self) -> &str {
        "knowledge_export"
    }

    fn description(&self) -> &str {
        "Export the knowledge graph to a JSON file"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "output_path": {
                    "type": "string",
                    "description": "Path to save the JSON file"
                }
            },
            "required": ["output_path"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let output_path = args
            .get("output_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("output_path is required"))?;

        if output_path.contains("..") || output_path.starts_with('/') {
            anyhow::bail!(
                "Invalid output_path: must be a relative path without traversal components"
            );
        }

        // Enforce the workspace path policy on the anchored write target so the
        // export cannot land outside the workspace (or in a denied location)
        // or follow a symlink at the destination.
        let anchored_path = crate::tools::workspace_root::anchor(output_path);
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path(&anchored_path, &safety)?;

        let graph = KNOWLEDGE_GRAPH.read().await;

        let export_data = json!({
            "nodes": graph.all_nodes(),
            "edges": graph.edges.iter().collect::<Vec<_>>(),
            "exported_at": chrono::Utc::now().to_rfc3339()
        });

        let json_str = serde_json::to_string_pretty(&export_data)?;
        crate::tools::file::write_atomic_checked(
            std::path::Path::new(&anchored_path),
            &json_str,
            &safety,
        )
        .await
        .context("Failed to write export file")?;

        Ok(json!({
            "success": true,
            "output_path": output_path,
            "nodes_exported": graph.all_nodes().len(),
            "edges_exported": graph.edges.len()
        }))
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

#[cfg(test)]
fn generate_id(name: &str, node_type: &NodeType) -> String {
    generate_node_id(name, node_type, None, None)
}

fn generate_node_id(
    name: &str,
    node_type: &NodeType,
    file_path: Option<&str>,
    line_number: Option<u32>,
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    match (file_path, line_number) {
        (Some(path), Some(line)) => {
            hasher.update(format!("{:?}:{}:{}:{}", node_type, name, path, line));
        }
        (Some(path), None) => {
            hasher.update(format!("{:?}:{}:{}", node_type, name, path));
        }
        (None, Some(line)) => {
            hasher.update(format!("{:?}:{}::{}", node_type, name, line));
        }
        (None, None) => {
            hasher.update(format!("{:?}:{}", node_type, name));
        }
    }
    let hash = hasher.finalize();
    format!("{:x}", hash)[..12].to_string()
}

fn parse_node_type(s: &str) -> NodeType {
    match s.to_lowercase().as_str() {
        "function" => NodeType::Function,
        "struct" => NodeType::Struct,
        "enum" => NodeType::Enum,
        "trait" => NodeType::Trait,
        "module" => NodeType::Module,
        "file" => NodeType::File,
        "crate" => NodeType::Crate,
        "test" => NodeType::Test,
        "concept" => NodeType::Concept,
        "fact" => NodeType::Fact,
        "todo" => NodeType::Todo,
        "bug" => NodeType::Bug,
        "feature" => NodeType::Feature,
        other => NodeType::Custom(other.to_string()),
    }
}

fn parse_relation_type(s: &str) -> RelationType {
    match s.to_lowercase().as_str() {
        "calls" => RelationType::Calls,
        "called_by" => RelationType::CalledBy,
        "uses" => RelationType::Uses,
        "used_by" => RelationType::UsedBy,
        "implements" => RelationType::Implements,
        "implemented_by" => RelationType::ImplementedBy,
        "extends" => RelationType::Extends,
        "extended_by" => RelationType::ExtendedBy,
        "contains" => RelationType::Contains,
        "contained_in" => RelationType::ContainedIn,
        "imports" => RelationType::Imports,
        "imported_by" => RelationType::ImportedBy,
        "depends_on" => RelationType::DependsOn,
        "dependency_of" => RelationType::DependencyOf,
        "tests" => RelationType::Tests,
        "tested_by" => RelationType::TestedBy,
        "related_to" => RelationType::RelatedTo,
        "similar_to" => RelationType::SimilarTo,
        "explains" => RelationType::Explains,
        "explained_by" => RelationType::ExplainedBy,
        "fixed_by" => RelationType::FixedBy,
        "fixes" => RelationType::Fixes,
        "caused_by" => RelationType::CausedBy,
        "causes" => RelationType::Causes,
        other => RelationType::Custom(other.to_string()),
    }
}

fn resolve_node_id(graph: &KnowledgeGraph, id_or_name: &str) -> Result<String> {
    // First try as ID
    if graph.get_node(id_or_name).is_some() {
        return Ok(id_or_name.to_string());
    }

    // Try to find by name
    let matches = graph.find_by_name(id_or_name);
    if matches.len() == 1 {
        return Ok(matches[0].id.clone());
    } else if matches.len() > 1 {
        return Err(anyhow::anyhow!(
            "Ambiguous name '{}': found {} matches. Use node ID instead.",
            id_or_name,
            matches.len()
        ));
    }

    Err(anyhow::anyhow!("Node not found: {}", id_or_name))
}

// ============================================================================
// Auto-Extract Entities Tool
// ============================================================================

/// Auto-extract entities from a Rust file using LSP
#[derive(Default)]
pub struct KnowledgeAutoExtract {
    /// Per-instance safety config for path-policy enforcement; falls back to
    /// the process-global config when `None`.
    pub safety_config: Option<SafetyConfig>,
}

impl KnowledgeAutoExtract {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

#[async_trait]
impl Tool for KnowledgeAutoExtract {
    fn name(&self) -> &str {
        "knowledge_auto_extract"
    }

    fn description(&self) -> &str {
        "Extract Rust item declarations (functions, structs, enums, unions, traits, modules, impls, constants, statics, type aliases, and macro_rules!) from a Rust source file into the knowledge graph via a lexical line scan (partial: macro-generated items, procedural macros, and multi-line split headers are not resolved by AST/LSP)."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "file_path": {
                    "type": "string",
                    "description": "Path to the Rust source file to extract entities from"
                },
                "add_relations": {
                    "type": "boolean",
                    "description": "Whether to add inferred relationships between entities (default: true)",
                    "default": true
                },
                "dry_run": {
                    "type": "boolean",
                    "description": "If true, return what would be added without actually adding to the graph",
                    "default": false
                }
            },
            "required": ["file_path"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["file_path"]);
        let file_path = args
            .get("file_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("file_path is required"))?;

        // Enforce the workspace path policy before reading the file: the tool
        // reads and parses `file_path`, so it must pass the same checks as
        // `file_read`.
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path(file_path, &safety)?;

        let add_relations = args
            .get("add_relations")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        let dry_run = args
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        // Extract Rust item declarations via masked lexical line scan.
        let lsp_symbols = match lexical_scan_rust_symbols(file_path, &safety).await {
            Ok(symbols) => symbols,
            Err(e) => {
                return Err(anyhow::anyhow!(
                    "Failed to scan document symbols from '{}': {}",
                    file_path,
                    e
                ));
            }
        };

        let mut added_nodes = Vec::new();
        let mut extracted_ids: Vec<String> = Vec::with_capacity(lsp_symbols.len());
        let mut inserted_count = 0usize;
        let mut replaced_count = 0usize;
        let mut relations_added = 0usize;

        if dry_run {
            let graph = KNOWLEDGE_GRAPH.read().await;
            for symbol in &lsp_symbols {
                let node_type = parse_symbol_kind(&symbol.kind);
                let node_id = generate_node_id(
                    &symbol.name,
                    &node_type,
                    Some(file_path),
                    Some(symbol.line_number),
                );
                if graph.get_node(&node_id).is_some() {
                    replaced_count += 1;
                } else {
                    inserted_count += 1;
                }
                let node = KnowledgeNode {
                    id: node_id.clone(),
                    node_type: node_type.clone(),
                    name: symbol.name.clone(),
                    description: symbol
                        .documentation
                        .clone()
                        .or_else(|| Some(format!("{} at line {}", node_type, symbol.line_number))),
                    properties: HashMap::new(),
                    file_path: Some(file_path.to_string()),
                    line_number: Some(symbol.line_number),
                    created_at: chrono::Utc::now().to_rfc3339(),
                };
                added_nodes.push(node);
                extracted_ids.push(node_id);
            }
        } else {
            let mut graph = KNOWLEDGE_GRAPH.write().await;
            for symbol in &lsp_symbols {
                let node_type = parse_symbol_kind(&symbol.kind);
                let node_id = generate_node_id(
                    &symbol.name,
                    &node_type,
                    Some(file_path),
                    Some(symbol.line_number),
                );

                let node = KnowledgeNode {
                    id: node_id.clone(),
                    node_type: node_type.clone(),
                    name: symbol.name.clone(),
                    description: symbol
                        .documentation
                        .clone()
                        .or_else(|| Some(format!("{} at line {}", node_type, symbol.line_number))),
                    properties: HashMap::new(),
                    file_path: Some(file_path.to_string()),
                    line_number: Some(symbol.line_number),
                    created_at: chrono::Utc::now().to_rfc3339(),
                };

                let (_, was_inserted) = graph.add_node_with_status(node.clone());
                if was_inserted {
                    inserted_count += 1;
                } else {
                    replaced_count += 1;
                }
                added_nodes.push(node);
                extracted_ids.push(node_id);
            }

            if add_relations {
                // Track enclosing scopes by indentation stack `(indent, node_id)` so
                // every nested method/item attaches `Contains` to its enclosing block
                // rather than its immediately preceding sibling.
                let mut scope_stack: Vec<(usize, String)> = Vec::new();
                for (symbol, node_id) in lsp_symbols.iter().zip(extracted_ids.iter()) {
                    while let Some(&(top_indent, _)) = scope_stack.last() {
                        if top_indent >= symbol.indentation {
                            scope_stack.pop();
                        } else {
                            break;
                        }
                    }
                    if let Some((_, parent_id)) = scope_stack.last() {
                        let already_exists = graph.edges.iter().any(|e| {
                            e.from_id == *parent_id
                                && e.to_id == *node_id
                                && e.relation == RelationType::Contains
                        });
                        if !already_exists {
                            graph.add_edge(KnowledgeEdge {
                                from_id: parent_id.clone(),
                                to_id: node_id.clone(),
                                relation: RelationType::Contains,
                                properties: HashMap::new(),
                                created_at: chrono::Utc::now().to_rfc3339(),
                            });
                            relations_added += 1;
                        }
                    }
                    scope_stack.push((symbol.indentation, node_id.clone()));
                }
            }
        }

        let count = added_nodes.len();
        let success = count > 0;
        let message = if !success {
            format!("No symbols found or extracted from {}", file_path)
        } else if dry_run {
            format!(
                "Dry run: extracted {} entities from {} ({} would insert, {} would replace)",
                count, file_path, inserted_count, replaced_count
            )
        } else if replaced_count == 0 {
            format!("Indexed {} new entities from {}", inserted_count, file_path)
        } else {
            format!(
                "Processed {} entities from {} ({} inserted, {} replaced)",
                count, file_path, inserted_count, replaced_count
            )
        };

        Ok(json!({
            "success": success,
            "partial": true,
            "extraction_method": "lexical_line_scan",
            "uncovered_constructs": [
                "macro_generated_items",
                "proc_macro_invocations",
                "multiline_split_declarations",
                "reexports_use"
            ],
            "note": "Extracted via masked lexical line scan (not full AST/LSP); macro-generated items and split multi-line headers are not covered.",
            "file_path": file_path,
            "entities_extracted": count,
            "inserted": inserted_count,
            "replaced": replaced_count,
            "relations_added": relations_added,
            "dry_run": dry_run,
            "message": message,
            "entities": added_nodes
                .iter()
                .map(|n| json!({"id": n.id, "name": n.name, "type": format!("{:?}", n.node_type), "line": n.line_number}))
                .collect::<Vec<_>>()
        }))
    }
}

/// Parse LSP symbol kind to our node type
fn parse_symbol_kind(kind: &str) -> NodeType {
    match kind.to_lowercase().as_str() {
        "function" | "method" => NodeType::Function,
        "struct" | "class" => NodeType::Struct,
        "enum" => NodeType::Enum,
        "trait" | "interface" => NodeType::Trait,
        "module" | "namespace" => NodeType::Module,
        "file" => NodeType::File,
        "test" => NodeType::Test,
        "type" | "type_alias" => NodeType::Custom("type".into()),
        "constant" | "const" => NodeType::Custom("const".into()),
        "static" => NodeType::Custom("static".into()),
        "union" => NodeType::Custom("union".into()),
        "macro" | "macro_rules" => NodeType::Custom("macro".into()),
        _ => NodeType::Custom(kind.to_lowercase()),
    }
}

/// Extract leading `///` outer doc comments immediately above 0-based line `idx`
/// (skipping contiguous `#[...]` attribute lines).
fn extract_preceding_doc_comment(raw_lines: &[&str], idx: usize) -> Option<String> {
    let mut doc_lines = Vec::new();
    let mut cursor = idx;
    while cursor > 0 {
        cursor -= 1;
        let trimmed = raw_lines[cursor].trim();
        if let Some(rest) = trimmed.strip_prefix("///") {
            if !rest.starts_with('/') {
                doc_lines.push(rest.trim().to_string());
                continue;
            }
        }
        if trimmed.starts_with("#[") {
            continue;
        }
        break;
    }
    if doc_lines.is_empty() {
        None
    } else {
        doc_lines.reverse();
        Some(doc_lines.join("\n"))
    }
}

/// Lexical line-scanner for Rust item declarations in `file_path`.
async fn lexical_scan_rust_symbols(file_path: &str, safety: &SafetyConfig) -> Result<Vec<LSymbol>> {
    // Read via the descriptor-checked file helper so symlinks/FIFOs cannot be
    // swapped in after path validation.
    let (content, _) = crate::tools::file::read_file_checked(
        file_path,
        safety,
        Some(crate::tools::file::MAX_SOURCE_READ_SIZE),
    )
    .await
    .context(format!("Cannot read file: {}", file_path))?;

    let mut symbols = Vec::new();
    let raw_lines: Vec<&str> = content.lines().collect();
    let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
        &content,
        crate::tools::introspect::parser::Language::Rust,
    );

    const ITEM_PREFIXES: &[(&str, &str)] = &[
        ("pub fn", "function"),
        ("fn", "function"),
        ("pub struct", "struct"),
        ("struct", "struct"),
        ("pub enum", "enum"),
        ("enum", "enum"),
        ("pub union", "union"),
        ("union", "union"),
        ("pub trait", "trait"),
        ("trait", "trait"),
        ("pub mod", "module"),
        ("mod", "module"),
        ("impl", "impl"),
        ("pub const", "const"),
        ("const", "const"),
        ("pub static", "static"),
        ("static", "static"),
        ("pub type", "type"),
        ("type", "type"),
        ("pub macro_rules!", "macro"),
        ("macro_rules!", "macro"),
    ];

    for (idx, line) in masked.lines().enumerate() {
        let line_num = (idx + 1) as u32;
        let trimmed = line.trim();

        // Skip comments and empty lines
        if trimmed.starts_with("//") || trimmed.is_empty() {
            continue;
        }

        for &(prefix, kind) in ITEM_PREFIXES {
            if let Some(name) = extract_symbol_name(line, prefix) {
                symbols.push(LSymbol {
                    name,
                    kind: kind.to_string(),
                    line_number: line_num,
                    indentation: line.len() - line.trim_start().len(),
                    documentation: extract_preceding_doc_comment(&raw_lines, idx),
                });
                break;
            }
        }
    }

    Ok(symbols)
}

/// Extract symbol name from a Rust item definition line.
///
/// Only matches leading item declarations (with optional `pub(...)`/`pub`
/// visibility and `default`/`async`/`const`/`unsafe`/`extern` qualifiers) so
/// substrings inside identifiers (`let defn_count = 1;`) or string literals
/// (`"fn fake()"`) are never misidentified as definitions.
fn extract_symbol_name(line: &str, prefix: &str) -> Option<String> {
    let mut rest = line.trim_start();
    if rest.is_empty()
        || rest.starts_with("//")
        || rest.starts_with("/*")
        || rest.starts_with('*')
        || rest.starts_with('#')
    {
        return None;
    }

    let (expect_pub, keyword) = match prefix.strip_prefix("pub ") {
        Some(kw) => (true, kw.trim()),
        None => (false, prefix.trim()),
    };

    if expect_pub {
        let after_pub = rest.strip_prefix("pub")?;
        if let Some(in_parens) = after_pub.strip_prefix('(') {
            let close = in_parens.find(')')?;
            rest = in_parens[close + 1..].trim_start();
        } else if after_pub.starts_with(char::is_whitespace) {
            rest = after_pub.trim_start();
        } else {
            return None;
        }
    } else if rest.starts_with("pub ") || rest.starts_with("pub(") {
        return None;
    }

    if matches!(keyword, "fn" | "trait" | "impl") {
        loop {
            let mut stripped_qualifier = false;
            for qualifier in ["default", "async", "const", "unsafe", "safe"] {
                if let Some(after_q) = rest.strip_prefix(qualifier) {
                    if after_q.starts_with(char::is_whitespace) {
                        rest = after_q.trim_start();
                        stripped_qualifier = true;
                        break;
                    }
                }
            }
            if !stripped_qualifier && keyword == "fn" {
                if let Some(after_ext) = rest.strip_prefix("extern") {
                    if after_ext.starts_with(char::is_whitespace) || after_ext.starts_with('"') {
                        let mut ext_rest = after_ext.trim_start();
                        if let Some(after_quote) = ext_rest.strip_prefix('"') {
                            let close = after_quote.find('"')?;
                            ext_rest = after_quote[close + 1..].trim_start();
                        } else if let Some(after_raw) = ext_rest.strip_prefix("r#\"") {
                            let close = after_raw.find("\"#")?;
                            ext_rest = after_raw[close + 2..].trim_start();
                        } else if let Some(after_raw) = ext_rest.strip_prefix("r\"") {
                            let close = after_raw.find('"')?;
                            ext_rest = after_raw[close + 1..].trim_start();
                        }
                        rest = ext_rest;
                        stripped_qualifier = true;
                    }
                }
            }
            if !stripped_qualifier {
                break;
            }
        }
    }

    let after_kw = rest.strip_prefix(keyword)?;
    if keyword == "impl" {
        if !after_kw.starts_with(char::is_whitespace) && !after_kw.starts_with('<') {
            return None;
        }
        let mut impl_rest = after_kw.trim_start();
        if impl_rest.starts_with('<') {
            let mut depth = 0usize;
            let mut end_idx = None;
            for (i, ch) in impl_rest.char_indices() {
                match ch {
                    '<' => depth += 1,
                    '>' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            end_idx = Some(i + ch.len_utf8());
                            break;
                        }
                    }
                    _ => {}
                }
            }
            impl_rest = impl_rest[end_idx?..].trim_start();
        }
        let before_brace = impl_rest.split('{').next().unwrap_or(impl_rest);
        let target_part = match before_brace.find(" for ") {
            Some(pos) => before_brace[pos + 5..].trim_start(),
            None => before_brace.trim_start(),
        };
        return take_rust_ident(target_part);
    }

    if keyword == "macro_rules!" {
        return take_rust_ident(after_kw.trim_start());
    }

    if !after_kw.starts_with(char::is_whitespace) {
        return None;
    }
    let mut ident_src = after_kw.trim_start();
    if keyword == "static" {
        if let Some(after_mut) = ident_src.strip_prefix("mut") {
            if after_mut.starts_with(char::is_whitespace) {
                ident_src = after_mut.trim_start();
            }
        }
    }
    let ident = take_rust_ident(ident_src)?;
    if keyword == "const" && ident == "fn" {
        return None;
    }
    Some(ident)
}

fn take_rust_ident(s: &str) -> Option<String> {
    let s = s.strip_prefix("r#").unwrap_or(s);
    let mut chars = s.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() && first != '_' {
        return None;
    }
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(s.len());
    let ident = &s[..end];
    (!ident.is_empty()).then(|| ident.to_string())
}

/// LSP symbol representation
#[derive(Debug, Clone)]
struct LSymbol {
    name: String,
    kind: String,
    line_number: u32,
    indentation: usize,
    documentation: Option<String>,
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
#[path = "../../tests/unit/tools/knowledge/knowledge_test.rs"]
mod tests;
