//! Mode test sans interface : `JarvisStudio.exe --test "message"`.
//!
//! Même routeur et même boucle d'agent que la fenêtre (mode Agent), avec les autorisations en « Demander » où toute demande
//! d'accord est refusée automatiquement. La console montre le fournisseur, le modèle, chaque événement d'activité et la
//! réponse finale. Aucune clé n'est jamais affichée.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;

use crate::activite::{Emetteur, EvenementActivite, Statut};
use crate::autorisations::{Decision, ModePermission};
use crate::outils::{ConfigOutils, Registre};
use crate::pont_jarvis::Pont;
use crate::reflexion::Niveau as Reflexion;
use crate::routeur::{self, Evt, Travail};
use crate::stockage::{self, SourceWeb};
use crate::{app, cles, fournisseurs};

/// Une application « fenêtre » n'a pas de console : on s'attache à celle du terminal qui l'a lancée.
fn console() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::{AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE, SetConsoleOutputCP, SetStdHandle};
    unsafe {
        AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h as isize == -1 {
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                SetStdHandle(STD_OUTPUT_HANDLE, f.as_raw_handle() as _);
                std::mem::forget(f);
            }
        }
        SetConsoleOutputCP(65001);
    }
}

pub fn lancer(message: &str) {
    console();
    let reglages = stockage::charger_reglages();
    let coffre = cles::Coffre::charger();
    let fs = fournisseurs::construire(&reglages, &coffre);
    println!("=== Jarvis Studio : mode test (agent, autorisations « Demander », toute demande refusée) ===");
    println!("Question : {message}");
    let avec_cle = fs.iter().filter(|f| !f.local() && f.a_une_cle()).map(|f| f.nom().to_string()).collect::<Vec<_>>();
    println!("Fournisseurs avec clé : {}", if avec_cle.is_empty() { "aucun".into() } else { avec_cle.join(", ") });

    let (tx, rx) = channel();
    let ctx = egui::Context::default();
    let pont = Pont::demarrer(|| {});
    pont.rafraichir();
    let stop = Arc::new(AtomicBool::new(false));
    let (conv, msg) = (1u64, 2u64);
    let em = Emetteur::new(tx.clone(), ctx.clone(), conv, msg);
    let cfg = ConfigOutils::construire(&reglages, &coffre, ModePermission::Demander, em.clone(), stop.clone());
    routeur::lancer(Travail {
        conv,
        msg,
        messages: vec![("user".into(), message.to_string())],
        systeme: app::prompt_complet(&reglages, "jarvis"),
        mode: "auto".into(),
        mode_app: "agent".into(),
        permission: ModePermission::Demander,
        reflexion: Reflexion::Auto,
        rapide: false,
        provenance: "auto".into(),
        boite: Default::default(),
        compacter: false,
        fournisseurs: fs,
        registre: Registre::standard(&pont, cfg),
        em,
        max_etapes: reglages.max_etapes.clamp(1, 100),
        refus_auto: true,
        pont: pont.clone(),
        tx,
        ctx,
        stop,
        tampon_resume: Mutex::new(String::new()),
        pyr: None,
    });

    let mut reponse = String::new();
    let mut sources: Vec<SourceWeb> = Vec::new();
    let mut en_cours: HashMap<u64, EvenementActivite> = HashMap::new();
    let (mut recherches, mut pages) = (0, 0);
    loop {
        let Ok(e) = rx.recv_timeout(Duration::from_secs(240)) else {
            println!("[!] délai dépassé sans événement");
            break;
        };
        match e {
            Evt::Journal { texte, .. } => println!("  [journal] {texte}"),
            Evt::Choix { fournisseur, modele, secours, .. } => {
                println!("Fournisseur : {fournisseur} · Modèle : {modele}{}", if secours { " (répondeur de secours, sans IA)" } else { "" })
            }
            Evt::Morceau { texte, .. } => reponse.push_str(&texte),
            Evt::ActiviteDebut { id, evt } => {
                let (i, t, d) = evt.resume();
                println!("  {i} ⏳ {t} {}", resume_court(&d));
                en_cours.insert(id, evt);
            }
            Evt::ActiviteFin { id, statut, evt, duree_ms } => {
                let evt = evt.or_else(|| en_cours.remove(&id));
                if let Some(ev) = evt {
                    match &ev {
                        EvenementActivite::RechercheWeb { .. } => recherches += 1,
                        EvenementActivite::PageLue { .. } => pages += 1,
                        _ => {}
                    }
                    let (i, t, d) = ev.resume();
                    println!("  {i} {} {t} ({duree_ms} ms) {}", if statut == Statut::Ok { "✅" } else { "❌" }, resume_court(&d));
                }
            }
            Evt::Web { source: Some(s), .. } => match sources.iter_mut().find(|x| x.url == s.url) {
                Some(x) => *x = s,
                None => sources.push(s),
            },
            Evt::Plan { etapes, .. } => {
                for et in etapes {
                    println!("  [plan] {} {}", if et.fait { "[x]" } else { "[ ]" }, et.texte);
                }
            }
            Evt::Accord { outil, niveau, reponse: r, .. } => {
                println!("  [accord] {outil} ({}) : refusé automatiquement", niveau.libelle());
                let _ = r.send(Decision::Refuser);
            }
            Evt::Fin { .. } => break,
            _ => {}
        }
    }
    println!("\n=== RÉPONSE FINALE ===\n{}\n", reponse.trim());
    let citees: Vec<&SourceWeb> = sources.iter().filter(|s| reponse.contains(&format!("[{}]", s.n))).collect();
    println!("=== SOURCES ({} recherche(s), {} page(s) lue(s), {} citée(s)) ===", recherches, pages, citees.len());
    for s in sources.iter().filter(|s| s.lu || citees.iter().any(|c| c.n == s.n)) {
        println!("[{}] {} {} — {}", s.n, if s.lu { "(lue)" } else { "" }, s.titre, s.url);
    }
}

