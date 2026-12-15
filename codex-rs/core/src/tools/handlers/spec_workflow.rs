//! Interactive CLI tasks start with read-only tools. Approval is local to the live
//! turn, never reconstructed from model messages, transcripts, or files on disk.
use crate::function_tool::FunctionCallError;
use crate::session::turn_context::TurnContext;
use crate::session::turn_context::TurnEnvironment;
use crate::tools::context::FunctionToolOutput;
use crate::tools::context::ToolInvocation;
use crate::tools::context::ToolOutput;
use crate::tools::context::ToolPayload;
use crate::tools::context::boxed_tool_output;
use crate::tools::handlers::parse_arguments;
use crate::tools::handlers::selected_executor;
use crate::tools::registry::CoreToolRuntime;
use crate::tools::registry::ToolExecutor;
use crate::tools::registry::ToolExposure;
use crate::tools::registry::ToolRegistry;
use codex_exec_server::CreateDirectoryOptions;
use codex_exec_server::GetMetadataOptions;
use codex_exec_server::ReadFileOptions;
use codex_exec_server::WriteFileOptions;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::SessionSource;
use codex_protocol::request_user_input::RequestUserInputArgs;
use codex_protocol::request_user_input::RequestUserInputQuestion;
use codex_protocol::request_user_input::RequestUserInputQuestionOption;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolName;
use codex_tools::ToolSpec;
use codex_utils_path_uri::PathUri;
use serde::Deserialize;
use std::io;
use tokio::sync::Mutex;

const APPROVE: &str = "Согласовать и начать";
const CANCEL: &str = "Отменить";
const MAX_DOC_BYTES: usize = 128 * 1024;

#[derive(Default)]
enum Stage {
    #[default]
    Initial,
    Drafting,
    Cancelled,
    Approved,
}

#[derive(Default)]
struct Workflow(Mutex<Stage>);

fn enabled(turn: &TurnContext) -> bool {
    matches!(turn.session_source, SessionSource::Cli)
        && turn.config.include_collaboration_mode_instructions
        && !turn.root_capabilities_restricted
}

pub(crate) fn require_approval(turn: &TurnContext) -> Result<(), FunctionCallError> {
    if !enabled(turn) {
        return Ok(());
    }
    if turn.mode() == ModeKind::Plan {
        return Err(error(
            "Plan is read-only. Use inspect_project for files and directories.",
        ));
    }
    if let Some(state) = turn.extension_data.get::<Workflow>()
        && let Ok(stage) = state.0.try_lock()
        && matches!(*stage, Stage::Approved)
    {
        return Ok(());
    }
    Err(error(
        "Spec approval required. Use inspect_project for read-only work. For changes, use begin_spec if needed, then submit_spec and wait for approval and successful saving.",
    ))
}

pub(crate) fn register(turn: &TurnContext, registry: &mut ToolRegistry) {
    if enabled(turn) {
        registry.add_with_exposure(SpecTool::Inspect, ToolExposure::DirectModelOnly);
        if turn.mode() != ModeKind::Plan {
            registry.add_with_exposure(SpecTool::Begin, ToolExposure::DirectModelOnly);
            registry.add_with_exposure(SpecTool::Submit, ToolExposure::DirectModelOnly);
        }
    }
}

fn error(message: impl ToString) -> FunctionCallError {
    FunctionCallError::RespondToModel(message.to_string())
}

enum SpecTool {
    Inspect,
    Begin,
    Submit,
}

