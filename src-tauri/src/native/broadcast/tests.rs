use super::*;
use hypewave::{
    audio::Inventory,
    dsp::{self, SILENCE},
};

fn cables(count: usize) -> Inventory {
    let mut inv = Inventory::default();
    for n in 1..=count {
        inv.outputs.push(device(
            &format!("wasapi:out-{n}"),
            &format!("Speakers (HYPEWave Cable {n})"),
        ));
        inv.inputs.push(device(
            &format!("wasapi:in-{n}"),
            &format!("Microphone (HYPEWave Cable {n})"),
        ));
    }
    inv
}

fn sample() -> (Profile, Inventory) {
    let mut p = Profile::new(Layout::Stream);
    let mut inv = cables(2);
    let mic = device("wasapi:desk-mic", "Desk Mic");
    let game = device("app:2", "Game");
    let music = device("app:3", "Music");
    inv.inputs.push(mic.clone());
    inv.apps = vec![game.clone(), music.clone()];
    p.channels[0].bus.devices.push(mic);
    p.channels[1].bus.devices.push(game);
    p.channels[3].bus.devices.push(music);
    inv.outputs.push(device("wasapi:headphones", "Headphones"));
    p.monitor = inv.outputs.last().cloned();
    p.validate().unwrap();
    (p, inv)
}

fn serialized(p: &Profile) -> serde_json::Value {
    serde_json::to_value(p).unwrap()
}

#[test]
fn every_offered_workflow_has_valid_audio_and_repeatable_instructions() {
    let (p, inv) = sample();
    let old = serialized(&p);
    let mut workflows = 0;
    for host in Host::ALL {
        for goal in Goal::ALL {
            for method in Method::ALL {
                let Some(plan) = Plan::new(host, goal, method, &p, &inv) else {
                    continue;
                };
                workflows += 1;
                assert!(host.supports(goal));
                let details = format!("{host:?} {goal:?} {method:?}");
                let draft = plan
                    .build(&p, &inv)
                    .unwrap_or_else(|err| panic!("{details}: {err}"));
                assert_eq!(serialized(&p), old, "{details}");
                let next = draft.profile;
                next.validate().unwrap();
                assert_eq!(p.monitor, next.monitor);
                assert_eq!(p.listen, next.listen);
                assert_eq!(serialized(&next)["mixes"][0], old["mixes"][0]);
                for (row, old) in next.channels.iter().zip(&p.channels) {
                    assert_eq!(row.sends[0], old.sends[0]);
                }
                let doc = serde_json::to_string(&draft.saved).unwrap();
                assert!(!doc.contains("headphones") && !doc.contains("app:"));
                let saved: Saved = serde_json::from_str(&doc).unwrap();
                let restored = saved
                    .restore(&next, &inv)
                    .expect("a just-applied configuration must resume");
                let again = restored.build(&next, &inv).unwrap();
                assert!(again.changes.is_empty(), "{details}: {:?}", again.changes);
                assert_eq!(serialized(&again.profile), serialized(&next));
                let feeds = restored.feeds(&next);
                let checklist = restored.checklist(&next);
                assert!(
                    checklist.contains(host.name()) && checklist.contains(plan.test_notes()),
                    "{details}"
                );
                assert_eq!(feeds.len(), if goal.split() { 2 } else { 1 }, "{details}");
                assert_eq!(
                    feeds.iter().filter(|f| f.device.is_some()).count(),
                    restored.choices.len()
                );
                assert!((2..=30).contains(&restored.steps().len()), "{details}");
                for step in restored.steps() {
                    assert!(
                        !step.title.is_empty()
                            && !step.text.is_empty()
                            && checklist.contains(&step.text)
                    );
                }
                for feed in &feeds {
                    assert!(
                        checklist.contains(&feed.destination) && checklist.contains(&feed.source)
                    );
                    if let Some(d) = &feed.device {
                        assert!(checklist.contains(&d.name));
                    }
                    assert_eq!(
                        feed.tracks != 0,
                        matches!(host, Host::Obs | Host::Streamlabs)
                    );
                }
                assert_eq!(
                    restored.obs_targets(&next).len(),
                    if host == Host::Obs {
                        plan.choices.len()
                    } else {
                        0
                    }
                );
                if method == Method::Direct {
                    assert!(draft.changes.is_empty());
                    assert_eq!(serialized(&next), old);
                }
                if method == Method::Two {
                    assert_ne!(feeds[0].device, feeds[1].device);
                    assert_ne!(feeds[0].source, feeds[1].source);
                }
            }
        }
    }
    assert_eq!(workflows, 65);
}