/// `JarvisStudio.exe --test-bot "<nom>" "<message>"` : un bot (ses instructions, ses outils, son modèle) répond à un message,
/// sans interface. Toute demande d'accord est refusée automatiquement. Aucune clé n'est jamais affichée.
pub fn bot(nom: &str, message: &str) {
    console();
    let reglages = stockage::charger_reglages();
    let coffre = cles::Coffre::charger();
    let bots = crate::bots::charger_bots();
    let norm = |s: &str| crate::pont_jarvis::sans_accents(&s.to_lowercase());
    let Some(b) = bots.iter().find(|b| norm(&b.nom) == norm(nom) || b.id == norm(nom)).cloned() else {
        println!("Bot inconnu : « {nom} ». Bots disponibles : {}", bots.iter().map(|b| b.nom.as_str()).collect::<Vec<_>>().join(", "));
        return;
    };
    println!("=== Jarvis Studio : test du bot {} {} ===", b.emoji, b.nom);
    println!("Autonomie : {} · outils : {} · fournisseur préféré : {} · réflexion : {}", b.autonomie.libelle(), b.outils.join(", "), b.fournisseur, b.reflexion);
    println!("Message : {message}");
    let (tx, _rx) = channel();
    let ctx = egui::Context::default();
    let pont = Pont::demarrer(|| {});
    pont.rafraichir();
    let c = crate::bots_run::Contexte { reglages, coffre, pont, tx, ctx, mode: ModePermission::Demander };
    let d = crate::bots_run::Demande { bot: b, messages: vec![("user".into(), message.to_string())], permission: ModePermission::Demander, refus_auto: true, extra: String::new(), sans_outils: false };
    let s = crate::bots_run::executer(&c, d, Arc::new(AtomicBool::new(false)), &mut |p| {
        if let crate::bots_run::Progres::Activite(a) = p {
            println!("  {a}");
        }
    });
    println!("Fournisseur : {} · Modèle : {}{} · {} ms", s.fournisseur, s.modele, if s.secours { " (répondeur de secours, sans IA)" } else { "" }, s.duree_ms);
    println!("\n=== RÉPONSE DU BOT ===\n{}\n", s.texte.trim());
}

fn resume_court(s: &str) -> String {
    let s: String = s.replace('\n', " ").chars().take(140).collect();
    s
}

