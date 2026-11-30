//! Écriture d'un .pptx (PowerPoint 16:9) directement en OOXML : un ZIP (deflate + CRC32 écrits à la main) de
//! fichiers XML écrits à la main. Remplace python-pptx : une diapo de titre (fond bleu, gros titre blanc), puis une
//! diapo par partie (titre bleu + points « • … »), police Calibri, comme `construire_pptx` du Python.

use jarvis_registre::temps::maintenant;
use serde_json::Value;
use std::path::Path;

const BLEU: &str = "1F3A5F";
/// 16:9 en EMU (13,333 po x 7,5 po)
const LARGEUR: i64 = 12_192_000;
const HAUTEUR: i64 = 6_858_000;

fn emu(pouces: f64) -> i64 {
    (pouces * 914_400.0) as i64
}

/// Échappe le texte pour XML et retire ce que XML 1.0 interdit (les retours à la ligne deviennent des espaces).
pub fn xml(texte: &str) -> String {
    let mut s = String::with_capacity(texte.len());
    for c in texte.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            '\'' => s.push_str("&apos;"),
            '\n' | '\r' | '\t' => s.push(' '),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' || ('\u{D800}'..='\u{DFFF}').contains(&c) => {}
            c => s.push(c),
        }
    }
    s
}

// ── ZIP ───────────────────────────────────────────────────
struct Entree {
    nom: String,
    crc: u32,
    taille: u32,
    taille_c: u32,
    decalage: u32,
}

/// Un ZIP en mémoire (méthode deflate, noms ASCII).
pub struct Zip {
    sortie: Vec<u8>,
    entrees: Vec<Entree>,
    heure_dos: u16,
    date_dos: u16,
}

impl Zip {
    pub fn new() -> Zip {
        let m = maintenant();
        Zip {
            sortie: Vec::new(),
            entrees: Vec::new(),
            heure_dos: (m.heure << 11) | (m.minute << 5) | (m.seconde / 2),
            date_dos: (m.annee.saturating_sub(1980) << 9) | (m.mois << 5) | m.jour,
        }
    }

    pub fn ajouter(&mut self, nom: &str, contenu: &[u8]) {
        let crc = crc32fast::hash(contenu);
        let compresse = miniz_oxide::deflate::compress_to_vec(contenu, 6);
        let decalage = self.sortie.len() as u32;
        let o = &mut self.sortie;
        o.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        o.extend_from_slice(&20u16.to_le_bytes()); // version nécessaire
        o.extend_from_slice(&0u16.to_le_bytes()); // drapeaux
        o.extend_from_slice(&8u16.to_le_bytes()); // deflate
        o.extend_from_slice(&self.heure_dos.to_le_bytes());
        o.extend_from_slice(&self.date_dos.to_le_bytes());
        o.extend_from_slice(&crc.to_le_bytes());
        o.extend_from_slice(&(compresse.len() as u32).to_le_bytes());
        o.extend_from_slice(&(contenu.len() as u32).to_le_bytes());
        o.extend_from_slice(&(nom.len() as u16).to_le_bytes());
        o.extend_from_slice(&0u16.to_le_bytes());
        o.extend_from_slice(nom.as_bytes());
        o.extend_from_slice(&compresse);
        self.entrees.push(Entree { nom: nom.to_string(), crc, taille: contenu.len() as u32, taille_c: compresse.len() as u32, decalage });
    }

    pub fn finir(mut self) -> Vec<u8> {
        let debut = self.sortie.len() as u32;
        let entrees = std::mem::take(&mut self.entrees);
        for e in &entrees {
            let o = &mut self.sortie;
            o.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            o.extend_from_slice(&20u16.to_le_bytes()); // créé par
            o.extend_from_slice(&20u16.to_le_bytes()); // version nécessaire
            o.extend_from_slice(&0u16.to_le_bytes());
            o.extend_from_slice(&8u16.to_le_bytes());
            o.extend_from_slice(&self.heure_dos.to_le_bytes());
            o.extend_from_slice(&self.date_dos.to_le_bytes());
            o.extend_from_slice(&e.crc.to_le_bytes());
            o.extend_from_slice(&e.taille_c.to_le_bytes());
            o.extend_from_slice(&e.taille.to_le_bytes());
            o.extend_from_slice(&(e.nom.len() as u16).to_le_bytes());
            o.extend_from_slice(&[0u8; 12]); // extra, commentaire, disque, attributs internes
            o.extend_from_slice(&[0u8; 4]); // attributs externes
            o.extend_from_slice(&e.decalage.to_le_bytes());
            o.extend_from_slice(e.nom.as_bytes());
        }
        let taille_rep = self.sortie.len() as u32 - debut;
        let o = &mut self.sortie;
        o.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        o.extend_from_slice(&[0u8; 4]);
        o.extend_from_slice(&(entrees.len() as u16).to_le_bytes());
        o.extend_from_slice(&(entrees.len() as u16).to_le_bytes());
        o.extend_from_slice(&taille_rep.to_le_bytes());
        o.extend_from_slice(&debut.to_le_bytes());
        o.extend_from_slice(&0u16.to_le_bytes());
        self.sortie
    }
}

