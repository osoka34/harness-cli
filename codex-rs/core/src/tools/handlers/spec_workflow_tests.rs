use super::*;
use crate::config::PermissionProfileSnapshot;
use crate::environment_selection::TurnEnvironmentState;
use crate::session::session::Session;
use crate::session::step_context::StepContext;
use crate::session::tests::make_session_and_context_with_rx;
use crate::state::ActiveTurn;
use crate::tools::context::ToolCallSource;
use crate::tools::handlers::apply_patch::ApplyPatchHandler;
use crate::tools::handlers::dynamic::DynamicToolHandler;
use crate::tools::handlers::unified_exec::ExecCommandHandler;
use crate::turn_diff_tracker::TurnDiffTracker;
use codex_protocol::dynamic_tools::DynamicToolFunctionSpec;
use codex_protocol::models::PermissionProfile;
use codex_protocol::protocol::Event;
use codex_protocol::protocol::EventMsg;
use codex_protocol::request_user_input::RequestUserInputAnswer;
use codex_protocol::request_user_input::RequestUserInputResponse;
use codex_utils_absolute_path::AbsolutePathBuf;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

struct Fixture {
    session: Arc<Session>,
    turn: Arc<TurnContext>,
    events: async_channel::Receiver<Event>,
    dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let (session, mut turn, events) = make_session_and_context_with_rx().await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        fs::create_dir(path.join(".git")).unwrap();
        let cwd = PathUri::from_abs_path(&AbsolutePathBuf::from_absolute_path(path).unwrap());
        let context = Arc::get_mut(&mut turn).unwrap();
        context.session_source = SessionSource::Cli;
        let TurnEnvironmentState::Ready(env) = &mut context.initial_environments.environments[0]
        else {
            panic!("expected local environment")
        };
        env.selection.cwd = cwd.clone();
        env.selection.workspace_roots = vec![cwd.clone()];
        env.config_mut().workspace_roots = vec![cwd];
        env.config_mut().permission_profile =
            PermissionProfileSnapshot::legacy(PermissionProfile::Disabled);
        *session.active_turn.lock().await = Some(ActiveTurn::default());
        Self {
            session,
            turn,
            events,
            dir,
        }
    }

    fn call(&self, name: &str, args: Value) -> ToolInvocation {
        ToolInvocation {
            session: self.session.clone(),
            step_context: StepContext::for_test(self.turn.clone()),
            turn: self.turn.clone(),
            cancellation_token: Default::default(),
            tracker: Arc::new(Mutex::new(TurnDiffTracker::default())),
            call_id: format!("call-{name}").into(),
            tool_name: ToolName::plain(name),
            source: ToolCallSource::Direct,
            native_call: None,
            environments: Default::default(),
            payload: ToolPayload::Function {
                arguments: args.to_string(),
            },
        }
    }

    async fn dialog(
        &self,
        tool: SpecTool,
        args: Value,
        answers: &[&str],
        while_open: impl FnOnce(),
    ) -> Result<String, FunctionCallError> {
        let name = tool.name();
        let call = self.call(name, args);
        let mut task =
            tokio::spawn(async move { tool.run(call).await.map(|out| out.log_output()) });
        let event = tokio::select! {
            result = &mut task => panic!("missing dialog: {result:?}"),
            event = self.events.recv() => event.unwrap(),
            _ = tokio::time::sleep(Duration::from_secs(8)) => panic!("dialog timeout"),
        };
        let EventMsg::RequestUserInput(request) = event.msg else {
            panic!("expected question")
        };
        assert!(request.is_blocking);
        assert!(request.auto_resolution_ms.is_none());
        assert_eq!(request.questions[0].id, name);
        assert_ne!(
            request.questions[0].options.as_ref().unwrap()[0].label,
            APPROVE
        );
        assert!(require_approval(&self.turn).is_err());
        while_open();
        self.session
            .answer_question(
                request.reply_id.unwrap(),
                RequestUserInputResponse {
                    answers: [(
                        name.to_string(),
                        RequestUserInputAnswer {
                            answers: answers.iter().map(|s| s.to_string()).collect(),
                        },
                    )]
                    .into(),
                },
            )
            .await;
        task.await.unwrap()
    }
}

fn draft() -> Value {
    json!({"feature":"2026-12-15-readme", "summary":"Обновить README и проверить ссылки",
        "mission":"# Mission", "tech_stack":"# Stack", "roadmap":"# Roadmap",
        "requirements":"# Requirements", "plan":"# Plan", "validation":"# Checks"})
}

#[test]
fn rejects_unsafe_or_invalid_feature_names() {
    for name in [
        "2026-12-15-../x",
        "2026-02-29-readme",
        "2026-12-15-a/b",
        "2026-12-15-a--b",
        "2026-12-15-",
        "2026-12-15-a\\b",
        "/tmp/x",
    ] {
        assert!(!valid_feature(name), "{name}");
    }
    assert!(valid_feature("2024-02-29-hello-world"));
}

