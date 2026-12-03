"""Petites bases de données JSON (tâches, rappels, habitudes, routines, mémoire…) dans %APPDATA%\\Jarvis\\donnees."""
import threading

from . import jsonsur
from .config import DONNEES

DOSSIER = DONNEES / "donnees"


class Stockage:
    def __init__(self, nom: str, defaut):
        self.chemin = DOSSIER / f"{nom}.json"
        self.verrou = threading.RLock()
        self.donnees = jsonsur.lire(self.chemin, defaut)      # fichier abîmé -> .corrompu, puis .bak, puis défaut

    def __enter__(self):
        self.verrou.acquire()
        return self.donnees

    def __exit__(self, *exc):
        try:
            if exc[0] is None:
                self.enregistrer()
        finally:
            self.verrou.release()

    def enregistrer(self):
        with self.verrou:
            jsonsur.ecrire(self.chemin, self.donnees)       # atomique, garde le .bak, refuse None / vide
