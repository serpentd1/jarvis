r"""Isole TOUS les tests des vrais fichiers de l'utilisateur.

Avant tout import de Jarvis : %APPDATA% et JARVIS_CONFIG pointent vers un dossier temporaire jetable. Ainsi un test
n'écrit jamais dans le vrai %APPDATA%\Jarvis (actions.log, donnees\*.json, jeton-api…) ni dans le vrai config.toml.
"""
import atexit
import os
import shutil
import sys
import tempfile
from pathlib import Path

_RACINE = Path(__file__).resolve().parent.parent
_BAC = Path(tempfile.mkdtemp(prefix="jarvis-tests-"))
atexit.register(shutil.rmtree, _BAC, ignore_errors=True)

os.environ["APPDATA"] = str(_BAC / "AppData")
os.environ["LOCALAPPDATA"] = str(_BAC / "LocalAppData")
os.environ["JARVIS_CONFIG"] = str(_BAC / "config.toml")
os.environ["JARVIS_JETON_FICHIER"] = str(_BAC / "AppData" / "Jarvis" / "jeton-api")
shutil.copyfile(_RACINE / "config.defaut.toml", _BAC / "config.toml")
sys.path.insert(0, str(_RACINE))
os.environ["JARVIS_PILOTAGE_DIR"] = str(_BAC / "AppData" / "Jarvis")
