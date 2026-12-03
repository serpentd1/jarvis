// Sites où l'extension ne lit et n'envoie RIEN (banques, paiement, webmails).
// Partagé par background.js (importScripts) et la page d'options.
// La liste de l'utilisateur (chrome.storage.local, clé « sitesExclus ») s'ajoute à celle-ci.
var DOMAINES_EXCLUS_DEFAUT = [
  // banques françaises
  "credit-agricole.fr", "ca-paris.fr", "labanquepostale.fr", "bnpparibas.net", "bnpparibas.com",
  "societegenerale.fr", "sg.fr", "lcl.fr", "caisse-epargne.fr", "banquepopulaire.fr",
  "creditmutuel.fr", "cic.fr", "cmb.fr", "boursorama.com", "boursobank.com", "hellobank.fr",
  "fortuneo.fr", "ing.fr", "monabanq.com", "revolut.com", "n26.com", "qonto.com", "lydia-app.com",
  "banque-france.fr", "axa.fr", "mma.fr", "macif.fr",
  // paiement
  "paypal.com", "paypal.me", "stripe.com", "checkout.stripe.com", "pay.google.com", "wise.com",
  // webmails
  "mail.google.com", "outlook.live.com", "outlook.office.com", "outlook.office365.com",
  "mail.yahoo.com", "mail.proton.me", "proton.me", "protonmail.com", "orange.fr", "mail.ovh.net",
  "webmail.free.fr", "webmail.sfr.fr", "mail.laposte.net", "mail.icloud.com", "icloud.com",
  // impôts / santé
  "impots.gouv.fr", "ameli.fr", "franceconnect.gouv.fr",
];

function nettoyerDomaine(s) {
  s = String(s || "").trim().toLowerCase();
  s = s.replace(/^[a-z]+:\/\//, "").replace(/^www\./, "");
  return s.split(/[\/?#]/)[0].replace(/:\d+$/, "");
}

// true si l'adresse appartient à un domaine exclu (ou à l'un de ses sous-domaines).
function estExclu(url, perso) {
  let hote = "";
  try { hote = new URL(url).hostname.toLowerCase().replace(/^www\./, ""); } catch (e) { return false; }
  const liste = DOMAINES_EXCLUS_DEFAUT.concat((perso || []).map(nettoyerDomaine)).filter(Boolean);
  return liste.some((d) => hote === d || hote.endsWith("." + d));
}

if (typeof module !== "undefined") module.exports = { DOMAINES_EXCLUS_DEFAUT, nettoyerDomaine, estExclu };
