"""Mise à jour automatique : Jarvis regarde les « Releases » du dépôt GitHub (config.toml, [mise_a_jour]).
Si une version plus récente existe, il télécharge Installer-Jarvis.exe et le lance en mode automatique :
l'installeur arrête Jarvis et Givre, remplace les fichiers (tes réglages sont gardés), puis relance Jarvis.
Seulement sur une copie INSTALLÉE (pas dans le dossier de développement)."""
import hashlib
import hmac
import logging
import os
import re
import subprocess
import tempfile
import threading
import time

import requests

from .config import RACINE

log = logging.getLogger("mise_a_jour")
DETACHE = 0x00000008 | 0x00000200
# Format de publication d'une Release : l'installeur ET, à côté, un fichier texte « Installer-Jarvis.exe.sha256 »
# qui contient son empreinte SHA256 (64 caractères hexadécimaux, éventuellement suivis du nom du fichier, comme
# la sortie de « sha256sum » ou « certutil »). Sans ce fichier, ou si l'empreinte ne correspond pas, Jarvis refuse
# d'installer (voir appliquer). outils/publier.ps1 le fabrique et le joint à la Release.
NOM_INSTALLEUR = "Installer-Jarvis.exe"
NOM_EMPREINTE = NOM_INSTALLEUR + ".sha256"
_SHA256 = re.compile(r"(?<![0-9a-fA-F])[0-9a-fA-F]{64}(?![0-9a-fA-F])")


class InstalleurRefuse(Exception):
    """L'installeur n'a pas été lancé (empreinte absente ou fausse) ; le message est dit à l'utilisateur."""


def version_locale() -> str:
    try:
        return (RACINE / "VERSION").read_text(encoding="utf-8").strip()
    except OSError:
        return "0.0.0"


def en_nombres(version: str) -> tuple:
    morceaux = []
    for x in version.strip().lstrip("vV").split("."):
        chiffres = "".join(c for c in x if c.isdigit())
        morceaux.append(int(chiffres) if chiffres else 0)
    return tuple((morceaux + [0, 0, 0])[:3])


def derniere_version(depot: str):
    """{"version", "url"} de la dernière Release GitHub, ou None."""
    r = requests.get(f"https://api.github.com/repos/{depot}/releases/latest", timeout=10,
                     headers={"Accept": "application/vnd.github+json", "User-Agent": "Jarvis-mise-a-jour"})
    if r.status_code != 200:
        return None
    j = r.json()
    assets = j.get("assets", [])
    url = next((a["browser_download_url"] for a in assets if a.get("name") == NOM_INSTALLEUR), None)
    if not url:
        return None
    return {"version": j.get("tag_name", "").lstrip("vV"), "url": url, "sha256": empreinte_publiee(assets)}


def lire_empreinte(texte: str) -> str:
    """L'empreinte SHA256 (64 hexadécimaux, en minuscules) d'un fichier .sha256, « » si le texte n'en contient pas."""
    m = _SHA256.search(texte or "")
    return m.group(0).lower() if m else ""


def empreinte_publiee(assets: list) -> str:
    """L'empreinte publiée avec la Release (asset Installer-Jarvis.exe.sha256), « » si absente ou illisible."""
    url = next((a.get("browser_download_url") for a in assets if a.get("name") == NOM_EMPREINTE), None)
    if not url:
        return ""
    try:
        r = requests.get(url, timeout=10, headers={"User-Agent": "Jarvis-mise-a-jour"})
        return lire_empreinte(r.text[:4096]) if r.status_code == 200 else ""
    except requests.RequestException:
        return ""


def sha256_fichier(chemin) -> str:
    h = hashlib.sha256()
    with open(chemin, "rb") as f:
        for morceau in iter(lambda: f.read(1 << 20), b""):
            h.update(morceau)
    return h.hexdigest()


def _refuser(etat, message: str):
    log.warning("Mise à jour refusée : %s", message)
    etat.annoncer(message)
    raise InstalleurRefuse(message)


