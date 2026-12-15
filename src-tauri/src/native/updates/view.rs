use super::{feed, Mode, Phase, Updater, VERSION};
use crate::*;

impl Updater {
    fn release_link(&self) -> String {
        match &self.phase {
            Phase::Available(r) | Phase::Downloading { release: r, .. } => r.notes(),
            Phase::Ready(s) => s.release.notes(),
            _ => feed::releases_page(),
        }
    }

    fn status(&self) -> String {
        match &self.phase {
            Phase::Idle => "Check GitHub for a newer stable release.".into(),
            Phase::Checking(_) => "Checking GitHub Releases…".into(),
            Phase::Unpublished => "No public stable release was found on GitHub.".into(),
            Phase::Current => "You're up to date.".into(),
            Phase::Available(r) => format!(
                "v{} is available  ·  {:.1} MB",
                r.version,
                r.bytes as f64 / 1_000_000.
            ),
            Phase::Downloading { release, .. } => {
                format!("Downloading v{}  ·  {}%", release.version, self.percent)
            }
            Phase::Ready(staged) => format!(
                "v{} is ready to install when you quit.",
                staged.release.version
            ),
            Phase::Failed(message) => message.clone(),
            Phase::Installed => format!("Updated to v{VERSION}."),
        }
    }

    #[cfg(feature = "visual-test")]
    pub fn preview(&mut self) {
        self.phase = Phase::Available(feed::Release {
            version: semver::Version::new(0, 1, 1),
            bytes: 19400000,
            sha256: String::new(),
        });
        self.show = true;
    }
}

impl Mixer {
    pub fn update_banner(&self, cx: &Cx) -> Option<Div> {
        if !self.updates.show {
            return None;
        }
        let updates = &self.updates;
        let prompt = matches!(updates.phase, Phase::Available(_));
        Some(
            row()
                .mx(px(20.))
                .mb(px(10.))
                .py(px(6.))
                .px(px(12.))
                .gap(px(10.))
                .rounded(px(9.))
                .bg(rgb(HEAD))
                .child(icon("download", 16., PURPLE))
                .child(note(updates.status()).flex_1().text_color(rgb(TEXT)))
                .child(action(
                    cx,
                    if prompt {
                        "Review update"
                    } else {
                        "View updates"
                    },
                    "",
                    prompt,
                    |v, _, _| {
                        v.settings_page = panels::SettingsPage::Updates;
                        v.open(Panel::Settings);
                    },
                ))
                .child(tool(cx, "Dismiss update notice", "x", |v, _, _| {
                    v.updates.show = false
                })),
        )
    }

    pub fn update_settings(&self, cx: &Cx) -> Div {
        if self.s.dir.is_none() && !self.s.simulated {
            return card()
                .child(section("Application updates"))
                .child(note("Your workspace is unavailable. Reopen HYPEWave or download the latest release manually."))
                .child(action(cx, "GitHub Releases", "external-link", false, |_,_,cx| cx.open_url(&feed::releases_page())));
        }
        let updates = &self.updates;
        let prefs = &self.s.w.updates;
        let checking = prefs.mode != Mode::Manual;
        let automatic = prefs.mode == Mode::Automatic;
        let mut status = card()
            .gap(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon("download", 17., PURPLE))
                    .child(bold("HYPEWave"))
                    .child(space())
                    .child(small(format!("Installed  ·  v{VERSION}"))),
            )
            .child(note(updates.status()).text_color(rgb(TEXT)));
        let mut buttons = row().gap(px(7.)).flex_wrap();
        match &updates.phase {
            Phase::Available(release) => {
                let skipped = prefs.skipped.as_deref() == Some(&release.version.to_string());
                status = status.child(note(if skipped {
                    "You skipped this version. You can still install it here."
                } else {
                    "Download now and install when you quit. Reopen HYPEWave to use the new version."
                }));
                buttons = buttons.child(action(
                    cx,
                    "Install on quit",
                    "download",
                    true,
                    |v, _, _| v.updates.download(v.s.simulated),
                ));
                if !skipped {
                    buttons = buttons.child(action(cx, "Skip version", "", false, |v, _, _| {
                        v.skip_update()
                    }));
                }
            }
            Phase::Checking(_) | Phase::Downloading { .. } | Phase::Ready(_) => {
                if matches!(updates.phase, Phase::Ready(_)) {
                    status = status.child(note(
                        "Mixing continues until you close the app. Reopen it to use the update.",
                    ));
                }
                buttons = buttons.child(action(
                    cx,
                    if matches!(updates.phase, Phase::Ready(_)) {
                        "Cancel install"
                    } else {
                        "Cancel"
                    },
                    "x",
                    false,
                    |v, _, _| v.cancel_update(),
                ));
            }
            _ => {}
        }
        if !updates.phase.busy() {
            buttons = buttons.child(action(
                cx,
                "Check now",
                "refresh-cw",
                !matches!(updates.phase, Phase::Available(_)),
                |v, _, _| v.updates.check(v.s.simulated),
            ));
        }
        let links = if matches!(
            updates.phase,
            Phase::Available(_) | Phase::Downloading { .. } | Phase::Ready(_)
        ) {
            "Release notes"
        } else {
            "GitHub Releases"
        };
        status =
            status
                .child(buttons)
                .child(action(cx, links, "external-link", false, |v, _, cx| {
                    if !v.s.simulated {
                        cx.open_url(&v.updates.release_link());
                    }
                }));
        let mut settings = col()
            .gap(px(10.))
            .child(section("Application updates"))
            .child(status)
            .child(toggle(
                cx,
                "Check for updates automatically",
                checking,
                move |v, _, _| {
                    v.update_mode(if checking { Mode::Manual } else { Mode::Ask });
                },
            ));
        if checking {
            settings = settings.child(toggle(
                cx,
                "Download and install on quit",
                automatic,
                move |v, _, _| {
                    v.update_mode(if automatic {
                        Mode::Ask
                    } else {
                        Mode::Automatic
                    });
                },
            ));
        }
        settings.child(note(if automatic {
            "HYPEWave checks GitHub daily, downloads stable updates and installs them on normal exit. You can cancel before quitting."
        } else if checking {
            "HYPEWave checks GitHub daily and asks before downloading. Update checks send no mixer settings, device names or audio."
        } else {
            "Only Check now contacts GitHub for updates. Background checks and automatic installs are off."
        }))
    }
}
