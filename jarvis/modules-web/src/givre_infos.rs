//! Pronote, mails, météo, minuteurs : Jarvis les lit dans la barre (rien n'est refait ici) et les donne à l'IA
//! comme contexte. Il peut aussi ouvrir Pronote, un mail, les devoirs… (modules/givre_infos.py)

use crate::horloge::{Dt, debut};
use jarvis_registre::{Module, Param, Registre, Resultat, appel, masquer_codes, normaliser};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::OnceLock;

pub struct GivreInfos;

pub const JOURS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
pub const MOIS: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];

// ── petits outils pour écrire comme les f-strings de Python ──

/// `str(v)` d'une valeur JSON, comme Python (None, True, 12.0…).
fn py(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        autre => autre.to_string(),
    }
}

/// `d.get(cle)` affiché (« None » si absent).
fn g(d: &Value, cle: &str) -> String {
    py(d.get(cle).unwrap_or(&Value::Null))
}

/// `d.get(cle, defaut)` affiché.
fn gd(d: &Value, cle: &str, defaut: &str) -> String {
    d.get(cle).map(py).unwrap_or_else(|| defaut.to_string())
}

fn vrai(v: &Value) -> bool {
    crate::partage::vrai(&Some(v.clone()))
}

/// `d.get(cle) or defaut` affiché.
fn ou(d: &Value, cle: &str, defaut: &str) -> String {
    match d.get(cle) {
        Some(v) if vrai(v) => py(v),
        _ => defaut.to_string(),
    }
}

fn liste(d: &Value, cle: &str) -> Vec<Value> {
    d.get(cle).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn tranche(s: &str, n: usize) -> String {
    debut(s, n)
}

fn oui(v: &Value) -> &'static str {
    if vrai(v) { "oui" } else { "non" }
}

/// `int(v)` d'une valeur JSON (nombre ou texte), 0 sinon.
fn entier(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

// ── formats ──

/// « 2026-11-11 » -> « mercredi 11 novembre » (l'IA se trompe moins qu'avec le format ISO).
pub fn date_fr(iso: &Value) -> String {
    let texte = py(iso);
    match lire_iso(&tranche(&texte, 10)) {
        Some(d) => format!("{} {} {}", JOURS[d.jour_semaine() as usize], d.jour, MOIS[(d.mois - 1) as usize]),
        None => texte,
    }
}

fn lire_iso(s: &str) -> Option<Dt> {
    let p: Vec<&str> = s.split('-').collect();
    if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 || !s.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return None;
    }
    let d = Dt { annee: p[0].parse().ok()?, mois: p[1].parse().ok()?, jour: p[2].parse().ok()?, heure: 0, minute: 0, seconde: 0 };
    d.valide().then_some(d)
}

/// « Abs/20 » -> « absent (pas de note) », « 4,75/5 » reste tel quel.
pub fn note_fr(note: &Value) -> String {
    static ABS: OnceLock<Regex> = OnceLock::new();
    static DISP: OnceLock<Regex> = OnceLock::new();
    let n = py(note);
    if ABS.get_or_init(|| Regex::new(r"(?i)^\s*abs").unwrap()).is_match(&n) {
        return "absent (pas de note)".into();
    }
    if DISP.get_or_init(|| Regex::new(r"(?i)^\s*(disp|nn|n\.?not)").unwrap()).is_match(&n) {
        return "dispensé ou non noté".into();
    }
    n
}

/// Enlève les caractères invisibles que Windows met autour des noms (⁨Tom⁩).
pub fn nettoyer_nom(texte: &str) -> String {
    texte.chars().filter(|c| !matches!(*c, '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}')).collect::<String>().trim().to_string()
}

/// `nettoyer_nom(d.get(cle))` : `str(texte or "")`.
fn nom_de(d: &Value, cle: &str) -> String {
    match d.get(cle) {
        Some(v) if vrai(v) => nettoyer_nom(&py(v)),
        _ => String::new(),
    }
}

/// Les messages de serveur ont un salon : « Pseudo (#général, Serveur) ».
pub fn est_message_prive(de: &str) -> bool {
    !nettoyer_nom(de).replace("( #", "(#").contains("(#")
}

fn masque(t: &str) -> String {
    masquer_codes(t, "(code masqué)")
}

/// Un SMS, appel ou notification du téléphone, pour l'IA (codes de vérification masqués).
pub fn element_telephone(t: &Value) -> String {
    let genre = gd(t, "type", "");
    let de = nom_de(t, "de");
    let heure = gd(t, "heure", "");
    let texte = tranche(&masque(&nom_de(t, "texte")), 120);
    match genre.as_str() {
        "appel" => format!("{heure} {} de {de}", if texte.to_lowercase().is_empty() { "appel".to_string() } else { texte.to_lowercase() }),
        "batterie" => format!("{heure} batterie du téléphone faible ({texte})"),
        "appli" => format!("{heure} notification {} de {} : « {texte} »", ou(t, "appli", "d’une appli"), masque(&de)),
        _ => format!("{heure} SMS de {de} : « {texte} »"),
    }
}