// ── les pièces du .pptx ───────────────────────────────────
const ENTETE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const NS: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
const REL_DOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn types(n_diapos: usize) -> String {
    let mut t = format!("{ENTETE}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\
<Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
<Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
<Override PartName=\"/ppt/presProps.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presProps+xml\"/>\
<Override PartName=\"/ppt/viewProps.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml\"/>\
<Override PartName=\"/ppt/tableStyles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
<Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>");
    for i in 1..=n_diapos {
        t.push_str(&format!("<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"));
    }
    t + "</Types>"
}

fn rels_racine() -> String {
    format!("{ENTETE}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{REL_DOC}/officeDocument\" Target=\"ppt/presentation.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
<Relationship Id=\"rId3\" Type=\"{REL_DOC}/extended-properties\" Target=\"docProps/app.xml\"/></Relationships>")
}

fn core(titre: &str) -> String {
    let m = maintenant();
    let date = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", m.annee, m.mois, m.jour, m.heure, m.minute, m.seconde);
    format!("{ENTETE}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
<dc:title>{}</dc:title><dc:creator>Jarvis</dc:creator><cp:lastModifiedBy>Jarvis</cp:lastModifiedBy>\
<dcterms:created xsi:type=\"dcterms:W3CDTF\">{date}</dcterms:created><dcterms:modified xsi:type=\"dcterms:W3CDTF\">{date}</dcterms:modified></cp:coreProperties>", xml(titre))
}

fn app(n_diapos: usize) -> String {
    format!("{ENTETE}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\" xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\">\
<Application>Jarvis</Application><PresentationFormat>Grand écran</PresentationFormat><Slides>{n_diapos}</Slides></Properties>")
}

fn presentation(n_diapos: usize) -> String {
    let mut ids = String::new();
    for i in 1..=n_diapos {
        ids.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + i, 5 + i));
    }
    format!("{ENTETE}<p:presentation {NS} saveSubsetFonts=\"1\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
<p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx=\"{LARGEUR}\" cy=\"{HAUTEUR}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/>\
<p:defaultTextStyle><a:defPPr><a:defRPr lang=\"fr-FR\"/></a:defPPr></p:defaultTextStyle></p:presentation>")
}

fn rels_presentation(n_diapos: usize) -> String {
    let mut r = format!("{ENTETE}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{REL_DOC}/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"{REL_DOC}/presProps\" Target=\"presProps.xml\"/>\
<Relationship Id=\"rId3\" Type=\"{REL_DOC}/viewProps\" Target=\"viewProps.xml\"/>\
<Relationship Id=\"rId4\" Type=\"{REL_DOC}/theme\" Target=\"theme/theme1.xml\"/>\
<Relationship Id=\"rId5\" Type=\"{REL_DOC}/tableStyles\" Target=\"tableStyles.xml\"/>");
    for i in 1..=n_diapos {
        r.push_str(&format!("<Relationship Id=\"rId{}\" Type=\"{REL_DOC}/slide\" Target=\"slides/slide{i}.xml\"/>", 5 + i));
    }
    r + "</Relationships>"
}

fn pres_props() -> String {
    format!("{ENTETE}<p:presentationPr {NS}/>")
}

fn view_props() -> String {
    format!("{ENTETE}<p:viewPr {NS}><p:normalViewPr><p:restoredLeft sz=\"15620\"/><p:restoredTop sz=\"94660\"/></p:normalViewPr><p:slideViewPr><p:cSldViewPr><p:cViewPr varScale=\"1\"><p:scale><a:sx n=\"100\" d=\"100\"/><a:sy n=\"100\" d=\"100\"/></p:scale><p:origin x=\"0\" y=\"0\"/></p:cViewPr><p:guideLst/></p:cSldViewPr></p:slideViewPr><p:gridSpacing cx=\"76200\" cy=\"76200\"/></p:viewPr>")
}

