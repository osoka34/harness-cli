//! Own exactly one executor container. The only commands run outside the
//! container are Docker CLI calls with arguments selected by this controller.
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

use crate::archive::excluded;
use crate::profile::Container as Limits;

#[cfg(test)]
#[path = "docker_tests.rs"]
mod tests;

const OWNER: &str = "io.harness.stage3.owner";
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub(super) struct Container {
    id: String,
    owner: String,
    max_export: u64,
}

const PROXIES: [&str; 5] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "FTP_PROXY",
];

fn check_environment(env: &Value) -> Result<()> {
    for entry in env.as_array().context("missing container environment")? {
        let value = entry.as_str().context("malformed environment")?;
        ensure!(
            matches!(
                value,
                "HOME=/tmp"
                    | "TMPDIR=/tmp"
                    | "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
            ) || value
                .strip_suffix('=')
                .is_some_and(|key| PROXIES.iter().any(|name| name.eq_ignore_ascii_case(key))),
            "unexpected container environment"
        );
    }
    Ok(())
}

fn docker() -> Command {
    let mut cmd = Command::new("docker");
    cmd.kill_on_drop(true).stdin(Stdio::null());
    cmd
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn validate(image: &str, l: &Limits) -> Result<()> {
    ensure!(
        image.strip_prefix("sha256:").is_some_and(valid_id),
        "expected an immutable Docker image ID"
    );
    ensure!(
        !l.privileged
            && !l.docker_socket
            && l.network_default == "deny"
            && l.allowed_hosts.is_empty(),
        "unsupported Docker permissions"
    );
    ensure!(
        (1..=i64::MAX as u64 / 1_000_000_000).contains(&l.cpu_cores)
            && (1..=i64::MAX as u64).contains(&l.pids_limit)
            && (6..=i64::MAX as u64 / 1_048_576).contains(&l.memory_mib)
            && (2..=i64::MAX as u64 / 1_048_576).contains(&l.disk_mib),
        "invalid resource limits"
    );
    Ok(())
}

fn input(dir: &Path) -> Result<String> {
    ensure!(
        dir.is_absolute() && dir.symlink_metadata()?.is_dir(),
        "expected absolute input directory"
    );
    let path = dir.canonicalize()?;
    ensure!(path.parent().is_some(), "invalid input root");
    let name = path.to_str().context("non-UTF-8 input")?;
    ensure!(
        !name.contains([',', '"', '\n', '\r']),
        "invalid Docker mount path"
    );
    let mut files = false;
    let mut pending = vec![path.clone()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let item = entry?;
            let ty = item.file_type()?;
            ensure!(
                !excluded(item.file_name().to_str().context("non-UTF-8 input entry")?)
                    && (ty.is_dir() || ty.is_file()),
                "input contains metadata or a special file"
            );
            files |= ty.is_file();
            if ty.is_dir() {
                pending.push(item.path());
            }
        }
    }
    ensure!(files, "empty input directory");
    Ok(name.into())
}

async fn run(command: &mut Command) -> Result<String> {
    let out = timeout(TIMEOUT, command.output())
        .await
        .context("Docker timed out")??;
    ensure!(
        out.status.success(),
        "Docker failed ({}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

async fn inspect(id: &str) -> Result<Value> {
    let data = run(docker().args(["container", "inspect", "--format", "{{json .}}", id])).await?;
    Ok(serde_json::from_str(&data)?)
}

fn owned<'a>(doc: &'a Value, owner: &str) -> Result<&'a str> {
    let id = doc["Id"].as_str().context("no container ID")?;
    ensure!(
        valid_id(id) && doc["Config"]["Labels"][OWNER] == owner,
        "foreign container"
    );
    Ok(id)
}

