"""Les voix de Jarvis (catalogue) : sans aucune bibliothèque audio ni d'IA, pour que le mode « sans voix » du moteur
(la voix est alors dans JarvisVoix.exe) puisse les lister. `core/tts.py` les réutilise."""
from . import config

CATALOGUE = {
    "denise": {"moteur": "edge", "voix": "fr-FR-DeniseNeural", "titre": "Denise (femme, en ligne)"},
    "henri": {"moteur": "edge", "voix": "fr-FR-HenriNeural", "titre": "Henri (homme, en ligne)"},
    "vivienne": {"moteur": "edge", "voix": "fr-FR-VivienneMultilingualNeural", "titre": "Vivienne (femme, en ligne)"},
    "remy": {"moteur": "edge", "voix": "fr-FR-RemyMultilingualNeural", "titre": "Rémy (homme, en ligne)"},
    "siwis_hd": {"moteur": "kokoro", "voix": "ff_siwis", "titre": "Siwis HD (femme, la plus naturelle)"},
    "jarvis": {"moteur": "kokoro", "voix": "bm_george", "titre": "Jarvis (homme, accent anglais, expérimental)"},
    "tom": {"moteur": "piper", "modele": "fr_FR-tom-medium", "titre": "Tom (homme)"},
    "pierre": {"moteur": "piper", "modele": "fr_FR-upmc-medium", "locuteur": "pierre", "titre": "Pierre (homme)"},
    "jessica": {"moteur": "piper", "modele": "fr_FR-upmc-medium", "locuteur": "jessica", "titre": "Jessica (femme)"},
    "siwis": {"moteur": "piper", "modele": "fr_FR-siwis-medium", "titre": "Siwis (femme, rapide)"},
}
KOKORO_URL = "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/"
KOKORO_FICHIERS = ("kokoro-v1.0.onnx", "voices-v1.0.bin")
DOSSIER_KOKORO = config.MODELES / "kokoro"
DOSSIER_PIPER = config.MODELES / "piper"


def nom_depuis_config(cfg: dict) -> str:
    """Le nom de la voix choisie (accepte aussi l'ancien réglage « modele = fr_FR-… »)."""
    nom = str(cfg.get("voix") or "").strip().lower()
    if nom in CATALOGUE:
        return nom
    edge = next((n for n, v in CATALOGUE.items() if v["moteur"] == "edge" and v["voix"].lower() == nom), None)
    if edge:
        return edge
    ancien = str(cfg.get("modele") or "")
    return next((n for n, v in CATALOGUE.items() if v.get("modele") == ancien and "locuteur" not in v), "siwis_hd")


def est_telechargee(nom: str) -> bool:
    v = CATALOGUE[nom]
    if v["moteur"] == "edge":
        return True
    if v["moteur"] == "kokoro":
        return all((DOSSIER_KOKORO / f).is_file() for f in KOKORO_FICHIERS)
    return (DOSSIER_PIPER / f"{v['modele']}.onnx").is_file()