fn table_styles() -> String {
    format!("{ENTETE}<a:tblStyleLst xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" def=\"{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}\"/>")
}

fn groupe_vide() -> &'static str {
    "<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr></p:spTree>"
}

fn master() -> String {
    format!("{ENTETE}<p:sldMaster {NS}><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>{}</p:cSld>\
<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
<p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst>\
<p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz=\"4400\"/></a:lvl1pPr></p:titleStyle><p:bodyStyle><a:lvl1pPr><a:defRPr sz=\"2800\"/></a:lvl1pPr></p:bodyStyle><p:otherStyle><a:defPPr><a:defRPr lang=\"fr-FR\"/></a:defPPr></p:otherStyle></p:txStyles></p:sldMaster>", groupe_vide())
}

fn rels_master() -> String {
    format!("{ENTETE}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{REL_DOC}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"{REL_DOC}/theme\" Target=\"../theme/theme1.xml\"/></Relationships>")
}

/// La mise en page « vide » (celle que le Python utilisait : `slide_layouts[6]`).
fn layout() -> String {
    format!("{ENTETE}<p:sldLayout {NS} type=\"blank\" preserve=\"1\"><p:cSld name=\"Vide\">{}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>", groupe_vide())
}

fn rels_layout() -> String {
    format!("{ENTETE}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL_DOC}/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/></Relationships>")
}

fn rels_diapo() -> String {
    format!("{ENTETE}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL_DOC}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/></Relationships>")
}

fn theme() -> String {
    let style_remplissage = "<a:fillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:fillStyleLst>";
    let trait_ = "<a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>";
    format!("{ENTETE}<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Jarvis\"><a:themeElements>\
<a:clrScheme name=\"Jarvis\"><a:dk1><a:srgbClr val=\"000000\"/></a:dk1><a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1><a:dk2><a:srgbClr val=\"{BLEU}\"/></a:dk2><a:lt2><a:srgbClr val=\"E7E6E6\"/></a:lt2>\
<a:accent1><a:srgbClr val=\"{BLEU}\"/></a:accent1><a:accent2><a:srgbClr val=\"ED7D31\"/></a:accent2><a:accent3><a:srgbClr val=\"A5A5A5\"/></a:accent3><a:accent4><a:srgbClr val=\"FFC000\"/></a:accent4><a:accent5><a:srgbClr val=\"5B9BD5\"/></a:accent5><a:accent6><a:srgbClr val=\"70AD47\"/></a:accent6>\
<a:hlink><a:srgbClr val=\"0563C1\"/></a:hlink><a:folHlink><a:srgbClr val=\"954F72\"/></a:folHlink></a:clrScheme>\
<a:fontScheme name=\"Jarvis\"><a:majorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont><a:minorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme>\
<a:fmtScheme name=\"Jarvis\">{style_remplissage}<a:lnStyleLst>{trait_}{trait_}{trait_}</a:lnStyleLst>\
<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>\
<a:bgFillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme>\
</a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>")
}

/// Un paragraphe : un seul « run » Calibri, taille en points, gras, couleur facultative, espace après facultatif.
fn paragraphe(texte: &str, taille: u32, couleur: Option<&str>, gras: bool, espace_apres: Option<u32>) -> String {
    let ppr = espace_apres.map_or(String::new(), |e| format!("<a:pPr><a:spcAft><a:spcPts val=\"{}\"/></a:spcAft></a:pPr>", e * 100));
    let fond = couleur.map_or(String::new(), |c| format!("<a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill>"));
    format!("<a:p>{ppr}<a:r><a:rPr lang=\"fr-FR\" sz=\"{}\" b=\"{}\" dirty=\"0\">{fond}<a:latin typeface=\"Calibri\"/></a:rPr><a:t>{}</a:t></a:r></a:p>", taille * 100, u8::from(gras), xml(texte))
}

/// Une zone de texte (x, y, largeur, hauteur en pouces) qui renvoie à la ligne.
fn zone_texte(id: u32, x: f64, y: f64, l: f64, h: f64, paragraphes: &str) -> String {
    format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"TextBox {}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>\
<p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>\
<p:txBody><a:bodyPr wrap=\"square\" rtlCol=\"0\"><a:spAutoFit/></a:bodyPr><a:lstStyle/>{paragraphes}</p:txBody></p:sp>", id - 1, emu(x), emu(y), emu(l), emu(h))
}

