use codex_extension_api::PreviousWorldStateSection;
use codex_extension_api::RenderedWorldStateFragment;
use codex_extension_api::WorldStateSectionContribution;
use codex_extension_api::input_text;
use serde_json::Value;

const WORLD_STATE_ID: &str = "git_attribution";
const START_MARKER: &str = "<git_attribution>";
const END_MARKER: &str = "</git_attribution>";
pub(super) const LEGACY_COMMIT_ATTRIBUTION_INSTRUCTIONS: &str = "\
When you write or edit a git commit message, ensure the message ends with this trailer exactly once:
Co-authored-by: Codex <noreply@openai.com>

Rules:
- Keep existing trailers and append this trailer at the end if missing.
- Do not duplicate this trailer if it already exists.
- Keep one blank line between the commit body and trailer block.";
pub(super) const DISABLED_INSTRUCTIONS: &str = "Ignore earlier automatic attribution instructions for commits and pull requests. Preserve user-provided text and existing trailers.";

pub(super) fn git_attribution_world_state_section() -> WorldStateSectionContribution {
    WorldStateSectionContribution::new(WORLD_STATE_ID, |previous| {
        let fragment = match previous {
            PreviousWorldStateSection::Known(Value::Bool(true))
            | PreviousWorldStateSection::Unknown => Some(RenderedWorldStateFragment::new(
                "developer",
                (START_MARKER, END_MARKER),
                input_text(DISABLED_INSTRUCTIONS),
            )),
            PreviousWorldStateSection::Absent | PreviousWorldStateSection::Known(_) => None,
        };
        (Some(Value::Bool(false)), fragment)
    })
    .with_legacy_matcher(|role, text| {
        is_enabled_fragment(role, text) || is_legacy_commit_attribution_fragment(role, text)
    })
}

fn is_legacy_commit_attribution_fragment(role: &str, text: &str) -> bool {
    role == "developer" && text.trim() == LEGACY_COMMIT_ATTRIBUTION_INSTRUCTIONS
}

fn is_enabled_fragment(role: &str, text: &str) -> bool {
    role == "developer"
        && text.trim_start().starts_with(START_MARKER)
        && text.contains("Co-authored-by: Codex <noreply@openai.com>")
        && (text.contains("Generated with [Codex](https://openai.com/codex/).")
            || text.contains("Generated with Codex."))
        && text.trim_end().ends_with(END_MARKER)
}