/// `JarvisStudio.exe --outil nom {json}` : exécute UN outil du registre directement (sans IA, sans demande d'accord), pour vérifier le web et les fichiers.
pub fn outil(nom: &str, args: &str) {
    console();
    let reglages = stockage::charger_reglages();
    let coffre = cles::Coffre::charger();
    let (tx, rx) = channel();
    let ctx = egui::Context::default();
    let pont = Pont::demarrer(|| {});
    let stop = Arc::new(AtomicBool::new(false));
    let em = Emetteur::new(tx, ctx, 1, 2);
    let cfg = ConfigOutils::construire(&reglages, &coffre, ModePermission::Demander, em, stop);
    let reg = Registre::standard(&pont, cfg);
    let Some(o) = reg.trouver(nom) else {
        println!("outil inconnu : {nom}");
        return;
    };
    let v: serde_json::Value = serde_json::from_str(args).unwrap_or_default();
    let r = o.executer(&v);
    while let Ok(e) = rx.try_recv() {
        match e {
            Evt::ActiviteDebut { evt, .. } => println!("  ⏳ {:?}", evt.resume().1),
            Evt::ActiviteFin { statut, evt, duree_ms, .. } => println!("  {} {:?} ({duree_ms} ms)", statut.icone(), evt.map(|e| e.resume().1)),
            _ => {}
        }
    }
    match r {
        Ok(t) => println!("--- OK ---\n{}", t.chars().take(1800).collect::<String>()),
        Err(e) => println!("--- ÉCHEC --- {e}"),
    }
}
/// `--diagnostic-pc` : le matériel, le niveau, le meilleur choix et la liste ✅ / ⚠️ / ❌ (aucun téléchargement).
pub fn diagnostic_pc() {
    use crate::catalogue_local::{self as cat, Machine, Verdict};
    console();
    let m = crate::materiel::detecter();
    let go = |mo: u64| format!("{:.1} Go", mo as f64 / 1024.0);
    println!("CPU : {} ({} coeurs, {} threads)", m.cpu, m.coeurs, m.threads);
    println!("RAM : {} total, {} libre", go(m.ram_totale_mo), go(m.ram_libre_mo));
    for g in &m.gpus {
        println!("GPU : {} - VRAM {}{}", g.nom, go(g.vram_mo), g.libre_mo.map(|l| format!(" ({} libre)", go(l))).unwrap_or_default());
    }
    println!("Disque {} : {} libre", m.disque_nom, go(m.disque_libre_mo));
    for (n, s) in [("Ollama", &m.ollama), ("LM Studio", &m.lmstudio)] {
        println!("{n} : installe={} lance={} modeles={:?}", s.installe, s.lance, s.modeles);
    }
    let machine = Machine::de(&m);
    println!("Niveau : {}", m.niveau().libelle());
    let cl = cat::classer(&machine, &m.installes());
    match cat::meilleur_choix(&cl) {
        Some(b) => println!("Meilleur choix : {} (~{:.0} tokens/s estimes)", b.entree.nom, b.toks),
        None => println!("Meilleur choix : aucun (cle NVIDIA conseillee)"),
    }
    for (v, signe) in [(Verdict::Agent, "OK agent"), (Verdict::Discuter, "Discuter"), (Verdict::TropGros, "Trop gros")] {
        let l: Vec<&str> = cl.iter().filter(|e| e.verdict == v).map(|e| e.entree.nom.as_str()).collect();
        println!("[{signe}] {}", l.join(", "));
    }
    let d = cat::evaluer_deblocage(m.niveau(), &m.installes(), &crate::materiel::charger_vitesses(), cat::catalogue());
    println!("Local complet : {}", if d.actif { "debloque".to_string() } else { format!("verrouille ({})", d.manques.join(" ")) });
}

/// `--modeles <fournisseur>` : le nombre de modèles et les 15 premiers (une seule requête de LISTE, jamais de chat, jamais de clé affichée).
pub fn modeles(id: &str) {
    console();
    let reglages = stockage::charger_reglages();
    let coffre = cles::Coffre::charger();
    let fs = fournisseurs::construire(&reglages, &coffre);
    let Some(f) = fs.iter().find(|f| f.id() == id) else {
        println!("Fournisseur inconnu : {id}");
        return;
    };
    println!("{} (cle {})", f.nom(), if f.a_une_cle() { "presente" } else { "absente : liste publique tentee" });
    match f.modeles_riches() {
        Ok(l) => {
            println!("{} modeles ({} de chat)", l.len(), l.iter().filter(|m| m.chat).count());
            for m in l.iter().take(15) {
                println!("- {} [{}]", m.id, m.editeur);
            }
            let r = crate::navmodeles::recommandes(id, &l);
            println!("Recommandes : {:?}", r.iter().map(|i| l[*i].id.as_str()).collect::<Vec<_>>());
        }
        Err(e) => println!("Echec : {e}"),
    }
}
