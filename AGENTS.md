# AGENTS.md : contexte du projet Jarvis

Lu par Jarvis Studio (inclus à la compilation, voir `jarvis\studio\src\contexte.rs`) et par d'autres IA.
Trois parties, séparées par des marqueurs `<!-- PARTIE X -->` : ne les supprime pas.
A = toujours donnée à l'agent. B = quand la demande touche le code. C = sous-agents.

<!-- PARTIE A -->
## Jarvis en bref
Jarvis est un assistant vocal Windows, fait de programmes qui se parlent en local :
- Jarvis.exe : lanceur sans fenêtre, il démarre et relance le moteur.
- JarvisVoix : moteur (voix, outils). API locale sur 127.0.0.1:47801, protégée par un jeton (fichier %APPDATA%\Jarvis\jeton-api, en-tête X-Jarvis-Jeton). Le moteur Python (main.py, core\, modules\) est le secours.
- JarvisBarre : la barre « île » en haut de l'écran ; son cerveau IA répond sur 47802.
- JarvisFond : fond d'écran vidéo animé.
- JarvisStudio : cette application (chat d'agents). Son API 127.0.0.1:47811-47820 est annoncée dans %APPDATA%\Jarvis\studio\api.json (port, jeton, pid).
Comment ils se parlent : en HTTP local (JSON), jamais hors du PC. La barre appelle le moteur (47801) et l'API Studio (bouton « Agent »). Studio appelle l'API de Jarvis avec ses outils jarvis_* et le même jeton ; le lanceur surveille et relance le moteur.
Installation : %LOCALAPPDATA%\Programs\Jarvis. Données : %APPDATA%\Jarvis\barre et \studio. Réglages : config.defaut.toml (livré) puis config.toml (perso, il gagne).
<!-- FIN PARTIE A -->

<!-- PARTIE B -->
## Travailler sur le code de Jarvis

### Carte du dépôt (racine = ce dossier, branche `en-cours-2026-11-25`)
Tout est dans `jarvis\` (un crate Rust par dossier, pas de workspace) :
- `studio` : JarvisStudio (eframe/egui 0.38, édition 2024). Boucle d'agent `routeur.rs`, outils `outils.rs` + `outils_pc.rs` + `outils_code.rs`, sous-agents `pyramide.rs`, bots `bots.rs`, contexte `contexte.rs`, API `api_studio.rs`.
- `barre` : JarvisBarre (Win32 + tiny-skia). `lanceur` : Jarvis.exe. `fond` : JarvisFond. `installeur` : Installer-Jarvis.
- `voix` : JarvisVoix. `voix-ecoute` (reconnaissance) et `voix-parole` (synthèse) sont ses bibliothèques.
- `registre` + `modules-donnees|exemple|ia|systeme|web` : registre d'outils Rust utilisé par JarvisVoix.
- Python : `main.py`, `core\`, `modules\`, tests dans `tests\` (pytest). Aussi `extension-chrome\`, `modeles\`, `runtime\`.
- `..\givre` est un autre projet (Givre.exe) : n'y touche pas.

### Gros fichiers : NE JAMAIS les lire en entier (utilise chercher_texte puis lire_fichier par plage)
barre\src\main.rs (5 200 lignes), barre\src\island_draw.rs (2 500), barre\src\cerveau.rs (2 100), studio\src\app.rs (2 500), studio\src\bots_ui.rs (1 500), studio\src\reglages_pages.rs (1 200), studio\src\fournisseurs.rs (1 100), studio\src\bots.rs (1 000), voix\src\orchestre.rs (1 100), modules-ia\src\memoire.rs (1 600). routeur.rs et pyramide.rs (800 à 900 lignes) : par plage aussi.

### Compiler et tester (depuis le dossier du crate, `cargo ... --release`)
- Studio : `cargo build --release` puis `cargo test --release` (environ 110 tests).
- Barre, lanceur, fond, installeur, registre, modules-* : même commandes.
- Voix : `cargo build --release --features reels` et `cargo test --release --features reels` (sans `--features`, les bibliothèques sont factices).
- Si l'exe de la barre est verrouillé (barre lancée) : `cargo build --release --target-dir target-test`.
- Python : `python -m pytest tests` depuis `jarvis\`.
- Les outils `compiler_jarvis(crate)` et `tester_jarvis(crate)` font tout ça et ne renvoient que les erreurs et le résumé.
- Exe produit : `jarvis\<crate>\target\release\<Nom>.exe` (Jarvis, JarvisBarre, JarvisVoix, JarvisFond, JarvisStudio).

### Installer une nouvelle version (dans %LOCALAPPDATA%\Programs\Jarvis)
1. Fermer proprement par WM_CLOSE : `(Get-Process JarvisStudio).CloseMainWindow()` (idem JarvisBarre, JarvisFond), attendre la sortie (`WaitForExit`). Sans fenêtre (Jarvis, JarvisVoix) : Stop-Process en dernier recours.
2. Copier l'ancien exe en `<Nom>.exe.old`, puis copier le nouveau exe à sa place.
3. Pour le moteur Python : recopier `main.py`, `core\`, `modules\`, `config.defaut.toml`. Ne jamais écraser `config.toml`.
4. Relancer (Studio : sans `--reduit` si on veut le voir). Vérifier : un seul processus du programme, et pour Studio `api.json` présent.

### CAS SPÉCIAL : modifier Studio depuis Studio
Fermer Studio ferme l'agent qui travaille. Donc la réinstallation de Studio se lance en TOUT DERNIER, par un script détaché qui attend, ferme Studio (WM_CLOSE), copie l'exe puis le relance :
`Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','<racine>\jarvis\studio\relancer-studio.ps1'`
(`<racine>` = ce dossier ; options `-Attente 8` secondes avant la fermeture, `-Exe` pour un autre exe ; par défaut `jarvis\studio\target\release\JarvisStudio.exe`.) Après ce lancement : écris ta réponse finale et ne fais plus rien d'autre.

### Git
- Seulement la branche `en-cours-2026-11-25`, JAMAIS `main`. Ne touche pas au stash « agent-studio-en-cours ».
- Message écrit dans un fichier UTF-8 SANS BOM, puis `git commit -F fichier`. Jamais de `-m` avec des accents.
- Avant le commit, cherche les secrets dans ce qui est indexé : `nvapi-`, `sk-ant-`, `sk-`, `AIza`, `gsk_` (`git diff --cached | Select-String ...`).
- Jamais `target\`, `target-test\`, `*.exe`. `.gitignore` est une liste blanche (seuls `jarvis\`, `givre\`, `docs\` sont suivis) : un fichier ailleurs demande `git add -f`.
- `git push` avec `$env:GCM_INTERACTIVE='never'`.

### Règles de code apprises
- Interface : le survol ne change QUE des couleurs (pas de taille ni de mise en page : anti-clignotement).
- Texte avec retour à la ligne : `horizontal_wrapped`, pas `ui.horizontal`.
- Écriture de fichier : `stockage::ecrire_atomique`.
- Mutex : récupérer avec `into_inner` sur un verrou empoisonné, jamais `unwrap` qui plante.
- Jamais `&s[..n]` sur du texte accentué : utilise `chars().take(n)`.
- Rien de bloquant dans le fil d'interface (réseau, disque lourd, processus : dans un fil).
- Processus enfants : `CREATE_NO_WINDOW` (0x08000000) et un délai maximum.
- Thèmes Noir et Blanc : plats, sans dégradés. Interface et messages en français.

### Méthode (obligatoire)
1. Plan court (plan_maj). 2. Exploration déléguée à des sous-agents (ils rendent un résumé, pas le code). 3. Modifications CIBLÉES avec `editer_fichier` (ancien texte exact → nouveau). 4. `compiler_jarvis` après CHAQUE fichier. 5. `tester_jarvis`. 6. Commit.
- Ne jamais réécrire un gros fichier avec `fichiers_ecrire` (refusé s'il rétrécit de plus de 30 %).
- Lire par plage de 200 lignes au plus. Après une édition, ne relis que la zone touchée.
- Code cassé et tu ne sais pas le réparer : `git checkout -- <fichier>` (puis recommence en plus petit). Vérifie avec `git diff --stat` qu'aucun fichier n'a perdu des centaines de lignes.

### Préférences de l'utilisateur
Réponses en français, courtes et visuelles (captures, schémas). Tout en Rust (pas de nouveau code Python). JAMAIS de téléchargement de modèle sans son accord. Ne jamais taper, afficher ni écrire ses clés d'API.

### Pièges connus
- `graphify` est cassé sur ce PC (il pointe vers un Python absent) : ne l'utilise pas, ignore les règles graphify de CLAUDE.md.
- Sous Windows PowerShell 5.1, `Get-Content` sans `-Encoding UTF8` affiche des accents déformés : le fichier est bon, ne le « répare » pas.
- Le Jarvis que l'utilisateur lance est la copie installée dans AppData, pas le dépôt : une modification n'arrive chez lui qu'après compilation et copie.
- La mise à jour automatique de Jarvis (dépôt GitHub) peut écraser une installation faite à la main.
<!-- FIN PARTIE B -->

<!-- PARTIE C -->
## Règles pour sous-agents
Tu reçois UNE tâche : fais-la, rends un rapport court (10 lignes), sans code collé.
- Lis par plage (200 lignes) et cherche avec chercher_texte : jamais un gros fichier entier (app.rs, main.rs de la barre…).
- Modifie avec editer_fichier (texte exact et unique), jamais en réécrivant un fichier. Compile après chaque fichier.
- Pas de git, pas de commit, pas de suppression, pas de graphify. Ne touche pas à main ni au stash.
- Interface en français, survol = couleurs seulement, écriture atomique, jamais `&s[..n]` sur du texte accentué.
- Ne montre jamais une clé d'API. Si tu bloques, dis-le au lieu de deviner.
<!-- FIN PARTIE C -->
