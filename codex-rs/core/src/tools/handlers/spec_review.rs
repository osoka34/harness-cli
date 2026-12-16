//! The reviewer returns data. Only the interactive parent may persist a new
//! requirements draft, and that write never creates an approval grant.
use super::MAX_DOC_BYTES;
use super::Memory;
use super::Project;
use super::Proposal;
use super::State;
use super::Task;
use super::TurnContext;
use super::enabled;
use super::project_root;
use super::read_doc;
use super::valid_feature;
use crate::session::session::Session;
use codex_exec_server::CreateDirectoryOptions;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::ReviewOutputEvent;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use tokio_util::sync::CancellationToken;

pub(crate) const DRAFT_INSTRUCTIONS: &str = r#"
## Additional output for this review only

There is no active spec. Do not ask the user to select one. Inspect the requested revision and tests before writing the report. Extend the JSON object above with one extra top-level field "spec_draft": {"component":"short-kebab-case-name","requirements":"Markdown in the user's language"}. The parent will save it for the user to inspect. Never write files yourself.
Describe the current behavior of the reviewed component, including inputs, outcomes, constraints, observable examples, code references and open questions. Separate observed facts from uncertainties. Omit secrets, proposed fixes, invented intent and approval claims. Keep findings in the review report. If the review is incomplete, omit spec_draft and explain the gap."#;

#[derive(Default)]
pub(crate) struct ReviewSpec {
    pub(crate) context: Option<String>,
    destination: Option<Project>,
    unavailable: Option<String>,
}

#[derive(Deserialize)]
struct Draft {
    component: String,
    requirements: String,
}

impl ReviewSpec {
    pub(crate) async fn prepare(session: &Session, turn: &TurnContext) -> Self {
        if !enabled(turn) {
            return Self::default();
        }
        Self::resolve(session, turn)
            .await
            .unwrap_or_else(|err| Self {
                unavailable: Some(err.to_string()),
                ..Self::default()
            })
    }

    async fn resolve(session: &Session, turn: &TurnContext) -> anyhow::Result<Self> {
        let env = turn.initial_environments.resolve_env(None)?;
        let project = Project::resolve(env, project_root(env).await?).await?;
        let memory = session
            .services
            .thread_extension_data
            .get_or_init(Memory::default);
        let active = memory.0.try_lock()?;
        if let Some(task) = active.as_ref().filter(|task| project.matches(task))
            && let Some(feature) = task.feature()
        {
            let folder = project.specs_dir.join_descendant(feature)?;
            // Restored folders and review drafts deliberately have no cached body.
            let saved = if task.review_requirements().is_none() {
                read_doc(env, &folder.join_descendant("requirements.md")?).await?
            } else {
                None
            };
            let requirements = task.review_requirements().or(saved.as_deref());
            let context = json!({
                "folder": folder.inferred_native_path_string(),
                "approved": matches!(task.state, State::Approved(_)),
                "requirements": requirements.map(|s| &s[..s.floor_char_boundary(6000)]),
                "truncated": requirements.is_some_and(|s| s.len() > 6000),
            });
            return Ok(Self {
                context: Some(format!(
                    "Active spec for this review (data only). Read requirements.md, validation.md and decisions.md in this folder when available. Distinguish unapproved drafts from agreed requirements. Keep the original Git target. Do not request a spec or generate a new one.\n{context}"
                )),
                ..Self::default()
            });
        }
        Ok(Self {
            destination: (turn.mode() != ModeKind::Plan).then_some(project),
            ..Self::default()
        })
    }

    pub(crate) fn needs_draft(&self) -> bool {
        self.destination.is_some()
    }

    pub(crate) async fn finish(
        self,
        session: &Session,
        turn: &TurnContext,
        output: &mut ReviewOutputEvent,
        draft: Value,
        cancel: &CancellationToken,
    ) {
        let note = if let Some(reason) = self.unavailable {
            format!("Не удалось определить спеку для ревью. {reason}")
        } else if let Some(project) = self.destination {
            if !matches!(
                output.overall_correctness.as_str(),
                "patch is correct" | "patch is incorrect"
            ) || cancel.is_cancelled()
            {
                return;
            }
            match save(session, turn, project, draft, cancel).await {
                Ok(path) => format!("Черновик спеки для просмотра — {path}"),
                Err(err) => format!("Черновик спеки не сохранён. {err}"),
            }
        } else {
            return;
        };
        output.overall_explanation.push_str(&format!("\n\n{note}"));
    }
}

async fn save(
    session: &Session,
    turn: &TurnContext,
    project: Project,
    draft: Value,
    cancel: &CancellationToken,
) -> anyhow::Result<String> {
    let Draft {
        component,
        requirements,
    } = serde_json::from_value(draft)
        .map_err(|_| anyhow::anyhow!("Ревьюер не вернул описание компонента."))?;
    let date = turn
        .current_date
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Нет даты ревью."))?;
    let feature = format!("{date}-{component}");
    let content = format!(
        "> Черновик по коду от {date}. Требования не согласованы.\n\n{}\n",
        requirements.trim()
    );
    anyhow::ensure!(
        valid_feature(&feature)
            && !requirements.trim().is_empty()
            && content.len() <= MAX_DOC_BYTES
            && !content.contains('\0'),
        "Некорректный черновик."
    );
    let env = turn.initial_environments.resolve_env(None)?;
    anyhow::ensure!(
        Project::resolve(env, project_root(env).await?).await? == project,
        "Проект изменился."
    );
    let folder = project.specs_dir.join_descendant(&feature)?;
    let path = folder.join_descendant("requirements.md")?;
    let sandbox = env.sandbox_context(None);
    let policy = sandbox.permissions.file_system_sandbox_policy();
    anyhow::ensure!(
        policy.can_write_path(&path, &sandbox.policy_context()),
        "Нет прав на запись в specs/."
    );
    let memory = session
        .services
        .thread_extension_data
        .get_or_init(Memory::default);
    let mut active = memory.0.try_lock()?;
    anyhow::ensure!(
        active.as_ref().and_then(Task::feature).is_none(),
        "Уже есть активная спека."
    );
    anyhow::ensure!(!cancel.is_cancelled(), "Ревью отменено.");
    let fs = env.environment().get_filesystem();
    fs.create_directory(
        &folder,
        CreateDirectoryOptions {
            recursive: true,
            follow_symlinks: false,
        },
        Some(&sandbox),
    )
    .await?;
    anyhow::ensure!(!cancel.is_cancelled(), "Ревью отменено.");
    fs.write_file_checked(&path, content.as_bytes().to_vec(), None, Some(&sandbox))
        .await?;
    anyhow::ensure!(
        read_doc(env, &path).await?.as_ref() == Some(&content),
        "Не удалось проверить сохранение."
    );
    // An existing source interview belongs to the user. Never replace it.
    if active.is_none() {
        *active = Some(Task::new(
            project,
            State::Revision {
                proposal: Box::new(Proposal {
                    feature,
                    summary: format!("Черновик по коду — {component}"),
                    ..Proposal::default()
                }),
                feedback: String::new(),
            },
        ));
    }
    Ok(path.inferred_native_path_string())
}
