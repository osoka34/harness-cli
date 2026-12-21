//! Every turn starts read-only. The same live task can resume after checking its
//! approved requirements. A transcript or a file alone cannot authorize edits.
#[path = "spec_memory.rs"]
mod memory;
#[path = "spec_repository.rs"]
mod repository;
#[path = "spec_review.rs"]
pub(crate) mod review;

use crate::function_tool::FunctionCallError;
use crate::session::turn_context::TurnContext;
use crate::session::turn_context::TurnEnvironment;
use crate::tools::context::FunctionToolOutput;
use crate::tools::context::ToolEnvironments;
use crate::tools::context::ToolInvocation;
use crate::tools::context::ToolOutput;
use crate::tools::context::ToolPayload;
use crate::tools::context::boxed_tool_output;
use crate::tools::handlers::ENVIRONMENT_ID_DESCRIPTION;
use crate::tools::handlers::ToolEnvironmentArgs;
use crate::tools::handlers::function_tool_environment;
use crate::tools::handlers::parse_arguments;
use crate::tools::handlers::rewrite_function_arguments;
use crate::tools::handlers::selected_executor;
use crate::tools::handlers::unified_exec::ExecCommandWorkdirArgs;
use crate::tools::registry::CoreToolRuntime;
use crate::tools::registry::ToolExecutor;
use crate::tools::registry::ToolExposure;
use crate::tools::registry::ToolRegistry;
use codex_exec_server::CreateDirectoryOptions;
use codex_exec_server::GetMetadataOptions;
use codex_exec_server::ReadFileOptions;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::SessionSource;
use codex_protocol::protocol::TruncationPolicy;
use codex_protocol::request_user_input::RequestUserInputArgs;
use codex_protocol::request_user_input::RequestUserInputQuestion;
use codex_protocol::request_user_input::RequestUserInputQuestionOption;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolName;
use codex_tools::ToolSpec;
use codex_utils_path_uri::PathUri;
use memory::Grant;
use memory::Memory;
use memory::Project;
use memory::State;
use memory::Task;
use serde::Deserialize;
use std::io;
use std::sync::Arc;

const APPROVE: &str = "Согласовать и начать";
const CANCEL: &str = "Отменить";
const MAX_DOC_BYTES: usize = 128 * 1024;

struct Cancelled;

pub(crate) fn forget_task(thread: &codex_extension_api::ExtensionData) {
    thread.remove::<Memory>();
}

pub(crate) fn enabled(turn: &TurnContext) -> bool {
    matches!(turn.session_source, SessionSource::Cli)
        && turn.config.include_collaboration_mode_instructions
        && !turn.root_capabilities_restricted
}

/// Keep only a weak reference to the original approval across hooks and user waits.
#[derive(Default)]
pub(crate) struct ApprovalCheck(Option<Arc<Grant>>);

impl ApprovalCheck {
    pub(crate) async fn check_target(
        &self,
        call: &ToolInvocation,
    ) -> Result<(), FunctionCallError> {
        let Some(grant) = &self.0 else {
            return Ok(());
        };
        // An unqualified tool can act on the whole selection. Never authorize a
        // multi-target call or an ambiguous selection with a single-project grant.
        let env = call
            .step_context
            .environments
            .resolve_env(call.environments.single_id())?;
        let root = project_root(env).await.map_err(error)?;
        let cwd = match (&call.environments, &call.payload) {
            (ToolEnvironments::Terminal(terminal), _) => terminal.cwd.clone(),
            (_, ToolPayload::Function { arguments })
                if call.tool_name.is_default_namespace()
                    && call.tool_name.name == "exec_command" =>
            {
                parse_arguments::<ExecCommandWorkdirArgs>(arguments)?.resolve_cwd(env)?
            }
            _ => env.cwd().clone(),
        };
        // A terminal can outlive a project switch on the same executor.
        if cwd != *env.cwd()
            && (!cwd.starts_with(&root)
                || nearest_repository(env, &cwd)
                    .await
                    .map_err(error)?
                    .is_some_and(|repo| repo != root))
        {
            return Err(error("Working directory is outside the approved project."));
        }
        let target = Project::resolve(env, root).await.map_err(error)?;
        if !grant
            .0
            .upgrade()
            .is_some_and(|approved| *approved == target)
        {
            return Err(error(
                "Spec approval does not cover this environment and project. Check spec_context.",
            ));
        }
        Ok(())
    }

