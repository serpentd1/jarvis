"""Client de JarvisVoix.exe (127.0.0.1:47804) : la boucle vocale (mot-clé, écoute, voix) est en Rust.

Ce fichier n'importe aucune bibliothèque audio ni d'IA : il ne fait que relayer des requêtes HTTP locales.
Si JarvisVoix ne répond pas, chaque appel renvoie None (le moteur Python continue sans voix).
"""
import logging
import threading
import time

import requests

from . import jeton

log = logging.getLogger("voixrust")
CONNEXION = 0.3          # en local, une connexion est instantanée
PAUSE_ABSENT = 2.0       # JarvisVoix absent : on ne réessaie pas avant 2 s


class VoixRust:
    def __init__(self, port: int = 47804):
        self.url = f"http://127.0.0.1:{int(port)}"
        self._absent_jusqua = 0.0
        self._cache, self._cache_t = None, 0.0
        self._verrou = threading.Lock()

    def appel(self, methode: str, chemin: str, donnees=None, delai: float = 5):
        """(code HTTP, JSON) ou None si JarvisVoix ne répond pas."""
        if time.time() < self._absent_jusqua:
            return None
        try:
            r = requests.request(methode, f"{self.url}{chemin}", json=donnees, timeout=(CONNEXION, delai), headers=jeton.entetes())
        except requests.ConnectionError:
            self._absent_jusqua = time.time() + PAUSE_ABSENT
            return None
        except Exception:  # noqa: BLE001
            return None
        try:
            return r.status_code, r.json()
        except ValueError:
            return r.status_code, {}

    def disponible(self) -> bool:
        return self.etat(0.5) is not None

    def etat(self, age_max: float = 0.3):
        """GET /etat de JarvisVoix : {ok, etat, micro, texte, voix, ...} ou None."""
        with self._verrou:
            if self._cache is not None and time.time() - self._cache_t < age_max:
                return self._cache
        r = self.appel("GET", "/etat", None, 2)
        rep = r[1] if r and r[0] == 200 else None
        with self._verrou:
            self._cache, self._cache_t = rep, time.time()
        return rep

    # ── actions ──────────────────────────────────────────────
    def dire(self, texte: str) -> bool:
        r = self.appel("POST", "/dire", {"texte": texte}, 3)
        return bool(r and r[0] == 200)

    def ecouter(self) -> bool:
        r = self.appel("POST", "/ecouter", {}, 3)
        return bool(r and r[0] == 200)

    def micro(self, actif=None):
        r = self.appel("POST", "/micro", {} if actif is None else {"actif": bool(actif)}, 3)
        return r[1] if r and r[0] == 200 else None

    def demander(self, texte: str, source: str = "ile"):
        """La requête texte passe par la même orchestration que la voix (sans transcription)."""
        return self.appel("POST", "/demander", {"texte": texte, "source": source}, 400)

    def voix(self):
        r = self.appel("GET", "/voix", None, 3)
        return r[1] if r and r[0] == 200 else None

    def changer_voix(self, nom: str, annoncer: bool = False) -> bool:
        r = self.appel("POST", "/voix", {"nom": nom, "annoncer": annoncer}, 30)
        return bool(r and r[0] == 200 and r[1].get("ok"))

    def changer_micro(self, nom: str) -> bool:
        r = self.appel("POST", "/micro-appareil", {"nom": nom}, 30)
        return bool(r and r[0] == 200 and r[1].get("ok"))

    def micros(self):
        r = self.appel("GET", "/micros", None, 5)
        return r[1].get("micros") if r and r[0] == 200 else None

    def quitter(self) -> bool:
        r = self.appel("POST", "/quitter", {}, 2)
        return bool(r and r[0] == 200)