fn cours_ligne(c: &Value) -> String {
    let mut s = format!("{}-{} {}", g(c, "debut"), g(c, "fin"), g(c, "matiere"));
    if vrai(&c["salle"]) {
        s += &format!(" salle {}", py(&c["salle"]));
    }
    if vrai(&c["annule"]) {
        s += " (ANNULÉ)";
    } else if vrai(&c["statut"]) {
        s += &format!(" ({})", py(&c["statut"]));
    }
    if vrai(&c["n_y_va_pas"]) {
        s += &format!(" (il n'y va pas : {})", py(&c["n_y_va_pas"]));
    }
    if vrai(&c["perso"]) {
        s += " (créneau à lui, pas un cours)";
    }
    s
}

/// État de la barre -> texte court et lisible pour l'IA.
pub fn resume(e: &Value) -> String {
    let mut l: Vec<String> = vec![format!("Aujourd'hui : {}, il est {}.", gd(e, "jour", ""), gd(e, "heure", ""))];

    let vide = json!({});
    let m = e.get("meteo").filter(|v| vrai(v)).unwrap_or(&vide);
    match m.get("actuelle").filter(|v| vrai(v)) {
        Some(a) => {
            l.push(format!(
                "MÉTÉO ({}) : {}°C, ressenti {}°C, {}, vent {} km/h, humidité {} %, lever {}, coucher {}.",
                gd(m, "ville", ""),
                g(a, "temperature"),
                g(a, "ressenti"),
                g(a, "ciel"),
                g(a, "vent_kmh"),
                g(a, "humidite"),
                gd(a, "lever", "?"),
                gd(a, "coucher", "?")
            ));
            let heures: Vec<String> = liste(m, "prochaines_heures").iter().take(6).map(|h| format!("{} {}° {}", g(h, "heure"), g(h, "temperature"), g(h, "ciel"))).collect();
            if !heures.is_empty() {
                l.push(format!("  Prochaines heures : {}.", heures.join(", ")));
            }
            let jours: Vec<String> = liste(m, "prochains_jours").iter().take(5).map(|j| format!("{} {}° à {}° {}", g(j, "jour"), g(j, "min"), g(j, "max"), g(j, "ciel"))).collect();
            if !jours.is_empty() {
                l.push(format!("  Prochains jours : {}.", jours.join(" ; ")));
            }
        }
        None => l.push("MÉTÉO : indisponible.".into()),
    }

    let p = e.get("pronote").filter(|v| vrai(v)).unwrap_or(&vide);
    if vrai(&p["connecte"]) {
        l.push(format!("PRONOTE (élève {}, {}, mis à jour : {}) :", gd(p, "eleve", ""), gd(p, "classe", ""), ou(p, "mis_a_jour", "?")));
        if vrai(&p["erreur"]) {
            l.push(format!(
                "  ATTENTION : la connexion à Pronote ne marche plus ({}). Les données ci-dessous datent de la dernière mise à jour ({}) et peuvent être fausses aujourd'hui. Pour la refaire : clic droit sur la barre, Paramètres, Comptes, Pronote (QR code).",
                py(&p["erreur"]),
                ou(p, "mis_a_jour", "?")
            ));
        }
        if vrai(&p["pai"]) {
            l.push("  PAI : l'utilisateur a un emploi du temps aménagé, rien qu'à lui. Les cours marqués « il n'y va pas » ont lieu pour sa classe mais PAS pour lui : ne lui dis jamais qu'il a ces cours, ne lui rappelle pas d'y aller, ne compte pas ses heures dessus. Pour un devoir d'un cours où il ne va pas, dis-le-lui (il devra peut-être récupérer le cours). Dans un résumé de journée, ne cite que les cours où il va.".into());
        }
        l.push("  RÈGLE : pour les cours et les devoirs, crois UNIQUEMENT ce qui suit (Pronote, à jour), jamais tes souvenirs. Chaque cours a sa vraie date : il n'y a pas de semaine A ou B à deviner. Un jour qui n'est pas dans la liste : dis que tu ne l'as pas, n'invente pas.".into());
        if let Some(pc) = p.get("prochain_cours").filter(|v| vrai(v)) {
            l.push(format!("  Prochain cours : {} à {} ({}).", g(pc, "matiere"), g(pc, "debut"), gd(pc, "dans", "")));
        }
        for (cle, titre) in [("cours_aujourdhui", "Cours aujourd'hui"), ("cours_demain", "Cours demain")] {
            let cours = liste(p, cle);
            if !cours.is_empty() {
                l.push(format!("  {titre} : {}.", cours.iter().map(cours_ligne).collect::<Vec<_>>().join(" ; ")));
            } else {
                l.push(format!("  {titre} : aucun cours."));
            }
        }
        for j in liste(p, "semaine") {
            let cours = liste(&j, "cours");
            let va: Vec<&Value> = cours.iter().filter(|c| !vrai(&c["n_y_va_pas"]) && !vrai(&c["annule"])).collect();
            let sans: Vec<&Value> = cours.iter().filter(|c| vrai(&c["n_y_va_pas"])).collect();
            let annules: Vec<&Value> = cours.iter().filter(|c| vrai(&c["annule"]) && !vrai(&c["n_y_va_pas"])).collect();
            let mut ligne = format!("  Emploi du temps du {} ({}) : ", g(&j, "jour"), date_fr(j.get("date").unwrap_or(&Value::Null)));
            let va_txt: Vec<String> =
                va.iter().map(|c| format!("{}-{} {}{}", g(c, "debut"), g(c, "fin"), g(c, "matiere"), if vrai(&c["perso"]) { " (créneau à lui)" } else { "" })).collect();
            ligne += &(if va_txt.is_empty() { "aucun cours pour lui".to_string() } else { va_txt.join(", ") });
            if !annules.is_empty() {
                ligne += &format!(". Annulés : {}", annules.iter().map(|c| format!("{} {}", g(c, "debut"), g(c, "matiere"))).collect::<Vec<_>>().join(", "));
            }
            if !sans.is_empty() {
                ligne += &format!(". Cours de sa classe où il ne va PAS (PAI) : {}", sans.iter().map(|c| format!("{} {}", g(c, "debut"), g(c, "matiere"))).collect::<Vec<_>>().join(", "));
            }
            l.push(format!("{ligne}."));
        }
        let devoirs = liste(p, "devoirs");
        if !devoirs.is_empty() {
            let d: Vec<String> = devoirs
                .iter()
                .take(12)
                .map(|d| {
                    format!(
                        "{} pour {} ({}) : {}{}{}",
                        g(d, "matiere"),
                        ou(d, "pour_quand", ""),
                        date_fr(d.get("pour").unwrap_or(&Value::Null)),
                        tranche(&gd(d, "texte", ""), 160),
                        if vrai(&d["fait"]) { " (déjà fait)" } else { "" },
                        if vrai(&d["cours_manque"]) { " (il ne va pas à ce cours : PAI, il n'y était peut-être pas)" } else { "" }
                    )
                })
                .collect();
            l.push(format!("  Devoirs à faire : {}.", d.join(" ; ")));
        } else {
            l.push("  Devoirs : rien à faire.".into());
        }
        let notes = liste(p, "notes");
        if vrai(&p["notes_masquees"]) {
            l.push("  Notes : l'utilisateur a choisi de masquer ses notes. N'en parle pas et ne donne aucune note ni moyenne, même si on te le demande : dis-lui qu'elles sont masquées dans les réglages de l'île.".into());
        } else if !notes.is_empty() {
            let n: Vec<String> = notes
                .iter()
                .map(|n| {
                    format!(
                        "{} : {}{}, le {}",
                        g(n, "matiere"),
                        note_fr(n.get("note").unwrap_or(&Value::Null)),
                        if vrai(&n["moyenne_classe"]) { format!(" (moyenne de la classe {})", py(&n["moyenne_classe"])) } else { String::new() },
                        date_fr(n.get("date").unwrap_or(&Value::Null))
                    )
                })
                .collect();
            l.push(format!("  Dernières notes (de la plus récente à la plus ancienne) : {}.", n.join(" ; ")));
        }
        if !vrai(&p["notes_masquees"]) && vrai(&p["moyenne_generale"]) {
            l.push(format!("  Moyenne générale : {}.", py(&p["moyenne_generale"])));
        }
        for msg in liste(p, "messages_non_lus").iter().take(5) {
            l.push(format!("  Message Pronote non lu de {} : « {} » ({}).", g(msg, "de"), g(msg, "sujet"), gd(msg, "quand", "")));
        }
        for act in liste(p, "actualites_non_lues").iter().take(3) {
            l.push(format!("  Actualité non lue : « {} » de {} : {}", g(act, "titre"), g(act, "de"), tranche(&gd(act, "texte", ""), 150)));
        }
    } else if vrai(&p["desactive"]) {
        l.push("PRONOTE : désactivé par l'utilisateur. N'en parle pas et ne propose pas de le connecter.".into());
    } else {
        l.push("PRONOTE : pas connecté dans la barre Givre.".into());
    }

    let mails = e.get("mails").cloned().unwrap_or(Value::Null);
    if mails.is_object() && vrai(&mails["desactive"]) {
        l.push("MAILS : désactivés par l'utilisateur. N'en parle pas et ne propose pas de les connecter.".into());
    } else if mails.is_object() && !mails.get("connecte").map(vrai).unwrap_or(true) {
        l.push("MAILS : aucun compte connecté dans la barre Givre.".into());
    } else if let Some(liste_mails) = mails.as_array().filter(|a| !a.is_empty()) {
        l.push(format!("MAILS IMPORTANTS ({} mails non lus en tout) :", e.get("mails_non_lus").map(py).unwrap_or_else(|| liste_mails.len().to_string())));
        for x in liste_mails.iter().take(8) {
            l.push(format!("  n°{} [{}] de {} le {} : « {} » — {}", g(x, "n"), g(x, "niveau"), g(x, "de"), g(x, "date"), g(x, "sujet"), tranche(&gd(x, "extrait", ""), 140)));
        }
    } else if !vrai(&mails) {
        l.push(format!("MAILS : aucun mail important ({} non lus en tout).", gd(e, "mails_non_lus", "0")));
    }

    let minuteurs = liste(e, "minuteurs");
    if !minuteurs.is_empty() {
        let t: Vec<String> = minuteurs
            .iter()
            .map(|t| {
                let r = entier(t.get("restant_s"));
                format!("{} : reste {} min {} s{}", ou(t, "nom", "sans nom"), r.div_euclid(60), r.rem_euclid(60), if vrai(&t["pause"]) { " (en pause)" } else { "" })
            })
            .collect();
        l.push(format!("MINUTEURS EN COURS : {}.", t.join(" ; ")));
    } else {
        l.push("MINUTEURS : aucun.".into());
    }
    let al = e.get("alarme").filter(|v| vrai(v)).unwrap_or(&vide);
    l.push(format!(
        "ALARME : {}{}.",
        if vrai(&al["active"]) { format!("réglée à {}", gd(al, "heure", "")) } else { "désactivée".to_string() },
        if vrai(&al["sonne"]) { format!(", elle sonne en ce moment ({})", py(&al["sonne"])) } else { String::new() }
    ));
    let ch = e.get("chrono").filter(|v| vrai(v)).unwrap_or(&vide);
    if vrai(&ch["en_marche"]) || vrai(&ch["secondes"]) {
        l.push(format!("CHRONO : {} secondes, en marche : {}.", entier(ch.get("secondes")), oui(&ch["en_marche"])));
    }

    let discord: Vec<Value> = liste(e, "discord").into_iter().filter(|d| est_message_prive(&gd(d, "de", ""))).collect();
    if !discord.is_empty() {
        let t: Vec<String> =
            discord.iter().take(6).map(|d| format!("{} {} : « {} »", g(d, "heure"), nom_de(d, "de"), tranche(&nom_de(d, "texte"), 120))).collect();
        l.push(format!("DISCORD, derniers messages privés reçus : {}.", t.join(" ; ")));
    } else if vrai(&e["discord_non_lus_chrome"]) {
        l.push(format!("DISCORD : {} message(s) non lu(s) dans Chrome.", py(&e["discord_non_lus_chrome"])));
    }

    match e.get("telephone") {
        Some(Value::Array(t)) if !t.is_empty() => {
            l.push(format!(
                "TÉLÉPHONE (reçu par « Mobile connecté », du plus récent au plus ancien) : {}.",
                t.iter().take(8).map(element_telephone).collect::<Vec<_>>().join(" ; ")
            ));
        }
        Some(Value::Object(_)) => l.push("TÉLÉPHONE : rien reçu (le téléphone n'est pas relié par « Mobile connecté », ou ses notifications ne sont pas activées).".into()),
        _ => {}
    }
    l.join("\n")
}

