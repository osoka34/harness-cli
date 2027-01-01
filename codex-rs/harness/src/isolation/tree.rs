use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;

use crate::archive::Archive;
use crate::archive::excluded;
use crate::archive::git_command;
use crate::archive::identifier;
use crate::archive::oid;
use crate::archive::relative;

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;

#[derive(PartialEq)]
enum Cleanup {
    Active,
    CheckoutRemoved,
    BranchRemoved,
}

/// The host keeps the Git administration files private. Only exports of
/// committed blobs are mounted into containers, always read-only.
pub(super) struct Tree {
    main: Archive,
    checkout: Archive,
    home: PathBuf,
    marker: Vec<u8>,
    key: String,
    base: String,
    paths: Vec<String>,
    pub(super) read_roots: Option<Vec<String>>,
    candidate: Option<String>,
    checkout_pending: bool,
    cleanup: Cleanup,
}

// Even with global configuration disabled, a tracked .gitattributes file
// could select a locally configured program during checkout or status.
fn check_filters(repo: &Archive) -> Result<()> {
    let keys = repo.git(&["config", "--includes", "--name-only", "--list"])?;
    ensure!(
        !keys
            .lines()
            .any(|key| key.starts_with("filter.") || key.starts_with("includeif.")),
        "unsupported local Git filters or conditional includes"
    );
    Ok(())
}

impl Tree {
    pub(super) fn create(
        repo: &Path,
        root: &Path,
        milestone: &str,
        task: &str,
        attempt: u64,
        base: &str,
        paths: &[String],
    ) -> Result<Self> {
        ensure!(
            identifier(milestone) && identifier(task) && oid(base),
            "invalid attempt"
        );
        ensure!(
            paths.iter().all(|p| relative(p) && !excluded(p)),
            "invalid scope"
        );
        let root = root.canonicalize()?;
        let main = Archive::new(repo.to_owned(), root.clone())?;
        ensure!(
            main.git(&["rev-parse", "--verify", &format!("{base}^{{commit}}")])? == base,
            "invalid base"
        );
        check_filters(&main)?;
        main.entries(base)?;
        let key = format!("{milestone}/{task}-{attempt}");
        ensure!(
            main.git(&[
                "for-each-ref",
                "--count=1",
                &format!("refs/harness/candidates/{key}")
            ])?
            .is_empty(),
            "attempt already published"
        );
        let home = tempfile::tempdir_in(&root)?;
        let path = home.path().join("checkout");
        main.git(&[
            "worktree",
            "add",
            "--quiet",
            "-b",
            &format!("task/{key}"),
            path.to_str().context("invalid worktree path")?,
            base,
        ])?;
        // Never implicitly remove a registered checkout, including on failure.
        let home = home.keep();
        let marker = fs::read(path.join(".git"))?;
        let checkout = Archive::new(path, root)?;
        let tree = Self {
            main,
            checkout,
            home,
            marker,
            key,
            base: base.into(),
            paths: paths.to_vec(),
            read_roots: None,
            candidate: None,
            checkout_pending: false,
            cleanup: Cleanup::Active,
        };
        tree.verify()?;
        Ok(tree)
    }

    pub(super) fn path(&self) -> &Path {
        self.checkout.repo()
    }

    fn verify_identity(&self) -> Result<()> {
        ensure!(self.cleanup == Cleanup::Active, "cleanup in progress");
        let marker = self.path().join(".git");
        ensure!(
            self.path().canonicalize()? == self.home.join("checkout")
                && marker.symlink_metadata()?.is_file()
                && fs::read(marker)? == self.marker
                && self.checkout.git(&["symbolic-ref", "HEAD"])?
                    == format!("refs/heads/task/{}", self.key)
                && self.checkout.head()? == *self.candidate.as_ref().unwrap_or(&self.base),
            "worktree ownership changed"
        );
        check_filters(&self.checkout)?;
        if let Some(sha) = self.candidate.as_ref() {
            // A symbolic alias of the task branch would break upon cleanup.
            let reference = format!("refs/harness/candidates/{}", self.key);
            let actual = self.main.git(&[
                "for-each-ref",
                "--format=%(refname) %(symref)%(objectname)",
                &reference,
            ])?;
            ensure!(
                actual == format!("{reference} {sha}"),
                "candidate ref changed"
            );
        }
        Ok(())
    }

