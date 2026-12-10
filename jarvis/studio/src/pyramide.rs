//! Sous-agents en pyramide : l'outil `deleguer` confie des tâches à des sous-agents, qui peuvent eux-mêmes en lancer d'autres.
//!
//! Chaque sous-agent tourne dans la MÊME boucle d'agent (`routeur::executer`), avec un contexte neuf (la tâche et le contexte donnés),
//! le prompt et les outils de son agent, et l'outil `deleguer` tant que la profondeur le permet. Son rapport revient au parent comme
//! résultat de l'outil. Garde-fous : profondeur, total, parallélisme, étapes, 429 (attente croissante), jeton d'arrêt UNIQUE partagé
//! par toute la pyramide, plantage d'un sous-agent = erreur renvoyée au parent. Le mode d'autorisation du parent est hérité tel quel.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Color32, FontId, RichText, Sense, Stroke, text::LayoutJob, text::TextFormat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::activite::Emetteur;
use crate::autorisations::{ModePermission, Niveau};
use crate::fournisseurs::Fournisseur;
use crate::outils::{Outil, Registre};
use crate::pont_jarvis::Pont;
use crate::reflexion::Niveau as Reflexion;
use crate::routeur::{Evt, Travail};
use crate::themes::Theme;

// ---------------------------------------------------------------- données affichées

/// Un sous-agent dans l'arbre affiché (Activité et bloc « 🧩 N sous-agents » du message).
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct NoeudPyr {
    pub id: u64,
    /// 0 = l'agent principal.
    pub parent: u64,
    pub niveau: usize,
    pub agent: String,
    pub tache: String,
    /// « en cours », « fini » ou « erreur ».
    pub etat: String,
    pub duree_ms: u64,
    pub tokens: u64,
    pub etapes: Vec<String>,
    pub rapport: String,
}

pub enum EvNoeud {
    Debut(NoeudPyr),
    Etape { id: u64, texte: String },
    Fin { id: u64, ok: bool, rapport: String, duree_ms: u64, tokens: u64 },
}

/// Applique un événement à la liste des nœuds d'un message.
pub fn appliquer(noeuds: &mut Vec<NoeudPyr>, ev: EvNoeud) {
    match ev {
        EvNoeud::Debut(n) => noeuds.push(n),
        EvNoeud::Etape { id, texte } => {
            if let Some(n) = noeuds.iter_mut().find(|n| n.id == id) {
                if n.etapes.len() < 40 {
                    n.etapes.push(texte);
                }
            }
        }
        EvNoeud::Fin { id, ok, rapport, duree_ms, tokens } => {
            if let Some(n) = noeuds.iter_mut().find(|n| n.id == id) {
                n.etat = if ok { "fini" } else { "erreur" }.into();
                n.rapport = rapport;
                n.duree_ms = duree_ms;
                n.tokens = tokens;
            }
        }
    }
}

// ---------------------------------------------------------------- moteur

/// Ce qu'une fabrique renvoie pour lancer un sous-agent : ses fournisseurs, son prompt, ses outils.
pub struct Profil {
    pub fournisseurs: Vec<Box<dyn Fournisseur>>,
    pub mode: String,
    pub systeme: String,
    pub registre: Registre,
}

/// (nom de l'agent, émetteur d'activité, jeton d'arrêt, permission) → profil ; None = agent inconnu.
pub type Fabrique = Box<dyn Fn(&str, Emetteur, Arc<AtomicBool>, ModePermission) -> Option<Profil> + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Limites {
    pub actif: bool,
    pub profondeur_max: usize,
    pub total_max: usize,
    pub parallele: usize,
    pub etapes_max: usize,
    /// « auto » (consigne forte), « rarement », « jamais ».
    pub delegation: String,
    /// Premier délai après un 429 (il double à chaque essai).
    pub attente_ms: u64,
}

impl Limites {
    pub fn depuis(r: &crate::stockage::Reglages, api: bool) -> Limites {
        Limites {
            actif: r.sous_agents,
            profondeur_max: r.sa_profondeur.clamp(1, 5),
            total_max: r.sa_total.clamp(1, 100),
            parallele: if api { r.sa_parallele_api } else { r.sa_parallele_local }.clamp(1, 8),
            etapes_max: r.sa_etapes.clamp(1, 50),
            delegation: r.delegation.clone(),
            attente_ms: 2000,
        }
    }
}

/// Partagé par toute la pyramide d'UNE demande.
pub struct Pyr {
    pub lim: Limites,
    pub provenance: String,
    pub fabrique: Fabrique,
    total: AtomicUsize,
    ids: AtomicU64,
}

impl Pyr {
    pub fn nouveau(lim: Limites, provenance: String, fabrique: Fabrique) -> Arc<Pyr> {
        Arc::new(Pyr { lim, provenance, fabrique, total: AtomicUsize::new(0), ids: AtomicU64::new(0) })
    }
    fn reserver(&self) -> bool {
        self.total.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < self.lim.total_max).then_some(n + 1)).is_ok()
    }
}

/// La place d'un agent dans la pyramide (le principal est au niveau 0).
pub struct CtxNoeud {
    pub pyr: Arc<Pyr>,
    pub niveau: usize,
    id: u64,
    chemin: String,
    tx: Mutex<Sender<Evt>>,
    gui: egui::Context,
    conv: u64,
    msg: u64,
    permission: ModePermission,
    refus_auto: bool,
    pont: Pont,
    stop: Arc<AtomicBool>,
}

impl CtxNoeud {
    #[allow(clippy::too_many_arguments)]
    pub fn racine(pyr: Arc<Pyr>, nom: &str, tx: Sender<Evt>, gui: egui::Context, conv: u64, msg: u64, permission: ModePermission, refus_auto: bool, pont: Pont, stop: Arc<AtomicBool>) -> Arc<CtxNoeud> {
        Arc::new(CtxNoeud { pyr, niveau: 0, id: 0, chemin: nom.to_string(), tx: Mutex::new(tx), gui, conv, msg, permission, refus_auto, pont, stop })
    }
    fn envoyer(&self, e: Evt) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(e);
        }
        self.gui.request_repaint();
    }
    fn noeud(&self, ev: EvNoeud) {
        self.envoyer(Evt::Noeud { conv: self.conv, msg: self.msg, ev });
    }
}

