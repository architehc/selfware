//! Multi-Agent System Tests

use std::time::Duration;

use tokio::sync::mpsc;

use crate::config::Config;
use crate::orchestration::multiagent::{
    AgentInstance, AgentResult, AgentStatus, MultiAgentChat, MultiAgentConfig, MultiAgentEvent,
    MultiAgentFailurePolicy, MAX_CONCURRENT_AGENTS,
};
use crate::swarm::AgentRole;

// ============================================================================
// Configuration Tests
// ============================================================================

#[test]
fn test_multiagent_config_default() {
    let config = MultiAgentConfig::default();
    assert_eq!(config.max_concurrency, 4);
    assert_eq!(config.roles.len(), 4);
}

#[test]
fn test_multiagent_config_with_concurrency() {
    let config = MultiAgentConfig::default().with_concurrency(16);
    assert_eq!(config.max_concurrency, 16);

    // Should cap at MAX_CONCURRENT_AGENTS
    let config = MultiAgentConfig::default().with_concurrency(100);
    assert_eq!(config.max_concurrency, MAX_CONCURRENT_AGENTS);
}

#[test]
fn test_multiagent_config_with_roles() {
    let roles = vec![AgentRole::Coder, AgentRole::Tester];
    let config = MultiAgentConfig::default().with_roles(roles.clone());
    assert_eq!(config.roles.len(), 2);
    assert!(config.roles.contains(&AgentRole::Coder));
    assert!(config.roles.contains(&AgentRole::Tester));
}

#[test]
fn test_failure_policy_default_is_fail_fast() {
    let policy = MultiAgentFailurePolicy::default();
    assert_eq!(policy, MultiAgentFailurePolicy::FailFast);
}

#[test]
fn test_failure_policy_variants_not_equal() {
    assert_ne!(
        MultiAgentFailurePolicy::BestEffort,
        MultiAgentFailurePolicy::FailFast
    );
}

#[test]
fn test_failure_policy_debug() {
    let best_effort = format!("{:?}", MultiAgentFailurePolicy::BestEffort);
    let fail_fast = format!("{:?}", MultiAgentFailurePolicy::FailFast);
    assert_eq!(best_effort, "BestEffort");
    assert_eq!(fail_fast, "FailFast");
}

#[test]
fn test_config_default_failure_policy() {
    let config = MultiAgentConfig::default();
    // The config default explicitly sets BestEffort (distinct from the enum default of FailFast)
    assert_eq!(config.failure_policy, MultiAgentFailurePolicy::BestEffort);
}

#[test]
fn test_config_default_roles_are_architect_coder_tester_reviewer() {
    let config = MultiAgentConfig::default();
    assert_eq!(config.roles.len(), 4);
    assert_eq!(config.roles[0], AgentRole::Architect);
    assert_eq!(config.roles[1], AgentRole::Coder);
    assert_eq!(config.roles[2], AgentRole::Tester);
    assert_eq!(config.roles[3], AgentRole::Reviewer);
}

#[test]
fn test_with_concurrency_clamps_zero_to_one() {
    let config = MultiAgentConfig::default().with_concurrency(0);
    assert_eq!(config.max_concurrency, 1);
}

#[test]
fn test_with_concurrency_clamps_large_to_max() {
    let config = MultiAgentConfig::default().with_concurrency(1000);
    assert_eq!(config.max_concurrency, MAX_CONCURRENT_AGENTS);
}

// ============================================================================
// Agent Instance Tests
// ============================================================================

#[test]
fn test_agent_instance() {
    let agent = AgentInstance {
        id: 0,
        role: AgentRole::Coder,
        name: "Test Agent".to_string(),
        messages: vec![],
        status: AgentStatus::Idle,
        last_heartbeat: std::time::Instant::now(),
    };
    assert_eq!(agent.status, AgentStatus::Idle);
}

#[test]
fn test_agent_status_variants() {
    assert_eq!(AgentStatus::Idle, AgentStatus::Idle);
    assert_eq!(AgentStatus::Working, AgentStatus::Working);
    assert_eq!(AgentStatus::Completed, AgentStatus::Completed);
    assert_eq!(AgentStatus::Failed, AgentStatus::Failed);
    assert_ne!(AgentStatus::Idle, AgentStatus::Working);
}

#[test]
fn test_agent_status_debug() {
    let status = AgentStatus::Idle;
    let debug_str = format!("{:?}", status);
    assert_eq!(debug_str, "Idle");
}

// ============================================================================
// Agent Result Tests
// ============================================================================

#[test]
fn test_agent_result() {
    let result = AgentResult {
        agent_id: 0,
        agent_name: "Test".to_string(),
        role: AgentRole::Coder,
        content: "Hello".to_string(),
        usage: None,
        duration: Duration::from_secs(1),
        success: true,
        error: None,
    };
    assert!(result.success);
}

#[test]
fn test_aggregate_results() {
    let results = vec![
        AgentResult {
            agent_id: 0,
            agent_name: "Agent-0".to_string(),
            role: AgentRole::Coder,
            content: "Code here".to_string(),
            usage: None,
            duration: Duration::from_secs(1),
            success: true,
            error: None,
        },
        AgentResult {
            agent_id: 1,
            agent_name: "Agent-1".to_string(),
            role: AgentRole::Tester,
            content: "Tests here".to_string(),
            usage: None,
            duration: Duration::from_secs(2),
            success: true,
            error: None,
        },
    ];

    let summary = MultiAgentChat::aggregate_results(&results);
    assert!(summary.contains("Agent-0"));
    assert!(summary.contains("Agent-1"));
    assert!(summary.contains("Code here"));
    assert!(summary.contains("Tests here"));
}

#[test]
fn test_aggregate_results_with_failures() {
    let results = vec![
        AgentResult {
            agent_id: 0,
            agent_name: "Success".to_string(),
            role: AgentRole::Coder,
            content: "Good output".to_string(),
            usage: None,
            duration: Duration::from_secs(1),
            success: true,
            error: None,
        },
        AgentResult {
            agent_id: 1,
            agent_name: "Failure".to_string(),
            role: AgentRole::Tester,
            content: "".to_string(),
            usage: None,
            duration: Duration::from_secs(2),
            success: false,
            error: Some("Error occurred".to_string()),
        },
    ];

    let summary = MultiAgentChat::aggregate_results(&results);
    assert!(summary.contains("Success"));
    assert!(summary.contains("Good output"));
    assert!(summary.contains("Failure"));
    assert!(summary.contains("FAILED"));
    assert!(summary.contains("Error occurred"));
}

#[test]
fn test_aggregate_results_empty() {
    let results: Vec<AgentResult> = vec![];
    let summary = MultiAgentChat::aggregate_results(&results);
    assert!(summary.contains("Summary"));
    assert!(!summary.contains("###")); // No agent sections
}

// ============================================================================
// Event Tests
// ============================================================================

#[test]
fn test_multiagent_event_started() {
    let event = MultiAgentEvent::AgentStarted {
        agent_id: 0,
        name: "Test".to_string(),
        task: "Do something".to_string(),
    };
    if let MultiAgentEvent::AgentStarted {
        agent_id,
        name,
        task,
    } = event
    {
        assert_eq!(agent_id, 0);
        assert_eq!(name, "Test");
        assert_eq!(task, "Do something");
    }
}

