//! L'heure locale de Windows (sans dépendance), pour les modules qui disent l'heure ou la date.

/// Date et heure locales.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Maintenant {
    pub annee: u16,
    /// 1 à 12
    pub mois: u16,
    pub jour: u16,
    /// 0 = lundi … 6 = dimanche (comme `datetime.weekday()`)
    pub jour_semaine: u16,
    pub heure: u16,
    pub minute: u16,
    pub seconde: u16,
}

pub const JOURS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
pub const MOIS: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];

/// La date et l'heure locales (`datetime.now()`).
pub fn maintenant() -> Maintenant {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    Maintenant {
        annee: t.wYear,
        mois: t.wMonth,
        jour: t.wDay,
        jour_semaine: (t.wDayOfWeek + 6) % 7, // Windows : 0 = dimanche
        heure: t.wHour,
        minute: t.wMinute,
        seconde: t.wSecond,
    }
}
