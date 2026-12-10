# 50 améliorations de Jarvis (par priorité décroissante)

Validées par l'utilisateur le 2026-12-10. Le n°1 est en cours, les autres suivront.

1. **Portage des modules Python vers Rust** (rappels, minuteurs, routines, annonces, Pronote, mails, Discord, WhatsApp, téléphone, imprimante 3D) — EN COURS : `minuteur.rs` fait.
2. Supprimer le moteur vocal Python de secours (tout en JarvisVoix Rust).
3. Unifier les processus (Jarvis.exe + JarvisVoix + JarvisBarre).
4. Tests E2E bout-en-bout (wake word → STT → cerveau → outil → TTS).
5. Gestion d'erreurs unifiée (ErreurJarvis commun, retry, journal JSONL).
6. Configuration TOML unique partagée.
7. API Studio versionnée et documentée (OpenAPI).
8. Supprimer graphify, générer la doc (cargo doc).
9. Mode portable clé USB.
10. Installateur unique signé.
11. Mise à jour différentielle + signature Ed25519.
12. Télémétrie opt-in locale.
13. Benchmarks de régression (latence, RAM).
14. Multi-utilisateurs Windows (isolation par session).
15. Accessibilité (Narrateur, navigation clavier).
16. Plugin system modules (dll ou WASM).
17. Synchro chiffrée des données entre PCs.
18. Interface de débogage intégrée dans Studio (F12).
19. Mode présentation/démo.
20. Historique vocal interrogeable.
21. Éditeur de routines visuel.
22. Plusieurs LLM en parallèle (course ou vote).
23. Cache sémantique des réponses.
24. Export/Import de config chiffré.
25. Mode enfant / contrôle parental.
26. Intégration domotique Home Assistant/Matter/Zigbee.
27. Contrôle vocal des fenêtres.
28. OCR temps réel de l'écran.
29. Traduction simultanée.
30. Mode réunion (transcription + résumé).
31. Thèmes communautaires.
32. Store de bots/agents.
33. Génération de code assistée dans Studio.
34. Mode hors-ligne total.
35. Réveil vocal progressif.
36. Journal de bord vocal.
37. Avatar animé avec lip-sync.
38. Support macOS/Linux.
39. LLM local direct llama.cpp (sans Ollama).
40. Mode développeur (REPL, hot-reload, profiler).
41. Gestionnaire de contacts unifié.
42. Analyse de ton pour adapter la voix.
43. Podcast personnel quotidien.
44. Overlay réalité augmentée.
45. Auto-amélioration (analyse de logs → PR).
46. Modèle vocal personnel (clonage local).
47. Agents autonomes longue durée.
48. Interface cerveau-ordinateur expérimentale.
49. Essaim de Jarvis multi-PC.
50. Jarvis cloud opt-in.