def appliquer(info: dict, etat):
    """Télécharge l'installeur de la nouvelle version, vérifie son empreinte SHA256 puis le lance (il arrêtera puis
    relancera Jarvis). Empreinte absente ou différente : rien n'est lancé, Jarvis l'explique (InstalleurRefuse)."""
    attendu = str(info.get("sha256") or "").strip().lower()
    if not _SHA256.fullmatch(attendu):
        _refuser(etat, f"La version {info['version']} est arrivée, mais je ne l'installe pas : elle n'a pas été publiée "
                       "avec son empreinte de vérification SHA256, donc je ne peux pas être sûr qu'elle n'a pas été modifiée.")
    cible = os.path.join(tempfile.gettempdir(), f"Installer-Jarvis-{info['version']}.exe")
    with requests.get(info["url"], stream=True, timeout=60) as r:
        r.raise_for_status()
        with open(cible + ".part", "wb") as f:
            for morceau in r.iter_content(1 << 20):
                f.write(morceau)
    os.replace(cible + ".part", cible)
    if not hmac.compare_digest(sha256_fichier(cible), attendu):
        try:
            os.remove(cible)
        except OSError as e:
            log.warning("installeur refusé non supprimé : %s", e, exc_info=True)
        _refuser(etat, f"Je n'installe pas la version {info['version']} : le fichier téléchargé ne correspond pas à son "
                       "empreinte de vérification SHA256. Il a peut-être été modifié ou abîmé, je l'ai supprimé.")
    etat.annoncer(f"Une nouvelle version de Jarvis est arrivée, la {info['version']}. Je me mets à jour, "
                  "je reviens dans une minute.")
    time.sleep(8)                                  # le temps de le dire
    log.info("Mise à jour vers %s", info["version"])
    subprocess.Popen([cible, "--auto", "--dossier", str(RACINE), "--sans-raccourcis", "--relancer"],
                     creationflags=DETACHE, close_fds=True)


def depot_configure(cfg: dict) -> str:
    """Dépôt GitHub (config.toml [mise_a_jour].depot, sinon fichier DEPOT de l'installeur), « » si aucun."""
    depot = str(cfg.get("mise_a_jour", {}).get("depot", "")).strip()
    if not depot:                                  # le fichier DEPOT est fourni (et remplacé) par l'installeur
        try:
            depot = (RACINE / "DEPOT").read_text(encoding="utf-8").strip()
        except OSError:
            depot = ""
    return depot


def verifier_maintenant(cfg: dict) -> dict:
    """Vérification à la demande (bouton des Paramètres), sans rien installer.
    {"etat": "a_jour" | "disponible" | "erreur", "message": phrase pour l'utilisateur, "info": {...} si disponible}."""
    locale = version_locale()
    depot = depot_configure(cfg)
    if not depot:
        return {"etat": "erreur", "message": "Aucun dépôt de mises à jour n'est configuré "
                "([mise_a_jour] depot dans config.toml, ou fichier DEPOT)."}
    if not (RACINE / "installation.log").exists():
        return {"etat": "erreur", "message": "Cette copie de Jarvis est un dossier de développement (pas d'installation.log) : "
                "les mises à jour ne s'y appliquent pas."}
    try:
        info = derniere_version(depot)
    except requests.RequestException:
        return {"etat": "erreur", "message": "Impossible de joindre GitHub : vérifie ta connexion Internet."}
    except Exception:  # noqa: BLE001
        log.warning("vérification de mise à jour impossible", exc_info=True)
        return {"etat": "erreur", "message": "La vérification des mises à jour a échoué."}
    if not info:
        return {"etat": "erreur", "message": f"Aucune version téléchargeable trouvée sur le dépôt {depot}."}
    if en_nombres(info["version"]) > en_nombres(locale):
        return {"etat": "disponible", "info": info, "message": f"Nouvelle version {info['version']} disponible "
                f"(tu as la {locale})."}
    return {"etat": "a_jour", "message": f"Jarvis est à jour (version {locale})."}


def demarrer(cfg: dict, etat):
    m = cfg.get("mise_a_jour", {})
    depot = depot_configure(cfg)
    if not m.get("auto", True) or not depot or not (RACINE / "installation.log").exists():
        return                                     # pas configuré, ou dossier de développement

    def boucle():
        time.sleep(60)                             # on laisse Jarvis démarrer tranquillement
        refusee = ""                               # version refusée : on le dit une fois, pas toutes les 6 h
        while not etat.quitter.is_set():
            try:
                info = derniere_version(depot)
                if info and en_nombres(info["version"]) > en_nombres(version_locale()) and info["version"] != refusee:
                    try:
                        appliquer(info, etat)
                        return
                    except InstalleurRefuse:
                        refusee = info["version"]
            except Exception:  # noqa: BLE001
                log.warning("vérification de mise à jour impossible")
            etat.quitter.wait(float(m.get("verifier_toutes_les_heures", 6)) * 3600)

    threading.Thread(target=boucle, daemon=True, name="mise-a-jour").start()