const CONSIGNE_DELEGUER: &str = "\n\nSOUS-AGENTS : tu peux confier des tâches à des sous-agents avec l'outil deleguer (plusieurs tâches indépendantes à la fois : elles tournent en parallèle). \
Chaque sous-agent part d'un contexte NEUF : donne-lui dans « tache » et « contexte » tout ce dont il a besoin. Il te rend un rapport court. \
Ne délègue que si c'est utile (tâches séparables, longues ou spécialisées) ; sinon fais-le toi-même. Synthétise ensuite les rapports pour l'utilisateur.";

/// Mode « Auto » : consigne forte, pour que l'agent délègue souvent et garde son contexte petit.
const CONSIGNE_DELEGUER_FORTE: &str = "\n\nDÉLÉGATION (sous-agents, outil deleguer) : DÉLÈGUE SYSTÉMATIQUEMENT. \
Délègue dès qu'une tâche a plusieurs parties indépendantes, dès qu'elle demande de lire ou d'explorer beaucoup de fichiers ou de pages, et pour CHAQUE étape d'un plan de 3 étapes ou plus. \
Garde pour toi seulement les décisions et l'assemblage final. \
Envoie les tâches indépendantes EN PARALLÈLE : plusieurs tâches dans UN SEUL appel deleguer. \
Chaque sous-agent part d'un contexte NEUF : mets dans « tache » et « contexte » tout ce dont il a besoin. \
Demande-lui un rapport COURT (quelques lignes : faits, chemins, résultat), pour que ton contexte reste petit. Synthétise ensuite pour l'utilisateur.";


/// Ajoute l'outil `deleguer` (et sa consigne) si la pyramide le permet à ce niveau.
pub fn equiper(t: &mut Travail) {
    let Some(c) = t.pyr.clone() else { return };
    if !t.agent() || !c.pyr.lim.actif || c.niveau >= c.pyr.lim.profondeur_max {
        return;
    }
    let consigne = match c.pyr.lim.delegation.as_str() {
        "jamais" => return,
        "rarement" => CONSIGNE_DELEGUER,
        _ => CONSIGNE_DELEGUER_FORTE,
    };
    t.registre.ajouter(Box::new(OutilDeleguer { ctx: c }));
    t.systeme.push_str(consigne);
}

struct OutilDeleguer {
    ctx: Arc<CtxNoeud>,
}

impl Outil for OutilDeleguer {
    fn nom(&self) -> &str {
        "deleguer"
    }
    fn description(&self) -> &str {
        "confie des tâches à des sous-agents (en parallèle) et renvoie leurs rapports. « agent » : un agent spécialisé (Chercheur, Fichiers, Système, Code, Mémoire, Planificateur) ou « Général » (une copie de toi)."
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"taches": {"type": "array", "description": "les tâches à confier", "items": {"type": "object", "properties": {
            "agent": {"type": "string", "description": "nom de l'agent, ou « Général »"},
            "tache": {"type": "string", "description": "ce que le sous-agent doit faire"},
            "contexte": {"type": "string", "description": "informations utiles (il ne voit pas la conversation)"}}, "required": ["tache"]}}}, "required": ["taches"]})
    }
    fn niveau(&self) -> Niveau {
        // la délégation elle-même ne modifie rien : chaque sous-agent reste soumis au mode hérité
        Niveau::Lire
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let c = &self.ctx;
        if c.niveau >= c.pyr.lim.profondeur_max || !c.pyr.lim.actif {
            return Err("délégation indisponible à ce niveau".into());
        }
        let mut taches: Vec<(String, String, String)> = args["taches"]
            .as_array()
            .map(|a| a.iter().map(|t| (texte(t, "agent"), texte(t, "tache"), texte(t, "contexte"))).collect())
            .unwrap_or_default();
        if taches.is_empty() && args["tache"].is_string() {
            taches.push((texte(args, "agent"), texte(args, "tache"), texte(args, "contexte")));
        }
        taches.retain(|t| !t.1.trim().is_empty());
        if taches.is_empty() {
            return Err("aucune tâche : donne « taches » : [{\"agent\":…, \"tache\":…, \"contexte\":…}]".into());
        }
        let mut sorties: Vec<Option<Result<String, String>>> = vec![None; taches.len()];
        // les tâches qui rentrent dans la limite de la demande ; les autres sont refusées tout de suite
        let mut a_lancer: Vec<usize> = Vec::new();
        for i in 0..taches.len() {
            if c.pyr.reserver() {
                a_lancer.push(i);
            } else {
                sorties[i] = Some(Err(format!("limite de {} sous-agents par demande atteinte", c.pyr.lim.total_max)));
            }
        }
        for lot in a_lancer.chunks(c.pyr.lim.parallele.max(1)) {
            let resultats: Vec<(usize, Result<String, String>)> = std::thread::scope(|s| {
                let fils: Vec<_> = lot
                    .iter()
                    .map(|&i| {
                        let (agent, tache, contexte) = taches[i].clone();
                        let h = std::thread::Builder::new()
                            .name("sous-agent".into())
                            .spawn_scoped(s, move || {
                                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lancer_enfant(c, &agent, &tache, &contexte)));
                                r.unwrap_or_else(|_| Err("le sous-agent a planté".into()))
                            })
                            .ok();
                        (i, h)
                    })
                    .collect();
                fils.into_iter().map(|(i, h)| (i, h.map(|h| h.join().unwrap_or_else(|_| Err("le sous-agent a planté".into()))).unwrap_or_else(|| Err("impossible de lancer le sous-agent".into())))).collect()
            });
            for (i, r) in resultats {
                sorties[i] = Some(r);
            }
        }
        let mut out = String::new();
        for (i, (agent, tache, _)) in taches.iter().enumerate() {
            let nom = if agent.trim().is_empty() { "Général" } else { agent.trim() };
            let t: String = tache.chars().take(80).collect();
            match sorties[i].take() {
                Some(Ok(r)) => out.push_str(&format!("## Sous-agent {} ({nom}) — {t}\n{r}\n\n", i + 1)),
                Some(Err(e)) => out.push_str(&format!("## Sous-agent {} ({nom}) — {t}\nERREUR : {e}\n\n", i + 1)),
                None => {}
            }
        }
        Ok(out.trim_end().to_string())
    }
}