#[test]
fn test_total_usage_sums_tokens_and_cost() {
    use crate::api::types::{CompletionTokensDetails, PromptTokensDetails, Usage};

    let make = |usage: Option<Usage>| AgentResult {
        agent_id: 0,
        agent_name: "A".to_string(),
        role: AgentRole::Coder,
        content: String::new(),
        usage,
        duration: Duration::from_secs(1),
        success: true,
        error: None,
    };

    let results = vec![
        make(Some(Usage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15,
            cost: Some(0.001),
            reasoning_tokens: Some(3),
            completion_tokens_details: Some(CompletionTokensDetails {
                reasoning_tokens: Some(3),
                accepted_prediction_tokens: Some(2),
                rejected_prediction_tokens: None,
            }),
            prompt_tokens_details: Some(PromptTokensDetails {
                cached_tokens: Some(4),
            }),
            estimated_reasoning_tokens: None,
        })),
        make(Some(Usage {
            prompt_tokens: 2,
            completion_tokens: 3,
            total_tokens: 5,
            cost: None,
            reasoning_tokens: Some(2),
            completion_tokens_details: Some(CompletionTokensDetails {
                reasoning_tokens: Some(2),
                accepted_prediction_tokens: Some(1),
                rejected_prediction_tokens: Some(1),
            }),
            prompt_tokens_details: Some(PromptTokensDetails {
                cached_tokens: Some(1),
            }),
            estimated_reasoning_tokens: None,
        })),
        make(None),
    ];

    let total = MultiAgentChat::total_usage(&results);
    assert_eq!(total.prompt_tokens, 12);
    assert_eq!(total.completion_tokens, 8);
    assert_eq!(total.total_tokens, 20);
    assert_eq!(total.reasoning_tokens, Some(5));
    assert_eq!(
        total
            .completion_tokens_details
            .as_ref()
            .unwrap()
            .reasoning_tokens,
        Some(5)
    );
    assert_eq!(
        total
            .completion_tokens_details
            .as_ref()
            .unwrap()
            .accepted_prediction_tokens,
        Some(3)
    );
    assert_eq!(
        total
            .completion_tokens_details
            .as_ref()
            .unwrap()
            .rejected_prediction_tokens,
        Some(1)
    );
    assert_eq!(
        total.prompt_tokens_details.as_ref().unwrap().cached_tokens,
        Some(5)
    );
    // Cost sums only over results whose provider reported one.
    assert!((total.cost.unwrap() - 0.001).abs() < 1e-12);
}

#[test]
fn test_total_usage_cost_none_when_unreported() {
    let results = vec![AgentResult {
        agent_id: 0,
        agent_name: "A".to_string(),
        role: AgentRole::Coder,
        content: String::new(),
        usage: Some(crate::api::types::Usage {
            prompt_tokens: 1,
            completion_tokens: 1,
            total_tokens: 2,
            cost: None,
            ..Default::default()
        }),
        duration: Duration::from_secs(1),
        success: true,
        error: None,
    }];

    let total = MultiAgentChat::total_usage(&results);
    assert_eq!(total.total_tokens, 2);
    assert_eq!(total.cost, None);
}

#[test]
fn test_multiagent_event_completed() {
    let result = AgentResult {
        agent_id: 0,
        agent_name: "Agent-0".to_string(),
        role: AgentRole::Coder,
        content: "Done".to_string(),
        usage: None,
        duration: Duration::from_secs(10),
        success: true,
        error: None,
    };
    let event = MultiAgentEvent::AgentCompleted {
        agent_id: 0,
        result: result.clone(),
    };
    if let MultiAgentEvent::AgentCompleted {
        agent_id,
        result: r,
    } = event
    {
        assert_eq!(agent_id, 0);
        assert!(r.success);
    }
}

#[test]
fn test_multiagent_event_failed() {
    let event = MultiAgentEvent::AgentFailed {
        agent_id: 3,
        error: "Network error".to_string(),
    };
    if let MultiAgentEvent::AgentFailed { agent_id, error } = event {
        assert_eq!(agent_id, 3);
        assert!(error.contains("Network"));
    }
}

#[test]
fn test_multiagent_event_all_completed() {
    let results = vec![AgentResult {
        agent_id: 0,
        agent_name: "A".to_string(),
        role: AgentRole::Coder,
        content: "".to_string(),
        usage: None,
        duration: Duration::from_secs(1),
        success: true,
        error: None,
    }];
    let event = MultiAgentEvent::AllCompleted {
        results: results.clone(),
        total_duration: Duration::from_secs(5),
    };
    if let MultiAgentEvent::AllCompleted {
        results: r,
        total_duration,
    } = event
    {
        assert_eq!(r.len(), 1);
        assert_eq!(total_duration.as_secs(), 5);
    }
}

// ============================================================================
// MultiAgentChat Construction Tests
// ============================================================================

#[test]
fn test_multiagent_chat_new_succeeds() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config);
    assert!(chat.is_ok());
}

#[test]
fn test_multiagent_chat_new_with_custom_concurrency() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default().with_concurrency(8);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();
    assert_eq!(chat.config.max_concurrency, 8);
}

#[test]
fn test_multiagent_chat_with_events() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();
    let (tx, _rx) = mpsc::channel::<MultiAgentEvent>(100);
    let chat = chat.with_events(tx);
    assert!(chat.event_tx.is_some());
}

#[test]
fn test_semaphore_permits_match_clamped_concurrency() {
    let config = Config::default();

    // Concurrency 1
    let agent_config = MultiAgentConfig::default().with_concurrency(1);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();
    assert_eq!(chat.semaphore.available_permits(), 1);

    // Concurrency 8
    let agent_config = MultiAgentConfig::default().with_concurrency(8);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();
    assert_eq!(chat.semaphore.available_permits(), 8);

    // Concurrency 16 (max)
    let agent_config = MultiAgentConfig::default().with_concurrency(16);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();
    assert_eq!(chat.semaphore.available_permits(), 16);

    // Concurrency 100 (clamped to 16)
    let agent_config = MultiAgentConfig::default().with_concurrency(100);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();
    assert_eq!(chat.semaphore.available_permits(), 16);
}

// ============================================================================
// Async Tests
// ============================================================================

#[tokio::test]
async fn test_initialize_agents_creates_agents() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    chat.initialize_agents().await.unwrap();

    let agents = chat.agents.read().await;
    assert_eq!(agents.len(), 4);
}

#[tokio::test]
async fn test_initialize_agents_sets_correct_roles() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    chat.initialize_agents().await.unwrap();

    let agents = chat.agents.read().await;
    assert_eq!(agents[0].role, AgentRole::Architect);
    assert_eq!(agents[1].role, AgentRole::Coder);
    assert_eq!(agents[2].role, AgentRole::Tester);
    assert_eq!(agents[3].role, AgentRole::Reviewer);
}

#[tokio::test]
async fn test_initialize_agents_all_idle() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    chat.initialize_agents().await.unwrap();

    let agents = chat.agents.read().await;
    for agent in agents.iter() {
        assert_eq!(agent.status, AgentStatus::Idle);
    }
}

#[tokio::test]
async fn test_initialize_agents_clears_previous() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    // Initialize twice -- second call should reset
    chat.initialize_agents().await.unwrap();
    chat.initialize_agents().await.unwrap();

    let agents = chat.agents.read().await;
    assert_eq!(agents.len(), 4);
}

#[tokio::test]
async fn test_is_agent_healthy_idle_agent() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    chat.initialize_agents().await.unwrap();

    // Fresh idle agents should be healthy
    assert!(chat.is_agent_healthy(0).await);
    assert!(chat.is_agent_healthy(1).await);
    assert!(chat.is_agent_healthy(2).await);
    assert!(chat.is_agent_healthy(3).await);
}

#[tokio::test]
async fn test_is_agent_healthy_nonexistent_agent() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    chat.initialize_agents().await.unwrap();

    // Agent ID out of range should not be healthy
    assert!(!chat.is_agent_healthy(999).await);
}

#[tokio::test]
async fn test_is_agent_healthy_failed_agent() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    chat.initialize_agents().await.unwrap();

    // Mark agent as failed
    {
        let mut agents = chat.agents.write().await;
        agents[0].status = AgentStatus::Failed;
    }

    assert!(!chat.is_agent_healthy(0).await);
    // Other agents should still be healthy
    assert!(chat.is_agent_healthy(1).await);
}

#[tokio::test]
async fn test_results_initially_empty() {
    let config = Config::default();
    let agent_config = MultiAgentConfig::default();
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.results.lock().await;
    assert!(results.is_empty());
}

#[tokio::test]
async fn test_initialize_agents_concurrent_safe() {
    use std::sync::Arc;

    let config = Config::default();
    let agent_config =
        MultiAgentConfig::default().with_roles(vec![AgentRole::Coder, AgentRole::Tester]);
    let chat = Arc::new(MultiAgentChat::new(&config, agent_config).unwrap());

    // Initialize from two concurrent tasks
    let chat1 = Arc::clone(&chat);
    let chat2 = Arc::clone(&chat);
    let (r1, r2) = tokio::join!(async move { chat1.initialize_agents().await }, async move {
        chat2.initialize_agents().await
    },);
    r1.unwrap();
    r2.unwrap();

    // After concurrent initialization, we should have exactly 2 agents
    let agents = chat.agents.read().await;
    assert_eq!(agents.len(), 2);
}