    pub(super) fn verify(&self) -> Result<()> {
        self.verify_identity()?;
        ensure!(!self.checkout_pending, "candidate checkout pending");
        ensure!(
            self.checkout
                .git(&[
                    "status",
                    "--porcelain",
                    "--untracked-files=all",
                    "--ignored"
                ])?
                .is_empty(),
            "worktree contains unsaved changes"
        );
        Ok(())
    }

    fn visible(&self, name: &str) -> bool {
        !excluded(name)
            && self.read_roots.as_ref().is_none_or(|roots| {
                crate::policy::valid_path(name)
                    && roots.iter().any(|root| Path::new(name).starts_with(root))
            })
    }

    /// Build a disposable test input from frozen bytes. Never extract a tar
    /// onto the host or publish a candidate merely to run a check.
    pub(super) fn preview(&self, tar: &Path) -> Result<tempfile::TempDir> {
        self.verify()?;
        let scratch = tempfile::tempdir_in(&self.home)?;
        let files = self.read_snapshot(tar, scratch.path())?;
        ensure!(!files.is_empty(), "empty test input");
        let preview = tempfile::tempdir_in(&self.home)?;
        for (name, meta) in files {
            let path = preview.path().join(name);
            fs::create_dir_all(path.parent().context("missing parent")?)?;
            let (mode, hash) = meta.split_once(" blob ").context("invalid blob")?;
            fs::File::create_new(&path)?;
            fs::copy(scratch.path().join(hash), &path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if mode == "100755" { 0o555 } else { 0o444 };
                fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(preview.path(), fs::Permissions::from_mode(0o755))?;
        }
        Ok(preview)
    }

    pub(super) fn export(&self, revision: &str) -> Result<tempfile::TempDir> {
        self.verify()?;
        ensure!(
            revision == self.base || self.candidate.as_ref().is_some_and(|sha| sha == revision),
            "unknown revision"
        );
        let mut files = self.main.entries(revision)?;
        files.retain(|name, _| self.visible(name));
        ensure!(!files.is_empty(), "no source files to export");
        let dir = tempfile::tempdir_in(&self.home)?;
        for (name, meta) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().context("missing parent")?)?;
            let (kind, hash) = meta.split_once(" blob ").context("invalid blob")?;
            let file = fs::File::create_new(&path)?;
            ensure!(
                git_command(self.main.repo())
                    .args(["cat-file", "blob", hash])
                    .stdout(file)
                    .status()?
                    .success(),
                "blob export failed"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // The bind mount is read-only. Copies in the worker's tmpfs
                // must still be writable by the non-root owner.
                let mode = if kind == "100755" { 0o755 } else { 0o644 };
                fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755))?;
        }
        Ok(dir)
    }

    pub(super) fn import(&mut self, tar_path: &Path) -> Result<String> {
        if self.checkout_pending {
            return self.finish_checkout();
        }
        self.verify()?;
        ensure!(
            self.candidate.as_ref().is_none(),
            "candidate already imported"
        );
        let original = self.main.entries(&self.base)?;
        let scratch = tempfile::tempdir_in(&self.home)?;
        let mut files = self.read_snapshot(tar_path, scratch.path())?;
        // An empty volume export is indistinguishable from deleting every file.
        ensure!(!files.is_empty(), "workspace snapshot has no source files");
        // Files withheld from the worker are preserved, never treated as deletions.
        for (name, meta) in &original {
            if !self.visible(name) {
                files.insert(name.clone(), meta.clone());
            }
        }
        for name in original.keys().chain(files.keys()) {
            ensure!(
                original.get(name) == files.get(name)
                    || self.paths.iter().any(|p| Path::new(name).starts_with(p)),
                "worker changed a path outside the allowed scope"
            );
        }
        // Only validated changes may add objects to the shared repository.
        for (name, meta) in &files {
            if original.get(name) != Some(meta) {
                let (_, hash) = meta.split_once(" blob ").context("invalid blob")?;
                let file = scratch.path().join(hash);
                ensure!(
                    self.main.git(&[
                        "hash-object",
                        "-w",
                        "--no-filters",
                        "--",
                        file.to_str().context("invalid temporary path")?
                    ])? == hash,
                    "snapshot changed"
                );
            }
        }
        let tree = self.main.write_tree(files.clone())?;
        ensure!(self.main.entries(&tree)? == files, "conflicting paths");
        let sha = self.main.git(&[
            "commit-tree",
            &tree,
            "-p",
            &self.base,
            "-m",
            "feat(harness): capture isolated task changes",
        ])?;
        // A locked task branch must not publish the candidate alone.
        let mut transaction = tempfile::tempfile_in(&self.home)?;
        writeln!(
            transaction,
            "create refs/harness/candidates/{} {sha}",
            self.key
        )?;
        writeln!(
            transaction,
            "update refs/heads/task/{} {sha} {}",
            self.key, self.base
        )?;
        self.update_refs(transaction)?;
        self.candidate = Some(sha);
        self.checkout_pending = true;
        self.finish_checkout()
    }

    fn update_refs(&self, mut transaction: fs::File) -> Result<()> {
        transaction.rewind()?;
        ensure!(
            git_command(self.main.repo())
                .args(["update-ref", "--no-deref", "--stdin"])
                .stdin(transaction)
                .output()?
                .status
                .success(),
            "task ref transaction failed"
        );
        Ok(())
    }

    fn finish_checkout(&mut self) -> Result<String> {
        self.verify_identity()?;
        let sha = self
            .candidate
            .as_ref()
            .context("missing candidate")?
            .clone();
        self.checkout
            .git(&["read-tree", "-u", "-m", &self.base, &sha])?;
        self.checkout_pending = false;
        if let Err(error) = self.verify() {
            self.checkout_pending = true;
            return Err(error);
        }
        Ok(sha)
    }

    // Treat member names as data, never as host paths. Do not unpack a
    // worker-controlled archive into a Git checkout.
    fn read_snapshot(&self, tar_path: &Path, scratch: &Path) -> Result<BTreeMap<String, String>> {
        let mut input = fs::File::open(tar_path)?;
        ensure!(input.metadata()?.len() % 512 == 0, "truncated archive");
        input.seek(SeekFrom::End(-1024))?;
        let mut trailer = [0; 1024];
        input.read_exact(&mut trailer)?;
        ensure!(trailer == [0; 1024], "missing archive terminator");
        input.rewind()?;
        let mut files = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut archive = tar::Archive::new(input);
        archive.set_ignore_zeros(true);
        for entry in archive.entries()? {
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            let raw = String::from_utf8(entry.path_bytes().into_owned())?;
            if kind.is_dir() && matches!(raw.as_str(), "." | "./") {
                continue;
            }
            let name = raw.strip_prefix("./").unwrap_or(&raw);
            let name = if kind.is_dir() {
                name.strip_suffix('/').unwrap_or(name)
            } else {
                name
            };
            ensure!(
                relative(name) && !excluded(name) && names.insert(name.to_owned()),
                "invalid archive path"
            );
            if kind.is_dir() {
                continue;
            }
            ensure!(
                kind.is_file() && entry.link_name_bytes().is_none(),
                "unsupported archive member"
            );
            ensure!(self.visible(name), "outside approved read scope");
            let mode = if entry.header().mode()? & 0o111 != 0 {
                "100755"
            } else {
                "100644"
            };
            let mut tmp = tempfile::NamedTempFile::new_in(scratch)?;
            let size = entry.size();
            ensure!(
                std::io::copy(&mut entry, &mut tmp)? == size,
                "truncated file"
            );
            let hash = self.main.git(&[
                "hash-object",
                "--no-filters",
                "--",
                tmp.path().to_str().context("invalid temporary path")?,
            ])?;
            ensure!(oid(&hash), "invalid blob hash");
            tmp.persist(scratch.join(&hash))?;
            files.insert(name.into(), format!("{mode} blob {hash}"));
        }
        Ok(files)
    }

    pub(super) fn cleanup(&mut self) -> Result<()> {
        if self.cleanup == Cleanup::Active {
            self.verify()?;
            self.main.git(&[
                "worktree",
                "remove",
                self.path().to_str().context("invalid worktree path")?,
            ])?;
            self.cleanup = Cleanup::CheckoutRemoved;
        }
        ensure!(!self.path().try_exists()?, "checkout path reused");
        if self.cleanup == Cleanup::CheckoutRemoved {
            let mut transaction = tempfile::tempfile_in(&self.home)?;
            // Recheck the retained ref in the same transaction as branch deletion
            // in case the candidate disappeared during worktree removal.
            if let Some(sha) = self.candidate.as_ref() {
                writeln!(
                    transaction,
                    "verify refs/harness/candidates/{} {sha}",
                    self.key
                )?;
            }
            writeln!(
                transaction,
                "delete refs/heads/task/{} {}",
                self.key,
                self.candidate.as_ref().unwrap_or(&self.base)
            )?;
            self.update_refs(transaction)?;
            self.cleanup = Cleanup::BranchRemoved;
        }
        fs::remove_dir_all(&self.home)?;
        Ok(())
    }
}
