use std::sync::Arc;

use codex_prompts::render_review_exit_interrupted;
use codex_prompts::render_review_exit_success;
use codex_protocol::config_types::WebSearchMode;
use codex_protocol::items::ExitedReviewModeItem;
use codex_protocol::items::TurnItem;
use codex_protocol::models::BaseInstructionsProvenance;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::AgentMessageContentDeltaEvent;
use codex_protocol::protocol::AskForApproval;
use codex_protocol::protocol::Event;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::ItemCompletedEvent;
use codex_protocol::protocol::ItemStartedEvent;
use codex_protocol::protocol::ReviewOutputEvent;
use codex_protocol::protocol::SubAgentSource;
use codex_protocol::review_format::format_review_findings_block;
use codex_protocol::review_format::render_review_output_text;
use tokio_util::sync::CancellationToken;

use crate::codex_delegate::run_codex_thread_one_shot;
use crate::config::Constrained;
use crate::config::PermissionProfileSnapshot;
use crate::config::Permissions;
use crate::environment_selection::TurnEnvironmentSnapshot;
use crate::environment_selection::TurnEnvironmentState;
use crate::session::TurnInput;
use crate::session::session::Session;
use crate::session::turn_context::TurnContext;
use crate::state::TaskKind;
use crate::tools::handlers::spec_workflow;
use crate::tools::handlers::spec_workflow::review::DRAFT_INSTRUCTIONS;
use crate::tools::handlers::spec_workflow::review::ReviewSpec;
use codex_features::Feature;
use codex_thread_store::PersistContext;
use codex_user_input::ResolvedUserInput;

use super::SessionTask;
use super::SessionTaskResult;

#[derive(Clone, Copy)]
pub(crate) struct ReviewTask;

impl ReviewTask {
    pub(crate) fn new() -> Self {
        Self
    }
}

impl SessionTask for ReviewTask {
    fn kind(&self) -> TaskKind {
        TaskKind::Review
    }

    fn span_name(&self) -> &'static str {
        "session_task.review"
    }

    async fn run(
        self: Arc<Self>,
        session: Arc<Session>,
        ctx: Arc<TurnContext>,
        input: Vec<TurnInput>,
        cancellation_token: CancellationToken,
    ) -> SessionTaskResult {
        session
            .services
            .session_telemetry
            .counter("codex.task.review", /*inc*/ 1, &[]);

        let mut user_input = Vec::new();
        for item in input {
            match item {
                TurnInput::UserInput { mut content, .. } => user_input.append(&mut content),
                TurnInput::ResponseItem(_)
                | TurnInput::FunctionCallOutput(_)
                | TurnInput::InterAgentCommunication(_) => {}
            }
        }

        let mut spec = ReviewSpec::prepare(&session, &ctx).await;
        if let Some(context) = spec.context.take() {
            user_input.push(ResolvedUserInput::text(context));
        }
        let output = match start_review_conversation(
            session.clone(),
            ctx.clone(),
            user_input,
            spec.needs_draft(),
            cancellation_token.clone(),
        )
        .await
        {
            Ok(receiver) => process_review_events(session.clone(), ctx.clone(), receiver).await,
            Err(error) if spec_workflow::enabled(&ctx) && !cancellation_token.is_cancelled() => {
                let report = ReviewOutputEvent {
                    overall_correctness: "review incomplete".into(),
                    overall_explanation: format!("Could not start a read-only review. {error}"),
                    ..Default::default()
                };
                exit_review_mode(session, Some(report), ctx).await;
                return Ok(None);
            }
            Err(_) => None,
        };
        let output = if let Some(mut response) = output {
            spec.finish(
                &session,
                &ctx,
                &mut response.report,
                response.spec_draft,
                &cancellation_token,
            )
            .await;
            Some(response.report)
        } else {
            None
        };
        if !cancellation_token.is_cancelled() {
            exit_review_mode(session, output, ctx).await;
        }
        Ok(None)
    }

    async fn abort(&self, session: Arc<Session>, ctx: Arc<TurnContext>) {
        exit_review_mode(session, /*review_output*/ None, ctx).await;
    }
}

