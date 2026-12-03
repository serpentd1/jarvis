// Jarvis — pont Chrome : relie l'extension à Jarvis (ws://127.0.0.1:47801/extension).
// Jarvis envoie des commandes ({commande, id}) ; on répond {type: "reponse", id, ok, ...}.
// Les onglets (Discord, vidéos) nous envoient des événements qu'on transmet à Jarvis.

importScripts("exclusions.js");

const ADRESSE = "ws://127.0.0.1:47801/extension";
let ws = null;

// Sites exclus : on ne lit rien, on n'envoie rien (liste par défaut + celle des options).
let sitesExclus = [];
chrome.storage.local.get("sitesExclus").then((r) => { sitesExclus = r.sitesExclus || []; });
chrome.storage.onChanged.addListener((c) => { if (c.sitesExclus) sitesExclus = c.sitesExclus.newValue || []; });
const exclu = (o) => estExclu(o && o.url, sitesExclus);
const TOUS_LES_SITES = { origins: ["<all_urls>"] };

// Clic sur l'icône : autorise (activeTab) la lecture vidéo sur l'onglet affiché.
chrome.action.onClicked.addListener(async (onglet) => {
  if (!onglet || exclu(onglet)) return;
  try { await chrome.scripting.executeScript({ target: { tabId: onglet.id }, files: ["video.js"] }); } catch (e) { /* page protégée */ }
});

function connecter() {
  if (ws && (ws.readyState === WebSocket.CONNECTING || ws.readyState === WebSocket.OPEN)) return;
  try {
    ws = new WebSocket(ADRESSE);
  } catch (e) {
    ws = null;
    return;
  }
  ws.onopen = () => {
    envoyer({ type: "bonjour", version: chrome.runtime.getManifest().version });
    chrome.action.setBadgeText({ text: "" });
    chrome.action.setTitle({ title: "Jarvis : connecté" });
  };
  ws.onclose = () => {
    ws = null;
    chrome.action.setBadgeText({ text: "off" });
    chrome.action.setBadgeBackgroundColor({ color: "#888" });
    chrome.action.setTitle({ title: "Jarvis : pas lancé" });
  };
  ws.onerror = () => {};
  ws.onmessage = async (ev) => {
    let m;
    try { m = JSON.parse(ev.data); } catch (e) { return; }
    if (m.type === "ping") return envoyer({ type: "pong" });
    if (!m.commande) return;
    let rep;
    try {
      rep = await traiter(m);
    } catch (e) {
      rep = { ok: false, erreur: String((e && e.message) || e) };
    }
    envoyer({ type: "reponse", id: m.id, ...rep });
  };
}

function envoyer(objet) {
  if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(objet));
}

// Réveil régulier : se reconnecte si Jarvis a redémarré.
chrome.alarms.create("jarvis", { periodInMinutes: 0.5 });
chrome.alarms.onAlarm.addListener(connecter);
chrome.runtime.onStartup.addListener(connecter);
chrome.runtime.onInstalled.addListener(connecter);
connecter();

// Événements venant des onglets (nouveau message Discord…)
chrome.runtime.onMessage.addListener((msg) => {
  connecter();
  if (msg && msg.type === "discord_message") envoyer(msg);
});

// ── commandes de Jarvis ─────────────────────────────────────
async function traiter(m) {
  if (m.commande === "video") return await commandeVideo(m);
  if (m.commande === "discord_envoyer" || m.commande === "discord_appeler") return await commandeDiscord(m);
  if (m.commande === "onglets") {
    const onglets = await chrome.tabs.query({});
    return { ok: true, onglets: onglets.filter((o) => !exclu(o)).map((o) => ({ titre: o.title, url: o.url, son: o.audible })) };
  }
  if (m.commande === "onglet_aller" || m.commande === "onglet_fermer" || m.commande === "onglet_doublons") {
    return await commandeOnglet(m);
  }
  if (m.commande === "ouvrir") return await ouvrir(m.url);
  if (m.commande === "onglet_texte") return await texteOnglet();
  if (m.commande === "onglet_capture") return await captureOnglet();
  return { ok: false, erreur: "commande inconnue : " + m.commande };
}

// ── onglets : « ferme l'onglet Pronote », « remets-moi sur YouTube », « ferme les onglets en double » ──
function cle(s) {
  return (s || "").normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase().replace(/\s+/g, "");
}

function correspond(onglet, cherche) {
  const c = cle(cherche);
  return !!c && (cle(onglet.title).includes(c) || cle(onglet.url).includes(c));
}

// L'onglet affiché d'abord, puis le plus récemment utilisé.
function plusRecentDabord(a, b) {
  return (b.active - a.active) || ((b.lastAccessed || 0) - (a.lastAccessed || 0));
}

