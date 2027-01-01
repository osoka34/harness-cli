use super::*;
use crate::Role::{Implementer, Main, Reviewer};

fn access(action: Action, role: Role) -> Request {
    let request = Request::new("A", role, action);
    match action {
        Action::Read | Action::Write => request.path("src/file"),
        Action::Network => request.host("example.org"),
        _ => request,
    }
}

fn grant(policy: &mut Policy, action: Action) {
    policy.grants.actions.insert(action);
    policy
        .tasks
        .get_mut("A")
        .unwrap()
        .grants
        .actions
        .insert(action);
}

#[test]
fn role_matrix_and_disabled_channels_are_hard_limits() {
    use Action::*;
    let mut policy = fixture(dummy_pin());
    let matrix = [
        (Read, [true, true, true]),
        (Write, [false, true, false]),
        (Plan, [true, false, false]),
        (ProposePlan, [false, true, true]),
        (RunTests, [true, true, true]),
        (ReadTests, [true, true, true]),
        (ApproveTests, [true, false, false]),
        (ProposeTests, [false, false, true]),
        (Arbitrate, [true, false, false]),
        (Respond, [false, true, false]),
        (Review, [false, false, true]),
        (Manage, [true, false, false]),
        (LocalIntegration, [true, false, false]),
        (Network, [true, true, true]),
        (ProtectedMerge, [true, false, false]),
        (Deploy, [true, false, false]),
        (Push, [true, false, false]),
        (Secrets, [true, false, false]),
        (Production, [true, false, false]),
    ];
    for (action, _) in matrix {
        grant(&mut policy, action);
    }
    policy.grants.hosts.insert("example.org".into());
    policy
        .tasks
        .get_mut("A")
        .unwrap()
        .grants
        .hosts
        .insert("example.org".into());
    let outer = Restrictions::for_policy(&policy);
    let decide = |action, role| policy.decide(&outer, &Usage::default(), 10, &access(action, role));
    for (action, expected) in matrix {
        for (role, allowed) in [Main, Implementer, Reviewer].into_iter().zip(expected) {
            assert_eq!(
                decide(action, role),
                if allowed {
                    Decision::Allow
                } else {
                    Decision::Deny(Reason::Forbidden)
                },
                "{role:?} {action:?}"
            );
        }
    }
    for action in [
        Terminal, Patch, Hook, Mcp, Plugin, Browser, External, Unknown,
    ] {
        assert!(matches!(decide(action, Main), Decision::Deny(_)));
        let mut bad = policy.clone();
        grant(&mut bad, action);
        assert!(bad.validate().is_err());
    }
    assert_eq!(
        serde_json::from_str::<Action>(r#""unrecognized""#).unwrap(),
        Unknown
    );
}

#[test]
fn hard_denials_and_current_scope_precede_approval() -> Result<()> {
    let policy = fixture(dummy_pin());
    let usage = Usage::default();
    let mut ext = policy.clone();
    ext.tasks.get_mut("A").unwrap().read.push("docs".into());
    for action in [Action::Push, Action::Network] {
        grant(&mut ext, action);
    }
    ext.grants.hosts.insert("example.org".into());
    ext.tasks
        .get_mut("A")
        .unwrap()
        .grants
        .hosts
        .insert("example.org".into());
    let outer = Restrictions::for_policy(&ext);
    let decide = |request: &Request| policy.decide(&outer, &usage, 1, request);
    assert_eq!(
        decide(&access(Action::LocalIntegration, Main)),
        Decision::Allow
    );
    for action in [Action::Push, Action::Network] {
        assert!(matches!(
            decide(&access(action, Main)),
            Decision::RequireApproval(_)
        ));
    }
    assert!(matches!(
        decide(&access(Action::Deploy, Main)),
        Decision::Deny(_)
    ));
    assert!(matches!(
        decide(&access(Action::Network, Main).host("example.org.attacker")),
        Decision::Deny(_)
    ));
    assert!(matches!(
        decide(&access(Action::Read, Reviewer).path("docs/schema")),
        Decision::RequireApproval(_)
    ));
    assert!(matches!(
        decide(&access(Action::Write, Implementer).path("docs/schema")),
        Decision::Deny(_)
    ));
    for path in [
        "srcx/file",
        "src/../file",
        "src//file",
        "src/.env",
        "src/.GiT/config",
        "src/./file",
        "src/a\\b",
        "/src/file",
        "src/%2e%2e/x",
        "/checks/test",
    ] {
        assert!(
            matches!(
                decide(&access(Action::Write, Implementer).path(path)),
                Decision::Deny(_)
            ),
            "{path}"
        );
    }
    assert!(matches!(
        decide(&Request::new("A", Reviewer, Action::Read)),
        Decision::Deny(_)
    ));
    assert!(matches!(
        decide(&Request::new("B", Implementer, Action::Read).path("src/file")),
        Decision::Deny(_)
    ));
    for n in 0..5 {
        let mut outer = outer.clone();
        let mut p = policy.clone();
        let layer = match n {
            0 => &mut outer.host.grants,
            1 => &mut outer.organization.grants,
            2 => &mut outer.project.grants,
            3 => &mut p.grants,
            _ => &mut p.tasks.get_mut("A").unwrap().grants,
        };
        layer.deny.insert(Action::Push);
        assert!(matches!(
            p.decide(&outer, &usage, 1, &access(Action::Push, Main)),
            Decision::Deny(_)
        ));
    }
    let mut narrowed = outer.clone();
    narrowed.project.read = vec!["src/only".into()];
    assert!(policy.validate_task_scope(&narrowed, "A").is_err());
    assert!(matches!(
        policy.decide(&narrowed, &usage, 1, &access(Action::RunTests, Implementer)),
        Decision::Deny(_)
    ));
    assert!(matches!(
        policy.decide(&narrowed, &usage, 1, &access(Action::Write, Implementer)),
        Decision::Deny(_)
    ));
    Ok(())
}

#[test]
fn strictest_bounds_include_usage_from_other_tasks() -> Result<()> {
    let mut p = fixture(dummy_pin());
    p.tasks.insert("B".into(), p.tasks["A"].clone());
    let mut outer = Restrictions::for_policy(&p);
    p.tasks.get_mut("A").unwrap().grants.limits.tokens = 10;
    outer.project.grants.limits.cpu_cores = 1;
    outer.organization.grants.limits.memory_mib = 256;
    outer.host.grants.limits.pids_limit = 16;
    outer.project.expires_at = 25;
    let limits = p.limits(&outer, "A")?;
    assert_eq!(
        (
            limits.cpu_cores,
            limits.memory_mib,
            limits.pids_limit,
            limits.tokens
        ),
        (1, 256, 16, 10)
    );
    let mut usage = Usage::default();
    let mut a = access(Action::Read, Implementer);
    a.tokens = 10;
    assert_eq!(p.decide(&outer, &usage, 24, &a), Decision::Allow);
    assert_eq!(
        p.decide(&outer, &usage, 25, &a),
        Decision::Deny(Reason::Expired)
    );
    usage.charge(&a)?;
    assert_eq!(
        p.decide(&outer, &usage, 1, &a),
        Decision::RequireApproval(Reason::Budget)
    );
    let b = Request {
        task: "B".into(),
        tokens: 990,
        ..a.clone()
    };
    assert_eq!(p.decide(&outer, &usage, 1, &b), Decision::Allow);
    usage.charge(&b)?;
    assert_eq!(
        p.decide(&outer, &usage, 1, &a),
        Decision::Deny(Reason::Budget)
    );
    let saved = usage.clone();
    assert!(
        usage
            .charge(&Request {
                tokens: u64::MAX,
                ..a
            })
            .is_err()
    );
    assert_eq!(usage, saved);
    Ok(())
}

#[test]
fn explicit_delta_is_bounded_and_preserves_contract() -> Result<()> {
    let p = fixture(dummy_pin());
    let mut next = p.clone();
    next.version += 1;
    let outer = Restrictions::for_policy(&p);
    assert!(p.extension(&next, &outer, 1).is_err());
    next.expires_at += 1;
    assert!(p.extension(&next, &outer, 1).is_err());
    next.grants.limits.tokens += 1;
    let task = next.tasks.get_mut("A").unwrap();
    task.read.push("docs".into());
    task.pin.checks_digest = "f".repeat(64);
    grant(&mut next, Action::Push);
    let outer = Restrictions::for_policy(&next);
    let delta = p.extension(&next, &outer, 1)?;
    assert_eq!(delta.tasks, ["A"]);
    assert_eq!(delta.expires_at, next.expires_at);
    let changes = delta.changes.join(" ");
    for field in ["docs", "checks_digest", "tokens", "expires_at", "push"] {
        assert!(changes.contains(field), "{changes}");
    }
    assert!(p.extension(&next, &outer, p.expires_at).is_err());
    for mutate in [
        |p: &mut Policy| p.version += 1,
        |p: &mut Policy| p.scope.push('!'),
        |p: &mut Policy| p.tasks.get_mut("A").unwrap().pin.base = "d".repeat(40),
        |p: &mut Policy| {
            p.tasks.get_mut("A").unwrap().pin.image = format!("sha256:{}", "d".repeat(64))
        },
        |p: &mut Policy| p.tasks.get_mut("A").unwrap().write.push("other".into()),
    ] {
        let mut changed = next.clone();
        mutate(&mut changed);
        assert!(p.extension(&changed, &outer, 1).is_err());
    }
    Ok(())
}

#[test]
fn extension_can_adopt_tighter_outer_limit() -> Result<()> {
    let p = fixture(dummy_pin());
    let mut next = p.clone();
    next.version += 1;
    next.grants.limits.tokens += 1;
    next.grants.limits.memory_mib = 256;
    next.tasks.get_mut("A").unwrap().grants.limits.memory_mib = 256;
    let outer = Restrictions::for_policy(&next);
    let delta = p.extension(&next, &outer, 1)?;
    assert!(
        delta
            .changes
            .iter()
            .any(|change| change.contains("512 -> 256"))
    );
    Ok(())
}

#[test]
fn extension_uses_remaining_time_and_effective_actions() -> Result<()> {
    let mut p = fixture(dummy_pin());
    grant(&mut p, Action::Network);
    p.grants.hosts.insert("example.org".into());
    let mut next = fixture(dummy_pin());
    next.expires_at = 500;
    next.version += 1;
    next.grants.limits.tokens += 1;
    let outer = Restrictions::for_policy(&next);
    let delta = p.extension(&next, &outer, 1)?;
    let changes = delta.changes.join(" ");
    for change in ["remove host example.org", "remove action", "1000 -> 500"] {
        assert!(changes.contains(change));
    }
    assert!(p.extension(&next, &outer, 500).is_err());
    Ok(())
}
