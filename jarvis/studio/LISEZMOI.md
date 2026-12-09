# Jarvis Studio

Fenêtre de discussion native de Jarvis, 100 % Rust (egui). Lancement : `Lancer-Studio.bat` (à côté de `Lancer-Jarvis.bat`).
Compilation : `cargo build --release` dans ce dossier, puis `target\release\JarvisStudio.exe`.
Modes Chat / Agent / Bots, bascule API / Local / Auto, niveaux de réflexion, 28 thèmes (ceux de Jarvis, suivis en direct, plus Neutre Claude).
Les clés sont chiffrées (DPAPI) dans `%APPDATA%\Jarvis\studio\cles.bin` ; réglages, conversations et automatisations sont en JSON dans le même dossier.
Les fonctions de l'agent passent par `src\outils.rs` (trait `Outil`) et le flux d'activité par `src\activite.rs`.
Sans clé ni serveur local, un mode secours répond toujours ; rien n'est téléchargé automatiquement.

Étape 2 : mode Agent avec vrais outils (web_recherche, web_lire, fichiers_*, ouvrir, powershell, plan_maj, pont Jarvis), appels natifs (Anthropic, format OpenAI, Gemini) avec repli en texte, onglet Activité en direct.
Tests sans interface : `JarvisStudio.exe --test "question"` (agent complet, accords refusés), `JarvisStudio.exe --outil nom {json}` (un outil seul).