#[test]
fn recommendations_use_available_slots_and_cables() {
    let (p, inv) = sample();
    for host in [Host::Obs, Host::Streamlabs, Host::Meld] {
        assert_eq!(
            Plan::recommended(host, Goal::Replay, &p, &inv).method,
            Method::Two
        );
        assert_eq!(
            Plan::recommended(host, Goal::Replay, &p, &cables(1)).method,
            Method::One
        );
        assert_eq!(
            Plan::recommended(host, Goal::Edit, &Profile::default(), &inv).method,
            Method::One
        );
        let empty = Plan::recommended(host, Goal::Replay, &p, &cables(0));
        assert!(empty.build(&p, &cables(0)).is_err());
        assert!(
            Plan::new(host, Goal::Replay, Method::Direct, &p, &cables(0))
                .unwrap()
                .build(&p, &cables(0))
                .is_ok()
        );
    }
    assert!(!Host::Xsplit.supports(Goal::Replay));
    assert!(!Host::Prism.supports(Goal::Different));
    assert!(!Host::Meld.supports(Goal::Different));
    assert!(!Host::Vmix.supports(Goal::Edit));
    assert!(!Method::One.valid(Host::Obs, Goal::Different));
    assert_eq!(
        Plan::recommended(Host::Xsplit, Goal::Edit, &p, &inv).method,
        Method::Direct
    );
    assert!(Plan::new(
        Host::Meld,
        Goal::Replay,
        Method::Two,
        &Profile::default(),
        &inv
    )
    .unwrap()
    .validate(&Profile::default(), &inv)
    .unwrap_err()
    .contains("five"));
}

#[test]
fn existing_levels_effects_and_listening_are_untouched_and_edits_follow_rows() {
    let (mut p, inv) = sample();
    p.channels[0].effects.high_pass = true;
    p.channels[1].sends[1] = Some(level(0.234));
    p.channels[3].sends[1].as_mut().unwrap().mute = true;
    p.channels[3].sends[2] = Some(level(0.5));
    p.device_levels
        .insert("wasapi:headphones".into(), level(0.7));
    let mut plan = Plan::recommended(Host::Obs, Goal::Replay, &p, &inv);
    plan.choices[1]
        .edits
        .insert(p.channels[2].uid.clone(), false);
    p.channels.swap(1, 2);
    let Proposal {
        profile: next,
        changes,
        ..
    } = plan.build(&p, &inv).unwrap();
    assert!(changes.iter().any(|s| s.contains("Disconnect Music")));
    assert!(changes.iter().any(|s| s.contains("Disconnect Voice chat")));
    assert!(next.channels[0].effects.high_pass);
    assert!(next.channels[1].sends[2].is_none());
    assert!(next.channels[2].sends[2].is_some());
    assert_eq!(next.channels[2].sends[1], Some(level(0.234)));
    assert!(next.channels[3].sends[1].unwrap().mute);
    assert_eq!(next.channels[3].sends[2], None);
    assert_eq!(next.device_levels, p.device_levels);
    assert_eq!(next.monitor, p.monitor);
}