// ============================================================================
// run_task fan-out tests (HTTP-level MockLlmServer)
//
// These cover the actual execution path: fan-out, config inheritance,
// history persistence, budget guardrails, failure policies, and timeouts.
// ============================================================================

use crate::testing::mock_api::MockLlmServer;

/// Config pointing at the mock server, with retries disabled so error
/// responses surface immediately instead of backing off.
fn mock_fanout_config(endpoint: String) -> Config {
    Config {
        endpoint,
        model: "mock-model".to_string(),
        context_length: 500_000,
        max_tokens: 8192,
        temperature: 0.25,
        retry: crate::config::RetrySettings {
            max_retries: 0,
            ..Default::default()
        },
        agent: crate::config::AgentConfig {
            step_timeout_secs: 30,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The fan-out has no tools, so a task about this workspace cannot be answered
/// from evidence. It must fail closed with a pointer to the tool-using path
/// instead of returning confident persona opinions as findings — the observed
/// failure: 16 agents answered a "read src/concurrency.rs" question with
/// fabricated internals and reported success.
#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_refuses_workspace_referencing_tasks() {
    let server = MockLlmServer::builder().build().await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let chat = MultiAgentChat::new(&config, MultiAgentConfig::default()).unwrap();

    let err = chat
        .run_task("Read src/concurrency.rs and report the acquisition order")
        .await
        .expect_err("a workspace-referencing fan-out must fail closed");
    let msg = err.to_string();
    assert!(msg.contains("no tools"), "got: {msg}");
    assert!(
        msg.contains("selfware run"),
        "the error must name the path that does have tools, got: {msg}"
    );

    // The gate fires before any paid call.
    assert!(
        server.captured_request_bodies().await.is_empty(),
        "no completion may be issued before the grounding gate refuses"
    );

    // A question that does not name an artifact of this workspace still runs.
    // This one carries the word "repository" and must NOT be refused: the gate
    // uses the refusal-strict predicate, not the read-first one.
    let results = chat
        .run_task(
            "In three bullets, what makes a good retry policy? Do not reference any repository.",
        )
        .await
        .unwrap();
    assert_eq!(results.len(), 4);
}

fn message_roles(body: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_fanout_all_agents_complete() {
    let server = MockLlmServer::builder().build().await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let chat = MultiAgentChat::new(&config, MultiAgentConfig::default()).unwrap();

    let results = chat.run_task("say hi").await.unwrap();

    assert_eq!(results.len(), 4);
    for r in &results {
        assert!(r.success, "agent {} failed: {:?}", r.agent_id, r.error);
        assert_eq!(r.content, "Hello from MockLlmServer");
        // Usage is surfaced per agent (mock reports 10/5/15).
        let usage = r.usage.as_ref().expect("usage must be populated");
        assert_eq!(usage.prompt_tokens, 10);
        assert_eq!(usage.completion_tokens, 5);
        assert_eq!(usage.total_tokens, 15);
    }

    let total = MultiAgentChat::total_usage(&results);
    assert_eq!(total.prompt_tokens, 40);
    assert_eq!(total.completion_tokens, 20);
    assert_eq!(total.total_tokens, 60);
    assert_eq!(total.cost, None); // mock reports no cost

    // Exactly one paid completion per agent, and no tools are ever offered.
    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 4);
    for body in &bodies {
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert!(
            v.get("tools").is_none() || v["tools"].is_null(),
            "multi-chat must not send tool definitions: {body}"
        );
        assert_ne!(v["stream"].as_bool(), Some(true));
    }

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_persists_user_and_assistant_turns() {
    let server = MockLlmServer::builder().build().await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let chat = MultiAgentChat::new(&config, MultiAgentConfig::default()).unwrap();

    chat.run_task("first question").await.unwrap();
    chat.run_task("second question").await.unwrap();

    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 8, "two turns x four agents");

    // Turn 1: [system, user]
    for body in &bodies[..4] {
        assert_eq!(message_roles(body), ["system", "user"]);
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["messages"][1]["content"], "first question");
    }

    // Turn 2: [system, user, assistant, user] — the user turn must persist
    // alongside the assistant reply, with correct role alternation.
    for body in &bodies[4..] {
        assert_eq!(
            message_roles(body),
            ["system", "user", "assistant", "user"],
            "turn 2 must include the full prior conversation: {body}"
        );
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["messages"][1]["content"], "first question");
        assert_eq!(v["messages"][2]["content"], "Hello from MockLlmServer");
        assert_eq!(v["messages"][3]["content"], "second question");
    }

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_inherits_user_sampling_config() {
    let server = MockLlmServer::builder().build().await;
    // Distinctive values; the old hardcoded defaults were 1.0 / 65536.
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    config.temperature = 0.25;
    config.max_tokens = 4321;
    let chat = MultiAgentChat::new(&config, MultiAgentConfig::default()).unwrap();

    chat.run_task("hi").await.unwrap();

    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 4);
    for body in &bodies {
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["max_tokens"].as_u64(), Some(4321));
        assert!(
            (v["temperature"].as_f64().unwrap() - 0.25).abs() < 1e-6,
            "user temperature must hit the wire: {body}"
        );
    }

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_explicit_sampling_overrides_win() {
    let server = MockLlmServer::builder().build().await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let agent_config = MultiAgentConfig {
        temperature: Some(0.5),
        max_tokens: Some(111),
        ..Default::default()
    };
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    chat.run_task("hi").await.unwrap();

    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 4);
    for body in &bodies {
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["max_tokens"].as_u64(), Some(111));
        assert!((v["temperature"].as_f64().unwrap() - 0.5).abs() < 1e-6);
    }

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_budget_tokens_blocks_paid_calls() {
    let server = MockLlmServer::builder().build().await;
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    // One token of budget cannot fit even one call at max_tokens=8192:
    // every agent must be skipped before any paid request is made.
    config.agent.max_budget_tokens = Some(1);
    let chat = MultiAgentChat::new(&config, MultiAgentConfig::default()).unwrap();

    let results = chat.run_task("hi").await.unwrap();

    assert_eq!(results.len(), 4);
    for r in &results {
        assert!(!r.success);
        let err = r.error.as_deref().unwrap_or("");
        assert!(
            err.contains("--max-budget-tokens"),
            "skip reason must name the limit: {err}"
        );
        assert!(r.usage.is_none());
    }
    assert!(
        server.captured_request_bodies().await.is_empty(),
        "no paid call may leave the process"
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_zero_budget_errors_before_any_call() {
    let server = MockLlmServer::builder().build().await;
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    config.agent.max_budget_tokens = Some(0);
    // CT-3: `ApiClient::new` inside `MultiAgentChat::new` now fails closed immediately
    // on `Some(0)` before any agent or request can even be constructed.
    let err = MultiAgentChat::new(&config, MultiAgentConfig::default())
        .err()
        .expect("zero token budget must fail closed at client construction");
    let full = format!("{err:#}");
    assert!(
        full.contains("max_budget_tokens"),
        "error must name the invalid zero token budget: {full}"
    );
    assert!(server.captured_request_bodies().await.is_empty());

    // Same for a non-positive cost cap (`0.0`).
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    config.agent.max_budget_tokens = None;
    config.agent.max_cost_usd = Some(0.0);
    let err = MultiAgentChat::new(&config, MultiAgentConfig::default())
        .err()
        .expect("zero cost cap must fail closed at client construction");
    let full = format!("{err:#}");
    assert!(
        full.contains("max_cost_usd"),
        "error must name the invalid zero cost cap: {full}"
    );
    assert!(server.captured_request_bodies().await.is_empty());

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_failfast_cancels_remaining_agents() {
    // Latency guarantees the first agent's error lands while later agents
    // are still waiting, so FailFast cancellation is observable.
    let server = MockLlmServer::builder()
        .with_error(500, r#"{"error":"boom"}"#)
        .with_latency(200)
        .build()
        .await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let agent_config = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::FailFast,
        ..Default::default()
    }
    .with_concurrency(1);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.run_task("hi").await.unwrap();

    assert_eq!(
        results.len(),
        1,
        "FailFast must stop after the first failure"
    );
    assert!(!results[0].success);
    let bodies = server.captured_request_bodies().await;
    assert!(
        bodies.len() < 4,
        "remaining agents must be cancelled, got {} requests",
        bodies.len()
    );

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_best_effort_keeps_successes_when_one_agent_fails() {
    let server = MockLlmServer::builder()
        .with_error(500, r#"{"error":"boom"}"#)
        .build()
        .await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let agent_config = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::BestEffort,
        ..Default::default()
    }
    .with_concurrency(1);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.run_task("hi").await.unwrap();

    assert_eq!(results.len(), 4, "all agents must produce a result");
    let failures = results.iter().filter(|r| !r.success).count();
    let successes = results.iter().filter(|r| r.success).count();
    assert_eq!(failures, 1);
    assert_eq!(successes, 3);
    for r in results.iter().filter(|r| r.success) {
        assert_eq!(r.content, "Hello from MockLlmServer");
    }
    assert_eq!(server.captured_request_bodies().await.len(), 4);

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_timeout_records_failure() {
    let server = MockLlmServer::builder()
        .with_response("too slow")
        .with_latency(3000)
        .build()
        .await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let agent_config = MultiAgentConfig {
        timeout_secs: Some(1),
        ..Default::default()
    }
    .with_roles(vec![AgentRole::Coder]);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.run_task("hi").await.unwrap();

    assert_eq!(results.len(), 1);
    assert!(!results[0].success);
    assert!(
        results[0]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("timed out"),
        "timeout must be reported as such: {:?}",
        results[0].error
    );
    assert!(results[0].usage.is_none());

    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_unmetered_cost_blocks_subsequent_calls() {
    let server = MockLlmServer::builder().build().await;
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    // MockLlmServer does not report `usage.cost`. With concurrency=1, the first
    // agent completes with `usage.cost == None`, and subsequent agents must be
    // skipped rather than running unboundedly under `--max-cost-usd`.
    config.agent.max_cost_usd = Some(1.0);
    let agent_config = MultiAgentConfig::default().with_concurrency(1);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.run_task("say hi").await.unwrap();

    assert_eq!(results.len(), 4);
    let successes: Vec<_> = results.iter().filter(|r| r.success).collect();
    let skipped: Vec<_> = results.iter().filter(|r| !r.success).collect();
    assert_eq!(
        successes.len(),
        1,
        "only first wave may run without cost reporting"
    );
    assert_eq!(skipped.len(), 3, "subsequent agents must be skipped");
    for s in skipped {
        let err = s.error.as_deref().unwrap_or("");
        assert!(
            err.contains("--max-cost-usd") && err.contains("provider did not report usage cost"),
            "unexpected skip error: {err}"
        );
    }

    server.stop().await;
}

#[test]
fn rust_step_down_and_budget_guard_match_lean_formal_table() {
    use super::chat::{BudgetGuard, BudgetLimits};
    use crate::api::client::apply_reasoning_step_down;

    let raw = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/formal/supervision_table.json"
    ));
    let rows: Vec<[String; 3]> =
        serde_json::from_str(raw).expect("valid formal/supervision_table.json");

    let mut checked_step_down = 0usize;
    let mut checked_budget = 0usize;

    for [domain, input_label, expected] in &rows {
        if let Some(prof_label) = domain.strip_prefix("step_down:") {
            let model_name = match prof_label {
                "standard_honored" => "gpt-5",
                "qwen_honored" => "Qwen/Qwen3.5-27B",
                "qwen_unhonored" => "qwen38-flash-next",
                other => panic!("unknown step_down profile in formal table: {other}"),
            };

            let mut body = match input_label.as_str() {
                "top_xhigh" => serde_json::json!({ "reasoning_effort": "xhigh" }),
                "kwargs_xhigh_thinking" => serde_json::json!({
                    "chat_template_kwargs": {
                        "enable_thinking": true,
                        "reasoning_effort": "xhigh"
                    }
                }),
                "kwargs_low_thinking" => serde_json::json!({
                    "chat_template_kwargs": {
                        "enable_thinking": true,
                        "reasoning_effort": "low"
                    }
                }),
                "unpinned_default" => serde_json::json!({}),
                "thinking_budget_only" => serde_json::json!({
                    "thinking": { "type": "enabled", "budget_tokens": 4096 }
                }),
                other => panic!("unknown step_down input in formal table: {other}"),
            };

            let stepped = apply_reasoning_step_down(&mut body, model_name);
            let actual = if stepped.is_none() {
                "none".to_string()
            } else {
                let top = body
                    .get("reasoning_effort")
                    .and_then(|v| v.as_str())
                    .unwrap_or("none");
                let kw_e = body
                    .get("chat_template_kwargs")
                    .and_then(|k| k.get("reasoning_effort"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("none");
                let kw_t = match body
                    .get("chat_template_kwargs")
                    .and_then(|k| k.get("enable_thinking"))
                    .and_then(|v| v.as_bool())
                {
                    None => "none",
                    Some(true) => "true",
                    Some(false) => "false",
                };
                format!("top={top},kwE={kw_e},kwT={kw_t}")
            };

            assert_eq!(
                &actual, expected,
                "Lean SV3 step_down mismatch for ({domain}, {input_label})"
            );
            checked_step_down += 1;
        } else if domain == "budget_reserve" {
            let guard = BudgetGuard::new(
                BudgetLimits {
                    max_budget_tokens: Some(1000),
                    max_cost_usd: Some(0.0005),
                },
                200,
            );
            let prompt_tok = match input_label.as_str() {
                "fresh_ok" => 100usize,
                "token_cap_exceeded" => {
                    let mut trk = guard.tracker.lock().unwrap();
                    trk.actual_tokens = 500;
                    trk.reserved_tokens = 300;
                    50usize
                }
                "cost_cap_reached" => {
                    let mut trk = guard.tracker.lock().unwrap();
                    trk.actual_cost = 0.0005;
                    50usize
                }
                "unmetered_latched" => {
                    let mut trk = guard.tracker.lock().unwrap();
                    trk.unmetered_cost = true;
                    50usize
                }
                "unmetered_tokens_latched" => {
                    let mut trk = guard.tracker.lock().unwrap();
                    trk.unmetered_tokens = true;
                    50usize
                }
                other => panic!("unknown budget_reserve scenario in formal table: {other}"),
            };

            let actual = match guard.try_reserve(prompt_tok) {
                Err(_) => "rejected".to_string(),
                Ok(res) => {
                    let r = guard.tracker.lock().unwrap().reserved_tokens;
                    format!("reserved={res}:r={r}")
                }
            };
            assert_eq!(
                &actual, expected,
                "Lean SV4 budget_reserve mismatch for {input_label}"
            );
            checked_budget += 1;
        }
    }

    assert_eq!(
        checked_step_down, 15,
        "all 15 SV3 step_down rows in formal/supervision_table.json must be verified"
    );
    assert_eq!(
        checked_budget, 5,
        "all 5 SV4 budget_reserve rows in formal/supervision_table.json must be verified"
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_recovers_from_gateway_timeout_via_streamed_side_chat() {
    let _g = crate::test_support::ExecGuard::hold();
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://127.0.0.1:{}/v1", addr.port());

    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut stream);
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = rest.trim().parse().unwrap_or(0);
                    }
                }
                let mut body_bytes = vec![0u8; content_length];
                if content_length > 0 {
                    let _ = reader.read_exact(&mut body_bytes).await;
                }
                let body_str = String::from_utf8_lossy(&body_bytes);
                let parsed: serde_json::Value =
                    serde_json::from_str(&body_str).unwrap_or(serde_json::Value::Null);
                let is_stream = parsed.get("stream").and_then(|v| v.as_bool()) == Some(true);

                if !is_stream {
                    // Simulate ngrok 300s gateway cut on non-streaming call
                    let err_body = "ERR_NGROK_3004: gateway timeout waiting for upstream";
                    let resp = format!(
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                        err_body.len(),
                        err_body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                } else {
                    // Streamed side_chat recovery succeeds with SSE chunks
                    let sse = "data: {\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"mock\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Recovered via SSE\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4,\"total_tokens\":16}}\n\ndata: [DONE]\n\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                        sse.len(),
                        sse
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
        }
    });

    let mut config = mock_fanout_config(endpoint);
    config.retry.max_retries = 0;
    let chat = MultiAgentChat::new(
        &config,
        MultiAgentConfig::default().with_roles(vec![AgentRole::Architect, AgentRole::Coder]),
    )
    .unwrap();

    let results = chat
        .run_task("Explain resilience in two bullets without referencing a workspace.")
        .await
        .unwrap();

    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(r.success, "agent {} failed: {:?}", r.agent_id, r.error);
        assert_eq!(r.content, "Recovered via SSE");
    }

    server.abort();
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_failfast_and_reservation_guard_settle_budget_on_abort_and_panic() {
    let _g = crate::test_support::ExecGuard::hold();
    use crate::testing::mock_api::MockResponse;

    // 1. Direct ReservationGuard drop settles BudgetTracker::reserved_tokens to 0 on unwind/panic.
    let guard = super::chat::BudgetGuard::new(
        super::chat::BudgetLimits {
            max_budget_tokens: Some(10_000),
            max_cost_usd: None,
        },
        1024,
    );
    let reserved = guard.try_reserve(100).unwrap();
    assert_eq!(guard.tracker.lock().unwrap().reserved_tokens, reserved);
    {
        let _raii = super::chat::ReservationGuard::new(guard.clone(), reserved);
    }
    assert_eq!(
        guard.tracker.lock().unwrap().reserved_tokens,
        0,
        "dropping ReservationGuard without settle() must release reserved_tokens"
    );

    // 2. Live FailFast abort across concurrent agents settles last_reserved_tokens() to 0.
    let server = MockLlmServer::builder()
        .with_route(
            "system architect",
            vec![MockResponse::Error {
                status: 500,
                body: r#"{"error":"fast fail"}"#.to_string(),
            }],
            MockResponse::Error {
                status: 500,
                body: r#"{"error":"fast fail"}"#.to_string(),
            },
        )
        .with_default_response(MockResponse::DelayedText {
            text: "slow".to_string(),
            latency_ms: 500,
        })
        .build()
        .await;
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    config.agent.max_budget_tokens = Some(100_000);
    let agent_config = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::FailFast,
        ..Default::default()
    }
    .with_concurrency(4);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();
    let results = chat.run_task("hi").await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(chat.last_reserved_tokens(), 0);
    server.stop().await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_reasoning_content_fallback_and_non_disabled_thinking() {
    let _g = crate::test_support::ExecGuard::hold();
    use crate::testing::mock_api::MockResponse;

    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::TextWithReasoning {
            content: String::new(),
            reasoning: "Reasoning-only answer".to_string(),
        })
        .build()
        .await;
    let config = mock_fanout_config(format!("{}/v1", server.url()));
    let chat =
        MultiAgentChat::new(&config, MultiAgentConfig::default().with_concurrency(2)).unwrap();
    let results = chat
        .run_task("Explain retry backoff concisely without touching files.")
        .await
        .unwrap();
    assert_eq!(results.len(), 4);
    for r in &results {
        assert!(r.success);
        assert_eq!(r.content, "Reasoning-only answer");
    }
    let bodies = server.captured_request_bodies().await;
    assert!(
        !bodies[0].contains("DO NOT use <think> blocks"),
        "MultiAgentChat must NOT inject ThinkingMode::Disabled directive"
    );
    server.stop().await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_api_error_latches_unmetered_tokens_and_cost() {
    let _g = crate::test_support::ExecGuard::hold();

    // 1. --max-budget-tokens: post-dispatch API error latches unmetered_tokens.
    let server = MockLlmServer::builder()
        .with_error(500, r#"{"error":"boom"}"#)
        .build()
        .await;
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    config.agent.max_budget_tokens = Some(100_000);
    let agent_config = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::BestEffort,
        ..Default::default()
    }
    .with_concurrency(1);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.run_task("say hi").await.unwrap();
    assert_eq!(results.len(), 4);
    assert!(results.iter().all(|r| !r.success));
    assert_eq!(
        server.captured_request_bodies().await.len(),
        1,
        "subsequent waves must be blocked after an unmetered API error under --max-budget-tokens"
    );
    let budget_skips = results
        .iter()
        .filter(|r| {
            r.error
                .as_deref()
                .unwrap_or("")
                .contains("--max-budget-tokens=100000")
        })
        .count();
    assert_eq!(budget_skips, 3);
    assert_eq!(chat.last_reserved_tokens(), 0);
    server.stop().await;

    // 2. --max-cost-usd: post-dispatch API error latches unmetered_cost.
    let server2 = MockLlmServer::builder()
        .with_error(500, r#"{"error":"boom"}"#)
        .build()
        .await;
    let mut config2 = mock_fanout_config(format!("{}/v1", server2.url()));
    config2.agent.max_cost_usd = Some(10.0);
    let agent_config2 = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::BestEffort,
        ..Default::default()
    }
    .with_concurrency(1);
    let chat2 = MultiAgentChat::new(&config2, agent_config2).unwrap();

    let results2 = chat2.run_task("say hi").await.unwrap();
    assert_eq!(results2.len(), 4);
    assert!(results2.iter().all(|r| !r.success));
    assert_eq!(
        server2.captured_request_bodies().await.len(),
        1,
        "subsequent waves must be blocked after an unmetered API error under --max-cost-usd"
    );
    let cost_skips = results2
        .iter()
        .filter(|r| {
            r.error
                .as_deref()
                .unwrap_or("")
                .contains("--max-cost-usd=$10")
        })
        .count();
    assert_eq!(cost_skips, 3);
    assert_eq!(chat2.last_reserved_tokens(), 0);
    server2.stop().await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_timeout_latches_unmetered_tokens_and_cost() {
    let _g = crate::test_support::ExecGuard::hold();

    // 1. --max-budget-tokens: client timeout latches unmetered_tokens.
    let server = MockLlmServer::builder()
        .with_response("too slow")
        .with_latency(2500)
        .build()
        .await;
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    config.agent.max_budget_tokens = Some(100_000);
    let agent_config = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::BestEffort,
        timeout_secs: Some(1),
        ..Default::default()
    }
    .with_roles(vec![AgentRole::Architect, AgentRole::Coder])
    .with_concurrency(1);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.run_task("say hi").await.unwrap();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|r| !r.success));
    assert_eq!(
        server.captured_request_bodies().await.len(),
        1,
        "second agent must be blocked after client timeout under --max-budget-tokens"
    );
    assert!(results
        .iter()
        .any(|r| r.error.as_deref().unwrap_or("").contains("timed out")));
    assert!(results.iter().any(|r| {
        r.error
            .as_deref()
            .unwrap_or("")
            .contains("--max-budget-tokens=100000")
    }));
    assert_eq!(chat.last_reserved_tokens(), 0);
    server.stop().await;

    // 2. --max-cost-usd: client timeout latches unmetered_cost.
    let server2 = MockLlmServer::builder()
        .with_response("too slow")
        .with_latency(2500)
        .build()
        .await;
    let mut config2 = mock_fanout_config(format!("{}/v1", server2.url()));
    config2.agent.max_cost_usd = Some(10.0);
    let agent_config2 = MultiAgentConfig {
        failure_policy: MultiAgentFailurePolicy::BestEffort,
        timeout_secs: Some(1),
        ..Default::default()
    }
    .with_roles(vec![AgentRole::Architect, AgentRole::Coder])
    .with_concurrency(1);
    let chat2 = MultiAgentChat::new(&config2, agent_config2).unwrap();

    let results2 = chat2.run_task("say hi").await.unwrap();
    assert_eq!(results2.len(), 2);
    assert!(results2.iter().all(|r| !r.success));
    assert_eq!(
        server2.captured_request_bodies().await.len(),
        1,
        "second agent must be blocked after client timeout under --max-cost-usd"
    );
    assert!(results2.iter().any(|r| {
        r.error
            .as_deref()
            .unwrap_or("")
            .contains("--max-cost-usd=$10")
    }));
    assert_eq!(chat2.last_reserved_tokens(), 0);
    server2.stop().await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_run_task_gateway_timeout_retry_refused_under_token_and_cost_budgets() {
    let _g = crate::test_support::ExecGuard::hold();
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let non_stream_calls = Arc::new(AtomicUsize::new(0));
    let stream_calls = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://127.0.0.1:{}/v1", addr.port());

    let non_stream_srv = Arc::clone(&non_stream_calls);
    let stream_srv = Arc::clone(&stream_calls);
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let non_stream_srv = Arc::clone(&non_stream_srv);
            let stream_srv = Arc::clone(&stream_srv);
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut stream);
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = rest.trim().parse().unwrap_or(0);
                    }
                }
                let mut body_bytes = vec![0u8; content_length];
                if content_length > 0 {
                    let _ = reader.read_exact(&mut body_bytes).await;
                }
                let body_str = String::from_utf8_lossy(&body_bytes);
                let parsed: serde_json::Value =
                    serde_json::from_str(&body_str).unwrap_or(serde_json::Value::Null);
                let is_stream = parsed.get("stream").and_then(|v| v.as_bool()) == Some(true);

                if !is_stream {
                    non_stream_srv.fetch_add(1, Ordering::SeqCst);
                    let err_body = "ERR_NGROK_3004: gateway timeout waiting for upstream";
                    let resp = format!(
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                        err_body.len(),
                        err_body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                } else {
                    stream_srv.fetch_add(1, Ordering::SeqCst);
                    let sse = "data: {\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"mock\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Recovered via SSE\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4,\"total_tokens\":16}}\n\ndata: [DONE]\n\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                        sse.len(),
                        sse
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
        }
    });

    // 1. --max-budget-tokens: abandoned gateway-timeout attempt latches unmetered_tokens,
    // blocking both the side_chat retry AND subsequent agents.
    let mut tok_cfg = mock_fanout_config(endpoint.clone());
    tok_cfg.retry.max_retries = 0;
    tok_cfg.agent.max_budget_tokens = Some(100_000);
    let tok_chat = MultiAgentChat::new(
        &tok_cfg,
        MultiAgentConfig {
            failure_policy: MultiAgentFailurePolicy::BestEffort,
            ..Default::default()
        }
        .with_roles(vec![AgentRole::Architect, AgentRole::Coder])
        .with_concurrency(1),
    )
    .unwrap();
    let tok_results = tok_chat
        .run_task("Explain resilience concisely without referencing a workspace.")
        .await
        .unwrap();
    assert_eq!(tok_results.len(), 2);
    assert!(tok_results.iter().all(|r| !r.success));
    assert_eq!(non_stream_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        stream_calls.load(Ordering::SeqCst),
        0,
        "side_chat retry must be refused once abandoned gateway-timeout attempt latches unmetered_tokens"
    );
    assert!(tok_results.iter().all(|r| {
        r.error
            .as_deref()
            .unwrap_or("")
            .contains("--max-budget-tokens=100000")
    }));
    assert_eq!(tok_chat.last_reserved_tokens(), 0);

    // 2. --max-cost-usd: abandoned gateway-timeout attempt latches unmetered_cost,
    // blocking both the side_chat retry AND subsequent agents.
    non_stream_calls.store(0, Ordering::SeqCst);
    stream_calls.store(0, Ordering::SeqCst);
    let mut cost_cfg = mock_fanout_config(endpoint);
    cost_cfg.retry.max_retries = 0;
    cost_cfg.agent.max_cost_usd = Some(10.0);
    let cost_chat = MultiAgentChat::new(
        &cost_cfg,
        MultiAgentConfig {
            failure_policy: MultiAgentFailurePolicy::BestEffort,
            ..Default::default()
        }
        .with_roles(vec![AgentRole::Architect, AgentRole::Coder])
        .with_concurrency(1),
    )
    .unwrap();
    let cost_results = cost_chat
        .run_task("Explain resilience concisely without referencing a workspace.")
        .await
        .unwrap();
    assert_eq!(cost_results.len(), 2);
    assert!(cost_results.iter().all(|r| !r.success));
    assert_eq!(non_stream_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        stream_calls.load(Ordering::SeqCst),
        0,
        "side_chat retry must be refused once abandoned gateway-timeout attempt latches unmetered_cost"
    );
    assert!(cost_results.iter().all(|r| {
        r.error
            .as_deref()
            .unwrap_or("")
            .contains("--max-cost-usd=$10")
    }));
    assert_eq!(cost_chat.last_reserved_tokens(), 0);

    server.abort();
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_zero_provider_usage_and_armed_guard_drop_latch_unmetered_budget() {
    // 1. Dropping a still-armed ReservationGuard releases reserved_tokens AND
    // latches unmetered_tokens + unmetered_cost so subsequent reservations fail closed.
    let guard = super::chat::BudgetGuard::new(
        super::chat::BudgetLimits {
            max_budget_tokens: Some(10_000),
            max_cost_usd: Some(5.0),
        },
        1024,
    );
    let reserved = guard.try_reserve(100).unwrap();
    {
        let _armed = super::chat::ReservationGuard::new(guard.clone(), reserved);
    }
    {
        let trk = guard.tracker.lock().unwrap();
        assert_eq!(trk.reserved_tokens, 0);
        assert!(
            trk.unmetered_tokens,
            "armed ReservationGuard drop must latch unmetered_tokens"
        );
        assert!(
            trk.unmetered_cost,
            "armed ReservationGuard drop must latch unmetered_cost"
        );
    }
    assert!(
        guard.try_reserve(50).is_err(),
        "subsequent reservation must fail closed after armed guard drop"
    );

    // 2. Live 0/0/0 provider usage settles measured fallback tokens AND latches
    // unmetered_tokens so later waves stop under --max-budget-tokens.
    let server = MockLlmServer::builder()
        .with_usage(0, 0, 0)
        .with_response("zero usage reply")
        .build()
        .await;
    let mut config = mock_fanout_config(format!("{}/v1", server.url()));
    config.agent.max_budget_tokens = Some(100_000);
    let agent_config = MultiAgentConfig::default().with_concurrency(1);
    let chat = MultiAgentChat::new(&config, agent_config).unwrap();

    let results = chat.run_task("say hi").await.unwrap();
    assert_eq!(results.len(), 4);
    let successes: Vec<_> = results.iter().filter(|r| r.success).collect();
    let skipped: Vec<_> = results.iter().filter(|r| !r.success).collect();
    assert_eq!(
        successes.len(),
        1,
        "only first call may run when provider reports 0/0/0 usage under --max-budget-tokens"
    );
    assert!(
        successes[0].usage.is_none(),
        "0/0/0 provider usage must be stored as None on successful AgentResult"
    );
    assert_eq!(skipped.len(), 3, "later waves must be halted by latch");
    for s in skipped {
        let err = s.error.as_deref().unwrap_or("");
        assert!(
            err.contains("--max-budget-tokens=100000"),
            "unexpected skip error: {err}"
        );
    }
    assert_eq!(server.captured_request_bodies().await.len(), 1);
    server.stop().await;
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_omitted_usage_fields_latch_budget_render_not_measured_and_keep_zero_completion() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn spawn_canned_usage_server(
        usage_json: &'static str,
        max_reqs: usize,
    ) -> (String, tokio::task::JoinHandle<usize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let mut served = 0usize;
            for _ in 0..max_reqs {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut req = Vec::new();
                loop {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = sock.read(&mut buf).await else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                    if let Some(split) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        let hdr = String::from_utf8_lossy(&req[..split]);
                        let len = hdr
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if req.len() >= split + 4 + len {
                            break;
                        }
                    }
                }
                served += 1;
                let body = format!(
                    r#"{{"id":"x","object":"chat.completion","created":0,"model":"mock-model","choices":[{{"index":0,"message":{{"role":"assistant","content":"reply"}},"finish_reason":"stop"}}],"usage":{usage_json}}}"#
                );
                let wire = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(wire.as_bytes()).await;
            }
            served
        });
        (url, handle)
    }

    // 1. Omitted `total_tokens` (derived 42 = 30 + 12) and prompt-only (`{"prompt_tokens":25}`)
    // must latch `unmetered_tokens`, store `usage: None`, and render `NOT_MEASURED` (`—`).
    for (usage_json, expected_known_tokens) in [
        (r#"{"prompt_tokens":30,"completion_tokens":12}"#, 42usize),
        (r#"{"prompt_tokens":25}"#, 25usize),
    ] {
        let (endpoint, server_task) = spawn_canned_usage_server(usage_json, 1).await;
        let mut config = mock_fanout_config(endpoint);
        config.agent.max_budget_tokens = Some(100_000);
        let chat =
            MultiAgentChat::new(&config, MultiAgentConfig::default().with_concurrency(1)).unwrap();

        let results = chat.run_task("say hi").await.unwrap();
        assert_eq!(results.len(), 4);
        let ok_res: Vec<_> = results.iter().filter(|r| r.success).collect();
        let skip_res: Vec<_> = results.iter().filter(|r| !r.success).collect();
        assert_eq!(ok_res.len(), 1);
        assert_eq!(skip_res.len(), 3);
        assert!(ok_res[0].usage.is_none());

        let rows = super::view::summary_table_rows(&results);
        let ok_row = rows.iter().find(|r| r[2] == "ok").expect("ok row");
        assert_eq!(ok_row[4], super::view::NOT_MEASURED);
        assert_eq!(MultiAgentChat::total_usage(&results).total_tokens, 0);

        let mut view = super::view::MultiChatView::from_roles(&[ok_res[0].role]);
        let lines = view.apply(
            &MultiAgentEvent::AgentCompleted {
                agent_id: ok_res[0].agent_id,
                result: ok_res[0].clone(),
            },
            std::time::Instant::now(),
        );
        assert!(
            lines.iter().any(|l| l
                .text
                .contains(&format!("{} tokens", super::view::NOT_MEASURED))),
            "done line must use NOT_MEASURED placeholder: {lines:?}"
        );

        let served = server_task.await.unwrap();
        assert_eq!(served, 1);
        let tracker_arc = chat
            .last_budget_tracker
            .lock()
            .unwrap()
            .clone()
            .expect("budget tracker");
        let trk = tracker_arc.lock().unwrap();
        assert_eq!(trk.actual_tokens, expected_known_tokens);
        assert_eq!(trk.provider_measured_tokens, 0);
        assert!(trk.unmetered_tokens);
    }

    // 2. Explicit 0 completion with all three fields reported (`prompt > 0`) stays cap-complete.
    let (endpoint, server_task) = spawn_canned_usage_server(
        r#"{"prompt_tokens":25,"completion_tokens":0,"total_tokens":25}"#,
        4,
    )
    .await;
    let mut config = mock_fanout_config(endpoint);
    config.agent.max_budget_tokens = Some(100_000);
    let chat =
        MultiAgentChat::new(&config, MultiAgentConfig::default().with_concurrency(1)).unwrap();
    let results = chat.run_task("say hi").await.unwrap();
    assert_eq!(results.len(), 4);
    assert!(results.iter().all(|r| r.success && r.usage.is_some()));
    assert_eq!(MultiAgentChat::total_usage(&results).total_tokens, 100);
    let complete_tracker_arc = chat
        .last_budget_tracker
        .lock()
        .unwrap()
        .clone()
        .expect("budget tracker");
    {
        let trk = complete_tracker_arc.lock().unwrap();
        assert_eq!(trk.actual_tokens, 100);
        assert_eq!(trk.provider_measured_tokens, 100);
        assert!(!trk.unmetered_tokens);
    }
    let rows = super::view::summary_table_rows(&results);
    assert_eq!(rows[0][4], "25 (25+0)");
    assert_eq!(server_task.await.unwrap(), 4);
}

#[tokio::test]
async fn test_multiagent_rejects_empty_choices_and_empty_content_and_reasoning() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn spawn_canned_choices_server(choices_json: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = format!(
                    r#"{{"id":"x","object":"chat.completion","created":0,"model":"mock-model","choices":{choices_json},"usage":{{"prompt_tokens":10,"completion_tokens":0,"total_tokens":10}}}}"#
                );
                let wire = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(wire.as_bytes()).await;
            }
        });
        url
    }

    for (label, choices_json) in [
        ("empty_choices", "[]"),
        (
            "empty_content_and_reasoning",
            r#"[{"index":0,"message":{"role":"assistant","content":"   \n ","reasoning_content":"  \t "},"finish_reason":"stop"}]"#,
        ),
    ] {
        let endpoint = spawn_canned_choices_server(choices_json).await;
        let config = mock_fanout_config(endpoint);
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let chat = MultiAgentChat::new(
            &config,
            MultiAgentConfig::default()
                .with_roles(vec![AgentRole::Architect, AgentRole::Coder])
                .with_concurrency(2),
        )
        .unwrap()
        .with_events(tx);

        let results = chat.run_task("inspect").await.unwrap();
        assert_eq!(results.len(), 2, "{label}: expected 2 results");
        for r in &results {
            assert!(
                !r.success,
                "{label}: empty completion must mark success=false, got {r:?}"
            );
            assert_eq!(
                r.error.as_deref(),
                Some("Model returned empty completion"),
                "{label}: expected explicit empty completion error"
            );
        }

        let mut view =
            super::view::MultiChatView::from_roles(&[AgentRole::Architect, AgentRole::Coder]);
        let mut rendered_lines = Vec::new();
        let mut saw_failed_event = false;
        let mut saw_all_completed = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, MultiAgentEvent::AgentFailed { .. }) {
                saw_failed_event = true;
            }
            if let MultiAgentEvent::AllCompleted {
                results: ref all, ..
            } = ev
            {
                saw_all_completed = true;
                assert!(
                    all.iter().all(|r| !r.success),
                    "{label}: AllCompleted must carry failed results"
                );
            }
            rendered_lines.extend(view.apply(&ev, std::time::Instant::now()));
        }
        assert!(saw_failed_event, "{label}: expected AgentFailed event");
        assert!(saw_all_completed, "{label}: expected AllCompleted event");
        assert!(
            !rendered_lines.iter().any(|l| l.text.contains("✓ done")),
            "{label}: view must never emit '✓ done' for empty completion: {rendered_lines:?}"
        );
        assert!(
            rendered_lines
                .iter()
                .any(|l| l.text.contains("✗ failed: Model returned empty completion")),
            "{label}: view must emit failure line: {rendered_lines:?}"
        );
        let rows = super::view::summary_table_rows(&results);
        assert!(
            rows.iter().all(|row| row[2] == "failed"),
            "{label}: summary rows must be marked failed: {rows:?}"
        );
    }
}

