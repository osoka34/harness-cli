use super::*;
use tempfile::TempDir;

fn fixture() -> Result<(TempDir, PathBuf, String)> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("repo");
    fs::create_dir_all(repo.join("src"))?;
    fs::create_dir(dir.path().join("workers"))?;
    for (name, data) in [
        ("src/lib", "base"),
        ("src/remove", "old"),
        ("src/.env", "withheld"),
        ("control", "protected"),
    ] {
        fs::write(repo.join(name), data)?;
    }
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec!["commit", "-qm", "test: seed worktrees"],
    ] {
        ensure!(git_command(&repo).args(args).status()?.success());
    }
    let base = String::from_utf8(
        git_command(&repo)
            .args(["rev-parse", "HEAD"])
            .output()?
            .stdout,
    )?;
    Ok((dir, repo, base.trim().into()))
}

fn make_tar(path: &Path, entries: &[(&str, &str)]) -> Result<()> {
    let mut tar = tar::Builder::new(fs::File::create(path)?);
    for &(name, data) in entries {
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o644);
        h.set_size(data.len() as u64);
        h.set_cksum();
        tar.append_data(&mut h, name, data.as_bytes())?;
    }
    tar.finish()?;
    Ok(())
}

#[test]
fn export_and_import_keep_the_main_checkout_and_sibling_untouched() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    fs::write(repo.join("src/lib"), "user")?;
    let mut a = Tree::create(&repo, &root, "M", "A", 1, &base, &["src".into()])?;
    let mut b = Tree::create(&repo, &root, "M", "B", 1, &base, &["src".into()])?;
    let input = a.export(&base)?;
    assert!(!input.path().join(".git").exists());
    assert!(!input.path().join("src/.env").exists());
    assert_eq!(fs::read_to_string(input.path().join("src/lib"))?, "base");
    let tar = dir.path().join("out.tar");
    make_tar(
        &tar,
        &[
            ("./src/new", "added"),
            ("./src/lib", "updated"),
            ("./control", "protected"),
        ],
    )?;
    let revision = a.import(&tar)?;
    assert_ne!(base, revision);
    let output = a.export(&revision)?;
    assert_eq!(
        fs::read_to_string(output.path().join("src/lib"))?,
        "updated"
    );
    assert_eq!(fs::read_to_string(output.path().join("src/new"))?, "added");
    assert!(!output.path().join("src/remove").exists());
    assert!(b.export(&revision).is_err());
    assert_eq!(fs::read_to_string(a.path().join("src/lib"))?, "updated");
    assert_eq!(fs::read_to_string(a.path().join("src/.env"))?, "withheld");
    assert!(a.import(&tar).is_err());
    a.cleanup()?;
    assert_eq!(
        a.main
            .git(&["rev-parse", "refs/harness/candidates/M/A-1"])?,
        revision
    );
    assert!(Tree::create(&repo, &root, "M", "A", 1, &base, &["src".into()]).is_err());
    assert!(
        a.main
            .git(&["rev-parse", "--verify", "refs/heads/task/M/A-1"])
            .is_err()
    );
    assert!(!a.path().exists());
    assert!(!input.path().exists());
    assert_eq!(fs::read_to_string(b.path().join("src/lib"))?, "base");
    assert_eq!(fs::read_to_string(repo.join("src/lib"))?, "user");
    fs::write(b.path().join("unfinished"), "save me")?;
    assert!(b.cleanup().is_err());
    assert!(b.path().join("unfinished").exists());
    Ok(())
}

#[test]
fn rejects_bad_roots_duplicate_owners_and_untrusted_exports() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    let make =
        |root: &Path, id: &str| Tree::create(&repo, root, "M", id, 1, &base, &["src".into()]);
    assert!(make(&repo, "A").is_err());
    assert!(make(&root, "../A").is_err());
    let mut a = make(&root, "A")?;
    assert!(make(&root, "A").is_err());
    let tar = dir.path().join("out.tar");
    for entries in [
        vec![("src/lib", "updated")],
        vec![("control", "wrong")],
        vec![("control", "protected"), ("other", "bad")],
        vec![("control", "protected"), ("src-sibling/foo", "bad")],
        vec![("control", "protected"), ("src/.git/config", "bad")],
        vec![("control", "protected"), ("src/.env", "bad")],
        vec![("control", "protected"), ("src/lib", "X"), ("src/lib", "Y")],
    ] {
        make_tar(&tar, &entries)?;
        assert!(a.import(&tar).is_err(), "{entries:?}");
        assert_eq!(fs::read_to_string(a.path().join("src/lib"))?, "base");
    }
    for kind in [tar::EntryType::Symlink, tar::EntryType::Link] {
        let mut builder = tar::Builder::new(fs::File::create(&tar)?);
        let mut h = tar::Header::new_gnu();
        h.set_size(0);
        h.set_entry_type(kind);
        builder.append_link(&mut h, "src/link", "../../control")?;
        builder.finish()?;
        assert!(a.read_snapshot(&tar, dir.path()).is_err());
    }
    make_tar(&tar, &[("control", "protected")])?;
    let file = fs::OpenOptions::new().write(true).open(&tar)?;
    file.set_len(file.metadata()?.len() - 512)?;
    assert!(a.import(&tar).is_err());
    a.cleanup()?;
    Ok(())
}

#[test]
fn cleanup_rejects_replaced_worktrees() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    let mut a = Tree::create(&repo, &root, "M", "A", 1, &base, &["src".into()])?;
    let b = Tree::create(&repo, &root, "M", "B", 1, &base, &["src".into()])?;
    fs::copy(b.path().join(".git"), a.path().join(".git"))?;
    assert!(a.cleanup().is_err());
    assert!(a.path().exists());
    assert!(b.path().exists());
    Ok(())
}