/// « demain », « lundi », « apres demain »… -> une date (demain si on ne comprend pas).
pub fn jour_vise(texte: &str, aujourdhui: &Dt) -> Dt {
    let auj = Dt { heure: 0, minute: 0, seconde: 0, ..*aujourdhui };
    let t = normaliser(texte);
    if t.contains("apres demain") || t.contains("apres-demain") {
        return auj.ajouter(2 * 86400);
    }
    if t.contains("aujourd") {
        return auj;
    }
    for (i, nom) in JOURS.iter().enumerate() {
        if t.contains(nom) {
            let ecart = (i as i64 - auj.jour_semaine()).rem_euclid(7);
            return auj.ajouter(if ecart == 0 { 7 } else { ecart } * 86400);
        }
    }
    auj.ajouter(86400)
}

/// (matières des cours où l'élève VA, devoirs pour ce jour) pour la date iso. Les cours annulés, ceux où il n'y
/// va pas (PAI) et ses créneaux perso ne comptent pas.
pub fn sac_du_jour(pronote: &Value, iso: &str) -> (Vec<String>, Vec<Value>) {
    let mut matieres: Vec<String> = Vec::new();
    for j in liste(pronote, "semaine") {
        if j["date"] != iso {
            continue;
        }
        for c in liste(&j, "cours") {
            if vrai(&c["annule"]) || vrai(&c["n_y_va_pas"]) || vrai(&c["perso"]) {
                continue;
            }
            let m = if vrai(&c["matiere"]) { py(&c["matiere"]).trim().to_string() } else { String::new() };
            if !m.is_empty() && !matieres.contains(&m) {
                matieres.push(m);
            }
        }
    }
    let devoirs = liste(pronote, "devoirs").into_iter().filter(|d| d["pour"] == iso && !vrai(&d["fait"])).collect();
    (matieres, devoirs)
}

