use super::*;

fn spec(id: &str, dependencies: &[&str], path: &str) -> TaskSpec {
    TaskSpec {
        id: id.into(),
        depends_on: dependencies.iter().map(ToString::to_string).collect(),
        write_paths: vec![path.into()],
    }
}

#[test]
fn rejects_malformed_graphs_and_ambiguous_paths() {
    for tasks in [
        vec![spec("A", &["B"], "a")],
        vec![spec("A", &["A"], "a")],
        vec![
            spec("A", &["B"], "a"),
            spec("B", &["A"], "b"),
            spec("C", &[], "c"),
        ],
        vec![spec("A", &[], "a"), spec("A", &[], "b")],
        vec![spec(" ", &[], "a")],
    ] {
        assert!(Graph::new(tasks, "base".into()).is_err());
    }
    for path in [
        "",
        "/tmp/file",
        "../src",
        "src/../other",
        r"src\file",
        "C:/src",
        "a\0b",
    ] {
        assert!(Graph::new(vec![spec("A", &[], path)], "base".into()).is_err());
    }
}

#[test]
fn enforces_slots_and_component_boundaries_on_start_and_resume() -> Result<()> {
    let mut graph = Graph::new(
        vec![
            spec("A", &[], "src/lib"),
            spec("B", &[], "src/lib.rs"),
            spec("C", &[], "src/lib/util.rs"),
        ],
        "base".into(),
    )?;
    assert!(graph.start("missing", 1).is_err());
    assert!(graph.start("A", 0).is_err());
    graph.start("A", 1)?;
    assert!(graph.start("B", 1).is_err());
    assert!(graph.start("C", 2).is_err());
    graph.start("B", 2)?;
    graph.tasks.get_mut("A").context("missing task")?.state = RunState::Paused;
    graph.start("C", 2)?;
    assert!(graph.start("A", 3).is_err());
    Ok(())
}

#[test]
fn recovery_preserves_phase_and_only_integration_unblocks_dependents() -> Result<()> {
    let mut graph = Graph::new(
        vec![
            spec("C", &["A"], "c"),
            spec("D", &["A", "B"], "d"),
            spec("B", &[], "b"),
            spec("A", &[], "a"),
        ],
        "base".into(),
    )?;
    graph.start("A", 2)?;
    graph.start("B", 2)?;
    graph.advance("A", Step::Pass)?;
    graph.advance("A", Step::Pass)?;
    graph.tasks.get_mut("A").context("missing task")?.state = RunState::Recovering;
    assert!(graph.advance("A", Step::Pass).is_err());
    for _ in 0..6 {
        graph.advance("B", Step::Pass)?;
    }
    graph.advance("B", Step::Merge)?;
    assert_eq!(graph.tasks["B"].state, RunState::Finished);
    assert_eq!(graph.tasks["D"].phase, Phase::Pending);
    graph.start("A", 2)?;
    assert_eq!(graph.tasks["A"].base, "base");
    assert_eq!(graph.tasks["A"].phase, Phase::Implementing);
    for expected in [
        Phase::Reviewing,
        Phase::Verifying,
        Phase::Accepted,
        Phase::Integrating,
    ] {
        graph.advance("A", Step::Pass)?;
        assert_eq!(graph.tasks["A"].phase, expected);
        assert_eq!(graph.tasks["C"].phase, Phase::Pending);
        assert!(graph.start("C", 3).is_err());
    }
    graph.advance("A", Step::Merge)?;
    assert_eq!(graph.tasks["C"].phase, Phase::Ready);
    assert_eq!(graph.tasks["D"].phase, Phase::Ready);
    graph.start("C", 1)?;
    assert_eq!(graph.tasks["C"].base, "base+B+A");
    assert!(graph.start("A", 2).is_err());
    Ok(())
}

#[test]
fn queued_task_starts_from_the_head_at_dispatch() -> Result<()> {
    let mut graph = Graph::new(
        vec![spec("A", &[], "src"), spec("B", &[], "src")],
        "base".into(),
    )?;
    graph.start("A", 2)?;
    assert!(graph.start("B", 2).is_err());
    for _ in 0..6 {
        graph.advance("A", Step::Pass)?;
    }

    assert_eq!(graph.head, "base");
    graph.advance("A", Step::Merge)?;
    graph.start("B", 2)?;
    assert_eq!(graph.tasks["B"].base, "base+A");
    Ok(())
}

#[test]
fn rejects_skipped_steps_and_routes_failed_review_and_verification_to_rework() -> Result<()> {
    let mut graph = Graph::new(vec![spec("A", &[], "a")], "base".into())?;
    assert!(graph.advance("A", Step::Pass).is_err());
    graph.start("A", 1)?;
    let before = graph.clone();
    assert!(graph.start("A", 2).is_err());
    assert!(graph.advance("A", Step::Merge).is_err());
    assert!(graph.advance("A", Step::Rework).is_err());
    assert_eq!(graph, before);
    for _ in 0..3 {
        graph.advance("A", Step::Pass)?;
    }
    for expected in [Phase::Reviewing, Phase::Verifying] {
        assert_eq!(graph.tasks["A"].phase, expected);
        graph.advance("A", Step::Rework)?;
        assert_eq!(graph.tasks["A"].phase, Phase::Rework);
        graph.advance("A", Step::Pass)?;
        assert_eq!(graph.tasks["A"].phase, Phase::Implementing);
        graph.advance("A", Step::Pass)?;
        graph.advance("A", Step::Pass)?;
    }
    Ok(())
}

#[test]
fn concurrent_integrations_keep_both_predecessors_in_the_base() -> Result<()> {
    let mut graph = Graph::new(
        vec![
            spec("A", &[], "a"),
            spec("B", &[], "b"),
            spec("C", &["A"], "c"),
        ],
        "base".into(),
    )?;
    for id in ["A", "B"] {
        graph.start(id, 2)?;
        for _ in 0..6 {
            graph.advance(id, Step::Pass)?;
        }
    }
    graph.advance("A", Step::Merge)?;
    graph.advance("B", Step::Merge)?;
    graph.start("C", 2)?;
    assert_eq!(graph.tasks["C"].base, "base+A+B");
    Ok(())
}