#[tokio::test]
#[cfg_attr(
    target_os = "windows",
    ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
)]
async fn test_multiagent_w5_rejects_under_sum_zero_prompt_and_qualifies_partial_totals() {
    use crate::api::types::Usage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn spawn_wire_usage_server(
        usage_json: &'static str,
        max_reqs: usize,
    ) -> (String, tokio::task::JoinHandle<usize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let mut served = 0usize;
            for _ in 0..max_reqs {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                served += 1;
                let body = format!(
                    r#"{{"id":"x","object":"chat.completion","created":0,"model":"mock-model","choices":[{{"index":0,"message":{{"role":"assistant","content":"reply"}},"finish_reason":"stop"}}],"usage":{usage_json}}}"#
                );
                let wire = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(wire.as_bytes()).await;
            }
            served
        });
        (url, handle)
    }

    // 1. Live `30/20/40` (total < prompt + completion) and `0/20/20` (zero prompt)
    // must latch `unmetered_tokens`, leave `provider_measured_tokens == 0`, store
    // `usage: None`, and render `NOT_MEASURED` on done lines and summary rows.
    for (label, usage_json, expected_charged) in [
        (
            "under_sum_30_20_40",
            r#"{"prompt_tokens":30,"completion_tokens":20,"total_tokens":40}"#,
            50usize,
        ),
        (
            "zero_prompt_0_20_20",
            r#"{"prompt_tokens":0,"completion_tokens":20,"total_tokens":20}"#,
            20usize,
        ),
    ] {
        let (endpoint, server_task) = spawn_wire_usage_server(usage_json, 1).await;
        let mut config = mock_fanout_config(endpoint);
        config.agent.max_budget_tokens = Some(100_000);
        let chat =
            MultiAgentChat::new(&config, MultiAgentConfig::default().with_concurrency(1)).unwrap();

        let results = chat.run_task("say hi").await.unwrap();
        assert_eq!(results.len(), 4, "{label}");
        let ok_res: Vec<_> = results.iter().filter(|r| r.success).collect();
        let skip_res: Vec<_> = results.iter().filter(|r| !r.success).collect();
        assert_eq!(ok_res.len(), 1, "{label}: second wave must halt on latch");
        assert_eq!(skip_res.len(), 3, "{label}");
        assert!(
            ok_res[0].usage.is_none(),
            "{label}: W5-incomplete usage must be stored as None"
        );

        let rows = super::view::summary_table_rows(&results);
        let ok_row = rows.iter().find(|r| r[2] == "ok").expect("ok row");
        assert_eq!(ok_row[4], super::view::NOT_MEASURED, "{label}");

        let mut view = super::view::MultiChatView::from_roles(&[ok_res[0].role]);
        let lines = view.apply(
            &MultiAgentEvent::AgentCompleted {
                agent_id: ok_res[0].agent_id,
                result: ok_res[0].clone(),
            },
            std::time::Instant::now(),
        );
        assert!(
            lines.iter().any(|l| l
                .text
                .contains(&format!("{} tokens", super::view::NOT_MEASURED))),
            "{label}: done line must render NOT_MEASURED: {lines:?}"
        );

        assert_eq!(server_task.await.unwrap(), 1, "{label}");
        let tracker_arc = chat
            .last_budget_tracker
            .lock()
            .unwrap()
            .clone()
            .expect("budget tracker");
        let trk = tracker_arc.lock().unwrap();
        assert_eq!(trk.actual_tokens, expected_charged, "{label}");
        assert_eq!(trk.provider_measured_tokens, 0, "{label}");
        assert!(trk.unmetered_tokens, "{label}");
    }

    // 2. `format_agent_summary_total_line` qualifies partial and zero-known aggregates.
    let measured_a = AgentResult {
        agent_id: 0,
        agent_name: "Agent-0-Architect".into(),
        role: AgentRole::Architect,
        content: "plan".into(),
        usage: Some(Usage {
            prompt_tokens: 60,
            completion_tokens: 40,
            total_tokens: 100,
            ..Default::default()
        }),
        duration: Duration::from_millis(50),
        success: true,
        error: None,
    };
    let measured_b = AgentResult {
        agent_id: 1,
        agent_name: "Agent-1-Coder".into(),
        role: AgentRole::Coder,
        content: "code".into(),
        usage: Some(Usage {
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 50,
            ..Default::default()
        }),
        duration: Duration::from_millis(60),
        success: true,
        error: None,
    };
    let unmeasured_c = AgentResult {
        agent_id: 2,
        agent_name: "Agent-2-Tester".into(),
        role: AgentRole::Tester,
        content: "tests".into(),
        usage: None,
        duration: Duration::from_millis(40),
        success: true,
        error: None,
    };

    assert_eq!(
        super::interactive::format_agent_summary_total_line(&[
            measured_a.clone(),
            measured_b.clone()
        ])
        .as_deref(),
        Some("Total: 150 tokens")
    );

    let partial_line =
        super::interactive::format_agent_summary_total_line(&[measured_a, unmeasured_c.clone()])
            .expect("partial total line");
    assert!(
        partial_line.contains("100 known tokens")
            && partial_line.contains("incomplete")
            && partial_line.contains("NOT_MEASURED")
            && !partial_line.starts_with("Total: 100 tokens"),
        "partial summary total must not print bare Total: N tokens: {partial_line}"
    );

    let none_line = super::interactive::format_agent_summary_total_line(&[unmeasured_c])
        .expect("none total line");
    assert!(
        none_line.starts_with("Total: NOT_MEASURED"),
        "0-known summary total must render Total: NOT_MEASURED, got: {none_line}"
    );
}

