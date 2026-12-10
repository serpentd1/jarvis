//! `modules/parametres.py` : les paramètres de la grande application (voix, modèle d'IA, écoute, annonces,
//! démarrage…, écrits dans config.toml) et, à la voix, « passe sur Whisper », « quelle IA ? ».
//!
//! La voix en cours, le changement de voix et de micro passent par l'API locale de l'hôte (JarvisVoix), comme le
//! Python en mode « sans voix » : JarvisVoix n'a qu'un moteur de transcription (Parakeet), donc changer de
//! transcription n'écrit rien (le Python dit pareil).

use crate::catalogue;
use crate::demarrage::{self, Demarrage};
use crate::mise_a_jour::{self, Curl, Info, Reseau};
use crate::util::{self, py_str, vrai};
use crate::voix::{changer_voix, voix_actuelle};
use crate::config;
use jarvis_registre::{Ctx, Module, Registre, Resultat, appel, normaliser};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const AUCUNE_IA: &str = "Aucune IA ne répond. Ouvre LM Studio, ou ajoute une clé gratuite : clic droit sur la barre, Paramètres, IA.";

/// (section, clé, type, libellé) : ce que la grande application peut modifier
pub const REGLAGES: [(&str, &str, &str, &str); 22] = [
    ("transcription", "modele", "choix", "Transcription de ta voix"),
    ("micro", "seuil_activation", "nombre", "Sensibilité du « Hey Jarvis » (petit = réagit plus facilement)"),
    ("micro", "conversation", "nombre", "Écoute après sa réponse (secondes, 0 = non)"),
    ("micro", "silence_fin", "nombre", "Silence qui termine ta phrase (secondes)"),
    ("micro", "ding", "booleen", "Petit « ding » quand il écoute"),
    ("micro", "appareil", "choix", "Micro de Jarvis"),
    ("micro", "couper_en_parlant", "booleen", "Couper la parole à Jarvis en parlant"),
    ("micro", "mots_pour_couper", "nombre", "Mots pour couper la parole (1 à 6)"),
    ("micro", "baisser_le_son", "booleen", "Baisser sa voix quand je lui coupe la parole"),
    ("micro", "interrompre", "booleen", "« Hey Jarvis » coupe la parole"),
    ("voix", "sortie", "texte", "Sortie du son de Jarvis (morceau du nom, ex. JBL ; vide = Windows)"),
    ("conversation", "delai_sortie_ms", "nombre", "Retard de l'enceinte pour l'anti-écho (ms, 0 = automatique)"),
    ("voix", "lenteur", "nombre", "Lenteur de la voix (1 = normal)"),
    ("annonces", "actif", "booleen", "Annonces à voix haute"),
    ("annonces", "pronote", "booleen", "Annoncer Pronote"),
    ("annonces", "mail", "booleen", "Annoncer les mails importants"),
    ("annonces", "discord", "booleen", "Annoncer Discord"),
    ("annonces", "telephone", "booleen", "Annoncer les SMS et appels du téléphone"),
    ("annonces", "telephone_applis", "booleen", "Annoncer aussi les applis du téléphone"),
    ("annonces", "ne_pas_deranger", "texte", "Ne pas déranger (ex : 22:00-07:00)"),
    ("general", "lancer_givre", "booleen", "Lancer l'île Jarvis avec l'assistant vocal"),
    ("mise_a_jour", "auto", "booleen", "Mises à jour automatiques"),
];

/// Écrits par la barre quand on change le profil du PC, sans ligne à l'écran.
const CACHES: [(&str, &str); 2] = [("transcription", "appareil"), ("transcription", "precision")];
const WHISPER: [&str; 6] = ["tiny", "base", "small", "medium", "large-v3", "large-v3-turbo"];

/// `stt_choix.CHOIX`
fn choix_transcription() -> Value {
    json!([{"valeur": "francais", "titre": "Whisper français"}, {"valeur": "parakeet", "titre": "Parakeet"}, {"valeur": "large-v3-turbo", "titre": "Whisper"}])
}

/// `stt_choix.titre`
pub fn titre_transcription(modele: &str) -> &'static str {
    let m = modele.to_lowercase();
    if m.starts_with("francais") {
        "Whisper français"
    } else if m.starts_with("parakeet") {
        "Parakeet"
    } else {
        "Whisper"
    }
}

