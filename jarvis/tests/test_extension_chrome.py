"""Extension Chrome : pas de <all_urls> d'office, sites sensibles exclus."""
import json
import shutil
import subprocess
from pathlib import Path

import pytest

EXT = Path(__file__).resolve().parents[1] / "extension-chrome"


def _manifeste():
    return json.loads((EXT / "manifest.json").read_text(encoding="utf-8"))


def test_pas_de_acces_tous_sites_d_office():
    m = _manifeste()
    assert "<all_urls>" not in m["host_permissions"]
    assert "activeTab" in m["permissions"]
    assert "<all_urls>" in m["optional_host_permissions"]
    for cs in m["content_scripts"]:
        assert "<all_urls>" not in cs["matches"]


def test_fichiers_references_existent():
    m = _manifeste()
    assert (EXT / m["options_page"]).exists()
    for cs in m["content_scripts"]:
        for f in cs["js"]:
            assert (EXT / f).exists()


@pytest.mark.skipif(shutil.which("node") is None, reason="node absent")
def test_sites_exclus():
    js = (
        "const {estExclu}=require('./exclusions.js');"
        "console.log(JSON.stringify(["
        "estExclu('https://mail.google.com/mail/u/0'),"
        "estExclu('https://www.paypal.com/signin'),"
        "estExclu('https://client.labanquepostale.fr/x'),"
        "estExclu('https://www.youtube.com/watch'),"
        "estExclu('https://notpaypal.com/'),"
        "estExclu('https://monsite.fr/a',['monsite.fr']),"
        "estExclu('chrome://extensions')]))"
    )
    sortie = subprocess.run(["node", "-e", js], cwd=EXT, capture_output=True, text=True, check=True).stdout
    assert json.loads(sortie) == [True, True, True, False, False, True, False]