fn etat_barre(ctx: &jarvis_registre::Ctx) -> Value {
    ctx.barre().get("/etat").unwrap_or_else(|| json!({}))
}

impl Module for GivreInfos {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();

        let c = ctx.clone();
        reg.outil("etat_pronote", "Dit si Pronote est bien connecté.", vec![], &[], move |_a| {
            let e = etat_barre(&c);
            let p = e.get("pronote").filter(|v| vrai(v)).cloned().unwrap_or_else(|| json!({}));
            if !vrai(&e["ok"]) {
                return Resultat::echec("Ma barre n'est pas lancée, donc je n'ai pas accès à Pronote.");
            }
            if vrai(&p["desactive"]) {
                return Resultat::dire("Pronote est désactivé. Pour le remettre : grande île, page Comptes, bouton Réactiver.");
            }
            if !vrai(&p["connecte"]) {
                return Resultat::echec("Non, Pronote n'est pas connecté. Fais un clic droit sur la barre, puis Paramètres, Comptes, Pronote.");
            }
            if vrai(&p["erreur"]) {
                return Resultat::echec(format!(
                    "Pas vraiment : la connexion à Pronote ne marche plus, mes infos datent du {}. Refais le QR code : clic droit sur la barre, puis Paramètres, Comptes, Pronote.",
                    g(&p, "mis_a_jour")
                ));
            }
            Resultat::dire(format!("Oui, je suis connecté à Pronote. Dernière mise à jour : {}.", g(&p, "mis_a_jour")))
        });
        reg.cacher_a_ia("etat_pronote");
        reg.regle(
            r"^(?:es tu|t'es|tu es|est ce que tu es) (?:bien )?connecte (?:a|sur|avec) pronote$|^(?:est ce que )?pronote (?:marche|fonctionne|est connecte)(?: bien)?$",
            25,
            |_m, _t| Some(vec![appel("etat_pronote", json!({}))]),
        );

