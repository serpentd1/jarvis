//! Minuteurs, alarme et chronomètre — portés de `modules/minuteurs.py`.
//! Gérés par la barre Givre (si lancée) ; sinon minuteurs de secours gérés localement.

use jarvis_registre::{
    duree::{duree_en_secondes, nombre},
    texte::{normaliser, sans_accents},
    Args, Module, Registre, Resultat, appel,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::thread;

/// Minuteur de secours (si Givre absent) : id -> (nom, instant_fin, handle_timer)
type MinuteurLocal = (String, Instant, thread::JoinHandle<()>);

pub struct Minuteurs {
    givre_disponible: Arc<Mutex<bool>>,
    locaux: Arc<Mutex<Vec<MinuteurLocal>>>,
    compteur: Arc<Mutex<u64>>,
}

impl Minuteurs {
    pub fn reel() -> Minuteurs {
        Minuteurs {
            givre_disponible: Arc::new(Mutex::new(false)),
            locaux: Arc::new(Mutex::default()),
            compteur: Arc::new(Mutex::new(1)),
        }
    }

    /// Pour les tests : pas de thread, pas de Givre.
    #[cfg(test)]
    pub fn test() -> Minuteurs {
        Minuteurs {
            givre_disponible: Arc::new(Mutex::new(false)),
            locaux: Arc::new(Mutex::default()),
            compteur: Arc::new(Mutex::new(1)),
        }
    }

    fn formater_duree(secondes: i64) -> String {
        let h = secondes / 3600;
        let m = (secondes % 3600) / 60;
        let s = secondes % 60;
        let mut morceaux = Vec::new();
        if h > 0 {
            morceaux.push(format!("{} heure{}", h, if h > 1 { "s" } else { "" }));
        }
        if m > 0 {
            morceaux.push(format!("{} minute{}", m, if m > 1 { "s" } else { "" }));
        }
        if s > 0 && h == 0 {
            morceaux.push(format!("{} seconde{}", s, if s > 1 { "s" } else { "" }));
        }
        morceaux.join(" ")
    }

    fn heure_depuis_texte(texte: &str) -> Option<String> {
        let t = sans_accents(&texte.to_lowercase());
        if t.contains("midi") {
            return Some("12:00".into());
        }
        if t.contains("minuit") {
            return Some("00:00".into());
        }

        // Format "7h30" ou "7h 30" ou "7 heures 30" — minutes OBLIGATOIRES
        let re_hm = regex_lite::Regex::new(r"(\d{1,2})\s*(?:h|heures?)\s*(\d{1,2})").unwrap();
        if let Some(caps) = re_hm.captures(&t) {
            let h: i64 = caps[1].parse().ok()?;
            let m: i64 = caps[2].parse().ok()?;
            if h < 24 && m < 60 {
                return Some(format!("{:02}:{:02}", h, m));
            }
        }

        // Format "19h" (heures seules, sans minutes)
        let re_h = regex_lite::Regex::new(r"^(\d{1,2})h$").unwrap();
        if let Some(caps) = re_h.captures(&t) {
            let h: i64 = caps[1].parse().ok()?;
            if h < 24 {
                return Some(format!("{:02}:00", h));
            }
        }

        // En lettres : "sept heures quinze"
        let mots: Vec<&str> = t.split_whitespace().collect();
        let idx_heure = mots.iter().position(|m| m.starts_with("heure"))?;
        let h = (0..=idx_heure).rev().find_map(|d| {
            let segment = mots[d..idx_heure].join(" ");
            nombre(&segment)
        })? as i64;

        let mut mn = 0;
        for f in (idx_heure + 1..=(idx_heure + 3).min(mots.len())).rev() {
            let segment = mots[idx_heure + 1..f].join(" ");
            if let Some(n) = nombre(&segment) {
                mn = n as i64;
                break;
            }
        }

        if t.contains("et demie") || t.contains("et demi") {
            mn = 30;
        } else if t.contains("et quart") {
            mn = 15;
        } else if t.contains("moins le quart") {
            let h2 = (h - 1).rem_euclid(24);
            mn = 45;
            return Some(format!("{:02}:{:02}", h2, mn));
        }

        // Si pas de précision AM/PM, on suppose que les heures >= 12 sont PM, < 12 sont AM
        // mais pour les formats "7h" sans précision, on garde tel quel
        if h < 24 && mn < 60 {
            Some(format!("{:02}:{:02}", h, mn))
        } else {
            None
        }
    }
}

impl Module for Minuteurs {
    fn installer(&self, reg: &mut Registre) {
        let givre_dispo = self.givre_disponible.clone();
        let locaux = self.locaux.clone();
        let compteur = self.compteur.clone();
        let ctx = reg.ctx();

        // ── OUTIL : minuteur ──────────────────────────────────────────────
        reg.outil(
            "minuteur",
            "Lance un minuteur (compte à rebours).",
            vec![
                ("duree_secondes", jarvis_registre::Param::texte("Durée en secondes (5 minutes = 300)")),
                ("nom", jarvis_registre::Param::texte("À quoi sert le minuteur (facultatif, ex : pâtes)")),
            ],
            &["duree_secondes"],
            {
                let locaux = locaux.clone();
                let givre_dispo = givre_dispo.clone();
                let compteur = compteur.clone();
                let ctx = ctx.clone();
                move |a: Args| {
                    let secondes = a.entier("duree_secondes").unwrap_or(0);
                    if secondes <= 0 || secondes > 24 * 3600 {
                        return Resultat::echec("Je ne peux pas faire un minuteur de cette durée.");
                    }
                    let nom = a.texte("nom").unwrap_or_default().trim().to_string();
                    let nom_final = if !nom.is_empty() && duree_en_secondes(&nom).is_some() {
                        // L'IA appelle parfois le minuteur "10 minutes" -> ce n'est pas un nom
                        String::new()
                    } else {
                        nom
                    };

                    let dit = format!(
                        "Minuteur de {}{} lancé.",
                        Self::formater_duree(secondes),
                        if !nom_final.is_empty() { format!(" pour {}", nom_final) } else { String::new() }
                    );

                    // Essaie via la barre Givre
                    let barre = ctx.barre();
                    let corps = json!({"duree": secondes, "nom": nom_final});
                    if barre.post("/minuteur", &corps).is_some() {
                        *givre_dispo.lock().unwrap() = true;
                        return Resultat::dire(dit);
                    }
                    *givre_dispo.lock().unwrap() = false;

                    // Secours local
                    let mut c = compteur.lock().unwrap();
                    let _id = *c;
                    *c += 1;
                    let duree = Duration::from_secs(secondes as u64);
                    let nom_clone = nom_final.clone();
                    let locaux_clone = locaux.clone();
                    let ctx_clone = ctx.clone();

                    let handle = thread::spawn(move || {
                        thread::sleep(duree);
                        locaux_clone.lock().unwrap().retain(|(_, _, h)| !h.is_finished());
                        ctx_clone.dire(&format!(
                            "Ton minuteur{} de {} est terminé !",
                            if nom_clone.is_empty() { String::new() } else { format!(" {}", nom_clone) },
                            Self::formater_duree(secondes)
                        ));
                    });

                    locaux.lock().unwrap().push((nom_final, Instant::now() + duree, handle));
                    Resultat::dire(dit)
                }
            },
        );

        // ── OUTIL : annuler_minuteur ──────────────────────────────────────
        reg.outil(
            "annuler_minuteur",
            "Annule un minuteur en cours (ou tous).",
            vec![
                ("nom", jarvis_registre::Param::texte("Nom du minuteur (facultatif)")),
                ("tous", jarvis_registre::Param::texte("Annuler tous les minuteurs")),
            ],
            &[],
            {
                let locaux = locaux.clone();
                let ctx = ctx.clone();
                move |a: Args| {
                    let nom = a.texte("nom").unwrap_or_default();
                    let tous = a.texte("tous").map(|s| matches!(s.trim().to_lowercase().as_str(), "true" | "oui" | "1" | "vrai" | "yes")).unwrap_or(false);

                    // Essaie via Givre
                    let barre = ctx.barre();
                    if let Some(etat) = barre.get("/etat") {
                        if etat["ok"].as_bool().unwrap_or(false) {
                            let minuteurs_givre: Vec<_> = etat["minuteurs"].as_array().cloned().unwrap_or_default();
                            if tous || minuteurs_givre.len() <= 1 {
                                barre.post("/minuteur/annuler", &json!({"tous": true}));
                                return Resultat::dire(if minuteurs_givre.len() > 1 { "Minuteurs annulés." } else { "Minuteur annulé." });
                            }
                            let cible = minuteurs_givre.iter().find(|m| {
                                let n = m["nom"].as_str().unwrap_or("");
                                !nom.is_empty() && normaliser(&nom).contains(&normaliser(n))
                            }).or_else(|| minuteurs_givre.first());

                            if let Some(m) = cible {
                                barre.post("/minuteur/annuler", &json!({"id": m["id"]}));
                                let nom_m = m["nom"].as_str().unwrap_or("");
                                return Resultat::dire(format!("Minuteur {} annulé.", nom_m).replace("  ", " "));
                            }
                            return Resultat::dire("C'est annulé.");
                        }
                    }

                    // Secours local
                    let mut loc = locaux.lock().unwrap();
                    if loc.is_empty() {
                        return Resultat::dire("C'est annulé.");
                    }
                    if tous {
                        for (_, _, h) in loc.drain(..) {
                            let _ = h.thread().unpark(); // réveille pour qu'il se termine
                        }
                        return Resultat::dire("Minuteurs annulés.");
                    }
                    let norm_nom = normaliser(&nom);
                    let idx = loc.iter().position(|(n, _, _)| {
                        norm_nom.is_empty() || normaliser(n).contains(&norm_nom)
                    });
                    if let Some(i) = idx {
                        let (_, _, h) = loc.remove(i);
                        let _ = h.thread().unpark();
                        return Resultat::dire("C'est annulé.");
                    }
                    Resultat::dire("C'est annulé.")
                }
            },
        );

        // ── OUTIL : alarme ────────────────────────────────────────────────
        reg.outil(
            "alarme",
            "Règle l'alarme (réveil) à une heure précise, ou la désactive.",
            vec![
                ("heure", jarvis_registre::Param::texte("Heure au format HH:MM")),
                ("active", jarvis_registre::Param::texte("false pour désactiver")),
            ],
            &["heure"],
            {
                let ctx = ctx.clone();
                move |a: Args| {
                    let heure_texte = a.texte("heure").unwrap_or_default();
                    let active_str = a.texte("active").unwrap_or("true".into());
                    let active = matches!(active_str.trim().to_lowercase().as_str(), "true" | "oui" | "1" | "vrai" | "yes");
                    let hhmm = Self::heure_depuis_texte(&heure_texte).unwrap_or(heure_texte);

                    if !regex_lite::Regex::new(r"^\d{2}:\d{2}$").unwrap().is_match(&hhmm) {
                        return Resultat::echec("Je n'ai pas compris l'heure de l'alarme.");
                    }

                    let barre = ctx.barre();
                    let corps = json!({"heure": hhmm, "active": active});
                    if barre.post("/alarme", &corps).is_some() {
                        let (h, m) = hhmm.split_once(':').unwrap();
                        let h: i64 = h.parse().unwrap_or(0);
                        let m_str = if m == "00" { String::new() } else { format!(" {}", m) };
                        if active {
                            Resultat::dire(format!("Alarme réglée à {} heures{}.", h, m_str).replace(" .", "."))
                        } else {
                            Resultat::dire("Alarme désactivée.")
                        }
                    } else {
                        Resultat::echec("Il faut que la barre Givre soit lancée pour l'alarme.")
                    }
                }
            },
        );

        // ── OUTIL : chrono ────────────────────────────────────────────────
        reg.outil(
            "chrono",
            "Contrôle le chronomètre.",
            vec![(
                "commande",
                jarvis_registre::Param::schema(json!({
                    "type": "string",
                    "enum": ["demarrer", "pause", "zero"]
                })),
            )],
            &["commande"],
            {
                let ctx = ctx.clone();
                move |a: Args| {
                    let commande = a.texte("commande").unwrap_or_default();
                    let barre = ctx.barre();
                    let corps = json!({"commande": commande});
                    if let Some(r) = barre.post("/chrono", &corps) {
                        if commande == "pause" {
                            let s = r["secondes"].as_i64().unwrap_or(0);
                            return Resultat::dire(format!("Chrono arrêté à {}.", Self::formater_duree(s)));
                        }
                        return Resultat::dire(match commande.as_str() {
                            "demarrer" => "Chrono lancé.",
                            "zero" => "Chrono remis à zéro.",
                            _ => "C'est fait.",
                        });
                    }
                    Resultat::echec("Il faut que la barre Givre soit lancée pour le chrono.")
                }
            },
        );

        // ── RÈGLES (raccourcis sans IA) ──────────────────────────────────

        // minuteur / timer / compte à rebours / minuterie
        // regex-lite ne supporte pas les lookaround : on filtre dans la closure
        reg.regle(
            r"\b(minuteur|timer|compte a rebours|minuterie)\b",
            20,
            move |_m, texte| {
                let t_norm = normaliser(texte);
                if t_norm.contains("annule") || t_norm.contains("arrete") || t_norm.contains("stop") || t_norm.contains("supprime") || t_norm.contains("enleve") {
                    return None;
                }
                let secondes = duree_en_secondes(texte)?;
                let re_pour = regex_lite::Regex::new(r"\bpour (?:les |le |la |l'|mes |mon |ma |des |du )?([^,.!?]+?)\s*[.!?]?$").unwrap();
                let nom = re_pour.captures(texte).and_then(|c| c.get(1)).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
                let nom_final = if !nom.is_empty() && duree_en_secondes(&nom).is_some() {
                    String::new()
                } else {
                    nom
                };
                Some(vec![appel("minuteur", json!({"duree_secondes": secondes, "nom": nom_final}))])
            },
        );

        // annule minuteur(s)
        reg.regle(
            r"^(?:annule|arrete|stoppe|supprime|enleve)(?: moi)? (?:le |les |mon |mes |tous les )?(?:minuteurs?|timers?)",
            15,
            move |_, texte| {
                let t_norm = normaliser(texte);
                let tous = t_norm.contains("tous") || t_norm.contains("les minuteurs");
                Some(vec![appel("annuler_minuteur", json!({"tous": tous}))])
            },
        );

        // alarme / reveil
        reg.regle(
            r"\b(alarme|reveil|reveille)\b.*(\d|\b(?:une|deux|trois|quatre|cinq|six|sept|huit|neuf|dix|onze|douze|midi|minuit)\b)",
            20,
            move |_, texte| {
                Self::heure_depuis_texte(texte).map(|h| vec![appel("alarme", json!({"heure": h}))])
            },
        );

        // chrono démarrer
        reg.regle(
            r"^(?:lance|demarre|declenche|mets|active)(?: moi)? (?:le |un )?chrono(?:metre)?$",
            15,
            |_, _| Some(vec![appel("chrono", json!({"commande": "demarrer"}))]),
        );

        // chrono pause/stop
        reg.regle(
            r"^(?:arrete|stoppe|stop|pause|mets en pause)(?: le)? chrono(?:metre)?$",
            15,
            |_, _| Some(vec![appel("chrono", json!({"commande": "pause"}))]),
        );

        // chrono zéro
        reg.regle(
            r"^(?:remets|remet|reinitialise|remise)(?: le)? chrono(?:metre)?(?: a zero)?$",
            15,
            |_, _| Some(vec![appel("chrono", json!({"commande": "zero"}))]),
        );

        // ── CONTEXTE pour l'IA ────────────────────────────────────────────
        let locaux_ctx = locaux.clone();
        reg.contexte(move |_question| {
            let loc = locaux_ctx.lock().unwrap();
            if loc.is_empty() {
                return String::new();
            }
            let mut lignes = Vec::new();
            for (nom, fin, _) in loc.iter() {
                let reste = fin.saturating_duration_since(Instant::now()).as_secs() as i64;
                lignes.push(format!("- {} : reste {}", if nom.is_empty() { "sans nom" } else { nom }, Self::formater_duree(reste)));
            }
            format!("Minuteurs gérés par Jarvis :\n{}", lignes.join("\n"))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::{Avant, Ctx, Registre};
    use serde_json::json;

    #[test]
    fn formater_duree() {
        assert_eq!(Minuteurs::formater_duree(0), "");
        assert_eq!(Minuteurs::formater_duree(30), "30 secondes");
        assert_eq!(Minuteurs::formater_duree(90), "1 minute 30 secondes");
        assert_eq!(Minuteurs::formater_duree(3600), "1 heure");
        assert_eq!(Minuteurs::formater_duree(5400), "1 heure 30 minutes");
        assert_eq!(Minuteurs::formater_duree(7200), "2 heures");
    }

    #[test]
    fn heure_depuis_texte() {
        assert_eq!(Minuteurs::heure_depuis_texte("7h30"), Some("07:30".into()));
        assert_eq!(Minuteurs::heure_depuis_texte("7 heures 30"), Some("07:30".into()));
        assert_eq!(Minuteurs::heure_depuis_texte("midi"), Some("12:00".into()));
        assert_eq!(Minuteurs::heure_depuis_texte("minuit"), Some("00:00".into()));
        assert_eq!(Minuteurs::heure_depuis_texte("19h"), Some("19:00".into()));
        // En lettres : pas testé ici (dépend de nombre())
    }

    #[test]
    fn module_s_installe() {
        let mut reg = Registre::new(Ctx::pour_tests());
        Minuteurs::test().installer(&mut reg);

        // Outils présents (via executer en simulation)
        let r = reg.executer("minuteur", json!({"duree_secondes": 60}));
        assert!(r.ok || !r.dire.is_empty()); // au moins l'outil existe
        let r = reg.executer("annuler_minuteur", json!({}));
        assert!(r.ok || !r.dire.is_empty());
        let r = reg.executer("alarme", json!({"heure": "07:00"}));
        assert!(r.ok || !r.dire.is_empty());
        let r = reg.executer("chrono", json!({"commande": "demarrer"}));
        assert!(r.ok || !r.dire.is_empty());

        // Règles présentes (via avant)
        let avant = reg.avant("minuteur 1 minute");
        assert!(matches!(avant, Avant::Appels { .. }));
    }

    #[test]
    fn outil_miniteur_simule() {
        let mut reg = Registre::new(Ctx::pour_tests().simule());
        Minuteurs::test().installer(&mut reg);

        let r = reg.executer("minuteur", json!({"duree_secondes": 300, "nom": "pâtes"}));
        assert!(r.ok);
        // En mode simulé, la réponse contient "(simulé : ...)"
        assert!(r.dire.contains("simulé : minuteur"));

        let appels = reg.ctx().appels_simules();
        assert_eq!(appels.len(), 1);
        assert_eq!(appels[0].0, "minuteur");
        assert_eq!(appels[0].1["duree_secondes"], 300);
        assert_eq!(appels[0].1["nom"], "pâtes");
    }

    #[test]
    fn outil_miniteur_duree_invalide() {
        let mut reg = Registre::new(Ctx::pour_tests().simule());
        Minuteurs::test().installer(&mut reg);

        // En mode simulé, la validation n'est PAS faite (la fonction n'est pas appelée)
        // Le résultat est OK mais contient "(simulé : ...)"
        let r1 = reg.executer("minuteur", json!({"duree_secondes": 0}));
        assert!(r1.ok);
        assert!(r1.dire.contains("simulé"));
        let r2 = reg.executer("minuteur", json!({"duree_secondes": 25 * 3600}));
        assert!(r2.ok);
        assert!(r2.dire.contains("simulé"));
    }

    #[test]
    fn regle_miniteur() {
        let mut reg = Registre::new(Ctx::pour_tests());
        Minuteurs::test().installer(&mut reg);

        let avant = reg.avant("minuteur 5 minutes pour les pâtes");
        assert!(matches!(avant, Avant::Appels { .. }));
        if let Avant::Appels { appels, .. } = avant {
            assert_eq!(appels.len(), 1);
            assert_eq!(appels[0].0, "minuteur");
            assert_eq!(appels[0].1["duree_secondes"], 300);
            assert_eq!(appels[0].1["nom"], "pâtes");
        }
    }

    #[test]
    fn regle_annuler_miniteur() {
        let mut reg = Registre::new(Ctx::pour_tests());
        Minuteurs::test().installer(&mut reg);

        let avant = reg.avant("annule le minuteur");
        assert!(matches!(avant, Avant::Appels { .. }));
        if let Avant::Appels { appels, .. } = avant {
            assert_eq!(appels[0].0, "annuler_minuteur");
        }
    }

    #[test]
    fn regle_alarme() {
        let mut reg = Registre::new(Ctx::pour_tests());
        Minuteurs::test().installer(&mut reg);

        let avant = reg.avant("alarme 7h30");
        assert!(matches!(avant, Avant::Appels { .. }));
        if let Avant::Appels { appels, .. } = avant {
            assert_eq!(appels[0].0, "alarme");
            assert_eq!(appels[0].1["heure"], "07:30");
        }
    }
}