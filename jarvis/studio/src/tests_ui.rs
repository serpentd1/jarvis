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
    appdata_temporaire();
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(|cc| {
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
