use super::*;
use crate::environment_selection::EnvironmentConfigOrigin;
use crate::session::tests::make_session_and_context;
use crate::session::tests::make_session_and_context_with_rx;
use codex_protocol::models::PermissionProfile;
use codex_protocol::permissions::NetworkSandboxPolicy;
use codex_protocol::protocol::EnvironmentConfigState;
use codex_protocol::protocol::SessionSource;
use pretty_assertions::assert_eq;

fn add_owner(turn: &mut TurnContext, profile: PermissionProfile) {
    turn.session_source = SessionSource::Cli;
    let environments = &mut turn.initial_environments.environments;
    let TurnEnvironmentState::Ready(mut owner) = environments[0].clone() else {
        panic!("expected ready executor");
    };
    owner.config_origin = EnvironmentConfigOrigin::Owner;
    owner.selection.environment_id = "other".into();
    owner.config_mut().permission_profile = PermissionProfileSnapshot::legacy(profile);
    environments.push(TurnEnvironmentState::Ready(owner));
}

#[tokio::test]
async fn review_restricts_both_thread_defaults_and_owner_requests_without_mutating_parent() {
    let (_session, mut turn) = make_session_and_context().await;
    let writable = PermissionProfile::workspace_write();
    add_owner(&mut turn, writable.clone());
    let mut permissions = turn.config.permissions.clone();
    permissions
        .set_permission_profile(PermissionProfile::Disabled)
        .unwrap();
    let snapshot = review_environments(&turn, &mut permissions).unwrap();
    assert_eq!(
        permissions
            .permission_profile()
            .intersect_with_read_only()
            .as_ref(),
        Some(permissions.permission_profile())
    );
    let expected = writable.intersect_with_read_only().unwrap();
    let parent = turn
        .initial_environments
        .resolve_env(Some("other"))
        .unwrap();
    assert_eq!(parent.permission_profile(), &writable);
    let child = snapshot.resolve_env(Some("other")).unwrap();
    assert_eq!(child.permission_profile(), &expected);
    let requests = snapshot.to_selections();
    let EnvironmentConfigState::Ready(config) = &requests[1].config else {
        panic!("owner policy must survive delegate startup");
    };
    assert_eq!(config.permission_profile.permission_profile(), &expected);
}

#[tokio::test]
async fn review_reports_incomplete_before_starting_with_an_external_executor() {
    let (session, mut turn, events) = make_session_and_context_with_rx().await;
    add_owner(
        Arc::get_mut(&mut turn).unwrap(),
        PermissionProfile::External {
            network: NetworkSandboxPolicy::Restricted,
        },
    );
    Arc::new(ReviewTask::new())
        .run(session, turn, vec![], CancellationToken::new())
        .await
        .unwrap();
    let report = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event.msg {
            EventMsg::ExitedReviewMode(exit) => exit.review_output,
            _ => None,
        })
        .expect("expected a review result");
    assert_eq!(report.overall_correctness, "review incomplete");
    assert!(report.overall_explanation.contains("other"));
}

#[tokio::test]
async fn review_does_not_drop_unavailable_executors_from_the_selection() {
    let (_session, mut turn) = make_session_and_context().await;
    add_owner(&mut turn, PermissionProfile::read_only());
    let mut selection = turn.initial_environments.environments[1]
        .selection()
        .clone();
    selection.config = EnvironmentConfigState::Pending;
    turn.initial_environments.environments[1] = TurnEnvironmentState::Failed {
        selection,
        required_skills: vec![],
        error: "startup failed".into(),
    };
    let mut permissions = turn.config.permissions.clone();
    assert!(review_environments(&turn, &mut permissions).is_err());
    turn.session_source = SessionSource::Exec;
    let snapshot = review_environments(&turn, &mut permissions).unwrap();
    assert_eq!(snapshot.environments.len(), 2);
}
