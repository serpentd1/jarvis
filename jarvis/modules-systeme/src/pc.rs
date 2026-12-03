//! Mon PC : processeur, memoire, carte graphique, disque, et quelques commandes (verrouiller, veille, ecran…).
//! Port de `modules/pc.py`. Verrouiller, veille, redemarrer et eteindre passent par l'outil `alimentation_pc` de la
//! barre (qui pose lui-meme la question de confirmation) ; l'ecran, le gestionnaire des taches, les parametres et la
//! corbeille restent ici (la barre ne les connait pas).

use crate::barre;
use crate::machine::{Machine, MachineReelle};
use crate::util::arrondi;
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ACTIONS: [(&str, &str); 8] = [
    ("verrouiller", "Verrouiller"),
    ("ecran_off", "Éteindre l'écran"),
    ("veille", "Mettre en veille"),
    ("gestionnaire", "Gestionnaire des tâches"),
    ("parametres", "Paramètres Windows"),
    ("corbeille", "Vider la corbeille"),
    ("redemarrer", "Redémarrer"),
    ("eteindre", "Éteindre le PC"),
];
const A_CONFIRMER: [&str; 4] = ["veille", "corbeille", "redemarrer", "eteindre"];

fn libelle(action: &str) -> Option<&'static str> {
    ACTIONS.iter().find(|(k, _)| *k == action).map(|(_, v)| *v)
}

/// Les actions du PC que la barre ne fait pas.
pub trait ActionsLocales: Send + Sync {
    fn ecran_off(&self) -> bool;
    fn gestionnaire(&self) -> bool;
    fn parametres(&self) -> bool;
    fn corbeille(&self) -> bool;
    /// Verrouille la session (secours quand la barre ne repond pas).
    fn verrouiller(&self);
}

pub struct ActionsReelles;

impl ActionsLocales for ActionsReelles {
    fn ecran_off(&self) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
        unsafe { PostMessageW(0xFFFF as _, 0x0112, 0xF170, 2) != 0 }
    }
    fn gestionnaire(&self) -> bool {
        std::process::Command::new("taskmgr.exe").spawn().is_ok()
    }
    fn parametres(&self) -> bool {
        std::process::Command::new("explorer.exe").arg("ms-settings:").spawn().is_ok()
    }
    fn corbeille(&self) -> bool {
        unsafe { windows_sys::Win32::UI::Shell::SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), 0x07) >= 0 }
    }
    fn verrouiller(&self) {
        crate::systeme::verrouiller_local();
    }
}

pub struct Pc {
    machine: Arc<dyn Machine>,
    locales: Arc<dyn ActionsLocales>,
}

impl Pc {
    pub fn reel() -> Pc {
        Pc { machine: Arc::new(MachineReelle::new()), locales: Arc::new(ActionsReelles) }
    }
    pub fn avec(machine: Arc<dyn Machine>, locales: Arc<dyn ActionsLocales>) -> Pc {
        Pc { machine, locales }
    }
}

/// Resultat d'une action demandee a la barre.
enum ViaBarre {
    /// Fait (ou refuse) : `ok`.
    Fini(bool),
    /// La barre pose une question : sa reponse brute.
    Question(Value),
    Absente,
}

fn via_barre(ctx: &Ctx, action: &str, auto_confirmer: bool) -> ViaBarre {
    match barre::appeler_brut(ctx, "alimentation_pc", &json!({"action": action})) {
        None => ViaBarre::Absente,
        Some(r) => match r["confirmer"].as_u64().filter(|i| *i != 0) {
            Some(id) if auto_confirmer => ViaBarre::Fini(barre::confirmer_brut(ctx, id, true).is_some_and(|r| r["ok"].as_bool().unwrap_or(false))),
            Some(_) => ViaBarre::Question(r),
            None => ViaBarre::Fini(r["ok"].as_bool().unwrap_or(false)),
        },
    }
}

