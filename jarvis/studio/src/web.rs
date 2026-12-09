//! Le web, en Rust pur : recherche (DuckDuckGo HTML sans clé ; Brave ou Tavily si une clé est saisie),
//! téléchargement d'une page et extraction du texte lisible (analyseur HTML maison, sans dépendance).

use std::io::Read;
use std::time::Duration;

use serde_json::{Value, json};

pub const MAX_CARACTERES: usize = 20_000;
const MAX_OCTETS: u64 = 2_500_000;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36 JarvisStudio/0.1";

#[derive(Clone, Debug, PartialEq)]
pub struct Resultat {
    pub titre: String,
    pub url: String,
    pub extrait: String,
}

pub struct Page {
    pub url: String,
    pub titre: String,
    pub texte: String,
    pub tronque: bool,
}

// ---------------------------------------------------------------- utilitaires

pub fn encoder(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn decoder_pourcent(s: &str) -> String {
    let b = s.as_bytes();
    let mut o: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

pub fn decoder_entites(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut o = String::with_capacity(s.len());
    let mut reste = s;
    while let Some(p) = reste.find('&') {
        o.push_str(&reste[..p]);
        reste = &reste[p..];
        let fin = reste.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let Some(f) = fin else {
            o.push('&');
            reste = &reste[1..];
            continue;
        };
        let nom = &reste[1..f];
        let rempl: Option<String> = match nom {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" | "#39" | "#x27" => Some("'".into()),
            "nbsp" => Some(" ".into()),
            "eacute" => Some("é".into()),
            "egrave" => Some("è".into()),
            "agrave" => Some("à".into()),
            "ccedil" => Some("ç".into()),
            "ndash" => Some("–".into()),
            "mdash" => Some("—".into()),
            "hellip" => Some("…".into()),
            "laquo" => Some("«".into()),
            "raquo" => Some("»".into()),
            "rsquo" | "lsquo" => Some("'".into()),
            "copy" => Some("©".into()),
            n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32).map(String::from),
            n if n.starts_with('#') => n[1..].parse::<u32>().ok().and_then(char::from_u32).map(String::from),
            _ => None,
        };
        match rempl {
            Some(r) => {
                o.push_str(&r);
                reste = &reste[f + 1..];
            }
            None => {
                o.push('&');
                reste = &reste[1..];
            }
        }
    }
    o.push_str(reste);
    o
}

/// Le texte d'un morceau de HTML : balises retirées, entités décodées, espaces normalisés.
fn texte_simple(html: &str) -> String {
    let mut s = String::new();
    let mut dans = false;
    for c in html.chars() {
        match c {
            '<' => dans = true,
            '>' if dans => dans = false,
            _ if !dans => s.push(c),
            _ => {}
        }
    }
    decoder_entites(&s).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn attribut(balise: &str, nom: &str) -> Option<String> {
    let bas = balise.to_ascii_lowercase();
    let mut depart = 0;
    while let Some(p) = bas[depart..].find(nom) {
        let i = depart + p;
        let avant_ok = i == 0 || bas.as_bytes()[i - 1].is_ascii_whitespace();
        let reste = &balise[i + nom.len()..];
        let r = reste.trim_start();
        if avant_ok && r.starts_with('=') {
            let v = r[1..].trim_start();
            return Some(match v.chars().next() {
                Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or("").to_string(),
                _ => v.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").to_string(),
            });
        }
        depart = i + nom.len();
    }
    None
}

pub fn domaine_hote(url: &str) -> String {
    crate::activite::domaine(url)
}

/// Refuse les adresses locales ou privées (une page web ne doit pas faire lire le réseau de la maison).
fn hote_interdit(url: &str) -> Option<String> {
    let s = url.split("://").nth(1)?;
    let h = s.split(['/', '?', '#']).next()?;
    let h = h.rsplit('@').next()?;
    let h = if h.starts_with('[') { h.to_string() } else { h.split(':').next()?.to_string() };
    let h = h.to_lowercase();
    if h == "localhost" || h.ends_with(".local") || h.ends_with(".internal") || h.starts_with('[') {
        return Some(h);
    }
    let p: Vec<u8> = h.split('.').filter_map(|x| x.parse().ok()).collect();
    if p.len() == 4 && h.split('.').count() == 4 {
        let prive = p[0] == 10 || p[0] == 127 || p[0] == 0 || (p[0] == 169 && p[1] == 254) || (p[0] == 172 && (16..=31).contains(&p[1])) || (p[0] == 192 && p[1] == 168);
        if prive {
            return Some(h);
        }
    }
    None
}

fn resoudre(base: &str, loc: &str) -> String {
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.to_string();
    }
    let schema = base.split("://").next().unwrap_or("https");
    if let Some(r) = loc.strip_prefix("//") {
        return format!("{schema}://{r}");
    }
    let reste = base.split("://").nth(1).unwrap_or("");
    let hote = reste.split(['/', '?', '#']).next().unwrap_or("");
    if loc.starts_with('/') {
        return format!("{schema}://{hote}{loc}");
    }
    let chemin = reste[hote.len()..].split(['?', '#']).next().unwrap_or("");
    let dossier = chemin.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    format!("{schema}://{hote}{dossier}/{loc}")
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout(Duration::from_secs(secs)).redirects(0).user_agent(UA).build()
}

fn erreur_reseau(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(c, _) => format!("le site a répondu HTTP {c}"),
        ureq::Error::Transport(t) => format!("connexion impossible ({})", t.kind()),
    }
}