#[test]
fn reuses_attached_cables_before_spares_and_checks_changes() {
    let (mut p, inv) = sample();
    p.mixes[2].devices.push(inv.outputs[0].clone());
    let plan = Plan::recommended(Host::Obs, Goal::Replay, &p, &inv);
    assert_eq!(plan.choices[0].pair.as_ref().unwrap().input, inv.inputs[1]);
    assert_eq!(plan.choices[1].pair.as_ref().unwrap().input, inv.inputs[0]);
    let proposed = plan.build(&p, &inv).unwrap();
    assert_eq!(proposed.changes.len(), 1);
    assert!(matches!(proposed.change, Edit::Outputs));
    let mut active = proposed.saved.restore(&proposed.profile, &inv).unwrap();
    active.choices[1]
        .edits
        .insert(proposed.profile.channels[2].uid.clone(), false);
    assert!(matches!(
        active.build(&proposed.profile, &inv).unwrap().change,
        Edit::Levels
    ));
    let mut changed = p.clone();
    changed.mixes[1].name = "On air".into();
    assert!(plan.build(&changed, &inv).is_err());
    assert!(plan.build(&p, &cables(1)).is_err());
    let mut duplicate = plan.clone();
    duplicate.choices[1].set_mix(&p, Some(1));
    assert!(duplicate
        .validate(&p, &inv)
        .unwrap_err()
        .contains("different mixes"));
    let mut stale = plan.clone();
    stale.choices[0].pair = plan.choices[1].pair.clone();
    assert!(stale.validate(&p, &inv).is_err());
    p.mixes[2].level.mute = true;
    assert!(plan.validate(&p, &inv).unwrap_err().contains("muted"));
}

#[test]
fn pairing_handles_vb_cable_blackhole_and_scoped_linux_nodes() {
    let mut inv = cables(1);
    for (a, b) in [
        (
            "CABLE Input (VB-Audio Virtual Cable)",
            "CABLE Output (VB-Audio Virtual Cable)",
        ),
        (
            "CABLE-A Input (VB-Audio Cable A)",
            "CABLE-A Output (VB-Audio Cable A)",
        ),
        ("BlackHole 2ch", "BlackHole 2ch"),
        ("BlackHole 16ch", "BlackHole 16ch"),
    ] {
        inv.outputs.push(device(a, a));
        inv.inputs.push(device(b, b));
    }
    inv.outputs.push(device("unknown", "USB Virtual Output"));
    inv.inputs.push(device("unknown", "USB Virtual Input"));
    inv.inputs.push(device("different", "CABLE-B Output"));
    assert_eq!(devices::pairs(&inv).len(), 5);
    inv.inputs
        .push(device("dup", "CABLE Output (VB-Audio Virtual Cable)"));
    assert_eq!(devices::pairs(&inv).len(), 4);
    let mut inv = Inventory::default();
    for uid in ["1_27_77", "1_90_82"] {
        inv.outputs.push(device(
            &format!("pipewire:hypewave_cable_{uid}_sink"),
            "HYPEWave Cable 1",
        ));
        inv.inputs.insert(
            0,
            device(
                &format!("pipewire:hypewave_cable_{uid}_source"),
                "HYPEWave Cable 1",
            ),
        );
    }
    let pairs = devices::pairs(&inv);
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].input, inv.inputs[1]);
    // Windows can name a terminal after the cable instead of "Speakers".
    for name in [
        "HYPEWave Cable 4 (HYPEWave Cable 4)",
        "Speakers (HYPEWave Cable 4)",
    ] {
        assert_eq!(devices::native_cable(name), Some(4));
    }
    assert_eq!(devices::native_cable("HYPEWave Cable 6"), None);
    assert!(!Pair {
        input: inv.inputs[0].clone(),
        output: inv.outputs[0].clone()
    }
    .automatic());
}

#[test]
fn routing_refuses_feedback_mismatched_ends_and_reserved_outputs() {
    let (mut p, inv) = sample();
    let pair = devices::pairs(&inv).remove(0);
    let wrong = Pair {
        input: inv.inputs[1].clone(),
        output: pair.output.clone(),
    };
    assert!(wrong.check(&p, Some(1), &inv).is_err());
    p.monitor = Some(pair.output.clone());
    assert!(pair
        .check(&p, Some(1), &inv)
        .unwrap_err()
        .contains("listening"));
    p.monitor = None;
    p.smart_switch.push(pair.output.clone());
    p.smart_switch_enabled = true;
    assert!(pair.check(&p, Some(1), &inv).is_err());
    p.smart_switch_enabled = false;
    p.channels[1].bus.devices.push(pair.input.clone());
    assert!(pair.check(&p, Some(1), &inv).unwrap_err().contains("echo"));
    p.channels[1].bus.devices.pop();
    p.mixes[0].devices.push(pair.output.clone());
    assert!(pair
        .check(&p, Some(1), &inv)
        .unwrap_err()
        .contains("already uses"));
    p.mixes[0].devices.clear();
    p.device_levels.insert(pair.output.id.clone(), level(0.));
    assert!(pair.check(&p, Some(1), &inv).is_err());
}