fn texte(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn une_ligne(t: &str, n: usize) -> String {
    let l: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if l.chars().count() > n { format!("{}…", l.chars().take(n.saturating_sub(1)).collect::<String>()) } else { l }
}

/// Lance UN sous-agent et attend son rapport (bloquant). Envoie toujours l'événement de fin.
fn lancer_enfant(c: &Arc<CtxNoeud>, agent: &str, tache: &str, contexte: &str) -> Result<String, String> {
    let debut = Instant::now();
    let id = c.pyr.ids.fetch_add(1, Ordering::SeqCst) + 1;
    let nom = if agent.trim().is_empty() { "Général".to_string() } else { agent.trim().to_string() };
    let niveau = c.niveau + 1;
    let chemin = format!("{} › {nom}", c.chemin);
    c.noeud(EvNoeud::Debut(NoeudPyr { id, parent: c.id, niveau, agent: nom.clone(), tache: tache.to_string(), etat: "en cours".into(), ..Default::default() }));
    let resultat = executer_enfant(c, id, niveau, &chemin, &nom, tache, contexte);
    let duree_ms = debut.elapsed().as_millis() as u64;
    let tokens = ((tache.chars().count() + contexte.chars().count() + resultat.as_ref().map(|r| r.chars().count()).unwrap_or(0)) / 4) as u64;
    let (ok, rapport) = match &resultat {
        Ok(r) => (true, r.clone()),
        Err(e) => (false, e.clone()),
    };
    c.noeud(EvNoeud::Fin { id, ok, rapport: rapport.chars().take(6000).collect(), duree_ms, tokens });
    resultat.map(|r| r.chars().take(6000).collect())
}

fn executer_enfant(c: &Arc<CtxNoeud>, id: u64, niveau: usize, chemin: &str, nom: &str, tache: &str, contexte: &str) -> Result<String, String> {
    if c.stop.load(Ordering::Relaxed) {
        return Err("interrompu".into());
    }
    let (tx2, rx2) = channel::<Evt>();
    let em = Emetteur::new(tx2.clone(), c.gui.clone(), c.conv, c.msg);
    let Some(profil) = (c.pyr.fabrique)(nom, em.clone(), c.stop.clone(), c.permission) else {
        return Err(format!("agent inconnu : « {nom} » (utilise un agent existant ou « Général »)"));
    };
    let systeme = format!(
        "{}\n\nTu es un SOUS-AGENT (niveau {niveau}, {chemin}). Ton agent parent t'a confié UNE tâche ; tu ne vois pas sa conversation. \
Fais la tâche avec tes outils, puis termine par un RAPPORT court (10 lignes au plus) : résultat, faits vérifiés, limites. Si une action est refusée, n'insiste pas.",
        profil.systeme
    );
    let systeme = format!("{systeme}{}", crate::contexte::pour_sous_agent());
    let message = if contexte.trim().is_empty() { format!("Tâche : {tache}\n\n(Rends un rapport COURT : quelques lignes.)") } else { format!("Tâche : {tache}\n\nContexte : {contexte}\n\n(Rends un rapport COURT : quelques lignes.)") };
    let enfant = Arc::new(CtxNoeud {
        pyr: c.pyr.clone(),
        niveau,
        id,
        chemin: chemin.to_string(),
        tx: Mutex::new(c.tx.lock().map(|t| t.clone()).map_err(|_| "canal fermé".to_string())?),
        gui: c.gui.clone(),
        conv: c.conv,
        msg: c.msg,
        permission: c.permission,
        refus_auto: c.refus_auto,
        pont: c.pont.clone(),
        stop: c.stop.clone(),
    });
    let mut t = Travail {
        conv: c.conv,
        msg: c.msg,
        messages: vec![("user".into(), message)],
        systeme,
        mode: profil.mode,
        mode_app: "agent".into(),
        permission: c.permission,
        reflexion: Reflexion::Bas,
        rapide: false,
        provenance: c.pyr.provenance.clone(),
        boite: Default::default(),
        compacter: false,
        fournisseurs: profil.fournisseurs,
        registre: profil.registre,
        em,
        max_etapes: c.pyr.lim.etapes_max,
        refus_auto: c.refus_auto,
        pont: c.pont.clone(),
        tx: tx2,
        ctx: c.gui.clone(),
        stop: c.stop.clone(),
        tampon_resume: Mutex::new(String::new()),
        pyr: Some(enfant),
    };
    equiper(&mut t);
    // relais : rapport (texte), étapes, demandes d'accord remontées à la fenêtre habituelle avec la place du sous-agent
    let racine_tx = c.tx.lock().map(|t| t.clone()).map_err(|_| "canal fermé".to_string())?;
    let (gui, conv, msg) = (c.gui.clone(), c.conv, c.msg);
    let place = format!("sous-agent {nom} · niveau {niveau} · {chemin}");
    let relais = std::thread::spawn(move || {
        let (mut rapport, mut secours) = (String::new(), false);
        while let Ok(e) = rx2.recv() {
            match e {
                Evt::Morceau { texte, .. } => rapport.push_str(&texte),
                Evt::Choix { secours: s, .. } => secours |= s,
                Evt::ActiviteDebut { evt, .. } => {
                    let (i, titre, _) = evt.resume();
                    let _ = racine_tx.send(Evt::Noeud { conv, msg, ev: EvNoeud::Etape { id, texte: une_ligne(&format!("{i} {titre}"), 140) } });
                    gui.request_repaint();
                }
                Evt::Accord { outil, niveau, detail, reponse } => {
                    let _ = racine_tx.send(Evt::Accord { outil, niveau, detail: format!("[{place}] {detail}"), reponse });
                    gui.request_repaint();
                }
                _ => {}
            }
        }
        (rapport, secours)
    });
    let sortie = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::routeur::executer(&t)));
    drop(t);
    let (rapport, secours) = relais.join().unwrap_or_default();
    match sortie {
        Err(_) => Err("le sous-agent a planté (panique interne)".into()),
        Ok(true) => Err("interrompu".into()),
        Ok(false) if secours => Err("aucune IA disponible pour ce sous-agent".into()),
        Ok(false) if rapport.trim().is_empty() => Err("aucun rapport rendu".into()),
        Ok(false) => Ok(rapport.trim().to_string()),
    }
}

