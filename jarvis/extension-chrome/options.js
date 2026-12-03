const TOUS = { origins: ["<all_urls>"] };
const $ = (id) => document.getElementById(id);

async function afficher() {
  const { sitesExclus = [] } = await chrome.storage.local.get("sitesExclus");
  $("liste").value = sitesExclus.join("\n");
  $("defaut").textContent = DOMAINES_EXCLUS_DEFAUT.join(", ");
  $("etat2").textContent = (await chrome.permissions.contains(TOUS)) ? "autorisé" : "non autorisé";
}

$("enregistrer").onclick = async () => {
  const liste = [...new Set($("liste").value.split(/\r?\n/).map(nettoyerDomaine).filter(Boolean))];
  await chrome.storage.local.set({ sitesExclus: liste });
  $("etat").textContent = "enregistré";
  afficher();
};
$("autoriser").onclick = async () => { await chrome.permissions.request(TOUS); afficher(); };
$("retirer").onclick = async () => { await chrome.permissions.remove(TOUS); afficher(); };
afficher();