/// `cible_transcription` : « whisper » -> large-v3-turbo, « parakeet » -> parakeet, « » -> celle qu'on n'utilise pas.
pub fn cible_transcription(demande: &str, actuelle: &str) -> Option<&'static str> {
    let d = normaliser(demande).replace(' ', "");
    if ["whisp", "wisp", "ouisp", "visper"].iter().any(|m| d.contains(m)) {
        return Some("large-v3-turbo");
    }
    if ["parak", "parac", "paraq", "perak"].iter().any(|m| d.contains(m)) {
        return Some("parakeet");
    }
    if ["", "lautre", "autre", "changer", "change"].contains(&d.as_str()) {
        return Some(if actuelle.to_lowercase().starts_with("parakeet") { "large-v3-turbo" } else { "parakeet" });
    }
    None
}

/// `ctx.transcription_actuelle()` du mode « sans voix » : toujours Parakeet.
fn transcription_actuelle() -> &'static str {
    "parakeet"
}

/// `ctx.changer_transcription(modele, annoncer)` du mode « sans voix » : pas de changement à chaud.
fn changer_transcription(ctx: &Ctx, modele: &str, annoncer: bool) {
    ctx.info(&format!("Transcription « {modele} » demandée : JarvisVoix garde Parakeet"));
    if annoncer {
        ctx.dire("Je t'écoute uniquement avec Parakeet pour l'instant.");
    }
}

/// `ctx.liste_micros()` : GET /micros de l'hôte.
fn liste_micros(ctx: &Ctx) -> Value {
    match util::hote(ctx, "GET", "/micros", None, Duration::from_secs(5)) {
        Some((200, v)) if v["micros"].as_array().is_some_and(|m| !m.is_empty()) => v["micros"].clone(),
        _ => json!([{"valeur": "", "titre": "Celui de Windows"}]),
    }
}

/// `ctx.changer_micro(nom)` : en arrière-plan, POST /micro-appareil de l'hôte.
fn changer_micro(ctx: &Ctx, nom: &str) {
    let (ctx, nom) = (ctx.clone(), nom.to_string());
    std::thread::spawn(move || {
        let _ = util::hote(&ctx, "POST", "/micro-appareil", Some(&json!({"nom": nom})), Duration::from_secs(30));
    });
}

#[derive(Default)]
struct Maj {
    message: String,
    info: Option<Info>,
}

struct Etat {
    ctx: Ctx,
    maj: Mutex<Maj>,
    reseau: Arc<dyn Reseau>,
    demarrage: Arc<dyn Demarrage>,
    /// attente entre l'annonce et le lancement de l'installeur (8 s ; courte dans les tests)
    pause_annonce: Duration,
}

impl Etat {
    fn maj_verifier(&self) {
        let r = mise_a_jour::verifier_maintenant(&self.ctx, &config::charger(&self.ctx), &*self.reseau);
        let mut m = self.maj.lock().unwrap();
        m.message = r["message"].as_str().unwrap_or("").to_string();
        m.info = r.get("info").and_then(|i| Some(Info { version: i["version"].as_str()?.to_string(), url: i["url"].as_str()?.to_string(), sha256: i["sha256"].as_str().unwrap_or("").to_string() }));
    }

    fn maj_installer(self: &Arc<Self>) {
        let info = {
            let mut m = self.maj.lock().unwrap();
            let Some(info) = m.info.take() else {
                m.message = "Cherche d'abord les mises à jour.".into();
                return;
            };
            m.message = format!("Téléchargement de la version {}… Jarvis va redémarrer tout seul.", info.version);
            info
        };
        let e = self.clone();
        std::thread::Builder::new()
            .name("mise-a-jour-manuelle".into())
            .spawn(move || {
                match mise_a_jour::appliquer(&e.ctx, &info, &*e.reseau, e.pause_annonce) {
                    Ok(()) => {}
                    // empreinte SHA256 absente ou fausse : rien n'est installé, on dit pourquoi
                    Err(mise_a_jour::ErreurReseau::Refuse(texte)) => e.maj.lock().unwrap().message = texte,
                    Err(_) => e.maj.lock().unwrap().message = "Le téléchargement de la mise à jour a échoué : réessaie plus tard.".into(),
                }
            })
            .ok();
    }

