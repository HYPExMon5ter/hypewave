use super::*;

fn offer() -> Result<Latest> {
    Ok(Latest::Available(Release {
        version: semver::Version::new(1, 8, 0),
        bytes: 1234,
        sha256: String::new(),
    }))
}

#[test]
fn existing_workspaces_default_to_prompt_and_keep_local_preferences() {
    let mut workspace: crate::storage::Workspace = serde_json::from_str("{}").unwrap();
    assert_eq!(workspace.updates.mode, Mode::Ask);
    workspace.updates.mode = Mode::Manual;
    let copy: crate::storage::Workspace =
        serde_json::from_slice(&serde_json::to_vec(&workspace).unwrap()).unwrap();
    assert_eq!(copy.updates.mode, Mode::Manual);
    assert!(serde_json::to_value(&workspace.profile)
        .unwrap()
        .get("updates")
        .is_none());
}

#[test]
fn daily_check_survives_restart_clock_rollback_and_network_failure() {
    let mut prefs = Preferences {
        checked_ms: 90_000,
        ..Default::default()
    };
    assert_eq!(prefs.wait(91_000), DAY - Duration::from_secs(1));
    assert_eq!(prefs.wait(80_000), Duration::ZERO);
    assert_eq!(prefs.wait(90_000_000), Duration::ZERO);
    let mut u = Updater::default();
    u.checked(Err("offline".to_owned()), &mut prefs);
    assert!(!u.show);
    assert_eq!(prefs.checked_ms, 90_000);
    assert!(u.due.unwrap().saturating_duration_since(Instant::now()) <= RETRY);
    u.checked(Ok(Latest::Current), &mut prefs);
    assert!(prefs.wait(agent::now()) > RETRY);
    u.checked(Ok(Latest::Unpublished), &mut prefs);
    assert!(matches!(u.phase, Phase::Unpublished));
}

#[test]
fn manual_mode_never_checks_in_background_or_announces() {
    let mut prefs = Preferences {
        mode: Mode::Manual,
        ..Default::default()
    };
    let mut u = Updater {
        due: Some(Instant::now()),
        ..Default::default()
    };
    assert!(!u.tick(&mut prefs));
    assert!(matches!(u.phase, Phase::Idle));
    u.checked(offer(), &mut prefs);
    assert!(!u.show);
    assert!(matches!(u.phase, Phase::Available(_)));
}

#[test]
fn default_prompts_skip_is_specific_and_never_hides_the_manual_offer() {
    let mut prefs = Preferences::default();
    let mut u = Updater::default();
    assert!(!u.checked(offer(), &mut prefs));
    assert!(u.show && matches!(u.phase, Phase::Available(_)));
    u.skip(&mut prefs);
    assert!(!u.show);
    assert_eq!(prefs.skipped.as_deref(), Some("1.8.0"));
    prefs.mode = Mode::Automatic;
    assert!(!u.checked(offer(), &mut prefs));
    assert!(!u.show && matches!(u.phase, Phase::Available(_)));
    prefs.skipped = Some("1.7.0".to_owned());
    assert!(u.checked(offer(), &mut prefs));
    assert!(u.show);
}

#[test]
fn cancel_ignores_late_checks_and_downloads() {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut u = Updater {
        phase: Phase::Checking(rx),
        ..Default::default()
    };
    u.cancel();
    assert!(tx.send(offer()).is_err());
    let (tx, rx) = mpsc::sync_channel(1);
    let progress = Arc::new(Progress::default());
    let Latest::Available(release) = offer().unwrap() else {
        panic!()
    };
    u.phase = Phase::Downloading {
        release,
        progress: progress.clone(),
        result: rx,
    };
    u.cancel();
    assert!(progress.cancel.load(Relaxed));
    assert!(tx.send(Err("late".into())).is_err());
    assert!(matches!(u.phase, Phase::Available(_)));
}

#[test]
fn error_receipt_delays_automatic_retries() {
    let mut u = Updater::default();
    u.start(&Preferences::default(), Some(false));
    assert!(matches!(u.phase, Phase::Failed(_)) && u.show);
    assert!(u.due.unwrap() > Instant::now());
    u.start(&Preferences::default(), Some(true));
    assert!(matches!(u.phase, Phase::Installed));
}
