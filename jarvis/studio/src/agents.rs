//! L'agent général « Jarvis ». Les autres agents de la barre latérale sont les BOTS (`bots.rs`) : chacun a son prompt,
//! ses outils autorisés, son modèle préféré et son niveau d'autonomie. Une conversation avec un bot a l'agent « bot:<id> ».

pub struct Agent {
    pub id: &'static str,
    pub nom: &'static str,
    pub icone: &'static str,
    pub description: &'static str,
    /// Ajouté au prompt système quand cet agent est choisi.
    pub consigne: &'static str,
}

pub const AGENTS: [Agent; 1] = [Agent { id: "jarvis", nom: "Jarvis", icone: "✨", description: "Assistant général, relié à l'application Jarvis", consigne: "" }];

pub fn par_id(id: &str) -> &'static Agent {
    AGENTS.iter().find(|a| a.id == id).unwrap_or(&AGENTS[0])
}

/// L'identifiant de conversation d'un bot.
pub fn agent_bot(bot_id: &str) -> String {
    format!("bot:{bot_id}")
}

/// « bot:chercheur » → « chercheur ».
pub fn id_du_bot(agent: &str) -> Option<&str> {
    agent.strip_prefix("bot:")
}
