//! The local soundboard store. Pad audio never changes after import, so each
//! clip lives in its own immutable file named by its content. Board and pad
//! settings live in a small index, so editing a pad rewrites only the index.
//! Portable `.hypewave` documents remain the import, export and backup format.
use crate::{
    archive::{message, pcm_bytes, read_pcm, MAX_CLIP_FRAMES, MAX_FRAMES},
    board::{Bank, BoardSettings, Clip, PadSettings},
    dsp::Frame,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};

const FOLDER: &str = "soundboard";
const INDEX: &str = "index.json";
const INDEX_LIMIT: u64 = 3 * 1024 * 1024;
/// Hex digits of the content name: 128 bits of SHA-256.
const NAME: usize = 32;

#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    overlap: bool,
    next: u32,
    settings: BoardSettings,
    pads: Vec<Pad>,
}
#[derive(Serialize, Deserialize)]
struct Pad {
    id: u32,
    name: String,
    settings: PadSettings,
    audio: String,
    frames: usize,
}

fn content_name(audio: &[Frame]) -> Result<String, String> {
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    pcm_bytes(audio, |bytes| {
        hash.update(bytes);
        Ok(())
    })?;
    Ok(hex::encode(&hash.finish().as_ref()[..NAME / 2]))
}

/// The clip's content name, computed once per audio buffer.
fn name_of(clip: &Clip) -> Result<&str, String> {
    if let Some(name) = clip.digest.get() {
        return Ok(name);
    }
    let name = content_name(&clip.audio)?;
    Ok(clip.digest.get_or_init(|| name))
}

fn is_content_name(name: &str) -> bool {
    name.len() == NAME && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Write a file under a temporary name and commit it with one rename.
fn commit(
    folder: &Path,
    name: &str,
    write: impl FnOnce(&mut BufWriter<&mut File>) -> Result<(), String>,
) -> Result<(), String> {
    let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(message)?;
    let mut out = BufWriter::with_capacity(1 << 20, temp.as_file_mut());
    write(&mut out)?;
    out.flush().map_err(message)?;
    drop(out);
    temp.as_file().sync_all().map_err(message)?;
    temp.persist(folder.join(name)).map_err(message)?;
    Ok(())
}

/// Whether `dir` holds a library. Until then the legacy archive is current.
pub fn exists(dir: &Path) -> bool {
    dir.join(FOLDER).join(INDEX).is_file()
}

/// Save the board. New audio is written once. The index commits the change,
/// and audio no longer referenced is removed afterwards.
pub fn save(dir: &Path, bank: &Bank, overlap: bool) -> Result<(), String> {
    bank.validate()?;
    let folder = dir.join(FOLDER);
    fs::create_dir_all(&folder).map_err(message)?;
    let mut pads = Vec::with_capacity(bank.clips().len());
    for clip in bank.clips() {
        let audio = name_of(clip)?.to_owned();
        let file = format!("{audio}.f32");
        let size = clip.audio.len() as u64 * 8;
        if fs::metadata(folder.join(&file)).map_or(true, |m| m.len() != size) {
            commit(&folder, &file, |out| {
                pcm_bytes(&clip.audio, |bytes| out.write_all(bytes).map_err(message))
            })?;
        }
        pads.push(Pad {
            id: clip.id,
            name: clip.name.clone(),
            settings: clip.settings.clone(),
            audio,
            frames: clip.audio.len(),
        });
    }
    let index = Index {
        version: 1,
        overlap,
        next: bank.next,
        settings: bank.settings.clone(),
        pads,
    };
    commit(&folder, INDEX, |out| {
        serde_json::to_writer(out, &index).map_err(message)
    })?;
    // Unreferenced audio is garbage only once the index has committed.
    let used: HashSet<&str> = index.pads.iter().map(|p| p.audio.as_str()).collect();
    if let Ok(entries) = fs::read_dir(&folder) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".f32")) else {
                continue;
            };
            if is_content_name(stem) && !used.contains(stem) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}

/// Load the board. Each clip is checked against its content name.
pub fn load(dir: &Path) -> Result<Bank, String> {
    let folder = dir.join(FOLDER);
    let index = read_index(&folder)?;
    let mut bank = Bank {
        settings: index.settings,
        next: index.next,
        ..Bank::default()
    };
    for pad in index.pads {
        let clip = read_pad(&folder, pad, &bank)?;
        bank.clips.push(clip);
    }
    bank.validate()?;
    Ok(bank)
}

fn read_index(folder: &Path) -> Result<Index, String> {
    let file = File::open(folder.join(INDEX)).map_err(message)?;
    if file.metadata().map_err(message)?.len() > INDEX_LIMIT {
        return Err("Soundboard index is too large.".into());
    }
    let index: Index = serde_json::from_reader(BufReader::new(file)).map_err(message)?;
    if index.version != 1 || index.pads.len() > 32 {
        return Err("Unsupported soundboard library.".into());
    }
    Ok(index)
}

/// Read one pad that still fits in `bank`, checked against its content name.
fn read_pad(folder: &Path, pad: Pad, bank: &Bank) -> Result<Clip, String> {
    let used: usize = bank.clips.iter().map(|c| c.audio.len()).sum();
    if pad.name.len() > 1024
        || !is_content_name(&pad.audio)
        || pad.frames == 0
        || pad.frames > (MAX_FRAMES - used).min(MAX_CLIP_FRAMES)
        || bank.clips.iter().any(|c| c.id == pad.id)
        || pad.id > bank.next
    {
        return Err("Damaged soundboard library.".into());
    }
    let file = File::open(folder.join(format!("{}.f32", pad.audio))).map_err(message)?;
    if file.metadata().map_err(message)?.len() != pad.frames as u64 * 8 {
        return Err("Damaged soundboard audio.".into());
    }
    let audio = read_pcm(BufReader::with_capacity(1 << 20, file), pad.frames)?;
    if content_name(&audio)? != pad.audio {
        return Err("Damaged soundboard audio.".into());
    }
    let mut clip = Clip::from_audio(pad.id, pad.name, audio);
    clip.settings = pad.settings;
    let _ = clip.digest.set(pad.audio);
    Ok(clip)
}

