# Isolated Docker fixtures

Use a trusted local Linux Docker daemon with cgroup v2, the local volume driver,
tmpfs and support for pausing containers. The test creates a disposable Git
repository, two worker slots and a separate verification slot. All input is dummy
data. The standard CLI and model clients are outside this test.

## Build the compact image

Build once on a trusted Linux GNU arm64 or amd64 development machine or CI
runner with Rust 1.99.1, the workspace's native prerequisites and a Debian
trixie compatible ABI. Run from the repository root. The existing `dev-small`
profile strips symbols. For offline builds, prepopulate Cargo's cache and add
`--offline`. Cargo's build directory and dependencies remain on the build host.

```sh
set -eu
out=$(mktemp -d)
(
    cd codex-rs
    export STABLE_GIT_COMMIT=b346607479bca544fcb9d7d7954c8463e45a4a61
    cargo build --locked --profile dev-small -p codex-exec-server --bin harness-exec
    cp "${CARGO_TARGET_DIR:-target}/dev-small/harness-exec" "$out/"
)
```

For Docker on macOS, transfer just this trusted Linux binary into an empty
directory named by `$out`. Run the following from the repository root on the
Docker host. Use a native image architecture matching the executable. Packaging
requires BuildKit and the pinned Debian slim base. The build uses `ldd` on the
trusted executable. Only use artifacts from the trusted build.

```sh
docker build --network none --iidfile "$out/image-id" \
  -f codex-rs/harness/docker/Dockerfile "$out"
export HARNESS_TEST_IMAGE=$(cat "$out/image-id")
docker image inspect --format '{{.Id}} {{.Size}}' "$HARNESS_TEST_IMAGE"
```

The final image contains the executor, shell, V2 utility commands, their dynamic
loader and shared libraries, and package notices. The fixture has no package
manager, compiler or source checkout. Add workload-specific tools to a separate
pinned image when a workload requires them. Workers, reviewers and verifiers
share the same base image. The live test checks a 128 MiB fixture image budget
and reports each writer's Docker layer size after edits. These numbers exclude
the bounded tmpfs workspace and scratch, and host-side Git and snapshot storage.

The stamp identifies the protocol baseline used by this fork. The client checks
the provider ID for that revision on GNU Linux arm64 or amd64. Update the stamp,
client pin and compatibility tests together when changing that baseline. The
controller separately requires the trusted image's full local SHA-256 ID. A
provider ID alone cannot authenticate an image.

## Language images

Use the same trusted Linux executable for each profile. To reuse an existing
approved compact image, create a fresh build context from the repository root.

```sh
set -eu
out=$(mktemp -d)
container=$(docker create --pull=never --network none "$HARNESS_TEST_IMAGE" /bin/sh)
docker cp "$container:/usr/local/bin/harness-exec" "$out/harness-exec"
docker rm "$container"
```

Packaging needs access to Debian package repositories. The recipe pins the
base image and primary language tools. Transitive packages can change.
Approve each resulting local image ID before using it. The runtime never
pulls images, installs system packages or connects to a registry.

```sh
ids=$(mktemp -d)
for profile in rust python; do
    docker build --build-arg PROFILE="$profile" --iidfile "$ids/$profile" \
      -f codex-rs/harness/docker/Profile.Dockerfile "$out"
done
export HARNESS_RUST_IMAGE=$(cat "$ids/rust")
export HARNESS_PYTHON_IMAGE=$(cat "$ids/python")
```

## Run

```sh
cd codex-rs
cargo test --locked --offline -p codex-harness
cargo test --locked --offline -p codex-harness --lib isolation:: -- --ignored --nocapture --test-threads=1
```

The second command requires Docker and the three image variables. It also
runs the private transport tests for stage 3. See the [validation record](../../../specs/2027-01-01-codex-harness/validation.md#stage-4-verification).

## Controller contract

Use disposable, separate repository, scratch and checks directories, all
controlled by the trusted caller. Use ordinary files and dummy data. Supply a
checks directory containing a nonempty `run` shell script and any approved
offline inputs under `deps/`. Keep controller storage and real credentials
outside these trees. Keep the host and Docker clocks synchronized.

1. Resolve each task's [Pin](../src/environment.rs) against a trusted image map
   and the committed base. A visible `Cargo.toml` or `pyproject.toml` suggests a
   profile. Supply an explicit trusted choice for mixed projects.
2. Open one [Ledger](../src/ledger.rs) per milestone in a private persistent
   directory with independent host, organization and project restrictions.
   Supply trusted Unix seconds. Present the full policy returned by `propose`
   and call `resolve` with its exact hash and the user's decision. Suppress
   duplicate prompts. Keep full terms private and use `history` for the
   sanitized audit. On restart supply current restrictions and use `pending`
   to recover outstanding requests.
3. Give the ledger to [Runtime](../src/isolation/guarded.rs). Keep the runtime
   in the controller. Associate each binding with its authenticated session.
   Only route typed requests for that session. An authorization failure carries
   the [Decision](../src/policy.rs) via `anyhow::Error::downcast_ref`. The
   controller may propose a versioned extension and show the returned delta.
   Resolve action, spend and time changes between checks. For new mounts,
   path scopes, test inputs or physical limits, save and retire the workers,
   close the runtime and resolve the pending proposal through the reopened
   ledger before creating fresh environments.
4. Use `begin_tests` and `poll_tests` to run only `/bin/sh /checks/run` in
   a separate read-only verifier with private scratch. Rust verification
   permits execution in bounded `/tmp` for Cargo test binaries. Worker checks
   use a frozen preview. Clean verification uses the recorded revision.
   The controller can inspect reviewer proposals by digest. Save any accepted
   proposal separately and request approval for the new suite digest.
5. Call `revoke` to interrupt running checks and save available writer edits.
   Run lifecycle calls to completion. Use `capture` even after losing the RPC
   connection. Retry transient failures with the same binding. Failed import
   leaves the container paused for inspection. Only explicit `discard_failed`
   can drop unpublished edits. Record outcomes before `cleanup`, then `close`.
   Candidate refs survive cleanup. A failed launch can retry cleanup by task ID.

The approval journal persists across sessions. Live Docker handles, proposals
for test content and recovery retries are in memory. A controller crash requires
manual reconciliation of labeled containers, worktrees and refs. Stopping a
writer destroys its tmpfs data. The ordinary CLI does not use this API.
