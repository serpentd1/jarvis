"""Les « oui », les « non », et le garde-fou contre l'IA qui prétend avoir agi."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from core.cerveau import NON, OUI, PRETEND_AGIR  # noqa: E402
from modules import normaliser  # noqa: E402


def test_oui():
    """Seul un « oui » explicite confirme."""
    for t in ["oui", "Oui, vas-y", "oui je confirme", "Confirme", "je confirme", "Oui stp", "oui vas-y s'il te plaît"]:
        assert OUI.match(normaliser(t)), t


def test_ambigus_sont_des_refus():
    for t in ["Très bien", "Ouais vas-y", "OK", "c'est bon", "Super", "nickel", "Ça marche", "Envoie-le", "Bien sûr",
              "parfait", "carrément", "Go", "d'accord", "tu as mon autorisation", "exécute-la", "oui mais non",
              "oui et ouvre chrome", "", "peut-être"]:
        assert not OUI.match(normaliser(t)), t


def test_non():
    for t in ["non", "Non merci", "annule", "laisse tomber", "attends", "n'envoie pas"]:
        assert NON.match(normaliser(t)), t
    for t in ["si tu peux, change le texte", "tu peux répéter ?"]:
        assert not OUI.match(normaliser(t)), t


def _cerveau():
    from core.cerveau import Cerveau
    c = Cerveau.__new__(Cerveau)
    c._confirmations = {}
    return c


def _resultat(action):
    from modules import Resultat
    return Resultat("q ?", True, confirmer=action, annuler="non")


def test_id_aleatoire_usage_unique():
    c = _cerveau()
    a = c._resultat(_resultat(lambda: Resultat_dire("A")))["confirmer"]
    b = c._resultat(_resultat(lambda: Resultat_dire("B")))["confirmer"]
    assert a != b and a >= 1 << 40 and b >= 1 << 40 and a < 1 << 52
    assert c.confirmer(b)["dire"] == "B"                    # chaque id ne déclenche que sa propre action
    assert c.confirmer(b)["ok"] is False                    # usage unique
    assert c.confirmer(a)["dire"] == "A"
    assert c.confirmer(12345)["ok"] is False                # un id inventé ne fait rien


def test_confirmation_expiree(monkeypatch):
    import time
    from modules import securite
    c = _cerveau()
    ran = []
    id_ = c._resultat(_resultat(lambda: ran.append(1) or Resultat_dire("fait")))["confirmer"]
    quand, action = c._confirmations[id_]
    c._confirmations[id_] = (quand - securite.CONFIRMATION_DELAI - 1, action)
    r = c.confirmer(id_)
    assert r["ok"] is False and "trop longtemps" in r["dire"] and not ran


def Resultat_dire(texte):
    from modules import Resultat
    return Resultat(texte)


def test_pretend_agir():
    for t in ["J'ai envoyé le message à Matt sur Discord.", "C'est fait !", "J'ouvre Chrome.", "Message envoyé.",
              "Je lance le minuteur.", "C'est envoyé."]:
        assert PRETEND_AGIR.search(normaliser(t)), t
    for t in ["Il fait 10 degrés.", "Tu as un devoir de maths pour lundi.", "Je ne sais pas encore faire ça."]:
        assert not PRETEND_AGIR.search(normaliser(t)), t
