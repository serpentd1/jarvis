//! Minuteurs, alarme et chronomètre : affichés et gérés par la barre (ctx.barre()). Si la barre n'est pas
//! lancée, Jarvis garde ses propres minuteurs et les annonce à voix haute. (modules/minuteurs.py)

use crate::partage::{maintenant_s, vrai};
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel, duree_en_secondes, nombre, normaliser, sans_accents};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub struct Minuteurs;

/// Un minuteur de secours : (id, nom, fin en secondes depuis 1970, drapeau d'annulation).
type Local = (u64, String, f64, Arc<AtomicBool>);

#[derive(Default)]
pub struct Locaux {
    liste: Mutex<Vec<Local>>,
    compteur: AtomicU64,
}

/// Les minuteurs de secours (`locaux` du Python), partagés avec concentration.rs.
pub fn locaux() -> &'static Locaux {
    static L: OnceLock<Locaux> = OnceLock::new();
    L.get_or_init(Locaux::default)
}

fn re(cache: &'static OnceLock<Regex>, motif: &str) -> &'static Regex {
    cache.get_or_init(|| Regex::new(motif).unwrap())
}

pub fn dire_duree(secondes: i64) -> String {
    let (h, reste) = (secondes.div_euclid(3600), secondes.rem_euclid(3600));
    let (m, s) = (reste.div_euclid(60), reste.rem_euclid(60));
    let mut morceaux = Vec::new();
    if h != 0 {
        morceaux.push(format!("{h} heure{}", if h > 1 { "s" } else { "" }));
    }
    if m != 0 {
        morceaux.push(format!("{m} minute{}", if m > 1 { "s" } else { "" }));
    }
    if s != 0 && h == 0 {
        morceaux.push(format!("{s} seconde{}", if s > 1 { "s" } else { "" }));
    }
    if morceaux.is_empty() { "0 seconde".to_string() } else { morceaux.join(" et ") }
}

/// « 7h30 », « 7 heures et demie », « sept heures quinze », « midi » -> "07:30".
pub fn heure_depuis_texte(texte: &str) -> Option<String> {
    static HM: OnceLock<Regex> = OnceLock::new();
    static MOTS: OnceLock<Regex> = OnceLock::new();
    static DEMIE: OnceLock<Regex> = OnceLock::new();
    static QUART: OnceLock<Regex> = OnceLock::new();
    static MOINS: OnceLock<Regex> = OnceLock::new();
    static SOIR: OnceLock<Regex> = OnceLock::new();
    let t = sans_accents(&texte.to_lowercase());
    if t.contains("midi") {
        return Some("12:00".into());
    }
    if t.contains("minuit") {
        return Some("00:00".into());
    }
    let (mut h, mut mn): (i64, i64);
    if let Some(m) = re(&HM, r"(\d{1,2})\s*(?:h|heures?|:)\s*(\d{1,2})?").captures(&t) {
        h = m[1].parse().ok()?;
        mn = m.get(2).map(|g| g.as_str().parse().unwrap_or(0)).unwrap_or(0);
    } else {
        let t2 = t.replace('-', " ");
        let mots: Vec<&str> = re(&MOTS, r"[a-z]+").find_iter(&t2).map(|m| m.as_str()).collect();
        let i = mots.iter().position(|x| x.starts_with("heure"))?;
        let hh = (i.saturating_sub(3)..i).find_map(|d| nombre(&mots[d..i].join(" ")))?;
        h = hh as i64;
        mn = 0;
        let mut f = (mots.len()).min(i + 3);
        while f > i + 1 {
            if let Some(n) = nombre(&mots[i + 1..f].join(" ")) {
                mn = n as i64;
                break;
            }
            f -= 1;
        }
    }
    if re(&DEMIE, r"heures? et demie|h et demie").is_match(&t) {
        mn = 30;
    } else if re(&QUART, r"et quart").is_match(&t) {
        mn = 15;
    } else if re(&MOINS, r"moins le quart").is_match(&t) {
        h = (h - 1).rem_euclid(24);
        mn = 45;
    }
    if h < 12 && re(&SOIR, r"\b(du soir|de l'apres midi|ce soir)\b").is_match(&t) {
        h += 12;
    }
    (h < 24 && mn < 60).then(|| format!("{h:02}:{mn:02}"))
}

fn contient(grand: &str, petit: &str) -> bool {
    grand.contains(petit)
}

/// `minuteur(duree_secondes, nom)`
pub fn lancer_minuteur(ctx: &Ctx, duree: f64, nom: &str) -> Resultat {
    let secondes = duree as i64;
    if secondes <= 0 || secondes > 24 * 3600 {
        return Resultat::echec("Je ne peux pas faire un minuteur de cette durée.");
    }
    let mut nom = nom.trim().to_string();
    if !nom.is_empty() && duree_en_secondes(&nom).is_some_and(|s| s != 0) {
        nom.clear(); // l'IA appelle parfois le minuteur « 10 minutes »
    }
    let dit = format!("Minuteur de {}{} lancé.", dire_duree(secondes), if nom.is_empty() { String::new() } else { format!(" pour {nom}") });
    if vrai(&ctx.barre().post("/minuteur", &json!({"secondes": secondes, "nom": nom}))) {
        return Resultat::dire(dit);
    }
    let l = locaux();
    let id = l.compteur.fetch_add(1, Ordering::SeqCst) + 1;
    let annule = Arc::new(AtomicBool::new(false));
    l.liste.lock().unwrap().push((id, nom.clone(), maintenant_s() + secondes as f64, annule.clone()));
    let ctx2 = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secondes as u64));
        if annule.load(Ordering::SeqCst) {
            return;
        }
        locaux().liste.lock().unwrap().retain(|x| x.0 != id);
        ctx2.dire(&format!("Ton minuteur{} de {} est terminé !", if nom.is_empty() { String::new() } else { format!(" {nom}") }, dire_duree(secondes)));
    });
    Resultat::dire(dit)
}

