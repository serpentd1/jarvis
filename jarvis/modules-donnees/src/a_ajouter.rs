//! `modules/a_ajouter.py` : chaque demande que Jarvis n'a pas su faire est ecrite, avec sa reponse exacte, dans
//! `a-ajouter.txt` (a cote de config.toml). Meme fichier, meme format que le Python.

use crate::util::{self, ecrire_texte, lignes, lire_texte, tronquer};
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel, masquer_codes, normaliser};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

const ENTETE: &str = "# Ce que Jarvis n'a pas su faire : ta demande, puis sa réponse exacte.\n\
# Pour le lui apprendre, dis à Claude : « regarde a-ajouter.txt de Jarvis et ajoute ce qui manque ».\n\
# Une ligne réglée peut être effacée (par Claude ou par toi). Jarvis ne réécrit pas une demande déjà notée :\n\
# il augmente juste son nombre de fois.\n";

#[derive(Debug, Clone, PartialEq)]
pub struct Demande {
    pub date: String,
    pub fois: String,
    pub demande: String,
    pub reponse: String,
}

fn re_ligne() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(?P<date>\S+ \S+) · (?P<fois>\d+) fois · « (?P<demande>.*?) » → « (?P<reponse>.*) »$").unwrap())
}

fn re_impossible() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"\b(?:je ne sais pas encore|je ne sais pas (?:le )?faire|je ne peux pas|je n'ai pas (?:acces|d'outil|la possibilite|le moyen|les moyens|la capacite)|je ne suis pas (?:capable|en mesure)|aucun outil|impossible pour moi|je n'arrive pas a)",
        )
        .unwrap()
    })
}

fn re_demande_de_noter() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"\b(?:note|ecris|mets|ajoute)(?: le| la| ca)?\b.*\b(?:(?:ne )?(?:sais|peux) pas faire|a ajouter|a apprendre|fichier texte|liste)\b").unwrap()
    })
}

fn espaces_simples(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn propre(texte: &str, taille: usize) -> String {
    tronquer(&espaces_simples(&masquer_codes(texte, "(code masqué)")), taille).replace(" » → « ", " » -> « ")
}

/// Une valeur JSON lue comme un nombre de fois (entier ou texte).
fn fois_de(v: &Value) -> String {
    match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => "1".into(),
    }
}

/// Les demandes notees, de la plus ancienne a la plus recente.
pub fn lire(fichier: &std::path::Path) -> Vec<Demande> {
    let Ok(texte) = lire_texte(fichier) else { return Vec::new() };
    lignes(&texte)
        .iter()
        .filter_map(|l| re_ligne().captures(l))
        .map(|c| Demande { date: c["date"].into(), fois: c["fois"].into(), demande: c["demande"].into(), reponse: c["reponse"].into() })
        .collect()
}

fn ecrire(fichier: &std::path::Path, demandes: &[Demande]) {
    let corps: String = demandes.iter().map(|d| format!("{} · {} fois · « {} » → « {} »\n", d.date, d.fois, d.demande, d.reponse)).collect();
    let _ = ecrire_texte(fichier, &format!("{ENTETE}\n{corps}"));
}

struct Etat {
    fichier: PathBuf,
    verrou: Mutex<()>,
    derniere: Mutex<(String, String)>,
}

impl Etat {
    fn retenir_echange(&self, question: &str, reponse: &str) {
        if !question.is_empty() && !re_demande_de_noter().is_match(&normaliser(question)) {
            *self.derniere.lock().unwrap() = (question.to_string(), reponse.to_string());
        }
    }