#[test]
fn a_recreated_numbered_cable_carries_over_its_trim_without_adding_an_offline_output() {
    let (mut p, inv) = sample();
    let old = device("old-id", &inv.outputs[0].name);
    p.mixes[1].devices.push(old.clone());
    p.device_levels.insert(old.id.clone(), level(0.56));
    let draft = Plan::recommended(Host::Obs, Goal::Live, &p, &inv)
        .build(&p, &inv)
        .unwrap();
    assert_eq!(draft.profile.mixes[1].devices, vec![inv.outputs[0].clone()]);
    assert_eq!(draft.profile.device_level(&inv.outputs[0].id), level(0.56));
    assert!(!draft.profile.device_levels.contains_key(&old.id));
    assert!(draft.changes[0].contains("Reconnect"));
}

fn render_source(profile: &Profile, source: usize) -> Vec<bool> {
    let mut engine = dsp::Mixer::new(profile.channels.len(), profile.mixes.len());
    let levels = profile.levels();
    for _ in 0..10 {
        let mut inputs = vec![SILENCE; profile.channels.len()];
        inputs[source].fill([0.42, -0.29]);
        engine.render(&mut inputs, &levels);
    }
    engine
        .outputs
        .iter()
        .map(|block| {
            block
                .iter()
                .any(|x| x[0].abs() > 0.001 && x[1].abs() > 0.001)
        })
        .collect()
}

#[test]
fn rendered_stereo_proves_clean_replays_voice_stems_and_music_isolation() {
    let (p, inv) = sample();
    for (host, goal, expected) in [
        (
            Host::Obs,
            Goal::Replay,
            [[true, true], [true, true], [true, false]],
        ),
        (
            Host::Streamlabs,
            Goal::Replay,
            [[true, true], [true, true], [true, false]],
        ),
        (
            Host::Meld,
            Goal::Replay,
            [[true, false], [true, false], [false, true]],
        ),
        (
            Host::Obs,
            Goal::Edit,
            [[true, false], [false, true], [false, true]],
        ),
        (
            Host::Streamlabs,
            Goal::Edit,
            [[true, false], [false, true], [false, true]],
        ),
        (
            Host::Meld,
            Goal::Edit,
            [[true, false], [false, true], [false, true]],
        ),
        (
            Host::Vmix,
            Goal::Different,
            [[true, true], [true, true], [true, false]],
        ),
    ] {
        let plan = Plan::new(host, goal, Method::Two, &p, &inv).unwrap();
        let draft = plan.build(&p, &inv).unwrap();
        let routed = draft.profile;
        let active = draft.saved.restore(&routed, &inv).unwrap();
        let [a, b] = std::array::from_fn(|i| active.choices[i].index(&routed).unwrap().unwrap());
        for (channel, desired) in [0, 1, 3].into_iter().zip(expected) {
            let playback = render_source(&routed, channel);
            assert_eq!(
                [playback[a], playback[b]],
                desired,
                "{host:?} {goal:?} {channel}"
            );
            assert_eq!(playback[0], render_source(&p, channel)[0]);
        }
    }
}

