//! Checkpoints supplement the live task journal. A fallback never rewinds it.

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Archive, Assignment, Bundle, Controller, Notice, Phase, Request, Snapshot};

/// Agent-supplied notes. A claim here never settles an operation or a check.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Semantic {
    pub objective: String,
    pub completed: Vec<String>,
    pub decisions: Vec<String>,
    pub remaining: Vec<String>,
    pub open_findings: Vec<String>,
    pub next_action: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trigger {
    Manual,
    Interval,
    BeforeCompaction,
    BeforeOperation,
    AfterOperation,
    RoleChange,
    Deadline,
    Shutdown,
    Crash,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub owner: String,
    pub seq: i64,
    pub trigger: Trigger,
    /// Worker input boundary in the journal and Main Agent outbox cursor.
    pub event_seq: i64,
    pub cursor: i64,
    pub pending_responses: Vec<i64>,
    pub assignments: BTreeMap<String, Assignment>,
    pub integration_queue: Vec<String>,
    /// Journal references for successful transitions in the current attempts.
    /// These alone attest to progress. Agent-supplied prose is always advisory.
    pub confirmed_progress: Vec<i64>,
    pub technical: Snapshot,
    pub bundle: Bundle,
    pub semantic: Option<Semantic>,
    /// Generation of the original claim. An automatic capture cannot renew it.
    pub semantic_seq: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Restored {
    pub checkpoint: Checkpoint,
    pub stale: bool,
    /// The allowed workspace contents differ from this snapshot or could
    /// not be compared. The archived bundle itself passed verification.
    pub divergent: bool,
    pub skipped: Vec<i64>,
    /// Scheduling uses these live facts, even after fallback to earlier code.
    pub current: Snapshot,
    pub cursor: i64,
    pub event_seq: i64,
    pub pending_responses: Vec<i64>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) async fn exists(c: &Controller, owner: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM checkpoint_slots WHERE owner=? AND published=1)",
    )
    .bind(owner)
    .fetch_one(&c.pool)
    .await?)
}

async fn boundary(c: &Controller) -> Result<(i64, i64, Vec<i64>)> {
    let (event_seq, cursor) = sqlx::query_as(
        "SELECT coalesce(max(seq),0),coalesce(max(seq) FILTER (WHERE acknowledged=1),0) FROM outbox",
    ).fetch_one(&c.pool).await?;
    let pending = sqlx::query_scalar(
        "SELECT seq FROM outbox WHERE significant=1 AND acknowledged=0 ORDER BY seq",
    )
    .fetch_all(&c.pool)
    .await?;
    Ok((event_seq, cursor, pending))
}

// Only typed controller facts go to artifacts, never the agent's notes or
// prompt. A result references its immutable journal record.
fn evidence(state: &Snapshot, seq: i64, event_seq: i64, confirmed: &[i64]) -> Result<Vec<u8>> {
    let tasks = state
        .graph
        .tasks
        .iter()
        .map(|(id, task)| {
            let session = &state.sessions[id];
            (
                id,
                task.phase,
                task.state,
                session.stamp,
                session.spent,
                session.operation.as_ref(),
            )
        })
        .collect::<Vec<_>>();
    Ok(serde_json::to_vec(&(
        seq,
        event_seq,
        state.contract,
        state.spent,
        confirmed,
        tasks,
    ))?)
}

fn allowed_paths(state: &Snapshot, owner: &str) -> Vec<String> {
    state
        .graph
        .tasks
        .iter()
        .filter(|(id, _)| owner == "main" || *id == owner)
        .flat_map(|(_, task)| task.spec.write_paths.iter().cloned())
        .collect()
}

