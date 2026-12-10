//! Tests d'interface sans fenêtre (egui_kittest) : sur chaque écran principal, on promène le curseur sur une grille,
//! on fait tourner 9 images et on vérifie que la mise en page est STABLE (pas de clignotement survolé / non survolé)
//! et qu'il n'y a pas de panique.

use crate::app::{App, Vue};
use crate::reglages_pages::GROUPES;
use crate::stockage::{Conversation, Message};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;

fn appdata_temporaire() {
    static UNE_FOIS: std::sync::Once = std::sync::Once::new();
    UNE_FOIS.call_once(|| {
        let d = std::env::temp_dir().join(format!("studio-tests-ui-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        // SAFETY : appelé une seule fois, avant la création de la première appli de test.
        unsafe { std::env::set_var("APPDATA", &d) };
    });
}

type Empreinte = Vec<[i32; 4]>;

fn empreinte(h: &Harness<'_, App>) -> Empreinte {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let r = n.accesskit_node().bounding_box()?;
            Some([(r.x0 * 2.0) as i32, (r.y0 * 2.0) as i32, (r.x1 * 2.0) as i32, (r.y1 * 2.0) as i32])
        })
        .collect()
}

fn nouveau<'a>(prep: impl FnOnce(&mut App, &egui::Context)) -> Harness<'a, App> {
    nouveau_largeur(1280.0, prep)
}

fn nouveau_largeur<'a>(largeur: f32, prep: impl FnOnce(&mut App, &egui::Context)) -> Harness<'a, App> {
    appdata_temporaire();
    let mut h = Harness::builder().with_size(egui::vec2(largeur, 800.0)).build_eframe(|cc| {
        crate::polices(&cc.egui_ctx);
        let mut a = App::new(&cc.egui_ctx);
        a.reglages.assistant_fait = true;
        a
    });
    let ctx = h.ctx.clone();
    prep(h.state_mut(), &ctx);
    h.step();
    h.step();
    h
}

/// Survole une grille de points ; à chaque point, 9 images ; les 3 dernières doivent avoir la même mise en page.
fn balayer(nom: &str, mut h: Harness<'_, App>) {
    let pas = 64.0;
    let mut y = 20.0;
    while y < 800.0 {
        let mut x = 20.0;
        while x < 1280.0 {
            h.hover_at(egui::pos2(x, y));
            let mut vues = Vec::new();
            for i in 0..9 {
                h.step();
                if i >= 6 {
                    vues.push(empreinte(&h));
                }
            }
            let diff: Vec<_> = vues[0].iter().zip(vues[1].iter()).filter(|(a, b)| a != b).take(4).collect();
            // « IA locale » : animation de scan volontaire (le texte « Vérification : … » change), on ne contrôle que l'absence de panique
            if nom.contains("IA locale") {
                x += pas;
                continue;
            }
            assert!(vues[0] == vues[1] && vues[1] == vues[2], "[{nom}] mise en page instable (clignotement) avec le curseur en ({x}, {y}) : {} vs {} rectangles, ex. {diff:?}", vues[0].len(), vues[1].len());
            x += pas;
        }
        y += pas;
    }
}

fn avec_conversation(a: &mut App) {
    let c = a.actuelle;
    if let Some(i) = a.index_conv(c) {
        let m = |id: u64, role: &str, t: &str| Message { id, role: role.into(), contenu: t.into(), heure: "10:42".into(), ..Default::default() };
        a.convs[i].messages = vec![
            m(1, "user", "Écris une fonction Rust qui inverse une chaîne accentuée, déjà prête à tester ✅"),
            m(2, "assistant", "Voici une version fiable :\n\n```rust\nfn inverser(s: &str) -> String {\n    s.chars().rev().collect()\n}\n```\n\n- première puce\n- **gras** et `code`\n\n1. un\n2. deux\n"),
            m(3, "user", "Merci, très bien."),
            m(4, "assistant", "Avec plaisir 😀 — voici un tableau :\n\n| a | b |\n|---|---|\n| 1 | 2 |\n"),
        ];
    }
}

#[test]
fn accueil_stable() {
    balayer("accueil", nouveau(|_, _| {}));
}

#[test]
fn conversation_avec_code_stable() {
    balayer("conversation", nouveau(|a, _| avec_conversation(a)));
}

#[test]
fn agent_avec_activite_stable() {
    balayer(
        "agent",
        nouveau(|a, _| {
            avec_conversation(a);
            a.reglages.mode_app = "agent".into();
            a.onglet_droit = 1;
        }),
    );
}

#[test]
fn pyramide_stable_au_survol() {
    // l'arbre des sous-agents (onglet Activité + bloc du message), avec un nœud déplié
    balayer(
        "pyramide",
        nouveau(|a, ctx| {
            a.demo_pyramide();
            let msg = a.convs.iter().flat_map(|c| c.messages.iter()).find(|m| !m.pyramide.is_empty()).map(|m| m.id).unwrap_or(0);
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(("pyr_ouvert", msg.wrapping_add(1), 1u64)), true));
        }),
    );
}

