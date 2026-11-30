//! Jeton `Sec-MS-GEC` (version 2) du service Edge : portage fidele de `edge_tts/drm.py`.

use std::time::{SystemTime, UNIX_EPOCH};

pub const JETON_CLIENT: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const EPOCH_WINDOWS: f64 = 11_644_473_600.0;

const SHA_INITIAL: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];
const SHA_ETAT: [u32; 8] = [
    0xFD9FBEA2, 0x91243CE7, 0xBE499094, 0xCD2E1E0A, 0x6C006F49, 0x04BD35AB, 0xFEB0A7E4, 0x03EFFBD2,
];
const SHA_PLANNING: [u32; 14] = [
    0xEB24BF9E, 0x1558691F, 0xA0C09EE2, 0x0CFA32BA, 0xA622EE8C, 0xD1DD9491, 0xC0DD25A0, 0xF9E70AB6, 0xF0C31573,
    0x7058CE4E, 0x7188E606, 0x00E5AB33, 0xD258B060, 0x72766564,
];
const K: [u32; 64] = [
    0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4, 0xAB1C5ED5, 0xD807AA98,
    0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE, 0x9BDC06A7, 0xC19BF174, 0xE49B69C1, 0xEFBE4786,
    0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F, 0x4A7484AA, 0x5CB0A9DC, 0x76F988DA, 0x983E5152, 0xA831C66D, 0xB00327C8,
    0xBF597FC7, 0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967, 0x27B70A85, 0x2E1B2138, 0x4D2C6DFC, 0x53380D13,
    0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85, 0xA2BFE8A1, 0xA81A664B, 0xC24B8B70, 0xC76C51A3, 0xD192E819,
    0xD6990624, 0xF40E3585, 0x106AA070, 0x19A4C116, 0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A,
    0x5B9CCA4F, 0x682E6FF3, 0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7,
    0xC67178F2,
];
const SHA_AJUST: u32 = 0xC9DC06A7;
const SIGMA0_AJUST: u32 = 0x059C0B80;
const SIGMA1_AJUST: u32 = 0x000B92C0;

const CS64_COEF: [(u32, u32); 14] = [
    (0xE82E91B1, 0xB32700D0),
    (0x44DE24C6, 0x88DFF51D),
    (0x3BEB65BC, 0x29514038),
    (0xC89C5933, 0xB328CBDF),
    (0x8D1EC211, 0xD405B4D5),
    (0x314EF5D5, 0x26E55F3C),
    (0xE92491B1, 0x607801C6),
    (0xF0A5B9D5, 0x82B2C1FB),
    (0x06064CF3, 0xFA51A3DA),
    (0xDA79FA60, 0x207CC464),
    (0xBED20560, 0x3C3C74F3),
    (0x89F9C9F8, 0xD2D14B61),
    (0x35FA38C6, 0xBB04A2C1),
    (0xCB49E3C6, 0xC5626167),
];
const CS64_FACTEUR: u32 = 0x82893933;
const CS64_AJUST0: u32 = 0xF2F90B1A;
const CS64_AJUST1: u32 = 0x0B1A0000;

fn rol16(v: u32) -> u32 {
    v.rotate_left(16)
}
fn sigma0(v: u32) -> u32 {
    v.rotate_right(7) ^ v.rotate_right(18) ^ (v >> 3)
}
fn sigma1(v: u32) -> u32 {
    v.rotate_right(17) ^ v.rotate_right(19) ^ (v >> 10)
}

