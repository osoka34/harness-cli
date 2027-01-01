use super::*;
use crate::archive::git_command;

fn fixture() -> Result<(TempDir, Archive, BTreeMap<Kind, String>)> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("repo");
    for name in [
        "pkg/Cargo.toml",
        "pkg-extra/pyproject.toml",
        "docs/readme",
        "pkg/build/pyproject.toml",
    ] {
        let path = repo.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, "fixture")?;
    }
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec!["commit", "-qm", "test: seed environment selection fixture"],
    ] {
        ensure!(git_command(&repo).args(args).status()?.success());
    }
    let checks = dir.path().join("checks");
    fs::create_dir_all(checks.join("deps"))?;
    fs::write(checks.join("run"), "echo ok")?;
    fs::write(checks.join("deps/lib"), [0, 1, 2])?;
    let archive = Archive::new(repo, dir.path().join("scratch"))?;
    let images = [(Kind::Base, "1"), (Kind::Rust, "2"), (Kind::Python, "3")]
        .map(|(kind, byte)| (kind, format!("sha256:{}", byte.repeat(64))))
        .into();
    Ok((dir, archive, images))
}

#[test]
fn malformed_pins_are_rejected_after_deserialization() -> Result<()> {
    let pin = Pin::fixture();
    pin.validate()?;
    for (field, value) in [
        ("base", "main"),
        ("image", "rust:latest"),
        ("image", &"f".repeat(64)),
        ("checks_digest", &"a".repeat(40)),
    ] {
        let mut encoded = serde_json::to_value(&pin)?;
        encoded[field] = value.into();
        assert!(serde_json::from_value::<Pin>(encoded)?.validate().is_err());
    }
    Ok(())
}

#[test]
fn detects_only_committed_manifests_in_scope_and_uses_trusted_overrides() -> Result<()> {
    let (dir, archive, images) = fixture()?;
    let checks = dir.path().join("checks");
    let base = archive.head()?;
    fs::write(archive.repo().join("pkg/pyproject.toml"), "untracked")?;
    fs::remove_file(archive.repo().join("pkg/Cargo.toml"))?;
    let select =
        |roots: &[String], kind| Pin::select(&archive, &base, roots, kind, &images, &checks);
    for (root, kind) in [
        ("pkg", Kind::Rust),
        ("pkg-extra", Kind::Python),
        ("docs", Kind::Base),
    ] {
        let pin = select(&[root.into()], None)?;
        assert_eq!(pin.kind, kind);
        assert_eq!(pin.image, images[&kind]);
        assert_eq!(pin.base, base);
    }
    let mixed = ["pkg".into(), "pkg-extra".into()];
    assert!(select(&mixed, None).is_err());
    assert_eq!(select(&mixed, Some(Kind::Python))?.kind, Kind::Python);
    assert_eq!(select(&["pkg".into()], Some(Kind::Base))?.kind, Kind::Base);
    assert!(select(&["../pkg".into()], None).is_err());
    assert!(select(&[], Some(Kind::Rust)).is_err());
    assert!(Pin::select(&archive, "HEAD", &mixed, Some(Kind::Base), &images, &checks).is_err());
    let local = archive.repo().join("checks");
    fs::create_dir(&local)?;
    fs::write(local.join("run"), "echo project")?;
    assert!(Pin::select(&archive, &base, &mixed, Some(Kind::Base), &images, &local).is_err());
    let mut invalid = images;
    invalid.remove(&Kind::Rust);
    assert!(Pin::select(&archive, &base, &["pkg".into()], None, &invalid, &checks).is_err());
    invalid.insert(Kind::Rust, "rust:latest".into());
    assert!(Pin::select(&archive, &base, &mixed, Some(Kind::Rust), &invalid, &checks).is_err());
    Ok(())
}

#[test]
fn snapshot_binds_names_and_bytes_without_sharing_mutable_files() -> Result<()> {
    let (dir, archive, images) = fixture()?;
    let checks = dir.path().join("checks");
    let scratch = dir.path().join("scratch");
    let pin = Pin::select(
        &archive,
        &archive.head()?,
        &["pkg".into()],
        None,
        &images,
        &checks,
    )?;
    let snapshot = pin.snapshot(&checks, &scratch)?;
    assert!(pin.snapshot(&checks, &checks).is_err());
    fs::write(checks.join("deps/lib"), [0, 1, 3])?;
    assert_eq!(fs::read(snapshot.path().join("deps/lib"))?, [0, 1, 2]);
    assert!(pin.snapshot(&checks, &scratch).is_err());
    fs::write(checks.join("deps/lib"), [0, 1, 2])?;
    fs::rename(checks.join("deps/lib"), checks.join("deps/renamed"))?;
    assert!(pin.snapshot(&checks, &scratch).is_err());
    fs::rename(checks.join("deps/renamed"), checks.join("deps/lib"))?;
    fs::remove_file(checks.join("run"))?;
    assert!(pin.snapshot(&checks, &scratch).is_err());
    fs::write(checks.join("run"), "echo ok")?;
    let again = pin.snapshot(&checks, &scratch)?;
    assert_ne!(again.path(), snapshot.path());
    assert_eq!(fs::read_to_string(again.path().join("run"))?, "echo ok");
    Ok(())
}

#[test]
fn rejects_missing_or_unsafe_suites() -> Result<()> {
    let (dir, archive, images) = fixture()?;
    let checks = dir.path().join("checks");
    let select = || {
        Pin::select(
            &archive,
            &archive.head()?,
            &["pkg".into()],
            None,
            &images,
            &checks,
        )
    };
    for script in ["", "echo ok\0", "   "] {
        fs::write(checks.join("run"), script)?;
        assert!(select().is_err());
    }
    fs::write(checks.join("run"), "echo ok")?;
    fs::write(checks.join(".env"), "private")?;
    assert!(select().is_err());
    fs::remove_file(checks.join(".env"))?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(archive.repo(), checks.join("link"))?;
        assert!(select().is_err());
        fs::remove_file(checks.join("link"))?;
        fs::hard_link(checks.join("run"), checks.join("link"))?;
        assert!(select().is_err());
    }
    Ok(())
}
