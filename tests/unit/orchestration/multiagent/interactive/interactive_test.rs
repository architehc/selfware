use super::*;

#[test]
fn stdin_eof_is_classified_for_loop_exit() {
    // Ok(0) is EOF: the interactive loops must break on it, not continue.
    // Continuing reprinted the prompt forever — piped stdin without a
    // trailing `exit` livelocked at full CPU (the P0-1 regression).
    assert_eq!(classify_stdin_read(&Ok(0)), StdinRead::Eof);
}

#[test]
fn stdin_line_read_is_not_eof() {
    assert_eq!(classify_stdin_read(&Ok(1)), StdinRead::Line);
    assert_eq!(classify_stdin_read(&Ok(42)), StdinRead::Line);
}

#[test]
fn stdin_error_is_retriable() {
    let err = std::io::Error::new(std::io::ErrorKind::Interrupted, "interrupted");
    assert_eq!(classify_stdin_read(&Err(err)), StdinRead::Error);
}

#[test]
fn exit_words_match_case_insensitively() {
    for word in [
        "exit", "Exit", "EXIT", "quit", "Quit", "QUIT", "/exit", "/quit", "q", "Q", "/q",
    ] {
        assert!(is_exit_word(word), "expected exit word: {}", word);
    }
}

#[test]
fn non_exit_words_do_not_exit() {
    for word in ["", "exi", "exit now", "/help", "quite", "/parallel 8"] {
        assert!(!is_exit_word(word), "unexpected exit word: {}", word);
    }
}

#[test]
fn role_swarm_mirrors_chat_fleet_one_to_one() {
    let roles = [
        AgentRole::Architect,
        AgentRole::Coder,
        AgentRole::Tester,
        AgentRole::Reviewer,
    ];
    let (swarm, ids) = build_role_swarm(&roles);
    assert_eq!(ids.len(), roles.len());
    for (i, id) in ids.iter().enumerate() {
        let agent = swarm.get_agent(id).expect("swarm agent exists");
        assert_eq!(agent.role, roles[i]);
        assert_eq!(agent.status, crate::swarm::AgentStatus::Idle);
    }
}

#[test]
fn parse_agent_role_recognizes_all_roles_and_rejects_unknown() {
    assert_eq!(parse_agent_role("architect"), Some(AgentRole::Architect));
    assert_eq!(parse_agent_role("  CODER "), Some(AgentRole::Coder));
    assert_eq!(parse_agent_role("tester"), Some(AgentRole::Tester));
    assert_eq!(parse_agent_role("reviewer"), Some(AgentRole::Reviewer));
    assert_eq!(parse_agent_role("documenter"), Some(AgentRole::Documenter));
    assert_eq!(parse_agent_role("devops"), Some(AgentRole::DevOps));
    assert_eq!(parse_agent_role("security"), Some(AgentRole::Security));
    assert_eq!(
        parse_agent_role("performance"),
        Some(AgentRole::Performance)
    );
    assert_eq!(
        parse_agent_role("visual-critic"),
        Some(AgentRole::VisualCritic)
    );
    assert_eq!(parse_agent_role("general"), Some(AgentRole::General));
    assert_eq!(parse_agent_role("unknown"), None);
    const {
        assert!(MAX_TOTAL_AGENTS >= MAX_CONCURRENT_AGENTS);
    };
}

struct ScriptedMultiChatSource {
    inputs: std::collections::VecDeque<MultiChatInputEvent>,
}

impl MultiChatInputSource for ScriptedMultiChatSource {
    fn next_input(&mut self) -> MultiChatInputEvent {
        self.inputs.pop_front().unwrap_or(MultiChatInputEvent::Eof)
    }
}

#[tokio::test]
async fn scripted_interactive_loops_handle_multiline_slash_and_unknown_commands() {
    let cfg = MultiAgentConfig {
        roles: vec![AgentRole::Architect],
        ..Default::default()
    };
    let core = Config {
        endpoint: "http://127.0.0.1:9/v1".to_string(),
        model: "mock-model".to_string(),
        ..Default::default()
    };

    // Unrecognized single-line slash command is rejected; multiline slash-prefixed
    // paste is NOT treated as an unknown command; `exit` terminates cleanly.
    // Note: we stop via `exit` after `/help`, `/bogus`, and a multiline `/api` check.
    assert!(crate::agent::interactive::looks_like_slash_command(
        "/bogus"
    ));
    assert!(!crate::agent::interactive::looks_like_slash_command(
        "/api/v1/users\nExplain 500"
    ));
    assert!(!crate::agent::interactive::looks_like_slash_command(
        "/Users/ivo/selfware/src/main.rs"
    ));

    let mut chat = MultiAgentChat::new(&core, cfg.clone()).unwrap();
    let mut source = ScriptedMultiChatSource {
        inputs: std::collections::VecDeque::from([
            MultiChatInputEvent::Line("/help".into()),
            MultiChatInputEvent::Line("/bogus".into()),
            MultiChatInputEvent::Interrupt,
            MultiChatInputEvent::Line("exit".into()),
        ]),
    };
    chat.interactive_with_source(&mut source).await.unwrap();

    let mut swarm_chat = MultiAgentChat::new(&core, cfg).unwrap();
    let (swarm, ids) = build_role_swarm(&swarm_chat.config.roles);
    let mut swarm_source = ScriptedMultiChatSource {
        inputs: std::collections::VecDeque::from([
            MultiChatInputEvent::Line("/help".into()),
            MultiChatInputEvent::Line("/bogus".into()),
            MultiChatInputEvent::Line("quit".into()),
        ]),
    };
    swarm_chat
        .interactive_swarm_with_source(swarm, ids, &mut swarm_source)
        .await
        .unwrap();
}

