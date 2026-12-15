//! Portable .hypewave documents. Fixed entry names, no filesystem extraction.
//! Pad audio is the exact 48 kHz stereo f32 data played by the engine.
use crate::{
    board::{Bank, BoardSettings, Clip, PadSettings},
    dsp::{Frame, RATE},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    path::Path,
    sync::Arc,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

/// Room for 32 effects that each hold the largest plugin state as base64.
const MANIFEST_LIMIT: usize = 32 * 1024 * 1024;
/// A full soundboard is 115 MB of audio, stored next to the manifest.
const ARCHIVE_LIMIT: u64 = 160 * 1024 * 1024;
pub(crate) const MAX_FRAMES: usize = RATE as usize * 300;
pub(crate) const MAX_CLIP_FRAMES: usize = RATE as usize * 60;
/// Frames converted per bounded staging buffer.
const CHUNK: usize = 8192;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    mixer: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    board: Option<BoardInfo>,
}
#[derive(Serialize, Deserialize)]
struct BoardInfo {
    overlap: bool,
    pads: Vec<String>,
    #[serde(default)]
    settings: BoardSettings,
    #[serde(default)]
    edits: Vec<PadSettings>,
}

#[derive(Default)]
pub struct Document {
    pub mixer: Option<Value>,
    pub board: Option<Bank>,
    pub overlap: bool,
}
pub(crate) fn message(e: impl std::fmt::Display) -> String {
    format!("HYPEWave file error. {e}")
}

fn valid(sample: f32) -> bool {
    sample.is_finite() && sample.abs() <= 16.
}

