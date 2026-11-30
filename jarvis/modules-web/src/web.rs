//! Sites web et recherches : « ouvre YouTube », « cherche des chats sur YouTube », onglets de Chrome (par
//! l'extension de Jarvis, ctx.pont()). (modules/web.py)

use crate::partage::{est_application, ouvrir_systeme, outil_hote};
use crate::winhttp::{get, quote_plus};
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel, normaliser};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub struct Web;

pub const RECHERCHES: [(&str, &str); 5] = [
    ("google", "https://www.google.com/search?q={}"),
    ("youtube", "https://www.youtube.com/results?search_query={}"),
    ("wikipedia", "https://fr.wikipedia.org/w/index.php?search={}"),
    ("images", "https://www.google.com/search?tbm=isch&q={}"),
    ("maps", "https://www.google.com/maps/search/{}"),
];
/// Sites qu'on ferme par leurs onglets même s'ils ne sont pas dans [sites] de config.toml.
const CONNUS: [&str; 18] = [
    "youtube", "pronote", "netflix", "twitch", "gmail", "instagram", "tiktok", "google", "wikipedia", "chatgpt", "ent", "vinted", "amazon", "outlook",
    "hotmail", "twitter", "facebook", "reddit",
];
const NAVIGATEUR: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

fn rx(cache: &'static OnceLock<Regex>, motif: &str) -> &'static Regex {
    cache.get_or_init(|| Regex::new(motif).unwrap_or_else(|e| panic!("{motif} : {e}")))
}

/// [(id, titre)] des premières vraies vidéos (sans pubs ni Shorts) d'une page de résultats YouTube.
pub fn premieres_videos(html: &str, n: usize) -> Vec<(String, String)> {
    // Les vraies vidéos sont des « videoRenderer » ; pubs (adSlotRenderer, promotedVideoRenderer) et Shorts
    // (reelItemRenderer) ne sont pas pris.
    static VIDEO: OnceLock<Regex> = OnceLock::new();
    let re = rx(&VIDEO, r#"(?s)"videoRenderer":\{"videoId":"(?P<id>[A-Za-z0-9_-]{11})".{0,3000}?"title":\{"runs":\[\{"text":"(?P<titre>(?:[^"\\]|\\.)*)""#);
    let mut vus: Vec<String> = Vec::new();
    let mut res = Vec::new();
    for m in re.captures_iter(html) {
        let id = m["id"].to_string();
        if vus.contains(&id) {
            continue;
        }
        vus.push(id.clone());
        let brut = &m["titre"];
        let titre = serde_json::from_str::<String>(&format!("\"{brut}\"")).unwrap_or_else(|_| brut.to_string());
        res.push((id, titre));
        if res.len() >= n {
            break;
        }
    }
    res
}

fn chercher_youtube(requete: &str) -> Result<Vec<(String, String)>, String> {
    let url = format!("https://www.youtube.com/results?search_query={}&hl=fr", quote_plus(requete));
    let (code, html) = get(&url, &[("User-Agent", NAVIGATEUR), ("Accept-Language", "fr-FR,fr;q=0.9"), ("Cookie", "CONSENT=YES+cb; SOCS=CAI")], 8000)?;
    if code >= 400 {
        return Err(format!("HTTP {code}"));
    }
    Ok(premieres_videos(&html, 5))
}

/// (netloc, path, query) d'une adresse (`urllib.parse.urlparse`).
fn urlparse(url: &str) -> (String, String, String) {
    let reste = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let reste = reste.split('#').next().unwrap_or("");
    let (avant_q, query) = match reste.split_once('?') {
        Some((a, q)) => (a, q.to_string()),
        None => (reste, String::new()),
    };
    match avant_q.find('/') {
        Some(i) => (avant_q[..i].to_string(), avant_q[i..].to_string(), query),
        None => (avant_q.to_string(), String::new(), query),
    }
}

fn sans_www(h: &str) -> String {
    h.strip_prefix("www.").unwrap_or(h).to_string()
}

fn decoder_url(s: &str) -> String {
    let octets = s.as_bytes();
    let mut sortie = Vec::new();
    let mut i = 0;
    while i < octets.len() {
        match octets[i] {
            b'+' => sortie.push(b' '),
            b'%' if i + 2 < octets.len() => match std::str::from_utf8(&octets[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(b) => {
                    sortie.push(b);
                    i += 2;
                }
                None => sortie.push(b'%'),
            },
            b => sortie.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&sortie).into_owned()
}

/// La config et les commandes d'onglets : l'état de ce module.
pub struct Site {
    ctx: Ctx,
    sites: HashMap<String, String>,
}

impl Site {
    pub fn new(ctx: &Ctx) -> Site {
        let sites = ctx
            .config()
            .get("sites")
            .and_then(Value::as_object)
            .map(|o| o.iter().map(|(k, v)| (normaliser(k), v.as_str().unwrap_or("").to_string())).collect())
            .unwrap_or_default();
        Site { ctx: ctx.clone(), sites }
    }

    pub fn url_de(&self, site: &str) -> Option<String> {
        static SUR_CHROME: OnceLock<Regex> = OnceLock::new();
        static SUR_CHROME2: OnceLock<Regex> = OnceLock::new();
        static HTTP: OnceLock<Regex> = OnceLock::new();
        static DOMAINE: OnceLock<Regex> = OnceLock::new();
        let n = normaliser(site);
        let n = n.strip_prefix("le site ").unwrap_or(&n);
        let n = n.strip_prefix("site ").unwrap_or(n).trim().to_string();
        let cle = rx(&SUR_CHROME, r" (?:sur|dans|avec|en) (?:google )?chrome$").replace(&n, "").trim().to_string();
        let site = rx(&SUR_CHROME2, r"(?i)\s+(?:sur|dans|avec|en)\s+(?:google\s+)?chrome\s*$").replace(site.trim(), "").into_owned();
        if let Some(u) = self.sites.get(&cle) {
            return Some(u.clone());
        }
        let s = site.trim();
        if rx(&HTTP, r"^https?://\S+$").is_match(s) {
            return Some(s.to_string()); // adresse complète (ex. un lien trouvé par web_search) : telle quelle
        }
        let bas = s.to_lowercase();
        if rx(&DOMAINE, r"^[a-z0-9-]+(\.[a-z0-9-]+)+(/\S*)?$").is_match(&bas) {
            let sans = bas.strip_prefix("https://").unwrap_or(&bas);
            let sans = sans.strip_prefix("http://").unwrap_or(sans);
            return Some(format!("https://{sans}"));
        }
        None
    }

    /// Une commande à l'extension ; `{"ok": false, "erreur": "extension"}` si elle n'est pas connectée.
    pub fn commande_onglet(&self, commande: &str, delai: f64, params: Value) -> Value {
        if !self.ctx.pont().connecte() {
            return json!({"ok": false, "erreur": "extension"});
        }
        let mut c = json!({"commande": commande});
        if let Value::Object(p) = params {
            for (k, v) in p {
                c[k] = v;
            }
        }
        self.ctx.extension(c, Duration::from_secs_f64(delai))
    }

    /// Dans Chrome, par l'extension (nouvel onglet, Chrome devant) ; sinon dans le navigateur par défaut.
    pub fn ouvrir_url(&self, url: &str) {
        if self.commande_onglet("ouvrir", 5.0, json!({"url": url}))["ok"].as_bool().unwrap_or(false) {
            return;
        }
        ouvrir_systeme(url);
    }

    pub fn ouvrir_site(&self, site: &str) -> Resultat {
        let Some(url) = self.url_de(site) else {
            // « ouvre le site Chrome » : l'IA confond parfois site et application
            if est_application(&self.ctx, site) {
                if let Some(r) = outil_hote(&self.ctx, "lancer_application", json!({"nom": site}), Duration::from_secs(30)) {
                    let (ok, dire, _) = crate::partage::resultat_de(&r);
                    return if ok { Resultat::dire(dire) } else { Resultat::echec(dire) };
                }
            }
            return Resultat::echec(format!("Je ne connais pas le site {site}."));
        };
        // Le site est déjà ouvert dans Chrome ? On remet son onglet devant au lieu d'en ouvrir un deuxième.
        let (netloc, chemin, query) = urlparse(&url);
        if (chemin.is_empty() || chemin == "/") && query.is_empty() {
            let r = self.commande_onglet("onglet_aller", 3.0, json!({"cherche": sans_www(&netloc)}));
            if r["ok"].as_bool().unwrap_or(false) {
                self.ctx.info(&format!("site déjà ouvert : {url}"));
                return Resultat::dire(format!("{} est déjà ouvert : je te remets dessus.", site.trim()));
            }
        }
        self.ouvrir_url(&url);
        self.ctx.info(&format!("site : {url}"));
        static HTTP: OnceLock<Regex> = OnceLock::new();
        let nom = if rx(&HTTP, r"^https?://").is_match(site.trim()) { sans_www(&netloc) } else { site.trim().to_string() };
        Resultat::dire(format!("J'ouvre {nom}."))
    }

    fn echec_onglet(&self, r: &Value, cherche: &str) -> Resultat {
        let erreur = match &r["erreur"] {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        if erreur == "extension" || erreur.contains("pas connectée") {
            return Resultat::echec("L'extension Jarvis n'est pas branchée dans Chrome : je ne vois pas tes onglets.");
        }
        if erreur.contains("commande inconnue") {
            return Resultat::echec("Recharge l'extension Jarvis dans Chrome (page chrome://extensions, bouton ↻) : elle ne sait pas encore gérer les onglets.");
        }
        Resultat::echec(format!("Je ne trouve pas d'onglet {cherche} dans Chrome."))
    }

    pub fn aller_onglet(&self, cherche: &str) -> Resultat {
        let cherche = nettoyer_onglet(cherche);
        let r = self.commande_onglet("onglet_aller", 5.0, json!({"cherche": cherche}));
        if !r["ok"].as_bool().unwrap_or(false) {
            return self.echec_onglet(&r, &cherche);
        }
        let titre = r["titre"].as_str().filter(|t| !t.is_empty()).unwrap_or(&cherche);
        Resultat::dire(format!("Je te remets sur l'onglet {titre}."))
    }

    pub fn fermer_onglet(&self, cherche: &str, garder_un: bool) -> Resultat {
        let cherche = nettoyer_onglet(cherche);
        let pluriel = |n: i64| if n > 1 { "s" } else { "" };
        if cherche.is_empty() || ["en double", "en trop", "doublons", "doubles"].contains(&cherche.as_str()) {
            let r = self.commande_onglet("onglet_doublons", 5.0, json!({}));
            if !r["ok"].as_bool().unwrap_or(false) {
                return self.echec_onglet(&r, "");
            }
            let n = r["fermes"].as_i64().unwrap_or(0);
            return Resultat::dire(if n == 0 { "Aucun onglet en double.".to_string() } else { format!("J'ai fermé {n} onglet{} en double.", pluriel(n)) });
        }
        let mut r = self.commande_onglet("onglet_fermer", 5.0, json!({"cherche": cherche, "garder_un": garder_un}));
        let url = self.url_de(&cherche);
        if !r["ok"].as_bool().unwrap_or(false) && r["erreur"] != "extension" {
            if let Some(url) = url {
                // « pronote » : le titre de l'onglet ne dit pas toujours « Pronote », mais son adresse, oui
                let hote = sans_www(&urlparse(&url).0);
                if !hote.is_empty() && hote != cherche {
                    r = self.commande_onglet("onglet_fermer", 5.0, json!({"cherche": hote, "garder_un": garder_un}));
                }
            }
        }
        if !r["ok"].as_bool().unwrap_or(false) {
            return self.echec_onglet(&r, &cherche);
        }
        let n = r["fermes"].as_i64().unwrap_or(0);
        if garder_un {
            if n == 0 {
                return Resultat::dire(format!("Tu n'as qu'un seul onglet {cherche}."));
            }
            return Resultat::dire(format!("J'ai fermé {n} onglet{} {cherche} en trop : je garde « {} ».", pluriel(n), r["garde"].as_str().unwrap_or("")));
        }
        Resultat::dire(if n == 1 { format!("J'ai fermé l'onglet {cherche}.") } else { format!("J'ai fermé {n} onglets {cherche}.") })
    }

    pub fn recherche_web(&self, requete: &str, ou: &str) -> Resultat {
        let ou = normaliser(if ou.is_empty() { "google" } else { ou });
        let (nom, modele) = RECHERCHES.iter().find(|(k, _)| ou.contains(k)).copied().unwrap_or(RECHERCHES[0]);
        self.ouvrir_url(&modele.replace("{}", &quote_plus(requete)));
        let mut c = nom.chars();
        let nom_maj: String = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
        Resultat::dire(format!("Je cherche « {requete} » sur {nom_maj}."))
    }

    pub fn jouer_youtube(&self, recherche: &str) -> Resultat {
        let mut recherche = recherche.trim().to_string();
        if recherche.is_empty() {
            let r = self.commande_onglet("onglet_texte", 6.0, json!({}));
            let q = urlparse(r["url"].as_str().unwrap_or("")).2;
            let trouve = q.split('&').find_map(|kv| kv.strip_prefix("search_query=")).map(decoder_url).filter(|v| !v.is_empty());
            match trouve {
                Some(v) => recherche = v,
                None => return Resultat::echec("Dis-moi quelle vidéo chercher, par exemple : mets la première vidéo de Squeezie sur YouTube."),
            }
        }
        let videos = match chercher_youtube(&recherche) {
            Ok(v) => v,
            Err(e) => {
                self.ctx.avert(&format!("YouTube « {recherche} » : {e}"));
                Vec::new()
            }
        };
        let Some((vid, titre)) = videos.into_iter().next() else {
            self.ouvrir_url(&RECHERCHES[1].1.replace("{}", &quote_plus(&recherche)));
            return Resultat::echec(format!("Je n'arrive pas à lire les résultats de YouTube : je t'ouvre la recherche « {recherche} »."));
        };
        self.ouvrir_url(&format!("https://www.youtube.com/watch?v={vid}"));
        self.ctx.info(&format!("YouTube « {recherche} » -> {vid}"));
        Resultat::dire(if titre.is_empty() { "Je mets la première vidéo sur YouTube.".to_string() } else { format!("Je mets « {titre} » sur YouTube.") })
    }
}

fn nettoyer_onglet(cherche: &str) -> String {
    static DEBUT: OnceLock<Regex> = OnceLock::new();
    static PREP: OnceLock<Regex> = OnceLock::new();
    let c = normaliser(cherche);
    let c = rx(&DEBUT, r"^(?:l'?\s?onglet|les onglets|la page|le site|l'?\s?onglet de|onglet)\s+").replace(&c, "").into_owned();
    rx(&PREP, r"^(?:de |du |d'|sur )").replace(&c, "").trim().to_string()
}

/// `fermer_onglet` pour les autres modules (concentration).
pub fn fermer_onglet(ctx: &Ctx, cherche: &str, garder_un: bool) -> Resultat {
    Site::new(ctx).fermer_onglet(cherche, garder_un)
}

impl Module for Web {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let site = Arc::new(Site::new(&ctx));

        let s = site.clone();
        reg.outil(
            "aller_onglet",
            "Remet devant un onglet déjà ouvert dans Chrome (et Chrome au premier plan).",
            vec![("cherche", Param::texte("nom du site ou mot du titre de l'onglet, ex. youtube"))],
            &["cherche"],
            move |a| s.aller_onglet(&a.texte("cherche").unwrap_or_default()),
        );
        let s = site.clone();
        reg.outil(
            "fermer_onglet",
            "Ferme des onglets de Chrome : ceux d'un site (ex. pronote), ou les onglets en double (cherche vide), ou tous ceux d'un site sauf un (garder_un).",
            vec![
                ("cherche", Param::texte("nom du site ou mot du titre ; vide = les onglets en double")),
                ("garder_un", Param::schema(json!({"type": "boolean", "description": "vrai = garder un seul onglet de ce site"}))),
            ],
            &[],
            move |a| s.fermer_onglet(&a.texte("cherche").unwrap_or_default(), a.booleen("garder_un").unwrap_or(false)),
        );
        reg.regle(r"^(?:ferme|fermer|enleve|supprime)(?: moi)? (?:les onglets|les pages) (?:en double|en trop|doubles?)$", 12, |_m, _t| {
            Some(vec![appel("fermer_onglet", json!({"cherche": ""}))])
        });
        reg.regle(r"^(?:ferme|fermer|enleve)(?: moi)? les (?:autres onglets (?P<q1>.+)|onglets (?P<q2>.+?) en (?:double|trop))$", 12, |m, _t| {
            let q = m.name("q1").or(m.name("q2")).map(|g| g.as_str()).unwrap_or("");
            Some(vec![appel("fermer_onglet", json!({"cherche": q, "garder_un": true}))])
        });
        reg.regle(r"^(?:ferme|fermer|enleve)(?: moi)? (?:tous )?les onglets (?P<q>.+)$", 13, |m, _t| {
            Some(vec![appel("fermer_onglet", json!({"cherche": &m["q"]}))])
        });
        reg.regle(r"^(?:garde|laisse)(?: moi)? (?:qu'?\s?)?un seul (?:onglet )?(?P<q>.+)$", 13, |m, _t| {
            Some(vec![appel("fermer_onglet", json!({"cherche": &m["q"], "garder_un": true}))])
        });
        reg.regle(r"^(?:ferme|fermer|enleve|supprime)(?: moi)? (?:l'?\s?onglet|la page) (?P<q>.+)$", 13, |m, _t| {
            Some(vec![appel("fermer_onglet", json!({"cherche": &m["q"]}))])
        });
        reg.regle(r"^(?:va|vas|retourne|reviens|passe|remets?)(?: moi)?(?: sur| a)? l'?\s?onglet (?P<q>.+)$", 13, |m, _t| {
            Some(vec![appel("aller_onglet", json!({"cherche": &m["q"]}))])
        });

        let s = site.clone();
        reg.outil(
            "ouvrir_site",
            "Ouvre un site web dans Chrome (YouTube, Gmail, Netflix, Twitch… ou une adresse complète).",
            vec![("site", Param::texte("nom du site ou adresse"))],
            &["site"],
            move |a| s.ouvrir_site(&a.texte("site").unwrap_or_default()),
        );
        let s = site.clone();
        reg.outil(
            "recherche_web",
            "Ouvre une recherche dans Chrome pour que l'utilisateur la voie (Google, YouTube…). Pour trouver toi-même une réponse, utilise plutôt web_search.",
            vec![
                ("requete", Param::texte("ce qu'il faut chercher")),
                ("ou", Param::schema(json!({"type": "string", "enum": RECHERCHES.iter().map(|(k, _)| *k).collect::<Vec<_>>(), "description": "où chercher (google par défaut)"}))),
            ],
            &["requete"],
            move |a| s.recherche_web(&a.texte("requete").unwrap_or_default(), &a.texte("ou").unwrap_or_else(|| "google".into())),
        );
        let s = site.clone();
        reg.outil(
            "jouer_youtube",
            "Ouvre directement la première VRAIE vidéo YouTube d'une recherche (en sautant les publicités et les Shorts). Sans recherche : prend la page de résultats YouTube ouverte dans Chrome.",
            vec![("recherche", Param::texte("ce qu'il faut chercher sur YouTube (vide = la recherche déjà ouverte)"))],
            &[],
            move |a| s.jouer_youtube(&a.texte("recherche").unwrap_or_default()),
        );
        reg.regle(
            r"^(?:mets?|met|lance|joue|ouvre|prends?|clique sur|choisis)(?: moi)? (?:la )?premiere video(?: qui n'?\s?est pas (?:une |de )?pub(?:licite)?| sans pub(?:licite)?| pas sponsorisee)?(?: (?:de|sur|pour|avec) (?P<q>.+?))?(?: sur youtube)?$",
            11,
            |m, _t| Some(vec![appel("jouer_youtube", json!({"recherche": m.name("q").map(|g| g.as_str().trim()).unwrap_or("")}))]),
        );
        reg.regle(r"^(?:mets?|met|lance|joue)(?: moi)? (?:la video |une video |la musique |le clip )?(?P<q>.+?) sur youtube$", 39, |m, _t| {
            Some(vec![appel("jouer_youtube", json!({"recherche": &m["q"]}))])
        });

        // « Lance YouTube sur Chrome » (passe avant les applis : sinon on ouvrait juste Chrome)
        reg.regle(
            r"^(?:tu peux |peux tu )?(?:me )?(?:ouvre|ouvrir|va sur|vas sur|lance|lanche|lancer|mets?)(?: moi)? (?:le site )?(?P<site>.+?) (?:sur|dans|avec|en) (?:google )?chrome$",
            30,
            |m, _t| {
                if ["pronote", "mon pronote"].contains(&normaliser(&m["site"]).as_str()) {
                    return Some(vec![appel("ouvrir_givre", json!({"quoi": "pronote"}))]);
                }
                Some(vec![appel("ouvrir_site", json!({"site": &m["site"]}))])
            },
        );
        // « Ferme Pronote dans Chrome » / « ferme YouTube » (un site connu qui n'est pas une appli) : ferme ses onglets
        reg.regle(
            r"^(?:tu peux |peux tu )?(?:ferme|fermer|quitte|quitter|enleve)(?: moi)? (?:le site |l'onglet )?(?P<q>.+?) (?:sur|dans|de) (?:google )?chrome$",
            12,
            |m, _t| Some(vec![appel("fermer_onglet", json!({"cherche": &m["q"]}))]),
        );
        let c = ctx.clone();
        let s = site.clone();
        reg.regle(r"^(?:tu peux |peux tu )?(?:ferme|fermer|quitte|quitter)(?: moi)? (?P<q>[a-z0-9' ]+)$", 82, move |m, _t| {
            let q = &m["q"];
            if est_application(&c, q) {
                return None; // une vraie appli : fermer_application s'en occupe
            }
            (s.sites.contains_key(&normaliser(q)) || CONNUS.contains(&q)).then(|| vec![appel("fermer_onglet", json!({"cherche": q}))])
        });
        let s = site.clone();
        reg.regle(r"^(?:tu peux |peux tu )?(?:me )?(?:ouvre|ouvrir|va sur|vas sur|lance)(?: moi)? (?:le site )?(?P<site>.+)$", 85, move |m, _t| {
            s.url_de(&m["site"]).map(|_| vec![appel("ouvrir_site", json!({"site": &m["site"]}))])
        });
        reg.regle(r"^(?:cherche|recherche|trouve)(?: moi)? (?P<q>.+) sur (?P<ou>google|youtube|wikipedia|google maps|maps|images)$", 40, |m, texte| {
            static BRUT: OnceLock<Regex> = OnceLock::new();
            // on reprend la recherche dans le texte d'origine (avec les accents)
            let brut = rx(&BRUT, r"(?i)(?:cherche|recherche|trouve)(?:[- ]moi)?\s+(.+?)\s+sur\s+(\S+(?:\s\S+)?)\s*[.!?]?$").captures(texte);
            let requete = brut.map(|b| b[1].to_string()).unwrap_or_else(|| m["q"].to_string());
            Some(vec![appel("recherche_web", json!({"requete": requete, "ou": &m["ou"]}))])
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::partage::OUVERTS;
    use jarvis_registre::{HoteMuet, Pont, Sortie};
    use std::sync::mpsc::channel;

    /// Une « extension » factice : répond à chaque commande avec `reponse(commande)`.
    pub fn extension_factice(pont: &Arc<Pont>, reponse: impl Fn(&Value) -> Value + Send + 'static) -> Arc<std::sync::Mutex<Vec<Value>>> {
        let (tx, rx) = channel();
        pont.connecter(tx);
        let vues = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (v2, p2) = (vues.clone(), pont.clone());
        std::thread::spawn(move || {
            while let Ok(Sortie::Texte(t)) = rx.recv() {
                let c: Value = serde_json::from_str(&t).unwrap();
                let mut r = reponse(&c);
                r["type"] = json!("reponse");
                r["id"] = c["id"].clone();
                v2.lock().unwrap().push(c);
                p2.recevoir(&r.to_string());
            }
        });
        vues
    }

    fn banc(config: Value) -> (Registre, Ctx) {
        let d = std::env::temp_dir().join("jarvis-web-web");
        let ctx = Ctx::nouveau(config, d.clone(), d, Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx.clone());
        Web.installer(&mut reg);
        (reg, ctx)
    }

    fn cfg_sites() -> Value {
        json!({"sites": {"youtube": "https://www.youtube.com", "Pronote": "https://exemple.index-education.net/pronote/", "discord": "https://discord.com/app"}})
    }

    #[test]
    fn adresses() {
        let (_, ctx) = banc(cfg_sites());
        let s = Site::new(&ctx);
        assert_eq!(s.url_de("YouTube").as_deref(), Some("https://www.youtube.com"));
        assert_eq!(s.url_de("le site youtube sur chrome").as_deref(), Some("https://www.youtube.com"));
        assert_eq!(s.url_de("https://exemple.fr/a?b=1").as_deref(), Some("https://exemple.fr/a?b=1"));
        assert_eq!(s.url_de("Exemple.fr/page").as_deref(), Some("https://exemple.fr/page"));
        assert_eq!(s.url_de("zorglub"), None);
        assert_eq!(urlparse("https://www.youtube.com/watch?v=1#x"), ("www.youtube.com".into(), "/watch".into(), "v=1".into()));
        assert_eq!(decoder_url("chats+mignons%C3%A9"), "chats mignonsé");
        assert_eq!(nettoyer_onglet("l'onglet de youtube"), "youtube");
        assert_eq!(nettoyer_onglet("les onglets du site"), "site");
    }

    #[test]
    fn videos_sans_pubs() {
        let html = r#"{"adSlotRenderer":{"x":1}} {"promotedVideoRenderer":{"videoId":"PUBPUBPUB01","title":{"runs":[{"text":"pub"}]}}}
            {"videoRenderer":{"videoId":"abcdefghijk","thumbnail":{},"title":{"runs":[{"text":"Chat \"mignon\" été"}]}}}
            {"videoRenderer":{"videoId":"abcdefghijk","title":{"runs":[{"text":"doublon"}]}}}
            {"videoRenderer":{"videoId":"ZZZZZZZZZZZ","title":{"runs":[{"text":"Deux"}]}}}"#;
        let v = premieres_videos(html, 5);
        assert_eq!(v, vec![("abcdefghijk".to_string(), "Chat \"mignon\" été".to_string()), ("ZZZZZZZZZZZ".to_string(), "Deux".to_string())]);
    }

    #[test]
    fn onglets_par_l_extension() {
        let (reg, ctx) = banc(cfg_sites());
        // extension absente
        assert_eq!(reg.executer("aller_onglet", json!({"cherche": "youtube"})).dire, "L'extension Jarvis n'est pas branchée dans Chrome : je ne vois pas tes onglets.");
        let vues = extension_factice(ctx.pont(), |c| match c["commande"].as_str().unwrap() {
            "onglet_aller" if c["cherche"] == "youtube.com" => json!({"ok": true, "titre": "YouTube"}),
            "onglet_aller" if c["cherche"] == "youtube" => json!({"ok": true, "titre": "YouTube"}),
            "onglet_aller" => json!({"ok": false, "erreur": "aucun onglet"}),
            "onglet_fermer" if c["cherche"] == "pronote" => json!({"ok": false, "erreur": "aucun"}),
            "onglet_fermer" => json!({"ok": true, "fermes": 2, "garde": "Page 1"}),
            "onglet_doublons" => json!({"ok": true, "fermes": 3}),
            "ouvrir" => json!({"ok": true}),
            _ => json!({"ok": false, "erreur": "commande inconnue"}),
        });
        assert_eq!(reg.executer("aller_onglet", json!({"cherche": "l'onglet youtube"})).dire, "Je te remets sur l'onglet YouTube.");
        assert_eq!(reg.executer("ouvrir_site", json!({"site": "youtube"})).dire, "youtube est déjà ouvert : je te remets dessus.");
        assert_eq!(reg.executer("ouvrir_site", json!({"site": "discord"})).dire, "J'ouvre discord.");
        assert_eq!(reg.executer("ouvrir_site", json!({"site": "zorglub"})).dire, "Je ne connais pas le site zorglub.");
        assert_eq!(reg.executer("fermer_onglet", json!({})).dire, "J'ai fermé 3 onglets en double.");
        assert_eq!(reg.executer("fermer_onglet", json!({"cherche": "netflix"})).dire, "J'ai fermé 2 onglets netflix.");
        assert_eq!(reg.executer("fermer_onglet", json!({"cherche": "netflix", "garder_un": true})).dire, "J'ai fermé 2 onglets netflix en trop : je garde « Page 1 ».");
        // « pronote » : la 2e tentative passe par le nom d'hôte
        assert_eq!(reg.executer("fermer_onglet", json!({"cherche": "pronote"})).dire, "J'ai fermé 2 onglets pronote.");
        let v = vues.lock().unwrap();
        assert!(v.iter().any(|c| c["commande"] == "onglet_fermer" && c["cherche"] == "exemple.index-education.net"));
        assert!(v.iter().any(|c| c["commande"] == "ouvrir" && c["url"] == "https://discord.com/app"));
        assert!(OUVERTS.lock().unwrap().iter().all(|o| !o.contains("discord")), "rien d'ouvert hors de l'extension");
    }

    #[test]
    fn recherche_web() {
        let (reg, ctx) = banc(cfg_sites());
        let vues = extension_factice(ctx.pont(), |_| json!({"ok": true}));
        assert_eq!(reg.executer("recherche_web", json!({"requete": "chats mignons", "ou": "youtube"})).dire, "Je cherche « chats mignons » sur Youtube.");
        assert_eq!(reg.executer("recherche_web", json!({"requete": "a b", "ou": "google maps"})).dire, "Je cherche « a b » sur Google.");
        assert_eq!(reg.executer("recherche_web", json!({"requete": "x"})).dire, "Je cherche « x » sur Google.");
        let v = vues.lock().unwrap();
        assert_eq!(v[0]["url"], "https://www.youtube.com/results?search_query=chats+mignons");
        assert_eq!(v[1]["url"], "https://www.google.com/search?q=a+b");
    }

    #[test]
    fn regles_comme_le_python() {
        let (reg, _) = banc(cfg_sites());
        let a = |t: &str| reg.avant(t).json();
        assert_eq!(a("ferme les onglets en double"), json!({"appels": [["fermer_onglet", {"cherche": ""}]]}));
        assert_eq!(a("ferme les autres onglets youtube"), json!({"appels": [["fermer_onglet", {"cherche": "youtube", "garder_un": true}]]}));
        assert_eq!(a("ferme les onglets youtube en trop"), json!({"appels": [["fermer_onglet", {"cherche": "youtube", "garder_un": true}]]}));
        assert_eq!(a("ferme tous les onglets netflix"), json!({"appels": [["fermer_onglet", {"cherche": "netflix"}]]}));
        assert_eq!(a("garde un seul onglet youtube"), json!({"appels": [["fermer_onglet", {"cherche": "youtube", "garder_un": true}]]}));
        assert_eq!(a("ferme l'onglet youtube"), json!({"appels": [["fermer_onglet", {"cherche": "youtube"}]]}));
        assert_eq!(a("va sur l'onglet discord"), json!({"appels": [["aller_onglet", {"cherche": "discord"}]]}));
        assert_eq!(a("mets la première vidéo de Squeezie sur YouTube"), json!({"appels": [["jouer_youtube", {"recherche": "squeezie"}]]}));
        assert_eq!(a("mets la première vidéo sans pub"), json!({"appels": [["jouer_youtube", {"recherche": ""}]]}));
        assert_eq!(a("mets des chats rigolos sur youtube"), json!({"appels": [["jouer_youtube", {"recherche": "des chats rigolos"}]]}));
        assert_eq!(a("lance youtube sur chrome"), json!({"appels": [["ouvrir_site", {"site": "youtube"}]]}));
        assert_eq!(a("ouvre pronote dans chrome"), json!({"appels": [["ouvrir_givre", {"quoi": "pronote"}]]}));
        assert_eq!(a("ferme pronote dans chrome"), json!({"appels": [["fermer_onglet", {"cherche": "pronote"}]]}));
        assert_eq!(a("ferme youtube"), json!({"appels": [["fermer_onglet", {"cherche": "youtube"}]]}));
        assert_eq!(a("ferme zorglub"), json!({}));
        assert_eq!(a("ouvre youtube"), json!({"appels": [["ouvrir_site", {"site": "youtube"}]]}));
        assert_eq!(a("ouvre zorglub"), json!({}));
        assert_eq!(
            a("Cherche des recettes de crêpes sur Google"),
            json!({"appels": [["recherche_web", {"requete": "des recettes de crêpes", "ou": "google"}]]})
        );
    }
}
