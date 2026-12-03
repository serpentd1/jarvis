"""Un fil dédié aux objets COM (pycaw : volume de Windows et des applis).

Pourquoi : un objet COM créé dans un fil « appartient » à ce fil (comtypes = appartement STA). L'utiliser, ou le libérer,
depuis un autre fil donne l'erreur 0x8001010e (RPC_E_WRONG_THREAD). Avant, chaque appel faisait CoInitialize puis
CoUninitialize dans SON fil, et les objets étaient libérés plus tard par le ramasse-miettes… dans n'importe quel fil
(la voix, l'API, la musique appellent le volume en même temps).
Maintenant : TOUS les appels COM passent par ce seul fil, qui fait CoInitialize une fois, crée et utilise ses objets, et
force leur libération (gc.collect) à la fin de chaque travail, toujours dans ce même fil."""
import gc
import logging
import queue
import threading
from concurrent.futures import Future

log = logging.getLogger("com")

_file: "queue.Queue | None" = None
_verrou = threading.Lock()
_fil: threading.Thread | None = None


def _initialiser_com():
    import comtypes
    comtypes.CoInitialize()


def _boucle(file: "queue.Queue", initialiser):
    try:
        initialiser()
    except Exception:  # noqa: BLE001
        log.exception("COM : initialisation impossible dans le fil dédié")
    while True:
        travail = file.get()
        if travail is None:
            return
        futur, fonction, args, kwargs = travail
        if not futur.set_running_or_notify_cancel():
            continue
        try:
            futur.set_result(fonction(*args, **kwargs))
        except BaseException as e:  # noqa: BLE001 - l'erreur est renvoyée à l'appelant
            futur.set_exception(e)
        finally:
            gc.collect()        # les objets COM du travail sont libérés ICI, dans le fil qui les a créés


def executer_com(fonction, *args, delai: float = 15.0, **kwargs):
    """Exécute `fonction` dans le fil COM dédié et renvoie son résultat (ou relève son exception)."""
    global _file, _fil
    with _verrou:
        if _fil is None or not _fil.is_alive():
            _file = queue.Queue()
            _fil = threading.Thread(target=_boucle, args=(_file, _initialiser_com), daemon=True, name="com")
            _fil.start()
        file = _file
    if threading.current_thread() is _fil:      # déjà dans le fil COM (appel imbriqué) : on exécute directement
        return fonction(*args, **kwargs)
    futur: Future = Future()
    file.put((futur, fonction, args, kwargs))
    return futur.result(timeout=delai)
