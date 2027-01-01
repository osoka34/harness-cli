//! Controller-selected tools and immutable test inputs for one task.
//! Only a trusted image map can translate a profile into a Docker image ID.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use tempfile::TempDir;

use crate::Archive;
use crate::archive::excluded;
use crate::archive::oid;
use crate::archive::relative;

#[cfg(test)]
#[path = "environment_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Base,
    Rust,
    Python,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub kind: Kind,
    pub image: String,
    pub base: String,
    /// SHA-256 of the approved suite, including any offline dependencies.
    pub checks_digest: String,
}

fn lowercase_oid(value: &str) -> bool {
    oid(value) && !value.bytes().any(|b| b.is_ascii_uppercase())
}

fn sha256(value: &str) -> bool {
    value.len() == 64 && lowercase_oid(value)
}

impl Pin {
    /// Resolve a request for approval. Repository data can suggest a language,
    /// but the override and available images come from the trusted controller.
    pub fn select(
        archive: &Archive,
        base: &str,
        roots: &[String],
        requested: Option<Kind>,
        images: &BTreeMap<Kind, String>,
        checks: &Path,
    ) -> Result<Self> {
        ensure!(
            lowercase_oid(base)
                && archive.git(&["rev-parse", "--verify", &format!("{base}^{{commit}}")])? == base,
            "invalid environment revision"
        );
        ensure!(
            !roots.is_empty() && roots.iter().all(|root| relative(root) && !excluded(root)),
            "invalid environment scope"
        );
        let suite_root = checks.canonicalize()?;
        ensure!(
            !suite_root.starts_with(archive.repo()) && !archive.repo().starts_with(&suite_root),
            "checks must be separate from project files"
        );
        let mut detected = None;
        for name in archive.entries(base)?.keys() {
            if !crate::policy::valid_path(name)
                || !roots.iter().any(|root| Path::new(name).starts_with(root))
            {
                continue;
            }
            let kind = match name.rsplit('/').next() {
                Some("Cargo.toml") => Kind::Rust,
                Some("pyproject.toml") => Kind::Python,
                _ => continue,
            };
            ensure!(
                requested.is_some() || detected.is_none_or(|previous| previous == kind),
                "mixed project requires an explicit environment"
            );
            detected = Some(kind);
        }
        let kind = requested.or(detected).unwrap_or(Kind::Base);
        let image = images.get(&kind).context("unavailable environment")?;
        let pin = Self {
            kind,
            image: image.clone(),
            base: base.into(),
            checks_digest: suite(checks, None)?,
        };
        pin.validate()?;
        Ok(pin)
    }

    /// Check the representation. Trust comes from the approved policy.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            lowercase_oid(&self.base)
                && self.image.strip_prefix("sha256:").is_some_and(sha256)
                && sha256(&self.checks_digest),
            "invalid environment pin"
        );
        Ok(())
    }

    /// Capture the controller-owned suite for a read-only mount. The digest
    /// covers the actual copied bytes. Keep the handle alive until cleanup.
    pub fn snapshot(&self, checks: &Path, scratch: &Path) -> Result<TempDir> {
        self.validate()?;
        let root = scratch.canonicalize()?;
        ensure!(
            !root.starts_with(checks.canonicalize()?),
            "overlapping suite and scratch"
        );
        let copy = tempfile::tempdir_in(root)?;
        ensure!(
            suite(checks, Some(copy.path()))? == self.checks_digest,
            "approved suite changed"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(copy.path(), fs::Permissions::from_mode(0o755))?;
        }
        Ok(copy)
    }

    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self {
            kind: Kind::Base,
            image: format!("sha256:{}", "b".repeat(64)),
            base: "a".repeat(40),
            checks_digest: "c".repeat(64),
        }
    }
}

// Hash sorted relative names, types and fixed-size content hashes. Normalize
// permissions so metadata changes cannot grant execution in a later snapshot.
fn suite(checks: &Path, copy: Option<&Path>) -> Result<String> {
    ensure!(
        checks.symlink_metadata()?.is_dir(),
        "expected checks directory"
    );
    let mut hash = Sha256::new();
    let mut run = false;
    let mut pending = vec![checks.to_owned()];
    while let Some(dir) = pending.pop() {
        let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let name = path
                .strip_prefix(checks)?
                .to_str()
                .context("non-UTF-8 check path")?;
            ensure!(relative(name) && !excluded(name), "invalid check path");
            let metadata = path.symlink_metadata()?;
            ensure!(
                metadata.is_dir() || metadata.is_file(),
                "unsupported check input"
            );
            #[cfg(unix)]
            if metadata.is_file() {
                use std::os::unix::fs::MetadataExt;
                ensure!(metadata.nlink() == 1, "linked check input");
            }
            hash.update([u8::from(metadata.is_file())]);
            hash.update((name.len() as u64).to_be_bytes());
            hash.update(name.as_bytes());
            let target = copy.map(|root| root.join(name));
            if let Some(target) = &target {
                if metadata.is_dir() {
                    fs::create_dir(target)?;
                } else {
                    io::copy(
                        &mut fs::File::open(&path)?,
                        &mut fs::File::create_new(target)?,
                    )?;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = if metadata.is_dir() { 0o755 } else { 0o444 };
                    fs::set_permissions(target, fs::Permissions::from_mode(mode))?;
                }
            }
            if metadata.is_dir() {
                pending.push(path);
                continue;
            }
            let bytes = target.as_ref().unwrap_or(&path);
            let mut digest = Sha256::new();
            if name == "run" {
                let script = fs::read_to_string(bytes)?;
                ensure!(
                    !script.trim().is_empty() && !script.contains('\0'),
                    "invalid check script"
                );
                digest.update(script.as_bytes());
                run = true;
            } else {
                io::copy(&mut fs::File::open(bytes)?, &mut digest)?;
            }
            hash.update(digest.finalize());
        }
    }
    ensure!(run, "missing check script");
    Ok(format!("{:x}", hash.finalize()))
}
