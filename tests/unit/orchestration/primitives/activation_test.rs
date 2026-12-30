use super::*;
use crate::evolve::{Edge, EdgeType};
use crate::orchestration::primitives::types::MAX_ARTIFACTS;

fn digest(byte: char) -> String {
    std::iter::repeat_n(byte, 64).collect()
}

fn assignment(key: &str, node: &str, path: &str, hash: char) -> PrimitiveAssignment {
    PrimitiveAssignment {
        key: key.to_string(),
        graph_node_id: Some(node.to_string()),
        path: path.to_string(),
        classification: "rust_source".to_string(),
        base_sha256: digest(hash),
        focus_symbol: None,
        reasons: vec!["test".to_string()],
        read_attestation: ReadAttestationSummary {
            attestation_id: format!("read-{key}"),
            exact_snapshot_read: true,
            write: false,
            execute: false,
            network: false,
        },
    }
}

fn plan(assignments: Vec<PrimitiveAssignment>) -> ActivationPlan {
    ActivationPlan {
        run_id: "run-test".to_string(),
        task_sha256: digest('1'),
        selection_mode: "test".to_string(),
        max_rounds: 3,
        graph: GraphStatus::Missing,
        binding: RepositoryBinding {
            repository_id: digest('2'),
            head_tree: None,
            graph_sha256: None,
            activation_census_sha256: digest('3'),
            activation_census_complete: true,
            activation_ranking_complete: true,
            working_set_sha256: working_set_digest(&assignments),
            plan_sha256: digest('4'),
        },
        assignments,
        allowed_routes: BTreeSet::new(),
        warnings: Vec::new(),
    }
}

#[cfg(unix)]
fn permissive_safety() -> SafetyConfig {
    SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    }
}

#[cfg(unix)]
fn write_graph(root: &Path, graph: &Graph) {
    std::fs::create_dir_all(root.join(".selfware")).unwrap();
    std::fs::write(
        root.join(".selfware/evolve-graph.yaml"),
        serde_yaml::to_string(graph).unwrap(),
    )
    .unwrap();
}

#[test]
fn routes_are_derived_from_the_active_set_instead_of_graph_edges() {
    let graph = Graph {
        nodes: vec![
            Node::code("file-a", "src/a.rs"),
            Node::code("file-b", "src/b.rs"),
            Node::symbol(
                "file-a::stable_interface",
                "file-a",
                "function",
                "src/a.rs",
                (5, 9),
                12,
            ),
        ],
        edges: vec![Edge {
            from: "file-a::stable_interface".to_string(),
            to: "file-b".to_string(),
            edge_type: EdgeType::DependsOn,
        }],
    };
    let index = GraphIndex::from_graph(Arc::new(graph), &digest('f'));
    assert_eq!(
        owning_file_node(&index, "file-a::stable_interface").map(|node| node.id.as_str()),
        Some("file-a")
    );

    let assignments = vec![
        assignment("artifact-001", "file-a", "src/a.rs", 'a'),
        assignment("artifact-002", "file-b", "src/b.rs", 'b'),
    ];
    let routes = trusted_routes_for_assignments(&assignments, 3);
    assert_eq!(
        routes,
        BTreeSet::from([
            AllowedRoute {
                from: "artifact-001".to_string(),
                to: "artifact-002".to_string(),
            },
            AllowedRoute {
                from: "artifact-002".to_string(),
                to: "artifact-001".to_string(),
            },
        ])
    );
    assert!(trusted_routes_for_assignments(&assignments, 1).is_empty());

    let graph_without_edges = GraphIndex::from_graph(
        Arc::new(Graph {
            nodes: index.graph.nodes.clone(),
            edges: Vec::new(),
        }),
        &digest('e'),
    );
    assert!(graph_without_edges.graph.edges.is_empty());
    assert_eq!(
        trusted_routes_for_assignments(&assignments, 3),
        routes,
        "advisory edges must not grant or remove communication authority"
    );
}