    fn noter(&self, question: &str, reponse: &str, force: bool) {
        if question.is_empty() || !(force || re_impossible().is_match(&normaliser(reponse))) {
            return;
        }
        let maintenant = util::date_heure();
        let cle = normaliser(question);
        let _g = self.verrou.lock().unwrap_or_else(|e| e.into_inner());
        let mut demandes = lire(&self.fichier);
        match demandes.iter_mut().find(|d| normaliser(&d.demande) == cle) {
            Some(d) => {
                d.date = maintenant;
                d.fois = (d.fois.parse::<u64>().unwrap_or(0) + 1).to_string();
                d.reponse = propre(reponse, 600);
            }
            None => demandes.push(Demande { date: maintenant, fois: "1".into(), demande: propre(question, 300), reponse: propre(reponse, 600) }),
        }
        let debut = demandes.len().saturating_sub(300);
        ecrire(&self.fichier, &demandes[debut..]);
    }
}

/// Une seule fois : recopie l'ancienne liste (a_ajouter.json dans AppData) dans le fichier texte.
fn reprendre_ancienne_liste(ctx: &Ctx, fichier: &std::path::Path) {
    if fichier.exists() {
        return;
    }
    let anciennes = ctx.stockage("a_ajouter", json!({"demandes": []})).lire();
    let anciennes = anciennes["demandes"].as_array().cloned().unwrap_or_default();
    let demandes: Vec<Demande> = anciennes
        .iter()
        .filter(|x| x.get("demande").is_some_and(util::vrai))
        .map(|x| {
            let date = util::py_str(x.get("derniere").unwrap_or(&json!(""))).replace('T', " ");
            Demande {
                date: if date.is_empty() { "?".into() } else { date },
                fois: x.get("fois").map_or("1".into(), fois_de),
                demande: propre(&util::py_str(&x["demande"]), 300),
                reponse: propre(&util::py_str(x.get("reponse").unwrap_or(&json!(""))), 600),
            }
        })
        .collect();
    ecrire(fichier, &demandes);
}

pub struct AAjouter;

impl Module for AAjouter {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let etat = Arc::new(Etat { fichier: ctx.dossier_jarvis().join("a-ajouter.txt"), verrou: Mutex::new(()), derniere: Mutex::new((String::new(), String::new())) });
        if !ctx.simulation() {
            reprendre_ancienne_liste(&ctx, &etat.fichier);
            let e = etat.clone();
            reg.apres_echange(move |q, r| e.noter(q, r, false));
            let e = etat.clone();
            reg.apres_echange(move |q, r| e.retenir_echange(q, r));
        }

        let e = etat.clone();
        reg.outil("choses_a_ajouter", "Dit ce que Jarvis n'a pas su faire récemment (noté pour l'ajouter plus tard).", vec![], &[], move |_| {
            let demandes = lire(&e.fichier);
            if demandes.is_empty() {
                return Resultat::dire("Pour l'instant, je n'ai rien noté qui me manque.");
            }
            let s = if demandes.len() > 1 { "s" } else { "" };
            let derniers: Vec<&str> = demandes.iter().rev().take(5).map(|d| d.demande.as_str()).collect();
            Resultat::dire(format!(
                "J'ai noté {} demande{s} qui me manque{} encore. Les dernières : {}.",
                demandes.len(),
                if s.is_empty() { "" } else { "nt" },
                derniers.join(" ; ")
            ))
        });