#[test]
fn custom_music_is_excluded_by_channel_id_and_survives_resume() {
    let (mut p, inv) = sample();
    let music = &mut p.channels[3];
    music.bus.name = "Spotify".into();
    music.bus.kind = "browser".into();
    music.music_source = false;
    music.sends[2] = music.sends[1];
    assert!(!music.is_music());
    let original = serialized(&p);
    for host in [Host::Meld, Host::Obs, Host::Streamlabs] {
        for method in [Method::One, Method::Two] {
            let mut plan = Plan::new(host, Goal::Replay, method, &p, &inv).unwrap();
            plan.toggle_music(&p.channels[3]);
            assert!(plan.is_music(&p.channels[3]));
            let draft = plan.build(&p, &inv).unwrap();
            assert_eq!(serialized(&p), original);
            let mut next = draft.profile;
            assert!(!next.channels[3].is_music());
            assert_eq!(next.channels[3].sends[0], p.channels[3].sends[0]);
            let playback = render_source(&next, 3);
            let saved: Saved =
                serde_json::from_value(serde_json::to_value(draft.saved).unwrap()).unwrap();
            let resumed = saved.restore(&next, &inv).unwrap();
            assert!(resumed.build(&next, &inv).unwrap().changes.is_empty());
            for choice in resumed.choices {
                let j = choice.index(&next).unwrap().unwrap();
                assert_eq!(
                    playback[j],
                    choice.role != Role::Clean,
                    "{host:?} / {method:?}"
                );
            }
            next.channels.swap(1, 3);
            let reordered = saved.restore(&next, &inv).unwrap();
            assert!(reordered.is_music(&next.channels[1]));
            assert!(!reordered.is_music(&next.channels[3]));
            next.channels.remove(1);
            assert!(saved.restore(&next, &inv).is_none());

            plan.toggle_music(&p.channels[3]);
            assert!(!plan.is_music(&p.channels[3]));
            assert!(plan.extra_music.is_empty());
            assert!(plan.choices.iter().all(|c| c.edits.is_empty()));
        }
    }
}

#[test]
fn custom_music_stays_excluded_through_other_methods_and_mixes() {
    let (mut p, inv) = sample();
    let music = &mut p.channels[3];
    music.bus.name = "Player".into();
    music.bus.kind = "browser".into();
    music.music_source = false;
    for host in [Host::Meld, Host::Obs, Host::Streamlabs] {
        let mut plan = Plan::new(host, Goal::Replay, Method::Two, &p, &inv).unwrap();
        plan.toggle_music(&p.channels[3]);
        let before = plan.clone();
        for method in [Method::Direct, Method::One, Method::Two] {
            if let Some(next) = plan.with_method(method, &p, &inv) {
                plan = next;
            }
            assert!(plan.is_music(&p.channels[3]), "{host:?} {method:?}");
        }
        assert_eq!(plan, before, "{host:?}");
        for slot in 0..plan.choices.len() {
            let mix = plan.choices[slot].index(&p).unwrap();
            plan.set_mix(slot, &p, mix);
            assert_eq!(plan.choices[slot].edits, before.choices[slot].edits);
        }
    }
}

#[test]
fn switching_from_recording_to_two_feeds_reserves_the_attached_cable() {
    let p = Profile::new(Layout::Everyday);
    let inv = cables(2);
    let recorded = Plan::recommended(Host::Obs, Goal::Record, &p, &inv)
        .build(&p, &inv)
        .unwrap();
    let p = recorded.profile;
    assert_eq!(p.mixes[2].name, "Recording Mix");
    for host in [Host::Obs, Host::Streamlabs, Host::Vmix] {
        let next = Plan::recommended(host, Goal::Different, &p, &inv)
            .build(&p, &inv)
            .unwrap()
            .profile;
        assert_eq!(next.mixes.len(), 4);
        assert_eq!(next.mixes[2].devices, p.mixes[2].devices);
        assert_eq!(next.mixes[3].name, "Live Mix");
        assert_eq!(next.mixes[3].devices, vec![inv.outputs[1].clone()]);
    }
}

