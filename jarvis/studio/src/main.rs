//! Jarvis Studio : une vraie fenêtre Windows avec un chat d'agent IA branché sur toutes les API.
//! Étape 1 : les fondations (fournisseurs, routeur, pont Jarvis, autorisations, réglages, persistance).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activite;
mod agents;
mod app;
mod automatisations;
mod autorisations;
mod bots;
mod bots_run;
mod bots_ui;
mod catalogue_local;
mod cles;
mod dialogues;
mod fournisseurs;
mod markdown;
mod materiel;
mod materiel_ui;
mod navmodeles;
mod navmodeles_ui;
mod ollama;
mod modeles;
mod outils;
mod outils_pc;
mod presse;
mod pont_jarvis;
mod reflexion;
mod reglages_pages;
mod routeur;
mod secours;
mod stockage;
mod test_cli;
mod theme_jarvis;
mod themes;
mod tuto_nvidia;
mod web;
#[cfg(test)]
mod tests_ui;

use eframe::egui;

/// Segoe UI (accents français) + Segoe UI Emoji + Consolas, pris sur le système ; sinon les polices intégrées d'egui.
fn polices(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let essais = [
        ("segoeui", "segoeui.ttf", true),
        ("seguiemj", "seguiemj.ttf", false),
        ("seguisym", "seguisym.ttf", false),
        ("consola", "consola.ttf", false),
        ("georgia", "georgia.ttf", false),
    ];
    for (nom, fichier, _) in essais {
        let chemin = std::path::Path::new(&windir).join("Fonts").join(fichier);
        if let Ok(octets) = std::fs::read(chemin) {
            f.font_data.insert(nom.to_string(), std::sync::Arc::new(egui::FontData::from_owned(octets)));
        }
    }
    let prop = f.families.entry(egui::FontFamily::Proportional).or_default();
    // Segoe UI en tête, puis les polices intégrées, puis les emojis Windows en dernier recours
    if f.font_data.contains_key("segoeui") {
        prop.insert(0, "segoeui".to_string());
    }
    for n in ["seguiemj", "seguisym"] {
        if f.font_data.contains_key(n) {
            prop.push(n.to_string());
        }
    }
    let mono = f.families.entry(egui::FontFamily::Monospace).or_default();
    if f.font_data.contains_key("consola") {
        mono.insert(0, "consola".to_string());
    }
    for n in ["segoeui", "seguiemj"] {
        if f.font_data.contains_key(n) {
            mono.push(n.to_string());
        }
    }
    // police à empattements pour les réponses du thème « Neutre Claude » (Georgia, sinon Segoe UI)
    let mut serif: Vec<String> = Vec::new();
    if f.font_data.contains_key("georgia") {
        serif.push("georgia".to_string());
    }
    serif.extend(f.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default());
    f.families.insert(egui::FontFamily::Name("serif".into()), serif);
    ctx.set_fonts(f);
}

/// Enveloppe de l'appli : avec `--reduit`, réduit la fenêtre dès la première image (sans prendre le focus).
struct Enveloppe {
    app: app::App,
    reduire: bool,
}

impl eframe::App for Enveloppe {
    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.reduire {
            self.reduire = false;
            root.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.app.ui(root, frame);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.app.on_exit(gl);
    }
}

fn main() -> eframe::Result {
    // mode test sans interface : JarvisStudio.exe --test "message"
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--outil") && args.len() >= 3 {
        test_cli::outil(&args[2], args.get(3).map(String::as_str).unwrap_or("{}"));
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--diagnostic-pc") {
        test_cli::diagnostic_pc();
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--modeles") {
        test_cli::modeles(args.get(2).map(String::as_str).unwrap_or(""));
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--test-bot") && args.len() >= 4 {
        test_cli::bot(&args[2], &args[3..].join(" "));
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--test") {
        test_cli::lancer(&args[2..].join(" "));
        return Ok(());
    }
    // `--reduit` : démarre réduit dans la barre des tâches, sans prendre le focus (lancé avec Jarvis)
    let reduit = args.iter().any(|a| a == "--reduit");
    let mut fenetre = egui::ViewportBuilder::default()
        .with_title("Jarvis Studio")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([760.0, 480.0])
        .with_decorations(true)
        .with_resizable(true);
    if reduit {
        fenetre = fenetre.with_active(false);
    }
    let options = eframe::NativeOptions {
        viewport: fenetre,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Jarvis Studio",
        options,
        Box::new(|cc| {
            polices(&cc.egui_ctx);
            let mut a = app::App::new(&cc.egui_ctx);
            if std::env::args().any(|x| x == "--demo-activite") {
                a.demo_activite(&cc.egui_ctx);
            }
            if let Some(i) = std::env::args().position(|x| x == "--demo-bots") {
                let vue = std::env::args().nth(i + 1).unwrap_or_default();
                a.demo_bots(&cc.egui_ctx, &vue);
            }
            if let Some(i) = std::env::args().position(|x| x == "--envoyer") {
                if let Some(t) = std::env::args().nth(i + 1) {
                    a.envoyer_au_demarrage(&cc.egui_ctx, &t);
                }
            }
            Ok(Box::new(Enveloppe { app: a, reduire: reduit }))
        }),
    )
}