        let e = etat.clone();
        let ctx2 = ctx.clone();
        reg.outil(
            "noter_a_ajouter",
            "Note dans a-ajouter.txt une demande que Jarvis ne sait pas encore faire, pour qu'elle soit ajoutée plus tard. Sans demande : la dernière question de l'utilisateur.",
            vec![("demande", Param::texte("ce que l'utilisateur voulait faire (facultatif)"))],
            &[],
            move |a| {
                let (derniere_q, derniere_r) = e.derniere.lock().unwrap().clone();
                let saisie = a.texte("demande").unwrap_or_default();
                let demande = if saisie.trim().is_empty() { derniere_q.clone() } else { saisie.trim().to_string() };
                if demande.is_empty() {
                    return Resultat::echec("Dis-moi ce que je dois noter.");
                }
                if !ctx2.simulation() {
                    let reponse = if demande == derniere_q { derniere_r } else { "(noté à la demande)".to_string() };
                    e.noter(&demande, &reponse, true);
                }
                Resultat::dire(format!("C'est noté dans la liste de ce que je dois apprendre : « {} ».", tronquer(&demande, 120)))
            },
        );
        reg.regle(
            r"^(?:ok |alors |vas y )?(?:note|ecris|mets|ajoute)(?: le| la| ca| moi ca| le moi)? (?:dans|sur) (?:ta |la |le |un |une )?(?:liste|fichier|truc|chose)?.*(?:(?:ne )?(?:sais|peux) pas (?:encore )?faire|a ajouter|a apprendre)$",
            19,
            |_, _| Some(vec![appel("noter_a_ajouter", json!({}))]),
        );
        reg.regle(
            r"^(?:qu'est ce que|quelles sont les choses que|dis moi ce que) tu ne (?:sais|peux) pas (?:encore )?faire$",
            20,
            |_, _| Some(vec![appel("choses_a_ajouter", json!({}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn note_compte_et_relit() {
        let (ctx, d, _) = ctx_tmp("a_ajouter");
        // ancienne liste (a_ajouter.json dans les donnees) reprise une seule fois
        std::fs::create_dir_all(d.join("appdata/donnees")).unwrap();
        std::fs::write(d.join("appdata/donnees/a_ajouter.json"), r#"{"demandes":[{"demande":"allume la lampe","reponse":"je ne sais pas encore","fois":2,"derniere":"2026-11-01T10:00"}]}"#).unwrap();
        let mut reg = Registre::new(ctx.clone());
        AAjouter.installer(&mut reg);
        let f = d.join("a-ajouter.txt");
        let brut = std::fs::read_to_string(&f).unwrap();
        assert!(brut.starts_with("# Ce que Jarvis n'a pas su faire"));
        assert!(brut.contains("2026-11-01 10:00 · 2 fois · « allume la lampe » → « je ne sais pas encore »\r\n"));

        let e = Etat { fichier: f.clone(), verrou: Mutex::new(()), derniere: Mutex::new(Default::default()) };
        e.noter("Fais le café", "Je ne sais pas encore faire ça.", false);
        e.noter("Fais le café !", "Je n'ai pas d'outil pour ça, code 482913", false); // meme demande normalisee
        e.noter("Quelle heure ?", "Il est 14 heures.", false); // pas un « impossible »
        let l = lire(&f);
        assert_eq!(l.len(), 2);
        assert_eq!((l[1].demande.as_str(), l[1].fois.as_str()), ("Fais le café", "2"));
        assert!(l[1].reponse.contains("(code masqué)"));

        let r = reg.executer("choses_a_ajouter", json!({}));
        assert_eq!(r.dire, "J'ai noté 2 demandes qui me manquent encore. Les dernières : Fais le café ; allume la lampe.");
        e.retenir_echange("Quelle chose ?", "Euh");
        assert_eq!(e.derniere.lock().unwrap().0, "Quelle chose ?");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn outil_et_regles() {
        let (ctx, d, _) = ctx_tmp("a_ajouter2");
        let mut reg = Registre::new(ctx);
        AAjouter.installer(&mut reg);
        assert_eq!(reg.executer("noter_a_ajouter", json!({})).dire, "Dis-moi ce que je dois noter.");
        let r = reg.executer("noter_a_ajouter", json!({"demande": "ouvre le garage"}));
        assert_eq!(r.dire, "C'est noté dans la liste de ce que je dois apprendre : « ouvre le garage ».");
        assert_eq!(lire(&d.join("a-ajouter.txt"))[0].reponse, "(noté à la demande)");
        let Avant::Appels { appels, priorite } = reg.avant("Note ça dans la liste de ce que tu ne sais pas faire") else { panic!() };
        assert_eq!((appels[0].0.as_str(), priorite), ("noter_a_ajouter", 19));
        let Avant::Appels { appels, priorite } = reg.avant("Qu'est-ce que tu ne sais pas faire ?") else { panic!() };
        assert_eq!((appels[0].0.as_str(), priorite), ("choses_a_ajouter", 20));
        let _ = std::fs::remove_dir_all(d);
    }
}
