mod world_state;

use std::sync::Arc;

use codex_extension_api::ContextContributor;
use codex_extension_api::ExtensionFuture;
use codex_extension_api::ExtensionRegistryBuilder;
use codex_extension_api::WorldStateContributionInput;
use codex_extension_api::WorldStateSectionContribution;

struct LegacyGitAttribution;

impl ContextContributor for LegacyGitAttribution {
    fn contribute_world_state<'a>(
        &'a self,
        _input: WorldStateContributionInput<'a>,
    ) -> ExtensionFuture<'a, Vec<WorldStateSectionContribution>> {
        Box::pin(async { vec![world_state::git_attribution_world_state_section()] })
    }
}

/// Neutralize attribution instructions retained in older threads without fetching settings.
pub fn install<C: Sync>(registry: &mut ExtensionRegistryBuilder<C>) {
    registry.prompt_contributor(Arc::new(LegacyGitAttribution));
}

#[cfg(test)]
#[path = "git_attribution_tests.rs"]
mod tests;