        let c = ctx.clone();
        reg.contexte(move |_q| {
            let e = c.barre().get("/etat");
            match e.filter(|e| vrai(&e["ok"])) {
                Some(e) => format!("DONNÉES DE LA BARRE GIVRE (à jour) :\n{}", resume(&e)),
                None => "La barre Givre n'est pas lancée : pas d'accès à Pronote, aux mails ni aux minuteurs de l'île.".to_string(),
            }
        });

        let c = ctx.clone();
        reg.outil(
            "ouvrir_givre",
            "Ouvre à l'écran Pronote, la boîte mail, un mail précis ou la liste des devoirs (seulement si on te demande de les OUVRIR ou de les AFFICHER, pas pour répondre à une question).",
            vec![
                ("quoi", Param::schema(json!({"type": "string", "enum": ["pronote", "mails", "mail", "devoirs"]}))),
                ("n", Param::schema(json!({"type": "integer", "description": "numéro du mail (n°) quand quoi = mail"}))),
            ],
            &["quoi"],
            move |a| {
                let quoi = normaliser(&a.texte("quoi").unwrap_or_default());
                let quoi = match quoi.as_str() {
                    "boite mail" => "mails".to_string(),
                    "devoir" => "devoirs".to_string(),
                    "notes" | "emploi du temps" => "pronote".to_string(),
                    autre => autre.to_string(),
                };
                let n = a.entier("n").unwrap_or(0);
                if crate::partage::vrai(&c.barre().post("/ouvrir", &json!({"quoi": quoi, "n": n}))) {
                    return Resultat::dire(match quoi.as_str() {
                        "pronote" => "J'ouvre Pronote.",
                        "mails" => "J'ouvre ta boîte mail.",
                        "mail" => "J'ouvre ce mail.",
                        "devoirs" => "Voici tes devoirs.",
                        _ => "C'est ouvert.",
                    });
                }
                Resultat::echec("Il faut que la barre Givre soit lancée pour ça.")
            },
        );
        // Pas proposé à l'IA (elle l'appelait au lieu de LIRE la météo) : seulement « actualise la météo ».
        let c = ctx.clone();
        reg.outil("actualiser_meteo", "Télécharge de nouveau la météo.", vec![], &[], move |_a| {
            Resultat::dire(if crate::partage::vrai(&c.barre().post("/meteo/actualiser", &json!({}))) { "Je mets la météo à jour." } else { "La barre Givre n'est pas lancée." })
        });
        reg.cacher_a_ia("actualiser_meteo");
        reg.regle(r"^(?:actualise|rafraichis|mets a jour|recharge) la meteo$", 30, |_m, _t| Some(vec![appel("actualiser_meteo", json!({}))]));

        reg.regle(r"^(?:ouvre|ouvrir|affiche|montre)(?: moi)? (?:pronote|mon pronote|l'appli pronote)$", 30, |_m, _t| {
            Some(vec![appel("ouvrir_givre", json!({"quoi": "pronote"}))])
        });
        reg.regle(r"^(?:ouvre|ouvrir|affiche|montre)(?: moi)? (?:mes mails|ma boite mail|mes e ?mails|mes courriers|ma messagerie)$", 30, |_m, _t| {
            Some(vec![appel("ouvrir_givre", json!({"quoi": "mails"}))])
        });
        reg.regle(r"^(?:ouvre|ouvrir|affiche|montre)(?: moi)? (?:mes devoirs|les devoirs|mon cahier de textes?)$", 30, |_m, _t| {
            Some(vec![appel("ouvrir_givre", json!({"quoi": "devoirs"}))])
        });

