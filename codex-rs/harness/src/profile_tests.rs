use super::Profile;

pub(crate) fn appendix_a() -> &'static str {
    let spec = include_str!("../../../specs/2027-01-01-codex-harness/codex-harness.md");
    let (_, section) = spec.split_once("## Приложение A.").unwrap();
    let (_, yaml) = section.split_once("```yaml").unwrap();
    yaml.split_once("```").unwrap().0.trim_start()
}

#[test]
fn appendix_a_roundtrips_with_seconds_and_all_fields() -> anyhow::Result<()> {
    let profile = Profile::parse(appendix_a())?;
    assert_eq!(profile.milestone.max_wall_time, 28_800);
    assert_eq!(profile.session.soft_deadline, 2_700);
    assert_eq!(profile.task.heartbeat_interval, 15);
    let restored: Profile = serde_json::from_str(&serde_json::to_string(&profile)?)?;
    restored.validate()?;
    assert_eq!(restored, profile);
    Ok(())
}

#[test]
fn rejects_unsupported_unsafe_or_inconsistent_profiles() {
    for (field, invalid) in [
        ("schema_version: 1", "schema_version: 2"),
        ("milestone:", "misspelled: 1\nmilestone:"),
        ("cpu_cores: 2", "cpu_cores: 2\n    other: true"),
        ("pids_limit: 256", "pids_limit: -1"),
        ("max_concurrent_tasks: 3", "max_concurrent_tasks: 0"),
        ("host_fallback: false", "host_fallback: true"),
        ("backend: central_exec_server", "backend: unknown"),
        ("raw_prompts: false", "raw_prompts: true"),
        ("15s", "0s"),
        ("15s", "1.5s"),
        ("15s", "-1s"),
        ("15s", "15"),
        ("15s", "15ms"),
        ("15s", "18446744073709551615h"),
        ("45m", "55m"),
        ("55m", "61m"),
        ("max_active_time: 60m", "max_active_time: 61m"),
        ("0.80", ".nan"),
        ("0.80", "0.60"),
        ("initial_backoff: 2s", "initial_backoff: 121s"),
    ] {
        let yaml = appendix_a().replace(field, invalid);
        assert!(Profile::parse(&yaml).is_err(), "accepted {invalid}");
    }
}

#[test]
fn permits_tighter_outer_limits_and_disabled_retries() -> anyhow::Result<()> {
    let yaml = appendix_a()
        .replace("8h", "20m")
        .replace("max_active_time: 60m", "max_active_time: 10m")
        .replace("llm_max_retries: 5", "llm_max_retries: 0");
    let mut profile = Profile::parse(&yaml)?;
    assert_eq!(profile.session.max_active_time, 600);
    profile.task.llm_request_timeout = 0;
    assert!(profile.validate().is_err());
    Ok(())
}