/// Little-endian bytes of validated pad audio, one bounded chunk at a time.
pub(crate) fn pcm_bytes(
    audio: &[Frame],
    mut each: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut bytes = Vec::with_capacity(CHUNK * 8);
    for block in audio.chunks(CHUNK) {
        bytes.clear();
        for &sample in block.iter().flatten() {
            if !valid(sample) {
                return Err("Invalid audio in soundboard.".into());
            }
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        each(&bytes)?;
    }
    Ok(())
}

/// Read exactly `frames` little-endian stereo f32 frames straight into the
/// clip's shared buffer, validating each sample on the way. Then require the
/// end of the input, which also lets a ZIP entry verify its checksum.
pub(crate) fn read_pcm(mut input: impl Read, frames: usize) -> Result<Arc<[Frame]>, String> {
    let mut audio = Arc::<[Frame]>::new_uninit_slice(frames);
    let slots = Arc::get_mut(&mut audio).ok_or("Soundboard audio unavailable.")?;
    let mut bytes = vec![0u8; CHUNK.min(frames) * 8];
    for chunk in slots.chunks_mut(CHUNK) {
        let raw = &mut bytes[..chunk.len() * 8];
        input.read_exact(raw).map_err(message)?;
        for (slot, b) in chunk.iter_mut().zip(raw.as_chunks::<8>().0) {
            let frame = [
                f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            ];
            if !valid(frame[0]) || !valid(frame[1]) {
                return Err("Invalid audio sample.".into());
            }
            slot.write(frame);
        }
    }
    if input.read(&mut [0u8; 1]).map_err(message)? != 0 {
        return Err("Damaged soundboard audio.".into());
    }
    // SAFETY: the loop above wrote every slot or returned early.
    Ok(unsafe { audio.assume_init() })
}

fn entry(zip: &mut ZipArchive<File>, name: &str, max: usize) -> Result<Vec<u8>, String> {
    let item = zip.by_name(name).map_err(message)?;
    if item.size() > max as u64 {
        return Err("This file is larger than the soundboard limit.".into());
    }
    let size = item.size() as usize;
    let mut bytes = Vec::with_capacity(size);
    item.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(message)?;
    if bytes.len() != size {
        return Err("Incomplete archive entry.".into());
    }
    Ok(bytes)
}

impl Document {
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(bank) = &self.board {
            bank.validate()?;
        }
        let parent = path.parent().ok_or("Invalid export location")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(message)?;
        let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, temp.as_file_mut()));
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(1));
        // Float PCM barely compresses, and deflating it dominated save time.
        // Stored entries remain readable by every ZIP reader.
        let pcm = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let info = Manifest {
            version: 1,
            mixer: self.mixer.clone(),
            board: self.board.as_ref().map(|b| BoardInfo {
                overlap: self.overlap,
                pads: b.clips().iter().map(|c| c.name.clone()).collect(),
                settings: b.settings.clone(),
                edits: b.clips().iter().map(|c| c.settings.clone()).collect(),
            }),
        };
        if info.mixer.is_none() && info.board.is_none() {
            return Err("Choose something to export.".into());
        }
        let json = serde_json::to_vec(&info).map_err(message)?;
        if json.len() > MANIFEST_LIMIT {
            return Err("Mixer configuration is too large.".into());
        }
        zip.start_file("manifest.json", options).map_err(message)?;
        zip.write_all(&json).map_err(message)?;
        if let Some(board) = &self.board {
            for (i, clip) in board.clips().iter().enumerate() {
                zip.start_file(format!("audio/{i}.f32"), pcm)
                    .map_err(message)?;
                pcm_bytes(&clip.audio, |bytes| zip.write_all(bytes).map_err(message))?;
            }
        }
        zip.finish()
            .and_then(|mut out| out.flush().map_err(Into::into))
            .map_err(message)?;
        temp.as_file().sync_all().map_err(message)?;
        temp.persist(path).map_err(message)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(message)?;
        if file.metadata().map_err(message)?.len() > ARCHIVE_LIMIT {
            return Err("Archive exceeds 160 MiB.".into());
        }
        let mut zip = ZipArchive::new(file).map_err(message)?;
        if zip.len() > 33 {
            return Err("Too many entries in archive.".into());
        }
        let header: Manifest =
            serde_json::from_slice(&entry(&mut zip, "manifest.json", MANIFEST_LIMIT)?)
                .map_err(message)?;
        if header.version != 1
            || (header.board.is_none() && header.mixer.is_none())
            || header.mixer.as_ref().is_some_and(|m| !m.is_object())
        {
            return Err("Unsupported HYPEWave archive.".into());
        }
        if zip.len() != 1 + header.board.as_ref().map_or(0, |b| b.pads.len()) {
            return Err("Archive contents do not match its manifest.".into());
        }
        let mut document = Document {
            mixer: header.mixer,
            ..Self::default()
        };
        if let Some(info) = header.board {
            if !info.edits.is_empty() && info.edits.len() != info.pads.len() {
                return Err("Pad settings do not match the soundboard.".into());
            }
            let mut bank = Bank {
                settings: info.settings,
                ..Bank::default()
            };
            let mut remaining = MAX_FRAMES;
            for (i, name) in info.pads.into_iter().enumerate() {
                if name.len() > 1024 {
                    return Err("Pad name is too long.".into());
                }
                let item = zip.by_name(&format!("audio/{i}.f32")).map_err(message)?;
                let max = remaining.min(MAX_CLIP_FRAMES) * 8;
                if item.size() > max as u64 {
                    return Err("This file is larger than the soundboard limit.".into());
                }
                let size = item.size() as usize;
                if size == 0 || !size.is_multiple_of(8) {
                    return Err("Damaged soundboard audio.".into());
                }
                let audio = read_pcm(item, size / 8)?;
                remaining -= audio.len();
                bank.next += 1;
                let mut clip = Clip::from_audio(bank.next, name, audio);
                if let Some(settings) = info.edits.get(i) {
                    clip.settings = settings.clone();
                }
                bank.clips.push(clip);
            }
            bank.validate()?;
            document.board = Some(bank);
            document.overlap = info.overlap;
        }
        Ok(document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn board() -> Bank {
        let mut b = Bank::default();
        b.clips
            .push(Clip::new(1, "Bell 🔔".into(), vec![[0.2, -0.3]; 4800]));
        b.next = 1;
        b
    }
    #[test]
    fn edited_board_is_lossless_and_old_boards_still_load() {
        use crate::board::{Category, PlaybackMode};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("portable.hypewave");
        let mut bank = board();
        bank.settings.volume = 0.6;
        bank.settings.categories.push(Category {
            name: "Bells".into(),
            collapsed: true,
        });
        bank.clips[0].settings = PadSettings {
            mode: PlaybackMode::Loop,
            volume: 0.8,
            start: 0.25,
            end: 0.75,
            fade_in: 0.1,
            fade_out: 0.2,
            color: 2,
            emoji: "🔔".into(),
            hotkey: Some("Ctrl+F5".into()),
            category: Some("Bells".into()),
        };
        Document {
            board: Some(bank.clone()),
            ..Document::default()
        }
        .save(&path)
        .unwrap();
        let loaded = Document::load(&path).unwrap().board.unwrap();
        assert_eq!(loaded.settings, bank.settings);
        assert_eq!(loaded.clips[0].settings, bank.clips[0].settings);
        assert_eq!(loaded.clips[0].audio, bank.clips[0].audio);
        assert_eq!(loaded.clips[0].waveform, bank.clips[0].waveform);
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"version":1,"board":{"overlap":true,"pads":["Tone"]}}"#)
            .unwrap();
        zip.start_file("audio/0.f32", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&[0; 8]).unwrap();
        zip.finish().unwrap();
        let legacy = Document::load(&path).unwrap().board.unwrap();
        assert_eq!(legacy.settings, BoardSettings::default());
        assert_eq!(legacy.clips[0].settings, PadSettings::default());
    }
    #[test]
    fn boards_only_mixer_only_and_combined_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("portable.hypewave");
        for (mix, sound) in [(false, true), (true, false), (true, true)] {
            let doc = Document {
                mixer: mix.then(|| serde_json::json!({"private":"My mic"})),
                board: sound.then(board),
                overlap: true,
            };
            doc.save(&path).unwrap();
            let loaded = Document::load(&path).unwrap();
            assert_eq!(doc.mixer, loaded.mixer);
            assert_eq!(loaded.board.is_some(), sound);
            if let Some(bank) = loaded.board {
                assert_eq!(
                    bank.clips[0].audio,
                    doc.board.as_ref().unwrap().clips[0].audio
                );
                assert_eq!(bank.clips[0].name, "Bell 🔔");
                assert!(loaded.overlap);
            }
            let mut zip = ZipArchive::new(File::open(&path).unwrap()).unwrap();
            let manifest =
                String::from_utf8(entry(&mut zip, "manifest.json", 2048).unwrap()).unwrap();
            assert_eq!(manifest.contains("My mic"), mix);
            assert_eq!(manifest.contains("Bell"), sound);
        }
    }
    #[test]
    fn corrupt_or_oversize_input_does_not_overwrite_previous_board() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.hypewave");
        let mut dest = board();
        let mut doc = Document {
            board: Some(dest.clone()),
            ..Default::default()
        };
        doc.save(&path).unwrap();
        doc.mixer = Some(serde_json::json!({"oversized":"x".repeat(MANIFEST_LIMIT)}));
        assert!(doc.save(&path).is_err());
        assert_eq!(Document::load(&path).unwrap().board.unwrap().clips.len(), 1);
        let mut extra = board();
        extra.clips.resize(32, extra.clips[0].clone());
        assert!(dest.append(&extra).is_err());
        assert_eq!(dest.clips.len(), 1);
        std::fs::write(&path, b"bad").unwrap();
        assert!(Document::load(&path).is_err());
    }
}