/// `faire(action)` du Python, sans confirmation (l'API de la grande application a deja demande).
fn faire(ctx: &Ctx, locales: &dyn ActionsLocales, action: &str) -> bool {
    match action {
        "verrouiller" => match via_barre(ctx, "verrouiller", true) {
            ViaBarre::Absente => {
                locales.verrouiller();
                true
            }
            ViaBarre::Fini(ok) => ok,
            ViaBarre::Question(_) => false,
        },
        "veille" | "redemarrer" | "eteindre" => matches!(via_barre(ctx, action, true), ViaBarre::Fini(true)),
        "ecran_off" => locales.ecran_off(),
        "gestionnaire" => locales.gestionnaire(),
        "parametres" => locales.parametres(),
        "corbeille" => locales.corbeille(),
        _ => false,
    }
}

fn phrase_ok(ok: bool, oui: &str) -> Resultat {
    if ok { Resultat::dire(oui) } else { Resultat::dire("Ça n'a pas marché.") }
}

impl Module for Pc {
    fn installer(&self, reg: &mut Registre) {
        let cache: Arc<Mutex<(Option<Instant>, Option<Value>)>> = Arc::new(Mutex::new((None, None)));
        let (machine, ctx, locales) = (self.machine.clone(), reg.ctx(), self.locales.clone());

        let stats = {
            let (machine, cache) = (machine.clone(), cache.clone());
            move || -> Value {
                let gpu = {
                    let mut c = cache.lock().unwrap();
                    if c.0.is_none_or(|t| t.elapsed() > Duration::from_secs(4)) {
                        *c = (Some(Instant::now()), machine.gpu());
                    }
                    c.1.clone()
                };
                let (utilisee, totale, pourcent) = machine.memoire();
                let (d_utilise, d_total) = machine.disque();
                let mut proc = machine.processus_memoire();
                proc.sort_by(|a, b| b.cmp(a)); // (memoire, nom) decroissant, comme `sort(reverse=True)`
                let actions: Map<String, Value> = ACTIONS.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
                json!({"ok": true, "cpu": machine.cpu_percent(), "coeurs": machine.coeurs(),
                    "ram_utilisee": utilisee, "ram_totale": totale, "ram_pourcent": pourcent,
                    "disque_utilise": d_utilise, "disque_total": d_total, "gpu": gpu,
                    "allume_depuis": machine.allume_depuis(),
                    "processus": proc.into_iter().take(8).map(|(r, n)| json!({"nom": n, "ram": r})).collect::<Vec<_>>(),
                    "actions": actions})
            }
        };
        let stats = Arc::new(stats);

        {
            let (stats, ctx, locales) = (stats.clone(), ctx.clone(), locales.clone());
            reg.api("pc", move |methode, p| {
                if methode == "POST" {
                    if let Some(a) = p["action"].as_str().filter(|a| libelle(a).is_some()) {
                        return Ok(json!({"ok": faire(&ctx, &*locales, a)}));
                    }
                }
                Ok(stats())
            });
        }

        let stats2 = stats.clone();
        reg.outil("etat_pc", "Dit comment va le PC : processeur, mémoire, carte graphique.", vec![], &[], move |_| {
            let s = stats2();
            let mut texte = format!("Processeur à {} %, mémoire à {} %", arrondi(s["cpu"].as_f64().unwrap_or(0.0)), arrondi(s["ram_pourcent"].as_f64().unwrap_or(0.0)));
            if !s["gpu"].is_null() {
                texte += &format!(", carte graphique à {} % et {} degrés", s["gpu"]["utilisation"], s["gpu"]["temperature"]);
            }
            Resultat::dire(texte + ".")
        });

        // « annule l'extinction » : sans confirmation, pendant le délai de 30 s de la barre
        let ctx3 = ctx.clone();
        reg.outil("annuler_extinction", "Annule l'extinction ou le redémarrage du PC en cours (pendant le délai), commande « annule l'extinction ».", vec![], &[], move |_| {
            match barre::appeler_brut(&ctx3, "annuler_extinction", &json!({})) {
                Some(r) => Resultat::dire(r["dire"].as_str().unwrap_or("J'annule l'extinction prévue.")),
                None => Resultat::echec("La barre de Jarvis ne répond pas : je ne peux pas annuler."),
            }
        });

        let description = format!("Commande du PC : {}.", ACTIONS.iter().map(|(k, v)| format!("{k} ({v})")).collect::<Vec<_>>().join(", "));
        let (ctx2, locales2) = (ctx.clone(), locales.clone());
        reg.outil(
            "action_pc",
            &description,
            vec![("action", Param::schema(json!({"type": "string", "enum": ACTIONS.iter().map(|(k, _)| *k).collect::<Vec<_>>()})))],
            &["action"],
            move |a| {
                let action = a.texte("action").unwrap_or_default();
                let Some(nom) = libelle(&action) else { return Resultat::echec("Je ne connais pas cette action.") };
                match action.as_str() {
                    "verrouiller" => phrase_ok(faire(&ctx2, &*locales2, "verrouiller"), "Je verrouille."),
                    "veille" | "redemarrer" | "eteindre" => match via_barre(&ctx2, &action, false) {
                        // la barre pose elle-meme « tu confirmes ? » : on relaie sa question
                        ViaBarre::Question(r) => barre::en_resultat(&ctx2, &r, "D'accord, j'annule."),
                        ViaBarre::Fini(ok) => phrase_ok(ok, "C'est fait."),
                        ViaBarre::Absente => Resultat::echec("La barre de Jarvis ne répond pas : je ne peux pas faire ça."),
                    },
                    a if A_CONFIRMER.contains(&a) => {
                        // corbeille
                        let l = locales2.clone();
                        Resultat::question(format!("{nom} : tu confirmes ?"), "D'accord, j'annule.", move || phrase_ok(l.corbeille(), "C'est parti."))
                    }
                    a => {
                        let ok = match a {
                            "ecran_off" => locales2.ecran_off(),
                            "gestionnaire" => locales2.gestionnaire(),
                            _ => locales2.parametres(),
                        };
                        phrase_ok(ok, "C'est fait.")
                    }
                }
            },
        );

        reg.regle(r"^(?:comment va|etat du|l'etat du|l etat du) (?:le |mon )?(?:pc|ordi|ordinateur)|^mon pc$", 30, |_, _| Some(vec![appel("etat_pc", json!({}))]));
        reg.regle(r"^(?:eteins|coupe) l'?ecran$", 30, |_, _| Some(vec![appel("action_pc", json!({"action": "ecran_off"}))]));
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::barre::faux;
    use jarvis_registre::{Avant, HoteMuet, Pont};
    use std::sync::atomic::{AtomicU32, Ordering};

    struct PcFaux;
    impl Machine for PcFaux {
        fn cpu_percent(&self) -> f64 {
            12.5
        }
        fn coeurs(&self) -> usize {
            8
        }
        fn memoire(&self) -> (u64, u64, f64) {
            (8 << 30, 16 << 30, 50.0)
        }
        fn disque(&self) -> (u64, u64) {
            (100, 500)
        }
        fn allume_depuis(&self) -> f64 {
            3600.0
        }
        fn processus_memoire(&self) -> Vec<(u64, String)> {
            (1..=10).map(|i| (i * 100, format!("p{i}.exe"))).collect()
        }
        fn gpu(&self) -> Option<Value> {
            Some(json!({"nom": "RTX", "utilisation": 37, "memoire_mo": 1, "memoire_totale_mo": 2, "temperature": 54}))
        }
    }

    #[derive(Default)]
    struct Locales(AtomicU32, AtomicU32);
    impl ActionsLocales for Locales {
        fn ecran_off(&self) -> bool {
            self.0.fetch_add(1, Ordering::SeqCst);
            true
        }
        fn gestionnaire(&self) -> bool {
            self.0.fetch_add(10, Ordering::SeqCst);
            true
        }
        fn parametres(&self) -> bool {
            self.0.fetch_add(100, Ordering::SeqCst);
            true
        }
        fn corbeille(&self) -> bool {
            self.0.fetch_add(1000, Ordering::SeqCst);
            true
        }
        fn verrouiller(&self) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn banc(port: u16) -> (Registre, Arc<Locales>) {
        let tmp = std::env::temp_dir().join("jarvis-systeme-tests");
        let ctx = Ctx::nouveau(json!({"givre": {"url": format!("http://127.0.0.1:{port}")}}), tmp.clone(), tmp, Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let locales = Arc::new(Locales::default());
        let mut reg = Registre::new(ctx);
        Pc::avec(Arc::new(PcFaux), locales.clone()).installer(&mut reg);
        (reg, locales)
    }

    #[test]
    fn etat_et_api() {
        let (reg, _) = banc(47829);
        assert_eq!(reg.executer("etat_pc", json!({})).dire, "Processeur à 12 %, mémoire à 50 %, carte graphique à 37 % et 54 degrés.");
        let s = reg.appeler_api("pc", "GET", json!({})).unwrap().unwrap();
        assert_eq!(s["processus"].as_array().unwrap().len(), 8);
        assert_eq!(s["processus"][0], json!({"nom": "p10.exe", "ram": 1000}));
        assert_eq!(s["ram_pourcent"], 50.0);
        assert_eq!(s["actions"]["eteindre"], "Éteindre le PC");
        assert_eq!(s["coeurs"], 8);
    }

    #[test]
    fn actions_locales_et_corbeille_confirmee() {
        let (reg, l) = banc(47829);
        assert_eq!(reg.executer("action_pc", json!({"action": "ecran_off"})).dire, "C'est fait.");
        assert_eq!(reg.executer("action_pc", json!({"action": "gestionnaire"})).dire, "C'est fait.");
        assert_eq!(l.0.load(Ordering::SeqCst), 11);
        let r = reg.executer("action_pc", json!({"action": "corbeille"}));
        assert_eq!(r.dire, "Vider la corbeille : tu confirmes ?");
        assert_eq!(l.0.load(Ordering::SeqCst), 11, "rien avant le oui");
        assert_eq!((r.confirmer.unwrap())().dire, "C'est parti.");
        assert_eq!(l.0.load(Ordering::SeqCst), 1011);
        let r = reg.executer("action_pc", json!({"action": "danse"}));
        assert!(!r.ok);
        assert_eq!(r.dire, "Je ne connais pas cette action.");
    }

    #[test]
    fn extinction_relaie_la_question_de_la_barre() {
        let barre = faux::demarrer(47822, vec![("/outil", json!({"ok": true, "dire": "J'éteins le PC dans 30 secondes ? Enregistre ton travail.", "confirmer": 7})), ("/outil/confirmer", json!({"ok": true, "dire": "C'est parti."}))]);
        let (reg, _) = banc(47822);
        let r = reg.executer("action_pc", json!({"action": "eteindre"}));
        assert_eq!(r.dire, "J'éteins le PC dans 30 secondes ? Enregistre ton travail.");
        assert_eq!(r.annuler, "D'accord, j'annule.");
        assert_eq!(barre.requetes.lock().unwrap().len(), 1, "la barre n'a rien fait avant le oui");
        assert_eq!((r.confirmer.unwrap())().dire, "C'est parti.");
        let q = barre.requetes.lock().unwrap().clone();
        assert_eq!(q[1], ("/outil/confirmer".to_string(), json!({"id": 7, "oui": true})));
    }

    #[test]
    fn verrouiller_secours_sans_barre_et_api_confirme_seule() {
        let (reg, l) = banc(47828); // personne n'ecoute
        assert_eq!(reg.executer("action_pc", json!({"action": "verrouiller"})).dire, "Je verrouille.");
        assert_eq!(l.1.load(Ordering::SeqCst), 1);
        let r = reg.executer("action_pc", json!({"action": "veille"}));
        assert!(!r.ok);
        // API (le bouton de la grande application a deja demande) : la barre est confirmee d'office
        let _barre = faux::demarrer(47823, vec![("/outil", json!({"ok": true, "dire": "q", "confirmer": 3})), ("/outil/confirmer", json!({"ok": true, "dire": "ok"}))]);
        let (reg2, _) = banc(47823);
        let r = reg2.appeler_api("pc", "POST", json!({"action": "redemarrer"})).unwrap().unwrap();
        assert_eq!(r, json!({"ok": true}));
    }

    #[test]
    fn regles_et_schema() {
        let (reg, _) = banc(47829);
        let g = |p: &str| match reg.avant(p) {
            Avant::Appels { appels, .. } => format!("{} {}", appels[0].0, appels[0].1),
            _ => "rien".into(),
        };
        assert_eq!(g("Comment va mon PC ?"), "etat_pc {}");
        assert_eq!(g("mon pc"), "etat_pc {}");
        assert_eq!(g("éteins l'écran"), "action_pc {\"action\":\"ecran_off\"}");
        assert_eq!(g("éteins le pc"), "rien"); // c'est la regle de pc_rust (priorite 20)
    }
}