/// Tours SHA-256 standard a partir du tour `debut` (l'original deroule les tours, le resultat est le meme).
fn tours(etat: [u32; 8], w: &[u32; 64], debut: usize, constantes: &[u32; 64]) -> [u32; 8] {
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = etat;
    for i in debut..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = g ^ (e & (f ^ g));
        let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(constantes[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) | (c & (a | b));
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    [a, b, c, d, e, f, g, h]
}

fn etendre(w: &mut [u32; 64], depuis: usize) {
    for i in depuis..64 {
        w[i] = sigma1(w[i - 2]).wrapping_add(w[i - 7]).wrapping_add(sigma0(w[i - 15])).wrapping_add(w[i - 16]);
    }
}

fn sha_init(debut: &[u8]) -> [u32; 8] {
    let mut w = [0u32; 64];
    w[14] = ((debut[0] as u32) << 16) | ((debut[1] as u32) << 8) | debut[2] as u32;
    w[15] = u32::from_be_bytes([debut[3], debut[4], debut[5], debut[6]]);
    for i in 16..30 {
        let mut v = SHA_PLANNING[i - 16];
        // i - 2 >= 14 est toujours vrai ici
        let s1 = sigma1(w[i - 2]);
        v = v.wrapping_add(if i == 16 { s1 ^ SIGMA1_AJUST } else { s1 });
        if i - 7 >= 14 {
            v = v.wrapping_add(w[i - 7]);
        }
        if i - 15 >= 14 {
            let s0 = sigma0(w[i - 15]);
            v = v.wrapping_add(if i == 29 { s0 ^ SIGMA0_AJUST } else { s0 });
        }
        w[i] = v;
    }
    w[30] = sigma1(w[28])
        .wrapping_add(w[23])
        .wrapping_add(sigma0(w[15]))
        .wrapping_add(w[14])
        .wrapping_add(SHA_AJUST)
        .wrapping_sub(K[14]);
    etendre(&mut w, 31);
    let mut kb = K;
    kb[14] = SHA_AJUST;
    let t = tours(SHA_ETAT, &w, 14, &kb);
    let mut r = [0u32; 8];
    for i in 0..8 {
        r[i] = SHA_INITIAL[i].wrapping_add(t[i]);
    }
    r
}

fn sha_digest(data: &[u8]) -> [u8; 32] {
    let longueur = 57 + data.len();
    let mut rembourre = data[7..].to_vec();
    rembourre.push(0x80);
    let zeros = (55i64 - longueur as i64).rem_euclid(64) as usize;
    rembourre.extend(std::iter::repeat(0u8).take(zeros));
    rembourre.extend_from_slice(&((longueur as u64) * 8).to_be_bytes());
    let mut etat = sha_init(&data[..7]);
    for bloc in rembourre.chunks(64) {
        let mut w = [0u32; 64];
        for (i, m) in bloc.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([m[0], m[1], m[2], m[3]]);
        }
        etendre(&mut w, 16);
        let t = tours(etat, &w, 0, &K);
        for i in 0..8 {
            etat[i] = etat[i].wrapping_add(t[i]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&etat[i].to_be_bytes());
    }
    out
}

fn cs64(data: &[u8], digest: &[u8; 32]) -> (u32, u32) {
    let key_a = u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]) | 1;
    let key_b = u32::from_le_bytes([digest[4], digest[5], digest[6], digest[7]]) | 1;
    let facteurs = [key_a.wrapping_mul(CS64_FACTEUR), key_b.wrapping_mul(CS64_FACTEUR)];
    let mut termes: Vec<u32> = Vec::new();
    let mut decalages: Vec<u32> = Vec::new();
    for (i, (coef, dec)) in CS64_COEF.iter().enumerate() {
        termes.push(coef.wrapping_mul(facteurs[i % 2]));
        decalages.push(*dec);
    }
    let mut octets = vec![0u8];
    octets.extend_from_slice(data);
    while octets.len() % 4 != 0 {
        octets.push(0);
    }
    let mut mots: Vec<u32> = octets.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    if mots.len() % 2 == 1 {
        mots.push(0);
    }
    for (i, &mot) in mots.iter().enumerate() {
        let cle = if i % 2 == 0 { key_a } else { key_b };
        let mut terme = mot.wrapping_mul(cle);
        let mut dec = rol16(mot).wrapping_mul(if i % 2 == 0 { 0xEF0569FB } else { 0xC31713DB });
        if i == 0 {
            terme = terme.wrapping_add(CS64_AJUST0.wrapping_mul(facteurs[0]));
            dec = dec.wrapping_add(CS64_AJUST1);
        }
        termes.push(terme);
        decalages.push(dec);
    }
    let (mut swap_acc, mut swap_last, mut state, mut acc) = (0u32, 0u32, 0u32, 0u32);
    let mut i = 0;
    while i < termes.len() {
        let (x, y) = (termes[i], termes[i + 1]);
        let mut t = rol16(decalages[i].wrapping_add(x));
        let mut q = t.wrapping_mul(0x76F50F34);
        swap_acc = swap_acc.wrapping_add(rol16(q).wrapping_mul(0xC3EFEA97).wrapping_add(q));
        t = rol16(decalages[i + 1].wrapping_add(y));
        q = t.wrapping_mul(0x1881CE3C);
        swap_last = rol16(q).wrapping_mul(0x35BD1EC9).wrapping_add(q);
        swap_acc = swap_acc.wrapping_add(swap_last);

        state = state.wrapping_mul(key_a).wrapping_add(x);
        state = rol16(state).wrapping_mul(0xCF98B111);
        state = rol16(state).wrapping_mul(0x87085B9F);
        state = rol16(state).wrapping_mul(0x12CEB96D);
        state = rol16(state).wrapping_mul(0x257E1D83);
        acc = acc.wrapping_add(state);
        let mut t = state.wrapping_mul(key_b).wrapping_add(y);
        t = rol16(t).wrapping_mul(0xA27416F5);
        t = rol16(t).wrapping_mul(0xD38396FF);
        state = rol16(rol16(t).wrapping_mul(0x7C932B89)).wrapping_mul(0xBFA49F69);
        acc = acc.wrapping_add(state);
        i += 2;
    }
    (swap_last ^ state, swap_acc ^ acc)
}

fn hex_maj(octets: &[u8]) -> String {
    octets.iter().map(|b| format!("{:02X}", b)).collect()
}

/// Jeton pour un instant donne (secondes Unix, avec decalage d'horloge deja applique).
pub fn jeton_pour(secondes_unix: f64) -> String {
    let mut ticks = secondes_unix + EPOCH_WINDOWS;
    ticks -= ticks % 300.0;
    ticks *= 1e9 / 100.0;
    let donnees = format!("{:.0}{}", ticks, JETON_CLIENT).into_bytes();
    let digest = sha_digest(&donnees);
    let (a, b) = cs64(&donnees, &digest);
    let mut cs = Vec::with_capacity(8);
    cs.extend_from_slice(&a.to_le_bytes());
    cs.extend_from_slice(&b.to_le_bytes());
    format!("{}-{}", hex_maj(&cs), hex_maj(&digest))
}

/// Jeton pour maintenant, `decalage` = ecart d'horloge (secondes) a ajouter.
pub fn jeton(decalage: f64) -> String {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    jeton_pour(t + decalage)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Valeurs de reference produites par edge_tts 7.3.1 (Python) : voir tests/ref_jeton.txt
    #[test]
    fn jeton_reference() {
        let ref_txt = include_str!("../tests/ref_jeton.txt");
        let mut n = 0;
        for l in ref_txt.lines() {
            let mut it = l.split_whitespace();
            let (Some(t), Some(j)) = (it.next(), it.next()) else { continue };
            assert_eq!(jeton_pour(t.parse().unwrap()), j, "timestamp {t}");
            n += 1;
        }
        assert!(n >= 3);
    }
}