// ---------------------------------------------------------------- recherche

/// Analyse la page de résultats de html.duckduckgo.com : titre, URL réelle (le lien de redirection est décodé), extrait.
pub fn analyser_ddg(html: &str) -> Vec<Resultat> {
    let mut out = Vec::new();
    let marque = "result__a";
    let mut pos = 0;
    while let Some(p) = html[pos..].find(marque) {
        let i = pos + p;
        // le début de la balise <a ...>
        let debut = html[..i].rfind('<').unwrap_or(i);
        let fin_balise = html[i..].find('>').map(|x| i + x).unwrap_or(html.len());
        let balise = &html[debut..fin_balise];
        let suite = fin_balise + 1;
        let fin_a = html[suite..].find("</a>").map(|x| suite + x).unwrap_or(html.len());
        let titre = texte_simple(&html[suite..fin_a]);
        let href = attribut(balise, "href").map(|h| decoder_entites(&h)).unwrap_or_default();
        pos = fin_a;
        // l'extrait : avant le prochain résultat
        let prochain = html[pos..].find(marque).map(|x| pos + x).unwrap_or(html.len());
        let bloc = &html[pos..prochain];
        let extrait = bloc
            .find("result__snippet")
            .map(|s| {
                let d = bloc[s..].find('>').map(|x| s + x + 1).unwrap_or(s);
                let f = bloc[d..].find("</a>").or_else(|| bloc[d..].find("</td>")).map(|x| d + x).unwrap_or(bloc.len());
                texte_simple(&bloc[d..f])
            })
            .unwrap_or_default();
        let url = if let Some(u) = href.split("uddg=").nth(1) {
            decoder_pourcent(u.split('&').next().unwrap_or(u))
        } else if href.starts_with("//") {
            format!("https:{href}")
        } else {
            href.clone()
        };
        if titre.is_empty() || !url.starts_with("http") || url.contains("duckduckgo.com/y.js") {
            continue;
        }
        out.push(Resultat { titre, url, extrait });
    }
    out
}