#[tokio::test]
async fn test_multiagent_rejects_tool_call_only_empty_text_reply() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"id":"x","object":"chat.completion","created":0,"model":"mock-model","choices":[{"index":0,"message":{"role":"assistant","content":"  ","reasoning_content":"","tool_calls":[{"id":"call_1","type":"function","function":{"name":"shell_exec","arguments":"{\"command\":\"pwd\"}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":15,"completion_tokens":8,"total_tokens":23}}"#;
            let wire = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(wire.as_bytes()).await;
        }
    });

    let config = mock_fanout_config(endpoint);
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let chat = MultiAgentChat::new(
        &config,
        MultiAgentConfig::default()
            .with_roles(vec![AgentRole::Architect, AgentRole::Coder])
            .with_concurrency(2),
    )
    .unwrap()
    .with_events(tx);

    let results = chat
        .run_task("give conceptual architecture notes")
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    for r in &results {
        assert!(
            !r.success,
            "tool-call-only empty-text reply must fail in toolless multi-agent chat: {r:?}"
        );
        assert!(r.content.is_empty());
        assert_eq!(
            r.error.as_deref(),
            Some("Model returned tool calls without text in toolless multi-agent chat")
        );
    }

    let mut view =
        super::view::MultiChatView::from_roles(&[AgentRole::Architect, AgentRole::Coder]);
    let mut rendered_lines = Vec::new();
    let mut failed_events = 0usize;
    let mut saw_all_completed = false;
    while let Ok(ev) = rx.try_recv() {
        if let MultiAgentEvent::AgentFailed { ref error, .. } = ev {
            assert_eq!(
                error,
                "Model returned tool calls without text in toolless multi-agent chat"
            );
            failed_events += 1;
        }
        if let MultiAgentEvent::AllCompleted {
            results: ref all, ..
        } = ev
        {
            saw_all_completed = true;
            assert_eq!(
                all.iter()
                    .filter(|r| r.success && !r.content.trim().is_empty())
                    .count(),
                0
            );
        }
        rendered_lines.extend(view.apply(&ev, std::time::Instant::now()));
    }
    assert_eq!(failed_events, 2);
    assert!(saw_all_completed);
    assert!(
        !rendered_lines.iter().any(|l| l.text.contains("✓ done")),
        "view must never emit done line for tool-call-only reply: {rendered_lines:?}"
    );
    assert!(
        rendered_lines.iter().any(|l| l.text.contains(
            "✗ failed: Model returned tool calls without text in toolless multi-agent chat"
        )),
        "view must emit explicit toolless failure line: {rendered_lines:?}"
    );
    let rows = super::view::summary_table_rows(&results);
    assert!(rows.iter().all(|row| row[2] == "failed"));
    let agg = MultiAgentChat::aggregate_results(&results);
    assert!(agg.contains("(FAILED)") && agg.contains("toolless multi-agent chat"));
}