// ---------------------------------------------------------------- affichage

fn duree_txt(ms: u64) -> String {
    if ms < 60_000 { format!("{:.1} s", ms as f64 / 1000.0).replace('.', ",") } else { format!("{} min {:02} s", ms / 60_000, (ms / 1000) % 60) }
}

/// Texte qui passe à la ligne, mot trop long coupé (jamais de débordement).
fn texte_long(ui: &mut egui::Ui, t: &str, taille: f32, couleur: Color32, lignes: usize) {
    let mut job = LayoutJob::default();
    job.append(t, 0.0, TextFormat { font_id: FontId::proportional(taille), color: couleur, ..Default::default() });
    job.wrap.max_rows = lignes;
    job.wrap.break_anywhere = true;
    ui.add(egui::Label::new(job).wrap());
}

/// L'arbre : agent principal → sous-agents → sous-sous-agents, en retrait. Un clic sur une ligne déplie ses étapes et son rapport.
/// Mise en page indépendante du survol : seule la couleur de fond change.
pub fn arbre(ui: &mut egui::Ui, noeuds: &[NoeudPyr], th: &Theme, salt: u64) {
    ligne_racine(ui, noeuds, th);
    enfants(ui, noeuds, 0, th, salt);
}

fn ligne_racine(ui: &mut egui::Ui, noeuds: &[NoeudPyr], th: &Theme) {
    let en_cours = noeuds.iter().filter(|n| n.etat == "en cours").count();
    let etat = if en_cours > 0 { format!("{en_cours} en cours") } else { "terminé".to_string() };
    ui.add(egui::Label::new(RichText::new(format!("✨ Principal · {etat}")).size(13.0).strong().color(th.texte)).wrap());
}

fn enfants(ui: &mut egui::Ui, noeuds: &[NoeudPyr], parent: u64, th: &Theme, salt: u64) {
    for n in noeuds.iter().filter(|n| n.parent == parent) {
        egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 0, top: 0, bottom: 0 }).show(ui, |ui| {
            ligne_noeud(ui, n, th, salt);
            enfants(ui, noeuds, n.id, th, salt);
        });
    }
}

fn ligne_noeud(ui: &mut egui::Ui, n: &NoeudPyr, th: &Theme, salt: u64) {
    let cle = egui::Id::new(("pyr_ouvert", salt, n.id));
    let mut ouvert = ui.data(|d| d.get_temp::<bool>(cle)).unwrap_or(false);
    let (coul, etat) = match n.etat.as_str() {
        "en cours" => (th.avert, "⏳ en cours"),
        "fini" => (th.succes, "✅ fini"),
        _ => (th.danger, "❌ erreur"),
    };
    let largeur = ui.available_width();
    let mut job = LayoutJob::default();
    job.wrap.max_width = (largeur - 12.0).max(40.0);
    job.append(if ouvert { "▾ " } else { "▸ " }, 0.0, TextFormat { font_id: FontId::proportional(13.0), color: th.faible, ..Default::default() });
    job.append(&n.agent, 0.0, TextFormat { font_id: FontId::proportional(13.5), color: th.texte, ..Default::default() });
    job.append(&format!("  {etat}"), 0.0, TextFormat { font_id: FontId::proportional(12.0), color: coul, ..Default::default() });
    job.append(&format!("  {}  ·  ~{} tok", duree_txt(n.duree_ms), n.tokens), 0.0, TextFormat { font_id: FontId::proportional(12.0), color: th.faible, ..Default::default() });
    let mut job2 = LayoutJob::default();
    job2.wrap.max_width = job.wrap.max_width;
    job2.wrap.max_rows = 1;
    job2.wrap.break_anywhere = true;
    job2.append(&n.tache.split_whitespace().collect::<Vec<_>>().join(" "), 0.0, TextFormat { font_id: FontId::proportional(12.5), color: th.faible, ..Default::default() });
    let galley = ui.painter().layout_job(job);
    let galley2 = ui.painter().layout_job(job2);
    let (rect, rep) = ui.allocate_exact_size(egui::vec2(largeur, galley.size().y + galley2.size().y + 8.0), Sense::click());
    let fond = if rep.hovered() { th.carte } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(rect, egui::CornerRadius::same(4), fond);
    let h1 = galley.size().y;
    ui.painter().galley(rect.min + egui::vec2(6.0, 4.0), galley, th.texte);
    ui.painter().galley(rect.min + egui::vec2(6.0, 4.0 + h1), galley2, th.faible);
    let rep = rep.on_hover_text(n.tache.clone());
    if rep.clicked() {
        ouvert = !ouvert;
        ui.data_mut(|d| d.insert_temp(cle, ouvert));
    }
    if ouvert {
        egui::Frame::new().stroke(Stroke::new(1.0, th.bordure)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for e in &n.etapes {
                texte_long(ui, &format!("· {e}"), 12.0, th.faible, 2);
            }
            if !n.rapport.is_empty() {
                texte_long(ui, if n.etat == "erreur" { "Erreur" } else { "Rapport" }, 12.0, coul, 1);
                texte_long(ui, &n.rapport, 12.5, th.texte, 40);
            } else if n.etapes.is_empty() {
                texte_long(ui, "Rien à montrer pour l'instant.", 12.0, th.faible, 1);
            }
        });
    }
}

/// Le bloc repliable du message : « 🧩 N sous-agents ».
pub fn bloc_message(ui: &mut egui::Ui, noeuds: &[NoeudPyr], th: &Theme, msg: u64) {
    if noeuds.is_empty() {
        return;
    }
    let titre = format!("🧩 {} sous-agent{}", noeuds.len(), if noeuds.len() > 1 { "s" } else { "" });
    egui::CollapsingHeader::new(RichText::new(titre).size(13.0).color(th.faible)).id_salt(("pyr_bloc", msg)).show(ui, |ui| {
        arbre(ui, noeuds, th, msg);
    });
    ui.add_space(4.0);
}

