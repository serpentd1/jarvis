//! Reechantillonnage en flux (interpolation cubique de Catmull-Rom, avec filtre passe-bas avant une decimation).

pub struct Reechantillonneur {
    pas: f64,
    pos: f64,
    hist: Vec<f32>,
    fir: Option<Fir>,
    identite: bool,
}

impl Reechantillonneur {
    pub fn new(de: u32, vers: u32) -> Self {
        let identite = de == vers;
        let fir = if vers < de { Some(Fir::passe_bas(0.45 * vers as f32 / de as f32, 33)) } else { None };
        Reechantillonneur { pas: de as f64 / vers as f64, pos: 1.0, hist: vec![0.0], fir, identite }
    }

    pub fn traiter(&mut self, entree: &[f32], sortie: &mut Vec<f32>) {
        if self.identite {
            sortie.extend_from_slice(entree);
            return;
        }
        match &mut self.fir {
            Some(f) => {
                let filtre: Vec<f32> = entree.iter().map(|&x| f.pousser(x)).collect();
                self.hist.extend_from_slice(&filtre);
            }
            None => self.hist.extend_from_slice(entree),
        }
        while self.pos + 2.0 < self.hist.len() as f64 {
            let i = self.pos.floor() as usize;
            let t = (self.pos - i as f64) as f32;
            let (p0, p1, p2, p3) = (self.hist[i - 1], self.hist[i], self.hist[i + 1], self.hist[i + 2]);
            let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
            let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
            let c = -0.5 * p0 + 0.5 * p2;
            sortie.push(((a * t + b) * t + c) * t + p1);
            self.pos += self.pas;
        }
        let garde = (self.pos.floor() as usize).saturating_sub(1);
        if garde > 0 {
            self.hist.drain(..garde);
            self.pos -= garde as f64;
        }
    }
}

/// Filtre a reponse impulsionnelle finie (sinc fenetre de Hamming), `coupure` en fraction de la frequence d'echantillonnage.
pub struct Fir {
    coef: Vec<f32>,
    ligne: Vec<f32>,
    i: usize,
}

impl Fir {
    pub fn passe_bas(coupure: f32, taps: usize) -> Self {
        let m = (taps - 1) as f32;
        let mut coef: Vec<f32> = (0..taps)
            .map(|n| {
                let x = n as f32 - m / 2.0;
                let sinc = if x == 0.0 { 2.0 * coupure } else { (2.0 * std::f32::consts::PI * coupure * x).sin() / (std::f32::consts::PI * x) };
                let fen = 0.54 - 0.46 * (2.0 * std::f32::consts::PI * n as f32 / m).cos();
                sinc * fen
            })
            .collect();
        let somme: f32 = coef.iter().sum();
        for c in &mut coef {
            *c /= somme;
        }
        Fir { ligne: vec![0.0; taps], coef, i: 0 }
    }

    pub fn pousser(&mut self, x: f32) -> f32 {
        let n = self.coef.len();
        self.ligne[self.i] = x;
        let mut s = 0.0;
        for k in 0..n {
            s += self.coef[k] * self.ligne[(self.i + n - k) % n];
        }
        self.i = (self.i + 1) % n;
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longueur_approx() {
        let mut r = Reechantillonneur::new(24000, 48000);
        let mut o = Vec::new();
        r.traiter(&vec![0.5; 2400], &mut o);
        assert!((o.len() as i64 - 4800).abs() < 8, "{}", o.len());
        let mut r = Reechantillonneur::new(24000, 16000);
        let mut o = Vec::new();
        r.traiter(&vec![0.5; 2400], &mut o);
        assert!((o.len() as i64 - 1600).abs() < 8, "{}", o.len());
    }
}
