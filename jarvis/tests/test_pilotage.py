"""Pilotage : touches dangereuses confirmées, arrêt d'urgence entre deux actions, battement pour le bandeau."""
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from core import controle, pilotage  # noqa: E402
from modules import Resultat  # noqa: E402


def test_touches_dangereuses():
    assert pilotage.touches_dangereuses(["entree"]) and pilotage.touches_dangereuses(["Suppr"])
    assert pilotage.touches_dangereuses(["alt", "f4"])
    assert not pilotage.touches_dangereuses(["ctrl", "c"]) and not pilotage.touches_dangereuses(["alt", "tab"])
    assert pilotage.texte_dangereux("a\nb") and not pilotage.texte_dangereux("bonjour")


def test_arret_d_urgence_entre_deux_actions(monkeypatch, tmp_path):
    monkeypatch.setenv("JARVIS_PILOTAGE_DIR", str(tmp_path))
    envoyes = []
    monkeypatch.setattr(controle, "_envoyer", lambda *e: envoyes.append(e))
    pilotage.nouvelle_session()
    assert pilotage.en_cours()                                   # le bandeau de la barre s'affiche
    assert controle.raccourci(["ctrl", "c"]) and len(envoyes) == 1
    time.sleep(0.01)
    pilotage.demander_arret()                                    # raccourci global ou « stop »
    assert controle.raccourci(["ctrl", "v"]) and len(envoyes) == 1      # rien n'est envoyé
    controle.taper("abc")
    controle.molette(3)
    assert len(envoyes) == 1
    time.sleep(0.01)
    pilotage.nouvelle_session()                                  # un nouvel ordre repart normalement
    controle.raccourci(["ctrl", "v"])
    assert len(envoyes) == 2


def _clavier(monkeypatch):
    from modules import clavier
    envoyes = []
    monkeypatch.setattr(controle, "raccourci", lambda noms: envoyes.append(list(noms)) or True)
    monkeypatch.setattr(controle, "taper", lambda t: envoyes.append(t))
    monkeypatch.setattr(pilotage, "nouvelle_session", lambda: None)
    outils = {}

    class Reg:
        def outil(self, nom, desc, params, requis, fonction):
            outils[nom] = fonction

        def regle(self, *a, **k):
            pass

    clavier.installer(None, Reg())
    return outils, envoyes


def test_entree_altf4_suppr_demandent_confirmation(monkeypatch):
    outils, envoyes = _clavier(monkeypatch)
    for touches in ("entree", "alt + f4", "suppr"):
        r = outils["appuyer_touches"](touches)
        assert isinstance(r, Resultat) and r.confirmer and "confirmes" in r.dire
    assert envoyes == []                                         # rien avant le oui
    assert outils["appuyer_touches"]("entree").confirmer().dire == "C'est fait."
    assert envoyes == [["entree"]]
    assert not outils["appuyer_touches"]("ctrl + c").confirmer     # sans risque : tout de suite
    r = outils["taper_texte"]("a\nb")
    assert r.confirmer and envoyes[-1] != "a\nb"
    r.confirmer()
    assert envoyes[-1] == "a\nb"
    assert not outils["appuyer_touches"]("zzz").ok