/// Une fausse pyramide à 3 niveaux (`--demo-pyramide` et tests d'interface).
pub fn demo() -> Vec<NoeudPyr> {
    let n = |id, parent, niveau, agent: &str, tache: &str, etat: &str, duree_ms, tokens, etapes: &[&str], rapport: &str| NoeudPyr {
        id,
        parent,
        niveau,
        agent: agent.into(),
        tache: tache.into(),
        etat: etat.into(),
        duree_ms,
        tokens,
        etapes: etapes.iter().map(|s| s.to_string()).collect(),
        rapport: rapport.into(),
    };
    vec![
        n(1, 0, 1, "Chercheur", "Comparer trois moteurs de recherche locaux et résumer leurs licences, leur vitesse et leur facilité d'installation", "fini", 8400, 910, &["🔎 Recherche : moteurs de recherche locaux open source", "🌐 Page : github.com"], "Trois moteurs retenus. Licences toutes libres ; le plus rapide est le deuxième ; installation simple pour le premier."),
        n(2, 1, 2, "Fichiers", "Lire les notes du dossier Documents\\Projets et en extraire les besoins", "fini", 2100, 240, &["🛠️ Outil fichier_lire {\"chemin\":\"Documents/Projets/notes.txt\"}"], "Besoins : recherche hors ligne, index léger, interface en français."),
        n(3, 1, 2, "Général", "Vérifier la compatibilité de chaque moteur avec Windows 11", "en cours", 5300, 380, &["🔎 Recherche : compatibilité Windows 11"], ""),
        n(5, 3, 3, "Code", "Lister les dépendances de chaque moteur et leurs versions", "en cours", 1800, 120, &["🛠️ Outil web_lire"], ""),
        n(4, 0, 1, "Planificateur", "Proposer un calendrier d'installation sur deux semaines", "erreur", 1200, 60, &[], "Limite de débit : le fournisseur a refusé la requête après plusieurs essais."),
    ]
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fournisseurs::{Appel, ErreurIa, Flux, Msg, OutilDecl, Requete, TourNatif};
    use std::collections::{HashMap, VecDeque};
    use std::time::Duration;

    #[derive(Clone)]
    enum Pas {
        Appel(&'static str, Value),
        Texte(&'static str),
        Erreur(&'static str, u16),
        Panique,
        Attente(u64),
        /// Réponse coupée par la limite de sortie (finish_reason length).
        TexteLong(&'static str),
    }

    #[derive(Default)]
    struct Journal {
        /// « agent:outil1,outil2 » à chaque tour.
        decl: Mutex<Vec<String>>,
        /// Résultats d'outils vus par chaque agent.
        resultats: Mutex<Vec<(String, String)>>,
        actifs: AtomicUsize,
        max_actifs: AtomicUsize,
        appels: AtomicUsize,
        ecritures: AtomicUsize,
        /// Les consignes « utilisateur » reçues en fin d'historique (relances).
        users: Mutex<Vec<String>>,
        /// (agent, consigne système) à chaque tour.
        systemes: Mutex<Vec<(String, String)>>,
    }

    struct Faux {
        agent: String,
        pas: Mutex<VecDeque<Pas>>,
        j: Arc<Journal>,
    }

    impl Fournisseur for Faux {
        fn id(&self) -> &str {
            "faux"
        }
        fn nom(&self) -> &str {
            "Faux"
        }
        fn local(&self) -> bool {
            false
        }
        fn configure(&self) -> bool {
            true
        }
        fn a_une_cle(&self) -> bool {
            true
        }
        fn modele_defaut(&self) -> String {
            "faux-1".into()
        }
        fn joignable(&self) -> bool {
            true
        }
        fn modeles(&self) -> Result<Vec<String>, String> {
            Ok(vec!["faux-1".into()])
        }
        fn modeles_riches(&self) -> Result<Vec<crate::navmodeles::InfoModele>, String> {
            Err("non".into())
        }
        fn discuter(&self, _r: &Requete, _s: &AtomicBool, _o: &mut dyn FnMut(Flux)) -> Result<(), ErreurIa> {
            Err(ErreurIa { message: "texte non géré".into(), code: 0 })
        }
        fn gere_outils(&self) -> bool {
            true
        }
        fn discuter_natif(&self, r: &Requete, outils: &[OutilDecl], hist: &[Msg], stop: &AtomicBool, sortie: &mut dyn FnMut(Flux)) -> Result<TourNatif, ErreurIa> {
            self.j.appels.fetch_add(1, Ordering::SeqCst);
            self.j.systemes.lock().unwrap().push((self.agent.clone(), r.systeme.clone()));
            if let Some(Msg::Utilisateur(u)) = hist.last() {
                self.j.users.lock().unwrap().push(u.clone());
            }
            self.j.decl.lock().unwrap().push(format!("{}:{}", self.agent, outils.iter().map(|o| o.nom.as_str()).collect::<Vec<_>>().join(",")));
            if let Some(Msg::Resultat { contenu, .. }) = hist.last() {
                self.j.resultats.lock().unwrap().push((self.agent.clone(), contenu.clone()));
            }
            let pas = self.pas.lock().unwrap().pop_front().unwrap_or(Pas::Texte("fini"));
            match pas {
                Pas::Texte(t) => {
                    sortie(Flux::Texte(t));
                    Ok(TourNatif { texte: t.into(), appels: vec![], brut: None, fin_longueur: false })
                }
                Pas::Appel(nom, args) => Ok(TourNatif { texte: String::new(), appels: vec![Appel { id: "a1".into(), nom: nom.into(), args }], brut: None, fin_longueur: false }),
                Pas::TexteLong(t) => {
                    sortie(Flux::Texte(t));
                    Ok(TourNatif { texte: t.into(), appels: vec![], brut: None, fin_longueur: true })
                }
                Pas::Erreur(m, code) => Err(ErreurIa { message: m.into(), code }),
                Pas::Panique => panic!("panne volontaire du faux fournisseur"),
                Pas::Attente(ms) => {
                    let n = self.j.actifs.fetch_add(1, Ordering::SeqCst) + 1;
                    self.j.max_actifs.fetch_max(n, Ordering::SeqCst);
                    let fin = Instant::now() + Duration::from_millis(ms);
                    while Instant::now() < fin && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    self.j.actifs.fetch_sub(1, Ordering::SeqCst);
                    sortie(Flux::Texte("rapport après attente"));
                    Ok(TourNatif { texte: "rapport après attente".into(), appels: vec![], brut: None, fin_longueur: false })
                }
            }
        }
    }

    /// Un outil qui modifie quelque chose (pour vérifier le mode Plan).
    struct Ecrire(Arc<Journal>);
    impl Outil for Ecrire {
        fn nom(&self) -> &str {
            "ecrire"
        }
        fn description(&self) -> &str {
            "écrit"
        }
        fn schema(&self) -> Value {
            json!({"type": "object", "properties": {}})
        }
        fn niveau(&self) -> Niveau {
            Niveau::Modifier
        }
        fn executer(&self, _a: &Value) -> Result<String, String> {
            self.0.ecritures.fetch_add(1, Ordering::SeqCst);
            Ok("écrit".into())
        }
    }

    struct Banc {
        j: Arc<Journal>,
        nodes: Vec<NoeudPyr>,
        texte: String,
        permissions: Arc<Mutex<Vec<ModePermission>>>,
        duree: Duration,
        arrets: Vec<String>,
        plan: Vec<crate::stockage::EtapePlan>,
    }

    fn deleguer(taches: Value) -> Pas {
        Pas::Appel("deleguer", json!({ "taches": taches }))
    }

    /// Fait tourner un agent principal (nommé « Principal ») avec les scripts donnés ; `stop_apres` : arrêt du principal après ce délai.
    fn lancer_banc(scripts: Vec<(&'static str, Vec<Pas>)>, lim: Limites, permission: ModePermission, stop_apres: Option<u64>) -> Banc {
        lancer_banc_ex(scripts, lim, permission, stop_apres, 10)
    }

    fn lancer_banc_ex(scripts: Vec<(&'static str, Vec<Pas>)>, lim: Limites, permission: ModePermission, stop_apres: Option<u64>, max_etapes: usize) -> Banc {
        let j = Arc::new(Journal::default());
        let scripts: Arc<HashMap<String, Vec<Pas>>> = Arc::new(scripts.into_iter().map(|(a, p)| (a.to_string(), p)).collect());
        let permissions = Arc::new(Mutex::new(Vec::new()));
        let (j2, s2, p2) = (j.clone(), scripts.clone(), permissions.clone());
        let fabrique: Fabrique = Box::new(move |agent, _em, _stop, perm| {
            p2.lock().unwrap().push(perm);
            let pas = s2.get(agent)?.clone();
            let mut registre = Registre::default();
            registre.ajouter(Box::new(Ecrire(j2.clone())));
            Some(Profil { fournisseurs: vec![Box::new(Faux { agent: agent.to_string(), pas: Mutex::new(pas.into()), j: j2.clone() })], mode: "auto".into(), systeme: format!("Tu es {agent}."), registre })
        });
        let pyr = Pyr::nouveau(lim, "api".into(), fabrique);
        let (tx, rx) = channel();
        let gui = egui::Context::default();
        let stop = Arc::new(AtomicBool::new(false));
        let pont = Pont::demarrer(|| {});
        let racine = CtxNoeud::racine(pyr, "Principal", tx.clone(), gui.clone(), 1, 2, permission, true, pont.clone(), stop.clone());
        let em = Emetteur::new(tx.clone(), gui.clone(), 1, 2);
        let mut registre = Registre::default();
        registre.ajouter(Box::new(Ecrire(j.clone())));
        registre.ajouter(Box::new(crate::outils_pc::PlanMaj { em: em.clone() }));
        registre.ajouter(Box::new(crate::outils_pc::PlanCocher { em: em.clone() }));
        let debut = Instant::now();
        crate::routeur::lancer(Travail {
            conv: 1,
            msg: 2,
            messages: vec![("user".into(), "Fais le travail".into())],
            systeme: "Tu es Principal.".into(),
            mode: "auto".into(),
            mode_app: "agent".into(),
            permission,
            reflexion: Reflexion::Bas,
            rapide: false,
            provenance: "api".into(),
            boite: Default::default(),
            compacter: false,
            fournisseurs: vec![Box::new(Faux { agent: "Principal".into(), pas: Mutex::new(scripts.get("Principal").cloned().unwrap_or_default().into()), j: j.clone() })],
            registre,
            em,
            max_etapes,
            refus_auto: true,
            pont,
            tx,
            ctx: gui,
            stop: stop.clone(),
            tampon_resume: Mutex::new(String::new()),
            pyr: Some(racine),
        });
        if let Some(ms) = stop_apres {
            let s = stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                s.store(true, Ordering::SeqCst);
            });
        }
        let (mut nodes, mut texte) = (Vec::new(), String::new());
        let (mut arrets, mut plan) = (Vec::new(), Vec::new());
        loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("le travail ne s'est pas terminé") {
                Evt::Noeud { ev, .. } => appliquer(&mut nodes, ev),
                Evt::Morceau { texte: t, .. } => texte.push_str(&t),
                Evt::Arret { raison, .. } => arrets.push(raison),
                Evt::Plan { etapes, .. } => plan = etapes,
                Evt::Fin { .. } => break,
                _ => {}
            }
        }
        // les derniers événements éventuels
        while let Ok(e) = rx.try_recv() {
            match e {
                Evt::Noeud { ev, .. } => appliquer(&mut nodes, ev),
                Evt::Arret { raison, .. } => arrets.push(raison),
                Evt::Plan { etapes, .. } => plan = etapes,
                _ => {}
            }
            if false {}
        }
        Banc { j, nodes, texte, permissions, duree: debut.elapsed(), arrets, plan }
    }

    fn lim(prof: usize, total: usize, par: usize) -> Limites {
        Limites { actif: true, profondeur_max: prof, total_max: total, parallele: par, etapes_max: 6, delegation: "auto".into(), attente_ms: 10 }
    }

    #[test]
    fn pyramide_complete_et_rapports_remontent() {
        let b = lancer_banc(
            vec![
                ("Principal", vec![deleguer(json!([{"agent": "Chercheur", "tache": "Chercher", "contexte": "ctx"}])), Pas::Texte("Synthèse finale")]),
                ("Chercheur", vec![deleguer(json!([{"agent": "Fichiers", "tache": "Lire"}])), Pas::Texte("Rapport du chercheur")]),
                ("Fichiers", vec![Pas::Texte("Rapport des fichiers")]),
            ],
            lim(3, 12, 3),
            ModePermission::Demander,
            None,
        );
        assert!(b.texte.contains("Synthèse finale"), "{}", b.texte);
        assert_eq!(b.nodes.len(), 2);
        let (ch, fi) = (&b.nodes[0], &b.nodes[1]);
        assert_eq!((ch.agent.as_str(), ch.parent, ch.niveau, ch.etat.as_str()), ("Chercheur", 0, 1, "fini"));
        assert_eq!((fi.agent.as_str(), fi.parent, fi.niveau, fi.etat.as_str()), ("Fichiers", ch.id, 2, "fini"));
        let r = b.j.resultats.lock().unwrap();
        assert!(r.iter().any(|(a, c)| a == "Principal" && c.contains("Rapport du chercheur")), "{r:?}");
        assert!(r.iter().any(|(a, c)| a == "Chercheur" && c.contains("Rapport des fichiers")), "{r:?}");
    }

    #[test]
    fn limite_de_profondeur() {
        let b = lancer_banc(
            vec![
                ("Principal", vec![deleguer(json!([{"agent": "A", "tache": "t"}])), Pas::Texte("ok")]),
                ("A", vec![Pas::Texte("rapport A")]),
            ],
            lim(1, 12, 3),
            ModePermission::Demander,
            None,
        );
        let d = b.j.decl.lock().unwrap();
        assert!(d.iter().any(|x| x.starts_with("Principal:") && x.contains("deleguer")), "{d:?}");
        assert!(d.iter().any(|x| x.starts_with("A:") && !x.contains("deleguer")), "au niveau max l'outil n'est plus proposé : {d:?}");
        assert_eq!(b.nodes.len(), 1);
    }

    #[test]
    fn limite_du_nombre_de_sous_agents() {
        let taches = json!([{"agent": "A", "tache": "1"}, {"agent": "A", "tache": "2"}, {"agent": "A", "tache": "3"}, {"agent": "A", "tache": "4"}]);
        let b = lancer_banc(vec![("Principal", vec![deleguer(taches), Pas::Texte("ok")]), ("A", vec![])], lim(3, 2, 3), ModePermission::Demander, None);
        assert_eq!(b.nodes.len(), 2, "seulement 2 sous-agents lancés");
        let r = b.j.resultats.lock().unwrap();
        assert!(r.iter().any(|(a, c)| a == "Principal" && c.contains("limite de 2 sous-agents")), "{r:?}");
    }

    #[test]
    fn execution_en_parallele() {
        let taches = json!([{"agent": "A", "tache": "1"}, {"agent": "A", "tache": "2"}, {"agent": "A", "tache": "3"}]);
        let scripts = |p| vec![("Principal", vec![deleguer(taches.clone()), Pas::Texte("ok")]), ("A", vec![Pas::Attente(p)])];
        let b = lancer_banc(scripts(300), lim(2, 12, 3), ModePermission::Demander, None);
        assert_eq!(b.j.max_actifs.load(Ordering::SeqCst), 3, "3 sous-agents en même temps");
        assert!(b.duree < Duration::from_millis(850), "{:?}", b.duree);
        let b = lancer_banc(scripts(100), lim(2, 12, 1), ModePermission::Demander, None);
        assert_eq!(b.j.max_actifs.load(Ordering::SeqCst), 1, "parallélisme 1 : un par un");
    }

    #[test]
    fn arret_du_principal_arrete_toute_la_pyramide() {
        let b = lancer_banc(
            vec![
                ("Principal", vec![deleguer(json!([{"agent": "A", "tache": "t"}, {"agent": "A", "tache": "u"}])), Pas::Texte("ok")]),
                ("A", vec![deleguer(json!([{"agent": "B", "tache": "x"}])), Pas::Texte("ok")]),
                ("B", vec![Pas::Attente(20_000)]),
            ],
            lim(3, 12, 3),
            ModePermission::Demander,
            Some(300),
        );
        assert!(b.duree < Duration::from_secs(5), "{:?}", b.duree);
        assert!(!b.nodes.is_empty() && b.nodes.iter().all(|n| n.etat != "en cours"), "{:?}", b.nodes.iter().map(|n| (&n.agent, &n.etat)).collect::<Vec<_>>());
    }

    #[test]
    fn un_sous_agent_qui_plante_renvoie_une_erreur() {
        let b = lancer_banc(
            vec![("Principal", vec![deleguer(json!([{"agent": "Bug", "tache": "t"}, {"agent": "Sain", "tache": "u"}])), Pas::Texte("Je continue malgré l'erreur")]), ("Bug", vec![Pas::Panique]), ("Sain", vec![Pas::Texte("rapport sain")])],
            lim(2, 12, 3),
            ModePermission::Demander,
            None,
        );
        assert!(b.texte.contains("Je continue"), "{}", b.texte);
        assert_eq!(b.nodes.iter().find(|n| n.agent == "Bug").map(|n| n.etat.as_str()), Some("erreur"));
        assert_eq!(b.nodes.iter().find(|n| n.agent == "Sain").map(|n| n.etat.as_str()), Some("fini"));
        let r = b.j.resultats.lock().unwrap();
        assert!(r.iter().any(|(a, c)| a == "Principal" && c.contains("ERREUR") && c.contains("rapport sain")), "{r:?}");
    }

    #[test]
    fn le_mode_plan_est_herite_par_toute_la_pyramide() {
        let b = lancer_banc(
            vec![
                ("Principal", vec![deleguer(json!([{"agent": "A", "tache": "t"}])), Pas::Texte("ok")]),
                ("A", vec![deleguer(json!([{"agent": "B", "tache": "t"}])), Pas::Texte("ok")]),
                ("B", vec![Pas::Appel("ecrire", json!({})), Pas::Texte("ok")]),
            ],
            lim(3, 12, 3),
            ModePermission::Plan,
            None,
        );
        assert!(b.permissions.lock().unwrap().iter().all(|p| *p == ModePermission::Plan));
        assert_eq!(b.j.ecritures.load(Ordering::SeqCst), 0, "rien n'a été écrit en mode Plan");
        let d = b.j.decl.lock().unwrap();
        assert!(d.iter().filter(|x| x.starts_with("B:")).all(|x| !x.contains("ecrire")), "outils d'écriture non proposés en Plan : {d:?}");
    }

    #[test]
    fn limite_de_debit_attend_puis_reessaie() {
        let b = lancer_banc(
            vec![("Principal", vec![deleguer(json!([{"agent": "A", "tache": "t"}])), Pas::Texte("ok")]), ("A", vec![Pas::Erreur("429 Too Many Requests", 429), Pas::Erreur("rate limit", 429), Pas::Texte("rapport enfin")])],
            lim(2, 12, 3),
            ModePermission::Demander,
            None,
        );
        assert_eq!(b.nodes[0].etat, "fini", "{:?}", b.nodes[0]);
        assert!(b.nodes[0].rapport.contains("rapport enfin"));
    }
    fn plan3() -> Pas {
        Pas::Appel("plan_maj", json!({"etapes": [{"texte": "a"}, {"texte": "b"}, {"texte": "c"}]}))
    }

    #[test]
    fn annonce_sans_outil_relance_puis_outil_appele() {
        let b = lancer_banc(vec![("Principal", vec![Pas::Texte("Pour comprendre la structure, je lis les parties concernées :"), plan3(), Pas::Texte("Terminé.")])], lim(1, 4, 2), ModePermission::Demander, None);
        assert!(b.j.users.lock().unwrap().iter().any(|u| u.starts_with("Continue : exécute maintenant")), "pas de relance : {:?}", b.j.users.lock().unwrap());
        assert!(b.j.resultats.lock().unwrap().iter().any(|(_, r)| r.contains("Liste mise à jour")), "l'outil n'a pas été appelé");
    }

    #[test]
    fn longueur_coupee_l_agent_continue() {
        let b = lancer_banc(vec![("Principal", vec![Pas::TexteLong("Début de réponse coupé"), Pas::Texte("suite et fin.")])], lim(1, 4, 2), ModePermission::Demander, None);
        assert!(b.j.users.lock().unwrap().iter().any(|u| u.starts_with("Continue")), "pas de relance");
        assert!(b.texte.contains("suite et fin."), "{}", b.texte);
        assert!(b.arrets.is_empty());
    }

    #[test]
    fn plan_de_trois_etapes_coche_jusqu_au_bout() {
        let b = lancer_banc(
            vec![("Principal", vec![plan3(), Pas::Texte("Je m'arrête là."), Pas::Appel("plan_cocher", json!({"etapes": [1, 2]})), Pas::Appel("plan_cocher", json!({})), Pas::Texte("Tout est fait.")])],
            lim(1, 4, 2),
            ModePermission::Demander,
            None,
        );
        assert_eq!(b.plan.len(), 3);
        assert!(b.plan.iter().all(|e| e.fait), "{:?}", b.plan);
        assert!(b.texte.contains("Tout est fait."));
    }

    #[test]
    fn limite_d_etapes_affiche_arret() {
        let b = lancer_banc_ex(vec![("Principal", vec![plan3(), plan3(), plan3(), Pas::Texte("Conclusion")])], lim(1, 4, 2), ModePermission::Demander, None, 2);
        assert!(b.arrets.iter().any(|a| a.contains("Arrêté : limite d'étapes (2) atteinte")), "{:?}", b.arrets);
    }

    #[test]
    fn compactage_garde_les_derniers_resultats() {
        let gros = "x".repeat(5000);
        let mut h: Vec<Msg> = Vec::new();
        for i in 0..8 {
            h.push(Msg::Assistant { texte: String::new(), appels: vec![], brut: None });
            h.push(Msg::Resultat { id: format!("{i}"), nom: "n".into(), contenu: gros.clone() });
        }
        assert!(!crate::routeur::compacter_historique(&mut h.clone(), "sys", 1_000_000), "contexte large : rien à faire");
        assert!(crate::routeur::compacter_historique(&mut h, "sys", 8_000));
        let long = |m: &Msg| matches!(m, Msg::Resultat { contenu, .. } if contenu.chars().count() == 5000);
        assert!(!long(&h[1]), "ancien résultat résumé");
        assert!(long(&h[15]), "dernier résultat intact");
    }

    #[test]
    fn consigne_de_delegation_selon_le_mode() {
        let mut l = lim(2, 4, 2);
        let b = lancer_banc(vec![("Principal", vec![Pas::Texte("ok")])], l.clone(), ModePermission::Demander, None);
        let sys = b.j.systemes.lock().unwrap().iter().find(|(a, _)| a == "Principal").map(|x| x.1.clone()).unwrap();
        assert!(sys.contains("DÉLÈGUE SYSTÉMATIQUEMENT") && sys.contains("EN PARALLÈLE"), "{sys}");
        l.delegation = "jamais".into();
        let b = lancer_banc(vec![("Principal", vec![Pas::Texte("ok")])], l, ModePermission::Demander, None);
        let sys = b.j.systemes.lock().unwrap().iter().find(|(a, _)| a == "Principal").map(|x| x.1.clone()).unwrap();
        assert!(!sys.contains("DÉLÈGUE") && !sys.contains("SOUS-AGENTS"), "{sys}");
        assert!(b.j.decl.lock().unwrap().iter().all(|d| !d.contains("deleguer")));
    }

}
