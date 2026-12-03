"""Extinction du PC : délai de 30 s, « annule l'extinction » (shutdown /a), jamais bloqué par la garde."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import pytest  # noqa: E402

from modules import Registre, normaliser, pc, securite  # noqa: E402


class Ctx:
    cfg = {}


@pytest.fixture
def reg(monkeypatch):
    lances = []

    class Fini:
        returncode = 0

    monkeypatch.setattr(pc.subprocess, "Popen", lambda cmd, **k: lances.append(cmd))
    monkeypatch.setattr(pc.subprocess, "run", lambda cmd, **k: lances.append(cmd) or Fini())
    r = Registre(Ctx())
    pc.installer(Ctx(), r)
    r.lances = lances
    return r


def test_extinction_demande_confirmation_puis_delai_de_30_s(reg):
    q = reg.executer("action_pc", {"action": "eteindre"})
    assert q.confirmer and "30 secondes" in q.dire and not reg.lances, "rien ne part avant le oui"
    r = q.confirmer()
    assert reg.lances == [["shutdown", "/s", "/t", "30"]]
    assert "annule l'extinction" in r.dire


def test_redemarrage_meme_delai(reg):
    reg.executer("action_pc", {"action": "redemarrer"}).confirmer()
    assert reg.lances == [["shutdown", "/r", "/t", "30"]]


def test_annule_l_extinction(reg):
    r = reg.executer("annuler_extinction", {})
    assert r.ok and "annule" in r.dire.lower() and reg.lances == [["shutdown", "/a"]]
    for phrase in ["annule l'extinction", "Annule l'extinction du PC", "annule le redémarrage", "arrête l'extinction"]:
        regle = next(x for x in reg.regles if x.motif.search(normaliser(phrase)))
        assert regle.fonction(regle.motif.search(normaliser(phrase)), phrase) == [("annuler_extinction", {})], phrase
    for phrase in ["annule l'alarme", "éteins le pc"]:
        assert not any(x.motif.search(normaliser(phrase)) for x in reg.regles), phrase


def test_rien_a_annuler(reg, monkeypatch):
    class Echec:
        returncode = 1116

    monkeypatch.setattr(pc.subprocess, "run", lambda cmd, **k: Echec())
    r = reg.executer("annuler_extinction", {})
    assert not r.ok and "aucune extinction" in r.dire


def test_annulation_jamais_bloquee_par_la_garde():
    assert securite.est_annulation_extinction("annuler_extinction")
    assert securite.est_annulation_extinction("alimentation_pc", {"action": "annuler"})
    assert not securite.est_annulation_extinction("alimentation_pc", {"action": "eteindre"})
