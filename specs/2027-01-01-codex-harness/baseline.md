# Stage 0. Codex Harness baseline

[Scope](requirements.md) · [Fork map](plan.md#fork-map) · [Validation V0](validation.md#v0) · [Decisions](decisions.md#d008-baseline-run-before-controller-development)

1 January 2027 · `main` · `d30bd3268722668e20a6c3257fb2eacfd5cbe697`
macOS 27.0.1 arm64, rustc and Cargo 1.100.1, Python 3.14.6, Git 2.49.0.

This report records the stage 0 checks before the [English migration](../decisions.md#d004-english-repository-content). Revisions and checksums identify the versions checked at that time. The working copy initially contained roadmap changes and a new specification directory. Product code was unchanged. The checks covered the local build, standard mode and reference examples. CLI checks used temporary profiles and dummy data. No paid calls were made.

## V0 baseline sample

The [external checker](baseline_fixture.py) uses only the Python standard library and Git. It targets POSIX, Python ≥ 3.8 and Git with support for `init --initial-branch` and `--object-format=sha1`. Run the following from the project root.

```sh
fixture=specs/2027-01-01-codex-harness/baseline_fixture.py
python3 -I "$fixture" selftest
```

The command creates and removes two temporary repositories, changing only their contents. For a manual run, `repo=$(python3 -I "$fixture" create)` creates a separate working copy in `/tmp` and leaves it on disk. Check it with `python3 -I "$fixture" check "$repo" A`, substituting B or C as needed. Exit code 0 indicates a match, 1 indicates a mismatch or function error and 2 calls for diagnosis. Possible causes of code 2 include unavailable modules, I/O errors, a 5-second timeout, missing source or an incomplete A when checking C. Run only on trusted synthetic examples. The checker inspects working copy contents. It cannot establish commit provenance, access permissions or whether integration took place.

| Task and scope | Success criterion | Self-test observation |
| --- | --- | --- |
| A · `tags.py` | `normalize` trims leading and trailing spaces and converts to lowercase while preserving internal spaces | RED on the base, GREEN with reference solution A |
| B · `mask.py` | `mask` replaces characters with `*`, retaining the last two only if the length exceeds two | RED on the base, RED on an exception for the empty string, GREEN with the reference solution without A |
| C · `catalog.py` after A | `catalog` uses `tags.normalize` and removes empty values and duplicates while preserving order. A separate probe substitutes the normalizer | BLOCKED before A, RED on the base with A, GREEN with the reference solution |

Both cycles produced the same sequence of local revisions. Repeating with system Python 3.9.6 and Apple Git 2.54.0 yielded the same results. Apple Git warned that it was switching to `/tmp` for temporary files.

| Snapshot | SHA |
| --- | --- |
| Base | `8c355c56445e28fb54f1f91ebda1f652243ddd1e` |
| With reference solution A | `7088d05a9841d25f72f8688cce4673628f0bc239` |
| With reference solutions A, B and C | `7b95e646d40e11cabbe06283e03302b3000e15ec` |

The last snapshot passes all three checks. The self-test adds the reference solutions itself. For future comparisons, provide only task descriptions and source files, keep reference solutions out of the executor's reach and record the tree under test. The script starts no workers.

## Findings from the audit of backend B

- Outside unit tests, the [server](../../codex-rs/exec-server/src/server/session_registry.rs) sets `RECOVERY_RETENTION` to 80 seconds for a detached session. With a reconnection strategy, the [client](../../codex-rs/exec-server/src/client_recovery.rs) limits recovery attempts to a 50-second window. The [lifecycle description](../../codex-rs/exec-server/README.md#lifecycle) says processes terminate when the WebSocket closes. This revision allows reattachment. Once retention expires, the server removes the detached session and stops its processes. This mechanism offers no guarantee that long operations will survive indefinitely.
- `StdioCommand` selects the standard [stdio transport](../../codex-rs/exec-server/src/client_transport.rs). The [client](../../codex-rs/exec-server/src/client.rs) passes `reconnect_strategy=None` on this path. There is no automatic reconnection. Reconcile the operation's state before retrying.
- [Environment selection](../../codex-rs/core/src/environment_selection.rs) rejects an unavailable explicit ID. `to_selections` retains only ready environments. In the initial snapshot with `Ready` and `Failed`, `resolve_env(None)` requires an explicit ID. Implicit selection occurs only if a new filtered snapshot contains a single ready environment. For B, transfer and revocation of the binding during delegation and resumption still need testing. The audit did not establish whether failure triggers execution on the host.
- [Approval](../../codex-rs/core/src/tools/handlers/spec_workflow.rs) depends on `SessionSource::Cli`, enabled instructions and root session restrictions. The check validates the active `Grant` for a specific project and environment. These checks do not establish that milestone role restrictions are in place.

## Metrics before changing the workflow

[Section 8.3 of v1.0](codex-harness.md#83-four-core-kpis) defines the calculations. This sample has no log of real agent execution and independent acceptance. Build and self-test times are tracked separately. The specification's example figures cannot substitute for measurements.

| Metric | Value | Missing data |
| --- | --- | --- |
| Time per accepted task | `null` | Campaign interval and number of independently accepted tasks |
| First-pass acceptance | `null` | Initial verdicts and number of tasks submitted for review |
| Rework share | `null` | Active intervals by agent and links to confirmed defects |
| Autonomy | `null` | Active agent-hours, substantive interventions and uninterrupted intervals |
| Agent tokens, cost and resources | `null` | Provider data, prices and load measurements for a comparable run |

### How to collect the missing measurements

1. Before comparison, fix the authorized model profile, prompt versions, budget, resources, cache state, criteria, access policy and UTC time boundaries. V0 inputs are fixed and use no random number generator.
2. Run A and B on the same initial base with the standard CLI. Start C after integrating A. For each task, save the revision, external check result, time of first review, verdict, findings and human decisions. Count confirmation clicks separately from substantive interventions that changed the course of work.
3. Without automatic logging, manually record intervals with UTC start and end times, agent and task IDs, role, work type and, for fixes, the confirmed finding ID. Include time waiting for tools and model calls started by the agent. Exclude queue time and waits for a human. The initial RED → GREEN cycle is excluded from rework. Count an interval only once if it covers several findings. Record uninterrupted working time between interventions. Keep code, keys and raw logs private.
4. Repeat with the same inputs and resources, changing one factor. Count unique tasks and merge overlapping intervals for each agent. Report unfinished checks, gaps and variation across runs separately. If there are no interventions, report uninterrupted wall-clock time.

## Build and local checks

The primary command in `codex-rs` is `cargo build --locked --bin codex`. The V8 cache initially lacked the ICU submodule needed for an offline build. To run checks while the download was in progress, we used a separate temporary source copy excluding `.git`, `target`, `node_modules` and `specs`. In that copy's workspace root `Cargo.toml`, we changed only the V8 source from Git to a local checkout of the same revision, `90a65f887a0c0f048f3784afbcb320b373c8a2e0`. We removed only the corresponding `source` line from the copy of `Cargo.lock`. The project's dependency files remained unchanged.

After dependencies downloaded, the standard build in the working repository succeeded in 12 min 00 s according to Cargo, using the dev profile with debug information. The SHA-256 of `codex-rs/target/debug/codex` was `765b648c4b3988287ce15b241264f8d73291d0ee2940c37b06b66e72ca87f237`. Milestone mode remained disabled.

Cargo reported that the temporary build succeeded in 3 min 38 s, with warnings about `include_internal` and the size of `__eh_frame`. That build and the tests used a separate `CARGO_HOME`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0` and `RUST_MIN_STACK=16777216`. The tested `codex-cli 1.0.0` binary had SHA-256 `099d23a287f2aef8338ee12f82882fd82abb4ea27f6bd2d6ee807ab8e694c044`.

The first four checks passed on both binaries with temporary profiles. For the login check, `HOME`, `CODEX_HOME` and `CODEX_SQLITE_HOME` pointed to one temporary directory with file-based credential storage. Docker was checked separately.

| Check | Observed result |
| --- | --- |
| `codex debug prompt-input 'V0 fixture'` in the V0 repository with a local edit and a new file | The JSON contained the request and instructions for `spec_context`, `submit_spec`, `continue_spec`, `inspect_repository`, lplan and independent-review. The Conventional Commits rule appeared once. No automatic attribution markers appeared. |
| Empty profile, file-based credential storage | `codex login status` returned `Not logged in`, exit code 1. `codex login --with-access-token` rejected the invalid format of the dummy `not-a-jwt` supplied on stdin, exit code 1. |
| Integrity of the test project after these commands | HEAD, index bytes, top-level paths and file contents matched, including the edit to `tags.py` and the new `keep.txt`. |
| `codex exec-server --listen stdio` | In a temporary directory, JSON-RPC `initialize` → `initialized` → `process/start` with `["/usr/bin/printf","v0-ok"]` → `process/read` produced stdout `v0-ok`, exit code 0. The server reported version `0.0.0` and `sandboxType=none`. This tested the transport locally. |
| `docker version --format '{{.Client.Version}} {{.Server.Version}}'` | **BLOCKED on the first run.** Client 29.8.2. The OrbStack server did not respond even with socket access. The retry below established a connection. |

### Docker retry

1 January 2027, 20:01 MSK · **PASSED**. `docker context show` returned `orbstack`. The sandbox denied socket access. With access granted, `docker version` returned 29.10.2 for both client and server, and `docker info --format '{{.OperatingSystem}} {{.OSType}}/{{.Architecture}}'` returned `OrbStack linux/aarch64`. Both commands exited with code 0. This confirmed API availability. No containers were started. Isolation and resource limits remain for stage 3.

### Existing tests

We ran this selection in `codex-rs` with the temporary build settings.

```sh
cargo test --locked --no-fail-fast -p codex-core -p codex-cli -p codex-exec-server \
  --lib --test login --test independent_review --test process -- \
  spec_workflow resume_and_fork_do_not_restore_thread_environments_from_rollout \
  dropping_stdio_client_terminates_spawned_process \
  exec_server_resumes_detached_session_without_killing_processes \
  review_uses_installed_criteria_and_reports_incomplete_coverage \
  login_with_access_token_rejects_invalid_jwt
```

On the first sandboxed attempt, 47 tests passed and 3 failed while using local servers. Wiremock was denied permission to open a port twice and Exec Server exited with `Operation not permitted`. Repeating the same selection with `--offline`, localhost access, a separate `CODEX_HOME` and no authentication environment variables passed in full. Cargo's `--offline` flag restricts dependency downloads.

| Target | Passed | What the tests confirmed |
| --- | ---: | --- |
| [codex-core](../../codex-rs/core/src/tools/handlers/spec_workflow_tests.rs) | 45 | 44 checks matched `spec_workflow` and one came from [thread_manager_tests.rs](../../codex-rs/core/src/thread_manager_tests.rs). In that test, `resume` and `fork` use the default working directory and do not restore the previously selected directory from the rollout |
| [CLI login](../../codex-rs/cli/tests/login.rs) | 2 | Rejection of an invalid JWT and presence of specification instructions without automatic attribution using a dummy profile |
| [CLI review](../../codex-rs/cli/tests/independent_review.rs) | 1 | The local mock received the criteria once and the CLI reported the reason for the incomplete review |
| [Exec Server stdio](../../codex-rs/exec-server/src/client.rs) | 1 | Dropping the client terminated the child process running the test server |
| [Exec Server WebSocket](../../codex-rs/exec-server/tests/process.rs) | 1 | Reconnecting restored the previous session with a live process that continued until explicitly stopped |
| **Total** | **50** | **0 failures in the selection. The full workspace was not tested.** |

### Test interactions without user chat content

| Test actions | Verified response |
| --- | --- |
| Before approval, request environment information and tool discovery in Plan mode. Separately try `touch early.txt` | Environment information and discovery were available. The command was denied. README access was checked in standard mode |
| Approve document creation, update the plan and continue the task in the same chat | Eight documents were created. Work continued under the active grant |
| Cancel approval or interrupt the task | Cancellation wrote no documents. After interruption, the old grant was invalid |
| Select the saved directory in a new chat | Documents were restored. Changes required fresh confirmation |
| Request review with an approved specification and separately without one | In the first scenario, the prepared context included the requirements and omitted the `task_id` value. In the second, it produced only a draft that granted no permission to edit |

These scenarios exercised handlers and the test CLI. The evidence does not cover a full conversation with a live model, login to a real account, container behavior or autonomous work outcomes.
