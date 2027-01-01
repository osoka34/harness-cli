use std::collections::BTreeMap;
use std::fs::File;

use anyhow::{Context, Result, ensure};
use codex_state::SqliteConfig;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use tokio::sync::{mpsc, oneshot, watch};

use crate::{Action, Assignment, Contract, Graph, Notice, Profile, Snapshot, Stamp, TaskSpec};

const CAPACITY: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Request {
    Task {
        id: String,
        expected: Stamp,
        action: Action,
    },
    Tick(u64),
}

impl Request {
    // Settlements use the intent version even if intervening observations
    // change the task version. Each intent can settle only once.
    fn key(&self) -> String {
        match self {
            Self::Task {
                id,
                expected,
                action,
            } => {
                let scope = if action.settles_intent() {
                    "result"
                } else {
                    "task"
                };
                format!("{scope}:{id}:{}:{}", expected.attempt, expected.version)
            }
            Self::Tick(t) => format!("clock:{t}"),
        }
    }
}

#[derive(Debug)]
pub struct Event {
    pub seq: i64,
    pub utc_seconds: i64,
    pub request: Request,
    pub assignment: Option<Assignment>,
    pub notices: BTreeMap<String, Notice>,
}

fn event(row: sqlx::sqlite::SqliteRow) -> Result<Event> {
    Ok(Event {
        seq: row.try_get("seq")?,
        utc_seconds: row.try_get("utc_seconds")?,
        assignment: serde_json::from_str(row.try_get("assignment")?)?,
        request: serde_json::from_str(row.try_get("request")?)?,
        notices: serde_json::from_str(row.try_get("notices")?)?,
    })
}

#[derive(Debug)]
pub struct Receipt {
    pub seq: i64,
    pub duplicate: bool,
}

enum Message {
    Record(Request, oneshot::Sender<Result<Receipt>>),
    Ack(i64, oneshot::Sender<Result<()>>),
    Stop(oneshot::Sender<()>),
}

pub struct Controller {
    pub(crate) pool: SqlitePool,
    inbox: mpsc::Sender<Message>,
    changed: watch::Receiver<()>,
}

impl Controller {
    /// Use a dedicated simulation directory. Reopening requires the same
    /// immutable inputs so a different run cannot inherit the prior budget.
    pub async fn open(
        config: SqliteConfig,
        profile: Profile,
        contract: Contract,
        tasks: Vec<TaskSpec>,
        head: String,
        start_utc: i64,
    ) -> Result<Self> {
        profile.validate()?;
        ensure!(
            contract.spec_version > 0 && contract.policy_version > 0,
            "missing contract version"
        );
        let graph = Graph::new(tasks, head)?;
        let sessions = graph
            .tasks
            .keys()
            .map(|id| (id.clone(), Default::default()))
            .collect();
        let initial = Snapshot {
            contract,
            profile,
            graph,
            sessions,
            start_utc,
            elapsed: 0,
            spent: 0,
        };
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(config.home().join("harness.lock"))?;
        lock.try_lock().context("controller already active")?;
        let pool = config
            .open_read_write_pool(&config.home().join("harness.sqlite"))
            .await?;
        sqlx_macros::migrate!("./migrations").run(&pool).await?;
        let seed = serde_json::to_string(&initial)?;
        sqlx::query(
            "INSERT INTO milestone (id,snapshot,initial) VALUES(1,?,?) ON CONFLICT(id) DO NOTHING",
        )
        .bind(&seed)
        .bind(&seed)
        .execute(&pool)
        .await?;
        let stored: String = sqlx::query_scalar("SELECT initial FROM milestone WHERE id=1")
            .fetch_one(&pool)
            .await?;
        ensure!(stored == seed, "different milestone configuration");

        let (inbox, mut rx) = mpsc::channel(CAPACITY);
        let (wake, changed) = watch::channel(());
        let writer = pool.clone();
        tokio::spawn(async move {
            let _config = config;
            while let Some(message) = rx.recv().await {
                match message {
                    Message::Record(req, reply) => {
                        let result = record(&writer, req, &wake).await;
                        let _ = reply.send(result);
                    }
                    Message::Ack(seq, reply) => {
                        let _ = reply.send(ack(&writer, seq).await);
                    }
                    Message::Stop(reply) => {
                        writer.close().await;
                        drop(lock);
                        let _ = reply.send(());
                        return;
                    }
                }
            }
            writer.close().await;
            drop(lock);
        });
        Ok(Self {
            pool,
            inbox,
            changed,
        })
    }

    pub async fn snapshot(&self) -> Result<Snapshot> {
        let json: String = sqlx::query_scalar("SELECT snapshot FROM milestone WHERE id=1")
            .fetch_one(&self.pool)
            .await?;
        Ok(serde_json::from_str(&json)?)
    }