async function commandeOnglet(m) {
  const tous = (await chrome.tabs.query({})).filter((o) => /^(https?|file):/.test(o.url || "") && !exclu(o)).sort(plusRecentDabord);
  if (m.commande === "onglet_doublons") {
    const vus = new Set();
    const aFermer = [];
    for (const o of tous) {
      const adresse = (o.url || "").split("#")[0];
      if (vus.has(adresse)) aFermer.push(o.id);
      else vus.add(adresse);
    }
    if (aFermer.length) await chrome.tabs.remove(aFermer);
    return { ok: true, fermes: aFermer.length };
  }
  const trouves = tous.filter((o) => correspond(o, m.cherche));
  if (!trouves.length) return { ok: false, erreur: "aucun onglet", trouves: 0 };
  if (m.commande === "onglet_aller") {
    const o = trouves[0];
    await chrome.tabs.update(o.id, { active: true });
    const fenetre = await chrome.windows.get(o.windowId);
    await chrome.windows.update(o.windowId, fenetre.state === "minimized" ? { state: "normal", focused: true } : { focused: true });
    return { ok: true, titre: o.title };
  }
  // onglet_fermer : tous ceux qui correspondent, ou tous sauf le plus récent (« garde un seul YouTube »)
  const aFermer = (m.garder_un ? trouves.slice(1) : trouves).map((o) => o.id);
  if (aFermer.length) await chrome.tabs.remove(aFermer);
  return { ok: true, fermes: aFermer.length, garde: m.garder_un ? trouves[0].title : "" };
}

// ── pour l'IA : ouvrir une adresse, lire ou regarder l'onglet affiché ──
async function ongletAffiche() {
  const [o] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  if (!o) throw new Error("aucun onglet ouvert dans Chrome");
  return o;
}

async function ouvrir(url) {
  if (!/^https?:\/\//.test(url || "")) return { ok: false, erreur: "adresse invalide" };
  const o = await chrome.tabs.create({ url, active: true });
  await chrome.windows.update(o.windowId, { focused: true });
  return { ok: true };
}

async function texteOnglet() {
  const o = await ongletAffiche();
  if (exclu(o)) return { ok: false, erreur: "site exclu (banque, paiement ou webmail) : Jarvis ne le lit pas" };
  if (!/^(https?|file):/.test(o.url || "")) return { ok: true, titre: o.title, url: o.url, texte: "" };
  const [r] = await chrome.scripting.executeScript({
    target: { tabId: o.id },
    func: () => (document.body ? document.body.innerText : ""),
  });
  const texte = ((r && r.result) || "").replace(/\n{3,}/g, "\n\n").slice(0, 20000);
  return { ok: true, titre: o.title, url: o.url, texte };
}

async function captureOnglet() {
  const o = await ongletAffiche();
  if (exclu(o)) return { ok: false, erreur: "site exclu (banque, paiement ou webmail) : Jarvis ne le regarde pas" };
  const image = await chrome.tabs.captureVisibleTab(o.windowId, { format: "jpeg", quality: 60 });
  return { ok: true, titre: o.title, url: o.url, image: image.replace(/^data:image\/\w+;base64,/, "") };
}

async function commandeVideo(m) {
  // L'onglet qui fait du bruit d'abord, puis l'onglet affiché, puis les autres.
  const bruyants = await chrome.tabs.query({ audible: true });
  const actifs = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  const tous = await chrome.tabs.query({});
  const vus = new Set();
  const ordre = [...bruyants, ...actifs, ...tous].filter((o) => !vus.has(o.id) && vus.add(o.id) && /^https?:/.test(o.url || "") && !exclu(o));
  const partout = await chrome.permissions.contains(TOUS_LES_SITES);
  let refuse = false;
  for (const onglet of ordre.slice(0, 15)) {
    try {
      // video.js n'est plus injecté d'office partout : on l'ajoute à la demande (sans doublon).
      try { await chrome.scripting.executeScript({ target: { tabId: onglet.id }, files: ["video.js"] }); }
      catch (e) { refuse = true; continue; }
      const rep = await chrome.tabs.sendMessage(onglet.id, { type: "video", action: m.action, valeur: m.valeur });
      if (rep && rep.ok) return { ...rep, onglet: onglet.title };
    } catch (e) {
      // pas de vidéo dans cet onglet (ou page sans l'extension) : onglet suivant
    }
  }
  return { ok: false, erreur: refuse && !partout
    ? "Chrome n'a pas autorisé l'accès : clique sur l'icône Jarvis dans l'onglet de la vidéo, ou autorise tous les sites dans les options de l'extension"
    : "aucune vidéo trouvée dans Chrome" };
}

async function commandeDiscord(m) {
  const onglets = await chrome.tabs.query({ url: "https://discord.com/*" });
  if (!onglets.length) return { ok: false, erreur: "aucun onglet Discord ouvert dans Chrome" };
  try {
    return await chrome.tabs.sendMessage(onglets[0].id, { type: m.commande, destinataire: m.destinataire, texte: m.texte });
  } catch (e) {
    return { ok: false, erreur: "recharge l'onglet Discord (F5) pour activer l'extension" };
  }
}
