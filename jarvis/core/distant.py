"""Mode « modules » (`main.py --modules`) : le Python n'est plus qu'un registre de secours pour JarvisVoix.exe.

JarvisVoix.exe (127.0.0.1:47801) sert l'API publique, la voix, l'état et le WebSocket de l'extension Chrome. Ici, le
Python ne sert que /cerveau/* et /api/* sur un port interne (47803), pour les modules qui ne sont pas encore portés
en Rust. Ce fichier remplace, pour ces modules, ce qu'ils lisaient dans ctx : l'état (`EtatDistant`) et le pont de
l'extension (`PontDistant`) passent par les routes /interne/* de JarvisVoix.

Aucune bibliothèque audio ni d'IA n'est chargée. Le serveur s'arrête après `inactif` secondes sans requête.
"""
import logging
import os
import threading
import time

import requests
from aiohttp import web

from . import jeton
from .etat import Etat
from .pont import Pont
from .serveur import Serveur

log = logging.getLogger("distant")
CONNEXION = 0.3


class Hote:
    """Petit client HTTP de JarvisVoix.exe (127.0.0.1:47801), avec le jeton des routes /interne/*."""

    def __init__(self, port: int):
        self.url = f"http://127.0.0.1:{int(port)}"
        self.jeton = os.environ.get("JARVIS_JETON", "")

    def _entetes(self, chemin: str) -> dict:
        """/interne/* : le jeton interne (JARVIS_JETON) ; le reste de l'API de JarvisVoix : le jeton des API locales."""
        if chemin.startswith("/interne/"):
            return {jeton.ENTETE: self.jeton}
        return jeton.entetes()

    def appel(self, methode: str, chemin: str, donnees=None, delai: float = 5):
        """JSON de la réponse, ou None si JarvisVoix ne répond pas."""
        try:
            r = requests.request(methode, f"{self.url}{chemin}", json=donnees, timeout=(CONNEXION, delai),
                                 headers=self._entetes(chemin))
            return r.json()
        except Exception:  # noqa: BLE001
            return None


class _Quitter(threading.Event):
    """`ctx.etat.quitter.set()` (un module éteint Jarvis) : JarvisVoix s'arrête, et nous avec."""

    def __init__(self, hote: Hote):
        super().__init__()
        self._hote = hote

    def set(self):
        if not self.is_set():
            threading.Thread(target=self._hote.appel, args=("POST", "/quitter", {}, 3), daemon=True).start()
        super().set()


class EtatDistant(Etat):
    """L'état de Jarvis tel que les modules le voient : il vit dans JarvisVoix.exe."""

    def __init__(self, hote: Hote):
        self._hote, self._pret = hote, False
        self._cache, self._cache_t = {}, 0.0
        super().__init__()
        self.quitter = _Quitter(hote)
        self._pret = True

    def _vocal(self) -> dict:
        if time.time() - self._cache_t > 0.3:
            self._cache = self._hote.appel("GET", "/etat", None, 2) or self._cache
            self._cache_t = time.time()
        return self._cache

    @property
    def micro(self) -> bool:
        return bool(self._vocal().get("micro", getattr(self, "_micro", True)))

    @micro.setter
    def micro(self, actif):
        self._micro = bool(actif)
        if self._pret:
            self._cache_t = 0.0
            threading.Thread(target=self._hote.appel, args=("POST", "/micro", {"actif": bool(actif)}, 3),
                             daemon=True).start()

    @property
    def etat(self) -> str:
        return self._vocal().get("etat", getattr(self, "_etat", "repos"))

    @etat.setter
    def etat(self, valeur):
        self._etat = valeur

    @property
    def dernier_texte(self) -> str:
        return self._vocal().get("texte", getattr(self, "_texte", ""))

    @dernier_texte.setter
    def dernier_texte(self, valeur):
        self._texte = valeur

    @property
    def selection(self):
        r = self._hote.appel("GET", "/interne/selection", None, 2)
        return r.get("selection") if r else None

    @selection.setter
    def selection(self, _valeur):
        pass                                   # /selection de JarvisVoix la garde

    def annoncer(self, phrase: str):
        if phrase:
            threading.Thread(target=self._hote.appel, args=("POST", "/dire", {"texte": phrase}, 5), daemon=True).start()

    def changer(self, *args, **kwargs):
        pass                                   # l'état vocal est celui de JarvisVoix