#[test]
fn oversized_localizer_focus_symbol_is_dropped_before_plan_construction() {
    let localized = vec![crate::tools::localize_issue::Candidate {
        file: "src/lib.rs".to_string(),
        function: "x".repeat(super::super::types::MAX_FOCUS_SYMBOL_BYTES + 1),
        score: 1.0,
        reason: "test".to_string(),
    }];
    let eligible = BTreeSet::from(["src/lib.rs".to_string()]);

    let ordered = candidate_order(
        "inspect x",
        Path::new("/repo"),
        &localized,
        &eligible,
        None,
        1,
    );

    assert_eq!(ordered.len(), 1);
    assert_eq!(ordered[0].path, "src/lib.rs");
    assert!(ordered[0].focus_symbol.is_none());
}

#[test]
fn binding_digests_change_when_an_artifact_binding_changes() {
    let original = vec![assignment("artifact-001", "file-a", "src/a.rs", 'a')];
    let mut changed = original.clone();
    changed[0].base_sha256 = digest('b');

    assert_ne!(working_set_digest(&original), working_set_digest(&changed));
    let original_plan = plan(original);
    let changed_plan = plan(changed);
    assert_ne!(
        plan_digest(&original_plan).unwrap(),
        plan_digest(&changed_plan).unwrap()
    );

    let mut changed_census = original_plan.clone();
    changed_census.binding.activation_census_sha256 = digest('9');
    assert_ne!(
        plan_digest(&original_plan).unwrap(),
        plan_digest(&changed_census).unwrap()
    );

    let mut incomplete_census = original_plan.clone();
    incomplete_census.binding.activation_census_complete = false;
    assert_ne!(
        plan_digest(&original_plan).unwrap(),
        plan_digest(&incomplete_census).unwrap()
    );

    let mut incomplete_ranking = original_plan.clone();
    incomplete_ranking.binding.activation_ranking_complete = false;
    assert_ne!(
        plan_digest(&original_plan).unwrap(),
        plan_digest(&incomplete_ranking).unwrap()
    );

    let mut changed_routes = plan(vec![
        assignment("artifact-001", "file-a", "src/a.rs", 'a'),
        assignment("artifact-002", "file-b", "src/b.rs", 'b'),
    ]);
    let without_routes = plan_digest(&changed_routes).unwrap();
    changed_routes.allowed_routes =
        trusted_routes_for_assignments(&changed_routes.assignments, changed_routes.max_rounds);
    assert_ne!(without_routes, plan_digest(&changed_routes).unwrap());
}

