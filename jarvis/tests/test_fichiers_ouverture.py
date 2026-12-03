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


@pytest.fixture
def editeur(monkeypatch):
    lances = []
    monkeypatch.setattr(fichiers.subprocess, "Popen", lambda cmd, **k: lances.append(cmd))
    return lances


@pytest.mark.parametrize("nom", ["exposeperil.exe", "exposeperil.msi", "exposeperil.lnk", "exposeperil.scr",
                                 "exposeperil.pdf.exe", "exposeperil.com", "exposeperil.dll", "exposeperil"])
def test_vrais_programmes_refuses(tmp_path, ouvertures, editeur, nom):
    (tmp_path / nom).write_text("x")
    f = _outil(tmp_path)
    r = f("exposeperil", ouvrir=True)
    assert not r.ok and "n'ouvre pas" in r.dire and not ouvertures and not editeur
    # sans « ouvrir » : pas même de question, donc aucune ouverture possible avec un « oui »
    r = f("exposeperil")
    assert not r.ok and r.confirmer is None and not ouvertures and not editeur


@pytest.mark.parametrize("nom", ["exposeperil.py", "exposeperil.ps1", "exposeperil.bat", "exposeperil.cmd", "exposeperil.js",
                                 "exposeperil.vbs", "exposeperil.json", "exposeperil.toml", "exposeperil.ini",
                                 "exposeperil.txt", "exposeperil.md"])
def test_scripts_jamais_executes_mais_ouverts_dans_l_editeur(tmp_path, ouvertures, editeur, nom):
    (tmp_path / nom).write_text("print(1)")
    f = _outil(tmp_path)
    r = f("exposeperil", ouvrir=True)
    assert r.ok and not ouvertures, "jamais os.startfile (ce serait l'exécuter)"
    assert len(editeur) == 1 and editeur[0][-1].endswith(nom)
    assert "Je l'ouvre dans l'éditeur pour que tu puisses le modifier" in r.dire
    # avec question : le « oui » ouvre l'éditeur, pas le script
    q = f("exposeperil")
    assert q.confirmer is not None
    q.confirmer()
    assert len(editeur) == 2 and not ouvertures


def test_editeur_vscode_sinon_bloc_notes(tmp_path, monkeypatch):
    p = tmp_path / "a.py"
    monkeypatch.setattr(fichiers.os, "environ", {"LOCALAPPDATA": str(tmp_path / "L"), "ProgramFiles": str(tmp_path / "P")})
    monkeypatch.setattr("shutil.which", lambda n: None)
    assert fichiers.commande_editeur(p) == ["notepad.exe", str(p)]
    code = tmp_path / "L" / "Programs" / "Microsoft VS Code" / "Code.exe"
    code.parent.mkdir(parents=True)
    code.write_text("x")
    assert fichiers.commande_editeur(p) == [str(code), str(p)]


def test_la_recherche_reste_libre(tmp_path, ouvertures, editeur):
    for nom in ("rechercheperil.exe", "rechercheperil.ps1"):
        (tmp_path / nom).write_text("x")
    r = _outil(tmp_path)("rechercheperil")
    assert "rechercheperil" in r.pour_ia and not ouvertures and not editeur   # trouvés, rien n'est ouvert


@pytest.mark.parametrize("nom", ["exposesafe.pdf", "exposesafe.DOCX", "exposesafe.png", "exposesafe.jpg",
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
        assert ext not in fichiers.EXTENSIONS_OUVRABLES      # jamais ouverts « normalement » (donc jamais exécutés)
    for ext in (".exe", ".msi", ".lnk", ".scr", ".com", ".dll", ".jar"):
        assert ext not in fichiers.EXTENSIONS_EDITEUR
