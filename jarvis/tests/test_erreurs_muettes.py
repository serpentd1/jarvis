"""Plus d'erreur avalée en silence : tout « except … : pass » du code de Jarvis doit expliquer pourquoi il est muet,
et les rappels audio journalisent leurs erreurs sans remplir le journal."""
import logging
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from core import avertir as av  # noqa: E402

RACINE = Path(__file__).resolve().parent.parent
MUET = re.compile(r"^\s*except\b[^:]*:\s*(#.*)?$")


def _fichiers():
    return [*RACINE.glob("core/*.py"), *RACINE.glob("modules/*.py"), RACINE / "main.py"]


def test_aucun_except_pass_sans_explication():
    sans = []
    for f in _fichiers():
        lignes = f.read_text(encoding="utf-8").splitlines()
        for i, l in enumerate(lignes):
            en_ligne = re.match(r"^\s*except\b[^:]*:\s*pass\b(.*)$", l)
            suivante = MUET.match(l) and i + 1 < len(lignes) and re.match(r"^\s*pass\b(.*)$", lignes[i + 1])
            reste = en_ligne.group(1) if en_ligne else (suivante.group(1) if suivante else None)
            if reste is not None and "#" not in reste and "#" not in l:
                sans.append(f"{f.name}:{i + 1}")
    assert not sans, f"except muets sans commentaire : {sans}"


def test_avertir_ne_se_repete_pas(caplog):
    av._dernier.clear()
    log = logging.getLogger("test-avertir")
    with caplog.at_level(logging.WARNING, logger="test-avertir"):
        for _ in range(50):
            try:
                raise ValueError("panne")
            except ValueError:
                av.avertir(log, "cle", "échec du rappel")
    assert len(caplog.records) == 1 and caplog.records[0].exc_info, "une ligne, avec la trace"
    try:
        raise ValueError("autre")
    except ValueError:
        assert av.avertir(log, "autre_cle", "autre échec")            # une autre source n'est pas bloquée