#[test]
fn multiagent_status_counts_succeeded_failed_and_skipped_honestly() {
    use std::time::Duration;

    let results = vec![
        AgentResult {
            agent_id: 0,
            agent_name: "Agent-0-Architect".to_string(),
            role: AgentRole::Architect,
            content: "Valid design".to_string(),
            duration: Duration::from_millis(50),
            success: true,
            error: None,
            usage: None,
        },
        // Whitespace-only reply even with `success: true` is failed, matching `summary_table_rows`
        AgentResult {
            agent_id: 1,
            agent_name: "Agent-1-Coder".to_string(),
            role: AgentRole::Coder,
            content: "   \n  ".to_string(),
            duration: Duration::from_millis(20),
            success: true,
            error: None,
            usage: None,
        },
        // Transport / execution failure
        AgentResult {
            agent_id: 2,
            agent_name: "Agent-2-Tester".to_string(),
            role: AgentRole::Tester,
            content: String::new(),
            duration: Duration::from_millis(10),
            success: false,
            error: Some("HTTP 500".to_string()),
            usage: None,
        },
        // Budget skip (`error` starts with `"skipped"`)
        AgentResult {
            agent_id: 3,
            agent_name: "Agent-3-Reviewer".to_string(),
            role: AgentRole::Reviewer,
            content: String::new(),
            duration: Duration::ZERO,
            success: false,
            error: Some("skipped: token budget reached".to_string()),
            usage: None,
        },
    ];

    assert_eq!(
        super::interactive::summarize_task_outcomes(&results),
        (1, 2, 1)
    );
    let rows = super::view::summary_table_rows(&results);
    let table_ok = rows.iter().filter(|r| r[2] == "ok").count();
    let table_failed = rows.iter().filter(|r| r[2] == "failed").count();
    let table_skipped = rows.iter().filter(|r| r[2] == "skipped").count();
    assert_eq!((table_ok, table_failed, table_skipped), (1, 2, 1));

    let status = super::interactive::format_multiagent_status(4, 2, &results);
    assert!(
        status.contains("Succeeded Tasks: 1 (Failed: 2, Skipped: 1)"),
        "unexpected /status output:\n{status}"
    );
    assert!(
        !status.contains("Completed Tasks: 4"),
        "/status must never label raw results.len() as Completed Tasks:\n{status}"
    );
}
