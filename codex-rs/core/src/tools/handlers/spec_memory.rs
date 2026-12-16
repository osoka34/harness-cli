//! Only a live chat can hold an approval. Disk discovery returns ordinary tool
//! output and never recreates a grant from files or a serialized conversation.
use super::MAX_DOC_BYTES;
use super::Proposal;
use super::error;
use super::read_doc;
use super::valid_feature;
use crate::function_tool::FunctionCallError;
use crate::session::turn_context::TurnContext;
use crate::session::turn_context::TurnEnvironment;
use codex_exec_server::GetMetadataOptions;
use codex_utils_path_uri::PathUri;
use serde::Deserialize;
use serde_json::json;
use sha1::Digest;
use sha1::Sha1;
use std::io;
use std::sync::Arc;
use std::sync::Weak;
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Memory(pub(super) Mutex<Option<Task>>);

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Project {
    root: PathUri,
    pub(super) specs_dir: PathUri,
    pub(super) environment: String,
}

impl Project {
    pub(super) async fn resolve(env: &TurnEnvironment, root: PathUri) -> io::Result<Self> {
        let shared = root.join_descendant("specs").map_err(io::Error::other)?;
        let mut specs_dir = shared.clone();
        if env.cwd() != &root && !specs_exist(env, &shared).await? {
            // Keep the Git root for inspection and project identity. Reuse an existing
            // local set even if a later session can also write at the repository root.
            let local = env
                .cwd()
                .join_descendant("specs")
                .map_err(io::Error::other)?;
            let sandbox = env.sandbox_context(None);
            let policy = sandbox.permissions.file_system_sandbox_policy();
            let context = sandbox.policy_context();
            if specs_exist(env, &local).await?
                || (!policy.can_write_path(&shared, &context)
                    && policy.can_write_path(&local, &context))
            {
                specs_dir = local;
            }
        }
        Ok(Self {
            root,
            specs_dir,
            environment: env.selection.environment_id.clone(),
        })
    }

    pub(super) fn matches(&self, task: &Task) -> bool {
        *self == task.project
    }
}

