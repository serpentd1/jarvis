"""La boucle principale de main.py : une erreur dans un tour est journalisée puis la boucle reprend, sans rien recharger."""
import logging
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import main  # noqa: E402
from core.etat import Etat  # noqa: E402


class _Voix:
    pass


def _jarvis(parler):
    j = main.Jarvis.__new__(main.Jarvis)          # sans __init__ : aucun modèle, aucun micro
    j.etat, j.micro, j.voix, j.cfg = Etat(), None, _Voix(), {"micro": {"conversation": 0}}
    j.stop_entendu, j.coupure = False, None
    j.parler = parler
    return j


def test_erreur_dans_un_tour_journalisee_puis_reprise(caplog, monkeypatch):
    j = _jarvis(None)
    appels = []

    def parler(phrase):
        appels.append(phrase)
        if len(appels) <= 2:
            raise RuntimeError("panne simulée")
        j.etat.quitter.set()                       # 3e tour : tout va bien, on s'arrête
        return False

    j.parler = parler
    monkeypatch.setattr(j.etat.quitter, "wait", lambda t=None: False)       # pas de vraie pause dans le test
    for i in range(3):
        j.etat.annonces.put(f"phrase {i}")
    with caplog.at_level(logging.ERROR, logger="jarvis"):
        j.boucle()                                 # ne doit PAS lever
    assert appels == ["phrase 0", "phrase 1", "phrase 2"]                   # la boucle a repris après chaque erreur
    erreurs = [r for r in caplog.records if r.exc_info]
    assert len(erreurs) == 2 and "panne simulée" in str(erreurs[0].exc_info[1])    # traceback complet journalisé
    assert "de suite" in erreurs[1].getMessage() and "2" in erreurs[1].getMessage()


def test_pause_anti_boucle_folle_qui_grandit(monkeypatch):
    j = _jarvis(lambda phrase: (_ for _ in ()).throw(RuntimeError("toujours en panne")))
    pauses = []

    def attendre(t=None):
        pauses.append(t)
        if len(pauses) == 12:
            j.etat.quitter.set()
        return j.etat.quitter.is_set()

    monkeypatch.setattr(j.etat.quitter, "wait", attendre)
    for i in range(12):
        j.etat.annonces.put("x")
    j.boucle()
    assert pauses[0] == 0.5 and pauses[1] == 1.0 and max(pauses) == 5.0 and pauses == sorted(pauses)


@pytest.mark.parametrize("exception", [KeyboardInterrupt, SystemExit])
def test_arret_normal_pas_avale(exception):
    def parler(phrase):
        raise exception()

    j = _jarvis(parler)
    j.etat.annonces.put("x")
    with pytest.raises(exception):
        j.boucle()
