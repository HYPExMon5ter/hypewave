//! Snapshots share the portable document reader, including its plugin trust review.
use super::*;
use hypewave::archive::Document;
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub struct Backups {
    files: Vec<Entry>,
    filter: Option<bool>,
    writing: bool,
    last_auto: Option<Instant>,
    /// Contents of the last automatic backup in this session.
    last_print: Option<u64>,
}
#[derive(Clone)]
struct Entry {
    path: PathBuf,
    manual: bool,
    stamp: u128,
}
fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn entries(dir: &Path) -> Result<Vec<Entry>> {
    let dir = dir.join("backups");
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut records = vec![];
    for item in fs::read_dir(dir).map_err(storage::error)? {
        let item = item.map_err(storage::error)?;
        if !item.file_type().map_err(storage::error)?.is_file() {
            continue;
        }
        let path = item.path();
        let Some(name) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_suffix(".hypewave"))
        else {
            continue;
        };
        let Some((kind, stamp)) = name.split_once('-') else {
            continue;
        };
        if !matches!(kind, "auto" | "manual") || !stamp.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(stamp) = stamp.parse() else { continue };
        records.push(Entry {
            manual: kind == "manual",
            path,
            stamp,
        });
    }
    records.sort_by_key(|e| std::cmp::Reverse(e.stamp));
    Ok(records)
}
/// Protect the newest automatic backup from rotation when saved settings turn
/// out damaged, by making it a manual one. Returns whether any backup exists.
pub fn keep_latest(dir: &Path) -> bool {
    let files = entries(dir).unwrap_or_default();
    if let Some(latest) = files.iter().find(|e| !e.manual) {
        let kept = latest
            .path
            .with_file_name(format!("manual-{}.hypewave", latest.stamp));
        if !kept.exists() {
            let _ = fs::rename(&latest.path, kept);
        }
    }
    !files.is_empty()
}
/// Identify everything a backup holds. Clip audio is immutable, so its
/// address and length stand in for the samples within one session.
fn fingerprint(mixer: &Value, overlap: bool, bank: &hypewave::board::Bank) -> Result<u64> {
    let mut hash = DefaultHasher::new();
    let clips: Vec<_> = bank
        .clips()
        .iter()
        .map(|c| {
            (
                &c.name,
                &c.settings,
                c.audio.as_ptr() as usize,
                c.audio.len(),
            )
        })
        .collect();
    serde_json::to_vec(&(mixer, overlap, &bank.settings, clips))
        .map_err(storage::error)?
        .hash(&mut hash);
    Ok(hash.finish())
}
struct Saved {
    files: Vec<Entry>,
    print: u64,
}
/// Write one backup. An automatic one is skipped when it would repeat `last`.
fn snapshot(
    dir: &Path,
    mut profile: Profile,
    bank: hypewave::board::Bank,
    manual: bool,
    last: Option<u64>,
) -> Result<Saved> {
    // Audition is deliberately session-only and must never appear in a restore.
    for c in &mut profile.channels {
        c.plugin = None
    }
    let mixer = storage::portable(&profile)?;
    let print = fingerprint(&mixer, profile.overlap, &bank)?;
    if !manual && last == Some(print) {
        return Ok(Saved {
            files: entries(dir)?,
            print,
        });
    }
    let kind = if manual { "manual" } else { "auto" };
    let folder = dir.join("backups");
    fs::create_dir_all(&folder).map_err(storage::error)?;
    let mut stamp = now_ms();
    let mut path = folder.join(format!("{kind}-{stamp}.hypewave"));
    while path.exists() {
        stamp += 1;
        path = folder.join(format!("{kind}-{stamp}.hypewave"))
    }
    Document {
        mixer: Some(mixer),
        board: Some(bank),
        overlap: profile.overlap,
    }
    .save(&path)?;
    // Rotate after the replacement has been committed. Manual exports never expire.
    let mut files = entries(dir)?;
    if !manual {
        for old in files.iter().filter(|e| !e.manual).skip(3) {
            fs::remove_file(&old.path).map_err(storage::error)?;
        }
        let mut count = 0;
        files.retain(|e| {
            e.manual || {
                count += 1;
                count <= 3
            }
        });
    }
    Ok(Saved { files, print })
}
impl Mixer {
    pub fn backup_tick(&mut self, cx: &mut Cx) {
        if self
            .backup_due
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(8))
            && self
                .backups
                .last_auto
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(300))
            && self.editing.is_none()
            && self.busy.is_empty()
            && !self.backups.writing
            && !matches!(self.panel, Some(Panel::DeleteBackup(_)))
        {
            self.backup_due = None;
            self.save_backup(false, cx);
        }
    }
    fn save_backup(&mut self, manual: bool, cx: &mut Cx) {
        let Some(dir) = self.s.dir.clone().filter(|_| !self.s.simulated) else {
            return;
        };
        if self.backups.writing {
            return;
        }
        self.backups.writing = true;
        let profile = self.s.p().clone();
        let bank = self.s.bank.clone();
        let last = self.backups.last_print;
        let worker =
            cx.background_spawn(async move { snapshot(&dir, profile, bank, manual, last) });
        cx.spawn(async move |this, cx| {
            let saved = worker.await;
            let _ = this.update(cx, |v, cx| {
                v.backups.writing = false;
                if !manual {
                    v.backups.last_auto = Some(Instant::now());
                }
                match saved {
                    Ok(Saved { files, print }) => {
                        v.backups.files = files;
                        if !manual {
                            v.backups.last_print = Some(print);
                        } else {
                            v.info = "Backup saved on this computer.".into();
                        }
                    }
                    Err(e) => v.error = format!("Could not save backup. {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn refresh_backups(&mut self, cx: &mut Cx) {
        if self.backups.writing || self.s.simulated {
            return;
        }
        self.work(
            "Reading backups…",
            cx,
            |s| entries(s.dir.as_deref().ok_or("Workspace storage unavailable.")?),
            |v, files, _| v.backups.files = files,
        );
    }
    pub fn delete_backup(&self, k: usize, cx: &Cx) -> Div {
        let Some(entry) = self.backups.files.get(k) else {
            return note("Backup no longer available.");
        };
        let file = entry.path.clone();
        col().gap(px(14.)).child(note("This permanently deletes the selected local backup. Your current mixer and soundboard will stay in place."))
            .child(action(cx,"Delete backup","trash-2",false,move|v,_,cx|{
                let path=file.clone();
                v.work("Deleting backup…",cx,move|s|{
                    fs::remove_file(path).map_err(storage::error)?;
                    entries(s.dir.as_deref().ok_or("Workspace storage unavailable.")?)
                },|v,files,_|{v.backups.files=files;v.dismiss()})
            }).text_color(rgb(RED)))
    }
    pub fn backup_settings(&self, cx: &Cx) -> Div {
        let mut form=col().gap(px(9.)).child(section("Back up"))
            .child(card().child(bold("Automatic"))
                .child(note("After edits settle, HYPEWave saves up to one snapshot every five minutes. The three most recent are kept."))
                .child(row().gap(px(8.)).child(bold("Manual").flex_1()).child(action(cx,if self.backups.writing{"Saving…"}else{"Save backup"},"save",false,|v,_,cx|v.save_backup(true,cx))))
                .child(note("Manual backups include the mixer and soundboard and stay here until you delete them.")))
            .child(row().gap(px(6.)).child(section("Backups")).child(space())
                .children([("All",None),("Manual",Some(true)),("Automatic",Some(false))].into_iter().map(|(name,filter)|action(cx,name,"",self.backups.filter==filter,move|v,_,_|v.backups.filter=filter))));
        if self.backups.files.is_empty() {
            form = form.child(note("No local backups yet."))
        }
        for (k, file) in self
            .backups
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| self.backups.filter.is_none_or(|m| m == f.manual))
        {
            let minutes = now_ms().saturating_sub(file.stamp) / 60000;
            let age = match minutes {
                0 => "Just now".into(),
                1..60 => format!("{minutes} min ago"),
                60..1440 => format!("{} h ago", minutes / 60),
                _ => format!("{} days ago", minutes / 1440),
            };
            let path = file.path.clone();
            let mut line = row().gap(px(6.)).child(
                col()
                    .flex_1()
                    .child(bold(if file.manual {
                        "Manual backup"
                    } else {
                        "Automatic backup"
                    }))
                    .child(small(age)),
            );
            if !self.backups.writing {
                line = line
                    .child(tap(
                        cx,
                        format!("review-backup-{k}"),
                        row()
                            .h(px(32.))
                            .px(px(11.))
                            .rounded(px(6.))
                            .bg(rgb(HEAD))
                            .hover(|d| d.bg(rgb(HOVER)))
                            .child("Review"),
                        move |v, _, cx| {
                            let path = path.clone();
                            v.work(
                                "Reading backup…",
                                cx,
                                move |s| {
                                    s.discover();
                                    storage::preview(
                                        Import::Backup,
                                        &path,
                                        &s.inventory,
                                        &s.plugins,
                                    )
                                },
                                |v, preview, _| {
                                    v.include_mixer = preview.profile.is_some();
                                    v.trust_effects = false;
                                    v.link = false;
                                    v.how = BoardAction::Keep;
                                    v.preview = Some(preview);
                                    v.open(Panel::Preview)
                                },
                            )
                        },
                    ))
                    .child(tool(
                        cx,
                        format!("Remove backup {k}"),
                        "trash-2",
                        move |v, _, _| v.open(Panel::DeleteBackup(k)),
                    ));
            }
            form = form.child(card().child(line));
        }
        form.child(action(
            cx,
            "Import or export a file",
            "arrow-right-left",
            false,
            |v, _, _| v.open(Panel::Files),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshots_rotate_only_owned_automatic_archives() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let mut p = Profile::default();
        p.channels[0].plugin = Some("demo.vst3".into());
        snapshot(dir, p.clone(), Default::default(), true, None).unwrap();
        let other = dir.join("backups/auto-custom.hypewave");
        fs::write(&other, b"untouched").unwrap();
        for _ in 0..5 {
            snapshot(dir, p.clone(), Default::default(), false, None).unwrap();
        }
        let files = entries(dir).unwrap();
        assert_eq!(files.len(), 4);
        assert_eq!(files.iter().filter(|f| f.manual).count(), 1);
        assert_eq!(fs::read(other).unwrap(), b"untouched");
        let p = storage::preview(Import::Backup, &files[0].path, &Default::default(), &[])
            .unwrap()
            .profile
            .unwrap();
        assert!(p.channels[0].inserts.is_empty());
        assert!(keep_latest(dir));
        let files = entries(dir).unwrap();
        assert_eq!(files.len(), 4);
        assert_eq!(files.iter().filter(|f| f.manual).count(), 2);
        assert!(files[0].manual, "the newest backup no longer expires");
    }
    #[test]
    fn unchanged_settings_do_not_write_another_automatic_backup() {
        let d = tempfile::tempdir().unwrap();
        let mut p = Profile::default();
        let save =
            |p: &Profile, last| snapshot(d.path(), p.clone(), Default::default(), false, last);
        let first = save(&p, None).unwrap();
        let again = save(&p, Some(first.print)).unwrap();
        assert_eq!((again.files.len(), again.print), (1, first.print));
        p.channels[0].bus.level.gain = 0.5;
        let edited = save(&p, Some(first.print)).unwrap();
        assert_eq!(edited.files.len(), 2);
        assert_ne!(edited.print, first.print);
    }
}