// Check the *effective* cgroup controls and mount sizes, not just Docker flags.
// The preflight runs in the pinned image before the first session can connect.
const PREFLIGHT: &str = r#"
set -eu
test "$(id -u)" = 65534
test "$(id -g)" = 65534
grep -Eq '^CapEff:[[:space:]]+0+$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test "$(ls /sys/class/net)" = lo
test ! -w /
test ! -w /checks
test -n "$(find /checks -type f -readable -print -quit)"
test ! -w /dev/shm
test -x /usr/local/bin/harness-exec
cd /sys/fs/cgroup
cat cpu.max memory.max pids.max
df -Pk -t tmpfs /tmp | awk 'NR==2 {print $2}'
if [ "$1" = readonly ]; then
    test ! -w /workspace
    test -n "$(find /workspace -type f -readable -print -quit)"
    echo 0
else
    test ! -w /input
    test -n "$(find /input -type f -readable -print -quit)"
    test -w /workspace
    df -Pk -t tmpfs /workspace | awk 'NR==2 {print $2}'
fi
"#;

fn check_limits(data: &str, l: &Limits, readonly: bool) -> Result<()> {
    let values = data
        .split_whitespace()
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .context("missing or unbounded cgroup or disk limit")?;
    let [quota, period, memory, pids, scratch, workspace] = values[..] else {
        anyhow::bail!("missing resource measurements")
    };
    ensure!(
        period > 0 && period.checked_mul(l.cpu_cores) == Some(quota),
        "CPU quota mismatch"
    );
    ensure!(
        memory == l.memory_mib * 1_048_576 && pids == l.pids_limit,
        "memory or process quota mismatch"
    );
    ensure!(
        scratch > 0
            && (workspace == 0) == readonly
            && workspace
                .checked_add(scratch)
                .is_some_and(|sum| sum <= l.disk_mib * 1024),
        "disk quota mismatch"
    );
    Ok(())
}

impl Container {
    pub(super) async fn launch(
        image: &str,
        l: &Limits,
        source: &Path,
        checks: &Path,
        readonly: bool,
        execute_scratch: bool,
        expiry: Option<u64>,
    ) -> Result<Self> {
        Self::provision(image, l, source, checks, readonly, execute_scratch, expiry)
            .await
            .context("BLOCKED: isolated Docker environment unavailable")
    }

