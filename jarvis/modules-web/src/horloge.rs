//! Dates et heures « naïves » (heure locale, sans fuseau) : l'équivalent du petit bout de `datetime` que
//! les modules Python utilisent (rappels, annonces, Pronote). Sans dépendance.

use jarvis_registre::temps;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dt {
    pub annee: i64,
    pub mois: i64,
    pub jour: i64,
    pub heure: i64,
    pub minute: i64,
    pub seconde: i64,
}

fn jours_depuis_epoch(a: i64, m: i64, j: i64) -> i64 {
    let a = if m <= 2 { a - 1 } else { a };
    let era = a.div_euclid(400);
    let yoe = a - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + j - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn bissextile(a: i64) -> bool {
    (a % 4 == 0 && a % 100 != 0) || a % 400 == 0
}

pub fn jours_du_mois(a: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => if bissextile(a) { 29 } else { 28 },
    }
}

impl Dt {
    pub fn maintenant() -> Dt {
        let t = temps::maintenant();
        Dt { annee: t.annee as i64, mois: t.mois as i64, jour: t.jour as i64, heure: t.heure as i64, minute: t.minute as i64, seconde: t.seconde as i64 }
    }

    pub fn valide(&self) -> bool {
        (1..=12).contains(&self.mois) && self.jour >= 1 && self.jour <= jours_du_mois(self.annee, self.mois)
            && (0..24).contains(&self.heure) && (0..60).contains(&self.minute) && (0..60).contains(&self.seconde)
            && (1..=9999).contains(&self.annee)
    }

    /// Secondes depuis 1970 (en « heure locale naïve »).
    pub fn secondes(&self) -> i64 {
        jours_depuis_epoch(self.annee, self.mois, self.jour) * 86400 + self.heure * 3600 + self.minute * 60 + self.seconde
    }

    pub fn depuis_secondes(s: i64) -> Dt {
        let j = s.div_euclid(86400);
        let r = s.rem_euclid(86400);
        let (annee, mois, jour) = civil(j);
        Dt { annee, mois, jour, heure: r / 3600, minute: (r % 3600) / 60, seconde: r % 60 }
    }

    pub fn ajouter(&self, secondes: i64) -> Dt {
        Dt::depuis_secondes(self.secondes() + secondes)
    }

    /// 0 = lundi … 6 = dimanche.
    pub fn jour_semaine(&self) -> i64 {
        (jours_depuis_epoch(self.annee, self.mois, self.jour) + 3).rem_euclid(7)
    }

    pub fn date_iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.annee, self.mois, self.jour)
    }

    pub fn memes_jour(&self, autre: &Dt) -> bool {
        (self.annee, self.mois, self.jour) == (autre.annee, autre.mois, autre.jour)
    }

    /// `strftime("%Y-%m-%d %H:%M")`
    pub fn format_minute(&self) -> String {
        format!("{:04}-{:02}-{:02} {:02}:{:02}", self.annee, self.mois, self.jour, self.heure, self.minute)
    }
}

/// Un « strptime » : `motif` avec Y m d H M S (les autres caractères doivent correspondre tels quels). Comme Python,
/// les nombres peuvent avoir un ou deux chiffres (quatre pour l'année) ; tout le texte doit être consommé.
pub fn strptime(texte: &str, motif: &str) -> Option<Dt> {
    let t: Vec<char> = texte.chars().collect();
    let mut i = 0;
    let (mut a, mut mo, mut j, mut h, mut mi, mut s) = (1900, 1, 1, 0, 0, 0);
    let mut it = motif.chars();
    while let Some(c) = it.next() {
        if matches!(c, 'Y' | 'm' | 'd' | 'H' | 'M' | 'S') {
            let max = if c == 'Y' { 4 } else { 2 };
            let debut = i;
            while i < t.len() && i - debut < max && t[i].is_ascii_digit() {
                i += 1;
            }
            if i == debut || (c == 'Y' && i - debut != 4) {
                return None;
            }
            let v: i64 = t[debut..i].iter().collect::<String>().parse().ok()?;
            match c {
                'Y' => a = v,
                'm' => mo = v,
                'd' => j = v,
                'H' => h = v,
                'M' => mi = v,
                _ => s = v,
            }
        } else {
            if t.get(i) != Some(&c) {
                return None;
            }
            i += 1;
        }
    }
    if i != t.len() {
        return None;
    }
    let d = Dt { annee: a, mois: mo, jour: j, heure: h, minute: mi, seconde: s };
    d.valide().then_some(d)
}

/// Les `n` premiers caractères (`texte[:n]` en Python).
pub fn debut(texte: &str, n: usize) -> String {
    texte.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendrier() {
        let d = Dt { annee: 2026, mois: 11, jour: 28, heure: 10, minute: 5, seconde: 0 };
        assert_eq!(d.jour_semaine(), 5); // samedi
        assert_eq!(d.ajouter(86400 * 3).date_iso(), "2026-12-01");
        assert_eq!(Dt::depuis_secondes(d.secondes()), d);
        assert_eq!(Dt { annee: 2024, mois: 3, jour: 1, heure: 0, minute: 0, seconde: 0 }.ajouter(-1).date_iso(), "2024-02-29");
        assert_eq!(d.format_minute(), "2026-11-28 10:05");
    }

    #[test]
    fn lecture() {
        assert_eq!(strptime("2026-11-16 18:00", "Y-m-d H:M").unwrap().heure, 18);
        assert_eq!(strptime("2026-1-5 8:5", "Y-m-d H:M").unwrap().jour, 5);
        assert!(strptime("2026-13-16 18:00", "Y-m-d H:M").is_none());
        assert!(strptime("2026-11-16 18:00x", "Y-m-d H:M").is_none());
        assert!(strptime("26-11-16 18:00", "Y-m-d H:M").is_none());
    }
}