fn chercher_ddg(requete: &str) -> Result<Vec<Resultat>, String> {
    let a = agent(15);
    let url = format!("https://html.duckduckgo.com/html/?q={}", encoder(requete));
    let get = a.get(&url).set("Accept-Language", "fr-FR,fr;q=0.9,en;q=0.7").call();
    let mut html = match get {
        Ok(r) => r.into_string().unwrap_or_default(),
        Err(e) => return Err(erreur_reseau(e)),
    };
    let mut res = analyser_ddg(&html);
    if res.is_empty() {
        // la page peut demander un formulaire : on réessaie en POST, comme le fait la page elle-même
        if let Ok(r) = a.post("https://html.duckduckgo.com/html/").set("Accept-Language", "fr-FR,fr;q=0.9,en;q=0.7").send_form(&[("q", requete)]) {
            html = r.into_string().unwrap_or_default();
            res = analyser_ddg(&html);
        }
    }
    if res.is_empty() {
        return Err("DuckDuckGo n'a renvoyé aucun résultat exploitable (page de contrôle ou recherche vide)".into());
    }
    Ok(res)
}

fn chercher_brave(requete: &str, cle: &str) -> Result<Vec<Resultat>, String> {
    let url = format!("https://api.search.brave.com/res/v1/web/search?q={}&count=8", encoder(requete));
    let v: Value = agent(15)
        .get(&url)
        .set("X-Subscription-Token", cle)
        .set("Accept", "application/json")
        .call()
        .map_err(erreur_reseau)?
        .into_json()
        .map_err(|e| e.to_string())?;
    let liste = v.pointer("/web/results").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    Ok(liste
        .iter()
        .filter_map(|r| {
            Some(Resultat {
                titre: texte_simple(r["title"].as_str()?),
                url: r["url"].as_str()?.to_string(),
                extrait: texte_simple(r["description"].as_str().unwrap_or("")),
            })
        })
        .collect())
}

fn chercher_tavily(requete: &str, cle: &str) -> Result<Vec<Resultat>, String> {
    let v: Value = agent(20)
        .post("https://api.tavily.com/search")
        .set("Authorization", &format!("Bearer {cle}"))
        .send_json(json!({"query": requete, "max_results": 8}))
        .map_err(erreur_reseau)?
        .into_json()
        .map_err(|e| e.to_string())?;
    let liste = v["results"].as_array().cloned().unwrap_or_default();
    Ok(liste
        .iter()
        .filter_map(|r| {
            Some(Resultat {
                titre: r["title"].as_str()?.to_string(),
                url: r["url"].as_str()?.to_string(),
                extrait: r["content"].as_str().unwrap_or("").chars().take(400).collect(),
            })
        })
        .collect())
}

/// Cherche sur le web. Renvoie (résultats, nom du moteur, remarque éventuelle).
pub fn chercher(requete: &str, brave: Option<&str>, tavily: Option<&str>) -> Result<(Vec<Resultat>, &'static str, Option<String>), String> {
    let mut note = None;
    if let Some(k) = brave {
        match chercher_brave(requete, k) {
            Ok(r) if !r.is_empty() => return Ok((r, "Brave Search", None)),
            Ok(_) => note = Some("Brave n'a rien trouvé : DuckDuckGo en renfort.".to_string()),
            Err(e) => note = Some(format!("Brave a échoué ({e}) : DuckDuckGo en renfort.")),
        }
    } else if let Some(k) = tavily {
        match chercher_tavily(requete, k) {
            Ok(r) if !r.is_empty() => return Ok((r, "Tavily", None)),
            Ok(_) => note = Some("Tavily n'a rien trouvé : DuckDuckGo en renfort.".to_string()),
            Err(e) => note = Some(format!("Tavily a échoué ({e}) : DuckDuckGo en renfort.")),
        }
    }
    chercher_ddg(requete).map(|r| (r, "DuckDuckGo", note))
}

// ---------------------------------------------------------------- lecture d'une page