#[test]
fn bots_stables() {
    use crate::bots_ui::VueBots;
    for (nom, vue) in [("bots-galerie", VueBots::Galerie), ("bots-flux", VueBots::PourToi), ("bots-journal", VueBots::Journal), ("bots-editeur", VueBots::Editeur)] {
        let demo = if vue == VueBots::Editeur { "editeur" } else { "flux" };
        balayer(
            nom,
            nouveau(move |a, ctx| {
                a.demo_bots(ctx, demo);
                if vue != VueBots::Editeur {
                    a.bots.vue = vue;
                }
            }),
        );
    }
}

#[test]
fn reglages_stables() {
    for (_, items) in GROUPES.iter() {
        for (rub, nom, _) in items.iter() {
            let rub = *rub;
            balayer(
                &format!("reglages-{nom}"),
                nouveau(move |a, _| {
                    a.vue = Vue::Reglages;
                    a.etat_reglages.rubrique = rub;
                }),
            );
        }
    }
}

/// La zone de saisie avec le bouton micro : au repos, à l'écoute (niveau), en transcription, et avec un message d'erreur.
#[test]
fn saisie_avec_micro_stable() {
    use crate::dictee::EtatDictee;
    let cas = [
        ("micro-repos", EtatDictee::Repos, 0.0, None),
        ("micro-ecoute", EtatDictee::Ecoute, 0.6, None),
        ("micro-transcription", EtatDictee::Transcription, 0.0, None),
        ("micro-erreur", EtatDictee::Repos, 0.0, Some("Le micro est bloqué par Windows. Ouvre Paramètres > Confidentialité et sécurité > Microphone.")),
    ];
    for (nom, etat, niveau, erreur) in cas {
        balayer(
            nom,
            nouveau(move |a, _| {
                avec_conversation(a);
                a.saisie = "Un texte déjà écrit".into();
                a.dictee.simuler(etat, niveau, erreur);
            }),
        );
    }
}

#[test]
fn assistant_premier_lancement_stable() {
    balayer("assistant", nouveau(|a, _| a.reglages.assistant_fait = false));
}

#[test]
fn survol_des_widgets_sans_panique() {
    // survole chaque widget interactif de l'accueil par son centre
    let mut h = nouveau(|_, _| {});
    let centres: Vec<egui::Pos2> = h.root().children_recursive().filter_map(|n| n.accesskit_node().bounding_box()).map(|r| egui::pos2(((r.x0 + r.x1) / 2.0) as f32, ((r.y0 + r.y1) / 2.0) as f32)).collect();
    for p in centres {
        h.hover_at(p);
        for _ in 0..4 {
            h.step();
        }
    }
}

// ------------------------------------------------------------------ texte qui passe à la ligne, bordures redimensionnables

const URL_LONGUE: &str = "http://192.168.1.42:8765/telechargements/jarvis-application-release-signee-2026-12-10-version-finale-numero-1234567890abcdef.apk";
const CODE_LONG: &str = "jarvis_studio_fonction_au_nom_ridiculement_long_sans_aucun_espace_pour_tester_le_retour_a_la_ligne_du_code_en_ligne_0123456789";
const CHEMIN_LONG: &str = "C:\\Users\\serpe\\Documents\\Projets Claude - sauvegarde du 25-11-2026\\Jarvis Givre Pepites (aplication)\\aplication\\jarvis\\studio\\src\\sous_dossier_tres_profond\\fichier_au_nom_interminable_version_finale.rs";
const JSON_LONG: &str = "Outil ecrire_fichier {\"chemin\":\"C:\\\\Users\\\\serpe\\\\Documents\\\\un\\\\tres\\\\long\\\\chemin\\\\de\\\\fichier.txt\",\"contenu\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"mode\":\"ajout\",\"encodage\":\"utf-8\"}";

fn conversation_debordante(a: &mut App) {
    use crate::stockage::Entree;
    let c = a.actuelle;
    if let Some(i) = a.index_conv(c) {
        let m = |id: u64, role: &str, t: String| Message { id, role: role.into(), contenu: t, heure: "10:42".into(), ..Default::default() };
        a.convs[i].messages = vec![
            m(1, "user", format!("Où est le fichier ? {CHEMIN_LONG}")),
            m(2, "assistant", format!(
                "Voici le résultat :\n\n- installe -release.apk sur {URL_LONGUE} puis relance\n- le fichier `{CODE_LONG}` est modifié → vérifie `{CHEMIN_LONG}`\n\nLe chemin {CHEMIN_LONG} existe et l'adresse {URL_LONGUE} répond.\n\n> citation avec {URL_LONGUE} dedans\n\n**gras {CODE_LONG}** et [un lien]({URL_LONGUE}).\n\n```rust\nlet CODE_LARGE = \"{CODE_LONG}{CODE_LONG}\";\n```\n\n| TABLEAU_a | TABLEAU_b | TABLEAU_c |\n|---|---|---|\n| TABLEAU_1{CODE_LONG} | TABLEAU_2{CHEMIN_LONG} | TABLEAU_3{URL_LONGUE} |\n"
            )),
        ];
        a.convs[i].journal = vec![
            Entree { heure: "10:42:01".into(), texte: JSON_LONG.into() },
            Entree { heure: "10:42:02".into(), texte: format!("Routeur : choix du modèle {CODE_LONG}") },
        ];
    }
}

