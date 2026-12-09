//! Niveau de réflexion (à la Claude Code) : Auto / Bas / Moyen / Haut / Max, traduit ensuite pour chaque fournisseur
//! (voir `fournisseurs.rs`). Auto = règle simple selon la longueur et la complexité de la question.

use crate::pont_jarvis::sans_accents;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Niveau {
    Auto,
    Bas,
    Moyen,
    Haut,
    Max,
}

pub const TOUS: [Niveau; 5] = [Niveau::Auto, Niveau::Bas, Niveau::Moyen, Niveau::Haut, Niveau::Max];

impl Niveau {
    pub fn id(self) -> &'static str {
        match self {
            Niveau::Auto => "auto",
            Niveau::Bas => "bas",
            Niveau::Moyen => "moyen",
            Niveau::Haut => "haut",
            Niveau::Max => "max",
        }
    }
    pub fn libelle(self) -> &'static str {
        match self {
            Niveau::Auto => "Auto",
            Niveau::Bas => "Bas",
            Niveau::Moyen => "Moyen",
            Niveau::Haut => "Haut",
            Niveau::Max => "Max",
        }
    }
    pub fn depuis(s: &str) -> Niveau {
        match sans_accents(&s.trim().to_lowercase()).as_str() {
            "bas" | "low" | "off" => Niveau::Bas,
            "moyen" | "medium" | "mid" => Niveau::Moyen,
            "haut" | "high" => Niveau::Haut,
            "max" | "maximum" => Niveau::Max,
            _ => Niveau::Auto,
        }
    }

    /// Le niveau réellement appliqué : Auto est résolu d'après la question ; le mode rapide impose Bas.
    pub fn effectif(self, question: &str, rapide: bool) -> Niveau {
        if rapide {
            return Niveau::Bas;
        }
        if self != Niveau::Auto {
            return self;
        }
        let q = sans_accents(&question.to_lowercase());
        let n = q.chars().count();
        let dur = ["pourquoi", "analyse", "compare", "code", "debug", "bug", "explique", "plan", "etape", "algorithme", "demonstr", "calcul", "optimis", "architecture"];
        if n > 1500 || (n > 200 && dur.iter().any(|m| q.contains(m))) {
            Niveau::Haut
        } else if n > 400 || dur.iter().any(|m| q.contains(m)) {
            Niveau::Moyen
        } else {
            Niveau::Bas
        }
    }

    /// Anthropic : budget_tokens de « thinking » (0 = pas de réflexion).
    pub fn budget_anthropic(self) -> u32 {
        match self {
            Niveau::Auto | Niveau::Bas => 0,
            Niveau::Moyen => 4_000,
            Niveau::Haut => 10_000,
            Niveau::Max => 32_000,
        }
    }
    /// OpenAI et compatibles : reasoning_effort.
    pub fn effort(self) -> &'static str {
        match self {
            Niveau::Auto | Niveau::Bas => "low",
            Niveau::Moyen => "medium",
            Niveau::Haut | Niveau::Max => "high",
        }
    }
    /// Gemini : thinkingBudget.
    pub fn budget_gemini(self) -> i32 {
        match self {
            Niveau::Auto | Niveau::Bas => 0,
            Niveau::Moyen => 8_192,
            Niveau::Haut => 24_576,
            Niveau::Max => 32_768,
        }
    }
    pub fn suivant(self) -> Niveau {
        let i = TOUS.iter().position(|n| *n == self).unwrap_or(0);
        TOUS[(i + 1) % TOUS.len()]
    }
}

/// Sépare un flux de texte en « réflexion » (entre <think>…</think> ou <thought>…</thought>) et « réponse ».
#[derive(Default)]
pub struct Separateur {
    dans: bool,
    reste: String,
}

pub enum Morceau {
    Texte(String),
    Reflexion(String),
}

impl Separateur {
    pub fn pousser(&mut self, s: &str) -> Vec<Morceau> {
        self.reste.push_str(s);
        let mut out = Vec::new();
        loop {
            let (ouvrants, fermants) = (["<think>", "<thought>"], ["</think>", "</thought>"]);
            let balises: &[&str] = if self.dans { &fermants } else { &ouvrants };
            let trouve = balises.iter().filter_map(|b| self.reste.find(b).map(|i| (i, b.len()))).min();
            if let Some((i, len)) = trouve {
                let avant: String = self.reste[..i].to_string();
                if !avant.is_empty() {
                    out.push(if self.dans { Morceau::Reflexion(avant) } else { Morceau::Texte(avant) });
                }
                self.reste = self.reste[i + len..].to_string();
                self.dans = !self.dans;
                continue;
            }
            // une balise peut être coupée en deux morceaux : on garde la fin qui pourrait en être le début
            let garder = (1..=10.min(self.reste.len()))
                .rev()
                .filter(|k| self.reste.is_char_boundary(self.reste.len() - k))
                .find(|k| balises.iter().any(|b| b.starts_with(&self.reste[self.reste.len() - k..])))
                .unwrap_or(0);
            let coupe = self.reste.len() - garder;
            let sortie: String = self.reste[..coupe].to_string();
            self.reste = self.reste[coupe..].to_string();
            if !sortie.is_empty() {
                out.push(if self.dans { Morceau::Reflexion(sortie) } else { Morceau::Texte(sortie) });
            }
            return out;
        }
    }

    /// Fin du flux : ce qui restait en attente.
    pub fn vider(&mut self) -> Vec<Morceau> {
        let r = std::mem::take(&mut self.reste);
        if r.is_empty() { vec![] } else if self.dans { vec![Morceau::Reflexion(r)] } else { vec![Morceau::Texte(r)] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separe_les_balises_coupees() {
        let mut s = Separateur::default();
        let mut texte = String::new();
        let mut pensee = String::new();
        for m in ["<thi", "nk>hmm ", "bon</thi", "nk>Salut ", "toi"] {
            for x in s.pousser(m) {
                match x {
                    Morceau::Texte(t) => texte += &t,
                    Morceau::Reflexion(t) => pensee += &t,
                }
            }
        }
        for x in s.vider() {
            if let Morceau::Texte(t) = x {
                texte += &t;
            }
        }
        assert_eq!(pensee, "hmm bon");
        assert_eq!(texte, "Salut toi");
    }
}