    /// `api("GET", {})`
    fn lire(&self) -> Value {
        let cfg = config::charger(&self.ctx);
        let modeles: Vec<Value> = {
            let mut vus: Vec<Value> = Vec::new();
            if let Some(etat) = self.ctx.barre().get("/ia/etat") {
                for f in etat["fournisseurs"].as_array().into_iter().flatten() {
                    if f.get("modele").is_some_and(vrai) && !vus.contains(&f["modele"]) {
                        vus.push(f["modele"].clone());
                    }
                }
            }
            vus
        };
        let modeles = if modeles.is_empty() { vec![cfg["cerveau"]["modele"].clone()] } else { modeles };
        let reglages: Vec<Value> = REGLAGES
            .iter()
            .map(|(s, c, t, l)| {
                let mut r = json!({"section": s, "cle": c, "type": t, "libelle": l, "valeur": cfg[s][c].clone()});
                if (*s, *c) == ("transcription", "modele") {
                    r["choix"] = choix_transcription();
                } else if (*s, *c) == ("micro", "appareil") {
                    r["choix"] = liste_micros(&self.ctx);
                }
                r
            })
            .collect();
        let m = self.maj.lock().unwrap();
        json!({
            "ok": true,
            "voix": {"actuelle": voix_actuelle(&self.ctx), "liste": catalogue::liste_json()},
            "modeles": modeles, "demarrage_windows": self.demarrage.est_active(),
            "maj": {"message": m.message, "disponible": m.info.is_some()},
            "reglages": reglages
        })
    }
}

pub struct Parametres {
    reseau: Arc<dyn Reseau>,
    demarrage: Arc<dyn Demarrage>,
    pause_annonce: Duration,
}

impl Default for Parametres {
    fn default() -> Self {
        Parametres { reseau: Arc::new(Curl), demarrage: Arc::new(demarrage::Registre), pause_annonce: Duration::from_secs(8) }
    }
}

impl Parametres {
    /// Pour les tests : un faux réseau et un faux registre de démarrage.
    pub fn avec(reseau: Arc<dyn Reseau>, demarrage: Arc<dyn Demarrage>) -> Parametres {
        Parametres { reseau, demarrage, pause_annonce: Duration::from_millis(1) }
    }
}

impl Module for Parametres {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let etat = Arc::new(Etat { ctx: ctx.clone(), maj: Mutex::default(), reseau: self.reseau.clone(), demarrage: self.demarrage.clone(), pause_annonce: self.pause_annonce });

        let c = ctx.clone();
        reg.outil(
            "changer_transcription",
            "Change le modèle qui transcrit la voix de l'utilisateur (Parakeet ou Whisper).",
            vec![("nom", jarvis_registre::Param::schema(json!({"type": "string", "description": "« parakeet » ou « whisper » ; vide = l'autre"})))],
            &[],
            move |a| {
                let actuelle = transcription_actuelle();
                let Some(cible) = cible_transcription(&a.texte("nom").unwrap_or_default(), actuelle) else {
                    return Resultat::echec("Pour t'écouter, je connais Parakeet et Whisper.");
                };
                if titre_transcription(cible) == titre_transcription(actuelle) {
                    return Resultat::dire(format!("J'utilise déjà {}.", titre_transcription(cible)));
                }
                let c2 = c.clone();
                std::thread::spawn(move || changer_transcription(&c2, cible, true));
                Resultat::dire(format!("Je passe sur {}, ça prend quelques secondes.", titre_transcription(cible)))
            },
        );
        reg.regle(
            r"^(?:passe|repasse|mets?|remets?|utilise|prends?|change)(?: la| de)? (?:transcription|reconnaissance(?: vocale| de la voix)?)(?: (?:sur|en|avec|pour|a))?(?P<nom>.*)$",
            15,
            |m, _| Some(vec![appel("changer_transcription", json!({"nom": m["nom"].trim()}))]),
        );
        reg.regle(
            r"^(?:passe|repasse|utilise|prends?|mets?|remets?)(?: sur| en| a)? (?P<nom>(?:w|ou|v)isp\w*|whisp\w*|para ?[kcq]\w*|perak\w*)(?: pour (?:la transcription|m\W?ecouter|t\W?ecouter))?$",
            15,
            |m, _| Some(vec![appel("changer_transcription", json!({"nom": &m["nom"]}))]),
        );

