//! Typed observations from the simulated transport. Derive retry history from
//! committed events so losing an agent cannot reset its retry allowance.
use crate::{Event, Notice, Profile, Request};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fault {
    Truncated,
    InvalidCall,
    ContextOverflow,
    RateLimited { retry_after: u64 },
    ServerError,
    Timeout,
    Disconnected,
    OutOfMemory,
    ReviewerLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    ReduceStep,
    CorrectCall,
    Compact,
    RetryAt(u64),
    WaitForRun,
    Reconciled,
    RestoreWorkspace,
    ResumeReview,
    Escalate,
}

fn faults<'a>(events: &'a [Event], task: &'a str) -> impl Iterator<Item = (Fault, Response)> + 'a {
    events
        .iter()
        .rev()
        .take_while(move |e| !matches!(e.notices.get(task), Some(Notice::Advanced(_))))
        .filter_map(move |e| match &e.request {
            Request::Incident {
                id,
                fault,
                response,
                ..
            }
            | Request::Task {
                id,
                action:
                    crate::Action::Settle {
                        incident: Some((fault, response)),
                        ..
                    },
                ..
            } if id == task => Some((*fault, *response)),
            _ => None,
        })
}

pub(crate) fn blocked(events: &[Event], task: &str, elapsed: u64) -> bool {
    faults(events, task).any(|(_, r)| match r {
        Response::RetryAt(at) => elapsed < at,
        Response::Escalate => true,
        _ => false,
    })
}

pub(crate) fn decide(
    profile: &Profile,
    events: &[Event],
    task: &str,
    elapsed: u64,
    fault: Fault,
) -> Response {
    let p = &profile.recovery;
    let used = |target| faults(events, task).filter(|(_, r)| *r == target).count() as u64;
    match fault {
        Fault::Truncated if used(Response::ReduceStep) < p.max_session_restarts => {
            Response::ReduceStep
        }
        Fault::InvalidCall if used(Response::CorrectCall) < p.malformed_call_max_corrections => {
            Response::CorrectCall
        }
        Fault::ContextOverflow if used(Response::Compact) < p.max_session_restarts => {
            Response::Compact
        }
        Fault::OutOfMemory if used(Response::RestoreWorkspace) < p.max_container_restarts => {
            Response::RestoreWorkspace
        }
        Fault::ReviewerLost if used(Response::ResumeReview) < p.max_session_restarts => {
            Response::ResumeReview
        }
        Fault::RateLimited { .. } | Fault::ServerError | Fault::Timeout | Fault::Disconnected => {
            let retries = faults(events, task)
                .filter(|(_, r)| matches!(r, Response::RetryAt(_)))
                .count() as u64;
            if retries >= p.llm_max_retries {
                return Response::Escalate;
            }
            let delay = p
                .initial_backoff
                .saturating_mul(1u64 << retries.min(63))
                .min(p.max_backoff);
            // Deterministic jitter makes the simulation reproducible.
            let delay = if p.jitter {
                let seed = task.bytes().fold(events.len() as u64, |acc, b| {
                    acc.wrapping_mul(31).wrapping_add(b.into())
                });
                delay - seed % (delay / 2 + 1)
            } else {
                delay
            };
            let minimum = if let Fault::RateLimited { retry_after } = fault {
                retry_after
            } else {
                0
            };
            Response::RetryAt(elapsed.saturating_add(delay.max(minimum)))
        }
        _ => Response::Escalate,
    }
}
