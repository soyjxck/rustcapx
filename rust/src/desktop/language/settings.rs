//! German, French and Spanish texts of Settings.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Unsaved settings" => Some([
            "Nicht gespeicherte Optionen",
            "Réglages non enregistrés",
            "Ajustes sin guardar",
        ]),
        "Changes are saved automatically, separately from CapFrameX." => Some([
            "Änderungen werden automatisch gespeichert, getrennt von CapFrameX.",
            "Les modifications sont enregistrées automatiquement, séparément de CapFrameX.",
            "Los cambios se guardan automáticamente, por separado de los de CapFrameX.",
        ]),
        "Your last changes to the settings are not saved." => Some([
            "Die letzten Änderungen an den Optionen sind nicht gespeichert.",
            "Les derniers changements de réglages ne sont pas enregistrés.",
            "Los últimos cambios en los ajustes no se han guardado.",
        ]),
        "Restore defaults…" => Some([
            "Zurücksetzen…",
            "Réglages par défaut…",
            "Restablecer ajustes…",
        ]),
        "Reset all settings, shortcuts and the overlay layout? Recordings and game profiles stay." => {
            Some([
                "Alle Optionen, Tastenkürzel und das Overlay-Layout zurücksetzen? Aufnahmen und Spielprofile bleiben erhalten.",
                "Réinitialiser tous les réglages, les raccourcis et la disposition du HUD ? Les captures et les profils de jeu sont conservés.",
                "¿Restablecer todos los ajustes, los atajos y el diseño del HUD? Las capturas y los perfiles de juego se conservan.",
            ])
        }
        "Defaults restored." => Some([
            "Standardwerte wiederhergestellt.",
            "Réglages par défaut rétablis.",
            "Valores predeterminados restaurados.",
        ]),
        "Enable Global hotkeys each time you open RustCapX." => Some([
            "Globale Tastenkürzel bei jedem Start von RustCapX aktivieren.",
            "Activez les raccourcis globaux à chaque démarrage de RustCapX.",
            "Activa los atajos globales cada vez que abras RustCapX.",
        ]),
        "Portable mode uses changed paths for this session only." => Some([
            "Im portablen Modus gelten geänderte Pfade nur für diese Sitzung.",
            "En mode portable, les chemins modifiés ne valent que pour cette session.",
            "En modo portátil, las rutas cambiadas solo valen para esta sesión.",
        ]),
        "Path copied." => Some(["Pfad kopiert.", "Chemin copié.", "Ruta copiada."]),
        "Include available CPU, memory and GPU data. AMD and Intel GPUs report only load and dedicated memory. No driver installation." => {
            Some([
                "Verfügbare CPU-, Speicher- und GPU-Daten einbeziehen. AMD- und Intel-GPUs liefern nur Auslastung und dedizierten Speicher. Keine Treiberinstallation.",
                "Inclure les données disponibles du CPU, de la mémoire et du GPU. Les GPU AMD et Intel ne fournissent que la charge et la mémoire dédiée. Aucun pilote à installer.",
                "Incluir los datos disponibles de CPU, memoria y GPU. Las GPU de AMD e Intel solo aportan la carga y la memoria dedicada. No se instalan controladores.",
            ])
        }
        "The theme changed for this session. RustCapX could not save it." => Some([
            "Das Farbschema gilt für diese Sitzung. RustCapX konnte es nicht speichern.",
            "Le thème a changé pour cette session. RustCapX n’a pas pu l’enregistrer.",
            "El tema ha cambiado para esta sesión. RustCapX no ha podido guardarlo.",
        ]),
        "Could not save the language." => Some([
            "Die Sprache konnte nicht gespeichert werden.",
            "Impossible d’enregistrer la langue.",
            "No se ha podido guardar el idioma.",
        ]),
        "The size changed for this session. RustCapX could not save it." => Some([
            "Die Größe gilt für diese Sitzung. RustCapX konnte sie nicht speichern.",
            "La taille a changé pour cette session. RustCapX n’a pas pu l’enregistrer.",
            "El tamaño ha cambiado para esta sesión. RustCapX no ha podido guardarlo.",
        ]),
        _ => None,
    }
}
