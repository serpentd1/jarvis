"""Jeton des API locales de Jarvis (47801 : voix, 47802 : barre).

Le fichier jeton-api du dossier Jarvis de %APPDATA%, créé au démarrage s'il n'existe pas, lu par le serveur ET par ses clients (la
barre et JarvisVoix lisent le même fichier, voir registre/src/jeton.rs). Chaque requête l'envoie dans l'en-tête
X-Jarvis-Jeton ; sans lui (ou avec un faux), le serveur répond 401. JARVIS_JETON_FICHIER change le chemin (tests).
La valeur du jeton n'est jamais écrite dans les journaux.
"""
import hmac
import os
import secrets
import tempfile
from pathlib import Path

ENTETE = "X-Jarvis-Jeton"


def chemin() -> Path:
    force = os.environ.get("JARVIS_JETON_FICHIER")
    if force:
        return Path(force)
    return Path(os.environ.get("APPDATA") or tempfile.gettempdir()) / "Jarvis" / "jeton-api"


def lire() -> str:
    """Le jeton actuel, ou '' s'il n'y a pas (encore) de fichier. Relu à chaque appel : c'est minuscule."""
    try:
        return chemin().read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def lire_ou_creer() -> str:
    """Lit le jeton, le crée (32 octets aléatoires) s'il n'existe pas. Création atomique : si la barre, JarvisVoix et le
    Python démarrent en même temps, un seul jeton gagne (lien physique qui échoue si le fichier existe) et tous le lisent."""
    f = chemin()
    jeton = lire()
    if jeton:
        return jeton
    f.parent.mkdir(parents=True, exist_ok=True)
    jeton = secrets.token_urlsafe(32)
    tmp = f.with_name(f"{f.name}.tmp{os.getpid()}")
    tmp.write_text(jeton, encoding="utf-8")
    try:
        os.link(tmp, f)
    except OSError:
        pass                                    # un autre processus a gagné : on relit son jeton
    finally:
        try:
            tmp.unlink()
        except OSError:
            pass  # volontairement muet : nettoyage du fichier temporaire : s'il reste, il sera écrasé la prochaine fois
    jeton = lire()
    if not jeton:
        raise OSError("jeton des API locales illisible")
    return jeton


def entetes() -> dict:
    """À passer à requests (headers=…) pour parler à Jarvis ou à la barre. Vide si le fichier n'existe pas encore."""
    jeton = lire()
    return {ENTETE: jeton} if jeton else {}


def verifier(recu) -> bool:
    """Côté serveur : l'en-tête reçu est-il le bon jeton ? Comparaison en temps constant ; pas de jeton : tout refusé."""
    attendu = lire()
    if not attendu or not recu:
        return False
    return hmac.compare_digest(attendu.encode(), str(recu).strip().encode())