    pub(crate) fn check_live(&self) -> Result<(), FunctionCallError> {
        if self
            .0
            .as_ref()
            .is_some_and(|grant| grant.0.upgrade().is_none())
        {
            return Err(error(
                "Spec approval expired before execution. Check spec_context.",
            ));
        }
        Ok(())
    }
}

pub(crate) fn require_approval(turn: &TurnContext) -> Result<ApprovalCheck, FunctionCallError> {
    if !enabled(turn) {
        return Ok(ApprovalCheck::default());
    }
    if turn.mode() == ModeKind::Plan {
        return Err(error(
            "Plan is read-only. Use inspect_project for files and inspect_repository for Git and literal search.",
        ));
    }
    if let Some(grant) = turn.extension_data.get::<Grant>()
        && grant.0.upgrade().is_some()
    {
        return Ok(ApprovalCheck(Some(grant)));
    }
    Err(error(
        "Spec approval required. Use inspect_project for files and inspect_repository for Git and literal search. Use spec_context to check the task. For the same approved work use continue_spec. For a new change find the matching spec or draft it from the request and code, then use submit_spec once. Never ask for a spec just to inspect files.",
    ))
}

/// Only the Code Mode wrappers delegate all executor access back through
/// dispatch. Bind their own check to the approved executor, without changing
/// the step snapshot or the independent checks on each nested tool.
pub(crate) fn code_mode_environments(
    call: &ToolInvocation,
) -> Result<ToolEnvironments, FunctionCallError> {
    let snapshot = &call.step_context.environments;
    if snapshot.environments.len() <= 1 || !enabled(&call.turn) {
        return Ok(ToolEnvironments::All);
    }
    let project = call
        .turn
        .extension_data
        .get::<Grant>()
        .and_then(|grant| grant.0.upgrade())
        .ok_or_else(|| error("Spec approval required before running Code Mode."))?;
    let env = snapshot.resolve_env(Some(&project.environment))?;
    Ok(ToolEnvironments::single_executor(env))
}

pub(crate) fn register(turn: &TurnContext, registry: &mut ToolRegistry) {
    if enabled(turn) {
        registry.add_with_exposure(SpecTool::Inspect, ToolExposure::DirectModelOnly);
        registry.add_with_exposure(SpecTool::Repository, ToolExposure::DirectModelOnly);
        registry.add_with_exposure(SpecTool::Context, ToolExposure::DirectModelOnly);
        if turn.mode() != ModeKind::Plan {
            registry.add_with_exposure(SpecTool::Continue, ToolExposure::DirectModelOnly);
            registry.add_with_exposure(SpecTool::Finish, ToolExposure::DirectModelOnly);
            registry.add_with_exposure(SpecTool::Submit, ToolExposure::DirectModelOnly);
        }
    }
}

fn error(message: impl ToString) -> FunctionCallError {
    FunctionCallError::RespondToModel(message.to_string())
}

enum SpecTool {
    Inspect,
    Repository,
    Context,
    Continue,
    Finish,
    Submit,
}

impl CoreToolRuntime for SpecTool {
    fn environments_for_input(
        &self,
        invocation: &ToolInvocation,
    ) -> Result<ToolEnvironments, FunctionCallError> {
        function_tool_environment(invocation, |args: ToolEnvironmentArgs| args.environment_id)
    }

    fn available_before_spec(&self) -> bool {
        true
    }
}

