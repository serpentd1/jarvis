//! Ecriture d'un WAV PCM 16 bits mono.
use std::io::Write;
use std::path::Path;

pub fn ecrire(chemin: &Path, pcm: &[f32], freq: u32) -> Result<(), String> {
    let n = pcm.len() as u32 * 2;
    let mut o: Vec<u8> = Vec::with_capacity(44 + n as usize);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + n).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes()); // PCM
    o.extend_from_slice(&1u16.to_le_bytes()); // mono
    o.extend_from_slice(&freq.to_le_bytes());
    o.extend_from_slice(&(freq * 2).to_le_bytes());
    o.extend_from_slice(&2u16.to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&n.to_le_bytes());
    for &s in pcm {
        o.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    let mut f = std::fs::File::create(chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
    f.write_all(&o).map_err(|e| e.to_string())
}
