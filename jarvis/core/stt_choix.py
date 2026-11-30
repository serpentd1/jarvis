"""Les choix de transcription (noms et titres) : sans numpy ni modèle, pour le mode « sans voix » du moteur."""

# Les choix proposés dans les Paramètres et à la voix (« passe sur Whisper »).
CHOIX = [{"valeur": "francais", "titre": "Whisper français"},
         {"valeur": "parakeet", "titre": "Parakeet"},
         {"valeur": "large-v3-turbo", "titre": "Whisper"}]


def titre(modele: str) -> str:
    m = str(modele).lower()
    if m.startswith("francais"):
        return "Whisper français"
    return "Parakeet" if m.startswith("parakeet") else "Whisper"


def est_parakeet(cfg: dict) -> bool:
    return str(cfg.get("modele", "")).lower().startswith("parakeet")
