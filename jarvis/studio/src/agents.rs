//! Les agents de Studio. Pour l'étape 1 il n'y a qu'un agent actif, « Jarvis » ; les autres sont annoncés « bientôt ».
//! Un agent aura plus tard son prompt, ses outils autorisés et son niveau d'autorisation maximal.

pub struct Agent {
    pub id: &'static str,
    pub nom: &'static str,
    pub icone: &'static str,
    pub description: &'static str,
    pub disponible: bool,
    /// Ajouté au prompt système quand cet agent est choisi.
    pub consigne: &'static str,
}

pub const AGENTS: [Agent; 5] = [
    Agent { id: "jarvis", nom: "Jarvis", icone: "✨", description: "Assistant général, relié à l'application Jarvis", disponible: true, consigne: "" },
    Agent { id: "chercheur", nom: "Chercheur", icone: "🔎", description: "Recherche sur le web", disponible: false, consigne: "" },
    Agent { id: "fichiers", nom: "Fichiers", icone: "📁", description: "Lire et ranger des fichiers", disponible: false, consigne: "" },
    Agent { id: "systeme", nom: "Système", icone: "🖥", description: "Piloter le PC", disponible: false, consigne: "" },
    Agent { id: "code", nom: "Code", icone: "💻", description: "Écrire et corriger du code", disponible: false, consigne: "" },
];

pub fn par_id(id: &str) -> &'static Agent {
    AGENTS.iter().find(|a| a.id == id).unwrap_or(&AGENTS[0])
}