impl ToolExecutor<ToolInvocation> for SpecTool {
    fn tool_name(&self) -> ToolName {
        ToolName::plain(self.name())
    }

    fn spec(&self) -> ToolSpec {
        let (description, fields, required): (&str, &[(&str, &str)], &[&str]) = match self {
            Self::Inspect => (
                "Read a project text file or list a directory without running shell commands. Available before spec approval.",
                &[
                    (
                        "path",
                        "Relative to the project root. Use . for the root directory.",
                    ),
                    ("offset", "Optional zero-based line or entry offset."),
                ],
                &["path"],
            ),
            Self::Repository => (
                "Read Git status, commit log, working-tree diff, staged diff or merge base, or search project text literally. No spec approval needed. For the next page repeat the query with the returned next_offset as offset.",
                &[
                    (
                        "operation",
                        "Use staged for the index, diff without revision for unstaged changes, or search for literal text.",
                    ),
                    (
                        "revision",
                        "Optional ref or commit for log, diff and staged. For log or diff also accepts A..B or A...B (e.g. origin/main...HEAD). Required for merge_base against HEAD.",
                    ),
                    ("query", "Single-line literal text for search only."),
                    ("offset", "Optional zero-based output byte offset."),
                ],
                &["operation"],
            ),
            Self::Context => (
                "Read the live task, saved folders, roadmap, progress and recent decisions. Read truncated documents with inspect_project. Missing fields are listed for submit_spec. A restored folder needs submit_spec before edits. Never grants permission.",
                &[
                    (
                        "feature",
                        "Optional YYYY-MM-DD-kebab-case folder to read. Defaults to the active or only feature.",
                    ),
                    (
                        "resume",
                        "Set true with an explicit feature only when resuming that saved task in a fresh chat. Omit for inspection, Plan or review. Never replaces an active task.",
                    ),
                    (
                        "draft_field",
                        "Read a complete unsaved field from active_task.truncated_fields, including feedback. Omit feature and resume. Repeat with next_offset as offset until null.",
                    ),
                    (
                        "offset",
                        "UTF-8 byte offset for draft_field only. Defaults to zero.",
                    ),
                ],
                &[],
            ),
            Self::Continue => (
                "Resume edits only for an unambiguous follow-up within the same approved task. Check spec_context first. New scope requires submit_spec.",
                &[
                    ("task_id", "Live approved task ID from spec_context"),
                    ("feature", "Exact approved feature folder name"),
                ],
                &["task_id", "feature"],
            ),
            Self::Finish => (
                "Close only when switching to an unrelated task or the user explicitly ends the task. Never call at the end of an answer, step, test, review, commit or component.",
                &[("task_id", "Live task ID from spec_context or submit_spec")],
                &["task_id"],
            ),
            Self::Submit => (
                "Request approval once for a new task or revised requirements. For an approved follow-up use continue_spec, never resubmit for steps or progress. Supply Markdown for missing files. To revise existing requirements include their current requirements_version and the complete replacement. Reuse other files unchanged. Wait for successful saving before editing.",
                &[
                    ("feature", "Folder name only, YYYY-MM-DD-kebab-case"),
                    (
                        "summary",
                        "Plain text in the user's language. First line: short action and target. Then 1-3 newline-separated concrete changes or acceptance criteria, without bullets. Omit folder paths and file lists. Maximum 600 characters.",
                    ),
                    ("mission", "mission.md"),
                    ("tech_stack", "tech-stack.md"),
                    ("roadmap", "roadmap.md"),
                    (
                        "project_decisions",
                        "New specs/decisions.md with reasons for project-wide decisions. Omit for an existing log or no decisions.",
                    ),
                    (
                        "feature_decisions",
                        "New feature decisions.md with reasons specific to this task. Omit for an existing log or no decisions.",
                    ),
                    (
                        "requirements",
                        "Complete requirements.md including any manual edits",
                    ),
                    (
                        "requirements_version",
                        "For revisions only, copy requirements_version from spec_context for this feature",
                    ),
                    ("plan", "plan.md"),
                    ("validation", "validation.md"),
                ],
                &["feature", "summary"],
            ),
        };
        ToolSpec::Function(ResponsesApiTool {
            name: self.name().to_owned(),
            description: description.to_owned(),
            strict: false,
            defer_loading: None,
            parameters: JsonSchema::object(
                fields
                    .iter()
                    .chain([&("environment_id", ENVIRONMENT_ID_DESCRIPTION)])
                    .map(|(key, help)| {
                        let description = Some(help.to_string());
                        let schema = if *key == "offset" {
                            JsonSchema::integer(description)
                        } else if *key == "operation" {
                            JsonSchema::string_enum(
                                repository::OPERATIONS.into_iter().map(Into::into).collect(),
                                description,
                            )
                        } else if *key == "resume" {
                            JsonSchema::boolean(description)
                        } else {
                            JsonSchema::string(description)
                        };
                        (key.to_string(), schema)
                    })
                    .collect(),
                Some(required.iter().map(|s| s.to_string()).collect()),
                Some(false.into()),
            ),
            output_schema: None,
        })
    }

