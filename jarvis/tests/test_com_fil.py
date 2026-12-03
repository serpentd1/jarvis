"""Tout appel COM passe par UN fil dédié : jamais d'objet COM utilisé ou libéré depuis un autre fil (0x8001010e)."""
import gc
import sys
import threading
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from modules import com_fil  # noqa: E402


@pytest.fixture(autouse=True)
def faux_com(monkeypatch):
    """Pas de vrai COM dans les tests : on note seulement dans quel fil l'initialisation et les travaux ont lieu."""
    com_fil._fil = None
    journal = {"init": []}
    monkeypatch.setattr(com_fil, "_initialiser_com", lambda: journal["init"].append(threading.get_ident()))
    yield journal
    if com_fil._file is not None:
        com_fil._file.put(None)
    com_fil._fil = None


def test_tous_les_appels_dans_le_meme_fil_dedie(faux_com):
    ids = []
    appelants = []

    def appel():
        appelants.append(threading.get_ident())
        ids.append(com_fil.executer_com(threading.get_ident))

    fils = [threading.Thread(target=appel) for _ in range(8)]       # la voix, l'API, la musique… en même temps
    [f.start() for f in fils]
    [f.join() for f in fils]
    assert len(set(ids)) == 1, "un seul fil COM pour tous les appelants"
    assert ids[0] not in appelants and faux_com["init"] == [ids[0]], "initialisé une fois, dans ce fil"


def test_exception_renvoyee_et_fil_toujours_vivant():
    def casse():
        raise ValueError("boum")
    with pytest.raises(ValueError, match="boum"):
        com_fil.executer_com(casse)
    assert com_fil.executer_com(lambda: 42) == 42


def test_objets_liberes_dans_le_fil_com():
    liberes = []

    class Objet:                              # comme un pointeur COM : sa libération doit se faire dans le fil du travail
        def __del__(self):
            liberes.append(threading.get_ident())

    def travail():
        o = Objet()
        o.moi = o                             # cycle : seul gc.collect() le libère (comme un pointeur comtypes)
        return threading.get_ident()

    fil_com = com_fil.executer_com(travail)
    gc.disable()
    try:
        com_fil.executer_com(lambda: None)
        time.sleep(0.05)
    finally:
        gc.enable()
    assert liberes == [fil_com], "libéré dans le fil COM, pas dans celui de l'appelant"


def test_appel_imbrique_ne_se_bloque_pas():
    assert com_fil.executer_com(lambda: com_fil.executer_com(lambda: "ok")) == "ok"


def test_volume_passe_par_le_fil_com(monkeypatch):
    from modules import medias
    vus = []
    monkeypatch.setattr(medias, "_volume_windows", lambda a, v=None: vus.append(threading.get_ident()) or "ok")
    assert medias.volume_windows("niveau") == "ok"
    assert vus and vus[0] != threading.get_ident()
