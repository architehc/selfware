use super::*;

#[test]
fn assign_task_refuses_partial_role_staffing_and_keeps_agents_idle() {
    let mut swarm = Swarm::new();
    let coder_id = swarm.add_agent(Agent::new("Cody", AgentRole::Coder));
    // Missing AgentRole::Tester!
    let task = SwarmTask::new("Implement and test")
        .with_role(AgentRole::Coder)
        .with_role(AgentRole::Tester);
    let task_id = task.id.clone();
    swarm.queue_task(task).unwrap();

    let assigned = swarm.assign_task(&task_id);
    assert!(
        assigned.is_empty(),
        "partially staffed task must not assign a subset of required_roles"
    );
    assert_eq!(
        swarm.get_agent(&coder_id).unwrap().status,
        AgentStatus::Idle,
        "candidate for satisfied role must stay Idle when sibling role is unstaffed"
    );
    let stored = swarm.get_task(&task_id).unwrap();
    assert_eq!(stored.status, TaskStatus::Pending);
    assert!(stored.assigned_agents.is_empty());

    // Duplicate role slots also require two distinct idle agents.
    let dup_task = SwarmTask::new("Pair code")
        .with_role(AgentRole::Coder)
        .with_role(AgentRole::Coder);
    let dup_id = dup_task.id.clone();
    swarm.queue_task(dup_task).unwrap();
    assert!(swarm.assign_task(&dup_id).is_empty());
    assert_eq!(swarm.get_task(&dup_id).unwrap().status, TaskStatus::Pending);

    // Once the missing Tester joins, full staffing succeeds.
    let tester_id = swarm.add_agent(Agent::new("Tessa", AgentRole::Tester));
    let assigned_full = swarm.assign_task(&task_id);
    assert_eq!(assigned_full.len(), 2);
    assert!(assigned_full.contains(&coder_id));
    assert!(assigned_full.contains(&tester_id));
    assert_eq!(
        swarm.get_task(&task_id).unwrap().status,
        TaskStatus::InProgress
    );
}

#[test]
fn complete_task_marks_understaffed_task_partial_not_completed() {
    let mut swarm = Swarm::new();
    let coder_id = swarm.add_agent(Agent::new("Cody", AgentRole::Coder));
    let mut task = SwarmTask::new("Understaffed manual task")
        .with_role(AgentRole::Coder)
        .with_role(AgentRole::Reviewer);
    let task_id = task.id.clone();
    // Simulate a caller/deserialized state with fewer assigned_agents than required_roles.
    task.assigned_agents = vec![coder_id.clone()];
    task.status = TaskStatus::InProgress;
    swarm.active_tasks.insert(task_id.clone(), task);

    swarm.complete_task(&task_id, &coder_id, "implemented", true);

    let settled = swarm.get_task(&task_id).unwrap();
    assert_eq!(
        settled.status,
        TaskStatus::Partial,
        "task missing required roles must settle as Partial, never Completed"
    );
}