class PontDistant(Pont):
    """Le pont de l'extension Chrome : la connexion WebSocket est dans JarvisVoix.exe (POST /interne/extension)."""

    def __init__(self, hote: Hote):
        super().__init__()
        self._hote = hote


    @property
    def connecte(self) -> bool:
        r = self._hote.appel("GET", "/interne/extension", None, 2)      # en local : ~1 ms, pas de cache
        return bool(r and r.get("connecte"))

    def commande(self, donnees: dict, delai: float = 10) -> dict:
        r = self._hote.appel("POST", "/interne/extension", {"donnees": donnees, "delai": delai}, delai + 4)
        if not r or "reponse" not in r:
            return {"ok": False, "erreur": "l'extension Chrome n'est pas connectée"}
        return r["reponse"]

    def evenement(self, donnees: dict):
        """Un événement de l'extension relayé par JarvisVoix (aucun abonné Rust)."""
        from .pont import _appeler
        for f in self._abonnes.get(donnees.get("type"), []):
            threading.Thread(target=_appeler, args=(f, donnees), daemon=True).start()


class ServeurModules(Serveur):
    """Le registre Python seul : /cerveau/*, /api/*, /interne/*. Aucune route publique (port interne)."""

    avec_priorite = True
    exige_jeton = False          # port interne : sa garde (_garde) vérifie le jeton de JarvisVoix

    def __init__(self, port, etat, pont, obtenir_cerveau, inactif: float = 600.0):
        super().__init__(port, etat, pont, obtenir_cerveau, lambda: False)
        self.inactif, self.dernier, self.executes = inactif, time.time(), 0
        self.jeton = os.environ.get("JARVIS_JETON", "")

    def _routes(self):
        return [web.get("/interne/ping", self._ping), web.post("/interne/evenement", self._evenement),
                web.post("/interne/oublier", self._oublier_historique), web.post("/cerveau/demander", self._demander_secours),
                web.get("/api/{nom}", self._api), web.post("/api/{nom}", self._api),
                web.post("/cerveau/{quoi}", self._cerveau)]

    def _middlewares(self):
        return [self._garde]

    def demarrer(self):
        ok = super().demarrer()
        if ok and self.inactif > 0:
            threading.Thread(target=self._surveiller_inactivite, daemon=True, name="inactivite").start()
        return ok

    def _surveiller_inactivite(self):
        while True:
            time.sleep(5)
            if time.time() - self.dernier > self.inactif:
                log.info("Plus de requête depuis %.0f s : le Python de secours s'arrête.", self.inactif)
                logging.shutdown()
                os._exit(0)

    @web.middleware
    async def _garde(self, request, handler):
        if self.jeton and request.headers.get("X-Jarvis-Jeton") != self.jeton:
            return web.json_response({"ok": False, "erreur": "réservé à JarvisVoix"}, status=403)
        if request.path != "/interne/ping":
            self.dernier = time.time()
        return await handler(request)

    async def _ping(self, _r):
        return web.json_response({"ok": True, "pret": self.obtenir_cerveau() is not None,
                                  "outils_executes": self.executes})

    async def _cerveau(self, requete):
        if requete.match_info["quoi"] == "outil":
            self.executes += 1
        return await super()._cerveau(requete)

    async def _evenement(self, requete):
        d = await self._json(requete)
        self.pont.evenement(d.get("donnees") or {})
        return web.json_response({"ok": True})

    async def _oublier_historique(self, _r):
        cerveau = self.obtenir_cerveau()
        if cerveau:
            cerveau.historique.clear()
            cerveau.attente = None
        return web.json_response({"ok": True})

    async def _demander_secours(self, requete):
        """Le cerveau de secours (Ollama) : JarvisVoix l'appelle quand la barre ne répond pas."""
        import asyncio
        d = await self._json(requete)
        cerveau = self.obtenir_cerveau()
        if cerveau is None:
            return web.json_response({"ok": False, "erreur": "Jarvis démarre encore"}, status=503)
        rep = await asyncio.get_running_loop().run_in_executor(None, cerveau.repondre, str(d.get("texte", "")),
                                                               str(d.get("source", "ile")))
        return web.json_response({"ok": True, "reponse": rep.texte, "attend_confirmation": rep.suivi})