async fn prepare(
    c: &mut Controller,
    archive: &Archive,
    owner: &str,
    semantic: Option<Semantic>,
    trigger: Trigger,
) -> Result<Checkpoint> {
    let technical = c.snapshot().await?;
    let tasks = &technical.graph.tasks;
    ensure!(!tasks.contains_key("main"), "reserved Main Agent ID");
    ensure!(
        owner == "main" || tasks.contains_key(owner),
        "unknown checkpoint owner"
    );
    let paths = allowed_paths(&technical, owner);
    let base = if owner == "main" {
        &technical.graph.head
    } else {
        &tasks[owner].base
    };
    let (event_seq, cursor, pending_responses) = boundary(c).await?;
    let assignments = technical
        .sessions
        .iter()
        .filter_map(|(id, session)| {
            let op = session.operation.as_ref()?;
            let mut assignment = technical.assignment(id);
            assignment.intent.version = op.version;
            Some((id.clone(), assignment))
        })
        .collect();
    let integration_queue = tasks
        .iter()
        .filter(|(_, task)| task.phase == Phase::Integrating)
        .map(|(id, _)| id.clone())
        .collect();
    let mut confirmed_progress = Vec::new();
    for event in c.history(0).await? {
        if let Request::Task { id, expected, .. } = event.request
            && (owner == "main" || owner == id)
            && technical.sessions[&id].stamp.attempt == expected.attempt
            && matches!(event.notices.get(&id), Some(Notice::Advanced(_)))
        {
            confirmed_progress.push(event.seq);
        }
    }
    let prior = if semantic.is_none() && exists(c, owner).await? {
        Some(
            verified(c, archive, owner, &technical, event_seq, cursor)
                .await?
                .0,
        )
    } else {
        None
    };
    let seq = sqlx::query_scalar("INSERT INTO checkpoint_slots(owner) VALUES(?) RETURNING seq")
        .bind(owner)
        .fetch_one(&c.pool)
        .await?;
    let (semantic, semantic_seq) = match prior {
        Some(cp) => (cp.semantic, cp.semantic_seq),
        None => {
            let origin = semantic.is_some().then_some(seq);
            (semantic, origin)
        }
    };
    let bytes = evidence(&technical, seq, event_seq, &confirmed_progress)?;
    let bundle = archive.capture(
        &technical.profile.milestone.id,
        owner,
        seq,
        base,
        &paths,
        &bytes,
    )?;
    ensure!(bundle.digest == digest(&bytes), "evidence digest mismatch");
    Ok(Checkpoint {
        owner: owner.to_owned(),
        seq,
        trigger,
        event_seq,
        cursor,
        pending_responses,
        assignments,
        integration_queue,
        confirmed_progress,
        technical,
        bundle,
        semantic,
        semantic_seq,
    })
}

pub(crate) async fn save(
    c: &mut Controller,
    archive: &Archive,
    owner: &str,
    semantic: Option<Semantic>,
    trigger: Trigger,
) -> Result<Checkpoint> {
    // Recovery exclusively owns the controller and quiesces workspace writes
    // through publication. Keep the Git work outside SQLite's transaction.
    let cp = prepare(c, archive, owner, semantic, trigger).await?;
    let payload = serde_json::to_string(&cp)?;
    let mut tx = c.pool.begin().await?;
    sqlx::query("INSERT INTO checkpoints(seq,payload,checksum) VALUES(?,?,?)")
        .bind(cp.seq)
        .bind(&payload)
        .bind(digest(payload.as_bytes()))
        .execute(&mut *tx)
        .await?;
    let intent = if trigger == Trigger::BeforeOperation {
        cp.technical
            .sessions
            .get(owner)
            .and_then(|s| s.operation.as_ref())
            .and_then(|op| op.managed.as_ref())
            .map(|m| &m.run_id)
    } else {
        None
    };
    sqlx::query("UPDATE checkpoint_slots SET published=1,intent=? WHERE seq=?")
        .bind(intent)
        .bind(cp.seq)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO checkpoint_heads(owner,seq) VALUES(?,?)
                 ON CONFLICT(owner) DO UPDATE SET seq=excluded.seq",
    )
    .bind(owner)
    .bind(cp.seq)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(cp)
}

fn decode(owner: &str, seq: i64, payload: &[u8], checksum: &[u8]) -> Result<Checkpoint> {
    ensure!(digest(payload).as_bytes() == checksum, "damaged checkpoint");
    let cp: Checkpoint = serde_json::from_slice(payload)?;
    ensure!(cp.owner == owner && cp.seq == seq, "misdirected checkpoint");
    Ok(cp)
}

