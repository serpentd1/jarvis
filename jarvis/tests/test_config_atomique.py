"""Écriture atomique de config.toml : threads, processus, panne en cours d'écriture."""
import os
import subprocess
import sys
import threading
import tomllib
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from core import atomique, config  # noqa: E402

BASE = "# réglages\n[micro]\n# seuil\nseuil_activation = 0.5\n\n[voix]\nvoix = \"denise\"\n"


@pytest.fixture
def fichier(tmp_path, monkeypatch):
    f = tmp_path / "config.toml"
    f.write_text(BASE, encoding="utf-8")
    monkeypatch.setattr(config, "FICHIER_CONFIG", f)
    return f


def _dossier_propre(f: Path):
    return sorted(p.name for p in f.parent.iterdir()) == ["config.toml"]          # ni .tmp ni .verrou


def test_ecrire_valeur_garde_les_commentaires(fichier):
    config.ecrire_valeur("micro", "seuil_activation", 0.7)
    t = fichier.read_text(encoding="utf-8")
    assert "# seuil" in t and "# réglages" in t and tomllib.loads(t)["micro"]["seuil_activation"] == 0.7
    assert _dossier_propre(fichier)


def test_panne_pendant_l_ecriture_laisse_l_ancien_fichier(fichier, monkeypatch):
    def casse(*a, **k):
        raise OSError("disque plein")
    monkeypatch.setattr(atomique.os, "replace", casse)
    with pytest.raises(OSError):
        config.ecrire_valeur("micro", "seuil_activation", 0.9)
    assert fichier.read_text(encoding="utf-8") == BASE
    assert _dossier_propre(fichier)


def test_ecritures_en_meme_temps_dans_des_threads(fichier):
    erreurs = []

    def ecrire(i):
        try:
            config.ecrire_valeur("test", f"cle{i}", i)
        except Exception as e:  # noqa: BLE001
            erreurs.append(e)

    fils = [threading.Thread(target=ecrire, args=(i,)) for i in range(25)]
    [t.start() for t in fils]
    [t.join() for t in fils]
    assert not erreurs
    lu = tomllib.loads(fichier.read_text(encoding="utf-8"))
    assert lu["test"] == {f"cle{i}": i for i in range(25)}          # aucun changement perdu
    assert _dossier_propre(fichier)


def test_ecritures_en_meme_temps_dans_des_processus(fichier):
    code = ("import sys; sys.path.insert(0, sys.argv[1]); from core import config\n"
            "for i in range(8): config.ecrire_valeur('p' + sys.argv[2], 'k%d' % i, i)")
    racine = str(Path(__file__).resolve().parent.parent)
    env = {**os.environ, "JARVIS_CONFIG": str(fichier)}
    procs = [subprocess.Popen([sys.executable, "-c", code, racine, str(n)], env=env) for n in range(4)]
    assert [p.wait(timeout=60) for p in procs] == [0, 0, 0, 0]
    lu = tomllib.loads(fichier.read_text(encoding="utf-8"))
    for n in range(4):
        assert lu[f"p{n}"] == {f"k{i}": i for i in range(8)}
    assert lu["voix"]["voix"] == "denise" and _dossier_propre(fichier)


def test_verrou_perime_est_repris(fichier):
    (fichier.parent / "config.toml.verrou").write_text("99999")
    vieux = os.stat(fichier).st_mtime - 3600
    os.utime(fichier.parent / "config.toml.verrou", (vieux, vieux))
    config.ecrire_valeur("micro", "ding", True)
    assert tomllib.loads(fichier.read_text(encoding="utf-8"))["micro"]["ding"] is True
    assert _dossier_propre(fichier)


def test_verrou_pris_ne_bloque_pas_pour_toujours(fichier, monkeypatch):
    monkeypatch.setattr(atomique, "ATTENTE_MAX", 0.2)
    (fichier.parent / "config.toml.verrou").write_text("1")         # pris, et récent
    config.ecrire_valeur("micro", "ding", False)
    assert tomllib.loads(fichier.read_text(encoding="utf-8"))["micro"]["ding"] is False
