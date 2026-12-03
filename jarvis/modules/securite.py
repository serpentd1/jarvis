"""Sécurité du cerveau : contenu non fiable (mails, web, Discord, notifications) et outils sensibles.

Mêmes listes que registre/src/securite.rs (utilisé par la barre). Un tour est « non fiable » quand du contenu venu de
l'extérieur est dans le contexte ou l'historique : les outils sensibles demandent alors un « oui » à voix haute.
"""
import re
import secrets

OUTILS_SENSIBLES = frozenset({
    "whatsapp_envoyer", "repondre_telephone", "appeler_telephone", "appeler_whatsapp_pc", "message_vers_telephone",
    "repondre_discord", "appeler_discord", "supprimer", "ouvrir_fichier", "trouver_fichier", "lancer_programme",
    "executer_powershell", "fermer_processus", "alimentation_pc", "action_pc", "verrouiller_pc", "appuyer_touches",
    "taper_texte", "cliquer_sur", "action_ecran", "deplacer", "modifier_fichier_ia", "remplacer_dans_fichier",
    "creer_page_web", "modifier_page_web", "installer_extension_chrome"})
OUTILS_IRREVERSIBLES = frozenset({
    "whatsapp_envoyer", "repondre_telephone", "message_vers_telephone", "repondre_discord", "supprimer",
    "executer_powershell", "alimentation_pc", "action_pc", "appeler_telephone", "appeler_whatsapp_pc",
    "appeler_discord"})
SOURCES_INTERACTIVES = ("voix", "ile", "texte", "telephone", "")
_BALISE = re.compile(r"</?\s*non_fiable[^>]*>?", re.I)


def non_fiable(source: str, texte: str) -> str:
    """Enferme un texte venu de l'extérieur dans <non_fiable> ; les balises qu'il contiendrait sont retirées."""
    return f'<non_fiable source="{source}">{_BALISE.sub("", str(texte))}</non_fiable>'


def contient_non_fiable(texte) -> bool:
    return "<non_fiable" in str(texte or "")


def resume_appel(nom: str, args: dict) -> str:
    valeurs = [str(v).strip()[:80] for v in (args or {}).values() if isinstance(v, str) and v.strip()]
    base = nom.replace("_", " ")
    return f"{base} : {', '.join(valeurs)}" if valeurs else base


# ── confirmations : « oui » explicite, id aléatoire à usage unique, 30 s ─────────────────────────────────────────
CONFIRMATION_DELAI = 30.0          # secondes ; passé ce délai, c'est un refus (même valeur que le Rust)
_APRES_OUI = ("vas y", "je confirme", "confirme", "fais le", "fais la", "envoie", "envoie le", "envoie la", "c'est bon",
              "vas y confirme", "vas y fais le", "vas y envoie")
OUI = re.compile(r"^(?:oui(?: (?:" + "|".join(_APRES_OUI) + r"))?|(?:je )?confirme(?: vas y)?)(?: stp| s'il te plait)?$")


def est_oui_explicite(n: str) -> bool:
    """Un « oui » explicite et seulement lui (« oui », « oui vas-y », « confirme »). « d'accord », « ok », un autre
    sujet ou le silence sont des refus. `n` : texte normalisé."""
    return bool(OUI.match(" ".join(str(n).split())))


def id_aleatoire() -> int:
    """Identifiant imprévisible (entre 2^40 et 2^52, sans perte dans le JSON) d'une question de confirmation."""
    return secrets.randbits(52) | (1 << 40)


def est_annulation_extinction(nom: str, args: dict | None = None) -> bool:
    """Annuler une extinction en cours n'est jamais dangereux : ni confirmation, ni refus, même en tour non fiable."""
    return nom == "annuler_extinction" or (
        nom in ("alimentation_pc", "action_pc") and str((args or {}).get("action", "")).strip().lower() == "annuler")