#[test]
fn editor_or_stdin_source_skips_editor_when_stdin_is_not_tty() {
    let source = EditorOrStdinSource::new_with_tty(false, "🤖 ", "🤖>");
    assert!(
        source.editor.is_none(),
        "non-TTY stdin must bypass SelfwareEditor and use stdin().read_line()"
    );
}

#[tokio::test]
async fn interactive_with_source_passes_multiline_subagent_and_orchestrate_to_llm() {
    use crate::testing::mock_api::{MockLlmServer, MockResponse};

    let server = MockLlmServer::builder()
        .with_default_response(MockResponse::Text("MULTICHAT_MULTILINE_OK".to_string()))
        .build()
        .await;

    let cfg = MultiAgentConfig {
        roles: vec![AgentRole::Architect],
        ..Default::default()
    };
    let core = Config {
        endpoint: format!("{}/v1", server.url()),
        model: "mock-model".to_string(),
        ..Default::default()
    };

    let mut chat = MultiAgentChat::new(&core, cfg.clone()).unwrap();
    chat.initialize_agents().await.unwrap();
    let initial_concurrency = chat.config.max_concurrency;
    let mut source = ScriptedMultiChatSource {
        inputs: std::collections::VecDeque::from([
            MultiChatInputEvent::Line("/subagent spawn Say hi\nline2\nline3\nline4".into()),
            MultiChatInputEvent::Line("/orchestrate task\nline2".into()),
            MultiChatInputEvent::Line("/add coder\nline2".into()),
            MultiChatInputEvent::Line("/parallel 16\nline2".into()),
            MultiChatInputEvent::Line("exit".into()),
        ]),
    };
    chat.interactive_with_source(&mut source).await.unwrap();
    assert_eq!(
        chat.agents.read().await.len(),
        1,
        "multiline /add paste must NOT add an agent"
    );
    assert_eq!(
        chat.config.max_concurrency, initial_concurrency,
        "multiline /parallel paste must NOT mutate concurrency"
    );
    assert!(
        chat.run_supervisor.list_detailed().await.is_empty(),
        "multiline /subagent spawn paste must NOT spawn a subagent"
    );

    let mut swarm_chat = MultiAgentChat::new(&core, cfg).unwrap();
    swarm_chat.initialize_agents().await.unwrap();
    let (swarm, ids) = build_role_swarm(&swarm_chat.config.roles);
    let mut swarm_source = ScriptedMultiChatSource {
        inputs: std::collections::VecDeque::from([
            MultiChatInputEvent::Line("/subagent spawn Say hi\nline2\nline3\nline4".into()),
            MultiChatInputEvent::Line("/orchestrate task\nline2".into()),
            MultiChatInputEvent::Line("/add coder\nline2".into()),
            MultiChatInputEvent::Line("/parallel 16\nline2".into()),
            MultiChatInputEvent::Line("exit".into()),
        ]),
    };
    swarm_chat
        .interactive_swarm_with_source(swarm, ids, &mut swarm_source)
        .await
        .unwrap();
    assert_eq!(
        swarm_chat.agents.read().await.len(),
        1,
        "multiline /add paste must NOT add an agent in swarm mode"
    );
    assert_eq!(
        swarm_chat.config.max_concurrency, initial_concurrency,
        "multiline /parallel paste must NOT mutate concurrency in swarm mode"
    );
    assert!(
        swarm_chat.run_supervisor.list_detailed().await.is_empty(),
        "multiline /subagent spawn paste must NOT spawn a subagent in swarm mode"
    );

    // `/orchestrate` slash handler bypasses task_references_workspace_artifact and
    // calls MockLlmServer directly; 0 requests proves multiline `/orchestrate` was
    // NOT intercepted as a slash command in either interactive or swarm mode.
    let bodies = server.captured_request_bodies().await;
    assert!(
        bodies.is_empty(),
        "multiline /orchestrate paste was unexpectedly intercepted as /orchestrate slash command: {bodies:?}"
    );

    server.stop().await;
}
