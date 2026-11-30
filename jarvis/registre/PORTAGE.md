# Porter un module Python vers le registre Rust

Ton lot = un crate (`modules-systeme`, `-web`, `-donnees`, `-ia`). Ne touche ni à `voix\` ni à `registre\` (besoin
manquant : note-le dans ton rapport). Un fichier par module (`mod rappels;`), une struct qui implémente `Module`,
listée dans `modules()` de `lib.rs`. Modèle : `modules-exemple\src\lib.rs` (`dire_heure`, porté de systeme.py).

## reg.* -> Registre (la signature suit le Python)
- `reg.outil(nom, desc, params, requis, f)` -> `reg.outil(nom, desc, vec![("p", Param::texte("..."))], &["p"], |a| ...)`.
  `Param::schema(json!({...}))` pour un schéma complet. `a: Args` : `a.texte/entier/nombre/booleen("p")` -> `Option`.
- `reg.regle(motif, f, priorite=50)` -> `reg.regle(motif, 50, |m, texte| Some(vec![appel("outil", json!({..}))]))`.
- `reg.contexte(f)` -> `reg.contexte(|question| String)` (vide = rien). `reg.api(nom, f)` -> `|methode, donnees| Ok(json)` ou `Err(msg)`.
- `intercepteur`, `fin_conversation`, `apres_echange`, `cacher_a_ia(nom)`, `tache(f)` : mêmes noms.
- `Resultat(dire, ok=, confirmer=, annuler=, pour_ia=, images=)` -> `Resultat::dire(..)`, `::echec(..)`,
  `::question(question, si_non, || Resultat)`, `.avec_pour_ia(..)`, `.avec_images(..)`.
- Un outil qui panique ou qui manque un paramètre `requis` répond comme en Python (pas de crash).

## ctx.* -> Ctx (`let ctx = reg.ctx();` puis `move` dans les closures)
- `ctx.cfg["a"]["b"]` -> `ctx.cfg_txt/cfg_num/cfg_oui("a","b")`, `ctx.cfg("a","b")`, `ctx.config()` (tout, en JSON).
- `ctx.etat.annoncer(t)` -> `ctx.dire(t)` ; `ctx.etat.micro/selection/etat/quitter` -> `ctx.hote().micro()/definir_micro/selection()/etat()/quitter()`.
- `ctx.pont.commande(d, delai=)` -> `ctx.extension(d, Duration)` ; `ctx.pont.connecte` -> `ctx.pont().connecte()` ; `abonner(type, f)` -> `ctx.pont().abonner(type, |ev| ..)`.
- `ctx.givre.*` (barre 47802) -> `ctx.barre().get("/etat")`, `.post("/minuteur", &json)`, `.notif(titre, texte, source)`, `.disponible()`.
- `Stockage("nom", defaut)` -> `ctx.stockage("nom", json!([]))` puis `.avec(|v| ...)` (enregistre après la closure ; pas réentrant).
- `RACINE` -> `ctx.dossier_jarvis()` ; `DONNEES` (%APPDATA%\Jarvis) -> `ctx.dossier_donnees()` ; `log.info` -> `ctx.info/avert/erreur`.
- Utilitaires : `normaliser`, `sans_accents`, `masquer_codes`, `temps::maintenant()` (heure locale). `nombre()` / `duree_en_secondes()` ne sont pas encore portés : mets-les dans ton crate.

## Tâche de fond (`reg.tache`)
`reg.tache(move |ctx| loop { std::thread::sleep(..); ... })` : lancée dans un fil à part au démarrage. Pas de fin propre : teste
`ctx.hote().etat()` ou un drapeau si besoin. Un panic est journalisé, la tâche s'arrête.

## Appeler un outil de la barre (pouvoirs.rs, ex. pc_rust.py)
`ctx.barre().post_delai("/outil", &json!({"nom": n, "args": a}), Duration::from_secs(330))` -> `{ok, dire, pour_ia, confirmer?}` ;
si `confirmer` : `Resultat::question(dire, "D'accord, je ne touche à rien.", move || POST "/outil/confirmer" {"id", "oui": true})`.
Liste : `ctx.barre().get("/outils")`. Barre absente : `None` -> réponds « La barre de Jarvis ne répond pas. ».

## Tester un module seul
`let mut reg = Registre::new(Ctx::pour_tests()); MonModule.installer(&mut reg);` puis `reg.executer("outil", json!({..}))`,
`reg.avant("texte")`, `reg.json_resultat(..)`. `Ctx::nouveau(config_json, dossier, donnees_tmp, Arc::new(HoteMuet::default()), Arc::new(Pont::new()))`
pour une config/un dossier de données précis (`HoteMuet.dit` garde les phrases dites). `Ctx::pour_tests().simule()` : les outils ne s'exécutent pas.

## Vérifier que les schémas sont identiques au Python
1. `python main.py --service --modules --inactif 0 --port 47820` (venv de Jarvis), puis
   `curl -X POST localhost:47820/cerveau/outils -d "{}"`.
2. Colle le schéma de chaque outil porté dans un test : `assert_eq!(reg.schemas()[i], json!({...}))` (ordre des propriétés compris).
3. Pareil pour les règles : `reg.avant("phrase")` doit donner les mêmes `appels` que `POST /cerveau/avant`.
Quand ton module est installé en Rust, ses outils remplacent ceux du Python (Rust gagne les doublons) : `/cerveau/outils` doit rester identique.

## regex-lite : pièges
Pas de lookahead/lookbehind `(?=)(?<!)`, pas de références arrière, pas de `\b` Unicode (le texte est déjà normalisé en ASCII).
Groupe nommé : `(?P<n>..)` ; `m["n"]` panique s'il n'a pas participé -> `m.name("n").map(|g| g.as_str())`.
Réécrire un lookaround : capture le contexte puis vérifie à la main. `(?<!\d)\d{4,8}(?!\d)` -> `\d{4,8}` avec `find_at`, puis teste
l'octet avant/après (voir `masquer_codes` dans `src\texte.rs`). `foo(?!bar)` -> `foo(\w*)` et refuse si le groupe vaut `bar`.
Le motif est précédé de `(?i)` ; ne mets pas `re.IGNORECASE` ni `re.VERBOSE` (pas de `(?x)` multi-ligne sans le dire).
