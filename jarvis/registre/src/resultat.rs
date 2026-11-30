//! Ce que renvoie un outil : l'équivalent de `modules.Resultat`.

/// Action à faire si l'utilisateur répond « oui » à la question posée par un outil.
pub type Confirmation = Box<dyn FnOnce() -> Resultat + Send>;

/// Résultat d'un outil.
pub struct Resultat {
    /// Phrase dite à voix haute.
    pub dire: String,
    pub ok: bool,
    /// Si présent, `dire` est une question oui/non : l'hôte garde cette action jusqu'à `/cerveau/confirmer`.
    pub confirmer: Option<Confirmation>,
    /// Ce qui est dit si l'utilisateur répond « non ».
    pub annuler: String,
    /// Données pour l'IA (résultats web, texte d'une page…) : elle rédige alors la réponse parlée (2e tour).
    pub pour_ia: String,
    /// Images en base64 (JPEG ou PNG) montrées à l'IA au 2e tour.
    pub images: Vec<String>,
}

impl Resultat {
    /// Un résultat qui réussit et dit `texte`.
    pub fn dire(texte: impl Into<String>) -> Resultat {
        Resultat { dire: texte.into(), ok: true, confirmer: None, annuler: "D'accord, j'annule.".into(), pour_ia: String::new(), images: Vec::new() }
    }

    /// Un résultat en échec (`ok = false`) qui dit `texte`.
    pub fn echec(texte: impl Into<String>) -> Resultat {
        Resultat { ok: false, ..Resultat::dire(texte) }
    }

    /// Pose une question oui/non (`question`) ; `si_oui` s'exécute à la confirmation, `si_non` est dit sinon.
    pub fn question(question: impl Into<String>, si_non: impl Into<String>, si_oui: impl FnOnce() -> Resultat + Send + 'static) -> Resultat {
        Resultat { confirmer: Some(Box::new(si_oui)), annuler: si_non.into(), ..Resultat::dire(question) }
    }

    /// Ajoute des données pour l'IA.
    pub fn avec_pour_ia(mut self, donnees: impl Into<String>) -> Resultat {
        self.pour_ia = donnees.into();
        self
    }

    /// Ajoute des images (base64) pour l'IA.
    pub fn avec_images(mut self, images: Vec<String>) -> Resultat {
        self.images = images;
        self
    }
}
