"""Un avertissement qui ne se répète pas : pour les erreurs dans les rappels audio, appelés des dizaines de fois par seconde
(sans ça, une panne remplirait le journal en quelques secondes)."""
import time

_dernier: dict[str, float] = {}


def avertir(log, cle: str, message: str, *args, delai: float = 30.0) -> bool:
    """Journalise l'exception en cours (avec sa trace) au plus une fois toutes les `delai` secondes pour cette `cle`.
    À appeler dans un `except`. Renvoie True si la ligne a été écrite."""
    maintenant = time.monotonic()
    if maintenant - _dernier.get(cle, -1e9) < delai:
        return False
    _dernier[cle] = maintenant
    log.warning(message, *args, exc_info=True)
    return True
