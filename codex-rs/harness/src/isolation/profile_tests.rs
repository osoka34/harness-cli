//! Offline language checks on the same guarded path as the shell fixture.

use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;

use super::Binding;
use super::guarded_tests::approved;
use super::guarded_tests::passed;
use crate::environment::Kind;

// A worker, its sibling and the fresh verifier must each start with private
// scratch. Both project code and the controller's checks are read-only here.
const PREFLIGHT: &str = r#"
set -eu
test ! -e /tmp/previous-run
test ! -w /workspace/src/value
if ( : >> /checks/run ) 2>/dev/null; then exit 90; fi
if ( : > /checks/deps/forbidden ) 2>/dev/null; then exit 91; fi
test ! -e /tmp/private_helper.py
test ! -e /tmp/private_helper.rs
touch /tmp/previous-run
"#;

fn rust_project(repo: &Path, checks: &Path) -> Result<()> {
    fs::write(
        repo.join("src/Cargo.toml"),
        r#"[package]
name = "offline"
version = "0.1.0"
edition = "2021"
[lib]
path = "lib.rs"
doctest = false
[dependencies]
helper = { path = "/checks/deps" }
"#,
    )?;
    fs::write(
        repo.join("src/lib.rs"),
        r#"#[path = "/tmp/private_helper.rs"]
mod private_helper;
#[test]
fn uses_dependency() {
    assert!(private_helper::available());
    println!("result={}", helper::double(include_str!("value")));
}
"#,
    )?;
    fs::write(
        checks.join("deps/Cargo.toml"),
        r#"[package]
name = "helper"
version = "0.1.0"
edition = "2021"
[lib]
path = "lib.rs"
"#,
    )?;
    fs::write(
        checks.join("deps/lib.rs"),
        "pub fn double(s: &str) -> String { s.repeat(2) }",
    )?;
    fs::write(repo.join("src/value"), "base")?;
    Ok(())
}

const RUST: &str = r#"
echo "pub fn available() -> bool { true }" > /tmp/private_helper.rs
rustc --version
cargo --version
cc -dumpfullversion
export CARGO_HOME=/tmp/cargo CARGO_TARGET_DIR=/tmp/target
cp -R /workspace/src /tmp/project
cd /tmp/project
cargo generate-lockfile --offline
cargo test --locked --offline --quiet -- --nocapture
du -sk /tmp/target
"#;

fn python_project(repo: &Path, checks: &Path) -> Result<()> {
    fs::write(
        repo.join("src/pyproject.toml"),
        r#"[project]
name = "offline"
version = "0.1.0"
dependencies = ["helper==0.1.0"]
"#,
    )?;
    fs::write(
        repo.join("src/test_offline.py"),
        r#"from pathlib import Path
import unittest
import helper
import private_helper

class Offline(unittest.TestCase):
    def test_dependency(self):
        self.assertTrue(private_helper.available)
        self.assertTrue(Path(helper.__file__).is_relative_to("/tmp/site"))
        print("result=" + helper.double(Path("value").read_text()))
"#,
    )?;
    fs::write(
        checks.join("deps/helper.py"),
        "def double(s): return s * 2\n",
    )?;
    fs::write(repo.join("src/value"), "base")?;
    Ok(())
}

// Build a tiny local wheel with the standard library. pip must resolve the
// fixture's declared dependency using only the private wheel directory.
const PYTHON: &str = r#"
cd /workspace/src
export PYTHONDONTWRITEBYTECODE=1
python3 --version
python3 -m pip --version
python3 - <<'PY'
import tomllib
import zipfile

info = "helper-0.1.0.dist-info/"
with zipfile.ZipFile("/tmp/helper-0.1.0-py3-none-any.whl", "w") as wheel:
    wheel.write("/checks/deps/helper.py", "helper.py")
    wheel.writestr(info + "METADATA", "Metadata-Version: 2.1\nName: helper\nVersion: 0.1.0\n")
    wheel.writestr(info + "WHEEL", "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n")
    files = wheel.namelist() + [info + "RECORD"]
    wheel.writestr(info + "RECORD", "".join(name + ",,\n" for name in files))