    fn handle(&self, invocation: ToolInvocation) -> codex_tools::ToolExecutorFuture<'_> {
        Box::pin(self.run(invocation))
    }
}

impl SpecTool {
    fn name(&self) -> &'static str {
        match self {
            Self::Inspect => "inspect_project",
            Self::Repository => "inspect_repository",
            Self::Context => "spec_context",
            Self::Continue => "continue_spec",
            Self::Finish => "finish_spec",
            Self::Submit => "submit_spec",
        }
    }

    async fn run(
        &self,
        mut call: ToolInvocation,
    ) -> Result<Box<dyn ToolOutput>, FunctionCallError> {
        // Direct callers can bypass registry resolution.
        if matches!(call.environments, ToolEnvironments::All) {
            call.environments = self.environments_for_input(&call)?;
        }
        let ToolPayload::Function { arguments } = &call.payload else {
            return Err(error("Expected function arguments"));
        };
        // PreToolUse has already bound the selector. Keep it out of the
        // strict per-operation arguments and the saved proposal.
        let env = selected_executor(&call.environments, &call.step_context.environments)?;
        let arguments = rewrite_function_arguments(arguments, self.name(), |args| {
            args.remove("environment_id");
        })?;
        let text = if matches!(self, Self::Inspect) {
            inspect(env, parse_arguments(&arguments)?)
                .await
                .map_err(error)?
        } else if matches!(self, Self::Repository) {
            repository::inspect(env, parse_arguments(&arguments)?).await?
        } else {
            self.task_call(&call, env, &arguments).await?
        };
        Ok(boxed_tool_output(FunctionToolOutput::from_text(
            text,
            Some(true),
        )))
    }

    async fn task_call(
        &self,
        call: &ToolInvocation,
        env: &TurnEnvironment,
        arguments: &str,
    ) -> Result<String, FunctionCallError> {
        if !enabled(&call.turn)
            || (call.turn.mode() == ModeKind::Plan && !matches!(self, Self::Context))
        {
            return Err(error("Spec approval unavailable here"));
        }
        let memory = call
            .session
            .services
            .thread_extension_data
            .get_or_init(Memory::default);
        let mut active = memory
            .0
            .try_lock()
            .map_err(|_| error("Another spec operation is in progress"))?;
        let root = project_root(env).await.map_err(error)?;
        let project = Project::resolve(env, root).await.map_err(error)?;
        let lookup = matches!(self, Self::Context)
            .then(|| parse_arguments::<memory::Lookup>(arguments))
            .transpose()?;
        let budget =
            TruncationPolicy::from(call.step_context.settings.model_info.truncation_policy)
                .byte_budget();
        if let Some(args) = lookup.as_ref().filter(|args| args.resume) {
            if active.is_some() {
                return Err(error(
                    "A task is already active. Read spec_context without resume.",
                ));
            }
            if call.turn.mode() == ModeKind::Plan
                || call.turn.extension_data.get::<Cancelled>().is_some()
                || call.cancellation_token.is_cancelled()
            {
                return Err(error("Only read-only lookup is available. Omit resume."));
            }
            let feature = args.feature.clone().ok_or_else(|| {
                error("Specify the exact feature to resume. Clarify ambiguous requests first.")
            })?;
            let task = Task::new(project.clone(), State::Restored { feature });
            // Validate the entire lookup before remembering the selection.
            let result = memory::context(Some(&task), env, &project, args, budget).await?;
            if call.cancellation_token.is_cancelled() {
                return Err(error("Cancelled. The saved task was not selected."));
            }
            *active = Some(task);
            return Ok(result);
        }
        if let Some(args) = lookup {
            // Inspecting a second executor must neither expose nor discard the first task.
            let visible = active.as_ref().filter(|task| project.matches(task));
            return memory::context(visible, env, &project, &args, budget).await;
        }
        if active.as_ref().is_some_and(|task| !project.matches(task)) {
            *active = None;
        }
        if call.turn.extension_data.get::<Cancelled>().is_some()
            || call.cancellation_token.is_cancelled()
        {
            return Err(error("Cancelled. Stop and wait for a new user request."));
        }
        match self {
            Self::Continue => {
                memory::resume(&mut active, &call.turn, env, parse_arguments(arguments)?).await
            }
            Self::Finish => memory::finish(&mut active, parse_arguments(arguments)?),
            Self::Submit => {
                let parsed = parse_arguments::<Proposal>(arguments);
                if let Some(task) = active.as_ref()
                    && matches!(task.state, State::Approved(_))
                {
                    // An unchanged resubmission must not open a dialog, silently
                    // authorize work, or replace the task. Continue rechecks disk.
                    if let Ok(proposal) = &parsed
                        && task.feature() == proposal.feature
                        && proposal
                            .requirements
                            .as_deref()
                            .is_none_or(|text| Some(text) == task.review_requirements())
                    {
                        return Err(error(
                            "Already approved. For this task use continue_spec with the ID from spec_context. For changed requirements submit the full revision and requirements_version. For an independent task finish_spec first.",
                        ));
                    }
                    // A new scope invalidates the previous grant even on errors.
                    *active = None;
                }
                let proposal = parsed?;
                if !valid_feature(&proposal.feature) {
                    return Err(error("Expected YYYY-MM-DD-kebab-case"));
                }
                let previous = active.take();
                let specs_dir = project.specs_dir.clone();
                let mut task = Task::new(
                    project,
                    State::Revision {
                        proposal: Box::new(proposal.clone()),
                        feedback: String::new(),
                    },
                );
                if let Some(previous) = previous
                    && previous.feature() == proposal.feature
                    && !matches!(previous.state, State::Approved(_))
                {
                    task.id = previous.id;
                }
                let result = submit(call, env, specs_dir, proposal, &mut task).await;
                // Keep the unapproved proposal after a validation, conflict or I/O error.
                // Cancellation is explicit abandonment, including a dismissed dialog.
                if call.turn.extension_data.get::<Cancelled>().is_none()
                    && !call.cancellation_token.is_cancelled()
                {
                    *active = Some(task);
                }
                result
            }
            Self::Context | Self::Inspect | Self::Repository => unreachable!(),
        }
    }
}