#[test]
fn cleanup_preserves_work_when_the_candidate_ref_is_lost_or_replaced() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    let mut tree = Tree::create(&repo, &root, "M", "A", 1, &base, &["src".into()])?;
    let tar = dir.path().join("out.tar");
    make_tar(&tar, &[("src/lib", "changed"), ("control", "protected")])?;
    let sha = tree.import(&tar)?;
    let candidate = "refs/harness/candidates/M/A-1";
    let branch = "refs/heads/task/M/A-1";
    for args in [
        vec!["update-ref", "-d", candidate, &sha],
        vec!["update-ref", candidate, &base],
        vec!["symbolic-ref", candidate, branch],
    ] {
        tree.main.git(&args)?;
        assert!(tree.cleanup().is_err());
        assert_eq!(tree.main.git(&["rev-parse", branch])?, sha);
        assert_eq!(fs::read_to_string(tree.path().join("src/lib"))?, "changed");
    }
    tree.main
        .git(&["update-ref", "--no-deref", candidate, &sha])?;
    tree.cleanup()?;
    assert_eq!(tree.main.git(&["rev-parse", candidate])?, sha);
    Ok(())
}

#[test]
fn empty_snapshots_cannot_be_mistaken_for_authorized_deletions() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    let paths = ["src".into(), "control".into()];
    let mut tree = Tree::create(&repo, &root, "M", "A", 1, &base, &paths)?;
    let tar = dir.path().join("out.tar");
    make_tar(&tar, &[])?;
    assert!(tree.import(&tar).is_err());
    assert_eq!(tree.checkout.head()?, base);
    let empty = tree.main.write_tree(BTreeMap::new())?;
    let revision = tree
        .main
        .git(&["commit-tree", &empty, "-m", "test: empty tree"])?;
    let other = Tree::create(&repo, &root, "M", "B", 1, &revision, &paths)?;
    assert!(other.export(&revision).is_err());
    Ok(())
}

#[test]
fn retry_cleanup_after_branch_lock() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    let mut tree = Tree::create(&repo, &root, "M", "A", 1, &base, &["src".into()])?;
    let lock = repo.join(".git/refs/heads/task/M/A-1.lock");
    fs::write(&lock, "busy")?;
    assert!(tree.cleanup().is_err());
    assert!(!tree.path().exists());
    fs::remove_file(lock)?;
    tree.cleanup()?;
    assert!(!tree.home.exists());
    Ok(())
}

#[test]
fn retry_capture_after_ref_and_index_locks() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    let mut tree = Tree::create(&repo, &root, "M", "A", 1, &base, &["src".into()])?;
    let tar = dir.path().join("out.tar");
    make_tar(&tar, &[("src/lib", "changed"), ("control", "protected")])?;
    let lock = repo.join(".git/refs/heads/task/M/A-1.lock");
    fs::write(&lock, "busy")?;
    assert!(tree.import(&tar).is_err());
    fs::remove_file(lock)?;
    assert!(
        tree.main
            .git(&["rev-parse", "--verify", "refs/harness/candidates/M/A-1"])
            .is_err()
    );
    assert_eq!(tree.checkout.head()?, base);

    let index =
        PathBuf::from(tree.checkout.git(&["rev-parse", "--absolute-git-dir"])?).join("index.lock");
    fs::write(&index, "busy")?;
    assert!(tree.import(&tar).is_err());
    assert!(tree.checkout_pending);
    let published = tree
        .main
        .git(&["rev-parse", "--verify", "refs/harness/candidates/M/A-1"])?;
    assert_eq!(tree.checkout.head()?, published);
    assert_ne!(published, base);
    fs::remove_file(index)?;
    let sha = tree.import(&tar)?;
    assert_eq!(sha, published);
    assert_eq!(tree.checkout.head()?, sha);
    assert_eq!(fs::read_to_string(tree.path().join("src/lib"))?, "changed");
    tree.cleanup()?;
    Ok(())
}

#[test]
fn restricted_export_preserves_hidden_files_and_preview_is_read_only() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    let root = dir.path().join("workers");
    let mut tree = Tree::create(&repo, &root, "M", "A", 1, &base, &["src/lib".into()])?;
    tree.read_roots = Some(vec!["src/lib".into()]);
    let source = tree.export(&base)?;
    assert!(!source.path().join("control").exists());
    assert!(!source.path().join("src/remove").exists());
    let tar = dir.path().join("out.tar");
    make_tar(&tar, &[("src/lib", "current")])?;
    let preview = tree.preview(&tar)?;
    assert_eq!(
        fs::read_to_string(preview.path().join("src/lib"))?,
        "current"
    );
    assert_eq!(tree.checkout.head()?, base);
    tree.import(&tar)?;
    assert_eq!(
        fs::read_to_string(tree.path().join("control"))?,
        "protected"
    );
    tree.cleanup()
}

#[test]
fn configured_checkout_filters_are_blocked() -> Result<()> {
    let (dir, repo, base) = fixture()?;
    ensure!(
        git_command(&repo)
            .args(["config", "filter.demo.smudge", "cat"])
            .status()?
            .success()
    );
    assert!(
        Tree::create(
            &repo,
            &dir.path().join("workers"),
            "M",
            "A",
            1,
            &base,
            &["src".into()]
        )
        .is_err()
    );
    Ok(())
}
