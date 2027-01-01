# Stage 3 Docker fixture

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

## Run

```sh
cd codex-rs
cargo test --locked -p codex-harness
cargo test --locked -p codex-harness --lib isolation::tests::live_isolation -- --ignored --nocapture
```

Docker runs only on explicit request. See the [validation record](../../../specs/2027-01-01-codex-harness/validation.md#stage-3-isolation-checks)
for the tested versions and limitations.

## Controller contract

The caller supplies separate, trusted repository, scratch and immutable checks
directories. Use ordinary files and keep all real secrets out of the fixture.
One pool records the base HEAD once. A session can start and stop processes,
send stdin, read paged output and access workspace files. The implementer can
write only to a private copy and scratch. The controller checks the changed
paths before accepting a candidate. The reviewer and verifier each receive a
fresh read-only export and separate scratch. Put temporary output in `/tmp`.

Run lifecycle calls to completion. Call `capture` even after losing the RPC
connection. Retry a transient failure using the same binding. A failed import
leaves the container paused for inspection. Only an explicit `discard_failed`
decision can drop that unpublished work. Save the outcome before calling
`cleanup`. The candidate ref survives cleanup. The pool's retry state lives
in memory. A controller crash requires manual reconciliation of its labeled
containers, worktrees and refs. Stopping a container destroys its tmpfs data.