pub fn lire_page(url: &str) -> Result<Page, String> {
    let mut courante = url.trim().to_string();
    if !courante.starts_with("http://") && !courante.starts_with("https://") {
        return Err("seules les adresses http:// et https:// sont lisibles".into());
    }
    let a = agent(20);
    for _ in 0..6 {
        if let Some(h) = hote_interdit(&courante) {
            return Err(format!("adresse locale ou privée refusée ({h})"));
        }
        let r = a.get(&courante).set("Accept", "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5").set("Accept-Language", "fr-FR,fr;q=0.9,en;q=0.7").call().map_err(erreur_reseau)?;
        if (300..400).contains(&r.status()) {
            let Some(loc) = r.header("location") else { return Err("redirection sans destination".into()) };
            courante = resoudre(&courante, loc);
            continue;
        }
        let type_ = r.content_type().to_lowercase();
        if !(type_.starts_with("text/") || type_.contains("json") || type_.contains("xml") || type_.is_empty()) {
            return Err(format!("contenu non textuel ({type_}) : page non lisible"));
        }
        let mut octets = Vec::new();
        r.into_reader().take(MAX_OCTETS).read_to_end(&mut octets).map_err(|e| format!("lecture interrompue : {e}"))?;
        let brut = String::from_utf8_lossy(&octets).into_owned();
        let (titre, mut texte) = if type_.contains("html") || brut.trim_start().starts_with('<') { html_en_texte(&brut) } else { (String::new(), brut) };
        let tronque = texte.chars().count() > MAX_CARACTERES;
        if tronque {
            texte = texte.chars().take(MAX_CARACTERES).collect();
        }
        if texte.trim().is_empty() {
            return Err("la page ne contient pas de texte lisible (contenu chargé par JavaScript ?)".into());
        }
        return Ok(Page { url: courante, titre, texte, tronque });
    }
    Err("trop de redirections".into())
}

fn sous_partie<'a>(html: &'a str, balise: &str) -> Option<&'a str> {
    let bas = html.to_ascii_lowercase();
    let d = bas.find(&format!("<{balise}"))?;
    let f = bas[d..].find(&format!("</{balise}")).map(|x| d + x).unwrap_or(html.len());
    Some(&html[d..f])
}

/// (titre, texte lisible) d'une page HTML.
pub fn html_en_texte(html: &str) -> (String, String) {
    let titre = sous_partie(html, "title").map(texte_simple).unwrap_or_default();
    let mut texte = extraire(html);
    for b in ["main", "article"] {
        if let Some(p) = sous_partie(html, b) {
            let t = extraire(p);
            if t.chars().count() > 400 {
                texte = t;
                break;
            }
        }
    }
    (titre, texte)
}

fn extraire(html: &str) -> String {
    const IGNORES: [&str; 11] = ["script", "style", "noscript", "svg", "template", "iframe", "nav", "footer", "aside", "form", "head"];
    const BLOCS: [&str; 24] = [
        "p", "div", "br", "li", "ul", "ol", "tr", "table", "section", "article", "main", "pre", "blockquote", "hr", "h1", "h2", "h3", "h4", "h5", "h6", "dt", "dd", "figcaption", "header",
    ];
    let mut sortie = String::new();
    let mut ignore = 0usize;
    let mut reste = html;
    while !reste.is_empty() {
        let Some(p) = reste.find('<') else {
            if ignore == 0 {
                sortie.push_str(&decoder_entites(reste));
            }
            break;
        };
        if ignore == 0 {
            sortie.push_str(&decoder_entites(&reste[..p]));
        }
        reste = &reste[p..];
        if reste.starts_with("<!--") {
            reste = reste.find("-->").map(|x| &reste[x + 3..]).unwrap_or("");
            continue;
        }
        let Some(g) = reste.find('>') else { break };
        let balise = &reste[1..g];
        reste = &reste[g + 1..];
        let fermant = balise.starts_with('/');
        let nom: String = balise.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        if nom.is_empty() {
            continue;
        }
        if IGNORES.contains(&nom.as_str()) {
            if fermant {
                ignore = ignore.saturating_sub(1);
            } else if !balise.ends_with('/') {
                ignore += 1;
                // le contenu des scripts et styles n'est pas du HTML : on saute jusqu'à la fermeture
                if nom == "script" || nom == "style" {
                    let ferme = format!("</{nom}");
                    let bas = reste.to_ascii_lowercase();
                    match bas.find(&ferme) {
                        Some(x) => reste = &reste[x..],
                        None => reste = "",
                    }
                }
            }
            continue;
        }
        if ignore > 0 {
            continue;
        }
        if BLOCS.contains(&nom.as_str()) || nom == "li" {
            sortie.push('\n');
            if !fermant {
                if nom == "li" {
                    sortie.push_str("- ");
                } else if nom.len() == 2 && nom.starts_with('h') {
                    sortie.push_str("# ");
                }
            }
        }
    }
    // espaces : une seule espace par ligne, pas de lignes vides en double
    let mut lignes: Vec<String> = Vec::new();
    for l in sortie.lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() {
            if lignes.last().is_some_and(|x| !x.is_empty()) {
                lignes.push(String::new());
            }
        } else {
            lignes.push(l);
        }
    }
    lignes.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Extrait enregistré de html.duckduckgo.com (deux résultats organiques et une publicité).
    const DDG: &str = r#"
