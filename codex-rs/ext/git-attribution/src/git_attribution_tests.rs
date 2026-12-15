use codex_extension_api::PreviousWorldStateSection;
use serde_json::Value;

use super::world_state::LEGACY_COMMIT_ATTRIBUTION_INSTRUCTIONS;
use super::world_state::git_attribution_world_state_section;

#[test]
fn fresh_and_disabled_threads_receive_no_attribution_instructions() {
    let section = git_attribution_world_state_section();
    for previous in [
        PreviousWorldStateSection::Absent,
        PreviousWorldStateSection::Known(&Value::Bool(false)),
    ] {
        assert_eq!(
            section.render_diff(previous),
            (Some(Value::Bool(false)), None)
        );
    }
}

#[test]
fn cancel_old_policy_once() {
    let section = git_attribution_world_state_section();
    for previous in [
        PreviousWorldStateSection::Unknown,
        PreviousWorldStateSection::Known(&Value::Bool(true)),
    ] {
        let (snapshot, update) = section.render_diff(previous);
        let update = update.expect("old instructions need a correction");
        assert_eq!(update.role(), "developer");
        assert_eq!(
            update.markers(),
            ("<git_attribution>", "</git_attribution>")
        );
        let saved = snapshot.unwrap();
        assert_eq!(saved, Value::Bool(false));
        assert!(
            section
                .render_diff(PreviousWorldStateSection::Known(&saved))
                .1
                .is_none()
        );
    }
}

#[test]
fn only_match_previous_developer_instructions() {
    let section = git_attribution_world_state_section();
    let mut legacy = vec![LEGACY_COMMIT_ATTRIBUTION_INSTRUCTIONS.to_owned()];
    for pr in [
        "Generated with Codex.",
        "Generated with [Codex](https://openai.com/codex/).",
    ] {
        legacy.push(format!(
            "<git_attribution>Co-authored-by: Codex <noreply@openai.com>\n{pr}</git_attribution>"
        ));
    }
    for text in legacy {
        assert!(section.matches_legacy_fragment("developer", &text));
        assert!(!section.matches_legacy_fragment("user", &text));
    }
    assert!(!section.matches_legacy_fragment("developer", "Preserve existing trailers."));
}
