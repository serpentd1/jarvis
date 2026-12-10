"""Jarvis Studio (JarvisStudio.exe) : démarre avec Jarvis (moteur Python de secours) et se ferme avec lui.

Réglage : [studio] demarrage = "reduit" (défaut : réduit dans la barre des tâches, sans prendre le focus),
"ouvert" ou "non". Un seul exemplaire : rien si la fenêtre « Jarvis Studio » existe déjà."""
import ctypes
import logging
import subprocess
import time
from pathlib import Path

log = logging.getLogger("jarvis.studio")
RACINE = Path(__file__).resolve().parent.parent
TITRE = "Jarvis Studio"
DETACHE = 0x00000008 | 0x00000200      # DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
WM_CLOSE = 0x0010


def _fenetre():
    return ctypes.windll.user32.FindWindowW(None, TITRE)


def trouver_exe():
    for c in (RACINE / "JarvisStudio.exe", RACINE / "studio" / "target" / "release" / "JarvisStudio.exe"):
        if c.is_file():
            return c
    return None


def lancer(cfg: dict) -> bool:
    mode = str((cfg.get("studio") or {}).get("demarrage", "reduit")).strip().lower()
    if mode == "non" or _fenetre():
        return False
    exe = trouver_exe()
    if not exe:
        log.info("Studio introuvable (JarvisStudio.exe) : je continue sans lui.")
        return False
    args = [str(exe)] + ([] if mode == "ouvert" else ["--reduit"])
    log.info("Je lance Jarvis Studio : %s", " ".join(args))
    subprocess.Popen(args, cwd=exe.parent, creationflags=DETACHE,
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return True


def fermer():
    """« Quitter Jarvis » : ferme Studio proprement (WM_CLOSE), 3 s d'attente au plus."""
    h = _fenetre()
    if not h:
        return
    ctypes.windll.user32.PostMessageW(h, WM_CLOSE, 0, 0)
    for _ in range(30):
        if not _fenetre():
            return
        time.sleep(0.1)
