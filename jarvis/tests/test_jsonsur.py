"""core/jsonsur.py : lecture/écriture sûres des JSON (fichier abîmé, .bak, jamais de contenu vide)."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from core import jsonsur, stockage  # noqa: E402


def test_fichier_absent_donne_le_defaut(tmp_path):
    assert jsonsur.lire(tmp_path / "x.json", {"a": 1}) == {"a": 1}
    assert list(tmp_path.iterdir()) == []


def test_ecrire_puis_lire_et_garder_la_version_precedente(tmp_path):
    f = tmp_path / "x.json"
    assert jsonsur.ecrire(f, {"v": 1}) and jsonsur.ecrire(f, {"v": 2})
    assert jsonsur.lire(f, None) == {"v": 2}
    assert json.loads((tmp_path / "x.json.bak").read_text(encoding="utf-8")) == {"v": 1}
    assert sorted(p.name for p in tmp_path.iterdir()) == ["x.json", "x.json.bak"]       # pas de .tmp qui traîne


def test_refuse_none_et_garde_le_fichier(tmp_path):
    f = tmp_path / "x.json"
    jsonsur.ecrire(f, {"v": 1})
    assert jsonsur.ecrire(f, None) is False
    assert jsonsur.lire(f, None) == {"v": 1}
    assert jsonsur.ecrire(f, []) is True                  # « plus aucun rappel » reste une vraie valeur
    assert jsonsur.lire(f, None) == []


def test_donnees_non_serialisables_ne_touchent_pas_le_fichier(tmp_path):
    f = tmp_path / "x.json"
    jsonsur.ecrire(f, {"v": 1})
    try:
        jsonsur.ecrire(f, {"v": object()})
    except TypeError:
        pass
    assert jsonsur.lire(f, None) == {"v": 1}
    assert sorted(p.name for p in tmp_path.iterdir()) == ["x.json"]


def test_fichier_abime_mis_de_cote_et_restaure_depuis_le_bak(tmp_path):
    f = tmp_path / "x.json"
    jsonsur.ecrire(f, {"v": 1})
    jsonsur.ecrire(f, {"v": 2})                              # .bak = v1
    f.write_text('{"v": 2, "coupé', encoding="utf-8")        # coupure de courant
    assert jsonsur.lire(f, {"defaut": True}) == {"v": 1}
    assert (tmp_path / "x.json.corrompu").read_text(encoding="utf-8").startswith('{"v": 2')
    assert json.loads(f.read_text(encoding="utf-8")) == {"v": 1}          # remis en place


def test_fichier_abime_sans_bak_donne_le_defaut_et_horodate_le_second(tmp_path):
    f = tmp_path / "x.json"
    f.write_text("", encoding="utf-8")                       # vide = abîmé
    assert jsonsur.lire(f, [1]) == [1]
    assert (tmp_path / "x.json.corrompu").exists() and not f.exists()
    f.write_text("{pas du json", encoding="utf-8")
    assert jsonsur.lire(f, [2]) == [2]
    noms = sorted(p.name for p in tmp_path.iterdir())
    assert len(noms) == 2 and noms[0] == "x.json.corrompu" and noms[1].startswith("x.json.corrompu-")


def test_bak_abime_aussi(tmp_path):
    f = tmp_path / "x.json"
    f.write_text("{", encoding="utf-8")
    (tmp_path / "x.json.bak").write_text("[", encoding="utf-8")
    assert jsonsur.lire(f, "défaut") == "défaut"


def test_fichier_abime_n_ecrase_pas_la_bonne_sauvegarde(tmp_path):
    f = tmp_path / "x.json"
    jsonsur.ecrire(f, {"v": 1})
    jsonsur.ecrire(f, {"v": 2})                              # .bak = v1
    f.write_text("{", encoding="utf-8")
    jsonsur.ecrire(f, {"v": 3})                              # écrit par-dessus l'abîmé : le .bak v1 reste
    assert json.loads((tmp_path / "x.json.bak").read_text(encoding="utf-8")) == {"v": 1}


def test_stockage_abime_repart_proprement(monkeypatch, tmp_path):
    monkeypatch.setattr(stockage, "DOSSIER", tmp_path)
    s = stockage.Stockage("rappels", [])
    with s as d:
        d.append({"texte": "pain"})
    (tmp_path / "rappels.json").write_text("[{", encoding="utf-8")
    s2 = stockage.Stockage("rappels", [])
    assert s2.donnees == []                                  # défaut (pas de .bak : un seul enregistrement)
    assert (tmp_path / "rappels.json.corrompu").exists()
    with s2 as d:
        d.append({"texte": "lait"})
        d.append({"texte": "oeufs"})
    assert [x["texte"] for x in stockage.Stockage("rappels", []).donnees] == ["lait", "oeufs"]
