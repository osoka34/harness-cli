use std::time::Duration;

use app_test_support::MockResponsesConfig;
use core_test_support::responses;
use predicates::str::contains;
use pretty_assertions::assert_eq;
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn review_uses_installed_criteria_and_reports_incomplete_coverage() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    assert_cmd::Command::new("git")
        .current_dir(project.path())
        .args(["init", "--quiet"])
        .assert()
        .success();
    let server = responses::start_mock_server().await;
    MockResponsesConfig::new(&server.uri()).write(home.path())?;
    let gap = "Could not read the target revision.";
    let review = json!({
        "findings": [],
        "overall_correctness": "review incomplete",
        "overall_explanation": gap,
        "overall_confidence_score": 0.0
    });
    let mock = responses::mount_sse_once(
        &server,
        responses::sse(vec![
            responses::ev_assistant_message("msg", &review.to_string()),
            responses::ev_completed("resp"),
        ]),
    )
    .await;
    assert_cmd::Command::new(codex_utils_cargo_bin::cargo_bin("codex")?)
        .current_dir(project.path())
        .env("CODEX_HOME", home.path())
        .env("CODEX_SQLITE_HOME", home.path())
        .env("CODEX_API_KEY", "dummy")
        .env_remove("CODEX_ACCESS_TOKEN")
        .args(["review", "--commit", "deadbeef"])
        .timeout(Duration::from_secs(30))
        .assert()
        .success()
        .stdout(contains(gap));

    let skill = home.path().join("skills/.system/independent-review");
    let criteria = std::fs::read_to_string(skill.join("references/review.md"))?;
    assert!(skill.join("SKILL.md").is_file());
    let request = mock.single_request();
    let instructions = request.instructions_text();
    assert_eq!(instructions.matches(criteria.as_str()).count(), 1);
    assert!(instructions.contains("review incomplete"));
    assert!(
        request
            .message_input_texts("user")
            .iter()
            .any(|text| text.contains("commit deadbeef"))
    );
    Ok(())
}