/// `annuler_minuteur(nom, tous)`
pub fn annuler_minuteur(ctx: &Ctx, nom: &str, tous: bool) -> Resultat {
    let etat = ctx.barre().get("/etat").unwrap_or_else(|| json!({}));
    let liste: Vec<Value> = etat["minuteurs"].as_array().cloned().unwrap_or_default();
    if vrai(&Some(etat["ok"].clone())) {
        if tous || liste.len() <= 1 {
            ctx.barre().post("/minuteur/annuler", &json!({"tous": true}));
            return Resultat::dire(if liste.len() > 1 { "Minuteurs annulés." } else { "Minuteur annulé." });
        }
        let n = normaliser(nom);
        let cible = liste
            .iter()
            .find(|m| !n.is_empty() && contient(&normaliser(&m["nom"].as_str().map(str::to_string).unwrap_or_else(|| if m.get("nom").is_none() { String::new() } else { m["nom"].to_string() })), &n))
            .unwrap_or(&liste[0]);
        ctx.barre().post("/minuteur/annuler", &json!({"id": cible.get("id").cloned().unwrap_or(Value::Null)}));
        let nom_cible = cible["nom"].as_str().unwrap_or("");
        return Resultat::dire(format!("Minuteur {nom_cible} annulé.").replace("  ", " "));
    }
    let n = normaliser(nom);
    let mut l = locaux().liste.lock().unwrap();
    l.retain(|(_, nm, _, annule)| {
        let cible = tous || nom.is_empty() || normaliser(nm).contains(&n);
        if cible {
            annule.store(true, Ordering::SeqCst);
        }
        !cible
    });
    Resultat::dire("C'est annulé.")
}

fn alarme(ctx: &Ctx, heure: &str, active: bool) -> Resultat {
    static FORMAT: OnceLock<Regex> = OnceLock::new();
    let hhmm = heure_depuis_texte(heure).unwrap_or_else(|| heure.to_string());
    if !re(&FORMAT, r"^\d{2}:\d{2}$").is_match(&hhmm) {
        return Resultat::echec("Je n'ai pas compris l'heure de l'alarme.");
    }
    if !vrai(&ctx.barre().post("/alarme", &json!({"heure": hhmm, "active": active}))) {
        return Resultat::echec("Il faut que la barre Givre soit lancée pour l'alarme.");
    }
    let (h, m) = hhmm.split_once(':').unwrap();
    Resultat::dire(if active {
        format!("Alarme réglée à {} heures {}.", h.parse::<i64>().unwrap_or(0), if m != "00" { m } else { "" }).replace(" .", ".")
    } else {
        "Alarme désactivée.".to_string()
    })
}