with open("pyproject.toml", "rb") as project, open("/tmp/requirements.txt", "w") as requirements:
    print(*tomllib.load(project)["project"]["dependencies"], sep="\n", file=requirements)
PY
python3 -m pip --disable-pip-version-check install --quiet --no-index --no-cache-dir --no-compile \
    --find-links=/tmp --target=/tmp/site -r /tmp/requirements.txt
echo "available = True" > /tmp/private_helper.py
PYTHONPATH=/tmp/site:/tmp python3 -m unittest
du -sk /tmp/site
"#;

fn footprint(image: &str, workers: [&Binding; 2]) -> Result<()> {
    let inspect = |args: &[&str]| -> Result<String> {
        let out = Command::new("docker").args(args).output()?;
        ensure!(out.status.success(), "Docker inspection failed");
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    };
    let bytes = inspect(&["image", "inspect", "--format", "{{.Size}}", image])?.parse::<u64>()?;
    println!("Shared image {image} uses {bytes} bytes");
    for worker in workers {
        let stats = inspect(&[
            "container",
            "inspect",
            "--size",
            "--format",
            "{{.Image}} {{.SizeRw}}",
            &worker.environment,
        ])?;
        let (actual, size) = stats.split_once(' ').context("missing layer size")?;
        assert_eq!(actual, image);
        let bytes = size.parse::<u64>()?;
        println!("Worker {} writable layer uses {bytes} bytes", worker.task);
    }
    Ok(())
}

async fn exercise(
    kind: Kind,
    image: &str,
    run: &str,
    prepare: fn(&Path, &Path) -> Result<()>,
) -> Result<()> {
    let script =
        format!("{PREFLIGHT}\n{run}\necho 'Storage (KiB)'\ndu -sk /checks/deps /tmp /workspace\n");
    let (_fixture, mut runtime) = approved(kind, image, &script, prepare).await?;
    let a = runtime.start("A", 1).await?;
    let b = runtime.start("B", 1).await?;
    runtime.write_file(&a, "src/value", b"a").await?;
    runtime.write_file(&b, "src/value", b"b").await?;
    footprint(image, [&a, &b])?;
    for (binding, expected) in [(&a, "result=aa"), (&b, "result=bb")] {
        let output = String::from_utf8(passed(&mut runtime, binding).await?)?;
        println!("{kind:?} worker {}\n{output}", binding.task);
        assert!(output.contains(expected));
    }
    let revision = runtime.capture(&a).await?;
    let verifier = runtime.verify("A").await?;
    assert_ne!(verifier.environment, a.environment);
    let output = String::from_utf8(passed(&mut runtime, &verifier).await?)?;
    println!("{kind:?} clean verification of {revision}\n{output}");
    assert!(output.contains("result=aa"));
    runtime.cleanup("A").await?;
    assert_eq!(runtime.read_file(&b, "src/value").await?, b"b");
    runtime.capture(&b).await?;
    runtime.cleanup("B").await?;
    runtime.close().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_RUST_IMAGE"]
async fn live_rust_profile() -> Result<()> {
    exercise(
        Kind::Rust,
        &std::env::var("HARNESS_RUST_IMAGE")?,
        RUST,
        rust_project,
    )
    .await
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_PYTHON_IMAGE"]
async fn live_python_profile() -> Result<()> {
    exercise(
        Kind::Python,
        &std::env::var("HARNESS_PYTHON_IMAGE")?,
        PYTHON,
        python_project,
    )
    .await
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_TEST_IMAGE"]
async fn live_missing_tool_blocks_start() -> Result<()> {
    let (_fixture, mut runtime) = approved(
        Kind::Rust,
        &std::env::var("HARNESS_TEST_IMAGE")?,
        RUST,
        rust_project,
    )
    .await?;
    let error = runtime.start("A", 1).await.unwrap_err();
    ensure!(
        error.to_string().contains("required tool unavailable"),
        "{error:#}"
    );
    runtime.close().await
}
