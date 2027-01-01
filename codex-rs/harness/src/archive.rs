//! Checkpoints for a controller-owned disposable repository and artifact store.
//! The caller serializes access and suspends the mock worker while capturing.
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;

#[derive(Clone, Debug)]
pub struct Archive {
    repo: PathBuf,
    artifacts: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bundle {
    pub commit: String,
    pub tree: String,
    pub base: String,
    pub reference: String,
    pub digest: String,
}

pub(crate) fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

pub(crate) fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(crate) fn relative(name: &str) -> bool {
    !name.contains(['\\', ':', '\0']) && name.split('/').all(|c| !matches!(c, "" | "." | ".."))
}

// Defense in depth for the test fixture's explicit write allowlist.
// The runner supplies only sanitized evidence.
pub(crate) fn excluded(name: &str) -> bool {
    name.split('/').any(|part| {
        let p = part.to_ascii_lowercase();
        matches!(
            p.as_str(),
            ".git"
                | ".hg"
                | ".svn"
                | ".cache"
                | "__pycache__"
                | ".venv"
                | "target"
                | "build"
                | "dist"
                | "node_modules"
                | ".aws"
                | ".ssh"
                | ".codex"
                | ".env"
                | ".npmrc"
                | "id_rsa"
                | "id_ed25519"
        ) || p.starts_with(".env.")
            || p.contains("secret")
            || p.contains("credential")
            || p.ends_with(".pem")
            || p.ends_with(".key")
    })
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn git_command(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .args([
            "--git-dir=.git",
            "--work-tree=.",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "user.name=Harness",
            "-c",
            "user.email=harness@example.invalid",
        ]);
    cmd
}

impl Archive {
    pub fn new(repo: PathBuf, artifacts: PathBuf) -> Result<Self> {
        let repo = repo.canonicalize()?;
        ensure!(repo.join(".git").exists(), "expected a Git worktree root");
        fs::create_dir_all(&artifacts)?;
        let artifacts = artifacts.canonicalize()?;
        ensure!(
            !artifacts.starts_with(&repo),
            "artifacts must live outside the worktree"
        );
        Ok(Self { repo, artifacts })
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    pub fn head(&self) -> Result<String> {
        self.git(&["rev-parse", "--verify", "HEAD^{commit}"])
    }

    fn command(&self) -> Command {
        git_command(&self.repo)
    }

    pub(crate) fn git(&self, args: &[&str]) -> Result<String> {
        let out = self.command().args(args).output()?;
        ensure!(out.status.success(), "git {} failed", args[0]);
        Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
    }

    pub(crate) fn entries(&self, tree: &str) -> Result<BTreeMap<String, String>> {
        let listing = self.git(&["ls-tree", "-rz", tree])?;
        let mut entries = BTreeMap::new();
        for entry in listing.split_terminator('\0') {
            let (meta, name) = entry.split_once('\t').context("invalid tree")?;
            ensure!(relative(name), "unsupported path");
            ensure!(
                meta.starts_with("100644 blob ") || meta.starts_with("100755 blob "),
                "unsupported file type"
            );
            entries.insert(name.into(), meta.into());
        }
        Ok(entries)
    }

    fn snapshot_tree(&self, base: &str, paths: &[String]) -> Result<String> {
        let mut files = self.entries(base)?;
        files.retain(|name, _| !excluded(name));
        // Enumerate independently of the caller's index, including staged additions.
        let dir = tempfile::tempdir()?;
        let out = self
            .command()
            .env("GIT_INDEX_FILE", dir.path().join("index"))
            .args(["ls-files", "-oz", "--exclude-standard"])
            .output()?;
        ensure!(out.status.success(), "could not enumerate files");
        // Retain tracked files even if an ignore rule now matches them.
        let mut names = files
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        names.extend(
            String::from_utf8(out.stdout)?
                .split_terminator('\0')
                .map(String::from),
        );
        for name in names {
            if excluded(&name) || !paths.iter().any(|p| Path::new(&name).starts_with(p)) {
                continue;
            }
            ensure!(relative(&name));
            let path = self.repo.join(&name);
            if !path.try_exists()? {
                files.remove(&name);
                continue;
            }
            ensure!(path.canonicalize()? == path, "symlink in snapshot path");
            let metadata = path.symlink_metadata()?;
            ensure!(metadata.is_file(), "unsupported snapshot file");
            #[cfg(unix)]
            let executable =
                std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o111 != 0;
            #[cfg(not(unix))]
            let executable = false;
            let mode = if executable { "100755" } else { "100644" };
            let hash = self.git(&["hash-object", "-w", "--no-filters", "--", &name])?;
            files.insert(name, format!("{mode} blob {hash}"));
        }
        self.write_tree(files)
    }

    pub(crate) fn write_tree(&self, files: BTreeMap<String, String>) -> Result<String> {
        let dir = tempfile::tempdir()?;
        let git = || {
            let mut cmd = self.command();
            cmd.env("GIT_INDEX_FILE", dir.path().join("index"));
            cmd
        };
        ensure!(git().args(["read-tree", "--empty"]).status()?.success());
        let mut child = git()
            .args(["update-index", "-z", "--index-info"])
            .stdin(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().context("missing index pipe")?;
        for (name, meta) in files {
            write!(input, "{meta}\t{name}\0")?;
        }
        drop(input);
        ensure!(child.wait()?.success(), "index update failed");
        let out = git().arg("write-tree").output()?;
        ensure!(out.status.success(), "tree write failed");
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    // A second database using the same profile must never mistake published
    // generations for its own orphans. Claim both stores before doing any work.
    pub(crate) fn bind(&self, milestone: &str, owner: &str) -> Result<()> {
        let dir = self.artifact_dir(milestone)?;
        let common = self
            .repo
            .join(self.git(&["rev-parse", "--git-common-dir"])?)
            .canonicalize()?;
        let git_owner = common.join(format!("harness-{milestone}.owner"));
        let evidence_owner = dir.join(".owner");
        let binding = digest(&serde_json::to_vec(&(owner, &common, &dir))?);
        for path in [&git_owner, &evidence_owner] {
            ensure!(!path.is_symlink(), "invalid storage binding");
            if path.try_exists()? {
                ensure!(
                    fs::read_to_string(path)? == binding,
                    "different recovery database"
                );
            }
        }
        if !git_owner.try_exists()? {
            let prefix = format!("refs/checkpoints/{milestone}/");
            ensure!(
                self.git(&["for-each-ref", "--count=1", &prefix])?
                    .is_empty(),
                "unclaimed checkpoint refs"
            );
        }
        fs::create_dir_all(&dir)?;
        if !evidence_owner.try_exists()? {
            ensure!(fs::read_dir(&dir)?.next().is_none(), "unclaimed evidence");
        }
        for path in [git_owner, evidence_owner] {
            if !path.try_exists()? {
                let mut file =
                    tempfile::NamedTempFile::new_in(path.parent().context("missing parent")?)?;
                file.write_all(binding.as_bytes())?;
                file.as_file().sync_all()?;
                file.persist_noclobber(&path)?;
            }
            // Another initializer could have won between the checks above.
            ensure!(
                !path.is_symlink() && fs::read_to_string(path)? == binding,
                "different recovery database"
            );
        }
        Ok(())
    }

    pub(crate) fn matches_workspace(&self, bundle: &Bundle, paths: &[String]) -> Result<bool> {
        Ok(self.snapshot_tree(&bundle.base, paths)? == bundle.tree)
    }

    pub fn capture(
        &self,
        milestone: &str,
        owner: &str,
        seq: i64,
        base: &str,
        paths: &[String],
        evidence: &[u8],
    ) -> Result<Bundle> {
        ensure!(
            identifier(milestone) && identifier(owner) && seq >= 0,
            "invalid checkpoint identity"
        );
        ensure!(
            oid(base) && paths.iter().all(|p| relative(p)),
            "invalid snapshot input"
        );
        let reference = format!("refs/checkpoints/{milestone}/{owner}/{seq}");
        let tree = self.snapshot_tree(base, paths)?;
        ensure!(
            tree == self.snapshot_tree(base, paths)?,
            "worktree changed during capture"
        );
        let digest = digest(evidence);
        let message = format!("checkpoint {reference} {digest}");
        let commit = self.git(&["commit-tree", &tree, "-p", base, "-m", &message])?;
        let bundle = Bundle {
            commit,
            tree,
            base: base.into(),
            reference,
            digest,
        };
        let artifact = self.artifact(&bundle)?;
        let dir = artifact.parent().context("invalid artifact path")?;
        fs::create_dir_all(dir)?;
        if !artifact.try_exists()? {
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(evidence)?;
            file.as_file().sync_all()?;
            file.persist_noclobber(&artifact)?;
        }
        self.git(&[
            "update-ref",
            "--no-deref",
            &bundle.reference,
            &bundle.commit,
            "",
        ])?;
        self.verify(&bundle)?;
        Ok(bundle)
    }

    pub fn artifact(&self, bundle: &Bundle) -> Result<PathBuf> {
        let name = bundle
            .reference
            .strip_prefix("refs/checkpoints/")
            .context("invalid checkpoint ref")?;
        let parts = name.split('/').collect::<Vec<_>>();
        ensure!(
            parts.len() == 3
                && identifier(parts[0])
                && identifier(parts[1])
                && parts[2].parse::<u64>().is_ok()
        );
        ensure!(bundle.digest.len() == 64 && oid(&bundle.digest));
        let path = self.artifact_dir(parts[0])?.join(&bundle.digest);
        ensure!(!path.is_symlink(), "invalid artifact link");
        Ok(path)
    }

    fn artifact_dir(&self, milestone: &str) -> Result<PathBuf> {
        ensure!(identifier(milestone));
        let dir = self.artifacts.join(milestone);
        ensure!(
            self.artifacts.canonicalize()? == self.artifacts && !dir.is_symlink(),
            "invalid artifact directory"
        );
        Ok(dir)
    }

    pub fn verify(&self, bundle: &Bundle) -> Result<()> {
        ensure!(
            digest(&fs::read(self.artifact(bundle)?)?) == bundle.digest,
            "damaged evidence"
        );
        ensure!(oid(&bundle.commit) && oid(&bundle.base) && oid(&bundle.tree));
        ensure!(
            self.git(&["rev-parse", "--verify", &bundle.reference])? == bundle.commit,
            "checkpoint ref changed"
        );
        let expected = format!(
            "{} {} checkpoint {} {}",
            bundle.tree, bundle.base, bundle.reference, bundle.digest
        );
        ensure!(
            self.git(&["show", "-s", "--format=%T %P %s", &bundle.commit])? == expected,
            "invalid checkpoint commit"
        );
        // A live commit can still reference a missing or damaged loose object,
        // including an unchanged file inherited from the base. Hash the raw
        // contents using Git's own object format before selecting this snapshot.
        for meta in self.entries(&bundle.tree)?.values() {
            let (_, hash) = meta.rsplit_once(' ').context("invalid blob")?;
            let mut reader = self
                .command()
                .args(["cat-file", "blob", hash])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let output = self
                .command()
                .args(["hash-object", "--stdin"])
                .stdin(reader.stdout.take().context("missing blob pipe")?)
                .output()?;
            ensure!(
                reader.wait()?.success()
                    && output.status.success()
                    && String::from_utf8(output.stdout)?.trim() == hash,
                "damaged snapshot blob"
            );
        }
        Ok(())
    }

    /// Reconstruct raw files without checkout hooks or smudge filters.
    pub fn restore(&self, bundle: &Bundle, dest: &Path) -> Result<()> {
        self.verify(bundle)?;
        fs::create_dir(dest)?;
        for (name, meta) in self.entries(&bundle.tree)? {
            ensure!(!excluded(&name));
            let path = dest.join(name);
            fs::create_dir_all(path.parent().context("missing parent")?)?;
            let (_, hash) = meta.rsplit_once(' ').context("invalid blob")?;
            let out = self.command().args(["cat-file", "blob", hash]).output()?;
            ensure!(out.status.success(), "missing blob");
            let mut file = fs::File::create_new(&path)?;
            file.write_all(&out.stdout)?;
            #[cfg(unix)]
            if meta.starts_with("100755") {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o755))?;
            }
        }
        Ok(())
    }

    /// Call with every published generation while holding the controller lock.
    /// Drop only owned refs with the observed old value. Git owns object pruning.
    pub(crate) fn cleanup(&self, milestone: &str, keep: &[Bundle]) -> Result<usize> {
        let dir = self.artifact_dir(milestone)?;
        let prefix = format!("refs/checkpoints/{milestone}/");
        let refs = self.git(&[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(subject)",
            &prefix,
        ])?;
        let mut removed = 0;
        for line in refs.lines() {
            let mut parts = line.splitn(3, ' ');
            let reference = parts.next().context("missing ref")?;
            let commit = parts.next().context("missing commit")?;
            let subject = parts.next().context("missing subject")?;
            if !keep.iter().any(|b| b.reference == reference)
                && subject.starts_with(&format!("checkpoint {reference} "))
            {
                self.git(&["update-ref", "--no-deref", "-d", reference, commit])?;
                removed += 1;
            }
        }
        if dir.is_dir() {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let hash = name.to_string_lossy();
                if hash.len() == 64
                    && oid(&hash)
                    && !keep.iter().any(|b| b.digest == hash)
                    && entry.file_type()?.is_file()
                {
                    fs::remove_file(entry.path())?;
                }
            }
        }
        Ok(removed)
    }
}