        let c = ctx.clone();
        reg.outil(
            "liste_du_sac",
            "Dit ce qu'il faut mettre dans le sac pour un jour (demain par défaut), d'après les cours et les devoirs de Pronote.",
            vec![("jour", Param::texte("demain, après-demain, ou un jour de la semaine (lundi…)"))],
            &[],
            move |a| liste_du_sac(&c, &a.texte("jour").unwrap_or_else(|| "demain".into())),
        );
        reg.regle(
            concat!(
                r"^(?:qu'est ce que |que |quoi )?(?:je dois|dois je|il faut que je|faut il|faut il que je) (?:mettre|prendre|",
                r"emporter|avoir) (?:dans )?(?:mon|le) sac(?: pour| de)? ?(?P<j>demain|apres demain|aujourd'hui|lundi|mardi|",
                r"mercredi|jeudi|vendredi|samedi|dimanche)?$",
                r"|^(?:prepare|fais|donne)(?: moi)? (?:mon|le|ma liste du) sac(?: pour| de)? ?(?P<j2>demain|apres demain|",
                r"aujourd'hui|lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche)?$",
                r"|^(?:mon|le) sac (?:pour|de) (?P<j3>demain|apres demain|aujourd'hui|lundi|mardi|mercredi|jeudi|vendredi|",
                r"samedi|dimanche)$"
            ),
            25,
            |m, _t| {
                let j = m.name("j").or(m.name("j2")).or(m.name("j3")).map(|g| g.as_str()).unwrap_or("demain");
                Some(vec![appel("liste_du_sac", json!({"jour": j}))])
            },
        );
    }
}