<div class="results">
 <div class="result results_links results_links_deep web-result ">
  <div class="links_main links_deep result__body">
   <h2 class="result__title">
    <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fblog.rust-lang.org%2F2026%2F11%2F05%2FRust-1.100.0%2F&amp;rut=abc123">Announcing Rust 1.100.0 | <b>Rust</b> Blog</a>
   </h2>
   <div class="result__extras"><a class="result__url" href="//duckduckgo.com/l/?uddg=x">blog.rust-lang.org</a></div>
   <a class="result__snippet" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fblog.rust-lang.org%2F&amp;rut=abc123">The Rust team is happy to announce a new version of <b>Rust</b>, 1.100.0 &amp; more.</a>
  </div>
 </div>
 <div class="result results_links results_links_deep web-result ">
  <h2 class="result__title"><a rel="nofollow" class="result__a" href="https://www.rust-lang.org/learn/get-started">Install Rust - Rust Programming Language</a></h2>
  <a class="result__snippet" href="https://www.rust-lang.org/learn/get-started">A language empowering everyone to build reliable software.</a>
 </div>
 <div class="result result--ad">
  <h2 class="result__title"><a rel="nofollow" class="result__a" href="//duckduckgo.com/y.js?ad_provider=x&amp;u3=zzz">Annonce</a></h2>
 </div>
</div>"#;

    #[test]
    fn analyse_resultats_duckduckgo() {
        let r = analyser_ddg(DDG);
        assert_eq!(r.len(), 2, "la publicité doit être ignorée : {r:?}");
        assert_eq!(r[0].titre, "Announcing Rust 1.100.0 | Rust Blog");
        assert_eq!(r[0].url, "https://blog.rust-lang.org/2026/11/05/Rust-1.100.0/");
        assert!(r[0].extrait.starts_with("The Rust team is happy") && r[0].extrait.contains("1.100.0 & more"));
        assert_eq!(r[1].url, "https://www.rust-lang.org/learn/get-started");
        assert_eq!(r[1].extrait, "A language empowering everyone to build reliable software.");
    }

    #[test]
    fn texte_lisible_d_une_page() {
        let html = "<html><head><title>Ma page &amp; moi</title><style>p{color:red}</style></head><body><nav>Menu</nav><h1>Titre</h1><p>Bonjour <b>le</b> monde.</p><script>var x='<p>non</p>';</script><ul><li>un</li><li>deux</li></ul><footer>pied</footer></body></html>";
        let (titre, texte) = html_en_texte(html);
        assert_eq!(titre, "Ma page & moi");
        assert!(texte.contains("# Titre") && texte.contains("Bonjour le monde.") && texte.contains("- un") && texte.contains("- deux"));
        assert!(!texte.contains("Menu") && !texte.contains("pied") && !texte.contains("non") && !texte.contains("color"));
    }

    #[test]
    fn hotes_prives_refuses() {
        assert!(hote_interdit("http://127.0.0.1:47801/etat").is_some());
        assert!(hote_interdit("http://localhost/x").is_some());
        assert!(hote_interdit("http://192.168.1.5/").is_some());
        assert!(hote_interdit("https://www.rust-lang.org/").is_none());
    }
}
