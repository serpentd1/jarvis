//! Le registre : l'équivalent de `modules.Registre` (+ `Outil`, `Regle`) et des méthodes « registre » de
//! `core/cerveau.py` (`avant`, `executer_outil`, `confirmer`, `fin_conversation`, `_contexte`, `apres_echange`).
//! L'hôte le sert sous `/cerveau/*` et `/api/{nom}` avec exactement les mêmes JSON que le Python.

use crate::ctx::Ctx;
use crate::resultat::{Confirmation, Resultat};
use crate::texte::normaliser;
use regex_lite::{Captures, Regex};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Un paramètre d'outil : une description (type « string »), ou un schéma JSON complet.
pub enum Param {
    Texte(String),
    Schema(Value),
}

impl Param {
    /// Paramètre texte : `{"type": "string", "description": desc}`.
    pub fn texte(description: &str) -> Param {
        Param::Texte(description.to_string())
    }
    /// Paramètre avec son schéma JSON, ex. `json!({"type": "integer", "description": "minutes"})`.
    pub fn schema(schema: Value) -> Param {
        Param::Schema(schema)
    }
}

/// Les arguments d'un outil, tels que l'IA ou une règle les donne (déjà limités aux paramètres déclarés).
/// Les valeurs sont souples : un nombre écrit « 5 » ou 5 se lit pareil.
pub struct Args(pub Value);

impl Args {
    pub fn valeur(&self, nom: &str) -> Option<&Value> {
        self.0.get(nom).filter(|v| !v.is_null())
    }
    /// Le texte de `nom` (un nombre ou un booléen est converti en texte).
    pub fn texte(&self, nom: &str) -> Option<String> {
        match self.valeur(nom)? {
            Value::String(s) => Some(s.clone()),
            v => Some(v.to_string()),
        }
    }
    pub fn entier(&self, nom: &str) -> Option<i64> {
        match self.valeur(nom)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.trim().parse::<i64>().ok().or_else(|| s.trim().parse::<f64>().ok().map(|f| f as i64)),
            _ => None,
        }
    }
    pub fn nombre(&self, nom: &str) -> Option<f64> {
        match self.valeur(nom)? {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().replace(',', ".").parse().ok(),
            _ => None,
        }
    }
    pub fn booleen(&self, nom: &str) -> Option<bool> {
        match self.valeur(nom)? {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => Some(n.as_f64().unwrap_or(0.0) != 0.0),
            Value::String(s) => Some(matches!(s.trim().to_lowercase().as_str(), "true" | "oui" | "1" | "vrai" | "yes")),
            _ => None,
        }
    }
}

/// Un appel d'outil renvoyé par une règle : (nom de l'outil, arguments JSON).
pub type Appel = (String, Value);

/// `appel("minuteur", json!({"secondes": 300}))`
pub fn appel(nom: &str, args: Value) -> Appel {
    (nom.to_string(), args)
}

type FonctionOutil = Arc<dyn Fn(Args) -> Resultat + Send + Sync>;
type FonctionRegle = Box<dyn Fn(&Captures, &str) -> Option<Vec<Appel>> + Send + Sync>;
type FonctionApi = Arc<dyn Fn(&str, Value) -> Result<Value, String> + Send + Sync>;

struct Outil {
    nom: String,
    description: String,
    parametres: Vec<(String, Param)>,
    requis: Vec<String>,
    fonction: FonctionOutil,
}

impl Outil {
    /// Même JSON que `Outil.schema()` du Python.
    fn schema(&self) -> Value {
        let mut proprietes = Map::new();
        for (nom, p) in &self.parametres {
            proprietes.insert(
                nom.clone(),
                match p {
                    Param::Schema(s) => s.clone(),
                    Param::Texte(d) => json!({"type": "string", "description": d}),
                },
            );
        }
        json!({"type": "function", "function": {
            "name": self.nom, "description": self.description,
            "parameters": {"type": "object", "properties": proprietes, "required": self.requis}}})
    }
}

struct Regle {
    motif: Regex,
    fonction: FonctionRegle,
    priorite: i32,
}

/// Ce que `avant` décide pour une phrase (avant l'IA).
#[derive(Debug, Clone, PartialEq)]
pub enum Avant {
    /// Rien : l'IA décide.
    Rien,
    /// Un intercepteur a pris la main : voici ce qu'il faut dire.
    Dire(String),
    /// « oublie tout » : nouvelle conversation.
    Oubli,
    /// Un raccourci : les outils à appeler. `priorite` sert à départager deux registres (plus petit = d'abord).
    Appels { appels: Vec<Appel>, priorite: i32 },
}