/// Thread defaults and owner-provided attachments are inherited separately. Only
/// pass ready bindings so a pending owner's later update cannot restore writes.
fn review_environments(
    ctx: &TurnContext,
    permissions: &mut Permissions,
) -> anyhow::Result<TurnEnvironmentSnapshot> {
    if !spec_workflow::enabled(ctx) {
        return Ok(ctx.initial_environments.clone());
    }

    let mut snapshot = ctx.initial_environments.refresh_readiness();
    anyhow::ensure!(
        !snapshot.environments.is_empty(),
        "No environment selected."
    );
    for state in &mut snapshot.environments {
        let TurnEnvironmentState::Ready(env) = state else {
            anyhow::bail!(
                "Environment {} is unavailable.",
                state.selection().environment_id
            );
        };
        let profile = env
            .permission_profile()
            .intersect_with_read_only()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Environment {} uses an external sandbox.",
                    env.selection.environment_id
                )
            })?;
        env.config_mut().permission_profile = PermissionProfileSnapshot::legacy(profile);
    }
    let profile = ctx
        .permission_profile()
        .intersect_with_read_only()
        .ok_or_else(|| {
            anyhow::anyhow!("The external sandbox cannot guarantee read-only access.")
        })?;
    permissions.set_permission_profile(profile)?;
    Ok(snapshot)
}

async fn start_review_conversation(
    session: Arc<Session>,
    ctx: Arc<TurnContext>,
    input: Vec<ResolvedUserInput>,
    needs_draft: bool,
    cancellation_token: CancellationToken,
) -> anyhow::Result<async_channel::Receiver<Event>> {
    let config = ctx.config.clone();
    let mut sub_agent_config = config.as_ref().clone();
    let environments = review_environments(&ctx, &mut sub_agent_config.permissions)?;
    // Carry over review-only feature restrictions so the delegate cannot
    // re-enable blocked tools (web search, collab tools, view image).
    if let Err(err) = sub_agent_config
        .web_search_mode
        .set(WebSearchMode::Disabled)
    {
        panic!("by construction Constrained<WebSearchMode> must always support Disabled: {err}");
    }
    let _ = sub_agent_config.features.disable(Feature::Collab);
    let _ = sub_agent_config.features.disable(Feature::MultiAgentV2);

    // Set explicit review rubric for the sub-agent
    let mut rubric = crate::REVIEW_PROMPT.to_string();
    if needs_draft {
        rubric.push_str(DRAFT_INSTRUCTIONS);
    }
    sub_agent_config.base_instructions = Some(rubric);
    sub_agent_config.base_instructions_provenance = Some(BaseInstructionsProvenance::Custom);
    sub_agent_config.permissions.approval_policy = Constrained::allow_only(AskForApproval::Never);

    let model = config
        .review_model
        .clone()
        .unwrap_or_else(|| ctx.model_info().slug.clone());
    sub_agent_config.model = Some(model);
    let (_session, io) = run_codex_thread_one_shot(
        sub_agent_config,
        Arc::clone(&session.services.auth_manager),
        Arc::clone(&session.services.models_manager),
        input,
        Arc::clone(&session),
        ctx.clone(),
        environments,
        cancellation_token,
        SubAgentSource::Review,
        /*final_output_json_schema*/ None,
        /*initial_history*/ None,
    )
    .await?;
    Ok(io.rx_event)
}

// Keep the private draft out of the public review protocol. A malformed draft
// must not discard a valid report.
struct ReviewResponse {
    report: ReviewOutputEvent,
    spec_draft: serde_json::Value,
}

impl ReviewResponse {
    fn parse(text: &str) -> Option<Self> {
        // Flattening the report through serde's intermediate representation
        // loses decimal confidence scores with serde_json's arbitrary_precision.
        let mut value: serde_json::Value = serde_json::from_str(text).ok()?;
        let spec_draft = value
            .as_object_mut()?
            .remove("spec_draft")
            .unwrap_or_default();
        let report = serde_json::from_value(value).ok()?;
        Some(Self { report, spec_draft })
    }
}

async fn process_review_events(
    session: Arc<Session>,
    ctx: Arc<TurnContext>,
    receiver: async_channel::Receiver<Event>,
) -> Option<ReviewResponse> {
    let mut prev_agent_message: Option<Event> = None;
    while let Ok(event) = receiver.recv().await {
        match event.clone().msg {
            EventMsg::AgentMessage(_) => {
                if let Some(prev) = prev_agent_message.take() {
                    session.send_event(ctx.as_ref(), prev.msg).await;
                }
                prev_agent_message = Some(event);
            }
            // A non-streamed response can contain the final JSON even at item start.
            EventMsg::ItemStarted(ItemStartedEvent {
                item: TurnItem::AgentMessage(_),
                ..
            })
            | EventMsg::ItemCompleted(ItemCompletedEvent {
                item: TurnItem::AgentMessage(_),
                ..
            })
            | EventMsg::AgentMessageContentDelta(AgentMessageContentDeltaEvent { .. }) => {}
            EventMsg::TurnComplete(task_complete) => {
                // Parse review output from the last agent message (if present).
                let out = task_complete
                    .last_agent_message
                    .as_deref()
                    .map(parse_review_output_event);
                return out;
            }
            EventMsg::TurnAborted(_) => {
                // Cancellation or abort: consumer will finalize with None.
                return None;
            }
            other => {
                session.send_event(ctx.as_ref(), other).await;
            }
        }
    }
    // Channel closed without TurnComplete: treat as interrupted.
    None
}