fn liste_du_sac(ctx: &jarvis_registre::Ctx, jour: &str) -> Resultat {
    let e = etat_barre(ctx);
    let p = e.get("pronote").filter(|v| vrai(v)).cloned().unwrap_or_else(|| json!({}));
    if !vrai(&e["ok"]) {
        return Resultat::echec("Ma barre n'est pas lancée, donc je ne vois pas ton emploi du temps.");
    }
    if !vrai(&p["connecte"]) {
        return Resultat::echec("Pronote n'est pas connecté, je ne peux pas voir tes cours pour préparer ton sac.");
    }
    let d = jour_vise(jour, &Dt::maintenant());
    let iso = d.date_iso();
    if !liste(&p, "semaine").iter().any(|j| j["date"] == iso.as_str()) {
        return Resultat::echec(format!("Je n'ai pas ton emploi du temps pour {}.", date_fr(&json!(iso))));
    }
    let (matieres, devoirs) = sac_du_jour(&p, &iso);
    if matieres.is_empty() {
        return Resultat::dire(format!("Tu n'as pas cours {} : pas besoin de sac pour l'école.", date_fr(&json!(iso))));
    }
    let texte = format!(
        "SAC POUR {}. Cours où l'élève va, dans l'ordre : {}. {}Fais une liste courte de ce qu'il doit mettre dans son sac (cahiers, livres, affaires spéciales comme la tenue de sport pour l'EPS, calculatrice, matériel de dessin…), en le tutoyant, en 2 à 4 phrases.",
        date_fr(&json!(iso)).to_uppercase(),
        matieres.join(", "),
        if devoirs.is_empty() {
            "Aucun devoir pour ce jour. ".to_string()
        } else {
            format!("Devoirs pour ce jour : {}. ", devoirs.iter().map(|x| format!("{} : {}", g(x, "matiere"), tranche(&gd(x, "texte", ""), 150))).collect::<Vec<_>>().join(" ; "))
        }
    );
    Resultat::dire(format!("Pour {}, tu as : {}.", date_fr(&json!(iso)), matieres.join(", "))).avec_pour_ia(texte)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::partage::faux;
    use jarvis_registre::{Ctx, HoteMuet, Pont};
    use std::sync::Arc;

    fn etat_complet() -> Value {
        json!({"ok": true, "jour": "samedi 28 novembre", "heure": "10:05",
          "meteo": {"ville": "Lyon", "actuelle": {"temperature": 7.5, "ressenti": 5, "ciel": "couvert", "vent_kmh": 12, "humidite": 80, "lever": "07:50"},
                    "prochaines_heures": [{"heure": "11h", "temperature": 8, "ciel": "nuageux"}], "prochains_jours": [{"jour": "dim", "min": 2, "max": 9, "ciel": "pluie"}]},
          "pronote": {"connecte": true, "eleve": "Léo", "classe": "4e B", "mis_a_jour": "2026-11-28 09:00", "pai": false,
            "prochain_cours": {"matiere": "Maths", "debut": "10:30", "dans": "dans 25 min"},
            "cours_aujourdhui": [{"debut": "10:30", "fin": "11:30", "matiere": "Maths", "salle": "B12", "annule": false}, {"debut": "11:30", "fin": "12:30", "matiere": "EPS", "annule": true}],
            "cours_demain": [],
            "semaine": [{"jour": "lundi", "date": "2026-11-30", "cours": [{"debut": "08:00", "fin": "09:00", "matiere": "Français"}, {"debut": "09:00", "fin": "10:00", "matiere": "Sport", "n_y_va_pas": "PAI"}]}],
            "devoirs": [{"matiere": "Maths", "pour_quand": "lundi", "pour": "2026-11-30", "texte": "Exercice 4 page 12", "fait": false}],
            "notes": [{"matiere": "Anglais", "note": "Abs/20", "date": "2026-11-20"}, {"matiere": "Maths", "note": "15/20", "moyenne_classe": "11,2", "date": "2026-11-21"}],
            "moyenne_generale": "13,5", "messages_non_lus": [{"de": "M. Dupont", "sujet": "Sortie", "quand": "hier"}], "actualites_non_lues": []},
          "mails": [{"n": 1, "niveau": "important", "de": "Collège", "date": "27/11", "sujet": "Réunion", "extrait": "Bonjour"}], "mails_non_lus": 3,
          "minuteurs": [{"nom": "", "restant_s": 125, "pause": true}], "alarme": {"active": true, "heure": "07:00"}, "chrono": {"en_marche": true, "secondes": 12.7},
          "discord": [{"de": "Tom", "texte": "salut", "heure": "09:50"}, {"de": "Léa (#général, Serveur)", "texte": "x", "heure": "09:51"}],
          "telephone": [{"type": "sms", "de": "Maman", "texte": "code 482913", "heure": "09:00"}]})
    }

    #[test]
    fn resume_complet() {
        let r = resume(&etat_complet());
        let lignes: Vec<&str> = r.lines().collect();
        assert_eq!(lignes[0], "Aujourd'hui : samedi 28 novembre, il est 10:05.");
        assert_eq!(lignes[1], "MÉTÉO (Lyon) : 7.5°C, ressenti 5°C, couvert, vent 12 km/h, humidité 80 %, lever 07:50, coucher ?.");
        assert_eq!(lignes[2], "  Prochaines heures : 11h 8° nuageux.");
        assert_eq!(lignes[3], "  Prochains jours : dim 2° à 9° pluie.");
        assert_eq!(lignes[4], "PRONOTE (élève Léo, 4e B, mis à jour : 2026-11-28 09:00) :");
        assert!(r.contains("  Prochain cours : Maths à 10:30 (dans 25 min)."));
        assert!(r.contains("  Cours aujourd'hui : 10:30-11:30 Maths salle B12 ; 11:30-12:30 EPS (ANNULÉ)."));
        assert!(r.contains("  Cours demain : aucun cours."));
        assert!(r.contains("  Emploi du temps du lundi (lundi 30 novembre) : 08:00-09:00 Français. Cours de sa classe où il ne va PAS (PAI) : 09:00 Sport."));
        assert!(r.contains("  Devoirs à faire : Maths pour lundi (lundi 30 novembre) : Exercice 4 page 12."));
        assert!(r.contains("  Dernières notes (de la plus récente à la plus ancienne) : Anglais : absent (pas de note), le vendredi 20 novembre ; Maths : 15/20 (moyenne de la classe 11,2), le samedi 21 novembre."));
        assert!(r.contains("  Moyenne générale : 13,5."));
        assert!(r.contains("  Message Pronote non lu de M. Dupont : « Sortie » (hier)."));
        assert!(r.contains("MAILS IMPORTANTS (3 mails non lus en tout) :\n  n°1 [important] de Collège le 27/11 : « Réunion » — Bonjour"));
        assert!(r.contains("MINUTEURS EN COURS : sans nom : reste 2 min 5 s (en pause)."));
        assert!(r.contains("ALARME : réglée à 07:00."));
        assert!(r.contains("CHRONO : 12 secondes, en marche : oui."));
        assert!(r.contains("DISCORD, derniers messages privés reçus : 09:50 Tom : « salut »."));
        assert!(!r.contains("Léa"));
        assert!(r.contains("TÉLÉPHONE (reçu par « Mobile connecté », du plus récent au plus ancien) : 09:00 SMS de Maman : « code (code masqué) »."));
    }

    #[test]
    fn resume_minimal() {
        let r = resume(&json!({"ok": true, "pronote": {"desactive": true}, "mails": {"connecte": false}, "telephone": {}}));
        assert_eq!(
            r,
            "Aujourd'hui : , il est .\nMÉTÉO : indisponible.\nPRONOTE : désactivé par l'utilisateur. N'en parle pas et ne propose pas de le connecter.\nMAILS : aucun compte connecté dans la barre Givre.\nMINUTEURS : aucun.\nALARME : désactivée.\nTÉLÉPHONE : rien reçu (le téléphone n'est pas relié par « Mobile connecté », ou ses notifications ne sont pas activées)."
        );
        assert!(resume(&json!({})).contains("PRONOTE : pas connecté dans la barre Givre."));
        assert!(resume(&json!({})).contains("MAILS : aucun mail important (0 non lus en tout)."));
    }

    #[test]
    fn formats() {
        assert_eq!(date_fr(&json!("2026-11-11")), "mercredi 11 novembre");
        assert_eq!(date_fr(&json!("n'importe quoi")), "n'importe quoi");
        assert_eq!(date_fr(&Value::Null), "None");
        assert_eq!(nettoyer_nom("\u{2068}Tom\u{2069} "), "Tom");
        assert!(est_message_prive("Tom"));
        assert!(!est_message_prive("Tom (#général, Serveur)"));
        assert!(!est_message_prive("Tom ( #général, Serveur)"));
        assert_eq!(note_fr(&json!("NN")), "dispensé ou non noté");
        let auj = Dt { annee: 2026, mois: 11, jour: 28, heure: 15, minute: 0, seconde: 0 }; // samedi
        assert_eq!(jour_vise("demain", &auj).date_iso(), "2026-11-29");
        assert_eq!(jour_vise("après-demain", &auj).date_iso(), "2026-11-30");
        assert_eq!(jour_vise("lundi", &auj).date_iso(), "2026-11-30");
        assert_eq!(jour_vise("samedi", &auj).date_iso(), "2026-12-05");
        assert_eq!(jour_vise("aujourd'hui", &auj).date_iso(), "2026-11-28");
    }

    #[test]
    fn outils_par_la_barre() {
        let etat = Arc::new(std::sync::Mutex::new(json!({"ok": true, "pronote": {"connecte": true, "mis_a_jour": "hier"}})));
        let e2 = etat.clone();
        let journal = faux::demarrer(47833, move |_m, chemin, _c| if chemin == "/etat" { e2.lock().unwrap().clone() } else { json!({"ok": true}) });
        let d = std::env::temp_dir().join("jarvis-web-givre");
        let ctx = Ctx::nouveau(json!({"givre": {"url": "http://127.0.0.1:47833"}}), d.clone(), d, Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx);
        GivreInfos.installer(&mut reg);
        assert_eq!(reg.executer("etat_pronote", json!({})).dire, "Oui, je suis connecté à Pronote. Dernière mise à jour : hier.");
        assert_eq!(reg.executer("ouvrir_givre", json!({"quoi": "devoir"})).dire, "Voici tes devoirs.");
        assert_eq!(reg.executer("ouvrir_givre", json!({"quoi": "mail", "n": 3})).dire, "J'ouvre ce mail.");
        assert_eq!(reg.executer("actualiser_meteo", json!({})).dire, "Je mets la météo à jour.");
        assert!(reg.contexte_texte("").starts_with("DONNÉES DE LA BARRE GIVRE (à jour) :\nAujourd'hui : , il est ."));
        assert_eq!(reg.executer("liste_du_sac", json!({"jour": "demain"})).dire, "Je n'ai pas ton emploi du temps pour demain.".replace("demain", &date_fr(&json!(jour_vise("demain", &Dt::maintenant()).date_iso()))));
        assert!(!reg.schemas().iter().any(|s| s["function"]["name"] == "etat_pronote" || s["function"]["name"] == "actualiser_meteo"), "cachés à l'IA");
        let j = journal.lock().unwrap();
        assert!(j.iter().any(|(_, c, b)| c == "/ouvrir" && *b == json!({"quoi": "mail", "n": 3})));
        assert!(j.iter().any(|(_, c, b)| c == "/ouvrir" && *b == json!({"quoi": "devoirs", "n": 0})));
        drop(j);
        // sac : un jour avec cours
        let demain = jour_vise("demain", &Dt::maintenant()).date_iso();
        *etat.lock().unwrap() = json!({"ok": true, "pronote": {"connecte": true, "semaine": [{"date": demain, "cours": [{"matiere": "Maths"}, {"matiere": "Maths"}, {"matiere": "EPS", "perso": true}, {"matiere": "Art"}]}],
            "devoirs": [{"pour": demain, "matiere": "Maths", "texte": "Ex 1", "fait": false}, {"pour": demain, "matiere": "Art", "texte": "x", "fait": true}]}});
        let r = reg.executer("liste_du_sac", json!({}));
        assert!(r.dire.ends_with(": Maths, Art."), "{}", r.dire);
        assert!(r.pour_ia.contains("Cours où l'élève va, dans l'ordre : Maths, Art. Devoirs pour ce jour : Maths : Ex 1. Fais une liste courte"), "{}", r.pour_ia);
    }

    #[test]
    fn regles_comme_le_python() {
        let d = std::env::temp_dir().join("jarvis-web-givre");
        let ctx = Ctx::nouveau(json!({}), d.clone(), d, Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx);
        GivreInfos.installer(&mut reg);
        let a = |t: &str| reg.avant(t).json();
        assert_eq!(a("Pronote marche ?"), json!({"appels": [["etat_pronote", {}]]}));
        assert_eq!(a("es-tu connecté à Pronote"), json!({"appels": [["etat_pronote", {}]]}));
        assert_eq!(a("actualise la météo"), json!({"appels": [["actualiser_meteo", {}]]}));
        assert_eq!(a("ouvre Pronote"), json!({"appels": [["ouvrir_givre", {"quoi": "pronote"}]]}));
        assert_eq!(a("ouvre mes mails"), json!({"appels": [["ouvrir_givre", {"quoi": "mails"}]]}));
        assert_eq!(a("montre-moi mes devoirs"), json!({"appels": [["ouvrir_givre", {"quoi": "devoirs"}]]}));
        assert_eq!(a("qu'est-ce que je dois mettre dans mon sac pour demain"), json!({"appels": [["liste_du_sac", {"jour": "demain"}]]}));
        assert_eq!(a("prépare mon sac lundi"), json!({"appels": [["liste_du_sac", {"jour": "lundi"}]]}));
        assert_eq!(a("mon sac pour mardi"), json!({"appels": [["liste_du_sac", {"jour": "mardi"}]]}));
        assert_eq!(a("que dois-je prendre dans le sac"), json!({"appels": [["liste_du_sac", {"jour": "demain"}]]}));
    }
}