impl Avant {
    /// Le JSON de `POST /cerveau/avant` (sans « ok »).
    pub fn json(&self) -> Value {
        match self {
            Avant::Rien => json!({}),
            Avant::Dire(d) => json!({"dire": d}),
            Avant::Oubli => json!({"oubli": true}),
            Avant::Appels { appels, .. } => json!({"appels": appels.iter().map(|(n, a)| json!([n, a])).collect::<Vec<_>>()}),
        }
    }
}

fn oubli() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(oublie tout|nouvelle conversation|on change de sujet|efface (?:la|ta) memoire|reset)$").unwrap())
}

fn plusieurs_ordres() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"\b(?:et|puis|ensuite|apres)\s+(?:(?:me|moi|le|la|les|un|une|aussi)\s+)?(?:mets?|lance|ouvre|ferme|baisse|monte|coupe|cherche|reveille|dis|reponds?|annule|arrete|joue|regle|active|demarre|envoie|lis|passe)\b",
        )
        .unwrap()
    })
}

/// Le registre d'outils. Se construit avec un [`Ctx`], reçoit les modules (`Module::installer`), puis sert en
/// lecture seule (partagé dans un `Arc`) : tout ce qui sert est `&self` et thread-safe.
pub struct Registre {
    ctx: Ctx,
    outils: Vec<Outil>,
    regles: Vec<Regle>,
    contextes: Vec<Box<dyn Fn(&str) -> String + Send + Sync>>,
    taches: Vec<Arc<dyn Fn(Ctx) + Send + Sync>>,
    caches: HashSet<String>,
    apis: HashMap<String, FonctionApi>,
    apres_echanges: Vec<Arc<dyn Fn(&str, &str) + Send + Sync>>,
    intercepteurs: Vec<Box<dyn Fn(&str, &str) -> Option<String> + Send + Sync>>,
    fins: Vec<Box<dyn Fn() -> Option<String> + Send + Sync>>,
    confirmations: Mutex<HashMap<u64, (Instant, Confirmation)>>,
}

impl Registre {
    pub fn new(ctx: Ctx) -> Registre {
        Registre {
            ctx,
            outils: Vec::new(),
            regles: Vec::new(),
            contextes: Vec::new(),
            taches: Vec::new(),
            caches: HashSet::new(),
            apis: HashMap::new(),
            apres_echanges: Vec::new(),
            intercepteurs: Vec::new(),
            fins: Vec::new(),
            confirmations: Mutex::new(HashMap::new()),
        }
    }

    /// Le contexte partagé : les modules le clonent dans leurs closures.
    pub fn ctx(&self) -> Ctx {
        self.ctx.clone()
    }

    // ── enregistrement (appelé par Module::installer) ────
    /// Déclare un outil proposé à l'IA. `parametres` : (nom, [`Param`]) dans l'ordre du schéma ; `requis` : les
    /// noms obligatoires. La fonction reçoit les arguments ([`Args`]) et renvoie un [`Resultat`]. Un nom déjà
    /// pris est remplacé.
    pub fn outil<F>(&mut self, nom: &str, description: &str, parametres: Vec<(&str, Param)>, requis: &[&str], fonction: F)
    where
        F: Fn(Args) -> Resultat + Send + Sync + 'static,
    {
        let o = Outil {
            nom: nom.to_string(),
            description: description.to_string(),
            parametres: parametres.into_iter().map(|(n, p)| (n.to_string(), p)).collect(),
            requis: requis.iter().map(|r| r.to_string()).collect(),
            fonction: Arc::new(fonction),
        };
        match self.outils.iter_mut().find(|x| x.nom == nom) {
            Some(existant) => *existant = o, // comme un dict Python : la place d'origine est gardée
            None => self.outils.push(o),
        }
    }