/// Rebuild a library that `load` rejected from the pads that are still intact.
/// The damaged folder is kept whole under the returned name.
pub fn salvage(dir: &Path, overlap: bool) -> Result<(Bank, PathBuf), String> {
    let folder = dir.join(FOLDER);
    let mut bank = Bank::default();
    if let Ok(index) = read_index(&folder) {
        bank.settings = index.settings;
        bank.next = index.next;
        for pad in index.pads {
            if let Ok(clip) = read_pad(&folder, pad, &bank) {
                bank.clips.push(clip);
            }
        }
    }
    if bank.validate().is_err() {
        bank = Bank::default();
    }
    let kept = (1..)
        .map(|n| dir.join(format!("{FOLDER}-damaged-{n}")))
        .find(|path| !path.exists())
        .ok_or("Could not set the damaged soundboard aside.")?;
    fs::rename(&folder, &kept).map_err(message)?;
    save(dir, &bank, overlap)?;
    Ok((bank, kept))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Category;

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir.join(FOLDER))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn settings_edits_rewrite_only_the_index_and_round_trip_exactly() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!exists(dir.path()));
        let mut bank = Bank::default();
        bank.settings.categories.push(Category {
            name: "Bells".into(),
            collapsed: false,
        });
        for (i, value) in [0.25f32, -0.5, 0.25].into_iter().enumerate() {
            bank.next += 1;
            let mut clip = Clip::new(
                bank.next,
                format!("Pad {i}"),
                vec![[value, -value]; 480 * (i + 1)],
            );
            clip.settings.category = Some("Bells".into());
            bank.clips.push(clip);
        }
        save(dir.path(), &bank, true).unwrap();
        assert!(exists(dir.path()));
        let first = files(dir.path());
        assert_eq!(first.len(), 4, "three distinct clips and the index");
        let audio = dir
            .path()
            .join(FOLDER)
            .join(format!("{}.f32", name_of(&bank.clips[0]).unwrap()));
        let written = fs::metadata(&audio).unwrap().modified().unwrap();

        bank.settings.volume = 0.5;
        bank.clips[1].settings.volume = 0.3;
        bank.clips[2].name = "Renamed".into();
        bank.move_pad(3, None, Some(1));
        std::thread::sleep(std::time::Duration::from_millis(20));
        save(dir.path(), &bank, false).unwrap();
        assert_eq!(files(dir.path()), first);
        assert_eq!(fs::metadata(&audio).unwrap().modified().unwrap(), written);

        let loaded = load(dir.path()).unwrap();
        assert_eq!(loaded.settings, bank.settings);
        assert_eq!(loaded.next, bank.next);
        for (a, b) in loaded.clips().iter().zip(bank.clips()) {
            assert_eq!((a.id, &a.name, &a.settings), (b.id, &b.name, &b.settings));
            assert_eq!(a.audio, b.audio);
            assert_eq!(a.waveform, b.waveform);
        }

        bank.remove(2);
        save(dir.path(), &bank, false).unwrap();
        assert_eq!(files(dir.path()).len(), 3, "removed audio is collected");
        assert_eq!(load(dir.path()).unwrap().clips().len(), 2);
    }

    #[test]
    fn salvage_keeps_intact_pads_and_the_damaged_original() {
        let dir = tempfile::tempdir().unwrap();
        let bank = Bank {
            next: 2,
            clips: vec![
                Clip::new(1, "Good".into(), vec![[0.1, 0.2]; 960]),
                Clip::new(2, "Bad".into(), vec![[0.3, 0.4]; 960]),
            ],
            ..Bank::default()
        };
        save(dir.path(), &bank, false).unwrap();
        let bad = format!("{}.f32", name_of(&bank.clips[1]).unwrap());
        fs::write(dir.path().join(FOLDER).join(&bad), b"damaged").unwrap();
        assert!(load(dir.path()).is_err());
        let (saved, kept) = salvage(dir.path(), false).unwrap();
        assert_eq!(saved.clips().len(), 1);
        assert_eq!(saved.clips()[0].name, "Good");
        assert_eq!(fs::read(kept.join(bad)).unwrap(), b"damaged");
        assert_eq!(load(dir.path()).unwrap().clips().len(), 1);

        fs::write(dir.path().join(FOLDER).join(INDEX), b"{").unwrap();
        let (empty, _) = salvage(dir.path(), false).unwrap();
        assert!(empty.clips().is_empty());
        assert!(load(dir.path()).is_ok());
    }

    #[test]
    fn damaged_audio_or_index_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let bank = Bank {
            next: 1,
            clips: vec![Clip::new(1, "Tone".into(), vec![[0.1, 0.2]; 960])],
            ..Bank::default()
        };
        save(dir.path(), &bank, false).unwrap();
        let audio = dir
            .path()
            .join(FOLDER)
            .join(format!("{}.f32", name_of(&bank.clips[0]).unwrap()));
        let mut bytes = fs::read(&audio).unwrap();
        bytes[100] ^= 1;
        fs::write(&audio, &bytes).unwrap();
        assert!(load(dir.path()).is_err());
        fs::write(&audio, &bytes[..bytes.len() - 8]).unwrap();
        assert!(load(dir.path()).is_err());
        fs::write(dir.path().join(FOLDER).join(INDEX), b"{").unwrap();
        assert!(load(dir.path()).is_err());
    }
}
