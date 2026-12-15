pub const PLAN: &str = include_str!("../templates/plan.md");
pub const DEFAULT: &str = include_str!("../templates/default.md");
pub const SPEC_WORKFLOW: &str = concat!(
    include_str!("../templates/spec.md"),
    "\n",
    include_str!("../templates/lplan.md"),
);