fn chrono(ctx: &Ctx, commande: &str) -> Resultat {
    let n = normaliser(commande);
    let commande = match n.as_str() {
        "start" | "lance" => "demarrer".to_string(),
        "stop" | "arrete" => "pause".to_string(),
        "reset" | "remise a zero" => "zero".to_string(),
        _ => n,
    };
    let r = ctx.barre().post("/chrono", &json!({"commande": commande}));
    if !vrai(&r) {
        return Resultat::echec("Il faut que la barre Givre soit lancée pour le chrono.");
    }
    let r = r.unwrap();
    if commande == "pause" {
        let s = r["secondes"].as_f64().unwrap_or(0.0) as i64;
        return Resultat::dire(format!("Chrono arrêté à {}.", dire_duree(s)));
    }
    Resultat::dire(match commande.as_str() {
        "demarrer" => "Chrono lancé.",
        "zero" => "Chrono remis à zéro.",
        _ => "C'est fait.",
    })
}

impl Module for Minuteurs {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let c = ctx.clone();
        reg.outil(
            "minuteur",
            "Lance un minuteur (compte à rebours).",
            vec![
                ("duree_secondes", Param::schema(json!({"type": "integer", "description": "durée en secondes (5 minutes = 300)"}))),
                ("nom", Param::texte("à quoi sert le minuteur (facultatif, ex : pâtes)")),
            ],
            &["duree_secondes"],
            move |a| match a.nombre("duree_secondes") {
                Some(d) => lancer_minuteur(&c, d, &a.texte("nom").unwrap_or_default()),
                None => Resultat::echec("Désolé, ça n'a pas marché."),
            },
        );
        let c = ctx.clone();
        reg.outil(
            "annuler_minuteur",
            "Annule un minuteur en cours (ou tous).",
            vec![("nom", Param::texte("nom du minuteur (facultatif)")), ("tous", Param::schema(json!({"type": "boolean"})))],
            &[],
            move |a| annuler_minuteur(&c, &a.texte("nom").unwrap_or_default(), a.booleen("tous").unwrap_or(false)),
        );
        let c = ctx.clone();
        reg.outil(
            "alarme",
            "Règle l'alarme (réveil) à une heure précise, ou la désactive.",
            vec![
                ("heure", Param::texte("heure au format HH:MM")),
                ("active", Param::schema(json!({"type": "boolean", "description": "false pour désactiver"}))),
            ],
            &["heure"],
            move |a| alarme(&c, &a.texte("heure").unwrap_or_default(), a.booleen("active").unwrap_or(true)),
        );
        let c = ctx.clone();
        reg.outil(
            "chrono",
            "Contrôle le chronomètre.",
            vec![("commande", Param::schema(json!({"type": "string", "enum": ["demarrer", "pause", "zero"]})))],
            &["commande"],
            move |a| chrono(&c, &a.texte("commande").unwrap_or_default()),
        );
        reg.contexte(|_q| {
            let l = locaux().liste.lock().unwrap();
            if l.is_empty() {
                return String::new();
            }
            let lignes: Vec<String> = l
                .iter()
                .map(|(_, n, fin, _)| format!("- {} : reste {}", if n.is_empty() { "sans nom" } else { n }, dire_duree((fin - maintenant_s()) as i64)))
                .collect();
            format!("Minuteurs gérés par Jarvis :\n{}", lignes.join("\n"))
        });