        let c = ctx.clone();
        reg.outil(
            "quelle_ia",
            "Dit quelle IA Jarvis utilise en ce moment (LM Studio, Ollama, Google Gemini, OpenAI…) et quelles IA sont configurées (clés d'API comprises).",
            vec![],
            &[],
            move |_| {
                let Some(etat) = c.barre().get("/ia/etat") else { return Resultat::echec(AUCUNE_IA) };
                let mut configures: Vec<Value> = etat["fournisseurs"].as_array().into_iter().flatten().filter(|f| f.get("cle").is_some_and(vrai) || (f.get("local").is_some_and(vrai) && f.get("on").is_some_and(vrai))).cloned().collect();
                configures.sort_by_key(|f| !f.get("gratuit").is_some_and(vrai)); // gratuites d'abord (tri stable)
                let mut actif = etat.get("actif").filter(|v| vrai(v)).map(py_str);
                if actif.is_none() && configures.is_empty() {
                    return Resultat::echec(AUCUNE_IA);
                }
                // pour la conversation, c'est le modèle de config.toml ([conversation] modele) qui sert chez NVIDIA
                let conv = c.cfg_txt("conversation", "modele").trim().to_string();
                if !conv.is_empty() && actif.as_deref().is_some_and(|a| a.starts_with("NVIDIA")) {
                    actif = Some(format!("NVIDIA · {conv}, dans le cloud de NVIDIA"));
                }
                let mut phrase = match actif {
                    Some(a) => format!("Je me sers de {a}."),
                    None => "Aucune IA n'est active en ce moment.".to_string(),
                };
                if !configures.is_empty() {
                    let liste: Vec<String> = configures
                        .iter()
                        .map(|f| format!("{} ({})", f.get("nom").map_or("None".to_string(), py_str), if f.get("gratuit").is_some_and(vrai) { "gratuit" } else { "payant" }))
                        .collect();
                    phrase += &format!(" Tu as configuré : {}.", liste.join(", "));
                }
                Resultat::dire(phrase)
            },
        );
        reg.regle(
            r"\bquel(?:le)? (?:ia|modele|service)\b|\blm ?studio\b|\blms\b|\b(?:ollama|olama)\b|\bcles? d'?api\b|\b(?:modeles?|ia)\b.*\b(?:charges?|installes?)\b",
            20,
            |_, _| Some(vec![appel("quelle_ia", json!({}))]),
        );

