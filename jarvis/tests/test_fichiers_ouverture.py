"""trouver_fichier : liste blanche d'extensions (jamais un programme ni un script, même avec un « oui »)."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import pytest  # noqa: E402

from modules import Registre  # noqa: E402
from modules import fichiers  # noqa: E402


class Ctx:
    def __init__(self, dossier):
        self.cfg = {"fichiers": {"dossiers": [str(dossier)], "profondeur": 3}}


def _outil(dossier):
    ctx = Ctx(dossier)
    reg = Registre(ctx)
    fichiers.installer(ctx, reg)
    return reg.outils["trouver_fichier"].fonction


@pytest.fixture
def ouvertures(monkeypatch):
    liste = []
    monkeypatch.setattr(fichiers.os, "startfile", lambda p: liste.append(p), raising=False)
    return liste


@pytest.mark.parametrize("nom", ["exposeperil.exe", "exposeperil.bat", "exposeperil.cmd", "exposeperil.ps1",
                                 "exposeperil.vbs", "exposeperil.js", "exposeperil.msi", "exposeperil.lnk",
                                 "exposeperil.scr", "exposeperil.pdf.exe", "exposeperil.jse", "exposeperil.hta",
                                 "exposeperil.py", "exposeperil"])
def test_programmes_refuses(tmp_path, ouvertures, nom):
    (tmp_path / nom).write_text("x")
    f = _outil(tmp_path)
    r = f("exposeperil", ouvrir=True)
    assert not r.ok and "n'ouvre pas" in r.dire and not ouvertures
    # sans « ouvrir » : pas même de question, donc aucune ouverture possible avec un « oui »
    r = f("exposeperil")
    assert not r.ok and r.confirmer is None and not ouvertures


@pytest.mark.parametrize("nom", ["exposesafe.pdf", "exposesafe.DOCX", "exposesafe.txt", "exposesafe.png", "exposesafe.jpg",
                                 "exposesafe.mp3", "exposesafe.mp4"])
def test_documents_autorises(tmp_path, ouvertures, nom):
    (tmp_path / nom).write_text("x")
    f = _outil(tmp_path)
    r = f("exposesafe", ouvrir=True)
    assert r.ok and len(ouvertures) == 1
    r = f("exposesafe")                                   # avec question : le « oui » ouvre
    assert r.confirmer is not None
    r.confirmer()
    assert len(ouvertures) == 2


def test_liste_ne_contient_aucun_programme():
    for ext in (".exe", ".bat", ".cmd", ".ps1", ".vbs", ".js", ".msi", ".lnk", ".scr", ".com", ".hta", ".reg", ".jar"):
        assert ext not in fichiers.EXTENSIONS_OUVRABLES
