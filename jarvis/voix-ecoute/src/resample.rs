//! Reechantillonnage en flux vers 16 kHz (sinc a fenetre de Hann, table pre-calculee).
const DEMI: f64 = 8.0; // passages par zero de chaque cote
const PAS_TABLE: usize = 256;

pub struct Reechantillonneur {
    ratio: f64,  // entree / sortie
    echelle: f64, // max(ratio, 1)
    table: Vec<f32>,
    tampon: Vec<f32>,
    pos: f64,
    direct: bool,
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let a = std::f64::consts::PI * x;
        a.sin() / a
    }
}

impl Reechantillonneur {
    pub fn nouveau(freq_entree: u32, freq_sortie: u32) -> Self {
        let ratio = freq_entree as f64 / freq_sortie as f64;
        let echelle = ratio.max(1.0);
        let n = (DEMI * PAS_TABLE as f64) as usize + 2;
        // table du noyau en fonction de x = d / echelle, pour x dans [0, DEMI]
        let table = (0..n)
            .map(|i| {
                let x = i as f64 / PAS_TABLE as f64;
                let h = if x < DEMI { 0.5 + 0.5 * (std::f64::consts::PI * x / DEMI).cos() } else { 0.0 };
                (sinc(x) * h / echelle) as f32
            })
            .collect();
        Reechantillonneur { ratio, echelle, table, tampon: Vec::new(), pos: 0.0, direct: freq_entree == freq_sortie }
    }

    fn noyau(&self, d: f64) -> f32 {
        let x = d.abs() / self.echelle * PAS_TABLE as f64;
        let i = x as usize;
        if i + 1 >= self.table.len() {
            return 0.0;
        }
        let f = (x - i as f64) as f32;
        self.table[i] * (1.0 - f) + self.table[i + 1] * f
    }

    /// Ajoute des echantillons d'entree (mono, f32 dans [-1,1]) et produit des i16 16 kHz dans `sortie`.
    pub fn traiter(&mut self, entree: &[f32], sortie: &mut Vec<i16>) {
        let conv = |x: f32| (x * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
        if self.direct {
            sortie.extend(entree.iter().map(|&x| conv(x)));
            return;
        }
        self.tampon.extend_from_slice(entree);
        let large = self.echelle * DEMI;
        while self.pos + large < self.tampon.len() as f64 {
            let debut = ((self.pos - large).ceil().max(0.0)) as usize;
            let fin = ((self.pos + large).floor() as usize).min(self.tampon.len() - 1);
            let mut somme = 0.0f32;
            for n in debut..=fin {
                somme += self.tampon[n] * self.noyau(n as f64 - self.pos);
            }
            sortie.push(conv(somme));
            self.pos += self.ratio;
        }
        let jeter = ((self.pos - large).floor().max(0.0)) as usize;
        if jeter > 0 {
            self.tampon.drain(..jeter);
            self.pos -= jeter as f64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sinus_48k_vers_16k() {
        let mut r = Reechantillonneur::nouveau(48000, 16000);
        let entree: Vec<f32> = (0..48000).map(|n| (2.0 * std::f32::consts::PI * 440.0 * n as f32 / 48000.0).sin() * 0.5).collect();
        let mut sortie = Vec::new();
        for morceau in entree.chunks(480) {
            r.traiter(morceau, &mut sortie);
        }
        assert!((sortie.len() as i32 - 16000).abs() < 40, "{}", sortie.len());
        let pic = sortie[2000..14000].iter().map(|&x| x.abs()).max().unwrap();
        assert!((pic as f32 - 16384.0).abs() < 800.0, "pic {pic}");
    }
}