async fn ask(
    call: &ToolInvocation,
    header: &str,
    question: String,
    choices: &[(&str, &str)],
) -> Result<String, FunctionCallError> {
    let question_id = SpecTool::Submit.name();
    let args = RequestUserInputArgs {
        questions: vec![RequestUserInputQuestion {
            id: question_id.to_string(),
            header: header.into(),
            question,
            is_other: false,
            is_secret: false,
            options: Some(
                choices
                    .iter()
                    .map(|(label, description)| RequestUserInputQuestionOption {
                        label: label.to_string(),
                        description: description.to_string(),
                    })
                    .collect(),
            ),
        }],
        is_blocking: true,
        auto_resolution_ms: None,
    };
    let response = tokio::select! {
        _ = call.cancellation_token.cancelled() => None,
        response = call.session.prompt_user(&call.turn, call.call_id.clone().into(), args, false) => response,
    };
    let answers = response
        .as_ref()
        .and_then(|r| r.answers.get(question_id))
        .map(|a| a.answers.as_slice())
        .unwrap_or_default();
    if answers.is_empty() || answers[0] == CANCEL || call.cancellation_token.is_cancelled() {
        call.turn.extension_data.insert(Cancelled);
        return Err(error("Cancelled. Stop and wait for the user."));
    }
    Ok(answers.join("\n"))
}

