r"""Pilotage du clavier et de la souris : arrêt d'urgence, bandeau « Jarvis pilote », touches dangereuses.

Même protocole que registre/src/pilotage.rs (deux fichiers dans %APPDATA%\Jarvis, partagés avec la voix et la barre) :
  * « arret-urgence » : l'heure (ms) du dernier arrêt demandé (raccourci global Ctrl+Alt+Échap de la barre, « stop » dit) ;
  * « pilote »        : le battement de cœur du pilotage en cours : la barre affiche le bandeau tant qu'il est récent.
Un pilotage commence par nouvelle_session() ; chaque action appelle autoriser(), faux si un arrêt a été demandé depuis le
début de la session : on s'arrête entre deux actions.
"""
import logging
import os
import threading
import time
from pathlib import Path

log = logging.getLogger("pilotage")

RACCOURCI = "Ctrl+Alt+Échap"
BANDEAU_MS = 4000
_debut = 0
_dernier_battement = 0
_verrou = threading.Lock()


def dossier() -> Path:
    d = os.environ.get("JARVIS_PILOTAGE_DIR")
    if d:
        return Path(d)
    return Path(os.environ.get("APPDATA") or os.environ.get("TEMP") or ".") / "Jarvis"


def _ms() -> int:
    return int(time.time() * 1000)


def _lire(nom: str) -> int:
    try:
        return int((dossier() / nom).read_text().strip())
    except (OSError, ValueError):
        return 0


def _ecrire(nom: str, ms: int) -> None:
    try:
        dossier().mkdir(parents=True, exist_ok=True)
        (dossier() / nom).write_text(str(ms))
    except OSError as e:
        log.warning("fichier de pilotage non écrit (l'arrêt d'urgence pourrait ne pas voir cette session) : %s", e, exc_info=True)


def demander_arret() -> None:
    _ecrire("arret-urgence", _ms())


def nouvelle_session() -> None:
    global _debut
    _debut = _ms()
    battement()


def arret_demande() -> bool:
    return _lire("arret-urgence") > _debut


def battement() -> None:
    global _dernier_battement
    with _verrou:
        maintenant = _ms()
        if maintenant - _dernier_battement >= 500:
            _dernier_battement = maintenant
            _ecrire("pilote", maintenant)


def autoriser() -> bool:
    """À appeler avant chaque action : faux = on s'arrête (arrêt d'urgence demandé)."""
    if arret_demande():
        return False
    battement()
    return True


def en_cours() -> bool:
    return _ms() - _lire("pilote") < BANDEAU_MS


def touches_dangereuses(touches) -> bool:
    """Entrée, Alt+F4 ou Suppr : Jarvis demande confirmation avant de les envoyer."""
    n = {str(t).strip().lower() for t in touches}
    return bool(n & {"entree", "entrée", "enter", "entrer", "return", "suppr", "supprimer", "delete", "del"}) \
        or ({"alt", "f4"} <= n)


def texte_dangereux(texte: str) -> bool:
    return "\n" in texte or "\r" in texte
