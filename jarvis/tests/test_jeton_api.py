"""API locale (core/serveur.py) : sans jeton X-Jarvis-Jeton -> 401, avec le bon jeton -> OK. Le filtre Origin reste.

Le vrai Serveur tourne sur un port libre ; le fichier du jeton est dans un dossier temporaire (JARVIS_JETON_FICHIER).
"""
import os
import socket
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import requests  # noqa: E402

from core import jeton  # noqa: E402
from core.etat import Etat  # noqa: E402
from core.pont import Pont  # noqa: E402
from core.serveur import Serveur  # noqa: E402


def _port_libre() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def _demarrer(dossier: str):
    os.environ["JARVIS_JETON_FICHIER"] = str(Path(dossier) / "Jarvis" / "jeton-api")
    port = _port_libre()
    serveur = Serveur(port, Etat(), Pont(), lambda: None, lambda: False)
    assert serveur.demarrer()
    return f"http://127.0.0.1:{port}"


def test_sans_jeton_401_avec_jeton_ok():
    with tempfile.TemporaryDirectory() as d:
        url = _demarrer(d)
        secret = jeton.lire()
        assert len(secret) >= 43                                   # token_urlsafe(32)
        assert requests.get(f"{url}/etat", timeout=5).status_code == 401
        assert requests.post(f"{url}/dire", json={"texte": "x"}, timeout=5).status_code == 401
        assert requests.post(f"{url}/quitter", timeout=5).status_code == 401
        faux = {jeton.ENTETE: secret[:-1] + ("A" if secret[-1] != "A" else "B")}
        assert requests.get(f"{url}/etat", headers=faux, timeout=5).status_code == 401
        r = requests.get(f"{url}/etat", headers={jeton.ENTETE: secret}, timeout=5)
        assert r.status_code == 200 and r.json()["ok"] is True


def test_le_jeton_est_stable_et_le_filtre_origin_reste():
    with tempfile.TemporaryDirectory() as d:
        url = _demarrer(d)
        secret = jeton.lire()
        assert jeton.lire_ou_creer() == secret                     # relu, pas recréé
        bon = {jeton.ENTETE: secret}
        r = requests.get(f"{url}/etat", headers={**bon, "Origin": "https://exemple.org"}, timeout=5)
        assert r.status_code == 403                                # bon jeton mais page web : refusé


def test_verifier_sans_fichier_refuse_tout():
    with tempfile.TemporaryDirectory() as d:
        os.environ["JARVIS_JETON_FICHIER"] = str(Path(d) / "absent")
        assert jeton.verifier("n'importe quoi") is False
        assert jeton.verifier(None) is False
        assert jeton.entetes() == {}


if __name__ == "__main__":                                         # lancement sans pytest
    for nom, f in list(globals().items()):
        if nom.startswith("test_"):
            f()
            print("ok", nom)
