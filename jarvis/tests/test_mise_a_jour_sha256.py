"""Mise à jour : l'installeur n'est lancé que si son SHA256 correspond à celui publié avec la Release."""
import hashlib
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import pytest  # noqa: E402

from core import mise_a_jour as maj  # noqa: E402

CONTENU = b"MZ faux installeur"
BON = hashlib.sha256(CONTENU).hexdigest()


class Etat:
    def __init__(self):
        self.dit = []

    def annoncer(self, texte):
        self.dit.append(texte)


class Reponse:
    def __init__(self, contenu=b"", code=200):
        self.content, self.status_code = contenu, code
        self.text = contenu.decode("utf-8", "replace")

    def raise_for_status(self):
        pass

    def iter_content(self, n):
        yield self.content

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False


@pytest.fixture
def monde(monkeypatch, tmp_path):
    lances = []
    monkeypatch.setattr(maj.tempfile, "gettempdir", lambda: str(tmp_path))
    monkeypatch.setattr(maj.time, "sleep", lambda s: None)
    monkeypatch.setattr(maj.subprocess, "Popen", lambda *a, **k: lances.append(a[0]))
    monkeypatch.setattr(maj.requests, "get", lambda url, **k: Reponse(CONTENU))
    return lances


def info(sha):
    return {"version": "9.9.9", "url": "https://x/Installer-Jarvis.exe", "sha256": sha}


def test_bon_hash_lance_l_installeur(monde, tmp_path):
    e = Etat()
    maj.appliquer(info(BON.upper()), e)                    # la casse de l'empreinte publiée n'a pas d'importance
    assert len(monde) == 1 and "nouvelle version" in e.dit[0]


@pytest.mark.parametrize("sha", ["", None, "pas un hash", "abc123"])
def test_hash_absent_refuse_sans_telecharger(monde, monkeypatch, sha):
    monkeypatch.setattr(maj.requests, "get", lambda *a, **k: pytest.fail("rien ne doit être téléchargé"))
    e = Etat()
    with pytest.raises(maj.InstalleurRefuse):
        maj.appliquer(info(sha), e)
    assert not monde and "empreinte" in e.dit[0] and "SHA256" in e.dit[0]


def test_hash_different_refuse_et_supprime(monde, tmp_path):
    e = Etat()
    with pytest.raises(maj.InstalleurRefuse):
        maj.appliquer(info(hashlib.sha256(b"autre chose").hexdigest()), e)
    assert not monde and "ne correspond pas" in e.dit[0]
    assert not (tmp_path / "Installer-Jarvis-9.9.9.exe").exists(), "le fichier suspect est supprimé"


def test_lecture_de_l_empreinte_publiee():
    assert maj.lire_empreinte(f"{BON}  Installer-Jarvis.exe\n") == BON
    assert maj.lire_empreinte(f"SHA256 hash of file:\n{BON.upper()}\n") == BON
    assert maj.lire_empreinte("rien") == "" and maj.lire_empreinte("") == ""
    assert maj.lire_empreinte("a" * 63) == "" and maj.lire_empreinte("a" * 65) == ""


def test_release_sans_et_avec_empreinte(monkeypatch):
    def release(assets):
        class R:
            status_code = 200

            def json(self):
                return {"tag_name": "v9.9.9", "assets": assets}
        return R()
    exe = {"name": "Installer-Jarvis.exe", "browser_download_url": "https://x/exe"}
    sha = {"name": "Installer-Jarvis.exe.sha256", "browser_download_url": "https://x/sha"}
    appels = []

    def faux_get(url, **k):
        appels.append(url)
        if url.endswith("/sha"):
            return Reponse(f"{BON}  Installer-Jarvis.exe\n".encode())
        return release([exe, sha])
    monkeypatch.setattr(maj.requests, "get", faux_get)
    assert maj.derniere_version("moi/jarvis") == {"version": "9.9.9", "url": "https://x/exe", "sha256": BON}
    monkeypatch.setattr(maj.requests, "get", lambda url, **k: release([exe]))
    assert maj.derniere_version("moi/jarvis")["sha256"] == ""
