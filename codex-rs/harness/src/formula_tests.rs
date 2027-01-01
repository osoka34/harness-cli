//! Section 8.3, synthetic data only. No runtime metrics collection.
use std::collections::BTreeSet;
use std::ops::Range;

use Event::*;

#[test]
fn reference_campaign_counts_original_tasks_and_distinct_agent_minutes() {
    let cohort = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    let mut events = vec![
        Work('A', 0..60),
        Rework('A', 60..180),
        Rework('A', 120..240),
        Work('B', 0..240),
        Work('C', 0..150),
        Work('C', 90..240),
        ApprovalClick,
        Intervention(1),
        Intervention(2),
    ];
    events.extend((1..=9).map(ReachedReview));
    events.extend((1..=8).map(|id| Accepted {
        id,
        first_pass: id <= 6,
    }));

    let report = calculate(&cohort, 240, &events);
    assert_eq!(report.open, 2);
    assert_eq!(report.minutes_per_accepted, Some(30.0));
    assert_eq!(report.first_pass_fraction, Some(6.0 / 9.0));
    assert_eq!(report.rework_fraction, Some(0.25));
    assert_eq!(report.autonomy, Autonomy::AgentHoursPerIntervention(6.0));

    // Redelivery, re-acceptance and an internal subtask must not improve the score.
    events.extend_from_within(..);
    events.extend([
        Accepted {
            id: 8,
            first_pass: false,
        },
        ReachedReview(11),
        Accepted {
            id: 11,
            first_pass: true,
        },
    ]);
    assert_eq!(calculate(&cohort, 240, &events), report);
}

#[test]
fn uninterrupted_autonomy_uses_elapsed_hours_even_with_parallel_workers() {
    let events = [
        Work('A', 0..240),
        Work('B', 0..240),
        ApprovalClick,
        ReachedReview(1),
    ];
    let report = calculate(&[1], 240, &events);
    assert_eq!(report.autonomy, Autonomy::WallHours(4.0));
    assert_eq!(report.first_pass_fraction, Some(0.0));
    assert_eq!(report.rework_fraction, Some(0.0));
}

#[test]
fn empty_denominators_are_missing() {
    let report = calculate(&[], 0, &[]);
    assert_eq!(report.minutes_per_accepted, None);
    assert_eq!(report.first_pass_fraction, None);
    assert_eq!(report.rework_fraction, None);
}

#[derive(Clone)]
enum Event {
    ReachedReview(u8),
    Accepted { id: u8, first_pass: bool },
    Work(char, Range<u32>),
    Rework(char, Range<u32>),
    ApprovalClick,
    Intervention(u8),
}

#[derive(Debug, PartialEq)]
enum Autonomy {
    AgentHoursPerIntervention(f64),
    WallHours(f64),
}

#[derive(Debug, PartialEq)]
struct Report {
    open: usize,
    minutes_per_accepted: Option<f64>,
    first_pass_fraction: Option<f64>,
    rework_fraction: Option<f64>,
    autonomy: Autonomy,
}

// Each fixture covers one continuous campaign, using whole minutes from its start.
fn calculate(cohort: &[u8], elapsed: u32, events: &[Event]) -> Report {
    let mut reviewed = BTreeSet::new();
    let mut accepted = BTreeSet::new();
    let mut first = BTreeSet::new();
    let mut active = BTreeSet::new();
    let mut rework = BTreeSet::new();
    let mut interventions = BTreeSet::new();
    for event in events {
        match event {
            ReachedReview(id) if cohort.contains(id) => {
                reviewed.insert(id);
            }
            Accepted { id, first_pass } if cohort.contains(id) => {
                if accepted.insert(id) && *first_pass {
                    first.insert(id);
                }
            }
            Work(agent, span) | Rework(agent, span) => {
                for minute in span.clone() {
                    active.insert((agent, minute));
                    if matches!(event, Rework(..)) {
                        rework.insert((agent, minute));
                    }
                }
            }
            Intervention(id) => {
                interventions.insert(id);
            }
            ApprovalClick | ReachedReview(_) | Accepted { .. } => {}
        }
    }

    let ratio = |n: usize, d: usize| (d > 0).then(|| n as f64 / d as f64);
    Report {
        open: cohort.len() - accepted.len(),
        minutes_per_accepted: ratio(elapsed as usize, accepted.len()),
        first_pass_fraction: ratio(first.len(), reviewed.len()),
        rework_fraction: ratio(rework.len(), active.len()),
        autonomy: match ratio(active.len(), interventions.len()) {
            Some(minutes) => Autonomy::AgentHoursPerIntervention(minutes / 60.0),
            None => Autonomy::WallHours(f64::from(elapsed) / 60.0),
        },
    }
}
