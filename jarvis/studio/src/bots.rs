//! Les bots : des assistants personnalisés (à la manière des GPTs) qui travaillent seuls, PROPOSENT et PRENNENT DES DÉCISIONS
//! selon leur niveau d'autonomie.
//!
//! Ce module contient le MODÈLE (`Bot`), son stockage JSON (%APPDATA%\Jarvis\studio\bots\), les 6 bots fournis, la matrice
//! autonomie × risque, l'état du flux « Pour toi », le journal des décisions, les préférences apprises et la logique pure du
//! conseil. L'exécution (fils de travail, appels au routeur) est dans `bots_run.rs`, l'affichage dans `bots_ui.rs`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::automatisations::Frequence;
use crate::autorisations::{ModePermission, Niveau};
use crate::stockage::{self, maintenant_ms};

pub const LIMITE_FICHIER: usize = 20_000;
pub const LIMITE_TOTAL: usize = 60_000;
pub const EXTENSIONS: [&str; 24] = [
    "txt", "md", "rs", "py", "js", "ts", "json", "toml", "yaml", "yml", "csv", "html", "css", "c", "h", "cpp", "java", "cs", "go", "sh", "ps1", "bat", "xml", "log",
];

// ---------------------------------------------------------------- autonomie

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Autonomie {
    /// Propose seulement : toujours une carte, jamais d'action seule.
    #[default]
    Propose,
    /// Décide pour les petites choses : agit seul pour Lire et Modifier, propose pour Dangereux.
    Petites,
    /// Décide de tout : agit, mais reste soumis au mode d'autorisation global.
    Tout,
}

pub const AUTONOMIES: [Autonomie; 3] = [Autonomie::Propose, Autonomie::Petites, Autonomie::Tout];

impl Autonomie {
    pub fn libelle(self) -> &'static str {
        match self {
            Autonomie::Propose => "Propose seulement",
            Autonomie::Petites => "Décide pour les petites choses",
            Autonomie::Tout => "Décide de tout",
        }
    }
    pub fn court(self) -> &'static str {
        match self {
            Autonomie::Propose => "Propose",
            Autonomie::Petites => "Petites choses",
            Autonomie::Tout => "Décide de tout",
        }
    }
    pub fn icone(self) -> &'static str {
        match self {
            Autonomie::Propose => "💡",
            Autonomie::Petites => "⚖",
            Autonomie::Tout => "🚀",
        }
    }
    pub fn depuis(s: &str) -> Autonomie {
        let s = crate::pont_jarvis::sans_accents(&s.to_lowercase());
        if s.contains("tout") {
            Autonomie::Tout
        } else if s.contains("petite") {
            Autonomie::Petites
        } else {
            Autonomie::Propose
        }
    }
}

/// Ce que le bot fait d'une action qu'il veut entreprendre.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// Une carte « Pour toi » : l'utilisateur décide.
    Proposer,
    /// Le bot agit seul, sans rien demander.
    Agir,
    /// Le bot agit, mais le mode d'autorisation global demande l'accord (bandeau d'accord).
    AgirAvecAccord,
}

/// LA matrice autonomie × risque (voir le brief) :
/// - Propose seulement : toujours une carte ;
/// - Petites choses : agit seul pour Lire et Modifier, propose pour Dangereux ;
/// - Décide de tout : agit, mais reste soumis au mode d'autorisation global ; en Tout autoriser, plus aucune demande.
/// Le mode Plan (lecture seule) l'emporte toujours : rien qui modifie n'est exécuté, on propose.
pub fn decider(autonomie: Autonomie, niveau: Niveau, mode: ModePermission) -> Verdict {
    if mode == ModePermission::Plan && niveau != Niveau::Lire {
        return Verdict::Proposer;
    }
    match autonomie {
        Autonomie::Propose => Verdict::Proposer,
        Autonomie::Petites => match niveau {
            Niveau::Lire | Niveau::Modifier => Verdict::Agir,
            Niveau::Dangereux => Verdict::Proposer,
        },
        Autonomie::Tout => match (mode, niveau) {
            (ModePermission::ToutAutoriser, _) => Verdict::Agir,
            (_, Niveau::Lire) => Verdict::Agir,
            (ModePermission::AccepterModifs, Niveau::Modifier) => Verdict::Agir,
            _ => Verdict::AgirAvecAccord,
        },
    }
}