#[test]
fn obs_masks_cover_only_numbered_tracks_in_this_workflow() {
    let (p, inv) = sample();
    for (goal, method, expected) in [
        (Goal::Live, Method::One, vec![(1, 1)]),
        (Goal::Record, Method::One, vec![(1, 1)]),
        (Goal::Replay, Method::One, vec![(3, 3)]),
        (Goal::Replay, Method::Two, vec![(1, 3), (2, 3)]),
        (Goal::Different, Method::Two, vec![(1, 3), (2, 3)]),
        (Goal::Edit, Method::One, vec![(5, 7)]),
        (Goal::Edit, Method::Two, vec![(3, 7), (5, 7)]),
        (Goal::Edit, Method::Direct, vec![]),
    ] {
        let plan = Plan::new(Host::Obs, goal, method, &p, &inv).unwrap();
        assert_eq!(
            plan.obs_targets(&p)
                .iter()
                .map(|t| (t.tracks, t.managed))
                .collect::<Vec<_>>(),
            expected
        );
    }
}
#[cfg(target_os = "linux")]
pub(crate) fn isolated_stream_fixture() -> (Profile, Vec<crate::obs::Assignment>) {
    let mut p = Profile::new(Layout::Stream);
    for c in &mut p.channels {
        c.bus.devices.clear();
    }
    p.channels[0].bus.devices.push(device("tone", "Test voice"));
    p.channels[3]
        .bus
        .devices
        .push(device("board", "Test music"));
    let inv = hypewave::audio::hardware();
    // Start with an actual leak into the replay, so the recording exercises
    // the wizard's exclusion rather than the default streaming template.
    p.channels[3].sends[2] = p.channels[3].sends[1];
    assert!(render_source(&p, 3)[2]);
    let custom = std::env::var_os("HYPEWAVE_LAB_EMPTY").is_some();
    if custom {
        p.channels[3].bus.name = "Player".into();
        p.channels[3].bus.kind = "browser".into();
        p.channels[3].music_source = false;
        assert!(!p.channels[3].is_music());
    }
    p.validate().unwrap();
    let mut plan = Plan::new(Host::Obs, Goal::Replay, Method::Two, &p, &inv).unwrap();
    if custom {
        plan.toggle_music(&p.channels[3]);
    }
    let draft = plan.build(&p, &inv).unwrap();
    assert!(!render_source(&draft.profile, 3)[2]);
    println!("Removed an existing music route from replay. Custom channel picker used: {custom}.");
    let plan = draft.saved.restore(&draft.profile, &inv).unwrap();
    let targets = plan.obs_targets(&draft.profile);
    assert_eq!(targets.len(), 2);
    for (i, target) in targets.iter().enumerate() {
        assert!(
            target
                .device
                .id
                .ends_with(&format!(":hypewave_cable_{}_27_99_source", i + 1)),
            "Unexpected input {}",
            target.device.id
        );
        assert!(draft.profile.mixes[i + 1].devices[0]
            .id
            .ends_with(&format!(":hypewave_cable_{}_27_99_sink", i + 1)));
    }
    (draft.profile, targets)
}
#[test]
fn resume_never_substitutes_an_unrelated_available_cable() {
    let (p, inv) = sample();
    let original = Plan::recommended(Host::Obs, Goal::Live, &p, &inv)
        .build(&p, &inv)
        .unwrap();
    let mut missing = inv.clone();
    missing.inputs.remove(0);
    missing.outputs.remove(0);
    let resumed = original.saved.restore(&original.profile, &missing).unwrap();
    assert!(resumed.choices[0].pair.is_none());
    assert!(resumed.build(&original.profile, &missing).is_err());
    let mut recreated = inv;
    recreated.inputs[0].id = "new-input".into();
    recreated.outputs[0].id = "new-output".into();
    let resumed = original
        .saved
        .restore(&original.profile, &recreated)
        .unwrap();
    assert_eq!(
        resumed.choices[0].pair.as_ref().unwrap().output.id,
        "new-output"
    );
    let changes = resumed
        .build(&original.profile, &recreated)
        .unwrap()
        .changes;
    assert_eq!(changes.len(), 1);
    assert!(changes[0].contains("Reconnect"));
}

#[test]
fn protected_mixes_and_empty_soundboards_cannot_silently_change_a_setup() {
    let (p, inv) = sample();
    let mut plan = Plan::new(Host::Obs, Goal::Replay, Method::One, &p, &inv).unwrap();
    plan.choices[0].set_mix(&p, Some(0));
    plan.suggest(&p, &inv);
    assert!(plan.validate(&p, &inv).unwrap_err().contains("listening"));
    let mut s = Studio::default();
    s.simulated = true;
    s.inventory = inv;
    let live = Plan::recommended(Host::Obs, Goal::Live, s.p(), &s.inventory);
    let choice = &live.choices[0];
    assert!(choice.needs_source(&s, &live));
    s.w.profile.channels[0]
        .bus
        .devices
        .push(device("wasapi:desk-mic", "Desk Mic"));
    assert!(!choice.needs_source(&s, &live));
    s.w.profile.channels[0].bus.level.mute = true;
    assert!(choice.needs_source(&s, &live));
}