        reg.api("parametres", move |methode, p| {
            let ctx = &etat.ctx;
            if methode == "POST" {
                let cle = p.get("cle").and_then(Value::as_str).unwrap_or("");
                let section = p.get("section").and_then(Value::as_str).unwrap_or("");
                let valeur = p.get("valeur").cloned().unwrap_or(Value::Null);
                if cle == "maj_verifier" || cle == "maj_installer" {
                    if cle == "maj_verifier" {
                        etat.maj_verifier();
                    } else {
                        etat.maj_installer();
                    }
                    let mut donnees = etat.lire();
                    donnees["message"] = json!(etat.maj.lock().unwrap().message); // affiché par la grande application
                    return Ok(donnees);
                }
                if cle == "voix" && valeur.as_str().is_some_and(|v| catalogue::trouver(v).is_some()) {
                    changer_voix(ctx, valeur.as_str().unwrap())?;
                } else if (section, cle) == ("transcription", "modele") {
                    let v = py_str(&valeur);
                    let cible = if WHISPER.contains(&v.as_str()) { Some(v.as_str()) } else { cible_transcription(&v, transcription_actuelle()) };
                    if let Some(cible) = cible {
                        let (c, cible) = (ctx.clone(), cible.to_string());
                        std::thread::spawn(move || changer_transcription(&c, &cible, true));
                    }
                } else if cle == "demarrage_windows" {
                    etat.demarrage.activer(ctx, vrai(&valeur));
                } else if (section, cle) == ("micro", "appareil") {
                    let nom = if vrai(&valeur) { py_str(&valeur) } else { String::new() };
                    config::ecrire_valeur(ctx, "micro", "appareil", &json!(nom)).map_err(|e| e.to_string())?;
                    changer_micro(ctx, &nom); // tout de suite, sans redémarrer Jarvis
                    return Ok(json!({"ok": true}));
                } else {
                    let connu = REGLAGES.iter().any(|r| r.0 == section && r.1 == cle) || CACHES.contains(&(section, cle));
                    if !connu {
                        return Ok(json!({"ok": false, "erreur": "réglage inconnu"}));
                    }
                    config::ecrire_valeur(ctx, section, cle, &valeur).map_err(|e| e.to_string())?;
                    return Ok(json!({"ok": true, "redemarrer": true}));
                }
                return Ok(json!({"ok": true}));
            }
            Ok(etat.lire())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::{Faux, ctx_tmp_cfg};
    use jarvis_registre::Avant;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct FauxDemarrage(AtomicBool);
    impl Demarrage for FauxDemarrage {
        fn est_active(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
        fn activer(&self, _: &Ctx, oui: bool) -> bool {
            self.0.store(oui, Ordering::SeqCst);
            true
        }
    }

    fn installe(nom: &str, faux: Arc<Faux>, demarrage: Arc<FauxDemarrage>) -> (Registre, std::path::PathBuf) {
        let (ctx, d, _) = ctx_tmp_cfg(nom, json!({"conversation": {"modele": "nemotron-x"}}));
        std::fs::write(d.join("config.toml"), "# Réglages\r\n[micro]\r\n# seuil\r\nseuil_activation = 0.5\r\nding = true\r\n\r\n[annonces]\r\nactif = true\r\n").unwrap();
        let mut reg = Registre::new(ctx);
        Parametres::avec(faux, demarrage).installer(&mut reg);
        (reg, d)
    }

    #[test]
    fn transcription_a_la_voix() {
        assert_eq!(cible_transcription("whisper", "parakeet"), Some("large-v3-turbo"));
        assert_eq!(cible_transcription("Visper", ""), Some("large-v3-turbo"));
        assert_eq!(cible_transcription("parakeet", ""), Some("parakeet"));
        assert_eq!(cible_transcription("", "parakeet"), Some("large-v3-turbo"));
        assert_eq!(cible_transcription("l'autre", "parakeet"), None);
        assert_eq!(cible_transcription("autre", "large-v3-turbo"), Some("parakeet"));
        assert_eq!(cible_transcription("zorglub", ""), None);
        assert_eq!(titre_transcription("francais-x"), "Whisper français");
    }

    #[test]
    fn outils_et_regles() {
        let (reg, d) = installe("param1", Arc::new(Faux::avec(None)), Arc::new(FauxDemarrage::default()));
        assert_eq!(reg.executer("changer_transcription", json!({"nom": "parakeet"})).dire, "J'utilise déjà Parakeet.");
        let r = reg.executer("changer_transcription", json!({"nom": "whisper"}));
        assert_eq!(r.dire, "Je passe sur Whisper, ça prend quelques secondes.");
        assert_eq!(reg.executer("changer_transcription", json!({"nom": "zorglub"})).dire, "Pour t'écouter, je connais Parakeet et Whisper.");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(reg.executer("quelle_ia", json!({})).dire, AUCUNE_IA);
        for (p, nom) in [("passe sur whisper", "whisper"), ("passe la transcription sur parakeet", "parakeet"), ("utilise la reconnaissance vocale avec whisper", "whisper")] {
            let Avant::Appels { appels, priorite } = reg.avant(p) else { panic!("{p}") };
            assert_eq!((appels[0].0.as_str(), priorite), ("changer_transcription", 15));
            assert_eq!(appels[0].1["nom"], nom, "{p}");
        }
        for p in ["quelle IA tu utilises", "tu es sur LM Studio ?", "ma clé d'API", "est-ce que ollama marche"] {
            assert!(matches!(reg.avant(p), Avant::Appels { priorite: 20, .. }), "{p}");
        }
        assert_eq!(reg.avant("bonjour"), Avant::Rien);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn api_lecture_et_ecriture() {
        let demarrage = Arc::new(FauxDemarrage::default());
        let (reg, d) = installe("param2", Arc::new(Faux::avec(None)), demarrage.clone());
        let g = reg.appeler_api("parametres", "GET", json!({})).unwrap().unwrap();
        assert_eq!(g["ok"], true);
        assert_eq!(g["modeles"], json!(["qwen3.5:4b"]));
        assert_eq!(g["voix"]["liste"][0], json!({"nom": "denise", "titre": "Denise (femme, en ligne)"}));
        assert_eq!(g["voix"]["actuelle"], "");
        assert_eq!(g["demarrage_windows"], false);
        assert_eq!(g["maj"], json!({"message": "", "disponible": false}));
        assert_eq!(g["reglages"].as_array().unwrap().len(), 22);
        assert_eq!(g["reglages"][0], json!({"section": "transcription", "cle": "modele", "type": "choix", "libelle": "Transcription de ta voix", "valeur": "large-v3-turbo",
            "choix": [{"valeur": "francais", "titre": "Whisper français"}, {"valeur": "parakeet", "titre": "Parakeet"}, {"valeur": "large-v3-turbo", "titre": "Whisper"}]}));
        assert_eq!(g["reglages"][5]["choix"], json!([{"valeur": "", "titre": "Celui de Windows"}]));
        assert_eq!(g["reglages"][4]["valeur"], true);
        // ecriture : commentaires et format gardes
        assert_eq!(reg.appeler_api("parametres", "POST", json!({"section": "micro", "cle": "ding", "valeur": false})).unwrap().unwrap(), json!({"ok": true, "redemarrer": true}));
        reg.appeler_api("parametres", "POST", json!({"section": "annonces", "cle": "ne_pas_deranger", "valeur": "22:00-07:00"})).unwrap().unwrap();
        reg.appeler_api("parametres", "POST", json!({"section": "micro", "cle": "seuil_activation", "valeur": 0.3})).unwrap().unwrap();
        let t = std::fs::read_to_string(d.join("config.toml")).unwrap();
        assert_eq!(t, "# Réglages\r\n[micro]\r\n# seuil\r\nseuil_activation = 0.3\r\nding = false\r\n\r\n[annonces]\r\nne_pas_deranger = \"22:00-07:00\"\r\nactif = true\r\n");
        assert_eq!(reg.appeler_api("parametres", "POST", json!({"section": "x", "cle": "y", "valeur": 1})).unwrap().unwrap(), json!({"ok": false, "erreur": "réglage inconnu"}));
        assert_eq!(reg.appeler_api("parametres", "POST", json!({"section": "transcription", "cle": "precision", "valeur": "float16"})).unwrap().unwrap()["ok"], true);
        // micro : ecrit puis demande a l'hote (absent ici)
        assert_eq!(reg.appeler_api("parametres", "POST", json!({"section": "micro", "cle": "appareil", "valeur": "WO Mic"})).unwrap().unwrap(), json!({"ok": true}));
        assert!(std::fs::read_to_string(d.join("config.toml")).unwrap().contains("appareil = \"WO Mic\"\r\n"));
        // demarrage avec Windows : faux registre
        reg.appeler_api("parametres", "POST", json!({"cle": "demarrage_windows", "valeur": true})).unwrap().unwrap();
        assert!(demarrage.est_active());
        assert_eq!(reg.appeler_api("parametres", "GET", json!({})).unwrap().unwrap()["demarrage_windows"], true);
        // voix : l'hote ne repond pas -> erreur 500 comme en Python (exception)
        assert!(reg.appeler_api("parametres", "POST", json!({"cle": "voix", "valeur": "henri"})).unwrap().is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn mise_a_jour_simulee() {
        let faux = Arc::new(Faux::avec(Some(("9.0.0", "https://x/Installer-Jarvis.exe"))));
        let (reg, d) = installe("param3", faux.clone(), Arc::new(FauxDemarrage::default()));
        std::fs::write(d.join("VERSION"), "1.0.0").unwrap();
        std::fs::write(d.join("DEPOT"), "moi/jarvis").unwrap();
        std::fs::write(d.join("installation.log"), "x").unwrap();
        let r = reg.appeler_api("parametres", "POST", json!({"cle": "maj_installer"})).unwrap().unwrap();
        assert_eq!(r["message"], "Cherche d'abord les mises à jour.");
        let r = reg.appeler_api("parametres", "POST", json!({"cle": "maj_verifier"})).unwrap().unwrap();
        assert_eq!(r["message"], "Nouvelle version 9.0.0 disponible (tu as la 1.0.0).");
        assert_eq!(r["maj"], json!({"message": "Nouvelle version 9.0.0 disponible (tu as la 1.0.0).", "disponible": true}));
        let r = reg.appeler_api("parametres", "POST", json!({"cle": "maj_installer"})).unwrap().unwrap();
        assert_eq!(r["message"], "Téléchargement de la version 9.0.0… Jarvis va redémarrer tout seul.");
        std::thread::sleep(Duration::from_millis(300));
        let t = faux.trace.lock().unwrap().clone();
        assert_eq!(t, vec!["api moi/jarvis", "telecharger https://x/Installer-Jarvis.exe -> Installer-Jarvis-9.0.0.exe", "lancer Installer-Jarvis-9.0.0.exe"]);
        let _ = std::fs::remove_dir_all(d);
    }
}