/// Aucun texte des panneaux (gauche, central, droit) ne dépasse le bord droit de son panneau.
/// Les blocs de code et les tableaux, qui défilent horizontalement dans leur cadre, sont exemptés (ils sont clippés).
fn verifier_sans_debordement(h: &Harness<'_, App>, largeur: f32) {
    use egui::accesskit::Role;
    let a = h.state();
    let lg = crate::app::largeur_gauche_effective(a.reglages.larg_gauche, a.reglages.larg_droite, largeur);
    let ld = crate::app::largeur_droite_effective(a.reglages.larg_droite, lg, largeur);
    let bord_droit = largeur - ld;
    let mut vus = 0;
    for n in h.root().children_recursive() {
        let node = n.accesskit_node();
        if node.role() != Role::Label {
            continue;
        }
        let Some(r) = node.bounding_box() else { continue };
        if r.y0 < 70.0 {
            continue; // barre du haut
        }
        let texte = node.value().or_else(|| node.label()).unwrap_or_default();
        if texte.contains("CODE_LARGE") || texte.contains("TABLEAU_") {
            continue;
        }
        let (x0, x1) = (r.x0 as f32, r.x1 as f32);
        let limite = if x0 >= bord_droit - 1.0 {
            largeur
        } else if x0 >= lg - 1.0 {
            bord_droit
        } else {
            lg
        };
        vus += 1;
        assert!(x1 <= limite + 1.0, "le texte déborde à droite ({x1} > {limite}, fenêtre {largeur}) : {:?}", texte.chars().take(80).collect::<String>());
    }
    assert!(vus > 5, "trop peu de textes contrôlés ({vus})");
}

#[test]
fn texte_long_a_la_ligne_sans_deborder() {
    for largeur in [900.0, 1280.0, 1920.0] {
        let mut h = nouveau_largeur(largeur, |a, _| {
            conversation_debordante(a);
            a.onglet_droit = 0;
        });
        for _ in 0..4 {
            h.step();
        }
        verifier_sans_debordement(&h, largeur);
        // l'onglet Activité (long JSON d'un outil) aussi
        {
            use crate::activite::{EvenementActivite, Ligne, Statut};
            let a = h.state_mut();
            a.onglet_droit = 1;
            let evt = |e| Ligne { id: 0, heure: "10:42".into(), statut: Statut::Ok, duree_ms: 1200, debut: std::time::Instant::now(), evt: e };
            a.activite = vec![
                Ligne { id: 1, ..evt(EvenementActivite::OutilAppele { nom: "ecrire_fichier".into(), args: JSON_LONG.into(), resultat: format!("ok {CHEMIN_LONG}"), ok: true }) },
                Ligne { id: 2, ..evt(EvenementActivite::PageOuverte { url: URL_LONGUE.into(), titre: CODE_LONG.into() }) },
                Ligne { id: 3, ..evt(EvenementActivite::RechercheWeb { requete: CODE_LONG.into(), detail: CHEMIN_LONG.into() }) },
            ];
        }
        for _ in 0..4 {
            h.step();
        }
        verifier_sans_debordement(&h, largeur);
    }
}

fn glisser_bordure(h: &mut Harness<'_, App>, x: f32, dx: f32) {
    let y = 400.0;
    h.hover_at(egui::pos2(x, y));
    h.step();
    h.drag_at(egui::pos2(x, y));
    h.step();
    for k in 1..=4 {
        h.hover_at(egui::pos2(x + dx * k as f32 / 4.0, y));
        h.step();
    }
    h.drop_at(egui::pos2(x + dx, y));
    h.step();
    h.step();
}

fn largeur_enregistree() -> (f32, f32) {
    let t = std::fs::read_to_string(crate::stockage::dossier().join("reglages.json")).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
    (v["larg_gauche"].as_f64().unwrap_or(-1.0) as f32, v["larg_droite"].as_f64().unwrap_or(-1.0) as f32)
}

#[test]
fn bordure_gauche_glissable_avec_limites_et_double_clic() {
    let mut h = nouveau_largeur(1280.0, |a, _| {
        conversation_debordante(a);
        a.reglages.larg_gauche = crate::app::LARG_GAUCHE_DEFAUT;
    });
    let x0 = crate::app::LARG_GAUCHE_DEFAUT;
    glisser_bordure(&mut h, x0, 100.0);
    let l = h.state().reglages.larg_gauche;
    assert!((l - (x0 + 100.0)).abs() < 3.0, "la liste doit s'élargir de 100 px : {l}");
    assert!((largeur_enregistree().0 - l).abs() < 0.5, "la largeur doit être sauvegardée dans reglages.json à la fin du glissement");
    verifier_sans_debordement(&h, 1280.0);
    // trop loin à droite : plafonné à 480
    glisser_bordure(&mut h, l, 600.0);
    assert!((h.state().reglages.larg_gauche - 480.0).abs() < 1.0, "max 480 : {}", h.state().reglages.larg_gauche);
}