#[cfg(unix)]
#[tokio::test]
async fn graph_candidates_cannot_escape_the_independent_source_census() {
    let temp = tempfile::Builder::new()
        .prefix(".primitive-census-graph-")
        .tempdir_in(".")
        .unwrap();
    let outside_temp = tempfile::Builder::new()
        .prefix(".primitive-census-outside-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join(".aws")).unwrap();
    std::fs::create_dir_all(root.join(".ssh")).unwrap();
    std::fs::create_dir_all(root.join("secrets")).unwrap();
    std::fs::write(
        root.join("src/allowed.rs"),
        "pub fn activate_target() -> bool { true }\n",
    )
    .unwrap();
    std::fs::write(root.join(".env"), "API_KEY=do-not-read\n").unwrap();
    std::fs::write(root.join(".aws/credentials"), "aws_secret=do-not-read\n").unwrap();
    std::fs::write(root.join(".ssh/config"), "IdentityFile do-not-read\n").unwrap();
    std::fs::write(
        root.join("secrets/credential.rs"),
        "const SECRET: &str = \"do-not-read\";\n",
    )
    .unwrap();
    let outside = outside_temp.path().join("outside.rs");
    std::fs::write(&outside, "pub fn activate_target() {}\n").unwrap();

    let outside_relative = format!(
        "../{}/outside.rs",
        outside_temp.path().file_name().unwrap().to_string_lossy()
    );

    let malicious_paths = [
        ".env".to_string(),
        ".aws/credentials".to_string(),
        ".ssh/config".to_string(),
        "secrets/credential.rs".to_string(),
        "missing.rs".to_string(),
        outside_relative,
    ];
    let mut nodes = vec![Node::code("allowed", "src/allowed.rs")];
    let mut edges = Vec::new();
    for (position, path) in malicious_paths.iter().enumerate() {
        let id = format!("activate-malicious-{position}");
        nodes.push(Node::code(&id, path));
        edges.push(Edge {
            from: "allowed".to_string(),
            to: id,
            edge_type: EdgeType::DependsOn,
        });
    }
    write_graph(&root, &Graph { nodes, edges });

    let prepared = build_activation_plan(
        "inspect activate_target and its dependencies",
        &root,
        &permissive_safety(),
        2,
        MAX_ARTIFACTS,
    )
    .await
    .unwrap();

    assert!(matches!(prepared.plan.graph, GraphStatus::Loaded { .. }));
    assert_eq!(
        prepared.plan.selection_mode,
        "trusted_census_plus_frozen_graph"
    );
    assert_eq!(
        prepared
            .plan
            .assignments
            .iter()
            .map(|assignment| assignment.path.as_str())
            .collect::<Vec<_>>(),
        vec!["src/allowed.rs"]
    );
    assert_eq!(prepared.artifacts.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn private_graph_path_is_rejected_without_expanding_activation() {
    let temp = tempfile::Builder::new()
        .prefix(".primitive-private-graph-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(
        root.join("src/allowed.rs"),
        "pub fn private_graph_marker() {}\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".claude/private.rs"),
        "pub fn private_graph_marker() { expose_secret(); }\n",
    )
    .unwrap();
    write_graph(
        &root,
        &Graph {
            nodes: vec![
                Node::code("allowed", "src/allowed.rs"),
                Node::code("private", ".claude/private.rs"),
            ],
            edges: vec![Edge {
                from: "allowed".to_string(),
                to: "private".to_string(),
                edge_type: EdgeType::DependsOn,
            }],
        },
    );

    let prepared = build_activation_plan(
        "inspect private_graph_marker",
        &root,
        &permissive_safety(),
        2,
        MAX_ARTIFACTS,
    )
    .await
    .unwrap();

    assert!(matches!(
        prepared.plan.graph,
        GraphStatus::Rejected { ref reason, .. }
            if reason.contains("private coding-agent state")
    ));
    assert_eq!(
        prepared.plan.selection_mode,
        "trusted_census_graph_rejected"
    );
    assert_eq!(prepared.plan.assignments.len(), 1);
    assert_eq!(prepared.plan.assignments[0].path, "src/allowed.rs");
}

#[cfg(unix)]
#[tokio::test]
async fn missing_graph_is_reported_and_unselected_census_mutation_invalidates_binding() {
    let temp = tempfile::Builder::new()
        .prefix(".primitive-census-binding-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    std::fs::write(
        root.join("selected.rs"),
        "pub fn selected_marker() -> bool { true }\n",
    )
    .unwrap();
    std::fs::write(root.join("unselected.rs"), "pub fn unrelated() {}\n").unwrap();
    let safety = permissive_safety();

    let prepared = build_activation_plan("inspect selected_marker", &root, &safety, 2, 1)
        .await
        .unwrap();
    assert!(matches!(prepared.plan.graph, GraphStatus::Missing));
    assert_eq!(prepared.plan.selection_mode, "trusted_census_graph_missing");
    assert_eq!(prepared.plan.assignments[0].path, "selected.rs");
    assert!(binding_changes(&prepared, &safety).await.is_empty());

    std::fs::write(
        root.join("unselected.rs"),
        "pub fn unrelated_changed() {}\n",
    )
    .unwrap();
    assert_eq!(
        binding_changes(&prepared, &safety).await,
        vec!["activation census changed".to_string()]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn binding_check_detects_artifact_bytes_changed_after_activation() {
    let temp = tempfile::Builder::new()
        .prefix(".primitive-binding-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    let path = root.join("artifact.rs");
    std::fs::write(&path, "pub fn original() {}\n").unwrap();
    let safety = SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    };

    let owner = assignment("artifact-001", "file-a", "artifact.rs", 'a');
    let mut prepared_plan = plan(vec![PrimitiveAssignment {
        base_sha256: sha256(b"pub fn original() {}\n"),
        ..owner
    }]);
    prepared_plan.binding.head_tree = git_head_tree(&root);
    prepared_plan.binding.activation_census_sha256 = recomputed_localization_census(&root, &safety)
        .await
        .unwrap()
        .manifest_sha256;
    prepared_plan.binding.working_set_sha256 = working_set_digest(&prepared_plan.assignments);
    prepared_plan.binding.plan_sha256 = plan_digest(&prepared_plan).unwrap();
    let prepared = PreparedActivation {
        root,
        plan: prepared_plan,
        artifacts: BTreeMap::new(),
    };

    assert!(binding_changes(&prepared, &safety).await.is_empty());
    std::fs::write(&path, "pub fn changed() {}\n").unwrap();
    let changes = binding_changes(&prepared, &safety).await;
    assert!(changes.contains(&"activation census changed".to_string()));
    assert!(changes.contains(&"artifact.rs content changed".to_string()));
}

#[cfg(unix)]
#[cfg(unix)]
#[tokio::test]
async fn binding_check_rejects_artifact_replaced_by_symlink() {
    use std::os::unix::fs::symlink;

    let root_temp = tempfile::Builder::new()
        .prefix(".primitive-binding-root-")
        .tempdir_in(".")
        .unwrap();
    let outside_temp = tempfile::Builder::new()
        .prefix(".primitive-binding-outside-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(root_temp.path()).unwrap();
    let path = root.join("artifact.rs");
    std::fs::write(&path, "pub fn original() {}\n").unwrap();
    let safety = SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    };

    let owner = assignment("artifact-001", "file-a", "artifact.rs", 'a');
    let mut prepared_plan = plan(vec![PrimitiveAssignment {
        base_sha256: sha256(b"pub fn original() {}\n"),
        ..owner
    }]);
    prepared_plan.binding.head_tree = git_head_tree(&root);
    prepared_plan.binding.activation_census_sha256 = recomputed_localization_census(&root, &safety)
        .await
        .unwrap()
        .manifest_sha256;
    prepared_plan.binding.working_set_sha256 = working_set_digest(&prepared_plan.assignments);
    prepared_plan.binding.plan_sha256 = plan_digest(&prepared_plan).unwrap();
    let prepared = PreparedActivation {
        root: root.clone(),
        plan: prepared_plan,
        artifacts: BTreeMap::new(),
    };

    let outside = outside_temp.path().join("artifact.rs");
    std::fs::write(&outside, "pub fn original() {}\n").unwrap();
    std::fs::remove_file(&path).unwrap();
    symlink(&outside, &path).unwrap();

    let changes = binding_changes(&prepared, &safety).await;
    assert!(changes.contains(&"activation census changed".to_string()));
    assert!(changes
        .iter()
        .any(|change| change.starts_with("artifact.rs is no longer readable:")));
}

#[cfg(unix)]
#[cfg(unix)]
#[tokio::test]
async fn advisory_graph_symlink_is_rejected() {
    use std::os::unix::fs::symlink;

    let root_temp = tempfile::Builder::new()
        .prefix(".primitive-graph-root-")
        .tempdir_in(".")
        .unwrap();
    let outside_temp = tempfile::Builder::new()
        .prefix(".primitive-graph-outside-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(root_temp.path()).unwrap();
    std::fs::create_dir(root.join(".selfware")).unwrap();
    let outside_graph = outside_temp.path().join("evolve-graph.yaml");
    std::fs::write(&outside_graph, b"nodes: []\nedges: []\n").unwrap();
    symlink(&outside_graph, root.join(".selfware/evolve-graph.yaml")).unwrap();

    let graph = load_advisory_graph(
        &root,
        &SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..SafetyConfig::default()
        },
    )
    .await;

    assert!(matches!(graph.status, GraphStatus::Rejected { reason, .. }
        if reason.contains("graph read rejected")));
    assert!(graph.digest.is_none());
    assert!(graph.index.is_none());
}

#[test]
fn requested_private_state_root_is_rejected() {
    let temp = tempfile::Builder::new()
        .prefix(".primitive-private-root-")
        .tempdir_in(".")
        .unwrap();
    let root = temp.path().join(".selfware/project");
    std::fs::create_dir_all(&root).unwrap();

    let error = resolve_root(
        &root,
        &SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..SafetyConfig::default()
        },
    )
    .unwrap_err();

    assert!(error
        .to_string()
        .contains("requested root contains forbidden private-state component '.selfware'"));
}

#[cfg(unix)]
#[test]
fn canonical_private_state_root_is_rejected_through_parent_symlink() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::Builder::new()
        .prefix(".primitive-private-root-")
        .tempdir_in(".")
        .unwrap();
    let private_parent = temp.path().join(".claude");
    let private_root = private_parent.join("project");
    std::fs::create_dir_all(&private_root).unwrap();
    symlink(&private_parent, temp.path().join("alias")).unwrap();
    let requested = temp.path().join("alias/project");

    let error = resolve_root(
        &requested,
        &SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..SafetyConfig::default()
        },
    )
    .unwrap_err();

    let msg = format!("{error:#}");
    assert!(
        msg.contains("Path blocked by safety policy")
            || (msg.contains(".claude") && msg.contains("private")),
        "unexpected error: {msg}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn more_than_eight_artifacts_and_four_rounds_work_in_activation_plan() {
    let temp = tempfile::Builder::new()
        .prefix(".primitive-expanded-bounds-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    for idx in 1..=10 {
        std::fs::write(
            root.join(format!("src/mod_{idx:02}.rs")),
            format!("pub fn expanded_target() -> usize {{ {idx} }}\n"),
        )
        .unwrap();
    }

    let prepared = build_activation_plan(
        "inspect expanded_target across all modules",
        &root,
        &permissive_safety(),
        4,
        9,
    )
    .await
    .expect("rounds=4 and max_artifacts=9 must succeed");

    assert_eq!(prepared.plan.max_rounds, 4);
    assert_eq!(prepared.plan.assignments.len(), 9);
    assert_eq!(prepared.artifacts.len(), 9);
    assert!(prepared.plan.validate().is_ok());
}

#[test]
fn candidate_order_resolves_focus_symbol_from_graph_symbol_nodes() {
    let graph = Graph {
        nodes: vec![
            Node::code("file-a", "src/a.rs"),
            Node::code("file-b", "src/b.rs"),
            Node::code("file-c", "src/c.rs"),
            Node::symbol(
                "file-b::neighbor_handler",
                "file-b",
                "function",
                "src/b.rs",
                (42, 60),
                120,
            ),
            Node::symbol(
                "file-c::unrelated_fn",
                "file-c",
                "function",
                "src/c.rs",
                (5, 15),
                40,
            ),
            Node::symbol(
                "file-c::anomaly_dispatcher",
                "file-c",
                "function",
                "src/c.rs",
                (210, 240),
                120,
            ),
        ],
        edges: vec![Edge {
            from: "file-a".to_string(),
            to: "file-b::neighbor_handler".to_string(),
            edge_type: EdgeType::DependsOn,
        }],
    };
    let index = GraphIndex::from_graph(Arc::new(graph), &digest('g'));
    let localized = vec![crate::tools::localize_issue::Candidate {
        file: "src/a.rs".to_string(),
        function: "seed_fn".to_string(),
        score: 1.0,
        reason: "seed".to_string(),
    }];
    let eligible = BTreeSet::from([
        "src/a.rs".to_string(),
        "src/b.rs".to_string(),
        "src/c.rs".to_string(),
    ]);

    let ordered = candidate_order(
        "audit anomaly_dispatcher and file-c",
        Path::new("/repo"),
        &localized,
        &eligible,
        Some(&index),
        4,
    );

    let b_draft = ordered
        .iter()
        .find(|d| d.path == "src/b.rs")
        .expect("neighbor b.rs present");
    assert_eq!(b_draft.focus_symbol.as_deref(), Some("neighbor_handler"));

    let c_draft = ordered
        .iter()
        .find(|d| d.path == "src/c.rs")
        .expect("lexical c.rs present");
    assert_eq!(c_draft.focus_symbol.as_deref(), Some("anomaly_dispatcher"));
}

#[cfg(unix)]
#[tokio::test]
async fn graphless_activation_exceeds_ten_files_up_to_max_artifacts() {
    let temp = tempfile::Builder::new()
        .prefix(".primitive-graphless-15-")
        .tempdir_in(".")
        .unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    for idx in 0..15 {
        std::fs::write(
            root.join(format!("src/mod_{idx:02}.rs")),
            format!("pub fn shared_audit_symbol() -> usize {{ {idx} }}\n"),
        )
        .unwrap();
    }

    let prepared = build_activation_plan(
        "audit shared_audit_symbol across all modules",
        &root,
        &permissive_safety(),
        4,
        MAX_ARTIFACTS,
    )
    .await
    .expect("graphless activation should activate all 15 matching files");

    assert!(matches!(prepared.plan.graph, GraphStatus::Missing));
    assert_eq!(prepared.plan.assignments.len(), 15);
    assert_eq!(prepared.artifacts.len(), 15);
    assert!(prepared.plan.validate().is_ok());
}

#[test]
fn large_assignment_set_bounds_routes_and_validates_fast() {
    let small_assignments: Vec<PrimitiveAssignment> = (0..33)
        .map(|i| {
            assignment(
                &format!("artifact-{i:03}"),
                &format!("n-{i}"),
                &format!("src/m_{i:03}.rs"),
                'a',
            )
        })
        .collect();
    let small_routes = trusted_routes_for_assignments(&small_assignments, 4);
    assert_eq!(
        small_routes.len(),
        33 * 32,
        "N <= 33 must preserve 100% all-pairs routing"
    );

    let assignments: Vec<PrimitiveAssignment> = (0..MAX_ARTIFACTS)
        .map(|i| {
            assignment(
                &format!("artifact-{i:03}"),
                &format!("n-{i}"),
                &format!("src/mod_{i:03}.rs"),
                'b',
            )
        })
        .collect();
    let allowed_routes = trusted_routes_for_assignments(&assignments, 16);
    assert!(
        allowed_routes.len() <= MAX_ARTIFACTS * MAX_ROUTES_PER_ARTIFACT,
        "256-artifact route count {} exceeded bound {}",
        allowed_routes.len(),
        MAX_ARTIFACTS * MAX_ROUTES_PER_ARTIFACT
    );
    assert_eq!(
        allowed_routes.len(),
        MAX_ARTIFACTS * MAX_ROUTES_PER_ARTIFACT
    );

    let mut big_plan = plan(assignments);
    big_plan.max_rounds = 16;
    big_plan.allowed_routes = allowed_routes;
    big_plan.binding.plan_sha256 = plan_digest(&big_plan).unwrap();
    big_plan
        .validate()
        .expect("256-artifact plan with bounded routes must validate cleanly");
}

#[test]
fn bounded_localization_query_filters_stopwords_preserves_frequencies_and_flags_rewrites() {
    // 1. Stop words do not inflate unique-term count into a false rewrite.
    let within_cap = format!(
        "the and for {} parser_target parser_target",
        (0..1020)
            .map(|i| format!("ident_{i:04}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let (q1, rewritten1) = bounded_localization_query(&within_cap);
    assert!(!rewritten1);
    assert_eq!(q1, within_cap);

    // 2. Over-token-cap with unique <= 1024 preserves higher frequency for dominant terms and marks rewritten.
    let repeated = format!("{} rare_tail", "hot_symbol ".repeat(5_000));
    let (q2, rewritten2) = bounded_localization_query(&repeated);
    assert!(rewritten2);
    assert!(q2.contains("rare_tail"));
    let hot_count = q2.split_whitespace().filter(|&t| t == "hot_symbol").count();
    assert!(
        hot_count > 1_000,
        "expected hot_symbol frequency preserved (>1000), got {hot_count}"
    );

    // 3. Over-unique-term cap (> 1024 unique non-stopwords) marks rewritten.
    let too_many_unique = (0..1200)
        .map(|i| format!("unique_term_{i:04}"))
        .collect::<Vec<_>>()
        .join(" ");
    let (_q3, rewritten3) = bounded_localization_query(&too_many_unique);
    assert!(rewritten3);
}

#[test]
fn push_warning_overflow_tracks_omitted_count_and_preserves_summary() {
    let mut warnings = Vec::new();
    let mut omitted = 0usize;

    for idx in 1..=20 {
        push_warning(&mut warnings, &mut omitted, format!("warning-{idx}"));
    }
    assert_eq!(warnings.len(), 20);
    assert_eq!(omitted, 0);
    assert_eq!(warnings.last().unwrap(), "warning-20");

    push_warning(&mut warnings, &mut omitted, "warning-21".to_string());
    assert_eq!(warnings.len(), 20);
    assert_eq!(omitted, 2);
    assert_eq!(
        warnings.last().unwrap(),
        "... and 2 additional activation warnings omitted"
    );

    push_warning(&mut warnings, &mut omitted, "warning-22".to_string());
    assert_eq!(warnings.len(), 20);
    assert_eq!(omitted, 3);
    assert_eq!(
        warnings.last().unwrap(),
        "... and 3 additional activation warnings omitted"
    );
}