async fn specs_exist(env: &TurnEnvironment, path: &PathUri) -> io::Result<bool> {
    let fs = env.environment().get_filesystem();
    let sandbox = env.sandbox_context(None);
    match fs
        .get_metadata(
            path,
            GetMetadataOptions {
                follow_symlinks: false,
            },
            Some(&sandbox),
        )
        .await
    {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) struct Task {
    pub(super) id: Uuid,
    project: Project,
    pub(super) state: State,
}

pub(super) enum State {
    Interview {
        source: String,
    },
    // A folder selected for follow-up in this chat. Keep its contents on disk
    // so the next lookup sees manual edits. This state never owns a grant.
    Restored {
        feature: String,
    },
    Revision {
        proposal: Box<Proposal>,
        feedback: String,
    },
    Approved(Approval),
}

pub(super) struct Approval {
    feature: String,
    summary: String,
    requirements: String,
    // This is the only strong reference. Switching tasks or reauthorizing
    // another turn invalidates the old turn, even for delayed tool calls.
    owner: Arc<Project>,
}

pub(super) struct Grant(pub(super) Weak<Project>);

impl Task {
    pub(super) fn new(project: Project, state: State) -> Self {
        Self {
            id: Uuid::new_v4(),
            project,
            state,
        }
    }

    pub(super) fn approve(
        &mut self,
        turn: &TurnContext,
        feature: String,
        summary: String,
        requirements: String,
    ) {
        let owner = Arc::new(self.project.clone());
        turn.extension_data.insert(Grant(Arc::downgrade(&owner)));
        self.state = State::Approved(Approval {
            feature,
            summary,
            requirements,
            owner,
        });
    }

    pub(super) fn feature(&self) -> Option<&str> {
        match &self.state {
            State::Interview { .. } => None,
            State::Restored { feature } => Some(feature),
            State::Revision { proposal, .. } => Some(&proposal.feature),
            State::Approved(approval) => Some(&approval.feature),
        }
    }

    // Keep the author's conversation, feedback and approval token out of the reviewer.
    pub(super) fn review_requirements(&self) -> Option<&str> {
        match &self.state {
            State::Interview { .. } | State::Restored { .. } => None,
            State::Revision { proposal, .. } => proposal.requirements.as_deref(),
            State::Approved(approval) => Some(&approval.requirements),
        }
    }

    fn description(&self, limit: usize) -> serde_json::Value {
        let limit = limit.min(4000);
        match &self.state {
            State::Interview { source } => {
                json!({"task_id": self.id, "stage":"interview", "source":source})
            }
            State::Restored { feature } => {
                json!({"task_id":self.id, "stage":"restored", "feature":feature})
            }
            State::Revision { proposal, feedback } => {
                let mut draft = json!(proposal);
                let mut truncated_fields = Vec::new();
                // Keep the entire draft in memory, but bound tool output on long interviews.
                if let Some(fields) = draft.as_object_mut() {
                    for (key, field) in fields.iter_mut() {
                        if let serde_json::Value::String(text) = field
                            && text.len() > limit
                        {
                            truncated_fields.push(key.clone());
                            text.truncate(text.floor_char_boundary(limit));
                            text.push_str("…");
                        }
                    }
                }
                if feedback.len() > limit {
                    truncated_fields.push("feedback".into());
                }
                json!({
                    "task_id":self.id, "stage":"draft", "feature":proposal.feature,
                    "draft":draft, "feedback":excerpt("feedback", feedback, limit),
                    "truncated_fields":truncated_fields,
                })
            }
            State::Approved(approval) => {
                json!({"task_id": self.id, "stage":"approved", "feature":approval.feature, "summary":excerpt("summary", &approval.summary, limit)})
            }
        }
    }

    fn draft_page(
        &self,
        field: &str,
        offset: usize,
        budget: usize,
    ) -> Result<String, FunctionCallError> {
        let State::Revision { proposal, feedback } = &self.state else {
            return Err(error("No draft is active in this project."));
        };
        let text = match field {
            "feedback" => Some(feedback.as_str()),
            "feature" => Some(proposal.feature.as_str()),
            "summary" => Some(proposal.summary.as_str()),
            "requirements_version" => proposal.requirements_version.as_deref(),
            _ => spec_files(Some(&proposal.feature))
                .find(|file| file.key == field)
                .and_then(|file| (file.body)(proposal)),
        }
        .ok_or_else(|| {
            error("Unknown or missing draft field. Check active_task.truncated_fields.")
        })?;
        let remaining = text
            .get(offset..)
            .ok_or_else(|| error("Invalid draft offset. Use zero or the returned next_offset."))?;
        // Account for JSON escapes as well as the envelope. Never return an empty
        // intermediate page or a cursor inside a UTF-8 character.
        let mut size = remaining.len().min(budget);
        loop {
            let end = offset + remaining.floor_char_boundary(size);
            if end == offset && end < text.len() {
                return Err(error("Draft page exceeds the tool output budget."));
            }
            let output = json!({
                "task_id":self.id, "draft_field":field, "offset":offset,
                "text":&text[offset..end], "next_offset":(end < text.len()).then_some(end),
            })
            .to_string();
            if output.len() <= budget {
                return Ok(output);
            }
            if size == 0 {
                return Err(error("Draft page exceeds the tool output budget."));
            }
            size /= 2;
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Continuation {
    task_id: Uuid,
    feature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Finish {
    task_id: Uuid,
}

pub(super) fn finish(active: &mut Option<Task>, args: Finish) -> Result<String, FunctionCallError> {
    if !active.as_ref().is_some_and(|task| task.id == args.task_id) {
        return Err(error("No matching active task. Check spec_context."));
    }
    *active = None;
    Ok("Task closed. The next change requires its own agreement.".into())
}

pub(super) async fn resume(
    active: &mut Option<Task>,
    turn: &TurnContext,
    env: &TurnEnvironment,
    args: Continuation,
) -> Result<String, FunctionCallError> {
    let Some(task) = active.as_ref() else {
        return Err(error(
            "No live agreement. Restore context with spec_context and request approval with submit_spec.",
        ));
    };
    let State::Approved(approval) = &task.state else {
        return Err(error(
            "Finish the current interview and use submit_spec before editing.",
        ));
    };
    if task.id != args.task_id || args.feature != approval.feature {
        return Err(error(
            "The task or feature does not match the live agreement. Use spec_context.",
        ));
    }
    // A failed check must also invalidate the previous turn's grant. A cancelled
    // read leaves the thread locked until another explicit approval.
    let mut task = active.take().expect("checked above");
    let State::Approved(approval) = &mut task.state else {
        unreachable!()
    };
    approval.owner = Arc::new(task.project.clone());
    for file in spec_files(Some(&args.feature)) {
        let name = file.path;
        let path = task
            .project
            .specs_dir
            .join_descendant(&name)
            .map_err(error)?;
        let text = read_doc(env, &path)
            .await
            .map_err(error)?
            .filter(|text| {
                !text.trim().is_empty() && text.len() <= MAX_DOC_BYTES && !text.contains('\0')
            })
            .ok_or_else(|| {
                error(format!(
                    "Missing or invalid specs/{name}. Re-read and submit_spec."
                ))
            })?;
        if file.key == "requirements" && text != approval.requirements {
            return Err(error(
                "Requirements changed. Show the difference and use submit_spec for a new approval.",
            ));
        }
    }
    turn.extension_data
        .insert(Grant(Arc::downgrade(&approval.owner)));
    let folder = task
        .project
        .specs_dir
        .join_descendant(&args.feature)
        .map_err(error)?
        .inferred_native_path_string();
    *active = Some(task);
    Ok(format!("Continuing {folder}/ within the approved scope."))
}

/// Keep the same path-to-input mapping for submission, lookup and continuation.
/// Without a selected feature only the shared project documents are visible.
pub(super) struct SpecFile {
    pub(super) path: String,
    pub(super) key: &'static str,
    pub(super) body: fn(&Proposal) -> Option<&str>,
    pub(super) empty_log: Option<&'static str>,
}

pub(super) fn spec_files(feature: Option<&str>) -> impl Iterator<Item = SpecFile> {
    let shared = [
        SpecFile {
            path: "mission.md".into(),
            key: "mission",
            body: |p| p.mission.as_deref(),
            empty_log: None,
        },
        SpecFile {
            path: "tech-stack.md".into(),
            key: "tech_stack",
            body: |p| p.tech_stack.as_deref(),
            empty_log: None,
        },
        SpecFile {
            path: "roadmap.md".into(),
            key: "roadmap",
            body: |p| p.roadmap.as_deref(),
            empty_log: None,
        },
        SpecFile {
            path: "decisions.md".into(),
            key: "project_decisions",
            body: |p| p.project_decisions.as_deref(),
            empty_log: Some("# Решения проекта\n"),
        },
    ];
    shared
        .into_iter()
        .chain(feature.into_iter().flat_map(|folder| {
            [
                SpecFile {
                    path: format!("{folder}/requirements.md"),
                    key: "requirements",
                    body: |p| p.requirements.as_deref(),
                    empty_log: None,
                },
                SpecFile {
                    path: format!("{folder}/plan.md"),
                    key: "plan",
                    body: |p| p.plan.as_deref(),
                    empty_log: None,
                },
                SpecFile {
                    path: format!("{folder}/validation.md"),
                    key: "validation",
                    body: |p| p.validation.as_deref(),
                    empty_log: None,
                },
                SpecFile {
                    path: format!("{folder}/decisions.md"),
                    key: "feature_decisions",
                    body: |p| p.feature_decisions.as_deref(),
                    empty_log: Some("# Решения по задаче\n"),
                },
            ]
        }))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lookup {
    pub(super) feature: Option<String>,
    #[serde(default)]
    pub(super) resume: bool,
    pub(super) draft_field: Option<String>,
    pub(super) offset: Option<usize>,
}

// Optimistic version only. The dialog and the executor still check the actual contents.
pub(super) fn requirements_version(text: &str) -> String {
    format!("{:x}", Sha1::digest(text.as_bytes()))
}

pub(super) async fn context(
    active: Option<&Task>,
    env: &TurnEnvironment,
    project: &Project,
    args: &Lookup,
    budget: usize,
) -> Result<String, FunctionCallError> {
    if let Some(field) = &args.draft_field {
        if args.resume || args.feature.is_some() {
            return Err(error("Omit feature and resume when reading a draft field."));
        }
        return active
            .ok_or_else(|| error("No draft is active in this project."))?
            .draft_page(field, args.offset.unwrap_or_default(), budget);
    }
    if args.offset.is_some() {
        return Err(error("Only draft_field accepts an offset."));
    }
    if args
        .feature
        .as_deref()
        .is_some_and(|name| !valid_feature(name))
    {
        return Err(error("Invalid feature folder"));
    }
    match read_context(active, env, project, args, budget).await {
        // A failed destination (e.g. specs is a file) must not hide the live draft.
        Err(err) if matches!(active.map(|t| &t.state), Some(State::Revision { .. })) => {
            let mut limit = budget / 20;
            loop {
                let output = json!({
                    "active_task":active.map(|task| task.description(limit)),
                    "specs_dir":project.specs_dir.inferred_native_path_string(),
                    "documents_error":excerpt("error", &err.to_string(), limit),
                })
                .to_string();
                if output.len() <= budget {
                    return Ok(output);
                }
                if limit == 0 {
                    return Err(error("Draft summary exceeds the tool output budget."));
                }
                limit /= 2;
            }
        }
        result => result,
    }
}

async fn read_context(
    active: Option<&Task>,
    env: &TurnEnvironment,
    project: &Project,
    args: &Lookup,
    budget: usize,
) -> Result<String, FunctionCallError> {
    let base = &project.specs_dir;
    let fs = env.environment().get_filesystem();
    let sandbox = env.sandbox_context(None);
    let mut folders = match fs
        .get_metadata(
            base,
            GetMetadataOptions {
                follow_symlinks: false,
            },
            Some(&sandbox),
        )
        .await
    {
        Ok(meta) if meta.is_directory && !meta.is_symlink => fs
            .read_directory(base, Some(&sandbox))
            .await
            .map_err(error)?
            .into_iter()
            .filter(|entry| entry.is_directory && valid_feature(&entry.file_name))
            .map(|entry| entry.file_name)
            .collect::<Vec<_>>(),
        Ok(_) => return Err(error("Expected a regular specs directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(error(e)),
    };
    folders.sort_unstable_by(|a, b| b.cmp(a));
    if args.resume
        && !args
            .feature
            .as_ref()
            .is_some_and(|name| folders.contains(name))
    {
        return Err(error(
            "Choose an existing feature folder from spec_context.",
        ));
    }
    let selected = args
        .feature
        .as_deref()
        .or_else(|| active.and_then(Task::feature))
        .or_else(|| (active.is_none() && folders.len() == 1).then(|| folders[0].as_str()));
    let mut files = Vec::new();
    let mut missing = Vec::new();
    let mut version = None;
    for file in spec_files(selected) {
        let name = file.path;
        let path = base.join_descendant(&name).map_err(error)?;
        let text = read_doc(env, &path).await.map_err(error)?;
        if file.key == "requirements" {
            if args.resume
                && !text.as_deref().is_some_and(|body| {
                    !body.trim().is_empty() && body.len() <= MAX_DOC_BYTES && !body.contains('\0')
                })
            {
                return Err(error("Cannot resume without a valid requirements.md."));
            }
            version = text.as_deref().map(requirements_version);
        }
        if text.is_none() {
            missing.push(file.key);
        }
        files.push((name, text));
    }

    // History truncation slices the serialized payload. Fit the complete JSON
    // first so it cannot splice one document into another or lose the task ID.
    let mut limit = 6000;
    let mut count = folders.len().min(100);
    loop {
        let mut documents = serde_json::Map::new();
        let mut truncated = Vec::new();
        for (name, body) in &files {
            let text = body.as_deref().map(|text| {
                if text.len() > limit {
                    truncated.push(name);
                }
                excerpt(name, text, limit)
            });
            documents.insert(name.clone(), json!(text));
        }
        let output = json!({
            "active_task":active.map(|task| task.description(limit)),
            "project_root":project.root.inferred_native_path_string(),
            "specs_dir":base.inferred_native_path_string(),
            "selected_feature":selected,
            "requirements_version":version,
            "folders":&folders[..count],
            "total_folders":folders.len(),
            "documents":documents,
            "missing":missing,
            "truncated":truncated,
        })
        .to_string();
        if output.len() <= budget {
            return Ok(output);
        }
        if limit < 128 {
            return Err(error(
                "Spec context exceeds the tool output budget. Read individual files with inspect_project.",
            ));
        }
        limit /= 2;
        if count > 10 && folders[..count].iter().map(String::len).sum::<usize>() > budget / 4 {
            count /= 2;
        }
    }
}

fn excerpt(name: &str, text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let file = name.rsplit('/').next().unwrap_or(name);
    match file {
        // Decisions are chronological, with superseding entries at the end.
        "decisions.md" => text[text.ceil_char_boundary(text.len() - limit)..].to_owned(),
        // Keep both the scope and the latest progress or next check.
        "roadmap.md" | "plan.md" | "validation.md" | "requirements.md" => {
            let head = text.floor_char_boundary(limit / 2);
            let tail = text.ceil_char_boundary(text.len() - limit / 2);
            format!("{}\n…\n{}", &text[..head], &text[tail..])
        }
        _ => format!("{}…", &text[..text.floor_char_boundary(limit)]),
    }
}
