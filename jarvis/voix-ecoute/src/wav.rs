//! Lecture minimale de fichiers WAV (PCM 8/16/24/32 bits, flottant 32 bits) -> mono 16 kHz i16.
use crate::resample::Reechantillonneur;
use std::path::Path;

pub fn lire_wav_16k(chemin: &Path) -> Result<Vec<i16>, String> {
    let o = std::fs::read(chemin).map_err(|e| format!("{} : {}", chemin.display(), e))?;
    if o.len() < 12 || &o[0..4] != b"RIFF" || &o[8..12] != b"WAVE" {
        return Err("ce n'est pas un fichier WAV".into());
    }
    let (mut fmt, mut donnees): (Option<(u16, u16, u32, u16)>, Option<&[u8]>) = (None, None);
    let mut i = 12;
    while i + 8 <= o.len() {
        let id = &o[i..i + 4];
        let taille = u32::from_le_bytes([o[i + 4], o[i + 5], o[i + 6], o[i + 7]]) as usize;
        let debut = i + 8;
        let fin = (debut + taille).min(o.len());
        if id == b"fmt " && fin - debut >= 16 {
            let c = &o[debut..fin];
            let mut tag = u16::from_le_bytes([c[0], c[1]]);
            let canaux = u16::from_le_bytes([c[2], c[3]]);
            let freq = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
            let bits = u16::from_le_bytes([c[14], c[15]]);
            if tag == 0xFFFE && c.len() >= 26 {
                tag = u16::from_le_bytes([c[24], c[25]]);
            }
            fmt = Some((tag, canaux, freq, bits));
        } else if id == b"data" {
            donnees = Some(&o[debut..fin]);
        }
        i = debut + taille + (taille & 1);
    }
    let (tag, canaux, freq, bits) = fmt.ok_or("WAV sans bloc fmt")?;
    let d = donnees.ok_or("WAV sans donnees")?;
    let canaux = canaux.max(1) as usize;
    let octets = (bits / 8) as usize;
    if octets == 0 || (tag != 1 && tag != 3) {
        return Err(format!("format WAV non gere (tag {tag}, {bits} bits)"));
    }
    let echantillon = |b: &[u8]| -> f32 {
        match (tag, octets) {
            (1, 1) => (b[0] as f32 - 128.0) / 128.0,
            (1, 2) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            (1, 3) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8388608.0,
            (1, 4) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2147483648.0,
            (3, 4) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            _ => 0.0,
        }
    };
    if !matches!((tag, octets), (1, 1..=4) | (3, 4)) {
        return Err(format!("format WAV non gere (tag {tag}, {bits} bits)"));
    }
    let mut mono: Vec<f32> = Vec::with_capacity(d.len() / (octets * canaux));
    for trame in d.chunks_exact(octets * canaux) {
        let mut s = 0.0;
        for c in 0..canaux {
            s += echantillon(&trame[c * octets..(c + 1) * octets]);
        }
        mono.push(s / canaux as f32);
    }
    let mut sortie = Vec::with_capacity(mono.len() * 16000 / freq.max(1) as usize + 16);
    Reechantillonneur::nouveau(freq, 16000).traiter(&mono, &mut sortie);
    Ok(sortie)
}
