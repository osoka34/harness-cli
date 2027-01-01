use super::*;
use tempfile::TempDir;

fn fixture() -> Result<(TempDir, Archive)> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("repo");
    fs::create_dir_all(repo.join("src"))?;
    let run = |args: &[&str]| -> Result<()> {
        ensure!(git_command(&repo).args(args).status()?.success());
        Ok(())
    };
    run(&["init", "-q"])?;
    fs::write(repo.join("src/file"), "base")?;
    fs::write(repo.join("src/remove"), "old")?;
    fs::write(repo.join("unrelated"), "original")?;
    fs::write(repo.join(".gitignore"), "*.ignored\n")?;
    run(&["add", "."])?;
    run(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "test: seed archive",
    ])?;
    let archive = Archive::new(repo, dir.path().join("artifacts"))?;
    Ok((dir, archive))
}

#[test]
fn restricted_snapshot_leaves_head_index_and_divergent_work_untouched() -> Result<()> {
    let (dir, archive) = fixture()?;
    let repo = archive.repo();
    let base = archive.head()?;
    fs::write(repo.join("unrelated"), "user staged")?;
    ensure!(
        git_command(repo)
            .args(["add", "unrelated"])
            .status()?
            .success()
    );
    let index = fs::read(repo.join(".git/index"))?;
    fs::write(repo.join("src/file"), "changed")?;
    fs::remove_file(repo.join("src/remove"))?;
    fs::write(repo.join("src/a [x]"), "added")?;
    for path in [
        "src/target/app",
        "src/.env.local",
        "src/key.pem",
        "src/.cache/x",
        "src/.git/config",
        "src/a.ignored",
    ] {
        let path = repo.join(path);
        fs::create_dir_all(path.parent().context("parent")?)?;
        fs::write(path, "secret")?;
    }
    let bundle = archive.capture("M-01", "A", 1, &base, &["src".into()], b"evidence")?;
    fs::write(repo.join("src/file"), "user change")?;
    let dest = dir.path().join("restored");
    archive.restore(&bundle, &dest)?;
    assert_eq!(fs::read_to_string(dest.join("src/file"))?, "changed");
    assert_eq!(fs::read_to_string(dest.join("src/a [x]"))?, "added");
    assert_eq!(fs::read_dir(dest.join("src"))?.count(), 2);
    assert_eq!(fs::read_to_string(dest.join("unrelated"))?, "original");
    assert!(archive.restore(&bundle, repo).is_err());
    assert_eq!(fs::read_to_string(repo.join("src/file"))?, "user change");
    assert_eq!(archive.head()?, base);
    assert_eq!(fs::read(repo.join(".git/index"))?, index);
    Ok(())
}

#[test]
fn damaged_evidence_and_unpublished_generations() -> Result<()> {
    let (_dir, a) = fixture()?;
    let base = a.head()?;
    let published = a.capture("M", "main", 1, &base, &[], b"one")?;
    assert!(a.capture("M", "main", 1, &base, &[], b"replace").is_err());
    let orphan = a.capture("M", "main", 2, &base, &[], b"two")?;
    let other = a.capture("N", "main", 2, &base, &[], b"two")?;
    a.cleanup("M", std::slice::from_ref(&published))?;
    a.verify(&published)?;
    a.verify(&other)?;
    assert!(a.verify(&orphan).is_err());
    assert!(!a.artifact(&orphan)?.exists());
    fs::write(a.artifact(&published)?, b"corrupt")?;
    assert!(a.verify(&published).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_path_escape_and_symlink() -> Result<()> {
    let (dir, a) = fixture()?;
    let base = a.head()?;
    std::os::unix::fs::symlink(dir.path(), a.repo().join("src/link"))?;
    for path in ["../bad", "/tmp", "src/link"] {
        assert!(a.capture("M", "A", 1, &base, &[path.into()], b"").is_err());
    }
    Ok(())
}

#[test]
fn rejects_missing_unchanged_blob_before_restoring() -> Result<()> {
    let (dir, a) = fixture()?;
    let bundle = a.capture("M", "main", 1, &a.head()?, &[], b"evidence")?;
    let oid = a.git(&["rev-parse", "HEAD:unrelated"])?;
    fs::remove_file(
        a.repo()
            .join(".git/objects")
            .join(&oid[..2])
            .join(&oid[2..]),
    )?;
    assert!(a.verify(&bundle).is_err());
    let dest = dir.path().join("restore");
    assert!(a.restore(&bundle, &dest).is_err());
    assert!(!dest.exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_artifact_directory_link_for_capture_and_cleanup() -> Result<()> {
    let (dir, a) = fixture()?;
    let outside = dir.path().join("outside");
    fs::create_dir(&outside)?;
    let sentinel = outside.join("0".repeat(64));
    fs::write(&sentinel, b"user file")?;
    std::os::unix::fs::symlink(&outside, a.artifacts.join("M"))?;
    assert!(a.cleanup("M", &[]).is_err());
    assert!(sentinel.exists());
    assert!(a.capture("M", "main", 1, &a.head()?, &[], b"test").is_err());
    assert_eq!(fs::read_dir(outside)?.count(), 1);
    Ok(())
}

#[test]
fn concurrent_store_claims_have_exactly_one_owner() -> Result<()> {
    let (_dir, archive) = fixture()?;
    let barrier = std::sync::Barrier::new(2);
    let claims = std::thread::scope(|scope| {
        ["one", "two"]
            .map(|owner| {
                let archive = &archive;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    archive.bind("M", owner).is_ok()
                })
            })
            .map(|thread| thread.join().unwrap())
    });
    assert_ne!(claims[0], claims[1]);
    Ok(())
}
