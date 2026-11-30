"""Télécharge les modèles dont Jarvis a besoin (une seule fois).

Mode normal (moteur vocal Rust, JarvisVoix.exe) : AUCUNE bibliothèque Python requise (bibliothèque standard seulement).
  - Parakeet (transcription) : encoder (~620 Mo) + decoder_joint, depuis le dépôt Hugging Face d'onnx-asr
    (istupakov/parakeet-tdt-0.6b-v3-onnx). Reprend là où il s'était arrêté.
  - la voix locale (Piper siwis ~60 Mo en secours des voix en ligne ; Kokoro ~340 Mo si c'est la voix choisie).
  Déjà dans le paquet (pas téléchargés) : openwakeword, vad (silero), parakeet\\nemo128.onnx, vocab.txt, config.json.
Mode secours (--secours, ancien moteur vocal tout en Python, lourd) : « Hey Jarvis » (openWakeWord), la voix choisie
  et le modèle de transcription de config.toml (Parakeet ou Whisper), via les bibliothèques Python.
Le modèle Ollama / LM Studio se télécharge à part.
"""
import sys
import tomllib
import urllib.error
import urllib.request
from pathlib import Path

RACINE = Path(__file__).resolve().parent.parent
MODELES = RACINE / "modeles"
HF = "https://huggingface.co/"
PARAKEET_DEPOT = "istupakov/parakeet-tdt-0.6b-v3-onnx"
PARAKEET_FICHIERS = ("config.json", "vocab.txt", "nemo128.onnx",
                     "decoder_joint-model.int8.onnx", "encoder-model.int8.onnx")
KOKORO_URL = "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/"
KOKORO_FICHIERS = ("kokoro-v1.0.onnx", "voices-v1.0.bin")
PIPER_DEPOT = "rhasspy/piper-voices"
# voix du catalogue -> modèle Piper ; les voix en ligne (denise…) retombent sur siwis, le secours sans Internet
PIPER = {"tom": "fr_FR-tom-medium", "pierre": "fr_FR-upmc-medium", "jessica": "fr_FR-upmc-medium",
         "siwis": "fr_FR-siwis-medium"}
KOKORO = {"siwis_hd", "jarvis"}


def telecharger(url: str, cible: Path):
    """Téléchargement avec reprise (.part). Saute si le fichier est déjà là."""
    if cible.is_file() and cible.stat().st_size > 0:
        return
    cible.parent.mkdir(parents=True, exist_ok=True)
    part = cible.with_suffix(cible.suffix + ".part")
    deja = part.stat().st_size if part.is_file() else 0
    requete = urllib.request.Request(url, headers={"User-Agent": "Jarvis-installeur"})
    if deja:
        requete.add_header("Range", f"bytes={deja}-")
    print(f"  {cible.name}…", flush=True)
    try:
        reponse = urllib.request.urlopen(requete, timeout=60)
    except urllib.error.HTTPError as e:
        if e.code == 416:  # déjà complet
            part.replace(cible)
            return
        raise
    with reponse:
        if deja and reponse.status != 206:
            deja = 0  # le serveur ne reprend pas : on recommence
        with open(part, "ab" if deja else "wb") as f:
            while bloc := reponse.read(1 << 20):
                f.write(bloc)
    part.replace(cible)


def voix_choisie() -> str:
    try:
        with open(RACINE / "config.toml", "rb") as f:
            return str(tomllib.load(f).get("voix", {}).get("voix", "denise")).lower()
    except OSError:
        return "denise"


def principal_rust():
    print("1/2  Transcription Parakeet (~620 Mo la première fois)…")
    for fichier in PARAKEET_FICHIERS:
        telecharger(f"{HF}{PARAKEET_DEPOT}/resolve/main/{fichier}", MODELES / "parakeet" / fichier)
    voix = voix_choisie()
    if voix in KOKORO:
        print("2/2  Voix Kokoro (~340 Mo)…")
        for fichier in KOKORO_FICHIERS:
            telecharger(KOKORO_URL + fichier, MODELES / "kokoro" / fichier)
    else:
        nom = PIPER.get(voix, "fr_FR-siwis-medium")
        print(f"2/2  Voix locale {nom} (~60 Mo)…")
        langue, famille, qualite = nom.split("-")
        base = f"{HF}{PIPER_DEPOT}/resolve/main/fr/{langue}/{famille}/{qualite}/{nom}"
        for fin in (".onnx", ".onnx.json"):
            telecharger(base + fin, MODELES / "piper" / (nom + fin))
    print("Modèles prêts.")


def principal_secours():
    sys.path.insert(0, str(RACINE))
    from core import config, cuda  # noqa: E402

    cfg = config.charger()
    config.MODELES.mkdir(exist_ok=True)

    print("1/3  Mot d'activation « Hey Jarvis »…")
    import openwakeword.utils
    openwakeword.utils.download_models(model_names=["hey_jarvis"])

    from core import tts
    voix = tts.nom_depuis_config(cfg["voix"])
    print(f"2/3  Voix « {tts.CATALOGUE[voix]['titre']} »…")
    tts.telecharger(voix)

    from core import stt
    modele = cfg["transcription"]["modele"]
    if stt.est_parakeet(cfg["transcription"]):
        print("3/3  Modèle de transcription Parakeet (~700 Mo la première fois)…")
        stt.telecharger_parakeet()
    else:
        print(f"3/3  Modèle Whisper {modele} (peut être long la première fois)…")
        cuda.preparer()
        from faster_whisper import download_model
        download_model(modele, cache_dir=str(config.MODELES / "whisper"))

    print("Modèles prêts.")


if __name__ == "__main__":
    if "--secours" in sys.argv:
        principal_secours()
    else:
        principal_rust()