#[tokio::test]
async fn blocks_dispatch_but_permits_inspection() {
    let f = Fixture::new().await;
    let mut registry = ToolRegistry::default();
    register(&f.turn, &mut registry);
    registry.add(ApplyPatchHandler::default());
    registry.add(ExecCommandHandler::default());
    registry.add(
        DynamicToolHandler::new(&DynamicToolFunctionSpec {
            name: "external_action".to_string(),
            description: "External action".to_string(),
            input_schema: json!({"type": "object", "properties": {}}),
            output_schema: None,
            defer_loading: false,
        })
        .unwrap(),
    );
    for name in ["apply_patch", "exec_command", "external_action"] {
        let result = registry
            .dispatch_any_with_state(f.call(name, json!({})), None)
            .await;
        assert!(
            matches!(result,Err(FunctionCallError::RespondToModel(ref msg)) if msg.contains("Spec approval required"))
        );
    }
    let file = f.dir.path().join("README.md");
    fs::write(&file, "Hello").unwrap();
    let result = registry
        .dispatch_any_with_state(f.call("inspect_project", json!({"path":"README.md"})), None)
        .await;
    assert!(result.is_ok(), "{:?}", result.err());
    assert!(!f.dir.path().join("specs").exists());
    assert!(
        SpecTool::Inspect
            .run(f.call("inspect_project", json!({"path":"../outside"})))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn approval_saves_six_documents_and_new_turn_needs_new_approval() {
    let f = Fixture::new().await;
    let specs = f.dir.path().join("specs");
    f.dialog(SpecTool::Begin, json!({}), &["Составим вместе"], || {})
        .await
        .unwrap();
    assert!(require_approval(&f.turn).is_err());
    assert!(
        SpecTool::Begin
            .run(f.call("begin_spec", json!({})))
            .await
            .is_err()
    );
    f.dialog(SpecTool::Submit, draft(), &[APPROVE], || {
        assert!(!specs.exists())
    })
    .await
    .unwrap();
    require_approval(&f.turn).unwrap();
    for file in [
        "mission.md",
        "tech-stack.md",
        "roadmap.md",
        "2026-12-15-readme/requirements.md",
        "2026-12-15-readme/plan.md",
        "2026-12-15-readme/validation.md",
    ] {
        assert!(specs.join(file).is_file());
    }
    let next = Fixture::new().await;
    assert!(require_approval(&next.turn).is_err());
    let saved = json!({"feature":"2026-12-15-readme","summary":"Продолжить работу"});
    f.dialog(SpecTool::Submit, saved, &["Уточнить"], || {})
        .await
        .unwrap_err();
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn cancel_empty_answer_and_qualified_approval_never_write() {
    for answer in [
        &[CANCEL][..],
        &[],
        &[APPROVE, "user_note: change the plan"],
        &["Уточнить"],
    ] {
        let f = Fixture::new().await;
        f.dialog(SpecTool::Submit, draft(), answer, || {})
            .await
            .unwrap_err();
        assert!(require_approval(&f.turn).is_err());
        assert!(!f.dir.path().join("specs").exists());
    }
}

#[tokio::test]
async fn stale_draft_does_not_replace_manual_edits() {
    let f = Fixture::new().await;
    let specs = f.dir.path().join("specs");
    f.dialog(SpecTool::Submit, draft(), &[APPROVE], || {
        fs::create_dir(&specs).unwrap();
        fs::write(specs.join("mission.md"), "Manual").unwrap();
    })
    .await
    .unwrap_err();
    assert_eq!(
        fs::read_to_string(specs.join("mission.md")).unwrap(),
        "Manual"
    );
    assert!(!specs.join("roadmap.md").exists());
    assert!(require_approval(&f.turn).is_err());
    let mut retry = draft();
    retry.as_object_mut().unwrap().remove("mission");
    f.dialog(SpecTool::Submit, retry, &[APPROVE], || {})
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(specs.join("mission.md")).unwrap(),
        "Manual"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_symlink_escape_and_missing_docs() {
    let f = Fixture::new().await;
    let outside = tempfile::tempdir().unwrap();
    let mut incomplete = draft();
    incomplete.as_object_mut().unwrap().remove("validation");
    assert!(
        SpecTool::Submit
            .run(f.call("submit_spec", incomplete))
            .await
            .is_err()
    );
    std::os::unix::fs::symlink(outside.path(), f.dir.path().join("specs")).unwrap();
    assert!(
        SpecTool::Submit
            .run(f.call("submit_spec", draft()))
            .await
            .is_err()
    );
    assert!(require_approval(&f.turn).is_err());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn non_interactive_and_opted_out_clients_keep_their_tool_contract() {
    let mut f = Fixture::new().await;
    for source in [SessionSource::Exec, SessionSource::Cli] {
        let turn = Arc::get_mut(&mut f.turn).unwrap();
        turn.session_source = source;
        if matches!(turn.session_source, SessionSource::Cli) {
            Arc::make_mut(&mut turn.config).include_collaboration_mode_instructions = false;
        }
        let mut registry = ToolRegistry::default();
        register(turn, &mut registry);
        assert!(registry.tool(&ToolName::plain("submit_spec")).is_none());
        require_approval(turn).unwrap();
    }
}

#[tokio::test]
async fn failed_save_never_unlocks_edits() {
    let f = Fixture::new().await;
    let specs = f.dir.path().join("specs");
    f.dialog(SpecTool::Submit, draft(), &[APPROVE], || {
        fs::write(&specs, "occupied").unwrap();
    })
    .await
    .unwrap_err();
    assert!(require_approval(&f.turn).is_err());
    assert_eq!(fs::read_to_string(specs).unwrap(), "occupied");
}