/// Parse a ReviewOutputEvent from a text blob returned by the reviewer model.
/// If the text is valid JSON matching ReviewOutputEvent, deserialize it.
/// Otherwise, attempt to extract the first JSON object substring and parse it.
/// If parsing still fails, return a structured fallback carrying the plain text
/// in `overall_explanation`.
fn parse_review_output_event(text: &str) -> ReviewResponse {
    if let Some(ev) = ReviewResponse::parse(text) {
        return ev;
    }
    if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}'))
        && start < end
        && let Some(slice) = text.get(start..=end)
        && let Some(ev) = ReviewResponse::parse(slice)
    {
        return ev;
    }
    ReviewResponse {
        report: ReviewOutputEvent {
            overall_explanation: text.to_string(),
            ..Default::default()
        },
        spec_draft: serde_json::Value::Null,
    }
}

#[test]
fn review_extracts_the_draft_without_losing_decimal_scores() {
    let response = parse_review_output_event(
        r#"{"findings":[],"overall_correctness":"patch is correct","overall_explanation":"ok","overall_confidence_score":0.9,"spec_draft":{"component":"export","requirements":"CSV"}}"#,
    );
    assert_eq!(response.report.overall_explanation, "ok");
    assert_eq!(response.report.overall_confidence_score, 0.9);
    assert_eq!(response.spec_draft["requirements"], "CSV");
}

/// Emits ExitedReviewMode item lifecycle with optional ReviewOutput,
/// and records the review output back into conversation history.
pub(crate) async fn exit_review_mode(
    session: Arc<Session>,
    review_output: Option<ReviewOutputEvent>,
    ctx: Arc<TurnContext>,
) {
    let (user_message, assistant_message) = if let Some(out) = review_output.clone() {
        let mut findings_str = String::new();
        let text = out.overall_explanation.trim();
        if !text.is_empty() {
            findings_str.push_str(text);
        }
        if !out.findings.is_empty() {
            let block = format_review_findings_block(&out.findings, /*selection*/ None);
            findings_str.push_str(&format!("\n{block}"));
        }
        let rendered = render_review_exit_success(&findings_str);
        let assistant_message = render_review_output_text(&out);
        (rendered, assistant_message)
    } else {
        let rendered = render_review_exit_interrupted();
        let assistant_message =
            "Review was interrupted. Please re-run /review and wait for it to complete."
                .to_string();
        (rendered, assistant_message)
    };

    session
        .record_conversation_items(
            &ctx,
            ctx.model_info(),
            &[ResponseItem::Message {
                status: None,
                encrypted_content: None,
                id: Some(session.context_ids.next_item("msg")),
                role: "user".to_string(),
                content: vec![ContentItem::InputText { text: user_message }],
                phase: None,
                internal_chat_message_metadata_passthrough: None,
            }],
        )
        .await;

    let item = TurnItem::ExitedReviewMode(ExitedReviewModeItem {
        id: uuid::Uuid::now_v7().to_string(),
        review_output,
    });
    session.emit_turn_item_started(ctx.as_ref(), &item).await;
    session.emit_turn_item_completed(ctx.as_ref(), item).await;
    session
        .record_response_item_and_emit_turn_item(
            ctx.as_ref(),
            ctx.model_info(),
            ResponseItem::Message {
                status: None,
                encrypted_content: None,
                id: Some(session.context_ids.next_item("msg")),
                role: "assistant".to_string(),
                content: vec![ContentItem::OutputText {
                    annotations: None,
                    logprobs: None,
                    text: assistant_message,
                }],
                phase: None,
                internal_chat_message_metadata_passthrough: None,
            },
        )
        .await;

    // Review turns can run before any regular user turn, so explicitly
    // materialize rollout persistence. Do this after emitting review output so
    // file creation + git metadata collection cannot delay client-facing items.
    session
        .ensure_rollout_materialized(PersistContext::Standard)
        .await;
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
