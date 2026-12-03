"""Écriture atomique d'un fichier texte + verrou (threads ET processus) : pour config.toml.

Plusieurs programmes écrivent config.toml : ce Python (core/config.py), JarvisVoix.exe (modules-donnees/src/config.rs)
et, à l'installation, l'installeur. Un écrivain qui lit, change une ligne puis réécrit tout le fichier peut effacer le
changement d'un autre qui écrit en même temps : tout le « lire, changer, écrire » est donc fait sous `verrou(chemin)`,
et l'écriture elle-même est atomique (fichier temporaire du même dossier, flush + fsync, os.replace) : un lecteur voit
toujours l'ancien fichier ou le nouveau, jamais un fichier à moitié écrit, même si le PC s'éteint au mauvais moment.

Le verrou entre processus est un fichier « <nom>.verrou » créé en exclusif (même protocole que registre/src/fichier_sur.rs :
périmé après 15 s, on attend au plus 5 s puis on continue quand même : un réglage ne bloque jamais Jarvis).
"""
import contextlib
import logging
import os
import threading
import time
from pathlib import Path

log = logging.getLogger("atomique")
_verrou_threads = threading.RLock()
ATTENTE_MAX = 5.0
PERIME_APRES = 15.0


@contextlib.contextmanager
def verrou(chemin):
    """Verrou exclusif autour de `chemin` (threads du processus, puis autres processus)."""
    chemin = Path(chemin)
    fichier = chemin.with_name(chemin.name + ".verrou")
    with _verrou_threads:
        pris = False
        debut = time.monotonic()
        while True:
            try:
                fd = os.open(fichier, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
                os.write(fd, str(os.getpid()).encode())
                os.close(fd)
                pris = True
                break
            except FileExistsError:
                try:
                    if time.time() - fichier.stat().st_mtime > PERIME_APRES:      # verrou oublié (processus mort)
                        fichier.unlink()
                        continue
                except OSError:
                    pass  # volontairement muet : le verrou a disparu entre-temps ou n'est pas lisible : on réessaie au tour suivant
                if time.monotonic() - debut > ATTENTE_MAX:
                    log.warning("verrou de %s toujours pris après %.0f s : on continue sans", chemin.name, ATTENTE_MAX)
                    break
                time.sleep(0.02)
            except OSError:                                                          # dossier absent, disque protégé…
                break
        try:
            yield
        finally:
            if pris:
                try:
                    fichier.unlink()
                except OSError:
                    pass  # volontairement muet : le verrou est déjà parti : rien à nettoyer


def ecrire_atomique(chemin, contenu, verrouiller: bool = True) -> None:
    """Écrit `contenu` (str : fins de ligne de Windows comme write_text ; ou bytes). Lève OSError si ça échoue :
    le fichier d'origine est alors intact. `verrouiller=False` : l'appelant tient déjà `verrou(chemin)`."""
    chemin = Path(chemin)
    if verrouiller:
        with verrou(chemin):
            return ecrire_atomique(chemin, contenu, verrouiller=False)
    temporaire = chemin.with_name(f".{chemin.name}.{os.getpid()}.{threading.get_ident()}.tmp")
    try:
        if isinstance(contenu, bytes):
            f = open(temporaire, "wb")
        else:
            f = open(temporaire, "w", encoding="utf-8")
        with f:
            f.write(contenu)
            f.flush()
            os.fsync(f.fileno())
        os.replace(temporaire, chemin)
    finally:
        try:
            temporaire.unlink()
        except OSError:
            pass  # volontairement muet : nettoyage du fichier temporaire : s'il reste, il sera écrasé la prochaine fois
