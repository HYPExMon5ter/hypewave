//! Build an original, portable three-pad demo and verify it after deleting
//! the source audio. No sound device or desktop window is opened.
use hypewave::{archive::Document, board::Bank, dsp::RATE};
use std::{f32::consts::TAU, path::PathBuf};

fn chime(notes: &[f32]) -> Vec<u8> {
    let length = ((0.44 + 0.105 * notes.len() as f32) * RATE as f32) as u32;
    let mut data = b"RIFF".to_vec();
    data.extend((36 + length * 2).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16u32.to_le_bytes());
    data.extend([1, 0, 1, 0]);
    data.extend(RATE.to_le_bytes());
    data.extend((RATE * 2).to_le_bytes());
    data.extend([2, 0, 16, 0]);
    data.extend(b"data");
    data.extend((length * 2).to_le_bytes());
    for i in 0..length {
        let t = i as f32 / RATE as f32;
        let mut value = 0.;
        for (j, hz) in notes.iter().enumerate() {
            let age = t - j as f32 * 0.105;
            if age < 0. {
                continue;
            }
            let phase = TAU * age * hz;
            let env = (age * 160.).min(1.) * (-9. * age).exp();
            value += env * (phase.sin() + 0.16 * (2.01 * phase).sin() + 0.06 * (3. * phase).sin());
        }
        let fade = ((length - i) as f32 / 960.).min(1.);
        data.extend(((value * fade * 4350.) as i16).to_le_bytes());
    }
    data
}

fn main() -> Result<(), String> {
    let dest = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("Give an output .hypewave filename")?;
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut bank = Bank::default();
    for (name, notes) in [
        ("Ready", &[523.25, 783.99][..]),
        ("Level up", &[392., 493.88, 587.33, 783.99]),
        ("Signing off", &[659.25, 493.88, 329.63]),
    ] {
        let source = temp.path().join(format!("{name}.wav"));
        std::fs::write(&source, chime(notes)).map_err(|e| e.to_string())?;
        bank.add(&source)?;
    }
    Document {
        mixer: None,
        board: Some(bank.clone()),
        overlap: true,
    }
    .save(&dest)?;
    temp.close().map_err(|e| e.to_string())?;
    let restored = Document::load(&dest)?;
    assert!(restored.mixer.is_none() && restored.overlap);
    let restored = restored.board.unwrap();
    assert_eq!(restored.clips().len(), 3);
    for (a, b) in bank.clips().iter().zip(restored.clips()) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.audio, b.audio);
        assert!(b.audio.iter().any(|sample| sample[0].abs() > 0.05));
    }
    println!("Verified three portable clips in {}", dest.display());
    Ok(())
}