        // ── raccourcis sans IA ──
        reg.regle(r"\b(minuteur|timer|compte a rebours|minuterie)\b", 20, |m, texte| {
            // Python : (?!.*\b(annule|arrete|stop|supprime|enleve)\b) juste après le mot ; regex-lite n'a pas de lookahead
            static ANNULE: OnceLock<Regex> = OnceLock::new();
            static NOM: OnceLock<Regex> = OnceLock::new();
            let n = normaliser(texte);
            let fin = m.get(0).map(|g| g.end()).unwrap_or(0);
            if re(&ANNULE, r"\b(annule|arrete|stop|supprime|enleve)\b").is_match(n.get(fin..).unwrap_or("")) {
                return None;
            }
            let secondes = duree_en_secondes(texte).filter(|s| *s != 0)?;
            let mut nom = re(&NOM, r"(?i)\bpour (?:les |le |la |l'|mes |mon |ma |des |du )?([^,.!?]+?)\s*[.!?]?$")
                .captures(texte)
                .map(|g| g[1].trim().to_string())
                .unwrap_or_default();
            if !nom.is_empty() && duree_en_secondes(&nom).is_some_and(|s| s != 0) {
                nom.clear(); // « un minuteur pour 5 minutes » : ce n'est pas un nom
            }
            Some(vec![appel("minuteur", json!({"duree_secondes": secondes, "nom": nom}))])
        });
        reg.regle(r"^(?:annule|arrete|stoppe|supprime|enleve)(?: moi)? (?:le |les |mon |mes |tous les )?(?:minuteurs?|timers?)", 15, |_m, t| {
            let n = normaliser(t);
            Some(vec![appel("annuler_minuteur", json!({"tous": n.contains("tous") || n.contains("les minuteurs")}))])
        });
        reg.regle(
            r"\b(alarme|reveil|reveille)\b.*(\d|\b(?:une|deux|trois|quatre|cinq|six|sept|huit|neuf|dix|onze|douze|midi|minuit)\b)",
            20,
            |_m, texte| heure_depuis_texte(texte).map(|h| vec![appel("alarme", json!({"heure": h}))]),
        );
        reg.regle(r"^(?:lance|demarre|declenche|mets|active)(?: moi)? (?:le |un )?chrono(?:metre)?$", 15, |_m, _t| Some(vec![appel("chrono", json!({"commande": "demarrer"}))]));
        reg.regle(r"^(?:arrete|stoppe|stop|pause|mets en pause)(?: le)? chrono(?:metre)?$", 15, |_m, _t| Some(vec![appel("chrono", json!({"commande": "pause"}))]));
        reg.regle(r"^(?:remets|remet|reinitialise|remise)(?: le)? chrono(?:metre)?(?: a zero)?$", 15, |_m, _t| Some(vec![appel("chrono", json!({"commande": "zero"}))]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::partage::faux;
    use std::sync::Arc;

    fn ctx_barre(port: u16) -> (Registre, Ctx) {
        let ctx = Ctx::nouveau(
            json!({"givre": {"url": format!("http://127.0.0.1:{port}")}}),
            std::env::temp_dir().join("jarvis-web-tests"),
            std::env::temp_dir().join("jarvis-web-tests"),
            Arc::new(jarvis_registre::HoteMuet::default()),
            Arc::new(jarvis_registre::Pont::new()),
        );
        let mut reg = Registre::new(ctx.clone());
        Minuteurs.installer(&mut reg);
        (reg, ctx)
    }

    #[test]
    fn durees_et_heures() {
        assert_eq!(dire_duree(3725), "1 heure et 2 minutes");
        assert_eq!(dire_duree(90), "1 minute et 30 secondes");
        assert_eq!(dire_duree(0), "0 seconde");
        assert_eq!(heure_depuis_texte("réveille-moi à 7h30").as_deref(), Some("07:30"));
        assert_eq!(heure_depuis_texte("7 heures et demie").as_deref(), Some("07:30"));
        assert_eq!(heure_depuis_texte("sept heures quinze").as_deref(), Some("07:15"));
        assert_eq!(heure_depuis_texte("à midi").as_deref(), Some("12:00"));
        assert_eq!(heure_depuis_texte("6 heures du soir").as_deref(), Some("18:00"));
        assert_eq!(heure_depuis_texte("huit heures moins le quart").as_deref(), Some("07:45"));
        assert_eq!(heure_depuis_texte("bonjour"), None);
    }

    #[test]
    fn regles_comme_le_python() {
        let (reg, _) = ctx_barre(47839);
        let appels = |t: &str| reg.avant(t).json();
        assert_eq!(appels("Mets un minuteur de 5 minutes pour les pâtes"), json!({"appels": [["minuteur", {"duree_secondes": 300, "nom": "pâtes"}]]}));
        assert_eq!(appels("minuteur 10 minutes"), json!({"appels": [["minuteur", {"duree_secondes": 600, "nom": ""}]]}));
        assert_eq!(appels("annule le minuteur"), json!({"appels": [["annuler_minuteur", {"tous": false}]]}));
        assert_eq!(appels("annule tous les minuteurs"), json!({"appels": [["annuler_minuteur", {"tous": true}]]}));
        assert_eq!(appels("arrête le minuteur"), json!({"appels": [["annuler_minuteur", {"tous": false}]]}));
        assert_eq!(appels("règle une alarme à 7h30"), json!({"appels": [["alarme", {"heure": "07:30"}]]}));
        assert_eq!(appels("lance le chrono"), json!({"appels": [["chrono", {"commande": "demarrer"}]]}));
        assert_eq!(appels("arrête le chronomètre"), json!({"appels": [["chrono", {"commande": "pause"}]]}));
        assert_eq!(appels("remets le chrono à zéro"), json!({"appels": [["chrono", {"commande": "zero"}]]}));
        assert_eq!(appels("quelle heure est-il"), json!({}));
    }

    #[test]
    fn par_la_barre() {
        let journal = faux::demarrer(47838, |_m, chemin, _c| match chemin {
            "/etat" => json!({"ok": true, "minuteurs": [{"id": 1, "nom": "pâtes"}, {"id": 2, "nom": "four"}]}),
            "/chrono" => json!({"ok": true, "secondes": 125}),
            _ => json!({"ok": true}),
        });
        let (reg, _) = ctx_barre(47838);
        assert_eq!(reg.executer("minuteur", json!({"duree_secondes": 300, "nom": "pâtes"})).dire, "Minuteur de 5 minutes pour pâtes lancé.");
        assert_eq!(reg.executer("minuteur", json!({"duree_secondes": 300, "nom": "10 minutes"})).dire, "Minuteur de 5 minutes lancé.");
        assert!(!reg.executer("minuteur", json!({"duree_secondes": 0})).ok);
        assert_eq!(reg.executer("annuler_minuteur", json!({"nom": "four"})).dire, "Minuteur four annulé.");
        assert_eq!(reg.executer("annuler_minuteur", json!({"tous": true})).dire, "Minuteurs annulés.");
        assert_eq!(reg.executer("alarme", json!({"heure": "7h30"})).dire, "Alarme réglée à 7 heures 30.");
        assert_eq!(reg.executer("alarme", json!({"heure": "07:00"})).dire, "Alarme réglée à 7 heures.");
        assert_eq!(reg.executer("alarme", json!({"heure": "07:00", "active": false})).dire, "Alarme désactivée.");
        assert!(!reg.executer("alarme", json!({"heure": "tard"})).ok);
        assert_eq!(reg.executer("chrono", json!({"commande": "stop"})).dire, "Chrono arrêté à 2 minutes et 5 secondes.");
        assert_eq!(reg.executer("chrono", json!({"commande": "demarrer"})).dire, "Chrono lancé.");
        let j = journal.lock().unwrap();
        assert!(j.iter().any(|(m, c, b)| m == "POST" && c == "/minuteur" && *b == json!({"secondes": 300, "nom": "pâtes"})));
        assert!(j.iter().any(|(_, c, b)| c == "/minuteur/annuler" && *b == json!({"id": 2})));
        assert!(j.iter().any(|(_, c, b)| c == "/alarme" && *b == json!({"heure": "07:30", "active": true})));
    }

    #[test]
    fn minuteur_de_secours_sans_barre() {
        let (reg, ctx) = ctx_barre(47837); // personne n'écoute
        let r = reg.executer("minuteur", json!({"duree_secondes": 7200, "nom": "secours-test"}));
        assert_eq!(r.dire, "Minuteur de 2 heures pour secours-test lancé.");
        assert!(reg.contexte_texte("").contains("- secours-test : reste 1 heure et 59 minutes"));
        assert_eq!(reg.executer("annuler_minuteur", json!({"nom": "secours-test"})).dire, "C'est annulé.");
        assert!(!reg.contexte_texte("").contains("secours-test"));
        let _ = ctx;
    }
}