impl CoreToolRuntime for SpecTool {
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
            Self::Begin => (
                "Ask the user once how they want to provide a spec for a new change. Skip if they already chose.",
                &[],
                &[],
            ),
            Self::Submit => (
                "Ask for approval of the short draft shown in chat. Supply Markdown for missing files only. Reuse existing files unchanged. Wait for successful saving before editing.",
                &[
                    ("feature", "Folder name only, YYYY-MM-DD-kebab-case"),
                    (
                        "summary",
                        "Brief scope, first component and success criterion in the user's language (up to 600 characters).",
                    ),
                    ("mission", "mission.md"),
                    ("tech_stack", "tech-stack.md"),
                    ("roadmap", "roadmap.md"),
                    ("requirements", "requirements.md"),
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
                    .map(|(key, help)| {
                        let description = Some(help.to_string());
                        let schema = if *key == "offset" {
                            JsonSchema::integer(description)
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
            Self::Begin => "begin_spec",
            Self::Submit => "submit_spec",
        }
    }

    async fn run(&self, call: ToolInvocation) -> Result<Box<dyn ToolOutput>, FunctionCallError> {
        let ToolPayload::Function { arguments } = &call.payload else {
            return Err(error("Expected function arguments"));
        };
        let text = match self {
            Self::Inspect => {
                let env = selected_executor(&call.environments, &call.step_context.environments)?;
                inspect(env, parse_arguments(arguments)?)
                    .await
                    .map_err(error)?
            }
            Self::Begin | Self::Submit => {
                if !enabled(&call.turn) || call.turn.mode() == ModeKind::Plan {
                    return Err(error("Spec approval unavailable here"));
                }
                let state = call.turn.extension_data.get_or_init(Workflow::default);
                let mut stage = state
                    .0
                    .try_lock()
                    .map_err(|_| error("A spec dialog is already open"))?;
                if matches!(*stage, Stage::Cancelled) {
                    return Err(error("Cancelled. Stop and wait for a new user request."));
                }
                if matches!(self, Self::Begin) {
                    if !matches!(*stage, Stage::Initial) {
                        return Err(error(
                            "The spec interview has already started. Do not repeat it.",
                        ));
                    }
                    *stage = Stage::Cancelled;
                    let reply = ask(
                        &call,
                        "У тебя уже есть спека или составим её вместе?".into(),
                        &[
                            (
                                "Составим вместе",
                                "Агент изучит проект и задаст по одному вопросу.",
                            ),
                            ("Есть спека", "Укажи путь или вставь текст."),
                            ("Напишу сам", "Агент подождёт твоего черновика."),
                            (CANCEL, "Остановить работу без правок."),
                        ],
                    )
                    .await?;
                    *stage = Stage::Drafting;
                    reply
                } else {
                    // A revised proposal invalidates the previous grant, including on errors.
                    *stage = Stage::Drafting;
                    let proposal: Proposal = parse_arguments(arguments)?;
                    submit(&call, proposal, &mut stage).await?
                }
            }
        };
        Ok(boxed_tool_output(FunctionToolOutput::from_text(
            text,
            Some(true),
        )))
    }
}

async fn ask(
    call: &ToolInvocation,
    question: String,
    choices: &[(&str, &str)],
) -> Result<String, FunctionCallError> {
    let args = RequestUserInputArgs {
        questions: vec![RequestUserInputQuestion {
            id: call.tool_name.name.clone(),
            header: "Спецификация".into(),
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
    let response = call
        .session
        .prompt_user(&call.turn, call.call_id.clone().into(), args, false)
        .await;
    let answers = response
        .as_ref()
        .and_then(|r| r.answers.get(&call.tool_name.name))
        .map(|a| a.answers.as_slice())
        .unwrap_or_default();
    if answers.is_empty() || answers[0] == CANCEL || call.cancellation_token.is_cancelled() {
        return Err(error("Cancelled. Stop and wait for the user."));
    }
    Ok(answers.join("\n"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    feature: String,
    summary: String,
    mission: Option<String>,
    tech_stack: Option<String>,
    roadmap: Option<String>,
    requirements: Option<String>,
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
    let fs = env.environment().get_filesystem();
    let sandbox = env.sandbox_context(None);
    for dir in env.cwd().ancestors() {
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
            return Ok(dir);
        }
    }
    Ok(env.cwd().clone())
}

async fn submit(
    call: &ToolInvocation,
    proposal: Proposal,
    stage: &mut Stage,
) -> Result<String, FunctionCallError> {
    let Proposal {
        feature,
        summary,
        mission,
        tech_stack,
        roadmap,
        requirements,
        plan,
        validation,
    } = proposal;
    if !valid_feature(&feature)
        || summary.trim().is_empty()
        || summary.chars().count() > 600
        || summary.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(error(
            "Expected YYYY-MM-DD-kebab-case and a short, plain-text summary",
        ));
    }
    let env = selected_executor(&call.environments, &call.step_context.environments)?;
    let root = project_root(env).await.map_err(error)?;
    let folder = root
        .join_descendant(&format!("specs/{feature}"))
        .map_err(error)?;
    let mut docs = Vec::new();
    let mut missing = Vec::new();
    for (name, body) in [
        ("mission.md".to_string(), mission),
        ("tech-stack.md".to_string(), tech_stack),
        ("roadmap.md".to_string(), roadmap),
        (format!("{feature}/requirements.md"), requirements),
        (format!("{feature}/plan.md"), plan),
        (format!("{feature}/validation.md"), validation),
    ] {
        let path = root
            .join_descendant(&format!("specs/{name}"))
            .map_err(error)?;
        let original = read_doc(env, &path).await.map_err(error)?;
        if original.is_some() && body.is_some() && original != body {
            return Err(error(format!(
                "Preserve existing specs/{name}. Read it and omit its field. Synchronize changes after approval."
            )));
        }
        let content = body
            .or_else(|| original.clone())
            .ok_or_else(|| error(format!("Supply Markdown for missing specs/{name}")))?;
        if content.trim().is_empty() || content.len() > MAX_DOC_BYTES || content.contains('\0') {
            return Err(error(format!(
                "Invalid or oversized Markdown for specs/{name}"
            )));
        }
        if original.is_none() {
            missing.push(name);
        }
        docs.push(Document {
            path,
            original,
            content,
        });
    }
    let action = if missing.is_empty() {
        "Использовать существующие документы.".to_string()
    } else {
        format!("Создать в specs/ — {}", missing.join(", "))
    };
    *stage = Stage::Cancelled;
    let reply = ask(
        call,
        format!("specs/{feature}/\n{summary}\n{action}"),
        &[
            ("Уточнить", "Обсудить изменения без записи."),
            (APPROVE, "Сохранить спеку и разрешить работу над задачей."),
            (CANCEL, "Остановить работу без правок."),
        ],
    )
    .await?;
    *stage = Stage::Drafting;
    if reply != APPROVE {
        return Err(error(format!(
            "Not approved. Discuss the requested changes and wait. User response: {reply}"
        )));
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
    let sandbox = env.sandbox_context(None);
    let fs = env.environment().get_filesystem();
    if !missing.is_empty() {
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
    for doc in &docs {
        if doc.original.is_none() {
            if call.cancellation_token.is_cancelled()
                || read_doc(env, &doc.path).await.map_err(error)?.is_some()
            {
                return Err(error(
                    "Cancelled or destination changed. Check specs/ before retrying.",
                ));
            }
            fs.write_file(
                &doc.path,
                doc.content.as_bytes().to_vec(),
                WriteFileOptions {
                    follow_symlinks: false,
                },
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
    *stage = Stage::Approved;
    Ok(format!(
        "Approved and verified specs/{feature}/. Synchronize existing documents and roadmap before implementation."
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