    /// Déclare un raccourci sans IA. `motif` s'applique au texte [`normaliser`]é (minuscules, sans accents ni
    /// ponctuation), en ignorant la casse (syntaxe `regex-lite` : pas de lookaround ni de références arrière).
    /// `fonction(captures, texte_original)` renvoie les outils à appeler, ou None pour laisser l'IA décider.
    /// `priorite` : plus petit = essayé en premier (50 par défaut dans le Python).
    ///
    /// Les groupes nommés qui ne participent pas au match font paniquer `m["nom"]` : préférer `m.name("nom")`.
    pub fn regle<F>(&mut self, motif: &str, priorite: i32, fonction: F)
    where
        F: Fn(&Captures, &str) -> Option<Vec<Appel>> + Send + Sync + 'static,
    {
        let re = Regex::new(&format!("(?i){motif}")).unwrap_or_else(|e| panic!("regle invalide {motif:?} : {e}"));
        self.regles.push(Regle { motif: re, fonction: Box::new(fonction), priorite });
        self.regles.sort_by_key(|r| r.priorite); // tri stable, comme list.sort
    }

    /// Un morceau de contexte donné à l'IA (`fonction(question)` ; chaîne vide = rien à ajouter).
    pub fn contexte<F: Fn(&str) -> String + Send + Sync + 'static>(&mut self, fonction: F) {
        self.contextes.push(Box::new(fonction));
    }

    /// Une tâche de fond, lancée dans un fil à part par [`Registre::lancer_taches`] (boucle de surveillance…).
    pub fn tache<F: Fn(Ctx) + Send + Sync + 'static>(&mut self, fonction: F) {
        self.taches.push(Arc::new(fonction));
    }

    /// Cet outil n'est utilisable que par les raccourcis : il n'est pas proposé à l'IA.
    pub fn cacher_a_ia(&mut self, nom: &str) {
        self.caches.insert(nom.to_string());
    }

    /// `GET/POST /api/{nom}` de la grande application : `fonction(methode, donnees)` -> JSON (un objet tel quel,
    /// sinon `{"ok": true, "donnees": ...}`) ou `Err(message)` (réponse 500). `donnees` : le corps JSON (POST)
    /// ou les paramètres de l'URL en objet de textes (GET).
    pub fn api<F>(&mut self, nom: &str, fonction: F)
    where
        F: Fn(&str, Value) -> Result<Value, String> + Send + Sync + 'static,
    {
        self.apis.insert(nom.to_string(), Arc::new(fonction));
    }

    /// `fonction(question, reponse)` est appelée (en arrière-plan) après chaque échange.
    pub fn apres_echange<F: Fn(&str, &str) + Send + Sync + 'static>(&mut self, fonction: F) {
        self.apres_echanges.push(Arc::new(fonction));
    }

    /// Prend la main sur ce que dit l'utilisateur, avant tout : `fonction(texte, normalise)` renvoie la phrase à
    /// dire, ou None.
    pub fn intercepteur<F: Fn(&str, &str) -> Option<String> + Send + Sync + 'static>(&mut self, fonction: F) {
        self.intercepteurs.push(Box::new(fonction));
    }

    /// Appelée quand la conversation se termine (« stop ») : renvoie ce qu'il faut dire (bilan), ou None.
    pub fn fin_conversation<F: Fn() -> Option<String> + Send + Sync + 'static>(&mut self, fonction: F) {
        self.fins.push(Box::new(fonction));
    }

    // ── lecture ──────────────────────────────────────────
    /// Les schémas des outils proposés à l'IA (sans les cachés), dans l'ordre d'enregistrement.
    pub fn schemas(&self) -> Vec<Value> {
        self.outils.iter().filter(|o| !self.caches.contains(&o.nom)).map(Outil::schema).collect()
    }

    /// Les noms de TOUS les outils (cachés compris) : l'hôte s'en sert pour écarter les doublons du Python.
    pub fn noms_outils(&self) -> Vec<String> {
        self.outils.iter().map(|o| o.nom.clone()).collect()
    }

    pub fn a_outil(&self, nom: &str) -> bool {
        self.outils.iter().any(|o| o.nom == nom)
    }

    pub fn a_api(&self, nom: &str) -> bool {
        self.apis.contains_key(nom)
    }

    /// Nombre d'outils et de règles.
    pub fn taille(&self) -> (usize, usize) {
        (self.outils.len(), self.regles.len())
    }

    // ── exécution ────────────────────────────────────────
    /// Exécute un outil (`Registre.executer` du Python) : nom inconnu, paramètre manquant ou panique donnent un
    /// [`Resultat`] en échec avec les mêmes phrases que le Python. Les arguments inconnus sont ignorés.
    pub fn executer(&self, nom: &str, args: Value) -> Resultat {
        let Some(outil) = self.outils.iter().find(|o| o.nom == nom) else {
            return Resultat::echec("Je ne sais pas encore faire ça.");
        };
        let mut filtres = Map::new();
        if let Value::Object(m) = &args {
            for (k, v) in m {
                if outil.parametres.iter().any(|(p, _)| p == k) {
                    filtres.insert(k.clone(), v.clone());
                }
            }
        }
        let args = Value::Object(filtres);
        if self.ctx.simulation() {
            self.ctx.noter_appel(nom, &args);
            return Resultat::dire(format!("(simulé : {nom} {args})"));
        }
        if outil.requis.iter().any(|r| args.get(r).is_none_or(Value::is_null)) {
            crate::journal::avert(&format!("outil {nom} : paramètre manquant dans {args}"));
            return Resultat::echec("Il me manque une précision pour faire ça.");
        }
        let f = outil.fonction.clone();
        match catch_unwind(AssertUnwindSafe(|| f(Args(args)))) {
            Ok(r) => r,
            Err(_) => {
                crate::journal::erreur(&format!("outil {nom} en erreur (panique)"));
                Resultat::echec("Désolé, ça n'a pas marché.")
            }
        }
    }

    /// Le JSON de `POST /cerveau/outil` (et `/confirmer`) : `{"ok", "dire", "annuler", ["pour_ia"], ["images"],
    /// ["confirmer": id]}`. Garde l'action de confirmation (les 20 dernières).
    pub fn json_resultat(&self, r: Resultat) -> Value {
        let mut d = json!({"ok": r.ok, "dire": r.dire, "annuler": r.annuler});
        if !r.pour_ia.is_empty() {
            d["pour_ia"] = json!(r.pour_ia);
        }
        if !r.images.is_empty() {
            d["images"] = json!(r.images);
        }
        if let Some(action) = r.confirmer {
            // id aléatoire, à usage unique, valable 30 s : la confirmation ne vaut que pour cette action
            let delai = Duration::from_secs(crate::securite::CONFIRMATION_DELAI_SECS);
            let mut c = self.confirmations.lock().unwrap();
            c.retain(|_, (t, _)| t.elapsed() < delai);
            let mut id = crate::securite::id_aleatoire();
            while c.contains_key(&id) {
                id = crate::securite::id_aleatoire();
            }
            c.insert(id, (Instant::now(), action));
            d["confirmer"] = json!(id);
        }
        d
    }

    /// `POST /cerveau/outil` : exécute puis met en JSON.
    pub fn executer_json(&self, nom: &str, args: Value) -> Value {
        self.json_resultat(self.executer(nom, args))
    }

    /// `POST /cerveau/confirmer` : None si `id` n'est pas une question de ce registre (elle appartient peut-être au
    /// Python). L'id est à usage unique et expire au bout de 30 s : passé ce délai, l'action est abandonnée.
    pub fn confirmer(&self, id: u64) -> Option<Value> {
        let (t, a) = self.confirmations.lock().unwrap().remove(&id)?;
        if t.elapsed() >= Duration::from_secs(crate::securite::CONFIRMATION_DELAI_SECS) {
            return Some(json!({"ok": false, "dire": "J'ai attendu trop longtemps : redemande-moi."}));
        }
        let r = catch_unwind(AssertUnwindSafe(a)).unwrap_or_else(|_| Resultat::echec("Désolé, ça n'a pas marché."));
        Some(self.json_resultat(r))
    }

    /// `POST /cerveau/avant` : ce qui passe avant l'IA (intercepteurs, « oublie tout », raccourcis).
    pub fn avant(&self, texte: &str) -> Avant {
        let n = normaliser(texte);
        for i in &self.intercepteurs {
            if let Some(d) = catch_unwind(AssertUnwindSafe(|| i(texte, &n))).ok().flatten().filter(|d| !d.is_empty()) {
                return Avant::Dire(d);
            }
        }
        if oubli().is_match(&n) {
            return Avant::Oubli;
        }
        if !plusieurs_ordres().is_match(&n) {
            for r in &self.regles {
                let Some(m) = r.motif.captures(&n) else { continue };
                let appels = catch_unwind(AssertUnwindSafe(|| (r.fonction)(&m, texte))).ok().flatten();
                if let Some(appels) = appels.filter(|a| !a.is_empty()) {
                    return Avant::Appels { appels, priorite: r.priorite };
                }
            }
        }
        Avant::Rien
    }

    /// `POST /cerveau/contexte` : les contextes des modules, séparés par une ligne vide.
    pub fn contexte_texte(&self, question: &str) -> String {
        let mut morceaux = Vec::new();
        for f in &self.contextes {
            match catch_unwind(AssertUnwindSafe(|| f(question))) {
                Ok(t) if !t.is_empty() => morceaux.push(t),
                Ok(_) => {}
                Err(_) => crate::journal::erreur("contexte en erreur (panique)"),
            }
        }
        morceaux.join("\n\n")
    }

    /// `POST /cerveau/apres` : lance les fonctions d'après-échange, chacune dans son fil.
    pub fn lancer_apres_echange(&self, question: &str, reponse: &str) {
        for f in &self.apres_echanges {
            let (f, q, r) = (f.clone(), question.to_string(), reponse.to_string());
            std::thread::spawn(move || {
                if catch_unwind(AssertUnwindSafe(|| f(&q, &r))).is_err() {
                    crate::journal::erreur("apres-echange en erreur (panique)");
                }
            });
        }
    }

    /// `POST /cerveau/fin` : « stop ». Le dernier module qui a quelque chose à dire l'emporte, comme en Python.
    pub fn fin(&self) -> Option<String> {
        let mut dire = None;
        for f in &self.fins {
            match catch_unwind(AssertUnwindSafe(|| f())) {
                Ok(Some(d)) if !d.is_empty() => dire = Some(d),
                Ok(_) => {}
                Err(_) => crate::journal::erreur("fin de conversation en erreur (panique)"),
            }
        }
        dire
    }

    /// `GET/POST /api/{nom}` : None si l'API n'existe pas ; sinon la réponse JSON ou le message d'erreur (500).
    pub fn appeler_api(&self, nom: &str, methode: &str, donnees: Value) -> Option<Result<Value, String>> {
        let f = self.apis.get(nom)?.clone();
        let r = catch_unwind(AssertUnwindSafe(|| f(methode, donnees))).unwrap_or_else(|_| Err("erreur interne".to_string()));
        Some(r.map(|v| if v.is_object() { v } else { json!({"ok": true, "donnees": v}) }))
    }

    /// Lance les tâches de fond des modules, chacune dans son fil. À appeler une fois, après l'installation.
    pub fn lancer_taches(&self) {
        for (i, t) in self.taches.iter().enumerate() {
            let (ctx, t) = (self.ctx.clone(), t.clone());
            std::thread::Builder::new()
                .name(format!("tache-{i}"))
                .spawn(move || {
                    if catch_unwind(AssertUnwindSafe(|| t(ctx))).is_err() {
                        crate::journal::erreur("tâche de fond en erreur (panique)");
                    }
                })
                .ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Module;

    struct Exemple;
    impl Module for Exemple {
        fn installer(&self, reg: &mut Registre) {
            reg.outil("dire_bonjour", "Dit bonjour.", vec![("nom", Param::texte("prénom"))], &["nom"], |a| {
                Resultat::dire(format!("Bonjour {} !", a.texte("nom").unwrap_or_default())).avec_pour_ia("salutation")
            });
            reg.outil("pause", "Pause.", vec![("minutes", Param::schema(json!({"type": "integer", "description": "durée"})))], &[], |a| {
                Resultat::dire(format!("{} min", a.entier("minutes").unwrap_or(10)))
            });
            reg.outil("eteindre", "Éteint.", vec![], &[], |_| Resultat::question("Tu es sûr ?", "Je reste.", || Resultat::dire("À plus !")));
            reg.outil("boum", "Plante.", vec![], &[], |_| panic!("boum"));
            reg.cacher_a_ia("boum");
            reg.regle(r"^salut (?P<nom>\w+)$", 50, |m, _| Some(vec![appel("dire_bonjour", json!({"nom": &m["nom"]}))]));
            reg.regle(r"^heure$", 5, |_, _| Some(vec![appel("pause", json!({}))]));
            reg.contexte(|q| if q.is_empty() { String::new() } else { format!("question={q}") });
            reg.intercepteur(|_, n| (n == "revision").then(|| "révision en cours".to_string()));
            reg.fin_conversation(|| Some("bilan".into()));
            reg.api("ping", |_, d| Ok(json!({"ok": true, "recu": d})));
            reg.api("liste", |_, _| Ok(json!([1, 2])));
        }
    }

    fn registre() -> Registre {
        let mut r = Registre::new(Ctx::pour_tests());
        Exemple.installer(&mut r);
        r
    }

    #[test]
    fn schemas_comme_le_python() {
        let r = registre();
        let s = r.schemas();
        assert_eq!(s.len(), 3, "l'outil cache n'est pas propose");
        assert_eq!(s[0], json!({"type": "function", "function": {"name": "dire_bonjour", "description": "Dit bonjour.",
            "parameters": {"type": "object", "properties": {"nom": {"type": "string", "description": "prénom"}}, "required": ["nom"]}}}));
        assert_eq!(s[1]["function"]["parameters"]["properties"]["minutes"]["type"], "integer");
        assert_eq!(r.noms_outils().len(), 4);
    }

    #[test]
    fn executer_et_erreurs() {
        let r = registre();
        let v = r.executer_json("dire_bonjour", json!({"nom": "Léa", "inconnu": 1}));
        assert_eq!(v, json!({"ok": true, "dire": "Bonjour Léa !", "annuler": "D'accord, j'annule.", "pour_ia": "salutation"}));
        assert_eq!(r.executer("dire_bonjour", json!({})).dire, "Il me manque une précision pour faire ça.");
        assert_eq!(r.executer("nexiste_pas", json!({})).dire, "Je ne sais pas encore faire ça.");
        assert_eq!(r.executer("boum", json!({})).dire, "Désolé, ça n'a pas marché.");
        assert_eq!(r.executer("pause", json!({"minutes": "7"})).dire, "7 min");
    }

    #[test]
    fn confirmation() {
        let r = registre();
        let v = r.executer_json("eteindre", json!({}));
        let id = v["confirmer"].as_u64().unwrap();
        assert!(id >= 1 << 40, "id aléatoire, pas un compteur");
        assert_eq!(r.confirmer(3), None, "un id du Python n'est pas le notre");
        assert_eq!(r.confirmer(id).unwrap()["dire"], "À plus !");
        assert_eq!(r.confirmer(id), None, "usage unique : la seconde fois, l'action a disparu");
        // deux questions : deux ids différents, chacun pour son action
        let (a, b) = (r.executer_json("eteindre", json!({}))["confirmer"].as_u64().unwrap(), r.executer_json("eteindre", json!({}))["confirmer"].as_u64().unwrap());
        assert_ne!(a, b);
        // expirée (plus de 30 s) : refus, l'action n'est pas exécutée
        let vieille = Instant::now().checked_sub(Duration::from_secs(31)).unwrap();
        let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r2 = ran.clone();
        r.confirmations.lock().unwrap().insert(42, (vieille, Box::new(move || { r2.store(true, std::sync::atomic::Ordering::SeqCst); Resultat::dire("fait") })));
        assert!(r.confirmer(42).unwrap()["dire"].as_str().unwrap().contains("trop longtemps"));
        assert!(!ran.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn avant_priorites_et_intercepteurs() {
        let r = registre();
        assert_eq!(r.avant("Révision !"), Avant::Dire("révision en cours".into()));
        assert_eq!(r.avant("Oublie tout"), Avant::Oubli);
        let Avant::Appels { appels, priorite } = r.avant("Salut Léa") else { panic!() };
        assert_eq!((appels[0].0.as_str(), priorite), ("dire_bonjour", 50));
        assert_eq!(r.avant("salut léa et lance chrome"), Avant::Rien, "plusieurs ordres : l'IA decide");
        assert_eq!(r.avant("blabla"), Avant::Rien);
        assert_eq!(r.avant("l'heure").json(), json!({}));
        assert_eq!(r.avant("salut Léa").json(), json!({"appels": [["dire_bonjour", {"nom": "lea"}]]}));
    }

    #[test]
    fn contexte_fin_api() {
        let r = registre();
        assert_eq!(r.contexte_texte(""), "");
        assert_eq!(r.contexte_texte("q"), "question=q");
        assert_eq!(r.fin(), Some("bilan".into()));
        assert_eq!(r.appeler_api("ping", "POST", json!({"a": 1})).unwrap().unwrap()["recu"]["a"], 1);
        assert_eq!(r.appeler_api("liste", "GET", json!({})).unwrap().unwrap(), json!({"ok": true, "donnees": [1, 2]}));
        assert!(r.appeler_api("nope", "GET", json!({})).is_none());
    }

    #[test]
    fn simulation() {
        let mut r = Registre::new(Ctx::pour_tests().simule());
        Exemple.installer(&mut r);
        assert!(r.executer("pause", json!({"minutes": 3})).dire.starts_with("(simulé : pause"));
        assert_eq!(r.ctx().appels_simules()[0].0, "pause");
    }
}