// ---------------------------------------------------------------- le modèle

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Connaissance {
    pub nom: String,
    pub contenu: String,
    /// Le fichier a été tronqué à la limite de taille.
    pub tronque: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Planning {
    pub actif: bool,
    pub frequence: Frequence,
}

impl Default for Planning {
    fn default() -> Self {
        Planning { actif: true, frequence: Frequence::Quotidien { h: 8, m: 0 } }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Bot {
    pub id: String,
    // identité
    pub nom: String,
    pub emoji: String,
    pub couleur: [u8; 3],
    pub description: String,
    // comportement
    pub instructions: String,
    /// « auto » ou l'identifiant d'un fournisseur.
    pub fournisseur: String,
    /// Vide = modèle par défaut du fournisseur.
    pub modele: String,
    /// « auto », « bas », « moyen », « haut », « max ».
    pub reflexion: String,
    /// Sous-ensemble du registre d'outils.
    pub outils: Vec<String>,
    pub connaissances: Vec<Connaissance>,
    /// 4 phrases d'amorce.
    pub amorces: Vec<String>,
    pub autonomie: Autonomie,
    pub planning: Option<Planning>,
    /// Un des 6 bots fournis.
    pub fourni: bool,
}

impl Default for Bot {
    fn default() -> Self {
        Bot {
            id: String::new(),
            nom: "Nouveau bot".into(),
            emoji: "🤖".into(),
            couleur: [99, 102, 241],
            description: String::new(),
            instructions: String::new(),
            fournisseur: "auto".into(),
            modele: String::new(),
            reflexion: "auto".into(),
            outils: Vec::new(),
            connaissances: Vec::new(),
            amorces: Vec::new(),
            autonomie: Autonomie::Propose,
            planning: None,
            fourni: false,
        }
    }
}

/// Identifiant de fichier sûr : « Mon Bot Été » → « mon-bot-ete ».
pub fn identifiant(nom: &str) -> String {
    let s = crate::pont_jarvis::sans_accents(&nom.to_lowercase());
    let mut r = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            r.push(c);
        } else if !r.ends_with('-') && !r.is_empty() {
            r.push('-');
        }
    }
    let r = r.trim_matches('-').to_string();
    if r.is_empty() { format!("bot-{}", maintenant_ms()) } else { r.chars().take(40).collect() }
}

impl Bot {
    /// Complète ce qui manque (id, 4 amorces) et borne les valeurs : à appeler après une lecture ou une saisie.
    pub fn normaliser(&mut self) {
        self.nom = self.nom.trim().to_string();
        if self.nom.is_empty() {
            self.nom = "Bot sans nom".into();
        }
        if self.id.trim().is_empty() {
            self.id = identifiant(&self.nom);
        }
        self.id = identifiant(&self.id);
        if self.emoji.trim().is_empty() {
            self.emoji = "🤖".into();
        }
        if self.fournisseur.trim().is_empty() {
            self.fournisseur = "auto".into();
        }
        self.amorces.truncate(4);
        while self.amorces.len() < 4 {
            self.amorces.push(String::new());
        }
    }

    pub fn amorces_utiles(&self) -> Vec<&str> {
        self.amorces.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).collect()
    }

    /// Le bot a-t-il un planning actif (relié aux Automatisations) ?
    pub fn planifie(&self) -> bool {
        self.planning.as_ref().is_some_and(|p| p.actif)
    }

    /// Les connaissances injectées dans le contexte, bornées : `LIMITE_FICHIER` par fichier, `LIMITE_TOTAL` au total.
    pub fn contexte_connaissances(&self) -> String {
        let mut reste = LIMITE_TOTAL;
        let mut s = String::new();
        for k in &self.connaissances {
            if reste == 0 {
                s.push_str("\n(… autres fichiers ignorés : limite de taille atteinte)\n");
                break;
            }
            let mut t: String = k.contenu.chars().take(LIMITE_FICHIER.min(reste)).collect();
            let coupe = t.chars().count() < k.contenu.chars().count();
            reste -= t.chars().count();
            if coupe {
                t.push_str("\n(… fichier tronqué)");
            }
            s.push_str(&format!("### {}\n{}\n\n", k.nom, t));
        }
        s
    }

    /// Le prompt système complet du bot : identité, instructions, autonomie, préférences apprises, connaissances.
    pub fn prompt(&self, preferences: &str) -> String {
        let mut s = format!("Tu es {} {}, un bot personnalisé de Jarvis Studio.", self.emoji, self.nom);
        if !self.description.trim().is_empty() {
            s.push_str(&format!(" {}", self.description.trim()));
        }
        s.push_str("\nTu réponds en français, de façon claire et concise.");
        if !self.instructions.trim().is_empty() {
            s.push_str(&format!("\n\n# Instructions\n{}", self.instructions.trim()));
        }
        s.push_str(&format!(
            "\n\n# Autonomie : {}\n{}",
            self.autonomie.libelle(),
            match self.autonomie {
                Autonomie::Propose => "Tu PROPOSES, tu ne décides rien seul : toute action passe par l'accord de l'utilisateur.",
                Autonomie::Petites => "Tu peux décider seul des petites choses (lire, modifier) ; pour tout ce qui est dangereux (supprimer, exécuter), tu proposes.",
                Autonomie::Tout => "Tu peux décider de tout, dans le respect du mode d'autorisation de l'application.",
            }
        ));
        if !preferences.trim().is_empty() {
            s.push_str(&format!("\n\n# Ce que tu as appris de l'utilisateur (ses oui et ses non précédents)\n{}", preferences.trim()));
        }
        let k = self.contexte_connaissances();
        if !k.trim().is_empty() {
            s.push_str(&format!("\n\n# Fichiers de connaissance (à utiliser comme référence)\n{k}"));
        }
        s
    }

    /// Un bot proposé par le modèle (onglet « Créer ») : JSON éventuellement entouré de texte ou de ```.
    /// `outils_connus` : les noms du registre ; les autres sont ignorés.
    pub fn depuis_reponse_modele(texte: &str, outils_connus: &[String]) -> Result<Bot, String> {
        let debut = texte.find('{').ok_or("le modèle n'a pas renvoyé de configuration (pas de JSON)")?;
        let fin = texte.rfind('}').ok_or("JSON incomplet")?;
        if fin < debut {
            return Err("JSON incomplet".into());
        }
        let v: Value = serde_json::from_str(&texte[debut..=fin]).map_err(|e| format!("JSON illisible : {e}"))?;
        let chaine = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        let mut b = Bot { nom: chaine("nom"), emoji: chaine("emoji"), description: chaine("description"), instructions: chaine("instructions"), ..Default::default() };
        if b.nom.is_empty() {
            return Err("le modèle n'a pas donné de nom".into());
        }
        b.autonomie = Autonomie::depuis(&chaine("autonomie"));
        if let Some(r) = v.get("reflexion").and_then(|x| x.as_str()) {
            b.reflexion = crate::reflexion::Niveau::depuis(r).id().into();
        }
        b.outils = v
            .get("outils")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str()).filter(|n| outils_connus.iter().any(|o| o == n)).map(String::from).collect())
            .unwrap_or_default();
        b.amorces = v.get("amorces").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(String::from).collect()).unwrap_or_default();
        if let Some(c) = v.get("couleur").and_then(|x| x.as_str()) {
            if let Some(rgb) = couleur_depuis_hex(c) {
                b.couleur = rgb;
            }
        }
        b.normaliser();
        Ok(b)
    }
}

