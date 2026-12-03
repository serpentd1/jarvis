"""Lecture et écriture SÛRES des fichiers JSON de l'appli : la seule porte d'entrée (tâches, rappels, mémoire, caches…).

lire(chemin, defaut)
    Fichier absent -> `defaut`. Fichier qui ne se décode pas (abîmé, vide, coupé par une coupure de courant) ->
    il est renommé en « <nom>.corrompu » (avec l'heure s'il en existe déjà un : rien n'est jamais perdu), l'incident
    est journalisé, puis on repart de la sauvegarde « <nom>.bak » si elle est lisible (elle est remise à la place du
    fichier), sinon de `defaut`.

ecrire(chemin, donnees)
    Sérialise d'abord (si ça échoue, le fichier n'est pas touché), écrit dans un fichier temporaire du même dossier,
    flush + fsync, garde la version précédente en « <nom>.bak » (si elle était valide), puis os.replace (atomique).
    Refuse d'écrire None ou un contenu vide : renvoie False et journalise. (Une liste ou un objet vide, [] ou {},
    est une vraie valeur — « plus aucun rappel » — et reste permise.)

L'équivalent Rust est registre/src/json_sur.rs (mêmes règles, mêmes noms de fichiers).
"""
import json
import logging
import os
import shutil
import threading
import time
from pathlib import Path

log = logging.getLogger("jsonsur")
_verrou = threading.RLock()


def _frere(chemin: Path, suffixe: str) -> Path:
    return chemin.with_name(chemin.name + suffixe)


def _decoder(chemin: Path):
    """Le JSON du fichier ; lève OSError (illisible) ou ValueError (ne se décode pas, vide compris)."""
    texte = chemin.read_text(encoding="utf-8-sig")
    if not texte.strip():
        raise ValueError("fichier vide")
    return json.loads(texte)


def _mettre_de_cote(chemin: Path) -> Path | None:
    """Renomme un fichier abîmé en « <nom>.corrompu » (ou « <nom>.corrompu-AAAAMMJJ-HHMMSS » s'il existe déjà)."""
    cible = _frere(chemin, ".corrompu")
    if cible.exists():
        cible = _frere(chemin, ".corrompu-" + time.strftime("%Y%m%d-%H%M%S"))
        n = 1
        while cible.exists():
            n += 1
            cible = _frere(chemin, f".corrompu-{time.strftime('%Y%m%d-%H%M%S')}-{n}")
    try:
        os.replace(chemin, cible)
        return cible
    except OSError:
        log.exception("jsonsur : impossible de mettre %s de côté", chemin)
        return None


def lire(chemin, defaut=None):
    """Voir le docstring du module."""
    chemin = Path(chemin)
    with _verrou:
        try:
            return _decoder(chemin)
        except FileNotFoundError:
            return defaut
        except OSError as e:
            log.warning("jsonsur : %s illisible (%s) : valeur par défaut", chemin, e)
            return defaut
        except ValueError as e:
            ou = _mettre_de_cote(chemin)
            log.error("jsonsur : %s abîmé (%s) -> mis de côté en %s", chemin, e, ou.name if ou else "(échec)")
        bak = _frere(chemin, ".bak")
        try:
            donnees = _decoder(bak)
        except FileNotFoundError:
            log.error("jsonsur : pas de sauvegarde .bak pour %s : valeur par défaut", chemin.name)
            return defaut
        except (OSError, ValueError) as e:
            _mettre_de_cote(bak)
            log.error("jsonsur : la sauvegarde %s est abîmée aussi (%s) : valeur par défaut", bak.name, e)
            return defaut
        log.warning("jsonsur : %s restauré depuis sa sauvegarde .bak", chemin.name)
        try:
            shutil.copyfile(bak, chemin)
        except OSError:
            log.exception("jsonsur : restauration de %s impossible (la valeur lue est quand même utilisée)", chemin.name)
        return donnees


def ecrire(chemin, donnees, *, indent: int | None = 1, garder_bak: bool = True) -> bool:
    """Écrit `donnees` en JSON, de façon atomique. True si c'est écrit, False si refusé (None, vide) ou en échec.
    Lève OSError si le disque refuse (comme write_text avant) : l'appelant garde ses try/except."""
    chemin = Path(chemin)
    if donnees is None:
        log.error("jsonsur : refus d'écrire None dans %s (le fichier est gardé tel quel)", chemin)
        return False
    texte = json.dumps(donnees, ensure_ascii=False, indent=indent)        # avant de toucher au disque
    if not texte.strip():
        log.error("jsonsur : refus d'écrire un contenu vide dans %s", chemin)
        return False
    with _verrou:
        chemin.parent.mkdir(parents=True, exist_ok=True)
        temporaire = _frere(chemin, f".{os.getpid()}.{threading.get_ident()}.tmp")
        try:
            with open(temporaire, "w", encoding="utf-8", newline="") as f:
                f.write(texte)
                f.flush()
                os.fsync(f.fileno())
            if garder_bak and chemin.is_file():
                try:
                    _decoder(chemin)                      # on ne remplace pas une bonne sauvegarde par un fichier abîmé
                    shutil.copyfile(chemin, _frere(chemin, ".bak"))
                except (OSError, ValueError) as e:
                    log.warning("copie de sauvegarde (.bak) impossible : %s", e, exc_info=True)
            os.replace(temporaire, chemin)
        finally:
            try:
                temporaire.unlink()
            except OSError:
                pass  # volontairement muet : nettoyage du fichier temporaire : s'il reste, il sera écrasé la prochaine fois
    return True