/// A later manual checkpoint cannot authorize an older intent for a
/// different tree. Validate the specific generation published at preparation.
pub(crate) async fn verify_intent(
    c: &Controller,
    archive: &Archive,
    owner: &str,
    current: &Snapshot,
) -> Result<()> {
    let operation = &current.sessions[owner].operation;
    let managed = operation
        .as_ref()
        .and_then(|op| op.managed.as_ref())
        .context("no managed intent")?;
    let (seq, bytes, hash) = sqlx::query_as::<_, (i64, Vec<u8>, Vec<u8>)>(
        "SELECT seq,CAST(payload AS BLOB),CAST(checksum AS BLOB) FROM checkpoint_slots
         JOIN checkpoints USING(seq) WHERE owner=? AND intent=? AND published=1",
    )
    .bind(owner)
    .bind(&managed.run_id)
    .fetch_one(&c.pool)
    .await?;
    let saved = decode(owner, seq, &bytes, &hash)?;
    ensure!(
        &saved.technical.sessions[owner].operation == operation,
        "different intent"
    );
    archive.verify(&saved.bundle)?;
    ensure!(
        archive.matches_workspace(&saved.bundle, &allowed_paths(current, owner))?,
        "workspace differs from prepared tree"
    );
    Ok(())
}

pub(crate) async fn load(c: &mut Controller, archive: &Archive, owner: &str) -> Result<Restored> {
    let current = c.snapshot().await?;
    let (event_seq, cursor, pending_responses) = boundary(c).await?;
    let (checkpoint, skipped) = verified(c, archive, owner, &current, event_seq, cursor).await?;
    let paths = allowed_paths(&current, owner);
    let divergent = !archive
        .matches_workspace(&checkpoint.bundle, &paths)
        .unwrap_or(false);
    let stale = divergent
        || !skipped.is_empty()
        || checkpoint.semantic_seq != Some(checkpoint.seq)
        || checkpoint.event_seq != event_seq
        || checkpoint.cursor != cursor
        || checkpoint.technical != current;
    Ok(Restored {
        checkpoint,
        stale,
        divergent,
        skipped,
        current,
        cursor,
        event_seq,
        pending_responses,
    })
}

async fn verified(
    c: &Controller,
    archive: &Archive,
    owner: &str,
    current: &Snapshot,
    event_seq: i64,
    cursor: i64,
) -> Result<(Checkpoint, Vec<i64>)> {
    // Successful reads need only the head, regardless of retained history.
    let mut skipped = Vec::new();
    let mut before = i64::MAX;
    while let Some((seq, payload, checksum)) =
        sqlx::query_as::<_, (i64, Option<Vec<u8>>, Option<Vec<u8>>)>(
            "SELECT s.seq,CAST(c.payload AS BLOB),CAST(c.checksum AS BLOB) FROM checkpoint_slots s
         LEFT JOIN checkpoints c ON c.seq=s.seq AND s.published=1
           AND s.seq <= (SELECT seq FROM checkpoint_heads WHERE owner=s.owner)
         WHERE s.owner=? AND s.seq<? ORDER BY s.seq DESC LIMIT 1",
        )
        .bind(owner)
        .bind(before)
        .fetch_optional(&c.pool)
        .await?
    {
        if let (Some(payload), Some(checksum)) = (payload, checksum)
            && let Ok(cp) = decode(owner, seq, &payload, &checksum)
            && cp.event_seq <= event_seq
            && cp.cursor <= cursor
            && cp.technical.contract == current.contract
            && cp.technical.profile == current.profile
            && archive.verify(&cp.bundle).is_ok()
        {
            return Ok((cp, skipped));
        }
        before = seq;
        skipped.push(seq);
    }
    anyhow::bail!("no verified checkpoint for {owner}, rejected {skipped:?}")
}

/// Fail closed if a published generation cannot be identified. Cleanup must
/// never treat unreadable metadata as permission to discard its objects.
pub(crate) async fn cleanup(c: &mut Controller, archive: &Archive) -> Result<usize> {
    let rows = sqlx::query_as::<_, (String, i64, Vec<u8>, Vec<u8>)>(
        "SELECT s.owner,s.seq,CAST(c.payload AS BLOB),CAST(c.checksum AS BLOB) FROM checkpoint_slots s
         LEFT JOIN checkpoints c USING(seq) WHERE s.published=1 OR c.seq IS NOT NULL",
    )
    .fetch_all(&c.pool)
    .await?;
    let mut keep = Vec::new();
    for (owner, seq, payload, checksum) in rows {
        keep.push(decode(&owner, seq, &payload, &checksum)?.bundle);
    }
    let milestone = c.snapshot().await?.profile.milestone.id;
    archive.cleanup(&milestone, &keep)
}

#[cfg(test)]
#[path = "checkpoint_tests.rs"]
mod tests;
