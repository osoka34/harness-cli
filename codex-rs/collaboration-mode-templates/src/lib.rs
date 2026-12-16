pub const PLAN: &str = include_str!("../templates/plan.md");
pub const DEFAULT: &str = include_str!("../templates/default.md");
pub const SPEC_WORKFLOW: &str = concat!(
    include_str!("../templates/spec.md"),
    "\n",
    include_str!("../templates/lplan.md"),
);

#[test]
fn component_workflow_separates_revision_from_progress() {
    let (_, workflow) = SPEC_WORKFLOW.split_once("Before each component").unwrap();
    let (workflow, _) = workflow.split_once("### Decision history").unwrap();
    let (before, after) = workflow.split_once("After each component").unwrap();
    assert!(before.contains("unresolved choices"));
    assert!(before.contains("submit_spec") && before.contains("requirements_version"));
    assert!(before.contains("decisions.md"));
    for document in ["plan.md", "validation.md"] {
        assert!(
            before.contains(document) && after.contains(document),
            "{document}"
        );
    }
    assert!(after.contains("evidence") && after.contains("next step"));
    assert!(after.contains("roadmap.md"));
}
