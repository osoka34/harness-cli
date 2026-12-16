use super::*;
use crate::config::PermissionProfileSnapshot;
use crate::environment_selection::TurnEnvironmentState;
use crate::session::session::Session;
use crate::session::step_context::StepContext;
use crate::session::tests::make_session_and_context_with_rx;
use crate::session::tests::update_selected_settings_for_test;
use crate::session::tests::update_turn_settings_for_test;
use crate::state::ActiveTurn;
use crate::tools::code_mode::CodeModeExecuteHandler;
use crate::tools::code_mode::CodeModeWaitHandler;
use crate::tools::code_mode::execute_spec::create_code_mode_tool;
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
use tokio::sync::Mutex;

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
        self.answer_dialog(
            name,
            async move { tool.run(call).await.map(|out| out.log_output()) },
            answers,
            while_open,
        )
        .await
    }

    async fn answer_dialog(
        &self,
        name: &str,
        operation: impl Future<Output = Result<String, FunctionCallError>>,
        answers: &[&str],
        while_open: impl FnOnce(),
    ) -> Result<String, FunctionCallError> {
        tokio::pin!(operation);
        let event = tokio::select! {
            result = &mut operation => panic!("missing dialog: {result:?}"),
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
        operation.await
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
    let mut patch = f.call("apply_patch", json!({}));
    patch.payload = ToolPayload::Custom {
        input: "*** Begin Patch\n*** Add File: early.txt\n+early\n*** End Patch".into(),
    };
    let result = f
        .answer_dialog(
            "begin_spec",
            async {
                registry
                    .dispatch_any_with_state(patch, None)
                    .await
                    .map(|out| out.result.log_output())
            },
            &["Составим вместе"],
            || assert!(!f.dir.path().join("early.txt").exists()),
        )
        .await;
    assert!(
        matches!(result, Err(FunctionCallError::RespondToModel(ref msg)) if msg.contains("Составим вместе"))
    );
    assert!(!f.dir.path().join("early.txt").exists());
    assert_eq!(f.lookup().await["active_task"]["source"], "Составим вместе");
    for name in ["apply_patch", "exec_command", "external_action"] {
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            registry.dispatch_any_with_state(f.call(name, json!({})), None),
        )
        .await
        .expect("must not prompt twice");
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
async fn parallel_writes_ask_once_and_cancellation_blocks_retries() {
    let f = Fixture::new().await;
    let mut registry = ToolRegistry::default();
    registry.add(ExecCommandHandler::default());
    let dispatch = |id: &str| {
        let mut call = f.call("exec_command", json!({"cmd":"echo early > early.txt"}));
        call.call_id = id.to_string().into();
        registry.dispatch_any_with_state(call, None)
    };
    let mut first = std::pin::pin!(dispatch("first"));
    let event = tokio::select! {
        _ = &mut first => panic!("missing interview"),
        event = f.events.recv() => event.unwrap(),
        _ = tokio::time::sleep(Duration::from_secs(8)) => panic!("dialog timeout"),
    };
    let EventMsg::RequestUserInput(request) = event.msg else {
        panic!("expected start question")
    };
    assert_eq!(request.call_id, "first");
    assert_eq!(request.questions[0].id, "begin_spec");
    assert!(
        tokio::time::timeout(Duration::from_secs(2), dispatch("second"))
            .await
            .unwrap()
            .is_err()
    );
    f.session
        .answer_question(
            request.reply_id.unwrap(),
            RequestUserInputResponse {
                answers: [(
                    "begin_spec".into(),
                    RequestUserInputAnswer {
                        answers: vec![CANCEL.into()],
                    },
                )]
                .into(),
            },
        )
        .await;
    assert!(
        matches!(first.await, Err(FunctionCallError::RespondToModel(msg)) if msg.contains("Cancelled"))
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(2), dispatch("retry"))
            .await
            .unwrap()
            .is_err()
    );
    assert!(f.events.is_empty());
    assert!(f.lookup().await["active_task"].is_null());
    assert!(!f.dir.path().join("early.txt").exists());
    assert!(!f.dir.path().join("specs").exists());
}

#[tokio::test]
async fn inspection_plan_and_resumable_work_do_not_start_interviews() {
    let mut f = Fixture::new().await;
    let mut registry = ToolRegistry::default();
    registry.add(ExecCommandHandler::default());
    async fn blocked(f: &Fixture, registry: &ToolRegistry, cmd: &str) {
        let call = f.call("exec_command", json!({"cmd":cmd}));
        assert!(
            tokio::time::timeout(
                Duration::from_secs(2),
                registry.dispatch_any_with_state(call, None)
            )
            .await
            .unwrap()
            .is_err()
        );
        assert!(f.events.is_empty());
    }
    blocked(&f, &registry, "git status && git diff").await;
    blocked(&f, &registry, "cat README.md").await;
    let args = f.approve().await;
    f.next_turn();
    blocked(&f, &registry, "touch early.txt").await;
    f.run(SpecTool::Continue, args).await.unwrap();
    require_approval(&f.turn).unwrap();
    let mut plan = Fixture::new().await;
    update_turn_settings_for_test(Arc::get_mut(&mut plan.turn).unwrap(), |settings| {
        update_selected_settings_for_test(settings, |selected| {
            selected.collaboration_mode.mode = ModeKind::Plan;
        });
    });
    blocked(&plan, &registry, "touch early.txt").await;
}

#[tokio::test]
async fn approval_saves_eight_documents_and_fresh_chat_starts_locked() {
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
        "decisions.md",
        "2026-12-15-readme/decisions.md",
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
    let ctx = f.lookup().await;
    assert_eq!(ctx["active_task"]["stage"], "draft");
    assert_eq!(ctx["active_task"]["draft"]["mission"], "# Mission");
    let mut retry = draft();
    retry.as_object_mut().unwrap().remove("mission");
    f.dialog(SpecTool::Submit, retry, &[APPROVE], || {})
        .await
        .unwrap();
    assert_eq!(
        f.lookup().await["active_task"]["task_id"],
        ctx["active_task"]["task_id"]
    );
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
    let ctx = f.lookup().await;
    assert!(ctx["documents_error"].is_string());
    assert_eq!(ctx["active_task"]["draft"]["plan"], "# Plan");
    assert!(f.run(SpecTool::Submit, json!({})).await.is_err());
    assert_eq!(f.lookup().await["active_task"], ctx["active_task"]);
}

impl Fixture {
    // Real turns get a fresh extension store, even in the same live session.
    fn next_turn(&mut self) {
        let turn = Arc::get_mut(&mut self.turn).unwrap();
        let skills = turn.skills_snapshot();
        turn.sub_id = uuid::Uuid::new_v4().to_string();
        turn.extension_data =
            Arc::new(codex_extension_api::ExtensionData::new(turn.sub_id.clone()));
        turn.extension_data.insert_arc(skills);
    }

    async fn run(&self, tool: SpecTool, args: Value) -> Result<String, FunctionCallError> {
        tool.run(self.call(tool.name(), args))
            .await
            .map(|out| out.log_output())
    }

    async fn lookup(&self) -> Value {
        serde_json::from_str(&self.run(SpecTool::Context, json!({})).await.unwrap()).unwrap()
    }

    async fn approve(&self) -> Value {
        self.dialog(SpecTool::Submit, draft(), &[APPROVE], || {})
            .await
            .unwrap();
        let ctx = self.lookup().await;
        assert_eq!(ctx["active_task"]["stage"], "approved");
        json!({"task_id":ctx["active_task"]["task_id"],"feature":ctx["active_task"]["feature"]})
    }
}

#[tokio::test]
async fn interview_and_draft_survive_followups_without_repeating_the_dialog() {
    let mut f = Fixture::new().await;
    f.dialog(SpecTool::Begin, json!({}), &["Составим вместе"], || {})
        .await
        .unwrap();
    f.next_turn();
    let interview = f.lookup().await;
    let id = &interview["active_task"]["task_id"];
    assert!(id.is_string());
    assert_eq!(interview["active_task"]["source"], "Составим вместе");
    assert!(f.run(SpecTool::Begin, json!({})).await.is_err());
    f.dialog(
        SpecTool::Submit,
        draft(),
        &["Уточнить", "user_note: example"],
        || {},
    )
    .await
    .unwrap_err();
    f.next_turn();
    let revision = f.lookup().await;
    assert_eq!(revision["active_task"]["task_id"], *id);
    assert_eq!(revision["active_task"]["stage"], "draft");
    assert_eq!(
        revision["active_task"]["draft"]["requirements"],
        "# Requirements"
    );
    assert_eq!(
        revision["active_task"]["feedback"],
        "Уточнить\nuser_note: example"
    );
    assert!(!f.dir.path().join("specs").exists());
    assert!(require_approval(&f.turn).is_err());
    let approved = f.approve().await;
    assert_eq!(approved["task_id"], *id);
}

#[tokio::test]
async fn draft_pages_recover_unsaved_text_and_feedback_within_the_serialized_budget() {
    let mut f = Fixture::new().await;
    let mut proposal = draft();
    let requirements = "案🧪\n\"\\".repeat(1500);
    let note = "Обсудить\t🧪".repeat(900);
    proposal["requirements"] = json!(requirements);
    f.dialog(SpecTool::Submit, proposal, &["Уточнить", &note], || {})
        .await
        .unwrap_err();
    f.next_turn();
    update_turn_settings_for_test(Arc::get_mut(&mut f.turn).unwrap(), |settings| {
        Arc::make_mut(&mut settings.model_info).truncation_policy =
            codex_protocol::openai_models::TruncationPolicyConfig::bytes(4096);
    });
    let ctx = f.lookup().await;
    let task = &ctx["active_task"];
    assert_eq!(
        task["truncated_fields"],
        json!(["requirements", "feedback"])
    );
    // The full draft must also be readable if document discovery fails.
    fs::write(f.dir.path().join("specs"), "occupied").unwrap();
    let fallback = f.lookup().await;
    assert!(fallback["documents_error"].is_string());
    assert_eq!(fallback["active_task"]["task_id"], task["task_id"]);
    for (field, expected) in [
        ("requirements", requirements),
        ("feedback", format!("Уточнить\n{note}")),
    ] {
        let mut recovered = String::new();
        let mut offset = 0;
        loop {
            let output = f
                .run(
                    SpecTool::Context,
                    json!({"draft_field":field, "offset":offset}),
                )
                .await
                .unwrap();
            assert!(output.len() <= 4096);
            let page: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(page["task_id"], task["task_id"]);
            assert_eq!(page["offset"], offset);
            recovered.push_str(page["text"].as_str().unwrap());
            if page["next_offset"].is_null() {
                break;
            }
            assert_eq!(page["next_offset"], recovered.len());
            assert!(recovered.len() > offset);
            offset = recovered.len();
        }
        assert!(offset > 0);
        assert_eq!(recovered, expected);
    }
    for args in [
        json!({"offset":0}),
        json!({"draft_field":"unknown"}),
        json!({"draft_field":"requirements","offset":1}),
        json!({"draft_field":"requirements","offset":999999}),
        json!({"draft_field":"feedback","feature":task["feature"]}),
        json!({"draft_field":"feedback","resume":true}),
    ] {
        assert!(f.run(SpecTool::Context, args).await.is_err());
    }
    assert!(require_approval(&f.turn).is_err());
    assert_eq!(
        fs::read_to_string(f.dir.path().join("specs")).unwrap(),
        "occupied"
    );
}

#[tokio::test]
async fn same_scope_resumes_after_progress_but_finish_revokes_the_grant() {
    let mut f = Fixture::new().await;
    let args = f.approve().await;
    f.next_turn();
    assert!(require_approval(&f.turn).is_err());
    fs::write(
        f.dir.path().join("specs/2026-12-15-readme/plan.md"),
        "Next step",
    )
    .unwrap();
    let ctx = f.lookup().await;
    assert_eq!(ctx["selected_feature"], args["feature"]);
    assert_eq!(ctx["documents"]["2026-12-15-readme/plan.md"], "Next step");
    assert!(require_approval(&f.turn).is_err());
    f.run(SpecTool::Continue, args.clone()).await.unwrap();
    require_approval(&f.turn).unwrap();
    assert!(f.events.is_empty());
    f.run(SpecTool::Finish, json!({"task_id":args["task_id"]}))
        .await
        .unwrap();
    assert!(require_approval(&f.turn).is_err());
    f.next_turn();
    assert!(f.lookup().await["active_task"].is_null());
    assert!(f.run(SpecTool::Continue, args).await.is_err());
}

#[tokio::test]
async fn new_work_cannot_reuse_previous_approval() {
    let mut f = Fixture::new().await;
    let args = f.approve().await;
    f.next_turn();
    for invalid in [
        json!({"task_id":args["task_id"], "feature":"2026-12-16-other"}),
        json!({"task_id":uuid::Uuid::new_v4(), "feature":args["feature"]}),
    ] {
        assert!(f.run(SpecTool::Continue, invalid).await.is_err());
        assert!(require_approval(&f.turn).is_err());
    }
    f.dialog(SpecTool::Begin, json!({}), &["Напишу сам"], || {})
        .await
        .unwrap();
    f.next_turn();
    assert_ne!(f.lookup().await["active_task"]["task_id"], args["task_id"]);
    assert!(f.run(SpecTool::Continue, args).await.is_err());
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn edited_requirements_and_missing_documents_invalidate_the_approval() {
    for name in ["requirements.md", "validation.md", "decisions.md"] {
        let mut f = Fixture::new().await;
        let args = f.approve().await;
        f.next_turn();
        let path = f.dir.path().join("specs/2026-12-15-readme").join(name);
        let original = fs::read(&path).unwrap();
        if name == "requirements.md" {
            fs::write(&path, "Changed scope").unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        assert!(f.run(SpecTool::Continue, args.clone()).await.is_err());
        assert!(require_approval(&f.turn).is_err());
        fs::write(path, original).unwrap();
        assert!(f.run(SpecTool::Continue, args).await.is_err());
    }
}

#[tokio::test]
async fn new_chat_recovers_the_roadmap_and_plan_but_never_an_approval() {
    let mut f = Fixture::new().await;
    let args = f.approve().await;
    f.next_turn();
    let (session, _, events) = make_session_and_context_with_rx().await;
    f.session = session;
    f.events = events;
    let ctx = f.lookup().await;
    assert!(ctx["active_task"].is_null());
    assert_eq!(ctx["selected_feature"], args["feature"]);
    assert_eq!(ctx["documents"]["roadmap.md"], "# Roadmap");
    assert_eq!(ctx["documents"]["2026-12-15-readme/plan.md"], "# Plan");
    assert!(f.run(SpecTool::Continue, args.clone()).await.is_err());
    assert!(require_approval(&f.turn).is_err());
    fs::create_dir(f.dir.path().join("specs/2026-12-16-other")).unwrap();
    let ctx = f.lookup().await;
    assert_eq!(ctx["total_folders"], 2);
    assert!(ctx["selected_feature"].is_null());
    let selected = f
        .run(SpecTool::Context, json!({"feature":args["feature"]}))
        .await
        .unwrap();
    assert!(selected.contains("# Requirements"));
    assert!(
        f.run(SpecTool::Context, json!({"feature":"../hidden"}))
            .await
            .is_err()
    );
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn serialized_context_fits_the_model_budget_without_splicing_documents() {
    let f = Fixture::new().await;
    let feature = "2026-12-15-export";
    let specs = f.dir.path().join("specs");
    fs::create_dir_all(specs.join(feature)).unwrap();
    for file in memory::spec_files(Some(feature)) {
        let body = format!("{}\n{}\n{}", file.key, "案\n\"".repeat(2000), file.key);
        fs::write(specs.join(file.path), body).unwrap();
    }
    let env = f.turn.initial_environments.resolve_env(None).unwrap();
    let project = Project::resolve(env, project_root(env).await.unwrap())
        .await
        .unwrap();
    let args = memory::Lookup {
        feature: Some(feature.into()),
        ..Default::default()
    };
    let output = memory::context(None, env, &project, &args, 10_000)
        .await
        .unwrap();
    assert!(output.len() <= 10_000);
    let ctx: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(ctx["documents"].as_object().unwrap().len(), 8);
    assert_eq!(ctx["truncated"].as_array().unwrap().len(), 8);
    for file in memory::spec_files(Some(feature)) {
        let excerpt = ctx["documents"][&file.path].as_str().unwrap();
        if file.empty_log.is_none() {
            assert!(excerpt.starts_with(file.key));
        }
        if !matches!(file.key, "mission" | "tech_stack") {
            assert!(excerpt.ends_with(file.key));
        }
    }
}

#[tokio::test]
async fn restoring_a_folder_keeps_live_progress_but_needs_fresh_approval() {
    let mut f = Fixture::new().await;
    let specs = f.dir.path().join("specs");
    let feature = "2026-12-15-export";
    let folder = specs.join(feature);
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir(specs.join("2026-12-16-other")).unwrap();
    let long = format!("# Export\n{}\nNext step — CSV headers", "案".repeat(2200));
    fs::write(folder.join("requirements.md"), "Export checked rows").unwrap();
    fs::write(
        folder.join("decisions.md"),
        format!("{long}\nD003 — user choice"),
    )
    .unwrap();
    fs::write(specs.join("roadmap.md"), &long).unwrap();
    fs::write(folder.join("plan.md"), &long).unwrap();
    fs::write(folder.join("validation.md"), &long).unwrap();
    assert!(f.lookup().await["selected_feature"].is_null());
    let select = json!({"feature":feature, "resume":true});
    let result = f.run(SpecTool::Context, select.clone()).await.unwrap();
    let ctx: Value = serde_json::from_str(&result).unwrap();
    let task = &ctx["active_task"];
    assert_eq!(task["stage"], "restored");
    assert_eq!(task["feature"], feature);
    assert_eq!(
        ctx["missing"],
        json!(["mission", "tech_stack", "project_decisions"])
    );
    for path in [
        "roadmap.md",
        "2026-12-15-export/plan.md",
        "2026-12-15-export/validation.md",
    ] {
        let body = ctx["documents"][path].as_str().unwrap();
        assert!(body.starts_with("# Export"));
        assert!(body.ends_with("CSV headers"));
        assert!(ctx["truncated"].as_array().unwrap().contains(&json!(path)));
    }
    assert!(
        ctx["documents"]["2026-12-15-export/decisions.md"]
            .as_str()
            .unwrap()
            .ends_with("D003 — user choice")
    );
    fs::write(folder.join("plan.md"), "Manual update").unwrap();
    f.next_turn();
    let lookup = f.lookup().await;
    assert_eq!(lookup["active_task"], *task);
    assert_eq!(lookup["selected_feature"], feature);
    assert_eq!(
        lookup["documents"]["2026-12-15-export/plan.md"],
        "Manual update"
    );
    let review = review::ReviewSpec::prepare(&f.session, &f.turn).await;
    assert!(!review.needs_draft());
    assert!(review.context.unwrap().contains("Export checked rows"));
    let args = json!({"feature":feature,"task_id":task["task_id"]});
    assert!(f.run(SpecTool::Continue, args).await.is_err());
    assert!(f.run(SpecTool::Begin, json!({})).await.is_err());
    assert!(require_approval(&f.turn).is_err());
    assert!(f.events.is_empty());
    assert!(!specs.join("mission.md").exists());
    let proposal = json!({"feature":feature,"summary":"Finish CSV","mission":"# Mission","tech_stack":"# Stack"});
    f.dialog(SpecTool::Submit, proposal, &[APPROVE], || {})
        .await
        .unwrap();
    assert_eq!(f.lookup().await["active_task"]["task_id"], task["task_id"]);
    assert_eq!(
        fs::read_to_string(folder.join("plan.md")).unwrap(),
        "Manual update"
    );
    require_approval(&f.turn).unwrap();
    assert!(f.run(SpecTool::Context, select).await.is_err());
    assert_eq!(f.lookup().await["active_task"]["stage"], "approved");
}

#[tokio::test]
async fn restore_requires_an_explicit_saved_spec_and_does_not_replace_an_interview() {
    let f = Fixture::new().await;
    let feature = "2026-12-15-export";
    let folder = f.dir.path().join("specs").join(feature);
    let select = json!({"feature":feature,"resume":true});
    assert!(f.run(SpecTool::Context, select.clone()).await.is_err());
    fs::create_dir_all(&folder).unwrap();
    assert!(f.run(SpecTool::Context, select.clone()).await.is_err());
    fs::write(folder.join("requirements.md"), "  \n").unwrap();
    assert!(f.run(SpecTool::Context, select.clone()).await.is_err());
    fs::write(folder.join("requirements.md"), "Export").unwrap();
    assert!(
        f.run(SpecTool::Context, json!({"resume":true}))
            .await
            .is_err()
    );
    assert!(f.lookup().await["active_task"].is_null());
    f.dialog(SpecTool::Begin, json!({}), &["Напишу сам"], || {})
        .await
        .unwrap();
    let task = f.lookup().await["active_task"].clone();
    assert!(f.run(SpecTool::Context, select).await.is_err());
    assert_eq!(f.lookup().await["active_task"], task);
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn change_of_project_blocks_continuation_even_with_identical_files() {
    let mut f = Fixture::new().await;
    let args = f.approve().await;
    let other = Fixture::new().await;
    other.approve().await;
    f.turn = other.turn;
    f.next_turn();
    assert!(f.run(SpecTool::Continue, args).await.is_err());
    assert!(f.lookup().await["active_task"].is_null());
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn interruption_drops_the_live_grant_and_new_turn_cannot_restore_it() {
    let mut f = Fixture::new().await;
    let args = f.approve().await;
    forget_task(&f.session.services.thread_extension_data);
    assert!(require_approval(&f.turn).is_err());
    f.next_turn();
    assert!(f.run(SpecTool::Continue, args).await.is_err());
}

#[tokio::test]
async fn cancelled_revision_is_not_resumable() {
    let mut f = Fixture::new().await;
    let args = f.approve().await;
    f.dialog(
        SpecTool::Submit,
        json!({
            "feature":args["feature"],
            "summary":"Changed goal"
        }),
        &[CANCEL],
        || {},
    )
    .await
    .unwrap_err();
    assert!(require_approval(&f.turn).is_err());
    f.next_turn();
    assert!(f.run(SpecTool::Continue, args).await.is_err());
    assert!(f.lookup().await["active_task"].is_null());
}

#[tokio::test]
async fn reapproval_of_the_same_folder_rejects_stale_task_ids() {
    let mut f = Fixture::new().await;
    let old = f.approve().await;
    let new = f.approve().await;
    assert_ne!(old["task_id"], new["task_id"]);
    f.next_turn();
    assert!(f.run(SpecTool::Continue, old).await.is_err());
    assert!(require_approval(&f.turn).is_err());
    f.run(SpecTool::Continue, new).await.unwrap();
    require_approval(&f.turn).unwrap();
}

#[tokio::test]
async fn keeps_project_and_feature_reasons_separate_across_turns() {
    let mut f = Fixture::new().await;
    let mut proposal = draft();
    proposal["project_decisions"] = json!("# Project\nD001 — Existing infrastructure");
    proposal["feature_decisions"] = json!("# Feature\nD001 — Match the orders filter");
    f.dialog(SpecTool::Submit, proposal.clone(), &[APPROVE], || {})
        .await
        .unwrap();
    let specs = f.dir.path().join("specs");
    assert_eq!(
        fs::read_to_string(specs.join("decisions.md")).unwrap(),
        proposal["project_decisions"]
    );
    let local = specs.join("2026-12-15-readme/decisions.md");
    assert_eq!(
        fs::read_to_string(&local).unwrap(),
        proposal["feature_decisions"]
    );
    f.next_turn();
    let ctx = f.lookup().await;
    assert_eq!(
        ctx["documents"]["decisions.md"],
        proposal["project_decisions"]
    );
    assert_eq!(
        ctx["documents"]["2026-12-15-readme/decisions.md"],
        proposal["feature_decisions"]
    );
    assert!(require_approval(&f.turn).is_err());
    let history = format!(
        "{}\nD002 — Additional rationale",
        fs::read_to_string(&local).unwrap()
    );
    fs::write(&local, &history).unwrap();
    f.run(
        SpecTool::Continue,
        json!({"task_id":ctx["active_task"]["task_id"],"feature":proposal["feature"]}),
    )
    .await
    .unwrap();
    require_approval(&f.turn).unwrap();
    assert_eq!(fs::read_to_string(local).unwrap(), history);
}

#[tokio::test]
async fn legacy_spec_adds_only_missing_logs_after_approval() {
    let mut f = Fixture::new().await;
    let specs = f.dir.path().join("specs");
    let folder = specs.join("2026-12-15-readme");
    fs::create_dir_all(&folder).unwrap();
    for file in [
        "mission.md",
        "tech-stack.md",
        "roadmap.md",
        "2026-12-15-readme/requirements.md",
        "2026-12-15-readme/plan.md",
        "2026-12-15-readme/validation.md",
    ] {
        fs::write(specs.join(file), file).unwrap();
    }
    let ctx = f.lookup().await;
    assert!(ctx["documents"]["decisions.md"].is_null());
    let saved = json!({"feature":"2026-12-15-readme","summary":"Resume legacy work"});
    f.dialog(SpecTool::Submit, saved.clone(), &[CANCEL], || {})
        .await
        .unwrap_err();
    assert!(!specs.join("decisions.md").exists());
    assert!(!folder.join("decisions.md").exists());
    f.next_turn();
    f.dialog(SpecTool::Submit, saved, &[APPROVE], || {})
        .await
        .unwrap();
    for path in [specs.join("decisions.md"), folder.join("decisions.md")] {
        assert_eq!(fs::read_to_string(path).unwrap().lines().count(), 1);
    }
    assert_eq!(
        fs::read_to_string(folder.join("requirements.md")).unwrap(),
        "2026-12-15-readme/requirements.md"
    );
    assert_eq!(
        fs::read_to_string(specs.join("roadmap.md")).unwrap(),
        "roadmap.md"
    );
}

#[tokio::test]
async fn project_context_shows_recent_decisions_without_selecting_a_feature() {
    let f = Fixture::new().await;
    let specs = f.dir.path().join("specs");
    fs::create_dir(&specs).unwrap();
    let log = format!("{}\nD002 supersedes D001", "案".repeat(2200));
    fs::write(specs.join("decisions.md"), &log).unwrap();
    let ctx = f.lookup().await;
    assert_eq!(ctx["documents"].as_object().unwrap().len(), 4);
    assert!(
        ctx["documents"]["decisions.md"]
            .as_str()
            .unwrap()
            .ends_with("D002 supersedes D001")
    );
    assert_eq!(ctx["truncated"], json!(["decisions.md"]));
    assert!(ctx["selected_feature"].is_null());
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn approval_never_replaces_existing_decision_history() {
    let f = Fixture::new().await;
    let specs = f.dir.path().join("specs");
    fs::create_dir(&specs).unwrap();
    let log = specs.join("decisions.md");
    fs::write(&log, "Manual").unwrap();
    let mut proposal = draft();
    proposal["project_decisions"] = json!("Replacement");
    assert!(f.run(SpecTool::Submit, proposal).await.is_err());
    f.dialog(SpecTool::Submit, draft(), &[APPROVE], || {
        fs::write(&log, "Manual update").unwrap();
    })
    .await
    .unwrap_err();
    assert_eq!(fs::read_to_string(log).unwrap(), "Manual update");
    assert!(!specs.join("mission.md").exists());
    assert!(require_approval(&f.turn).is_err());
}

fn add_other_environment(f: &mut Fixture) -> String {
    let environments = &mut Arc::get_mut(&mut f.turn)
        .unwrap()
        .initial_environments
        .environments;
    let original = environments[0].selection().environment_id.clone();
    let mut other = environments[0].clone();
    let TurnEnvironmentState::Ready(env) = &mut other else {
        panic!("expected local environment")
    };
    env.selection.environment_id = "other".into();
    environments.push(other);
    original
}

#[tokio::test]
async fn inspecting_another_environment_keeps_the_draft_private_and_intact() {
    let mut f = Fixture::new().await;
    let original = add_other_environment(&mut f);
    let mut proposal = draft();
    proposal["environment_id"] = json!(original);
    f.dialog(
        SpecTool::Submit,
        proposal,
        &["Уточнить", "private feedback"],
        || {},
    )
    .await
    .unwrap_err();
    let lookup = json!({"environment_id":original});
    let before = f.run(SpecTool::Context, lookup.clone()).await.unwrap();
    assert!(before.contains("private feedback"));
    let other = f
        .run(SpecTool::Context, json!({"environment_id":"other"}))
        .await
        .unwrap();
    let ctx: Value = serde_json::from_str(&other).unwrap();
    assert!(ctx["active_task"].is_null());
    assert!(ctx["selected_feature"].is_null());
    assert!(
        f.run(
            SpecTool::Context,
            json!({"environment_id":"other","draft_field":"feedback"})
        )
        .await
        .is_err()
    );
    assert_eq!(f.run(SpecTool::Context, lookup).await.unwrap(), before);
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn explicit_environment_routes_spec_tools_and_limits_the_grant() {
    let mut f = Fixture::new().await;
    let original = add_other_environment(&mut f);
    let mut registry = ToolRegistry::default();
    register(&f.turn, &mut registry);
    registry.add(ExecCommandHandler::default());
    for args in [json!({}), json!({"environment_id":"missing"})] {
        assert!(
            registry
                .dispatch_any_with_state(f.call("spec_context", args), None)
                .await
                .is_err()
        );
    }
    let mut proposal = draft();
    proposal["environment_id"] = json!("other");
    f.dialog(SpecTool::Submit, proposal, &[APPROVE], || {})
        .await
        .unwrap();
    let output = registry
        .dispatch_any_with_state(
            f.call("spec_context", json!({"environment_id":"other"})),
            None,
        )
        .await
        .unwrap();
    let context: Value = serde_json::from_str(&output.result.log_output()).unwrap();
    let task = &context["active_task"];
    assert_eq!(task["stage"], "approved");

    let approval = require_approval(&f.turn).unwrap();
    let other = f
        .run(SpecTool::Context, json!({"environment_id":original}))
        .await
        .unwrap();
    let other: Value = serde_json::from_str(&other).unwrap();
    assert!(other["active_task"].is_null());
    approval.check_live().unwrap();
    let exec = CodeModeExecuteHandler::new(
        create_code_mode_tool(String::new()),
        vec![],
        codex_code_mode::ToolCatalogFormat::Legacy,
    );
    let wait = CodeModeWaitHandler::new(None, None);
    for handler in [&exec as &dyn CoreToolRuntime, &wait] {
        let mut wrapper = f.call(&handler.tool_name().name, json!({}));
        wrapper.environments = handler.environments_for_input(&wrapper).unwrap();
        assert_eq!(wrapper.environments.single_id(), Some("other"));
        approval.check_target(&wrapper).await.unwrap();
        Arc::make_mut(&mut wrapper.step_context)
            .environments
            .environments
            .truncate(1);
        assert!(approval.check_target(&wrapper).await.is_err());
    }
    // A nested tool still cannot access a different executor with an identical root.
    let mut nested = f.call(
        "exec_command",
        json!({"cmd":"echo blocked","environment_id":original}),
    );
    nested.source = ToolCallSource::CodeMode {
        cell_id: "cell".into(),
        runtime_tool_call_id: "nested".into(),
    };
    let rejected = registry.dispatch_any_with_state(nested, None).await;
    assert!(
        matches!(rejected, Err(FunctionCallError::RespondToModel(ref msg)) if msg.contains("does not cover"))
    );
    let mut command = f.call(
        "exec_command",
        json!({"cmd":"echo allowed","environment_id":"other"}),
    );
    assert!(approval.check_target(&command).await.is_err()); // All is ambiguous.
    command.environments = ExecCommandHandler::default()
        .environments_for_input(&command)
        .unwrap();
    approval.check_target(&command).await.unwrap();
    let mut context_call = f.call("spec_context", json!({"environment_id":"other"}));
    context_call.environments = SpecTool::Context
        .environments_for_input(&context_call)
        .unwrap();
    assert!(
        SpecTool::Context
            .with_updated_hook_input(&context_call, json!({"environment_id":original}))
            .is_err()
    );

    f.run(
        SpecTool::Finish,
        json!({"environment_id":"other","task_id":task["task_id"]}),
    )
    .await
    .unwrap();
    assert!(approval.check_live().is_err());
}

#[tokio::test]
async fn replacing_the_project_in_a_later_step_cannot_reuse_the_turn_grant() {
    let f = Fixture::new().await;
    f.approve().await;
    let other = Fixture::new().await;
    let mut command = f.call("exec_command", json!({"cmd":"echo blocked"}));
    let approval = require_approval(&f.turn).unwrap();
    approval.check_target(&command).await.unwrap();
    let outside = f.call(
        "exec_command",
        json!({"cmd":"echo blocked","workdir":other.dir.path()}),
    );
    assert!(approval.check_target(&outside).await.is_err());
    fs::create_dir_all(f.dir.path().join("nested/.git")).unwrap();
    let nested = f.call(
        "exec_command",
        json!({"cmd":"echo blocked","workdir":"nested"}),
    );
    assert!(approval.check_target(&nested).await.is_err());
    Arc::make_mut(&mut command.step_context).environments = other.turn.initial_environments.clone();

    let mut registry = ToolRegistry::default();
    registry.add(ExecCommandHandler::default());
    let rejected = registry.dispatch_any_with_state(command, None).await;
    assert!(
        matches!(rejected, Err(FunctionCallError::RespondToModel(ref msg)) if msg.contains("does not cover"))
    );
}

#[tokio::test]
async fn revision_checks_the_original_saves_the_approved_text_and_resumes() {
    let mut f = Fixture::new().await;
    let old = f.approve().await;
    let path = f.dir.path().join("specs/2026-12-15-readme/requirements.md");
    let mut update =
        json!({"feature": old["feature"], "summary": "Revise scope", "requirements": "# Revised"});
    assert!(f.run(SpecTool::Submit, update.clone()).await.is_err());
    assert!(require_approval(&f.turn).is_err());
    update["requirements_version"] = f.lookup().await["requirements_version"].clone();
    assert!(update["requirements_version"].is_string());
    f.dialog(SpecTool::Submit, update.clone(), &[APPROVE], || {
        fs::write(&path, "Manual").unwrap();
    })
    .await
    .unwrap_err();
    assert!(f.run(SpecTool::Submit, update.clone()).await.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "Manual");
    update["requirements_version"] = f.lookup().await["requirements_version"].clone();
    f.dialog(SpecTool::Submit, update, &[APPROVE], || {})
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "# Revised");
    let current = f.lookup().await;
    f.next_turn();
    assert!(f.run(SpecTool::Continue, old).await.is_err());
    f.run(
        SpecTool::Continue,
        json!({"task_id":current["active_task"]["task_id"],"feature":current["selected_feature"]}),
    )
    .await
    .unwrap();
    require_approval(&f.turn).unwrap();
}

#[test]
fn revision_preview_shows_removed_and_added_lines_without_control_sequences() {
    let preview = revision_preview("Before\n", "After\n\x1b[0m\n");
    assert!(preview.contains("-Before"));
    assert!(preview.contains("+After"));
    assert!(!preview.contains('\x1b'));
}

impl Fixture {
    fn restrict_to_subdirectory(&mut self) -> PathUri {
        let turn = Arc::get_mut(&mut self.turn).unwrap();
        let TurnEnvironmentState::Ready(env) = &mut turn.initial_environments.environments[0]
        else {
            panic!("expected local environment")
        };
        let root = env.cwd().clone();
        let sub = root.join_descendant("sub").unwrap();
        fs::create_dir(self.dir.path().join("sub")).unwrap();
        env.selection.cwd = sub.clone();
        env.selection.workspace_roots = vec![sub.clone()];
        env.config_mut().workspace_roots = vec![sub];
        env.config_mut().permission_profile =
            PermissionProfileSnapshot::legacy(PermissionProfile::workspace_write_with(
                &[],
                codex_protocol::permissions::NetworkSandboxPolicy::Restricted,
                /*exclude_tmpdir_env_var*/ true,
                /*exclude_slash_tmp*/ true,
            ));
        root
    }
}

#[tokio::test]
async fn subdirectory_uses_writable_specs_without_moving_the_inspection_root() {
    let mut f = Fixture::new().await;
    let root = f.restrict_to_subdirectory();
    let local = root.join_descendant("sub/specs").unwrap();
    let ctx = f.lookup().await;
    assert_eq!(ctx["project_root"], root.inferred_native_path_string());
    assert_eq!(ctx["specs_dir"], local.inferred_native_path_string());
    fs::write(f.dir.path().join("README.md"), "root readme").unwrap();
    assert_eq!(
        f.run(SpecTool::Inspect, json!({"path":"README.md"}))
            .await
            .unwrap(),
        "root readme"
    );

    // Simulate an existing local set on a later visit with broader permissions.
    fs::create_dir(f.dir.path().join("sub/specs")).unwrap();
    let turn = Arc::get_mut(&mut f.turn).unwrap();
    let TurnEnvironmentState::Ready(env) = &mut turn.initial_environments.environments[0] else {
        unreachable!()
    };
    env.config_mut().permission_profile =
        PermissionProfileSnapshot::legacy(PermissionProfile::Disabled);
    let args = f.approve().await;
    assert!(f.dir.path().join("sub/specs/mission.md").exists());
    assert!(!f.dir.path().join("specs").exists());
    f.next_turn();
    f.run(SpecTool::Continue, args).await.unwrap();
    let cmd = f.call("exec_command", json!({"cmd":"echo ok"}));
    require_approval(&f.turn)
        .unwrap()
        .check_target(&cmd)
        .await
        .unwrap();
}

#[tokio::test]
async fn existing_repository_specs_take_precedence_and_denied_writes_skip_approval() {
    let mut f = Fixture::new().await;
    let root = f.restrict_to_subdirectory();
    let shared = root.join_descendant("specs").unwrap();
    fs::create_dir(f.dir.path().join("specs")).unwrap();
    fs::write(f.dir.path().join("specs/mission.md"), "# Mission").unwrap();
    assert_eq!(
        f.lookup().await["specs_dir"],
        shared.inferred_native_path_string()
    );
    let result = tokio::time::timeout(Duration::from_secs(3), f.run(SpecTool::Submit, draft()))
        .await
        .unwrap();
    assert!(
        matches!(result, Err(FunctionCallError::RespondToModel(ref msg)) if msg.contains("Cannot save"))
    );
    assert!(f.events.is_empty());
    assert!(require_approval(&f.turn).is_err());
    assert!(!f.dir.path().join("sub/specs").exists());
    assert_eq!(f.lookup().await["active_task"]["stage"], "draft");
}

fn review_report() -> codex_protocol::protocol::ReviewOutputEvent {
    codex_protocol::protocol::ReviewOutputEvent {
        overall_correctness: "patch is correct".into(),
        overall_explanation: "Review result".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn review_saves_only_a_draft_and_reuses_it_without_granting_edit_access() {
    let mut f = Fixture::new().await;
    let spec = review::ReviewSpec::prepare(&f.session, &f.turn).await;
    assert!(spec.needs_draft());
    let mut report = review_report();
    let draft = json!({"component":"order-export","requirements":"# Export\nOnly marked orders are exported."});
    spec.finish(
        &f.session,
        &f.turn,
        &mut report,
        draft.clone(),
        &Default::default(),
    )
    .await;
    let ctx = f.lookup().await;
    let feature = ctx["selected_feature"].as_str().expect("saved draft");
    assert!(feature.ends_with("-order-export"));
    assert_eq!(ctx["active_task"]["stage"], "draft");
    let folder = f.dir.path().join("specs").join(feature);
    let path = folder.join("requirements.md");
    assert!(
        report
            .overall_explanation
            .contains(&format!("{feature}/requirements.md"))
    );
    assert_eq!(fs::read_dir(f.dir.path().join("specs")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("не согласованы"));
    assert!(text.contains("Only marked orders"));
    assert!(require_approval(&f.turn).is_err());
    fs::write(&path, "manual revision").unwrap();
    f.next_turn();
    let next = review::ReviewSpec::prepare(&f.session, &f.turn).await;
    assert!(!next.needs_draft());
    assert!(next.context.as_ref().unwrap().contains(feature));
    assert!(next.context.as_ref().unwrap().contains("manual revision"));
    next.finish(&f.session, &f.turn, &mut report, draft, &Default::default())
        .await;
    assert_eq!(fs::read_to_string(path).unwrap(), "manual revision");
    assert!(require_approval(&f.turn).is_err());
}

#[tokio::test]
async fn review_uses_the_approved_spec_without_author_history_or_new_files() {
    let mut f = Fixture::new().await;
    let args = f.approve().await;
    f.next_turn();
    let spec = review::ReviewSpec::prepare(&f.session, &f.turn).await;
    assert!(!spec.needs_draft());
    let context = spec.context.unwrap();
    assert!(context.contains("2026-12-15-readme"));
    assert!(context.contains("# Requirements"));
    assert!(!context.contains(args["task_id"].as_str().unwrap()));
    assert!(require_approval(&f.turn).is_err());
    f.run(SpecTool::Continue, args).await.unwrap();
}

#[tokio::test]
async fn review_does_not_replace_a_file_or_save_unverified_content() {
    let f = Fixture::new().await;
    let root = f.dir.path().join("specs");
    let draft = json!({"component":"login","requirements":"Observed behavior"});
    for (body, verdict) in [
        (draft.clone(), "review incomplete"),
        (
            json!({"component":"../unsafe","requirements":"bad path"}),
            "patch is correct",
        ),
        (Value::Null, "patch is correct"),
    ] {
        let mut report = review_report();
        report.overall_correctness = verdict.into();
        let spec = review::ReviewSpec::prepare(&f.session, &f.turn).await;
        spec.finish(&f.session, &f.turn, &mut report, body, &Default::default())
            .await;
        assert!(report.overall_explanation.starts_with("Review result"));
        assert!(!root.exists());
    }
    let spec = review::ReviewSpec::prepare(&f.session, &f.turn).await;
    let folder = root.join(format!("{}-login", f.turn.current_date.as_deref().unwrap()));
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("requirements.md");
    fs::write(&path, "user text").unwrap();
    let mut report = review_report();
    spec.finish(&f.session, &f.turn, &mut report, draft, &Default::default())
        .await;
    assert!(report.overall_explanation.contains("не сохранён"));
    assert_eq!(fs::read_to_string(path).unwrap(), "user text");
    assert!(f.lookup().await["active_task"].is_null());
}