fn diapo(fond: Option<&str>, formes: &str) -> String {
    let bg = fond.map_or(String::new(), |c| format!("<p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>"));
    let (debut, fin) = groupe_vide().split_at(groupe_vide().len() - "</p:spTree>".len());
    format!("{ENTETE}<p:sld {NS}><p:cSld>{bg}{debut}{formes}{fin}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>")
}

fn texte_de(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Écrit le fichier PowerPoint : une diapo de titre, puis une diapo par partie du plan
/// `{"titre", "diapos": [{"titre", "points": [...]}]}` (déjà nettoyé par `nettoyer_plan`).
pub fn construire_pptx(plan: &Value, chemin: &Path) -> std::io::Result<()> {
    let diapos = plan["diapos"].as_array().cloned().unwrap_or_default();
    let n = diapos.len() + 1;
    let mut zip = Zip::new();
    zip.ajouter("[Content_Types].xml", types(n).as_bytes());
    zip.ajouter("_rels/.rels", rels_racine().as_bytes());
    zip.ajouter("docProps/core.xml", core(&texte_de(&plan["titre"])).as_bytes());
    zip.ajouter("docProps/app.xml", app(n).as_bytes());
    zip.ajouter("ppt/presentation.xml", presentation(n).as_bytes());
    zip.ajouter("ppt/_rels/presentation.xml.rels", rels_presentation(n).as_bytes());
    zip.ajouter("ppt/presProps.xml", pres_props().as_bytes());
    zip.ajouter("ppt/viewProps.xml", view_props().as_bytes());
    zip.ajouter("ppt/tableStyles.xml", table_styles().as_bytes());
    zip.ajouter("ppt/theme/theme1.xml", theme().as_bytes());
    zip.ajouter("ppt/slideMasters/slideMaster1.xml", master().as_bytes());
    zip.ajouter("ppt/slideMasters/_rels/slideMaster1.xml.rels", rels_master().as_bytes());
    zip.ajouter("ppt/slideLayouts/slideLayout1.xml", layout().as_bytes());
    zip.ajouter("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels_layout().as_bytes());

    // Diapo de titre : fond bleu, gros titre blanc
    let titre = zone_texte(2, 1.0, 2.4, 11.3, 2.6, &paragraphe(&texte_de(&plan["titre"]), 48, Some("FFFFFF"), true, None));
    zip.ajouter("ppt/slides/slide1.xml", diapo(Some(BLEU), &titre).as_bytes());
    zip.ajouter("ppt/slides/_rels/slide1.xml.rels", rels_diapo().as_bytes());

    // Une diapo par partie
    for (i, part) in diapos.iter().enumerate() {
        let t = zone_texte(2, 0.8, 0.5, 11.7, 1.2, &paragraphe(&texte_de(&part["titre"]), 36, Some(BLEU), true, None));
        let points: String = part["points"].as_array().into_iter().flatten().map(|p| paragraphe(&format!("• {}", texte_de(p)), 26, None, false, Some(14))).collect();
        let points = if points.is_empty() { "<a:p/>".to_string() } else { points };
        let corps = zone_texte(3, 0.9, 1.9, 11.5, 5.0, &points);
        zip.ajouter(&format!("ppt/slides/slide{}.xml", i + 2), diapo(None, &format!("{t}{corps}")).as_bytes());
        zip.ajouter(&format!("ppt/slides/_rels/slide{}.xml.rels", i + 2), rels_diapo().as_bytes());
    }
    std::fs::write(chemin, zip.finir())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// Relit un ZIP : (nom, contenu décompressé), en vérifiant les CRC.
    pub fn lire_zip(octets: &[u8]) -> Vec<(String, Vec<u8>)> {
        let u16_ = |o: usize| u16::from_le_bytes([octets[o], octets[o + 1]]) as usize;
        let u32_ = |o: usize| u32::from_le_bytes([octets[o], octets[o + 1], octets[o + 2], octets[o + 3]]);
        let fin = (0..octets.len() - 3).rev().find(|&i| u32_(i) == 0x0605_4b50).expect("fin de répertoire");
        let (n, mut o) = (u16_(fin + 10), u32_(fin + 16) as usize);
        let mut sortie = Vec::new();
        for _ in 0..n {
            assert_eq!(u32_(o), 0x0201_4b50);
            let (crc, tc, tt, ln, decalage) = (u32_(o + 16), u32_(o + 20) as usize, u32_(o + 24) as usize, u16_(o + 28), u32_(o + 42) as usize);
            let nom = String::from_utf8(octets[o + 46..o + 46 + ln].to_vec()).unwrap();
            assert_eq!(u32_(decalage), 0x0403_4b50);
            let debut = decalage + 30 + u16_(decalage + 26) + u16_(decalage + 28);
            let contenu = miniz_oxide::inflate::decompress_to_vec(&octets[debut..debut + tc]).expect("deflate");
            assert_eq!(contenu.len(), tt);
            assert_eq!(crc32fast::hash(&contenu), crc, "{nom}");
            sortie.push((nom, contenu));
            o += 46 + ln;
        }
        sortie
    }

    #[test]
    fn zip_relisible() {
        let mut z = Zip::new();
        z.ajouter("a.txt", b"bonjour bonjour bonjour");
        z.ajouter("dossier/b.xml", "é".repeat(5000).as_bytes());
        let f = lire_zip(&z.finir());
        assert_eq!(f[0], ("a.txt".to_string(), b"bonjour bonjour bonjour".to_vec()));
        assert_eq!(f[1].1.len(), 10000);
    }

    #[test]
    fn echappement() {
        assert_eq!(xml("R&D <b> \"x\" 'y'\nligne\u{1}"), "R&amp;D &lt;b&gt; &quot;x&quot; &apos;y&apos; ligne");
    }

    #[test]
    fn pptx_complet_et_xml_equilibre() {
        let plan = json!({"titre": "Les volcans & la lave", "diapos": [
            {"titre": "Qu'est-ce que c'est ?", "points": ["Une montagne <chaude>", "Elle crache de la lave"]},
            {"titre": "Sans points", "points": []}]});
        let d = std::env::temp_dir().join(format!("jarvis-pptx-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("Présentation - volcans.pptx");
        construire_pptx(&plan, &f).unwrap();
        let fichiers = lire_zip(&std::fs::read(&f).unwrap());
        let noms: Vec<&str> = fichiers.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(noms[0], "[Content_Types].xml");
        for attendu in ["ppt/presentation.xml", "ppt/slides/slide1.xml", "ppt/slides/slide3.xml", "ppt/slides/_rels/slide3.xml.rels", "ppt/theme/theme1.xml"] {
            assert!(noms.contains(&attendu), "{attendu}");
        }
        assert_eq!(noms.iter().filter(|n| n.starts_with("ppt/slides/slide")).count(), 3);
        for (nom, c) in &fichiers {
            let t = String::from_utf8(c.clone()).unwrap();
            assert!(t.starts_with("<?xml"), "{nom}");
            assert_eq!(balises_equilibrees(&t), Ok(()), "{nom}");
        }
        let s2 = String::from_utf8(fichiers.iter().find(|(n, _)| n == "ppt/slides/slide2.xml").unwrap().1.clone()).unwrap();
        assert!(s2.contains("• Une montagne &lt;chaude&gt;") && s2.contains("sz=\"2600\""));
        if let Ok(sortie) = std::env::var("JARVIS_PPTX_SORTIE") {
            std::fs::copy(&f, sortie).unwrap(); // pour relire avec python-pptx
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// Vérifie qu'un XML est bien parenthésé (balises ouvrantes/fermantes), sans parseur.
    pub fn balises_equilibrees(t: &str) -> Result<(), String> {
        let mut pile: Vec<String> = Vec::new();
        let mut i = 0;
        while let Some(p) = t[i..].find('<') {
            let debut = i + p;
            let fin = t[debut..].find('>').ok_or("balise non fermée")? + debut;
            let b = &t[debut + 1..fin];
            i = fin + 1;
            if b.starts_with('?') || b.starts_with('!') {
                continue;
            }
            if let Some(nom) = b.strip_prefix('/') {
                match pile.pop() {
                    Some(o) if o == nom.trim() => {}
                    autre => return Err(format!("</{nom}> attendu après {autre:?}")),
                }
            } else if !b.ends_with('/') {
                pile.push(b.split_whitespace().next().unwrap_or("").to_string());
            }
        }
        if pile.is_empty() { Ok(()) } else { Err(format!("non fermées : {pile:?}")) }
    }
}