pub fn couleur_depuis_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// Lit un fichier de connaissance (texte ou code) avec la limite de taille.
pub fn lire_connaissance(chemin: &Path) -> Result<Connaissance, String> {
    let ext = chemin.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("type « .{ext} » non pris en charge (texte, Markdown ou code : {})", EXTENSIONS[..8].join(", ")));
    }
    let octets = std::fs::read(chemin).map_err(|e| format!("lecture impossible : {e}"))?;
    let texte = String::from_utf8_lossy(&octets).to_string();
    let tronque = texte.chars().count() > LIMITE_FICHIER;
    let contenu: String = texte.chars().take(LIMITE_FICHIER).collect();
    let nom = chemin.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Ok(Connaissance { nom, contenu, tronque })
}

// ---------------------------------------------------------------- stockage des bots

pub fn dossier_bots() -> PathBuf {
    let d = stockage::dossier().join("bots");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn chemin_bot(id: &str) -> PathBuf {
    dossier_bots().join(format!("{}.json", identifiant(id)))
}

pub fn enregistrer_bot(b: &Bot) {
    if let Ok(t) = serde_json::to_string_pretty(b) {
        let _ = crate::stockage::ecrire_atomique(&chemin_bot(&b.id), t);
    }
}

pub fn supprimer_bot(id: &str) {
    let _ = std::fs::remove_file(chemin_bot(id));
}

/// Les outils ajoutés au bot « Code » (ceux qui existent déjà dans le dossier des bots les reçoivent une fois).
const OUTILS_CODE: [&str; 5] = ["editer_fichier", "chercher_texte", "compiler_jarvis", "tester_jarvis", "guide_jarvis"];

/// Tous les bots du dossier ; au tout premier lancement, les 6 bots fournis y sont écrits (puis modifiables ou supprimables).
pub fn charger_bots() -> Vec<Bot> {
    let d = dossier_bots();
    let marqueur = d.join(".initialise");
    if !marqueur.exists() {
        for b in bots_fournis() {
            if !chemin_bot(&b.id).exists() {
                enregistrer_bot(&b);
            }
        }
        let _ = std::fs::write(&marqueur, "1");
    }
    let mut v: Vec<Bot> = std::fs::read_dir(&d)
        .map(|r| {
            r.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .filter_map(|t| serde_json::from_str::<Bot>(&t).ok())
                .map(|mut b| {
                    b.normaliser();
                    b
                })
                .collect()
        })
        .unwrap_or_default();
    // une fois : le bot « Code » déjà enregistré reçoit les outils de travail sur le code (ses autres réglages ne bougent pas)
    let marqueur_code = d.join(".outils-code-v1");
    if !marqueur_code.exists() {
        for b in v.iter_mut().filter(|b| b.id == "code") {
            for o in OUTILS_CODE {
                if !b.outils.iter().any(|x| x == o) {
                    b.outils.push(o.to_string());
                }
            }
            enregistrer_bot(b);
        }
        let _ = std::fs::write(&marqueur_code, "1");
    }
    let ordre = |b: &Bot| bots_fournis().iter().position(|f| f.id == b.id).unwrap_or(usize::MAX);
    v.sort_by(|a, b| ordre(a).cmp(&ordre(b)).then(a.nom.to_lowercase().cmp(&b.nom.to_lowercase())));
    v
}

pub fn exporter(b: &Bot, chemin: &Path) -> Result<(), String> {
    let t = serde_json::to_string_pretty(b).map_err(|e| e.to_string())?;
    crate::stockage::ecrire_atomique(chemin, t).map_err(|e| format!("écriture impossible : {e}"))
}

/// Importe un bot .json. `existants` : les identifiants déjà pris (un nouvel identifiant est alors créé).
pub fn importer(chemin: &Path, existants: &[String]) -> Result<Bot, String> {
    let t = std::fs::read_to_string(chemin).map_err(|e| format!("lecture impossible : {e}"))?;
    let mut b: Bot = serde_json::from_str(&t).map_err(|e| format!("ce fichier n'est pas un bot Jarvis Studio : {e}"))?;
    if b.nom.trim().is_empty() {
        return Err("le fichier ne contient pas de nom de bot".into());
    }
    b.fourni = false;
    b.normaliser();
    if existants.contains(&b.id) {
        let base = b.id.clone();
        let mut n = 2;
        while existants.contains(&format!("{base}-{n}")) {
            n += 1;
        }
        b.id = format!("{base}-{n}");
    }
    Ok(b)
}

/// « @Chercheur trouve… » : retrouve les mentions de bots dans un texte et découpe les sous-tâches.
/// Renvoie (indice du bot, tâche). Texte sans mention → liste vide.
pub fn mentions(texte: &str, bots: &[Bot]) -> Vec<(usize, String)> {
    let norm = |s: &str| crate::pont_jarvis::sans_accents(&s.to_lowercase());
    let mut reperes: Vec<(usize, usize, usize)> = Vec::new(); // (début, fin, bot)
    let chars: Vec<(usize, char)> = texte.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1 == '@' && (i == 0 || !chars[i - 1].1.is_alphanumeric()) {
            let debut = chars[i].0;
            let mut j = i + 1;
            while j < chars.len() && (chars[j].1.is_alphanumeric() || chars[j].1 == '_' || chars[j].1 == '-') {
                j += 1;
            }
            let fin = chars.get(j).map(|c| c.0).unwrap_or(texte.len());
            let mot = norm(&texte[debut + 1..fin]);
            if let Some(k) = bots.iter().position(|b| norm(&b.nom) == mot || b.id == mot) {
                reperes.push((debut, fin, k));
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (n, (_, fin, k)) in reperes.iter().enumerate() {
        let suite = reperes.get(n + 1).map(|r| r.0).unwrap_or(texte.len());
        let mut tache = texte[*fin..suite].trim().trim_matches(|c: char| c == ',' || c == ':').trim().to_string();
        if tache.is_empty() {
            // « @Chercheur » seul : toute la phrase, sans les mentions
            let mut t = texte.to_string();
            for (d, f, _) in reperes.iter().rev() {
                t.replace_range(*d..*f, "");
            }
            tache = t.trim().to_string();
        }
        out.push((*k, tache));
    }
    out
}

// ---------------------------------------------------------------- les 6 bots fournis

fn noms(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}

fn amorces(l: [&str; 4]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}

pub fn bots_fournis() -> Vec<Bot> {
    let base = |id: &str, nom: &str, emoji: &str, couleur: [u8; 3], description: &str, instructions: &str, outils: &[&str], autonomie: Autonomie, a: [&str; 4]| Bot {
        id: id.into(),
        nom: nom.into(),
        emoji: emoji.into(),
        couleur,
        description: description.into(),
        instructions: instructions.into(),
        outils: noms(outils),
        autonomie,
        amorces: amorces(a),
        fourni: true,
        ..Default::default()
    };
    vec![
        base(
            "chercheur",
            "Chercheur",
            "🔎",
            [59, 130, 246],
            "Recherche sur le web, lit les pages et rend une synthèse sourcée.",
            "Tu cherches sur le web avec web_recherche, tu LIS les meilleures pages avec web_lire, puis tu rédiges une synthèse courte. Cite tes sources avec leurs numéros [1], [2]. Ne réponds jamais de mémoire pour une information récente.",
            &["web_recherche", "web_lire", "plan_maj", "plan_cocher"],
            Autonomie::Petites,
            ["Trouve la dernière version stable de Rust", "Résume l'actualité du jour sur l'IA", "Compare deux outils et donne tes sources", "Vérifie cette information : "],
        ),
        base(
            "fichiers",
            "Fichiers",
            "📁",
            [245, 158, 11],
            "Lit, range et renomme des fichiers dans les dossiers autorisés.",
            "Tu travailles dans le bac à sable. Tu listes et lis les fichiers avant d'agir, tu expliques ce que tu comptes déplacer ou écrire, et tu ne supprimes qu'avec un accord clair.",
            &["fichiers_lister", "fichiers_lire", "fichiers_ecrire", "fichiers_deplacer", "fichiers_supprimer", "plan_maj", "plan_cocher"],
            Autonomie::Propose,
            ["Liste le contenu de mon dossier de travail", "Propose un rangement de mon dossier Téléchargements", "Lis ce fichier et résume-le", "Trouve les gros fichiers inutiles"],
        ),
        base(
            "systeme",
            "Système",
            "🖥️",
            [16, 185, 129],
            "Observe et pilote le PC : applications, commandes, état de Jarvis.",
            "Tu observes l'état du PC et de Jarvis, tu proposes des actions simples. Les commandes PowerShell sont dangereuses : explique-les avant, et préfère les commandes de lecture.",
            &["powershell", "ouvrir", "jarvis_etat", "jarvis_lire", "plan_maj", "plan_cocher"],
            Autonomie::Propose,
            ["Donne l'état de mon PC", "Quelles applications consomment le plus de mémoire ?", "Ouvre le dossier Documents", "Quel est l'état de Jarvis ?"],
        ),
        base(
            "code",
            "Code",
            "💻",
            [139, 92, 246],
            "Écrit, relit et corrige du code dans tes dossiers autorisés.",
            "Tu écris du code propre et simple. Tu cherches avec chercher_texte, tu lis par plage de lignes (jamais un gros fichier entier), tu modifies avec editer_fichier (jamais en réécrivant tout un fichier), tu compiles avec compiler_jarvis après chaque fichier puis tu testes avec tester_jarvis. Appelle guide_jarvis pour les règles du projet Jarvis.",
            &["fichiers_lister", "fichiers_lire", "fichiers_ecrire", "editer_fichier", "chercher_texte", "compiler_jarvis", "tester_jarvis", "guide_jarvis", "powershell", "plan_maj", "plan_cocher"],
            Autonomie::Propose,
            ["Relis ce fichier et cherche les bugs", "Écris une fonction qui…", "Explique ce que fait ce code", "Ajoute des tests pour ce module"],
        ),
        base(
            "memoire",
            "Mémoire",
            "🧠",
            [236, 72, 153],
            "Retient et retrouve ce qui compte : souvenirs, préférences, tâches de Jarvis.",
            "Tu consultes la mémoire et les tâches de Jarvis avec jarvis_lire. Tu proposes ce qu'il faut retenir ou oublier, sans rien inventer, et tu cites ce que tu as lu.",
            &["jarvis_lire", "jarvis_etat", "jarvis_demander", "plan_maj", "plan_cocher"],
            Autonomie::Petites,
            ["Que sais-tu de mes préférences ?", "Qu'est-ce qu'il faut retenir de aujourd'hui ?", "Rappelle-moi mes tâches en cours", "Fais le point sur ma mémoire"],
        ),
        base(
            "planificateur",
            "Planificateur",
            "⏰",
            [239, 68, 68],
            "Organise ta journée : tâches, rappels, habitudes, et propose un planning.",
            "Tu lis les tâches, rappels et habitudes de Jarvis avec jarvis_lire, puis tu proposes un planning réaliste pour la journée ou la semaine. Tu demandes avant de créer ou changer un rappel.",
            &["jarvis_lire", "jarvis_etat", "jarvis_demander", "plan_maj", "plan_cocher"],
            Autonomie::Propose,
            ["Prépare mon planning de la journée", "Quelles sont mes tâches en retard ?", "Propose une routine du matin", "Qu'est-ce qui est prévu cette semaine ?"],
        ),
    ]
}

// ---------------------------------------------------------------- préférences apprises (oui / non)

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Preference {
    pub titre: String,
    /// « oui » ou « non ».
    pub reponse: String,
    pub quand_ms: u64,
}

fn chemin_prefs(bot: &str) -> PathBuf {
    let d = stockage::dossier().join("preferences");
    let _ = std::fs::create_dir_all(&d);
    d.join(format!("{}.json", identifiant(bot)))
}

pub fn charger_prefs(bot: &str) -> Vec<Preference> {
    std::fs::read_to_string(chemin_prefs(bot)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Apprendre : enregistre un oui ou un non dans le fichier de préférences du bot (200 au plus).
pub fn enregistrer_pref(bot: &str, titre: &str, oui: bool) {
    let mut p = charger_prefs(bot);
    p.push(Preference { titre: titre.chars().take(160).collect(), reponse: if oui { "oui" } else { "non" }.into(), quand_ms: maintenant_ms() });
    if p.len() > 200 {
        let n = p.len() - 200;
        p.drain(..n);
    }
    if let Ok(t) = serde_json::to_string_pretty(&p) {
        let _ = crate::stockage::ecrire_atomique(&chemin_prefs(bot), t);
    }
}

/// Le résumé ajouté au prompt du bot la fois suivante.
pub fn resumer_prefs(p: &[Preference]) -> String {
    let oui: Vec<&Preference> = p.iter().filter(|x| x.reponse == "oui").collect();
    let non: Vec<&Preference> = p.iter().filter(|x| x.reponse == "non").collect();
    if oui.is_empty() && non.is_empty() {
        return String::new();
    }
    let liste = |v: &[&Preference]| v.iter().rev().take(8).map(|x| format!("« {} »", x.titre)).collect::<Vec<_>>().join(" ; ");
    let mut s = String::new();
    if !oui.is_empty() {
        s.push_str(&format!("- Il a ACCEPTÉ {} proposition(s), récentes : {}.\n", oui.len(), liste(&oui)));
    }
    if !non.is_empty() {
        s.push_str(&format!("- Il a REFUSÉ {} proposition(s), récentes : {}. Ne propose plus ce genre de chose.\n", non.len(), liste(&non)));
    }
    s
}

// ---------------------------------------------------------------- le flux « Pour toi »

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct ActionBot {
    pub outil: String,
    pub args: Value,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EtatCarte {
    /// Nouvelle : attend la réponse de l'utilisateur.
    #[default]
    Nouveau,
    /// « Oui, fais-le » : accepté (l'action est en cours ou faite).
    Accepte,
    /// « Plus tard » : revient dans `PLUS_TARD_MS`.
    PlusTard,
    /// « Non ».
    Refuse,
    /// Le bot a agi seul (autonomie) : information.
    AgiSeul,
}

pub const PLUS_TARD_MS: u64 = 3_600_000;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reponse {
    Oui,
    PlusTard,
    Non,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Carte {
    pub id: u64,
    pub bot_id: String,
    pub bot_nom: String,
    pub emoji: String,
    pub couleur: [u8; 3],
    pub titre: String,
    pub contenu: String,
    /// Le raisonnement : bouton « Pourquoi ? ».
    pub pourquoi: String,
    pub action: Option<ActionBot>,
    /// « Lire », « Modifier » ou « Dangereux ».
    pub niveau: String,
    pub etat: EtatCarte,
    pub cree_ms: u64,
    pub revient_ms: u64,
    pub resultat: String,
}

impl Carte {
    /// La carte compte-t-elle comme « nouveau » à `maintenant` ? (nouvelle, ou « plus tard » arrivé à échéance)
    pub fn est_nouvelle(&self, maintenant: u64) -> bool {
        match self.etat {
            EtatCarte::Nouveau => true,
            EtatCarte::PlusTard => maintenant >= self.revient_ms,
            _ => false,
        }
    }

    /// Applique la réponse de l'utilisateur. Renvoie vrai si l'action doit être exécutée (Oui sur une carte avec action).
    pub fn repondre(&mut self, r: Reponse, maintenant: u64) -> bool {
        match r {
            Reponse::Oui => {
                self.etat = EtatCarte::Accepte;
                self.action.is_some()
            }
            Reponse::PlusTard => {
                self.etat = EtatCarte::PlusTard;
                self.revient_ms = maintenant + PLUS_TARD_MS;
                false
            }
            Reponse::Non => {
                self.etat = EtatCarte::Refuse;
                false
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Flux {
    pub cartes: Vec<Carte>,
    /// Dernière exécution du flux (mode Local : 1 par heure).
    pub derniere_exec_ms: u64,
}

pub const LIMITE_LOCAL_MS: u64 = 3_600_000;

/// Mode Local : le flux est limité à 1 exécution par heure.
pub fn flux_autorise(local: bool, derniere_ms: u64, maintenant: u64) -> bool {
    !local || maintenant.saturating_sub(derniere_ms) >= LIMITE_LOCAL_MS
}

impl Flux {
    pub fn charger() -> Flux {
        stockage::charger_json("flux.json").unwrap_or_default()
    }
    pub fn enregistrer(&self) {
        stockage::enregistrer_json("flux.json", self);
    }
    /// Le compteur du segment « Bots ».
    pub fn nouveaux(&self, maintenant: u64) -> usize {
        self.cartes.iter().filter(|c| c.est_nouvelle(maintenant)).count()
    }
    pub fn ajouter(&mut self, c: Carte) {
        self.cartes.insert(0, c);
        if self.cartes.len() > 100 {
            self.cartes.truncate(100);
        }
    }
}

// ---------------------------------------------------------------- journal des décisions

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Annulation {
    /// Réécrit l'ancien contenu (ou supprime le fichier s'il n'existait pas).
    RestaurerFichier { chemin: String, ancien: Option<String> },
    /// Remet un fichier déplacé à sa place.
    Deplacer { de: String, vers: String },
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum StatutDecision {
    #[default]
    Fait,
    Propose,
    Accepte,
    Refuse,
    Echec,
    Annule,
}

impl StatutDecision {
    pub fn libelle(self) -> &'static str {
        match self {
            StatutDecision::Fait => "Fait",
            StatutDecision::Propose => "Proposé",
            StatutDecision::Accepte => "Accepté",
            StatutDecision::Refuse => "Refusé",
            StatutDecision::Echec => "Échec",
            StatutDecision::Annule => "Annulé",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct EntreeDecision {
    pub id: u64,
    pub quand_ms: u64,
    pub heure: String,
    pub bot_id: String,
    pub bot: String,
    pub emoji: String,
    pub quoi: String,
    pub pourquoi: String,
    pub resultat: String,
    pub statut: StatutDecision,
    pub annulation: Option<Annulation>,
}

pub fn charger_decisions() -> Vec<EntreeDecision> {
    stockage::charger_json("decisions.json").unwrap_or_default()
}

pub fn enregistrer_decisions(v: &[EntreeDecision]) {
    let v = if v.len() > 300 { &v[v.len() - 300..] } else { v };
    stockage::enregistrer_json("decisions.json", &v);
}

/// ↩ Annuler : défait l'action quand c'est possible.
pub fn annuler(a: &Annulation) -> Result<String, String> {
    match a {
        Annulation::RestaurerFichier { chemin, ancien } => match ancien {
            Some(t) => std::fs::write(chemin, t).map(|_| format!("Fichier « {chemin} » remis dans son état d'avant.")).map_err(|e| e.to_string()),
            None => std::fs::remove_file(chemin).map(|_| format!("Fichier « {chemin} » créé par le bot : retiré.")).map_err(|e| e.to_string()),
        },
        Annulation::Deplacer { de, vers } => std::fs::rename(vers, de).map(|_| format!("« {vers} » remis à « {de} ».")).map_err(|e| e.to_string()),
    }
}

// ---------------------------------------------------------------- le conseil des bots (logique pure)

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vote {
    Pour,
    Contre,
    Abstention,
}

impl Vote {
    pub fn libelle(self) -> &'static str {
        match self {
            Vote::Pour => "Pour",
            Vote::Contre => "Contre",
            Vote::Abstention => "Abstention",
        }
    }
}

/// Les 3 membres du conseil : (nom, emoji, consigne).
pub const MEMBRES: [(&str, &str, &str); 3] = [
    ("Prudent", "🛡️", "Tu es PRUDENT : tu cherches les risques, ce qui peut mal tourner, ce qui est irréversible. Tu dis non dès qu'un doute sérieux existe."),
    ("Créatif", "🎨", "Tu es CRÉATIF : tu cherches d'autres façons de faire, des alternatives plus simples ou plus belles, et tu dis ce que l'utilisateur n'a pas pensé à demander."),
    ("Efficace", "⚡", "Tu es EFFICACE : tu juges le gain réel (temps, effort, résultat) par rapport au coût. Tu votes pour ce qui avance le plus vite sans casse."),
];

/// Lit « {"avis": "...", "vote": "pour|contre|abstention"} » (ou un texte libre qui contient le vote).
pub fn analyser_avis(texte: &str) -> (String, Vote) {
    let vote_de = |s: &str| {
        let s = crate::pont_jarvis::sans_accents(&s.to_lowercase());
        if s.contains("contre") || s.contains("non") && !s.contains("pour") {
            Vote::Contre
        } else if s.contains("pour") || s.contains("oui") {
            Vote::Pour
        } else {
            Vote::Abstention
        }
    };
    if let (Some(d), Some(f)) = (texte.find('{'), texte.rfind('}')) {
        if f > d {
            if let Ok(v) = serde_json::from_str::<Value>(&texte[d..=f]) {
                let avis = v.get("avis").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let vote = v.get("vote").and_then(|x| x.as_str()).map(vote_de).unwrap_or(Vote::Abstention);
                if !avis.is_empty() {
                    return (avis, vote);
                }
            }
        }
    }
    // texte libre : le vote est cherché dans la dernière ligne qui en parle
    let vote = texte.lines().rev().find(|l| l.to_lowercase().contains("vote")).map(vote_de).unwrap_or(Vote::Abstention);
    (texte.trim().to_string(), vote)
}

/// Le verdict : la majorité des votes ; égalité → à l'utilisateur de trancher.
pub fn verdict(votes: &[Option<Vote>]) -> (String, Option<Vote>) {
    let pour = votes.iter().filter(|v| **v == Some(Vote::Pour)).count();
    let contre = votes.iter().filter(|v| **v == Some(Vote::Contre)).count();
    let recus = votes.iter().filter(|v| v.is_some()).count();
    if recus == 0 {
        return ("Le conseil n'a pas pu se réunir (aucun modèle n'a répondu).".into(), None);
    }
    if pour > contre {
        (format!("Verdict : POUR ({pour} contre {contre}). Le conseil conseille d'y aller."), Some(Vote::Pour))
    } else if contre > pour {
        (format!("Verdict : CONTRE ({contre} contre {pour}). Le conseil conseille de ne pas le faire."), Some(Vote::Contre))
    } else {
        ("Verdict : partagé. Le conseil ne tranche pas, c'est à toi de décider.".into(), Some(Vote::Abstention))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bot_test() -> Bot {
        let mut b = Bot {
            nom: "Veilleur d'Été".into(),
            emoji: "🌅".into(),
            description: "Surveille des choses".into(),
            instructions: "Fais ceci.".into(),
            fournisseur: "groq".into(),
            modele: "llama-3.3-70b-versatile".into(),
            reflexion: "moyen".into(),
            outils: vec!["web_recherche".into(), "fichiers_lire".into()],
            connaissances: vec![Connaissance { nom: "notes.md".into(), contenu: "bonjour".into(), tronque: false }],
            amorces: vec!["a".into(), "b".into()],
            autonomie: Autonomie::Petites,
            planning: Some(Planning { actif: true, frequence: Frequence::Hebdo { jour: 1, h: 9, m: 30 } }),
            ..Default::default()
        };
        b.normaliser();
        b
    }

    #[test]
    fn serialisation_aller_retour() {
        let b = bot_test();
        assert_eq!(b.id, "veilleur-d-ete");
        assert_eq!(b.amorces.len(), 4);
        let t = serde_json::to_string_pretty(&b).unwrap();
        let r: Bot = serde_json::from_str(&t).unwrap();
        assert_eq!(b, r);
        // un JSON incomplet (ancien fichier, import à la main) se lit quand même
        let mini: Bot = serde_json::from_str(r#"{"nom":"Mini"}"#).unwrap();
        assert_eq!(mini.autonomie, Autonomie::Propose);
        assert_eq!(mini.fournisseur, "auto");
        assert!(mini.planning.is_none());
    }

    #[test]
    fn export_import_fichier_json() {
        let d = std::env::temp_dir().join(format!("studio-test-bot-{}", maintenant_ms()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("bot.json");
        let b = bot_test();
        exporter(&b, &f).unwrap();
        let i = importer(&f, &[]).unwrap();
        assert_eq!(i.nom, b.nom);
        assert_eq!(i.planning, b.planning);
        // identifiant déjà pris : un nouveau est créé
        let j = importer(&f, &["veilleur-d-ete".to_string()]).unwrap();
        assert_eq!(j.id, "veilleur-d-ete-2");
        std::fs::write(&f, "pas du json").unwrap();
        assert!(importer(&f, &[]).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn matrice_autonomie_risque() {
        use Autonomie::*;
        use ModePermission::*;
        use Niveau::*;
        use Verdict::*;
        // Propose seulement : toujours une carte
        for m in [Demander, AccepterModifs, Plan, ToutAutoriser] {
            for n in [Lire, Modifier, Dangereux] {
                assert_eq!(decider(Propose, n, m), Proposer, "{m:?} {n:?}");
            }
        }
        // Petites choses : agit seul pour Lire et Modifier, propose pour Dangereux
        assert_eq!(decider(Petites, Lire, Demander), Agir);
        assert_eq!(decider(Petites, Modifier, Demander), Agir);
        assert_eq!(decider(Petites, Dangereux, Demander), Proposer);
        assert_eq!(decider(Petites, Dangereux, ToutAutoriser), Proposer);
        // Décide de tout : soumis au mode global ; Tout autoriser = plus aucune demande
        assert_eq!(decider(Tout, Lire, Demander), Agir);
        assert_eq!(decider(Tout, Modifier, Demander), AgirAvecAccord);
        assert_eq!(decider(Tout, Dangereux, Demander), AgirAvecAccord);
        assert_eq!(decider(Tout, Modifier, AccepterModifs), Agir);
        assert_eq!(decider(Tout, Dangereux, AccepterModifs), AgirAvecAccord);
        for n in [Lire, Modifier, Dangereux] {
            assert_eq!(decider(Tout, n, ToutAutoriser), Agir);
        }
        // le mode Plan (lecture seule) l'emporte : rien ne modifie
        assert_eq!(decider(Tout, Modifier, Plan), Proposer);
        assert_eq!(decider(Petites, Modifier, Plan), Proposer);
        assert_eq!(decider(Petites, Lire, Plan), Agir);
    }

    #[test]
    fn etat_du_flux_oui_plus_tard_non() {
        let mut f = Flux::default();
        let carte = |id: u64, action: bool| Carte { id, titre: format!("c{id}"), action: action.then(|| ActionBot { outil: "fichiers_lire".into(), args: json!({"chemin": "a.txt"}) }), ..Default::default() };
        f.ajouter(carte(1, true));
        f.ajouter(carte(2, true));
        f.ajouter(carte(3, false));
        let t0 = 1_000_000;
        assert_eq!(f.nouveaux(t0), 3);
        // Oui : exécute l'action si elle existe
        let i1 = f.cartes.iter().position(|c| c.id == 1).unwrap();
        assert!(f.cartes[i1].repondre(Reponse::Oui, t0));
        assert_eq!(f.cartes[i1].etat, EtatCarte::Accepte);
        let i3 = f.cartes.iter().position(|c| c.id == 3).unwrap();
        assert!(!f.cartes[i3].repondre(Reponse::Oui, t0), "pas d'action : rien à exécuter");
        // Plus tard : disparaît du compteur, revient une heure après
        let i2 = f.cartes.iter().position(|c| c.id == 2).unwrap();
        assert!(!f.cartes[i2].repondre(Reponse::PlusTard, t0));
        assert_eq!(f.nouveaux(t0), 0);
        assert_eq!(f.nouveaux(t0 + PLUS_TARD_MS - 1), 0);
        assert_eq!(f.nouveaux(t0 + PLUS_TARD_MS), 1);
        // Non
        assert!(!f.cartes[i2].repondre(Reponse::Non, t0 + PLUS_TARD_MS));
        assert_eq!(f.cartes[i2].etat, EtatCarte::Refuse);
        assert_eq!(f.nouveaux(t0 + 10 * PLUS_TARD_MS), 0);
        // sérialisation du flux
        let r: Flux = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(r.cartes.len(), 3);
    }

    #[test]
    fn limite_du_mode_local() {
        let h = 3_600_000;
        assert!(flux_autorise(false, 1000, 1001), "avec une clé API : pas de limite");
        assert!(flux_autorise(true, 0, 5 * h));
        assert!(!flux_autorise(true, 5 * h, 5 * h + h - 1));
        assert!(flux_autorise(true, 5 * h, 6 * h));
    }

    #[test]
    fn preferences_resumees_dans_le_prompt() {
        let p = vec![
            Preference { titre: "Ranger Téléchargements".into(), reponse: "oui".into(), quand_ms: 1 },
            Preference { titre: "Supprimer les .tmp".into(), reponse: "non".into(), quand_ms: 2 },
        ];
        let r = resumer_prefs(&p);
        assert!(r.contains("ACCEPTÉ 1") && r.contains("Ranger Téléchargements"));
        assert!(r.contains("REFUSÉ 1") && r.contains("Supprimer les .tmp"));
        assert_eq!(resumer_prefs(&[]), "");
        let prompt = bot_test().prompt(&r);
        assert!(prompt.contains("Ce que tu as appris") && prompt.contains("Supprimer les .tmp"));
        assert!(prompt.contains("Décide pour les petites choses"));
    }

    #[test]
    fn connaissances_limitees() {
        let mut b = bot_test();
        b.connaissances = (0..5).map(|i| Connaissance { nom: format!("f{i}.txt"), contenu: "x".repeat(LIMITE_FICHIER + 500), tronque: true }).collect();
        let c = b.contexte_connaissances();
        assert!(c.chars().count() < LIMITE_TOTAL + 2000, "taille totale bornée : {}", c.chars().count());
        assert!(c.contains("tronqué"));
        assert!(c.contains("f0.txt"));
    }

    #[test]
    fn mentions_de_bots() {
        let bots = bots_fournis();
        let m = mentions("@Chercheur trouve la version de Rust", &bots);
        assert_eq!(m.len(), 1);
        assert_eq!(bots[m[0].0].id, "chercheur");
        assert_eq!(m[0].1, "trouve la version de Rust");
        let m2 = mentions("@Chercheur cherche X puis @Fichiers range Y", &bots);
        assert_eq!(m2.len(), 2);
        assert_eq!(m2[1].1, "range Y");
        assert!(mentions("écris à jean@exemple.fr", &bots).is_empty());
        assert!(mentions("@Inconnu fais ça", &bots).is_empty());
        assert_eq!(mentions("@systeme état du pc", &bots).len(), 1, "sans accent ni majuscule");
    }

    #[test]
    fn bots_fournis_complets() {
        let v = bots_fournis();
        assert_eq!(v.len(), 6);
        let noms: Vec<&str> = v.iter().map(|b| b.nom.as_str()).collect();
        assert_eq!(noms, ["Chercheur", "Fichiers", "Système", "Code", "Mémoire", "Planificateur"]);
        assert!(v.iter().all(|b| b.amorces.len() == 4 && !b.outils.is_empty() && b.fourni));
    }

    #[test]
    fn bot_depuis_la_reponse_du_modele() {
        let connus: Vec<String> = ["web_recherche", "web_lire"].iter().map(|s| s.to_string()).collect();
        let t = "Voici :\n```json\n{\"nom\":\"Veilleur\",\"emoji\":\"🔔\",\"description\":\"d\",\"instructions\":\"i\",\"outils\":[\"web_recherche\",\"inconnu\"],\"autonomie\":\"petites choses\",\"amorces\":[\"a\",\"b\",\"c\",\"d\",\"e\"],\"couleur\":\"#ff8800\"}\n```";
        let b = Bot::depuis_reponse_modele(t, &connus).unwrap();
        assert_eq!(b.nom, "Veilleur");
        assert_eq!(b.outils, vec!["web_recherche"]);
        assert_eq!(b.autonomie, Autonomie::Petites);
        assert_eq!(b.amorces.len(), 4);
        assert_eq!(b.couleur, [255, 136, 0]);
        assert!(Bot::depuis_reponse_modele("rien", &connus).is_err());
    }

    #[test]
    fn avis_et_verdict_du_conseil() {
        let (a, v) = analyser_avis(r#"{"avis":"Trop risqué.","vote":"contre"}"#);
        assert_eq!((a.as_str(), v), ("Trop risqué.", Vote::Contre));
        assert_eq!(analyser_avis("Je pense que oui.\nVote : pour").1, Vote::Pour);
        assert_eq!(analyser_avis("Hmm.").1, Vote::Abstention);
        assert_eq!(verdict(&[Some(Vote::Pour), Some(Vote::Pour), Some(Vote::Contre)]).1, Some(Vote::Pour));
        assert_eq!(verdict(&[Some(Vote::Contre), Some(Vote::Contre), None]).1, Some(Vote::Contre));
        assert_eq!(verdict(&[Some(Vote::Pour), Some(Vote::Contre), None]).1, Some(Vote::Abstention));
        assert_eq!(verdict(&[None, None, None]).1, None);
    }

    #[test]
    fn annulation_de_fichier() {
        let d = std::env::temp_dir().join(format!("studio-test-annul-{}", maintenant_ms()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.txt");
        std::fs::write(&f, "nouveau").unwrap();
        let a = Annulation::RestaurerFichier { chemin: f.display().to_string(), ancien: Some("ancien".into()) };
        annuler(&a).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "ancien");
        let b = Annulation::RestaurerFichier { chemin: f.display().to_string(), ancien: None };
        annuler(&b).unwrap();
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