#[derive(Clone, Default, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    feature: String,
    summary: String,
    mission: Option<String>,
    tech_stack: Option<String>,
    roadmap: Option<String>,
    project_decisions: Option<String>,
    feature_decisions: Option<String>,
    requirements: Option<String>,
    requirements_version: Option<String>,
    plan: Option<String>,
    validation: Option<String>,
}

fn valid_feature(name: &str) -> bool {
    name.len() <= 100
        && name.as_bytes().get(10) == Some(&b'-')
        && name.get(..10).is_some_and(|date| {
            chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok_and(|d| d.to_string() == date)
        })
        && name[11..].split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

struct Document {
    path: PathUri,
    original: Option<String>,
    content: String,
}

async fn read_doc(env: &TurnEnvironment, path: &PathUri) -> io::Result<Option<String>> {
    let fs = env.environment().get_filesystem();
    let sandbox = env.sandbox_context(None);
    match fs
        .read_file_text(
            path,
            ReadFileOptions {
                follow_symlinks: false,
            },
            Some(&sandbox),
        )
        .await
    {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

async fn project_root(env: &TurnEnvironment) -> io::Result<PathUri> {
    Ok(nearest_repository(env, env.cwd())
        .await?
        .unwrap_or_else(|| env.cwd().clone()))
}

async fn nearest_repository(env: &TurnEnvironment, cwd: &PathUri) -> io::Result<Option<PathUri>> {
    let fs = env.environment().get_filesystem();
    let sandbox = env.sandbox_context(None);
    for dir in cwd.ancestors() {
        let marker = dir.join(".git").map_err(io::Error::other)?;
        if fs
            .get_metadata(
                &marker,
                GetMetadataOptions {
                    follow_symlinks: false,
                },
                Some(&sandbox),
            )
            .await
            .is_ok()
        {
            return Ok(Some(dir));
        }
    }
    Ok(None)
}

// Keep the prompt readable in plain-text clients too. The terminal emphasizes
// the first line and separates the document details after the blank line.
fn approval_summary(summary: &str) -> String {
    let mut lines = summary
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let mut result = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        result.push_str("\n• ");
        result.push_str(
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("• "))
                .unwrap_or(line),
        );
    }
    result
}

fn revision_preview(previous: &str, updated: &str) -> String {
    let mut diff = similar::TextDiff::configure()
        .timeout(std::time::Duration::from_millis(100))
        .diff_lines(previous, updated)
        .unified_diff()
        .context_radius(1)
        .to_string();
    diff.retain(|c| !c.is_control() || c == '\n');
    if let Some((end, _)) = diff.char_indices().nth(1200) {
        diff.truncate(end);
        diff.push_str("\n… Показан фрагмент изменений.");
    }
    format!("Изменить requirements.md\n{diff}")
}

async fn submit(
    call: &ToolInvocation,
    env: &TurnEnvironment,
    specs_dir: PathUri,
    proposal: Proposal,
    task: &mut Task,
) -> Result<String, FunctionCallError> {
    let feature = &proposal.feature;
    let summary = &proposal.summary;
    if summary.trim().is_empty()
        || summary.chars().count() > 600
        || summary.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(error("Expected a short, plain-text summary"));
    }
    let folder = specs_dir.join_descendant(feature).map_err(error)?;
    let display_folder = folder.inferred_native_path_string();
    let sandbox = env.sandbox_context(None);
    let policy = sandbox.permissions.file_system_sandbox_policy();
    let mut docs = Vec::new();
    let mut missing = Vec::new();
    let mut shared = Vec::new();
    let mut approved_requirements = None;
    let mut revision = None;
    for file in memory::spec_files(Some(feature)) {
        let name = file.path;
        let body = (file.body)(&proposal);
        let path = specs_dir.join_descendant(&name).map_err(error)?;
        let original = read_doc(env, &path).await.map_err(error)?;
        let replacing = original.is_some() && body.is_some() && original.as_deref() != body;
        if file.key == "requirements" && (replacing || proposal.requirements_version.is_some()) {
            if body.is_none()
                || original
                    .as_ref()
                    .is_some_and(|text| text.len() > MAX_DOC_BYTES || text.contains('\0'))
                || original.as_deref().map(memory::requirements_version)
                    != proposal.requirements_version
            {
                return Err(error(
                    "Stale or incomplete requirements revision. Read spec_context and submit the full replacement with its current requirements_version.",
                ));
            }
        } else if replacing {
            return Err(error(format!(
                "Preserve existing specs/{name}. Read it and omit its field. Synchronize changes after approval."
            )));
        }
        // Old six-file specs can be approved without inventing historical reasons.
        // Only missing decision logs get a heading, shown among the files to create.
        let content = body
            .or(original.as_deref())
            .or(file.empty_log)
            .ok_or_else(|| {
                error(format!(
                    "Supply {} Markdown for missing specs/{name}",
                    file.key
                ))
            })?
            .to_owned();
        if content.trim().is_empty() || content.len() > MAX_DOC_BYTES || content.contains('\0') {
            return Err(error(format!(
                "Invalid or oversized Markdown for specs/{name}"
            )));
        }
        if file.key == "requirements" {
            if let Some(previous) = &original
                && previous != &content
            {
                revision = Some(revision_preview(previous, &content));
            }
            approved_requirements = Some(content.clone());
        }
        if original.as_ref() != Some(&content)
            && !policy.can_write_path(&path, &sandbox.policy_context())
        {
            return Err(error(format!(
                "Cannot save {path} within the current permissions. Reopen the project with write access to {} and retry. Preserve the existing documents.",
                specs_dir.inferred_native_path_string()
            )));
        }
        if original.is_none() {
            if let Some((_, file)) = name.split_once('/') {
                missing.push(file.to_owned());
            } else {
                shared.push(name);
            }
        }
        docs.push(Document {
            path,
            original,
            content,
        });
    }
    let create = !missing.is_empty() || !shared.is_empty();
    let mut actions = Vec::new();
    if !shared.is_empty() {
        actions.push(format!("В specs/ создать {}", shared.join(", ")));
    }
    if !missing.is_empty() {
        actions.push(format!("В папке задачи создать {}", missing.join(", ")));
    }
    let header = if revision.is_some() {
        "Изменение требований"
    } else {
        "Согласование задачи"
    };
    actions.extend(revision);
    if actions.is_empty() {
        actions.push("Использовать существующие документы.".into());
    }
    let action = actions.join("\n");
    let path = folder
        .relative_path_from(env.cwd())
        .unwrap_or_else(|| display_folder.clone());
    let overview = approval_summary(summary);
    let reply = ask(
        call,
        header,
        format!("{overview}\n\nСпека  {path}\n{action}"),
        &[
            ("Уточнить", "Изменить черновик без записи."),
            (APPROVE, "Сохранить спеку и начать работу по ней."),
            (CANCEL, "Остановить работу без правок."),
        ],
    )
    .await?;
    if reply != APPROVE {
        if let State::Revision { feedback, .. } = &mut task.state {
            feedback.clone_from(&reply);
        }
        return Err(error(format!(
            "Not approved. Discuss the requested changes and wait. User response: {reply}"
        )));
    }
    // The repository may have gained its own specs while a fallback path was shown.
    let root = project_root(env).await.map_err(error)?;
    if !Project::resolve(env, root)
        .await
        .map_err(error)?
        .matches(task)
    {
        return Err(error(
            "Spec location changed during approval. Re-read spec_context and resubmit.",
        ));
    }
    // Re-check all originals before the first write, including documents we reuse.
    for doc in &docs {
        if read_doc(env, &doc.path).await.map_err(error)? != doc.original {
            return Err(error(format!(
                "{} changed during approval. Re-read and resubmit.",
                doc.path
            )));
        }
    }
    let fs = env.environment().get_filesystem();
    if create {
        fs.create_directory(
            &folder,
            CreateDirectoryOptions {
                recursive: true,
                follow_symlinks: false,
            },
            Some(&sandbox),
        )
        .await
        .map_err(error)?;
    }
    // Finish creating missing files before changing an existing agreement.
    docs.sort_by_key(|doc| doc.original.is_some());
    for doc in &docs {
        if doc.original.as_ref() != Some(&doc.content) {
            if call.cancellation_token.is_cancelled() {
                return Err(error("Cancelled. Check specs/ before retrying."));
            }
            fs.write_file_checked(
                &doc.path,
                doc.content.as_bytes().to_vec(),
                doc.original.as_ref().map(|text| text.as_bytes().to_vec()),
                Some(&sandbox),
            )
            .await
            .map_err(error)?;
        }
    }
    for doc in &docs {
        if read_doc(env, &doc.path).await.map_err(error)?.as_ref() != Some(&doc.content) {
            return Err(error(format!(
                "Could not verify {}. Re-read and resubmit.",
                doc.path
            )));
        }
    }
    if call.cancellation_token.is_cancelled() {
        return Err(error("Cancelled before completing spec verification"));
    }
    task.approve(
        &call.turn,
        feature.clone(),
        summary.clone(),
        approved_requirements.expect("document set includes requirements"),
    );
    Ok(format!(
        "Approved and verified {display_folder}/. Task ID {}. Keep the task open across follow-ups. Use continue_spec for the same scope. Update documents before dependent work.",
        task.id
    ))
}