    async fn dispatch(&self, request: Request) -> Result<Receipt> {
        let (tx, rx) = oneshot::channel();
        self.inbox
            .send(Message::Record(request, tx))
            .await
            .map_err(|_| anyhow::anyhow!("writer stopped"))?;
        rx.await?
    }

    /// Complete and Fail require the stamp of the original committed intent.
    /// Other commands require the current task stamp.
    pub async fn submit(&self, id: &str, expected: Stamp, action: Action) -> Result<Receipt> {
        self.dispatch(Request::Task {
            id: id.to_owned(),
            expected,
            action,
        })
        .await
    }

    /// Advance the monotonic simulation clock, even when the worker is silent.
    pub async fn advance_to(&self, elapsed: u64) -> Result<Receipt> {
        self.dispatch(Request::Tick(elapsed)).await
    }

    pub async fn history(&self, after: i64) -> Result<Vec<Event>> {
        sqlx::query("SELECT * FROM task_events WHERE seq>? ORDER BY seq")
            .bind(after)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(event)
            .collect()
    }

    /// The durable outbox is authoritative. Subscribe before checking it to
    /// cover a commit racing with the transition to sleep.
    pub async fn wait_for_event(&self) -> Result<Event> {
        let mut changed = self.changed.clone();
        changed.borrow_and_update();
        loop {
            let row = sqlx::query(
                "SELECT e.* FROM task_events e JOIN outbox USING(seq)
                WHERE significant=1 AND acknowledged=0 ORDER BY seq LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await?;
            if let Some(row) = row {
                return event(row);
            }
            changed.changed().await?;
        }
    }

    pub async fn acknowledge(&self, seq: i64) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.inbox
            .send(Message::Ack(seq, tx))
            .await
            .map_err(|_| anyhow::anyhow!("writer stopped"))?;
        rx.await?
    }

    pub async fn shutdown(self) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.inbox
            .send(Message::Stop(tx))
            .await
            .map_err(|_| anyhow::anyhow!("writer stopped"))?;
        rx.await?;
        Ok(())
    }
}

async fn ack(pool: &SqlitePool, seq: i64) -> Result<()> {
    let result = sqlx::query(
        "UPDATE outbox SET acknowledged=1 WHERE seq=? AND significant=1
        AND NOT EXISTS(SELECT 1 FROM outbox WHERE seq<? AND significant=1 AND acknowledged=0)",
    )
    .bind(seq)
    .bind(seq)
    .execute(pool)
    .await?;
    ensure!(result.rows_affected() == 1, "invalid delivery cursor");
    Ok(())
}

async fn record(pool: &SqlitePool, req: Request, wake: &watch::Sender<()>) -> Result<Receipt> {
    let mut tx = pool.begin().await?;
    let key = req.key();
    let payload = serde_json::to_string(&req)?;
    if let Some((seq, previous)) =
        sqlx::query_as::<_, (i64, String)>("SELECT seq,request FROM task_events WHERE event_id=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?
    {
        ensure!(
            previous == payload,
            "version already used by another command"
        );
        return Ok(Receipt {
            seq,
            duplicate: true,
        });
    }
    let json: String = sqlx::query_scalar("SELECT snapshot FROM milestone WHERE id=1")
        .fetch_one(&mut *tx)
        .await?;
    let mut state: Snapshot = serde_json::from_str(&json)?;
    let mut assignment = None;
    let notices = match req {
        Request::Task {
            id,
            expected,
            action,
        } => {
            let notices = state.apply(&id, expected, &action)?;
            if matches!(action, Action::Intent { .. }) {
                assignment = Some(state.assignment(&id));
            }
            notices
        }
        Request::Tick(elapsed) => state.tick(elapsed)?,
    };
    let utc = state
        .start_utc
        .checked_add_unsigned(state.elapsed)
        .context("clock overflow")?;
    sqlx::query("UPDATE milestone SET snapshot=? WHERE id=1")
        .bind(serde_json::to_string(&state)?)
        .execute(&mut *tx)
        .await?;
    let seq = sqlx::query_scalar(
        "INSERT INTO task_events(event_id,utc_seconds,request,assignment,notices)
        VALUES(?,?,?,?,?) RETURNING seq",
    )
    .bind(key)
    .bind(utc)
    .bind(payload)
    .bind(serde_json::to_string(&assignment)?)
    .bind(serde_json::to_string(&notices)?)
    .fetch_one(&mut *tx)
    .await?;
    let significant = !notices.is_empty();
    sqlx::query("INSERT INTO outbox(seq,significant) VALUES(?,?)")
        .bind(seq)
        .bind(significant)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if significant {
        wake.send_replace(());
    }
    Ok(Receipt {
        seq,
        duplicate: false,
    })
}