    async fn provision(
        image: &str,
        l: &Limits,
        source: &Path,
        checks: &Path,
        readonly: bool,
        execute_scratch: bool,
        expiry: Option<u64>,
    ) -> Result<Self> {
        validate(image, l)?;
        let source = input(source)?;
        let checks = input(checks)?;
        ensure!(
            !Path::new(&source).starts_with(&checks) && !Path::new(&checks).starts_with(&source),
            "overlapping inputs"
        );
        let token = tempfile::Builder::new()
            .prefix("harness-")
            .rand_bytes(24)
            .tempdir()?;
        let owner = token
            .path()
            .file_name()
            .context("owner")?
            .to_string_lossy()
            .to_string();
        let source_target = if readonly { "/workspace" } else { "/input" };
        let scratch = if readonly { l.disk_mib } else { l.disk_mib / 2 };
        // Cargo runs newly compiled test binaries in the read-only verifier.
        let execution = if execute_scratch { "exec" } else { "noexec" };
        let mut create = docker();
        create.args([
            "create",
            "--pull=never",
            "--name",
            &owner,
            "--label",
            &format!("{OWNER}={owner}"),
            "--read-only",
            "--user=65534:65534",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--network=none",
            "--ipc=none",
            "--cgroupns=private",
            "--log-driver=none",
            "--env=HOME=/tmp",
            "--env=TMPDIR=/tmp",
            &format!("--cpus={}", l.cpu_cores),
            &format!("--pids-limit={}", l.pids_limit),
            &format!("--memory={}m", l.memory_mib),
            &format!("--memory-swap={}m", l.memory_mib),
            &format!("--tmpfs=/tmp:rw,nosuid,nodev,{execution},size={scratch}m,mode=1777"),
            &format!("--mount=type=bind,src={source},dst={source_target},readonly"),
            &format!("--mount=type=bind,src={checks},dst=/checks,readonly"),
        ]);
        // Docker can inject authenticated proxy settings from its client config.
        for key in PROXIES {
            create.arg(format!("--env={key}="));
            create.arg(format!("--env={}=", key.to_ascii_lowercase()));
        }
        if !readonly {
            // Docker cp can see the directory beneath a direct tmpfs mount.
            // Use an anonymous local volume so export sees the same bounded files.
            create.arg(format!(
                "--mount=type=volume,dst=/workspace,volume-nocopy,volume-driver=local,volume-opt=type=tmpfs,volume-opt=device=tmpfs,\"volume-opt=o=size={}m,mode=1777,nosuid,nodev\"",
                l.disk_mib - scratch
            ));
        }
        // Start the timer inside the verifier, after Docker provisioning.
        // Round down conservatively for second-resolution container clocks.
        // Only a controller-supplied integer is passed to the fixed program.
        if let Some(end) = expiry {
            const TIMER: &str = r#"seconds=$(awk -v end="$1" 'BEGIN {
                left=end-systime()-1
                if (left<1) exit 1
                printf "%.0f", left
            }')
            exec /bin/sleep "$seconds""#;
            create.args([
                "--entrypoint=/bin/sh",
                image,
                "-ec",
                TIMER,
                "deadline",
                &end.to_string(),
            ]);
        } else {
            create.args(["--entrypoint=/bin/sleep", image, "infinity"]);
        }
        let id = match run(&mut create).await {
            Ok(id) if valid_id(&id) => id,
            result => {
                // A failed create can still leave a container behind.
                if let Ok(doc) = inspect(&owner).await
                    && let Ok(id) = owned(&doc, &owner)
                {
                    run(docker().args(["rm", "-fv", id])).await?;
                }
                anyhow::bail!("invalid Docker create response: {result:?}");
            }
        };
        let container = Self {
            id,
            owner,
            max_export: l.disk_mib * 1_048_576,
        };
        if let Err(error) = container.check(image, l, readonly, &source, &checks).await {
            container
                .remove()
                .await
                .with_context(|| format!("failed cleanup {} after {error:#}", container.id))?;
            return Err(error);
        }
        Ok(container)
    }

    async fn check(
        &self,
        image: &str,
        l: &Limits,
        readonly: bool,
        input_dir: &str,
        checks: &str,
    ) -> Result<()> {
        let doc = inspect(&self.id).await?;
        ensure!(
            owned(&doc, &self.owner)? == self.id && doc["Image"] == image,
            "wrong Docker image or container"
        );
        check_environment(&doc["Config"]["Env"])?;
        let host = &doc["HostConfig"];
        ensure!(
            host["NetworkMode"] == "none"
                && host["ReadonlyRootfs"] == true
                && host["Privileged"] == false
                && host["IpcMode"] == "none"
                && host["LogConfig"]["Type"] == "none",
            "unsafe container settings"
        );
        let source = if readonly { "/workspace" } else { "/input" };
        let mut binds = Vec::new();
        let mut workspace = false;
        for m in doc["Mounts"].as_array().context("missing mounts")? {
            let target = m["Destination"]
                .as_str()
                .context("missing mount destination")?;
            if m["Type"] == "tmpfs" && target == "/tmp" {
                continue;
            }
            if !readonly
                && target == "/workspace"
                && m["Type"] == "volume"
                && m["Driver"] == "local"
                && m["RW"] == true
            {
                workspace = true;
                continue;
            }
            ensure!(
                m["Type"] == "bind"
                    && m["RW"] == false
                    && m["Source"]
                        == if target == "/checks" {
                            checks
                        } else {
                            input_dir
                        },
                "unexpected container mount"
            );
            binds.push(target);
        }
        ensure!(
            workspace != readonly
                && binds.len() == 2
                && binds.contains(&source)
                && binds.contains(&"/checks"),
            "unexpected input mounts"
        );
        run(docker().args(["start", &self.id])).await?;
        let role = if readonly { "readonly" } else { "writer" };
        let data =
            run(docker().args(["exec", &self.id, "/bin/sh", "-c", PREFLIGHT, "check", role]))
                .await?;
        check_limits(&data, l, readonly)?;
        if !readonly {
            run(docker().args([
                "exec",
                &self.id,
                "/bin/sh",
                "-ec",
                "cp -R /input/. /workspace/ && find /workspace -mindepth 1 -exec chmod u+w {} +",
            ]))
            .await?;
        }
        Ok(())
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn command(&self) -> Command {
        let mut cmd = docker();
        cmd.args([
            "exec",
            "-i",
            "-w",
            "/workspace",
            &self.id,
            "/usr/local/bin/harness-exec",
        ]);
        cmd
    }

    async fn checked(&self) -> Result<Value> {
        let doc = inspect(&self.id).await?;
        ensure!(owned(&doc, &self.owner)? == self.id, "container replaced");
        Ok(doc)
    }

    pub(super) async fn tools(&self, kind: crate::environment::Kind) -> Result<String> {
        use crate::environment::Kind;
        let probe = match kind {
            Kind::Base => return Ok(String::new()),
            Kind::Rust => "rustc --version && cargo --version && cc --version && ld --version",
            Kind::Python => "python3 --version && python3 -m pip --version",
        };
        run(docker().args(["exec", "-w", "/", &self.id, "/bin/sh", "-ec", probe]))
            .await
            .context("BLOCKED: required tool unavailable")
    }

    pub(super) async fn thaw(&self) -> Result<()> {
        ensure!(
            self.checked().await?["State"]["Paused"] == true,
            "worker not paused"
        );
        run(docker().args(["unpause", &self.id])).await?;
        Ok(())
    }

    pub(super) async fn interrupt_verifier(&self) -> Result<()> {
        let doc = self.checked().await?;
        if doc["State"]["Status"] == "exited" {
            return Ok(());
        }
        self.pause(&doc).await
    }

    pub(super) async fn freeze(&self) -> Result<()> {
        self.pause(&self.checked().await?).await
    }

    async fn pause(&self, doc: &Value) -> Result<()> {
        ensure!(doc["State"]["Running"] == true, "workspace unavailable");
        if doc["State"]["Paused"] != true {
            run(docker().args(["pause", &self.id])).await?;
        }
        ensure!(
            self.checked().await?["State"]["Paused"] == true,
            "could not freeze worker"
        );
        Ok(())
    }

    pub(super) async fn export(&self, dest: &Path) -> Result<()> {
        ensure!(
            self.checked().await?["State"]["Paused"] == true,
            "worker not paused"
        );
        // Keep the worker paused until the controller validates the whole
        // archive and explicitly removes it. Failed exports can be retried.
        // A sparse file on tmpfs can expand when Docker serializes the tar.
        // Limit the stream before writing to the host, including tar headers.
        let mut output = fs::File::create_new(dest)?;
        let mut copy = docker()
            .args(["cp", &format!("{}:/workspace/.", self.id), "-"])
            .stdout(Stdio::piped())
            .spawn()?;
        timeout(TIMEOUT, async {
            use std::io::Write;
            let mut reader = copy.stdout.take().context("missing archive pipe")?;
            let mut remaining = self.max_export;
            let mut buf = vec![0; 65536];
            loop {
                let n = reader.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                remaining = remaining
                    .checked_sub(n as u64)
                    .context("oversized Docker archive")?;
                output.write_all(&buf[..n])?;
            }
            ensure!(copy.wait().await?.success(), "Docker export failed");
            Ok(())
        })
        .await
        .context("Docker export timed out")?
    }

    pub(super) async fn remove(&self) -> Result<()> {
        self.checked().await?;
        run(docker().args(["rm", "-fv", &self.id])).await?;
        Ok(())
    }
}