#[derive(Deserialize)]
struct Inspect {
    path: String,
    offset: Option<usize>,
}

async fn inspect(env: &TurnEnvironment, input: Inspect) -> io::Result<String> {
    let root = project_root(env).await?;
    let path = root
        .join_descendant(&input.path)
        .map_err(io::Error::other)?;
    let offset = input.offset.unwrap_or_default();
    let fs = env.environment().get_filesystem();
    let sandbox = env.sandbox_context(None);
    let meta = fs
        .get_metadata(
            &path,
            GetMetadataOptions {
                follow_symlinks: false,
            },
            Some(&sandbox),
        )
        .await?;
    if meta.is_directory {
        let mut entries = fs.read_directory(&path, Some(&sandbox)).await?;
        entries.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        return Ok(entries
            .into_iter()
            .skip(offset)
            .take(200)
            .map(|entry| {
                if entry.is_directory {
                    format!("{}/", entry.file_name)
                } else {
                    entry.file_name
                }
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    if !meta.is_file || meta.size > 4 * 1024 * 1024 {
        return Err(io::Error::other("Expected a text file up to 4 MiB"));
    }
    let text = fs
        .read_file_text(
            &path,
            ReadFileOptions {
                follow_symlinks: false,
            },
            Some(&sandbox),
        )
        .await?;
    Ok(text
        .lines()
        .skip(offset)
        .take(200)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(24000)
        .collect())
}

#[cfg(test)]
#[path = "spec_workflow_tests.rs"]
mod tests;
