"""Lecture de config.toml et chemins du projet."""
import logging
import os
import tomllib
from pathlib import Path

log = logging.getLogger("config")

RACINE = Path(__file__).resolve().parent.parent
MODELES = RACINE / "modeles"
FICHIER_CONFIG = Path(os.environ.get("JARVIS_CONFIG") or RACINE / "config.toml")   # JARVIS_CONFIG : pour les tests
DONNEES = Path(os.environ.get("APPDATA", RACINE)) / "Jarvis"

DEFAUTS = {
    "general": {"nom": "Jarvis", "phrase_demarrage": "Jarvis est prêt.", "lancer_givre": True,
                "givre_exe": "", "givre_arguments": ""},
    "micro": {"appareil": "", "seuil_activation": 0.5, "silence_fin": 0.6, "duree_max": 20,
              "attente_debut": 6, "conversation": 5, "conversation_continue": True, "fin_conversation": 60,
              "volume_conversation": 350, "ding": True, "interrompre": True, "couper_en_parlant": True,
              "mots_pour_couper": 2, "baisser_le_son": True},
    "transcription": {"modele": "large-v3-turbo", "appareil": "auto", "precision": "int8_float16",
                      "mots": "Jarvis, Pronote"},
    # sortie : le haut-parleur de Jarvis seulement (un morceau de son nom, ex. "JBL" ; vide = sortie de Windows)
    "voix": {"voix": "denise", "modele": "", "lenteur": 1.0, "volume": 1.0, "sortie": ""},
    # delai_sortie_ms : retard de l'enceinte pour l'anti-écho (0 = automatique : 200 ms en Bluetooth, sinon 0)
    "conversation": {"modele": "nvidia/nemotron-3.5-super-vl-120b-a12b", "mode_casque": False, "couper_apres": 0.3,
                     "seuil_voix_pendant": 0.85, "delai_sortie_ms": 0, "journal_latence": True,
                     "enregistrer_derniere_phrase": False},
    # L'IA se choisit maintenant dans les réglages de la barre (clic droit, Paramètres, IA) : LM Studio sur le PC
    # d'abord (gratuit), ou une clé d'API gratuite ou payante. ollama_url et modele ne servent plus qu'au
    # cerveau de secours, si la barre est absente.
    "cerveau": {"ollama_url": "http://127.0.0.1:11434", "modele": "qwen3.5:4b", "modele_rapide": "", "historique": 3,
                "contexte": 8192, "garder_en_memoire": "30m", "temperature": 0.4},
    "givre": {"url": "http://127.0.0.1:47802"},          # la barre de Jarvis (JarvisBarre.exe), pas Givre
    "serveur": {"port": 47801, "port_voix": 47804, "port_modules": 47803},   # port_voix : ancien relais, plus utilisé ; port_modules : Python de secours
    "annonces": {"actif": True, "pronote": True, "mail": True, "discord": True, "minuteur": True,
                 "telephone": True, "telephone_applis": False, "ne_pas_deranger": "", "lire_reponses_ile": False},
    "discord": {"confirmer_avant_envoi": True, "memoire": 30},
    "meteo": {"ville": ""},
    "deezer": {"utilisateur": ""},
    "mise_a_jour": {"auto": True, "depot": "", "verifier_toutes_les_heures": 6},
    "applis": {},
    "sites": {},
    # « trouve mon exposé d'histoire » : Jarvis ne cherche QUE dans ces dossiers (noms connus ou chemins complets)
    "fichiers": {"dossiers": ["bureau", "documents", "telechargements", "images"], "profondeur": 6},
    # mode concentration : durée par défaut (minutes) et ce qu'il ferme
    "concentration": {"minutes": 25, "fermer_sites": ["youtube", "discord", "tiktok", "instagram", "netflix", "twitch"],
                      "fermer_applis": ["discord"]},
}


def ecrire_valeur(section: str, cle: str, valeur):
    """Change une valeur dans config.toml (texte, nombre ou oui/non) en gardant les commentaires."""
    import re
    from . import atomique
    with atomique.verrou(FICHIER_CONFIG):         # lire, changer, écrire : un seul écrivain à la fois (ce Python et JarvisVoix)
        _ecrire_valeur(re, section, cle, valeur)


def _ecrire_valeur(re, section: str, cle: str, valeur):
    from . import atomique
    lignes = FICHIER_CONFIG.read_text(encoding="utf-8").splitlines()
    if isinstance(valeur, bool):
        litteral = "true" if valeur else "false"
    elif isinstance(valeur, (int, float)):
        litteral = repr(valeur)
    else:
        litteral = '"' + str(valeur).replace("\\", "\\\\").replace('"', '\\"') + '"'
    nouvelle = f"{cle} = {litteral}"
    debut = fin = None
    for i, ligne in enumerate(lignes):
        s = ligne.strip()
        if s.startswith("["):
            if debut is not None and fin is None:
                fin = i
            if s == f"[{section}]":
                debut = i
    if debut is None:
        lignes += ["", f"[{section}]", nouvelle]
    else:
        for i in range(debut + 1, fin if fin is not None else len(lignes)):
            if re.match(rf"{re.escape(cle)}\s*=", lignes[i].strip()):
                lignes[i] = nouvelle
                break
        else:
            lignes.insert(debut + 1, nouvelle)
    atomique.ecrire_atomique(FICHIER_CONFIG, "\n".join(lignes) + "\n", verrouiller=False)


def charger() -> dict:
    """Renvoie la config : les valeurs de config.toml, complétées par les défauts."""
    lu = {}
    # Pas encore de réglages (dépôt tout juste copié) : on part des réglages par défaut, publiés sur GitHub.
    # config.toml, lui, reste sur ce PC (il contient tes réglages perso : contacts, ville…).
    defaut = RACINE / "config.defaut.toml"
    if not FICHIER_CONFIG.exists() and defaut.exists():
        try:
            from . import atomique
            atomique.ecrire_atomique(FICHIER_CONFIG, defaut.read_bytes())
        except OSError as e:
            log.warning("config.toml par défaut non copié : %s", e, exc_info=True)
    if FICHIER_CONFIG.exists():
        with open(FICHIER_CONFIG, "rb") as f:
            lu = tomllib.load(f)
    return {section: {**valeurs, **lu.get(section, {})} for section, valeurs in DEFAUTS.items()}


PROMPT = RACINE / "prompt-systeme.txt"
PROMPT_DEFAUT = RACINE / "prompt-systeme.defaut.txt"


def prompt_systeme() -> str:
    """Le prompt système de l'IA (prompt-systeme.txt, modifiable ; relu à chaque question).
    Les lignes qui commencent par # sont des commentaires. Fichier absent : copié depuis prompt-systeme.defaut.txt."""
    try:
        if not PROMPT.is_file() and PROMPT_DEFAUT.is_file():
            PROMPT.write_text(PROMPT_DEFAUT.read_text(encoding="utf-8"), encoding="utf-8")
        lignes = PROMPT.read_text(encoding="utf-8").splitlines()
    except OSError:
        return ""
    return "\n".join(l for l in lignes if not l.lstrip().startswith("#")).strip()
