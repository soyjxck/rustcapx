//! Static desktop labels. The English UI text is also the exact lookup key.
// One table per part of the desktop, looked up after the shared one below.
mod analysis;
mod capture;
mod compare;
mod dialogs;
mod frame;
mod library;
mod overlay;
mod settings;
mod share;
mod updates;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Language {
    #[default]
    English,
    German,
    French,
    Spanish,
}

impl Language {
    pub(super) const ALL: [Self; 4] = [Self::English, Self::German, Self::French, Self::Spanish];

    /// Keep every language identifiable even after a mistaken selection.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::German => "Deutsch",
            Self::French => "Français",
            Self::Spanish => "Español",
        }
    }

    /// Fill ordered slots after translation. Values (including shortcut names)
    /// remain data, even if they contain literal braces or match a catalogue key.
    pub(super) fn message<const N: usize>(
        self,
        source: &'static str,
        values: [String; N],
    ) -> String {
        let template = self.text(source);
        let mut parts = template.split("{}");
        let mut output = String::with_capacity(template.len());
        output.push_str(parts.next().unwrap_or_default());
        for value in values {
            output.push_str(&value);
            output.push_str(parts.next().expect("missing message slot"));
        }
        debug_assert!(parts.next().is_none());
        output
    }

    pub(super) fn text(self, source: &'static str) -> &'static str {
        let column = match self {
            Self::English => return source,
            Self::German => 0,
            Self::French => 1,
            Self::Spanish => 2,
        };
        translations(source).map_or(source, |labels| labels[column])
    }
}

/// The shared table first, then those of the separate parts.
fn translations(source: &str) -> Option<[&'static str; 3]> {
    shared(source).or_else(|| {
        [
            analysis::text,
            capture::text,
            compare::text,
            dialogs::text,
            frame::text,
            library::text,
            overlay::text,
            settings::text,
            share::text,
            updates::text,
        ]
        .into_iter()
        .find_map(|table: fn(&str) -> Option<[&'static str; 3]>| table(source))
    })
}

/// Each entry supplies German, French and Spanish together.
fn shared(source: &str) -> Option<[&'static str; 3]> {
    Some(match source {
        // Opt-in game window media
        "Saved" => ["Gespeichert", "Enregistré", "Guardado"],
        "frame" => ["Bild", "image", "fotograma"],
        "frames" => ["Bilder", "images", "fotogramas"],
        "Capture discarded." => [
            "Aufnahme verworfen.",
            "Capture abandonnée.",
            "Captura descartada.",
        ],
        "The selected window closed." => [
            "Das gewählte Fenster wurde geschlossen.",
            "La fenêtre choisie a été fermée.",
            "Se cerró la ventana elegida.",
        ],
        "Stop and save" => [
            "Stoppen und speichern",
            "Arrêter et enregistrer",
            "Detener y guardar",
        ],
        "Discard clip" => ["Clip verwerfen", "Abandonner la vidéo", "Descartar vídeo"],
        "Game screenshots and video" => [
            "Spielbilder und Videos",
            "Captures et vidéos de jeu",
            "Capturas y vídeos de juego",
        ],
        "Choose one visible game window and a save folder. No audio is recorded." => [
            "Wähle ein sichtbares Spielfenster und einen Zielordner. Es wird kein Ton aufgenommen.",
            "Choisissez une fenêtre de jeu visible et un dossier de destination. Le son est exclu.",
            "Elige una ventana de juego visible y una carpeta de destino. No se graba audio.",
        ],
        "Choose folder…" => ["Ordner wählen…", "Choisir un dossier…", "Elegir carpeta…"],
        "Finish the timing session before opening a folder dialog." => [
            "Beende die Messung, bevor du den Ordnerdialog öffnest.",
            "Terminez la mesure avant d’ouvrir le sélecteur de dossier.",
            "Finaliza la medición antes de abrir el selector de carpetas.",
        ],
        "No folder selected" => [
            "Kein Ordner gewählt",
            "Aucun dossier choisi",
            "Ninguna carpeta elegida",
        ],
        "Clip limit" => ["Cliplänge", "Durée maximale", "Duración máxima"],
        "PNG keeps the window size. Maximum 10 MP and 8192 pixels per side." => [
            "PNG behält die Fenstergröße bei. Maximal 10 MP und 8192 Pixel pro Seite.",
            "Le PNG conserve les dimensions de la fenêtre. Maximum 10 Mpx et 8192 pixels par côté.",
            "El PNG conserva el tamaño de la ventana. Máximo 10 MP y 8192 píxeles por lado.",
        ],
        "Closing, minimizing or resizing the game discards an active clip." => [
            "Wenn du das Spielfenster schließt, minimierst oder seine Größe änderst, wird der laufende Clip verworfen.",
            "Fermer, réduire ou redimensionner la fenêtre du jeu annule la vidéo en cours.",
            "Si cierras, minimizas o cambias el tamaño de la ventana del juego, se descarta el vídeo en curso.",
        ],
        "Save screenshot (PNG)" => [
            "Screenshot speichern (PNG)",
            "Enregistrer une capture (PNG)",
            "Guardar captura (PNG)",
        ],
        "Record video (MP4)" => [
            "Video aufnehmen (MP4)",
            "Filmer (MP4)",
            "Grabar vídeo (MP4)",
        ],
        "Refresh" => ["Aktualisieren", "Actualiser", "Actualizar"],
        "Choose window…" => ["Fenster wählen…", "Choisir une fenêtre…", "Elegir ventana…"],
        "No window selected" => [
            "Kein Fenster gewählt",
            "Aucune fenêtre choisie",
            "Ninguna ventana elegida",
        ],
        "Restore a game window and refresh the list." => [
            "Stelle ein Spielfenster wieder her und aktualisiere die Liste.",
            "Restaurez une fenêtre de jeu et actualisez la liste.",
            "Restaura una ventana de juego y actualiza la lista.",
        ],
        "Preparing window capture…" => [
            "Fensteraufnahme wird vorbereitet…",
            "Préparation de la capture…",
            "Preparando captura de ventana…",
        ],
        "Waiting for the first frame…" => [
            "Warte auf das erste Bild…",
            "En attente de la première image…",
            "Esperando el primer fotograma…",
        ],
        "Recording video" => ["Videoaufnahme", "Vidéo en cours", "Grabando vídeo"],
        "Saving media…" => [
            "Datei wird gespeichert…",
            "Enregistrement en cours…",
            "Guardando archivo…",
        ],
        "Discarding media…" => [
            "Aufnahme wird verworfen…",
            "Suppression de la capture…",
            "Descartando captura…",
        ],
        "Game shortcut" => ["Spielkürzel", "Raccourci en jeu", "Atajo de juego"],
        "Press in the focused game to show FPS. Press again to stop. Works while minimized and remembers this shortcut on launch." => {
            [
                "Im aktiven Spiel drücken, um FPS zu sehen. Erneut drücken zum Beenden. Funktioniert minimiert und bleibt beim nächsten Start aktiv.",
                "Dans le jeu actif, appuyez pour afficher les FPS puis à nouveau pour arrêter. Fonctionne en mode réduit et reste actif au prochain démarrage.",
                "Púlsalo en el juego activo para ver los FPS. Vuelve a pulsarlo para detener la medición. Funciona minimizado y se recuerda al iniciar.",
            ]
        }
        "Ready for a game. No recording is saved. Use windowed or borderless mode." => [
            "Bereit für ein Spiel im Fenster oder ohne Rahmen. Es wird keine Aufnahme gespeichert.",
            "Prêt pour un jeu en mode fenêtré ou sans bordure. Aucune capture enregistrée.",
            "Listo para jugar en modo ventana o sin bordes. No se guarda ninguna captura.",
        ],
        "Shortcut unavailable" => [
            "Tastenkürzel nicht verfügbar",
            "Raccourci indisponible",
            "Atajo no disponible",
        ],
        "Retry" => ["Erneut versuchen", "Réessayer", "Reintentar"],
        "PresentMon fallback" => [
            "Ersatz über PresentMon",
            "Relais PresentMon",
            "Alternativa con PresentMon",
        ],
        "PresentMon fallback · On" => [
            "Ersatz über PresentMon · Ein",
            "Relais PresentMon · Activé",
            "Alternativa con PresentMon · Activa",
        ],
        "Allow this console for this session" => [
            "Diese Konsole für diese Sitzung zulassen",
            "Autoriser cette console pour cette session",
            "Permitir esta consola en esta sesión",
        ],
        "Try the selected console after four seconds without native frames. Only for manual or shortcut monitoring. Choose a program you trust." => {
            [
                "Nach vier Sekunden ohne native Frames die gewählte Konsole versuchen. Nur für manuelle Überwachung oder Spielkürzel. Nur vertrauenswürdige Programme wählen.",
                "Essayer la console après quatre secondes sans images natives. Uniquement pour le suivi manuel ou par raccourci. Choisissez un programme fiable.",
                "Probar la consola tras cuatro segundos sin fotogramas nativos. Solo para monitorización manual o por atajo. Elige un programa de confianza.",
            ]
        }
        "Turn off Game shortcut and Global hotkeys before editing." => [
            "Vor dem Ändern Spielkürzel und globale Tastenkürzel deaktivieren.",
            "Désactivez le raccourci en jeu et les raccourcis globaux avant de les modifier.",
            "Desactiva el atajo de juego y los atajos globales antes de editarlos.",
        ],
        // Sidebar and page titles
        "Library" => ["Bibliothek", "Archives", "Biblioteca"],
        "Capture" => ["Aufnahme", "Capture", "Captura"],
        "Analysis" => ["Analyse", "Analyse", "Análisis"],
        "Compare" => ["Vergleich", "Comparer", "Comparar"],
        "Sensors" => ["Sensoren", "Capteurs", "Sensores"],
        "Overlay" => ["Overlay", "HUD", "HUD"],
        "Pacer" => ["Taktung", "Cadence", "Ritmo"],
        "Share" => ["Teilen", "Partager", "Compartir"],
        "Settings" => ["Optionen", "Réglages", "Ajustes"],
        "Record library" => ["Aufnahmen", "Captures", "Capturas"],
        "New capture" => ["Neue Aufnahme", "Nouvelle capture", "Nueva captura"],
        "Frame analysis" => ["Frame-Analyse", "Analyse d’images", "Análisis de cuadros"],
        "Compare runs" => ["Laufvergleich", "Comparaison", "Comparar pruebas"],
        "Sensor history" => ["Sensorverlauf", "Suivi du capteur", "Historial del sensor"],
        "Overlay studio" => ["Overlay-Editor", "Éditeur du HUD", "Editor del HUD"],
        "Frame pacer" => ["Frame-Taktung", "Cadence des images", "Ritmo de fotogramas"],
        "Share a run" => ["Lauf teilen", "Partager un essai", "Compartir una prueba"],
        "Replay" => ["Wiedergabe", "Lecture", "Repetición"],
        "Live FPS" => ["Live-FPS", "FPS actuels", "FPS en vivo"],
        "Ref. FPS" => ["Ref.-FPS", "FPS de réf.", "FPS de ref."],
        "Frames per second in the replay" => [
            "Bilder pro Sekunde bei der Wiedergabe",
            "Images par seconde à la lecture",
            "Fotogramas por segundo en la repetición",
        ],
        "Frames per second in the current monitoring or capture session" => [
            "Bilder pro Sekunde bei der aktuellen Überwachung oder Aufnahme",
            "Images par seconde du suivi ou de la capture en cours",
            "Fotogramas por segundo de la monitorización o captura actual",
        ],
        "Frame budget for analysis and pacing simulations. No limit is applied." => [
            "Zeitbudget pro Frame für Analyse und Simulation. Die Bildrate wird nicht begrenzt.",
            "Temps alloué à chaque image pour l’analyse et les simulations de cadence. Aucune limite appliquée.",
            "Tiempo por fotograma para el análisis y las simulaciones. No se aplica ningún límite.",
        ],

        // Window toolbar and file actions
        "Open record…" => ["Öffnen…", "Ouvrir…", "Abrir…"],
        "Save copy" => ["Kopie sichern", "Enreg. copie", "Guardar copia"],
        "Export…" => ["Exportieren…", "Exporter…", "Exportar…"],
        "Large view" => ["Großansicht", "Vue agrandie", "Vista amplia"],
        "Switch to light mode" => [
            "Zum hellen Modus wechseln",
            "Passer au mode clair",
            "Cambiar al modo claro",
        ],
        "Switch to dark mode" => [
            "Zum dunklen Modus wechseln",
            "Passer au mode sombre",
            "Cambiar al modo oscuro",
        ],
        "Ctrl + S  ·  New file in your recordings folder" => [
            "Strg + S  ·  Neue Datei im Aufnahmeordner",
            "Ctrl + S  ·  Nouveau fichier dans le dossier des captures",
            "Ctrl + S  ·  Archivo nuevo en la carpeta de capturas",
        ],
        "Ctrl + O, or drop CSV and JSON files anywhere in the window" => [
            "Strg + O oder CSV- und JSON-Dateien ins Fenster ziehen",
            "Ctrl + O ou déposer des fichiers CSV et JSON dans la fenêtre",
            "Ctrl + O o suelta archivos CSV y JSON en la ventana",
        ],
        "Ctrl + E" => ["Strg + E", "Ctrl + E", "Ctrl + E"],
        "Drop to open" => [
            "Zum Öffnen ablegen",
            "Déposer pour ouvrir",
            "Soltar para abrir",
        ],
        "CSV or JSON recordings" => [
            "Aufnahmen im CSV- oder JSON-Format",
            "Captures CSV ou JSON",
            "Capturas CSV o JSON",
        ],
        "Dismiss" => ["Schließen", "Fermer", "Cerrar"],
        "Cancel" => ["Abbrechen", "Annuler", "Cancelar"],

        // Toolbar progress messages
        "Comparing frame pacing" => [
            "Frame-Taktung wird verglichen",
            "Comparaison des cadences",
            "Comparando ritmos de fotogramas",
        ],
        "Opening record" => [
            "Aufnahme wird geöffnet",
            "Ouverture de la capture",
            "Abriendo captura",
        ],
        "Reading overlay design" => [
            "Overlay-Design wird gelesen",
            "Lecture du modèle de HUD",
            "Leyendo diseño del HUD",
        ],
        "Exporting overlay layout" => [
            "Overlay-Layout wird exportiert",
            "Export de la disposition du HUD",
            "Exportando diseño del HUD",
        ],
        "Reading library" => [
            "Bibliothek wird gelesen",
            "Lecture des archives",
            "Leyendo biblioteca",
        ],
        "Saving record" => [
            "Aufnahme wird gespeichert",
            "Enregistrement de la capture",
            "Guardando captura",
        ],
        "Writing export" => [
            "Export wird geschrieben",
            "Écriture de l’export",
            "Escribiendo exportación",
        ],
        "Saving window image" => [
            "Fensterbild wird gespeichert",
            "Enregistrement de l’image de la fenêtre",
            "Guardando imagen de la ventana",
        ],
        "Reading local system information" => [
            "Systemdaten werden gelesen",
            "Lecture des infos système locales",
            "Leyendo datos locales del sistema",
        ],
        "Measuring benchmark run" => [
            "Testlauf wird gemessen",
            "Mesure de l’essai",
            "Midiendo prueba",
        ],
        "Trimming run" => [
            "Lauf wird zugeschnitten",
            "Découpage de l’essai",
            "Recortando prueba",
        ],
        "Aligning sensor data" => [
            "Sensordaten werden abgeglichen",
            "Synchronisation des capteurs",
            "Sincronizando datos de sensores",
        ],
        "Combining runs" => [
            "Läufe werden zusammengeführt",
            "Regroupement des essais",
            "Combinando pruebas",
        ],
        "Preparing a sharing preview" => [
            "Freigabevorschau wird erstellt",
            "Préparation de l’aperçu du partage",
            "Preparando vista previa para compartir",
        ],
        "Writing a shared copy" => [
            "Freigegebene Kopie wird geschrieben",
            "Écriture de la copie partagée",
            "Escribiendo copia compartida",
        ],
        "Checking the local RustCapX folder" => [
            "Lokaler RustCapX-Ordner wird geprüft",
            "Vérification du dossier local RustCapX",
            "Comprobando la carpeta local de RustCapX",
        ],
        "Verifying a shared summary" => [
            "Freigegebene Übersicht wird geprüft",
            "Vérification du résumé partagé",
            "Verificando resumen compartido",
        ],
        "Verifying a shared copy" => [
            "Freigegebene Kopie wird geprüft",
            "Vérification de la copie partagée",
            "Verificando copia compartida",
        ],
        "Saving an original shared copy" => [
            "Freigegebenes Original wird gespeichert",
            "Enregistrement de la copie originale partagée",
            "Guardando copia original compartida",
        ],

        // Appearance and local preferences
        "Language" => ["Sprache", "Langue", "Idioma"],
        "Appearance" => ["Darstellung", "Apparence", "Apariencia"],
        "Light" => ["Hell", "Clair", "Claro"],
        "Dark" => ["Dunkel", "Sombre", "Oscuro"],
        "HUD colors are set separately in Overlay." => [
            "HUD-Farben separat unter „Overlay“ festlegen.",
            "Les couleurs du HUD se règlent dans « HUD ».",
            "Configura los colores por separado en HUD.",
        ],
        "On" => ["Ein", "Oui", "Sí"],
        "Off" => ["Aus", "Non", "No"],
        "Storage and capture" => [
            "Speicher und Aufnahme",
            "Stockage et capture",
            "Almacenamiento y captura",
        ],
        "Recordings" => ["Aufnahmen", "Captures", "Capturas"],
        "Choose folder" => ["Ordner wählen", "Parcourir…", "Elegir carpeta"],
        "PresentMon console  ·  optional" => [
            "PresentMon-Konsole  ·  optional",
            "Console PresentMon  ·  facultative",
            "Consola de PresentMon  ·  opcional",
        ],
        "Choose file" => ["Datei wählen", "Parcourir…", "Elegir archivo"],
        "Nothing selected" => ["Nichts ausgewählt", "Aucune sélection", "Sin selección"],
        "Forget executable" => [
            "Pfad vergessen",
            "Oublier l’exécutable",
            "Olvidar ejecutable",
        ],
        "Target FPS" => ["Ziel-FPS", "FPS cible", "FPS objetivo"],
        "{} ms · Analysis, Compare and Pacer" => [
            "{} ms · Analyse, Vergleich und Taktung",
            "{} ms · Analyse, Comparer et Cadence",
            "{} ms · Análisis, Comparar y Ritmo",
        ],
        "Sensor interval" => [
            "Sensorintervall",
            "Intervalle de mesure",
            "Intervalo de sensores",
        ],
        "Used on the next sensor capture." => [
            "Gilt ab der nächsten Sensoraufnahme.",
            "Pour la prochaine capture des capteurs.",
            "Se usará en la próxima captura de sensores.",
        ],
        "Keyboard shortcuts" => ["Tastenkürzel", "Raccourcis clavier", "Atajos de teclado"],
        "Turn off Global hotkeys before editing the keys." => [
            "Vor dem Ändern globale Tastenkürzel deaktivieren.",
            "Désactivez les raccourcis globaux avant de modifier les touches.",
            "Desactiva los atajos globales antes de cambiar las teclas.",
        ],
        "Finish the current session before editing the keys." => [
            "Vor dem Ändern der Tasten die laufende Sitzung beenden.",
            "Terminez la session avant de modifier les touches.",
            "Finaliza la sesión antes de cambiar las teclas.",
        ],
        "Save settings to remember these keys. Enable Global hotkeys each time you open RustCapX." => {
            [
                "Optionen speichern, um die Tasten zu behalten. Globale Tastenkürzel bei jedem Start von RustCapX aktivieren.",
                "Enregistrez les réglages pour conserver ces touches. Activez les raccourcis globaux à chaque démarrage de RustCapX.",
                "Guarda los ajustes para conservar estas teclas. Activa los atajos globales cada vez que abras RustCapX.",
            ]
        }
        "None" => ["Keine", "Aucun", "Ninguno"],
        "Swap keys" => ["Tasten tauschen", "Permuter", "Intercambiar"],
        "Default keys" => [
            "Standardtasten",
            "Touches par défaut",
            "Teclas predeterminadas",
        ],
        "Local preferences" => ["Lokale Optionen", "Réglages locaux", "Ajustes locales"],
        "Saves RustCapX preferences separately from CapFrameX." => [
            "Speichert die Optionen für RustCapX getrennt von CapFrameX.",
            "Les réglages de RustCapX sont enregistrés séparément de ceux de CapFrameX.",
            "Guarda los ajustes de RustCapX por separado de los de CapFrameX.",
        ],
        "Portable mode keeps captures beside the program. Changes to folders and executables reset on exit." => {
            [
                "Im portablen Modus liegen Aufnahmen beim Programm. Änderungen an Ordnern und Programmdateien gelten bis zum Beenden.",
                "En mode portable, les captures restent près du programme. Les choix de dossiers et d’exécutables sont réinitialisés à la fermeture.",
                "El modo portátil guarda las capturas junto al programa. Los cambios de carpetas y ejecutables se restablecen al salir.",
            ]
        }
        "Save settings" => [
            "Optionen speichern",
            "Enregistrer les réglages",
            "Guardar ajustes",
        ],
        "Restore defaults" => ["Zurücksetzen", "Réglages par défaut", "Restablecer ajustes"],
        "Preferences saved" => [
            "Optionen gespeichert",
            "Réglages enregistrés",
            "Ajustes guardados",
        ],
        "Defaults restored for this session. Save settings to make them permanent." => [
            "Standardwerte für diese Sitzung wiederhergestellt. Zum Beibehalten die Optionen speichern.",
            "Réglages par défaut rétablis pour cette session. Enregistrez-les pour les conserver.",
            "Valores predeterminados restaurados para esta sesión. Guarda los ajustes para conservarlos.",
        ],

        // Recording, permissions and hardware
        "Recording preferences" => [
            "Aufnahmeoptionen",
            "Réglages de capture",
            "Ajustes de captura",
        ],
        "Use Save settings to remember these choices." => [
            "Mit „Optionen speichern“ diese Auswahl beibehalten.",
            "Choisissez « Enregistrer les réglages » pour conserver ces choix.",
            "Usa «Guardar ajustes» para conservar estas opciones.",
        ],
        "Target the foreground window" => [
            "Aktives Fenster erfassen",
            "Cibler la fenêtre active",
            "Capturar la ventana activa",
        ],
        "The capture shortcut selects the focused app on start. The Start button still uses the selected PID." => {
            [
                "Das Tastenkürzel wählt beim Start die aktive App. Die Starttaste nutzt weiterhin die gewählte PID.",
                "Le raccourci cible l’application active au démarrage. Le bouton de démarrage utilise le PID choisi.",
                "El atajo selecciona la aplicación activa al iniciar. El botón de inicio usa el PID elegido.",
            ]
        }
        "Capture sounds" => ["Aufnahmetöne", "Sons de capture", "Sonidos de captura"],
        "Play cues for the first frames, completed saves and recording errors." => [
            "Signaltöne bei den ersten Frames, nach dem Speichern und bei Aufnahmefehlern.",
            "Émettre un son aux premières images, à la fin d’une sauvegarde et en cas d’erreur de capture.",
            "Emitir avisos al recibir los primeros fotogramas, al guardar y si hay errores de captura.",
        ],
        "Show overlay during recordings" => [
            "Overlay bei Aufnahmen anzeigen",
            "Afficher le HUD pendant la capture",
            "Mostrar el HUD al capturar",
        ],
        "Keep the external overlay visible when enabled. Leave off for baseline measurements." => [
            "Ein aktiviertes externes Overlay bleibt sichtbar. Für Referenzmessungen ausschalten.",
            "Garder le HUD externe visible s’il est activé. Désactiver pour les mesures de référence.",
            "Mantener visible el HUD externo si está activo. Desactívalo para las mediciones de referencia.",
        ],
        "Attach system details" => [
            "Systemdaten hinzufügen",
            "Joindre les infos système",
            "Adjuntar datos del sistema",
        ],
        "Add CPU, GPU, memory, driver and Windows details to recordings when available. Review before sharing." => {
            [
                "Verfügbare Angaben zu CPU, GPU, Speicher, Treibern und Windows zur Aufnahme hinzufügen. Vor dem Teilen prüfen.",
                "Ajouter les informations disponibles sur le CPU, le GPU, la mémoire, les pilotes et Windows. Vérifiez-les avant tout partage.",
                "Añadir a las capturas los datos disponibles de CPU, GPU, memoria, controladores y Windows. Revísalos antes de compartir.",
            ]
        }
        "Session controls" => [
            "Sitzungsoptionen",
            "Options de session",
            "Opciones de sesión",
        ],
        "These switches reset when RustCapX closes." => [
            "Diese Schalter werden beim Beenden zurückgesetzt.",
            "Ces options se réinitialisent à la fermeture de RustCapX.",
            "Estas opciones se restablecen al cerrar RustCapX.",
        ],
        "Global hotkeys" => [
            "Globale Tastenkürzel",
            "Raccourcis globaux",
            "Atajos globales",
        ],
        "{} toggles capture. {} toggles the overlay." => [
            "{} startet und stoppt die Aufnahme. {} zeigt das Overlay an oder blendet es aus.",
            "{} démarre ou arrête la capture. {} affiche ou masque le HUD.",
            "{} inicia o detiene la captura. {} muestra u oculta el HUD.",
        ],
        "{} toggles capture. The overlay is unavailable in opaque mode." => [
            "{} startet und stoppt die Aufnahme. Im undurchsichtigen Modus ist das Overlay nicht verfügbar.",
            "{} démarre ou arrête la capture. Le HUD est indisponible en mode opaque.",
            "{} inicia o detiene la captura. El HUD no está disponible en modo opaco.",
        ],
        "Recover unsaved edits" => [
            "Änderungen wiederherstellen",
            "Récupérer les modifications",
            "Recuperar cambios sin guardar",
        ],
        "Try to save edited copies on unexpected exit. Files can include labels and comments." => [
            "Bei unerwartetem Beenden bearbeitete Kopien nach Möglichkeit speichern. Dateien können Bezeichnungen und Kommentare enthalten.",
            "Tenter de sauvegarder les copies modifiées en cas de fermeture inattendue. Elles peuvent contenir des libellés et des commentaires.",
            "Intentar guardar las copias editadas al cerrarse de forma inesperada. Pueden incluir etiquetas y comentarios.",
        ],
        "Read hardware sensors" => [
            "Hardwaresensoren auslesen",
            "Lire les capteurs matériels",
            "Leer sensores de hardware",
        ],
        "Sample CPU, memory and supported NVIDIA sensors during capture. No driver installation." => {
            [
                "Bei der Aufnahme CPU, Speicher und unterstützte NVIDIA-Sensoren auslesen. Keine Treiberinstallation.",
                "Relever les données du CPU, de la mémoire et des capteurs NVIDIA compatibles pendant la capture. Aucun pilote à installer.",
                "Muestrear CPU, memoria y sensores NVIDIA compatibles durante la captura. No se instalan controladores.",
            ]
        }
        "Read HWiNFO" => ["HWiNFO auslesen", "Lire HWiNFO", "Leer HWiNFO"],
        "Read RustBurner" => ["RustBurner auslesen", "Lire RustBurner", "Leer RustBurner"],
        "RustBurner GPU" => ["RustBurner-GPU", "GPU RustBurner", "GPU de RustBurner"],
        "Reuse CPU, RAM and GPU readings. Replaces the hardware and HWiNFO readers for this session." => {
            [
                "CPU-, RAM- und GPU-Werte übernehmen. Ersetzt in dieser Sitzung die Hardware- und HWiNFO-Abfragen.",
                "Réutiliser les mesures CPU, RAM et GPU à la place des relevés matériels et HWiNFO pour cette session.",
                "Usar las lecturas de CPU, RAM y GPU en lugar de las de hardware y HWiNFO durante esta sesión.",
            ]
        }
        "In RustBurner, enable sharing under Settings → Integrations." => [
            "In RustBurner die Freigabe unter Settings → Integrations aktivieren.",
            "Dans RustBurner, activez le partage sous Settings → Integrations.",
            "En RustBurner, activa el uso compartido en Settings → Integrations.",
        ],
        "Use an existing shared sensor feed. Enable sharing in HWiNFO first." => [
            "Freigegebene Sensordaten verwenden. Zuerst die Freigabe in HWiNFO aktivieren.",
            "Utiliser les données partagées des capteurs. Activez d’abord le partage dans HWiNFO.",
            "Usar datos de sensores compartidos. Activa antes el uso compartido en HWiNFO.",
        ],
        "Logical CPU loads" => [
            "Last je logischer CPU",
            "Charge par CPU logique",
            "Carga por CPU lógica",
        ],
        "Read individual Windows processor counters for CPU tiles and heat maps." => [
            "Einzelne Windows-Prozessorzähler für CPU-Kacheln und Heatmaps auslesen.",
            "Lire les compteurs Windows de chaque processeur pour les vignettes CPU et les cartes thermiques.",
            "Leer los contadores de Windows de cada procesador para los paneles de CPU y los mapas de calor.",
        ],
        "OBS text output" => [
            "OBS-Textausgabe",
            "Sortie texte OBS",
            "Salida de texto para OBS",
        ],
        "Create a local text file for an OBS text source during recording. No network service." => {
            [
                "Bei der Aufnahme eine lokale Textdatei als OBS-Textquelle erstellen. Kein Netzwerkdienst.",
                "Créer un fichier texte local pour une source de texte OBS pendant la capture. Aucun service réseau.",
                "Crear un archivo de texto local para una fuente de texto de OBS durante la captura. Sin servicio de red.",
            ]
        }
        "This computer" => ["Dieser Computer", "Cet ordinateur", "Este equipo"],
        "Refresh details" => ["Daten aktualisieren", "Actualiser", "Actualizar datos"],
        "Read system details" => [
            "Systemdaten auslesen",
            "Lire les infos système",
            "Leer datos del sistema",
        ],
        "Clear" => ["Leeren", "Effacer", "Borrar"],
        "Logical CPUs" => ["Logische CPUs", "CPU logiques", "CPU lógicas"],
        "Display adapter" => ["Grafikkarte", "Carte graphique", "Tarjeta gráfica"],
        "Mainboard" => ["Hauptplatine", "Carte mère", "Placa base"],
        "OS" => ["Betriebssystem", "Système", "Sistema operativo"],
        "Use Library → Edit to add selected hardware labels to a copy." => [
            "Unter „Bibliothek → Bearbeiten“ gewählte Hardwareangaben zu einer Kopie hinzufügen.",
            "Dans « Archives → Modifier », ajoutez les libellés matériels choisis à une copie.",
            "Usa Biblioteca → Editar para añadir datos de hardware a una copia.",
        ],
        "Read a local hardware summary on demand. Recordings only include hardware labels you choose." => {
            [
                "Lokale Hardwareübersicht bei Bedarf abrufen. Aufnahmen enthalten nur ausgewählte Hardwareangaben.",
                "Consultez à la demande le matériel local. Les captures ne contiennent que les libellés choisis.",
                "Consulta el resumen del hardware local cuando quieras. Las capturas solo incluyen los datos de hardware que elijas.",
            ]
        }

        // Game profiles
        "Game profiles" => ["Spielprofile", "Profils de jeu", "Perfiles de juego"],
        "New" => ["Neu", "Nouveau", "Nuevo"],
        "{}  ·  {} s capture  ·  {} s delay  ·  {} ms sensors  ·  {} FPS" => [
            "{}  ·  {} s Aufnahme  ·  {} s Verzögerung  ·  {} ms Sensorintervall  ·  {} FPS",
            "{}  ·  capture de {} s  ·  délai de {} s  ·  capteurs toutes les {} ms  ·  {} FPS",
            "{}  ·  captura de {} s  ·  retardo de {} s  ·  sensores cada {} ms  ·  {} FPS",
        ],
        "Saved profiles" => [
            "Gespeicherte Profile",
            "Profils enregistrés",
            "Perfiles guardados",
        ],
        "Profile name" => ["Profilname", "Nom du profil", "Nombre del perfil"],
        "From recording" => ["Aus Aufnahme", "Depuis la capture", "De la captura"],
        "Apply profile" => ["Profil anwenden", "Appliquer le profil", "Aplicar perfil"],
        "Save profile" => [
            "Profil speichern",
            "Enregistrer le profil",
            "Guardar perfil",
        ],
        "Replace" => ["Ersetzen", "Remplacer", "Reemplazar"],
        "Delete" => ["Löschen", "Supprimer", "Eliminar"],
        "Replace…" => ["Ersetzen…", "Remplacer…", "Reemplazar…"],
        "Delete…" => ["Löschen…", "Supprimer…", "Eliminar…"],
        "Confirm replacement" => [
            "Ersetzen bestätigen",
            "Confirmer le remplacement",
            "Confirmar reemplazo",
        ],
        "Confirm deletion" => [
            "Löschen bestätigen",
            "Confirmer la suppression",
            "Confirmar eliminación",
        ],
        "Edit" => ["Bearbeiten", "Modifier", "Editar"],
        "Finish the current session first." => [
            "Zuerst die laufende Sitzung beenden.",
            "Terminez d’abord la session en cours.",
            "Finaliza primero la sesión actual.",
        ],
        "Save capture settings, the editable overlay layout and the Pacer target. Applying a profile affects only this session. Choose the process separately in Capture." => {
            [
                "Aufnahmeoptionen, bearbeitbares Overlay-Layout und Zielbildrate speichern. Ein angewendetes Profil gilt nur für diese Sitzung. Prozess separat unter „Aufnahme“ auswählen.",
                "Enregistrez les réglages de capture, la disposition modifiable du HUD et la cadence cible. Le profil appliqué ne vaut que pour cette session. Sélectionnez le processus dans « Capture ».",
                "Guarda los ajustes de captura, el diseño editable del HUD y el ritmo objetivo. El perfil se aplica solo a esta sesión. Elige el proceso por separado en Captura.",
            ]
        }

        // Updates
        "Updates" => ["Updates", "Mises à jour", "Actualizaciones"],
        "Check for updates" => [
            "Nach Updates suchen",
            "Rechercher des mises à jour",
            "Buscar actualizaciones",
        ],
        "GitHub releases" => [
            "Versionen auf GitHub",
            "Versions sur GitHub",
            "Versiones en GitHub",
        ],
        "Manual" => ["Manuell", "Manuel", "Manual"],
        "Notify me" => ["Benachrichtigen", "Me prévenir", "Avisarme"],
        "Install on exit" => [
            "Beim Beenden installieren",
            "Installer à la fermeture",
            "Instalar al salir",
        ],
        "Only check GitHub when you ask." => [
            "Nur auf Anfrage auf GitHub suchen.",
            "Consulter GitHub uniquement sur demande.",
            "Consultar GitHub solo cuando lo solicites.",
        ],
        "Check GitHub at startup and daily while idle." => [
            "Beim Start und täglich im Leerlauf auf GitHub suchen.",
            "Consulter GitHub au démarrage et chaque jour en période d’inactivité.",
            "Consultar GitHub al iniciar y a diario cuando no haya actividad.",
        ],
        "Check daily, download automatically and install on a normal exit." => [
            "Täglich suchen, automatisch herunterladen und beim regulären Beenden installieren.",
            "Vérifier chaque jour, télécharger automatiquement et installer à la fermeture normale.",
            "Comprobar a diario, descargar automáticamente e instalar al salir con normalidad.",
        ],
        "RustCapX verifies each update with the project's signing key before installing it." => [
            "RustCapX prüft jedes Update vor der Installation mit dem Signaturschlüssel des Projekts.",
            "Avant l’installation, RustCapX vérifie chaque mise à jour avec la clé de signature du projet.",
            "RustCapX verifica cada actualización con la clave de firma del proyecto antes de instalarla.",
        ],
        "This copy can check for releases. Installation needs the full portable ZIP extracted to a local folder." => {
            [
                "Diese Kopie kann nach Updates suchen. Zur Installation das gesamte portable ZIP-Archiv in einen lokalen Ordner entpacken.",
                "Cette copie peut rechercher des mises à jour. Pour les installer, décompressez toute l’archive ZIP portable dans un dossier local.",
                "Esta copia puede buscar actualizaciones. Para instalarlas, extrae todo el ZIP portátil en una carpeta local.",
            ]
        }
        "Checking GitHub…" => [
            "GitHub wird abgefragt…",
            "Consultation de GitHub…",
            "Consultando GitHub…",
        ],
        "Downloading and checking signatures…" => [
            "Download und Signaturprüfung…",
            "Téléchargement et vérification des signatures…",
            "Descargando y verificando firmas…",
        ],
        "Installing…" => ["Installation läuft…", "Installation…", "Instalando…"],
        "Installing RustCapX" => [
            "RustCapX wird installiert",
            "Installation de RustCapX",
            "Instalando RustCapX",
        ],
        "Keeping a backup of the previous version." => [
            "Eine Sicherung der bisherigen Version bleibt erhalten.",
            "Une sauvegarde de la version précédente est conservée.",
            "Se conserva una copia de seguridad de la versión anterior.",
        ],
        "Release notes" => [
            "Versionshinweise",
            "Notes de version",
            "Notas de la versión",
        ],
        "Download and verify" => [
            "Herunterladen und prüfen",
            "Télécharger et vérifier",
            "Descargar y verificar",
        ],
        "Install and restart" => [
            "Installieren und neu starten",
            "Installer et redémarrer",
            "Instalar y reiniciar",
        ],
        "Discard update" => [
            "Update verwerfen",
            "Ignorer cette mise à jour",
            "Descartar actualización",
        ],
        "Save settings before restarting. A backup of the old package stays in the app folder." => {
            [
                "Vor dem Neustart die Optionen speichern. Eine Sicherung des alten Pakets bleibt im Programmordner.",
                "Enregistrez les réglages avant de redémarrer. Une sauvegarde de l’ancien paquet reste dans le dossier de l’application.",
                "Guarda los ajustes antes de reiniciar. Se conservará una copia del paquete anterior en la carpeta de la aplicación.",
            ]
        }
        "Finish captures and save or close unsaved records first." => [
            "Zuerst Aufnahmen beenden und ungesicherte Aufnahmen speichern oder schließen.",
            "Terminez les captures, puis enregistrez ou fermez celles qui ne sont pas sauvegardées.",
            "Finaliza las capturas y guarda o cierra las que estén sin guardar.",
        ],
        "No newer RustCapX update found." => [
            "Keine neuere Version von RustCapX gefunden.",
            "Aucune version plus récente de RustCapX trouvée.",
            "No se encontró una versión más reciente de RustCapX.",
        ],
        "Update installed. Reopen RustCapX to use it." => [
            "Update installiert. RustCapX neu öffnen, um es zu verwenden.",
            "Mise à jour installée. Rouvrez RustCapX pour l’utiliser.",
            "Actualización instalada. Vuelve a abrir RustCapX para usarla.",
        ],

        // Capture setup and actions
        "Frame source" => ["Frame-Quelle", "Source des images", "Origen de fotogramas"],
        "Native Windows" => ["Windows nativ", "Windows natif", "Windows nativo"],
        "Example replay" => [
            "Beispielwiedergabe",
            "Lecture de démo",
            "Repetición de ejemplo",
        ],
        "Process ID" => ["Prozess-ID", "ID du processus", "ID del proceso"],
        "Find windows" => ["Fenster suchen", "Lister les fenêtres", "Buscar ventanas"],
        "Filter windows" => [
            "Fenster filtern",
            "Filtrer les fenêtres",
            "Filtrar ventanas",
        ],
        "Clear list" => ["Liste leeren", "Vider la liste", "Vaciar lista"],
        "Choose a PresentMon console executable first." => [
            "Zuerst die PresentMon-Konsolendatei auswählen.",
            "Choisissez d’abord l’exécutable de la console PresentMon.",
            "Elige primero el ejecutable de la consola de PresentMon.",
        ],
        "Use Find windows or enter a positive process ID." => [
            "„Fenster suchen“ verwenden oder eine positive Prozess-ID eingeben.",
            "Utilisez « Lister les fenêtres » ou entrez un ID de processus positif.",
            "Usa «Buscar ventanas» o introduce un ID de proceso positivo.",
        ],
        "Choose a window outside RustCapX." => [
            "Ein Fenster außerhalb von RustCapX auswählen.",
            "Choisissez une fenêtre autre que RustCapX.",
            "Elige una ventana ajena a RustCapX.",
        ],
        "Console executable" => [
            "Konsolenprogramm",
            "Exécutable de la console",
            "Ejecutable de consola",
        ],
        "Request instrumented PC latency when available" => [
            "PC-Latenz per Instrumentierung abfragen, falls verfügbar",
            "Demander la latence PC instrumentée si disponible",
            "Solicitar la latencia instrumentada del PC si está disponible",
        ],
        "Record" => ["Aufzeichnen", "Enregistrer", "Grabar"],
        "Monitor only" => ["Nur überwachen", "Suivi seul", "Solo monitorizar"],
        "Discard readings on stop." => [
            "Messwerte beim Stoppen verwerfen.",
            "Ignorer les mesures à l’arrêt.",
            "Descartar los datos al detener.",
        ],
        "Save after capture." => [
            "Nach der Aufnahme speichern.",
            "Enregistrer après la capture.",
            "Guardar tras la captura.",
        ],
        "Monitor for" => ["Überwachen für", "Durée du suivi", "Monitorizar durante"],
        "Duration" => ["Dauer", "Durée", "Duración"],
        "Start delay" => ["Startverzögerung", "Délai de départ", "Retardo de inicio"],
        "Start capture" => ["Aufnahme starten", "Lancer la capture", "Iniciar captura"],
        "Stop capture" => ["Aufnahme stoppen", "Arrêter la capture", "Detener captura"],
        "Start monitoring" => [
            "Überwachung starten",
            "Lancer le suivi",
            "Iniciar monitorización",
        ],
        "Stop monitoring" => [
            "Überwachung stoppen",
            "Arrêter le suivi",
            "Detener monitorización",
        ],
        "Start recording" => ["Aufzeichnung starten", "Enregistrer", "Iniciar grabación"],
        "Cancel recording" => [
            "Aufnahme abbrechen",
            "Annuler la capture",
            "Cancelar grabación",
        ],
        "Cancel countdown" => [
            "Countdown abbrechen",
            "Annuler le décompte",
            "Cancelar cuenta atrás",
        ],
        "Stop series" => ["Serie stoppen", "Arrêter la série", "Detener serie"],
        "Start replay" => [
            "Wiedergabe starten",
            "Lancer la lecture",
            "Iniciar repetición",
        ],
        "Stop replay" => [
            "Wiedergabe stoppen",
            "Arrêter la lecture",
            "Detener repetición",
        ],
        "Recording options" => [
            "Aufnahmeoptionen",
            "Options de capture",
            "Opciones de grabación",
        ],
        "Monitoring options" => [
            "Überwachungsoptionen",
            "Options de suivi",
            "Opciones de monitorización",
        ],
        "Replay options" => [
            "Wiedergabeoptionen",
            "Options de lecture",
            "Opciones de repetición",
        ],
        "External overlay" => ["Externes Overlay", "HUD externe", "HUD externo"],
        "Follow a borderless game across displays" => [
            "Randlosem Spiel über Bildschirme hinweg folgen",
            "Suivre le jeu sans bordure d’un écran à l’autre",
            "Mover el HUD con el juego sin bordes al cambiar de pantalla",
        ],
        "Recordings folder" => [
            "Aufnahmeordner",
            "Dossier des captures",
            "Carpeta de capturas",
        ],
        "Change folder" => ["Ordner ändern", "Changer…", "Cambiar…"],
        "OBS file" => ["OBS-Datei", "Fichier OBS", "Archivo de OBS"],
        "Copy path" => ["Pfad kopieren", "Copier", "Copiar ruta"],
        "Live preview" => ["Live-Vorschau", "Aperçu en direct", "Vista en vivo"],
        "Record preview" => [
            "Aufnahmevorschau",
            "Aperçu de la capture",
            "Vista de captura",
        ],
        "GPU source" => ["GPU-Quelle", "Source GPU", "Origen de GPU"],
        "Set up game HUD" => [
            "Spiel-HUD einrichten",
            "Configurer le HUD en jeu",
            "Configurar HUD del juego",
        ],
        "Save layout" => [
            "Layout speichern",
            "Enregistrer la disposition",
            "Guardar diseño",
        ],

        // Capture guidance
        "DXGI and Direct3D 9 Present calls. Requires Windows trace access. For display timing, try a compatible PresentMon console." => {
            [
                "Present-Aufrufe von DXGI und Direct3D 9. Zugriff auf die Windows-Ereignisverfolgung erforderlich. Für Anzeigezeiten eine kompatible PresentMon-Konsole verwenden.",
                "Appels Present de DXGI et Direct3D 9. L’accès aux traces Windows est requis. Pour les temps d’affichage, essayez une console PresentMon compatible.",
                "Llamadas Present de DXGI y Direct3D 9. Requiere acceso a las trazas de Windows. Para medir tiempos de visualización, usa una consola de PresentMon compatible.",
            ]
        }
        "Choose a trusted PresentMon console. It runs when you start a capture and needs Windows trace access." => {
            [
                "Eine vertrauenswürdige PresentMon-Konsole wählen. Sie startet mit der Aufnahme und benötigt Zugriff auf die Windows-Ereignisverfolgung.",
                "Choisissez une console PresentMon de confiance. Elle se lance au début de la capture et nécessite l’accès aux traces Windows.",
                "Elige una consola de PresentMon de confianza. Se ejecuta al iniciar la captura y requiere acceso a las trazas de Windows.",
            ]
        }
        "Practice with a synthetic trace for up to 60 seconds. No target, sensor readings or output files." => {
            [
                "Bis zu 60 Sekunden mit simulierten Daten üben. Kein Ziel, keine Sensordaten oder Ausgabedateien.",
                "Testez une trace simulée pendant 60 secondes maximum. Aucune cible, mesure de capteur ou création de fichier.",
                "Prueba una traza simulada durante un máximo de 60 segundos. Sin proceso de destino, lecturas de sensores ni archivos de salida.",
            ]
        }
        "Discard the monitoring preview, then record the same PID using the recording timer and start delay." => {
            [
                "Vorschau verwerfen und dieselbe PID mit der eingestellten Aufnahmedauer und Startverzögerung aufzeichnen.",
                "Abandonner l’aperçu du suivi et enregistrer le même PID avec la durée et le délai de départ choisis.",
                "Descartar la vista previa y grabar el mismo PID con la duración y el retardo configurados.",
            ]
        }
        "The shortcut targets the foreground window. The Start button uses the selected PID." => [
            "Das Tastenkürzel erfasst das aktive Fenster. Die Starttaste nutzt die gewählte PID.",
            "Le raccourci cible la fenêtre active. Le bouton de démarrage utilise le PID choisi.",
            "El atajo captura la ventana activa. El botón de inicio usa el PID elegido.",
        ],
        "A separate, click-through window for capture, monitoring or replay. Exclusive fullscreen may hide it." => {
            [
                "Separates Fenster für Aufnahme, Überwachung oder Wiedergabe, das Klicks durchlässt. Im exklusiven Vollbild eventuell unsichtbar.",
                "Fenêtre distincte qui laisse passer les clics pendant la capture, le suivi ou la lecture. Le plein écran exclusif peut la masquer.",
                "Ventana independiente que deja pasar los clics durante la captura, la monitorización o la repetición. La pantalla completa exclusiva puede ocultarla.",
            ]
        }
        "The external overlay is unavailable in opaque mode. The editor still works." => [
            "Im undurchsichtigen Modus ist das externe Overlay nicht verfügbar. Der Editor funktioniert weiterhin.",
            "Le HUD externe est indisponible en mode opaque. L’éditeur reste accessible.",
            "El HUD externo no está disponible en modo opaco. El editor sigue funcionando.",
        ],
        "The overlay pauses during recordings. Enable it in Settings to keep it visible." => [
            "Bei Aufnahmen pausiert das Overlay. Unter „Optionen“ aktivieren, damit es sichtbar bleibt.",
            "Le HUD est suspendu pendant les captures. Activez-le dans « Réglages » pour le garder visible.",
            "El HUD se pausa durante las grabaciones. Actívalo en Ajustes para mantenerlo visible.",
        ],
        "Include available CPU, memory and GPU data." => [
            "Verfügbare CPU-, Speicher- und GPU-Daten einbeziehen.",
            "Inclure les données disponibles du CPU, de la mémoire et du GPU.",
            "Incluir los datos disponibles de CPU, memoria y GPU.",
        ],
        "Requires shared memory enabled in HWiNFO." => [
            "Erfordert aktivierten gemeinsamen Speicher in HWiNFO.",
            "Nécessite l’activation de la mémoire partagée dans HWiNFO.",
            "Requiere activar la memoria compartida en HWiNFO.",
        ],
        "Up to 128 processors at one-second intervals or slower." => [
            "Bis zu 128 Prozessoren, höchstens einmal pro Sekunde.",
            "Jusqu’à 128 processeurs, une fois par seconde au maximum.",
            "Hasta 128 procesadores, como máximo una vez por segundo.",
        ],
        "Write to a local folder outside cloud sync." => [
            "In einen lokalen Ordner ohne Cloud-Synchronisierung schreiben.",
            "Écrire dans un dossier local sans synchronisation en ligne.",
            "Escribir en una carpeta local sin sincronización en la nube.",
        ],
        "OBS text output remains enabled." => [
            "OBS-Textausgabe bleibt aktiv.",
            "La sortie texte OBS reste active.",
            "La salida de texto para OBS sigue activa.",
        ],

        // Offline playback and the large view
        "Replay selection" => [
            "Auswahl wiedergeben",
            "Lire la sélection",
            "Reproducir selección",
        ],
        "Replay open run" => [
            "Offenen Lauf wiedergeben",
            "Lire l’essai ouvert",
            "Reproducir prueba abierta",
        ],
        "Use recorded frame and sensor data. No trace, sensor access or new file." => [
            "Aufgezeichnete Frame- und Sensordaten nutzen. Keine Ereignisverfolgung, Sensorzugriffe oder neuen Dateien.",
            "Utiliser les images et mesures enregistrées. Aucun traçage, accès aux capteurs ou nouveau fichier.",
            "Usar datos grabados de fotogramas y sensores. Sin trazas, acceso a sensores ni archivos nuevos.",
        ],
        "Offline" => ["Offline", "Hors ligne", "Sin conexión"],
        "Offline replay" => [
            "Offline-Wiedergabe",
            "Lecture hors ligne",
            "Repetición sin conexión",
        ],
        "Restart" => ["Von vorn", "Recommencer", "Reiniciar"],
        "Resume" => ["Fortsetzen", "Reprendre", "Reanudar"],
        "Pause" => ["Pause", "Pause", "Pausar"],
        "Loop" => ["Wiederholen", "En boucle", "Repetir"],
        "Recorded present times" => [
            "Erfasste Present-Zeiten",
            "Temps de présentation enregistrés",
            "Tiempos de presentación grabados",
        ],
        "Sensor tracks with unordered times are omitted from playback." => [
            "Sensorspuren mit ungeordneten Zeitstempeln werden bei der Wiedergabe ausgelassen.",
            "Les pistes de capteurs dont les temps sont désordonnés sont ignorées à la lecture.",
            "Se omiten las pistas de sensores con marcas de tiempo desordenadas.",
        ],
        "Ready" => ["Bereit", "Prêt", "Listo"],
        "Preparing" => ["Vorbereitung", "Préparation", "Preparando"],
        "Recording" => ["Aufnahme läuft", "Enregistrement", "Grabando"],
        "Monitoring" => ["Überwachung", "Suivi", "Monitorización"],
        "Paused" => ["Pausiert", "En pause", "En pausa"],
        "End of replay" => [
            "Wiedergabe beendet",
            "Fin de la lecture",
            "Fin de la repetición",
        ],
        "Back" => ["Zurück", "Retour", "Volver"],
        "Stop" => ["Stopp", "Arrêter", "Detener"],
        "Esc · Return without stopping" => [
            "Esc · Zurück, ohne zu stoppen",
            "Échap · Revenir sans arrêter",
            "Esc · Volver sin detener",
        ],
        "Fill this window with readings. Move it to a second display and press Esc to return." => [
            "Messwerte im ganzen Fenster anzeigen. Auf einen zweiten Bildschirm verschieben und mit Esc zurückkehren.",
            "Afficher les mesures dans toute la fenêtre. Déplacez-la sur un deuxième écran et appuyez sur Échap pour revenir.",
            "Llena la ventana con las lecturas. Muévela a una segunda pantalla y pulsa Esc para volver.",
        ],
        "Start monitoring, a recording or replay, or enable global shortcuts first." => [
            "Zuerst Überwachung, Aufnahme oder Wiedergabe starten oder globale Tastenkürzel aktivieren.",
            "Lancez le suivi, une capture ou une lecture, ou activez les raccourcis globaux.",
            "Inicia la monitorización, una grabación o una repetición, o activa los atajos globales.",
        ],
        "Waiting for the global capture shortcut" => [
            "Warten auf das globale Aufnahmekürzel",
            "En attente du raccourci global de capture",
            "Esperando el atajo global de captura",
        ],
        "Waiting for capture" => [
            "Warten auf Aufnahme",
            "En attente de capture",
            "Esperando captura",
        ],
        "Waiting for frame events…" => [
            "Warten auf Frame-Ereignisse…",
            "En attente des images…",
            "Esperando eventos de fotogramas…",
        ],
        "Switching to recording…" => [
            "Wechsel zur Aufnahme…",
            "Passage à l’enregistrement…",
            "Cambiando a grabación…",
        ],
        "Checking folder…" => [
            "Ordner wird geprüft…",
            "Vérification du dossier…",
            "Comprobando carpeta…",
        ],
        "Finishing…" => ["Abschluss läuft…", "Finalisation…", "Finalizando…"],
        "Waiting for PresentMon…" => [
            "Warten auf PresentMon…",
            "En attente de PresentMon…",
            "Esperando a PresentMon…",
        ],
        "Present FPS" => ["Present-FPS", "FPS présentés", "FPS presentados"],
        "Display P1" => ["Anzeige-P1", "P1 affiché", "P1 mostrado"],
        "Present P1" => ["Present-P1", "P1 présenté", "P1 presentado"],
        "GPU power" => ["GPU-Leistung", "Puissance GPU", "Potencia de GPU"],
        "Elapsed" => ["Verstrichen", "Temps écoulé", "Transcurrido"],
        "Recent Present intervals" => [
            "Letzte Present-Intervalle",
            "Intervalles de présentation récents",
            "Intervalos de presentación recientes",
        ],
        "Recent valid presentation intervals" => [
            "Letzte gültige Present-Intervalle",
            "Derniers intervalles de présentation valides",
            "Últimos intervalos de presentación válidos",
        ],
        "First percentile of recent rates" => [
            "Erstes Perzentil der letzten Bildraten",
            "Premier centile des fréquences récentes",
            "Primer percentil de las tasas recientes",
        ],
        "Latest available power" => [
            "Letzter verfügbarer Leistungswert",
            "Dernière puissance disponible",
            "Última potencia disponible",
        ],
        "Recording duration" => [
            "Aufnahmedauer",
            "Durée de la capture",
            "Duración de la grabación",
        ],
        // Analysis and Insights
        "  ·  Includes synthetic data" => [
            "  ·  Enthält synthetische Daten",
            "  ·  Contient des données synthétiques",
            "  ·  Incluye datos sintéticos",
        ],
        "Synthetic" => ["Synthetisch", "Synthétique", "Sintético"],
        "Unsaved" => ["Ungespeichert", "Non enregistré", "Sin guardar"],
        "Pinned" => ["Angeheftet", "Épinglé", "Fijado"],
        "+ Compare" => ["+ Vergleich", "+ Comparer", "+ Comparar"],
        "Toggle this run in Compare" => [
            "Diesen Lauf zum Vergleich hinzufügen oder entfernen",
            "Ajouter ou retirer cet essai de la comparaison",
            "Añadir o quitar esta prueba de la comparación",
        ],
        "1 import note" => [
            "1 Importhinweis",
            "1 note d’importation",
            "1 nota de importación",
        ],
        "{} import notes" => [
            "{} Importhinweise",
            "{} notes d’importation",
            "{} notas de importación",
        ],
        "Pacing" => ["Bildfolge", "Cadence", "Ritmo"],
        "Consistency" => ["Gleichmäßigkeit", "Régularité", "Regularidad"],
        "Sync & latency" => [
            "Sync & Latenz",
            "Synchro et latence",
            "Sincronización y latencia",
        ],
        "Insights" => ["Auswertung", "Diagnostic", "Diagnóstico"],
        "Simulated · Present" => [
            "Simulation · Present",
            "Simulation · Present",
            "Simulación · Present",
        ],
        "Possible GPU limit" => [
            "Mögliches GPU-Limit",
            "Limite possible du GPU",
            "Posible límite de la GPU",
        ],
        "Possible CPU limit" => [
            "Mögliches CPU-Limit",
            "Limite possible du CPU",
            "Posible límite de la CPU",
        ],
        "Too few matched CPU and GPU readings" => [
            "Zu wenige gemeinsame CPU- und GPU-Messwerte",
            "Trop peu de mesures CPU et GPU appariées",
            "Faltan mediciones simultáneas de CPU y GPU",
        ],
        "Hardware limit unknown" => [
            "Hardwarelimit unbekannt",
            "Limite matérielle inconnue",
            "Límite de hardware desconocido",
        ],
        "No clear CPU or GPU limit" => [
            "Kein eindeutiges CPU- oder GPU-Limit",
            "Aucune limite CPU ou GPU évidente",
            "Sin límite claro de CPU o GPU",
        ],
        "Full run" => ["Ganzer Lauf", "Essai complet", "Prueba completa"],
        "Opening segment" => ["Anfangsabschnitt", "Début de l’essai", "Tramo inicial"],
        "{} rows  ·  {} s" => [
            "{} Zeilen  ·  {} s",
            "{} lignes  ·  {} s",
            "{} filas  ·  {} s",
        ],
        "{} of {} present intervals have both busy times. {} of {} seconds have enough coverage." => {
            [
                "Für {} von {} Present-Intervallen liegen beide Auslastungszeiten vor. Bei {} von {} Sekunden reicht die Abdeckung.",
                "Les deux temps d’activité sont connus pour {} intervalles Present sur {}. La couverture suffit pour {} secondes sur {}.",
                "Hay tiempos de actividad de CPU y GPU en {} de {} intervalos de Present. La cobertura es suficiente en {} de {} segundos.",
            ]
        }
        "Seconds meeting the limit criteria  ·  CPU {}  ·  GPU {}" => [
            "Sekunden mit erreichtem Limit  ·  CPU {}  ·  GPU {}",
            "Secondes où les critères de limite sont remplis  ·  CPU {}  ·  GPU {}",
            "Segundos que cumplen los criterios del límite  ·  CPU {}  ·  GPU {}",
        ],
        "What to test next" => ["Nächste Tests", "Prochains tests", "Próximas pruebas"],
        "How these checks work" => [
            "So funktionieren die Prüfungen",
            "Méthode d’analyse",
            "Cómo se realizan las comprobaciones",
        ],
        "CPU busy" => ["CPU-Aktivität", "Activité CPU", "Actividad de CPU"],
        "CPU time divided by present time on matched rows" => [
            "CPU-Zeit geteilt durch die Present-Zeit in Zeilen mit beiden Messwerten",
            "Temps CPU divisé par le temps de présentation sur les lignes appariées",
            "Tiempo de CPU dividido por el tiempo de presentación en las filas emparejadas",
        ],
        "GPU busy" => ["GPU-Aktivität", "Activité GPU", "Actividad de GPU"],
        "GPU time divided by present time on matched rows" => [
            "GPU-Zeit geteilt durch die Present-Zeit in Zeilen mit beiden Messwerten",
            "Temps GPU divisé par le temps de présentation sur les lignes appariées",
            "Tiempo de GPU dividido por el tiempo de presentación en las filas emparejadas",
        ],
        "Stutters" => ["Ruckler", "Saccades", "Tirones"],
        "Intervals over 2.5 times the moving baseline" => [
            "Intervalle über dem 2,5-Fachen des gleitenden Referenzwerts",
            "Intervalles dépassant 2,5 fois la référence glissante",
            "Intervalos que superan 2,5 veces el valor de referencia móvil",
        ],
        "Stutter time" => ["Ruckelzeit", "Temps de saccade", "Tiempo con tirones"],
        "Share of measured time in stuttering intervals" => [
            "Anteil der Messzeit in Intervallen mit Rucklern",
            "Part du temps mesuré passée dans les intervalles saccadés",
            "Porcentaje del tiempo medido en intervalos con tirones",
        ],
        "Frame pacing" => ["Bildabstände", "Cadence des images", "Ritmo de fotogramas"],
        "{} intervals  ·  {} ms median" => [
            "{} Intervalle  ·  Median {} ms",
            "{} intervalles  ·  médiane de {} ms",
            "{} intervalos  ·  mediana de {} ms",
        ],
        "{} of {} adjacent pairs changed by at least {} ms. Stutters exceed 2.5 times the moving baseline." => {
            [
                "Bei {} von {} aufeinanderfolgenden Paaren betrug die Änderung mindestens {} ms. Ruckler überschreiten das 2,5-Fache des gleitenden Referenzwerts.",
                "Pour {} paires consécutives sur {}, la variation atteint au moins {} ms. Les saccades dépassent 2,5 fois la référence glissante.",
                "En {} de {} pares consecutivos, el cambio fue de al menos {} ms. Los tirones superan 2,5 veces la referencia móvil.",
            ]
        }
        "Insufficient reliable intervals to assess pacing." => [
            "Zu wenige zuverlässige Intervalle für die Bewertung der Bildfolge.",
            "Trop peu d’intervalles fiables pour évaluer la cadence.",
            "Faltan intervalos fiables para evaluar el ritmo.",
        ],
        "Longest stutter  ·  {} ms at {} s" => [
            "Längster Ruckler  ·  {} ms bei {} s",
            "Saccade la plus longue  ·  {} ms à {} s",
            "Tirón más largo  ·  {} ms en {} s",
        ],
        "Inspect ±1 s" => ["±1 s prüfen", "Examiner ±1 s", "Inspeccionar ±1 s"],
        "Correlations with present time" => [
            "Korrelationen mit der Present-Zeit",
            "Corrélations avec le temps de présentation",
            "Correlaciones con el tiempo de presentación",
        ],
        "Positive values mean higher readings coincided with slower frames. Negative values mean they coincided with faster frames." => {
            [
                "Positive Werte bedeuten, dass höhere Messwerte mit langsameren Bildern zusammenfielen. Bei negativen Werten waren die Bilder schneller.",
                "Des valeurs positives indiquent que les mesures élevées coïncident avec des images plus lentes. Des valeurs négatives indiquent des images plus rapides.",
                "Los valores positivos indican que las mediciones más altas coincidieron con fotogramas más lentos. Los negativos indican que coincidieron con fotogramas más rápidos.",
            ]
        }
        "Spearman rho requires at least 20 paired seconds covering half the timeline." => [
            "Spearmans Rho benötigt mindestens 20 Sekunden mit Wertepaaren, die die Hälfte des Zeitraums abdecken.",
            "Le rho de Spearman nécessite au moins 20 secondes de mesures appariées couvrant la moitié de la période.",
            "La rho de Spearman requiere al menos 20 segundos con pares de mediciones que cubran la mitad del periodo.",
        ],
        "Track {}  ·  {}" => ["Spur {}  ·  {}", "Piste {}  ·  {}", "Serie {}  ·  {}"],
        "Open the recorded track in Sensors" => [
            "Aufgezeichnete Spur unter Sensoren öffnen",
            "Ouvrir la piste enregistrée dans Capteurs",
            "Abrir la serie grabada en Sensores",
        ],
        "Too little variation" => [
            "Zu wenig Variation",
            "Variation trop faible",
            "Variación insuficiente",
        ],
        "Insufficient overlap" => [
            "Zu wenig Überlappung",
            "Chevauchement insuffisant",
            "Solapamiento insuficiente",
        ],
        "{} paired seconds" => [
            "{} s mit Wertepaaren",
            "{} s de mesures appariées",
            "{} s con pares de mediciones",
        ],
        "Sensor" => ["Sensor", "Capteur", "Sensor"],
        "Power" => ["Leistung", "Puissance", "Potencia"],
        "Temperature" => ["Temperatur", "Température", "Temperatura"],
        "Clock" => ["Takt", "Fréquence", "Frecuencia"],
        "Latency" => ["Latenz", "Latence", "Latencia"],
        "Application" => ["Anwendung", "Application", "Aplicación"],
        // Diagnostic evidence remains language-neutral outside the desktop
        "Repeat the same scene at lower render resolution. Compare frame times and GPU busy time with the original." => {
            [
                "Wiederhole die Szene mit niedrigerer Renderauflösung. Vergleiche Bildzeiten und GPU-Aktivität mit dem ursprünglichen Lauf.",
                "Rejouez la scène avec une résolution de rendu plus basse. Comparez les temps par image et les temps d’activité du GPU avec l’essai initial.",
                "Repite la escena con menor resolución de renderizado. Compara los tiempos de fotograma y de actividad de la GPU con la prueba original.",
            ]
        }
        "Repeat the same scene with fewer simulated objects or a shorter draw distance. Compare frame times and CPU busy time." => {
            [
                "Wiederhole die Szene mit weniger simulierten Objekten oder geringerer Sichtweite. Vergleiche Bildzeiten und CPU-Aktivität.",
                "Rejouez la scène avec moins d’objets simulés ou une distance d’affichage réduite. Comparez les temps par image et les temps d’activité du CPU.",
                "Repite la escena con menos objetos simulados o una distancia de dibujado menor. Compara los tiempos de fotograma y de actividad de la CPU.",
            ]
        }
        "Inspect the longest stutter in Sync & latency. Repeat the same scene to check whether the spike recurs." => {
            [
                "Prüfe den längsten Ruckler unter „Sync & Latenz“. Wiederhole die Szene und achte darauf, ob die Spitze erneut auftritt.",
                "Examinez la plus longue saccade dans « Synchro et latence ». Rejouez la scène pour voir si le pic se reproduit.",
                "Examina el tirón más largo en «Sincronización y latencia». Repite la escena para ver si vuelve a aparecer el pico.",
            ]
        }
        "Frequent large changes between frames warrant a pacing test. Compare the same sequence with one sustainable FPS cap and with the cap off." => {
            [
                "Häufige große Sprünge zwischen Bildern sprechen für einen Test der Bildfolge. Vergleiche dieselbe Szene mit einem stabil erreichbaren FPS-Limit und ohne Limit.",
                "Des écarts fréquents entre images justifient un test de cadence. Comparez la même séquence avec une limite de FPS tenable puis sans limite.",
                "Los cambios bruscos y frecuentes justifican probar el ritmo. Compara la misma secuencia con un límite de FPS sostenible y sin él.",
            ]
        }
        "Busy times can overlap. CPU time can include waits. Caps, synchronization and background work can mimic a hardware limit." => {
            [
                "Aktivitätszeiten können sich überschneiden. CPU-Zeiten können Wartezeiten enthalten. FPS-Limits, Synchronisation und Hintergrundlast können ein Hardwarelimit vortäuschen.",
                "Les périodes d’activité peuvent se chevaucher. Le temps CPU peut inclure des attentes. Les limites de FPS, la synchronisation et les tâches en arrière-plan peuvent simuler une limite matérielle.",
                "Los tiempos de actividad pueden solaparse. El de la CPU puede incluir esperas. Los límites de FPS, la sincronización y las tareas en segundo plano pueden parecer un límite de hardware.",
            ]
        }
        "The comparison needs at least 100 matched intervals and five well-sampled seconds covering 80% of the timeline." => {
            [
                "Für den Vergleich sind mindestens 100 gepaarte Intervalle und fünf gut erfasste Sekunden nötig, die 80 % des Zeitraums abdecken.",
                "La comparaison exige au moins 100 intervalles appariés et cinq secondes bien échantillonnées couvrant 80 % de la période.",
                "La comparación requiere al menos 100 intervalos emparejados y cinco segundos con suficientes muestras que cubran el 80 % del periodo.",
            ]
        }
        "Only the opening segment was analyzed, up to 60,000 rows or one hour." => [
            "Nur der Anfang wurde ausgewertet, bis zu 60.000 Zeilen oder eine Stunde.",
            "Seul le début a été analysé, dans la limite de 60 000 lignes ou d’une heure.",
            "Solo se analizó el tramo inicial, hasta 60 000 filas o una hora.",
        ],
        "Synthetic data cannot establish a hardware limit." => [
            "Synthetische Daten können kein Hardwarelimit belegen.",
            "Les données synthétiques ne permettent pas d’établir une limite matérielle.",
            "Los datos sintéticos no permiten determinar un límite de hardware.",
        ],
        "Missing, reversed or repeated timestamps prevent a reliable comparison of work per second." => {
            [
                "Fehlende, rückläufige oder doppelte Zeitstempel verhindern einen zuverlässigen Vergleich der Arbeit pro Sekunde.",
                "Des horodatages manquants, inversés ou répétés empêchent de comparer de façon fiable le travail par seconde.",
                "Las marcas de tiempo ausentes, invertidas o repetidas impiden comparar de forma fiable el trabajo por segundo.",
            ]
        }
        "A positive sync interval was requested. Waiting for refresh may constrain delivery." => [
            "Es wurde ein positives Synchronisationsintervall angefordert. Das Warten auf den Bildaufbau kann die Ausgabe begrenzen.",
            "Un intervalle de synchronisation positif a été demandé. L’attente du rafraîchissement peut limiter l’affichage.",
            "Se solicitó un intervalo de sincronización positivo. La espera del refresco puede limitar la entrega de fotogramas.",
        ],
        "Generated or repeated frames, bursts or incomplete generation telemetry make present cadence ambiguous." => {
            [
                "Generierte oder wiederholte Bilder, Häufungen oder unvollständige Messdaten zur Bilderzeugung erschweren die Bewertung der Present-Abstände.",
                "Les images générées ou répétées, les rafales ou les données de génération incomplètes compliquent l’interprétation de la cadence des appels Present.",
                "Los fotogramas generados o repetidos, las ráfagas o los datos de generación incompletos dificultan interpretar el ritmo de Present.",
            ]
        }
        "Pacing needs 100 intervals spanning about 80–120% of elapsed time and reliable delivery timing." => {
            [
                "Die Bewertung der Bildfolge benötigt 100 Intervalle über etwa 80–120 % der verstrichenen Zeit und zuverlässige Ausgabezeiten.",
                "L’analyse de cadence exige 100 intervalles couvrant environ 80 à 120 % du temps écoulé et des mesures de livraison fiables.",
                "Para evaluar el ritmo hacen falta 100 intervalos que sumen cerca del 80–120 % del tiempo transcurrido y tiempos de entrega fiables.",
            ]
        }
        "Pacing uses present calls. Visible stutter can differ from submission timing." => [
            "Die Bildfolge basiert auf Present-Aufrufen. Sichtbare Ruckler können von den Einreichungszeiten abweichen.",
            "La cadence repose sur les appels Present. Les saccades visibles peuvent différer des variations à la soumission.",
            "El ritmo se basa en las llamadas a Present. Los tirones visibles pueden diferir de los tiempos de envío.",
        ],
        "The limit check requires positive CPU and GPU busy times on at least 100 intervals and 80% of presents. At least five one-second windows and 80% of all windows must agree." => {
            [
                "Die Prüfung erfordert positive CPU- und GPU-Aktivitätszeiten für mindestens 100 Intervalle und 80 % der Present-Aufrufe. Mindestens fünf Sekundenfenster und 80 % aller Fenster müssen übereinstimmen.",
                "Le test exige des temps d’activité CPU et GPU positifs pour au moins 100 intervalles et 80 % des appels Present. Au moins cinq fenêtres d’une seconde et 80 % de toutes les fenêtres doivent concorder.",
                "La prueba exige tiempos de actividad positivos de CPU y GPU en al menos 100 intervalos y el 80 % de las llamadas a Present. Deben coincidir al menos cinco ventanas de un segundo y el 80 % del total.",
            ]
        }
        "A window needs 750–1250 ms of present time and at least 10 matched intervals covering 80% of rows and present time." => {
            [
                "Ein Fenster benötigt 750–1250 ms Present-Zeit und mindestens 10 gepaarte Intervalle, die 80 % der Zeilen und der Present-Zeit abdecken.",
                "Une fenêtre exige 750 à 1 250 ms de temps de présentation et au moins 10 intervalles appariés couvrant 80 % des lignes et du temps de présentation.",
                "Cada ventana requiere entre 750 y 1250 ms de presentación y al menos 10 intervalos emparejados que cubran el 80 % de las filas y del tiempo de presentación.",
            ]
        }
        "The leading device must account for 90–110% of matched present time and the other at most 75%. On two thirds of matches the leading device must be busier and reach 80% of the interval." => {
            [
                "Die stärker ausgelastete Komponente muss 90–110 % der gepaarten Present-Zeit erreichen, die andere höchstens 75 %. In zwei Dritteln der Paare muss die erste Komponente aktiver sein und 80 % des Intervalls erreichen.",
                "Le composant dominant doit atteindre 90 à 110 % du temps de présentation apparié, l’autre au plus 75 %. Sur deux tiers des paires, le premier doit être plus actif et atteindre 80 % de l’intervalle.",
                "El componente dominante debe alcanzar el 90–110 % del tiempo de presentación emparejado y el otro, como máximo, el 75 %. En dos tercios de los pares, el primero debe tener más actividad y alcanzar el 80 % del intervalo.",
            ]
        }
        "Pacing prefers measured display intervals. Stutters exceed 2.5 times the moving baseline. Three or more trigger a replay check." => {
            [
                "Die Analyse bevorzugt gemessene Anzeigeintervalle. Ruckler überschreiten das 2,5-Fache des gleitenden Referenzwerts. Ab drei Rucklern empfiehlt sich eine Prüfung per Wiedergabe.",
                "L’analyse privilégie les intervalles d’affichage mesurés. Les saccades dépassent 2,5 fois la référence glissante. À partir de trois, une vérification en relecture est proposée.",
                "Se priorizan los intervalos de visualización medidos. Los tirones superan 2,5 veces la referencia móvil. A partir de tres se recomienda revisar la reproducción.",
            ]
        }
        "Large steps reach both 2 ms and 25% of the median interval. The cap test requires at least 90 adjacent pairs and large steps in at least 10% of them." => {
            [
                "Große Sprünge erreichen sowohl 2 ms als auch 25 % des Medianintervalls. Der Test mit FPS-Limit setzt mindestens 90 benachbarte Paare mit großen Sprüngen bei mindestens 10 % davon voraus.",
                "Un grand écart atteint à la fois 2 ms et 25 % de l’intervalle médian. Le test de limite exige au moins 90 paires consécutives, dont au moins 10 % présentent un grand écart.",
                "Un salto grande alcanza tanto 2 ms como el 25 % del intervalo mediano. La prueba de límite requiere al menos 90 pares consecutivos y saltos grandes en al menos el 10 % de ellos.",
            ]
        }
        "Spearman rho compares mean present time with mean readings in the same second. Frame channels use matched rows. Missing seconds stay empty." => {
            [
                "Spearmans Rho vergleicht die mittlere Present-Zeit mit den mittleren Messwerten derselben Sekunde. Bildkanäle nutzen gepaarte Zeilen. Sekunden ohne Messwerte bleiben leer.",
                "Le rho de Spearman compare le temps de présentation moyen aux mesures moyennes de la même seconde. Les canaux par image utilisent les lignes appariées. Les secondes sans données restent vides.",
                "La rho de Spearman compara el tiempo medio de presentación con las mediciones medias del mismo segundo. Los canales por fotograma usan filas emparejadas. Los segundos sin datos quedan vacíos.",
            ]
        }
        "A coefficient needs 20 paired seconds covering at least half the timeline. A value repeated in over 90% of pairs is too uniform." => {
            [
                "Ein Koeffizient benötigt 20 Sekunden mit Wertepaaren über mindestens die Hälfte der Zeitachse. Ein Wert, der sich in über 90 % der Paare wiederholt, variiert zu wenig.",
                "Un coefficient exige 20 secondes de mesures appariées couvrant au moins la moitié de la période. Une valeur répétée dans plus de 90 % des paires varie trop peu.",
                "El coeficiente requiere 20 segundos de mediciones emparejadas que cubran al menos la mitad del periodo. Un valor repetido en más del 90 % de los pares varía demasiado poco.",
            ]
        }
        "Sensor comparisons use up to the first 12 tracks and 20,000 samples per track." => [
            "Der Vergleich nutzt höchstens die ersten 12 Sensorspuren mit jeweils bis zu 20.000 Messwerten.",
            "La comparaison utilise au plus les 12 premières pistes de capteurs et 20 000 mesures par piste.",
            "La comparación usa hasta las 12 primeras series de sensores y 20 000 muestras por serie.",
        ],
        "Correlations are descriptive. Sensor delays and shared trends can produce associations without causation." => {
            [
                "Korrelationen beschreiben Zusammenhänge. Sensorverzögerungen und gemeinsame Trends können auch ohne kausale Beziehung zu Korrelationen führen.",
                "Les corrélations sont descriptives. Les retards des capteurs et les tendances communes peuvent créer des associations sans lien de cause à effet.",
                "Las correlaciones son descriptivas. Los retrasos de los sensores y las tendencias comunes pueden crear asociaciones sin relación causal.",
            ]
        }
        // Companion display and full-window readouts
        "Companion closed because the selected display disconnected." => [
            "Das Zusatzfenster wurde geschlossen, weil der gewählte Bildschirm getrennt wurde.",
            "La fenêtre secondaire a été fermée après la déconnexion de l’écran sélectionné.",
            "Se cerró la ventana auxiliar porque se desconectó la pantalla seleccionada.",
        ],
        "Could not place the companion. Use Large view in this window." => [
            "Das Zusatzfenster konnte nicht platziert werden. Verwende hier die Großansicht.",
            "Impossible de placer la fenêtre secondaire. Utilisez la vue agrandie dans cette fenêtre.",
            "No se pudo situar la ventana auxiliar. Usa la vista amplia en esta ventana.",
        ],
        "Companion on" => [
            "Zusatzfenster aktiv",
            "Écran secondaire actif",
            "Auxiliar activa",
        ],
        "Companion" => ["Zusatzfenster", "Écran secondaire", "Ventana auxiliar"],
        "Second display" => ["Zweiter Bildschirm", "Deuxième écran", "Segunda pantalla"],
        "Close companion" => [
            "Zusatzfenster schließen",
            "Fermer la fenêtre secondaire",
            "Cerrar ventana auxiliar",
        ],
        "Use Large view in this window." => [
            "Verwende die Großansicht in diesem Fenster.",
            "Utilisez la vue agrandie dans cette fenêtre.",
            "Usa la vista amplia en esta ventana.",
        ],
        "Connect a second display or use Large view in this window." => [
            "Schließe einen zweiten Bildschirm an oder nutze hier die Großansicht.",
            "Connectez un deuxième écran ou utilisez la vue agrandie dans cette fenêtre.",
            "Conecta una segunda pantalla o usa la vista amplia en esta ventana.",
        ],
        "Choose a display away from the fullscreen game." => [
            "Wähle einen anderen Bildschirm als den des Vollbildspiels.",
            "Choisissez un autre écran que celui du jeu en plein écran.",
            "Elige una pantalla distinta a la del juego a pantalla completa.",
        ],
        "Shows monitoring, recordings and replay. Start a session separately in RustCapX." => [
            "Zeigt Überwachung, Aufnahme und Wiedergabe. Starte die Sitzung separat in RustCapX.",
            "Affiche le suivi, la capture et la relecture. Démarrez la session dans RustCapX.",
            "Muestra la monitorización, la captura y la reproducción. Inicia la sesión en RustCapX.",
        ],
        "Show readings in a separate window for exclusive fullscreen games." => [
            "Messwerte bei Spielen im exklusiven Vollbild in einem separaten Fenster anzeigen.",
            "Afficher les mesures dans une fenêtre séparée pour les jeux en plein écran exclusif.",
            "Muestra las mediciones en una ventana aparte para juegos a pantalla completa exclusiva.",
        ],
        "Close" => ["Schließen", "Fermer", "Cerrar"],
        "{} to start" => [
            "Mit {} starten",
            "Appuyez sur {} pour démarrer",
            "Pulsa {} para empezar",
        ],
        "Ready for a session" => [
            "Bereit für eine Sitzung",
            "Prêt pour une session",
            "Todo listo para una sesión",
        ],
        "Start monitoring, recording or replay in RustCapX." => [
            "Starte eine Überwachung, Aufnahme oder Wiedergabe in RustCapX.",
            "Démarrez le suivi, la capture ou la relecture dans RustCapX.",
            "Inicia la monitorización, captura o reproducción en RustCapX.",
        ],
        "Display" => ["Anzeige", "Affichage", "Pantalla"],
        "Present" => ["Present", "Present", "Present"],
        "{} 1% low" => ["{} 1% Low", "{} 1 % low", "{} 1 % bajo"],
        "{} 0.1% low" => ["{} 0,1% Low", "{} 0,1 % low", "{} 0,1 % bajo"],
        "GPU load" => ["GPU-Last", "Charge GPU", "Carga de GPU"],
        "GPU utilization" => ["GPU-Auslastung", "Utilisation du GPU", "Uso de la GPU"],
        "GPU temperature" => ["GPU-Temperatur", "Température GPU", "Temperatura GPU"],
        "GPU core temperature" => [
            "GPU-Kerntemperatur",
            "Température du cœur GPU",
            "Temperatura del núcleo de la GPU",
        ],
        "Reported GPU power" => [
            "Gemeldete GPU-Leistung",
            "Puissance GPU mesurée",
            "Potencia indicada de la GPU",
        ],
        "CPU load" => ["CPU-Last", "Charge CPU", "Carga de CPU"],
        "Total CPU utilization" => [
            "Gesamte CPU-Auslastung",
            "Utilisation totale du CPU",
            "Uso total de la CPU",
        ],
        "{} intervals" => ["{}-Intervalle", "Intervalles · {}", "Intervalos · {}"],
        "Stutter  {}%" => ["Ruckler  {} %", "Saccades  {} %", "Tirones  {} %"],
        "PC latency  {} ms" => [
            "PC-Latenz  {} ms",
            "Latence PC  {} ms",
            "Latencia del PC  {} ms",
        ],
        // Frame limit setup
        "Present interval" => [
            "Present-Intervall",
            "Intervalle de présentation",
            "Intervalo de presentación",
        ],
        "Frame limit" => ["FPS-Limit", "Limite de FPS", "Límite de FPS"],
        "Also sets the reference for Analysis and Compare. Changes the simulation and the next local timer test." => {
            [
                "Setzt auch den Referenzwert für Analyse und Vergleich. Ändert die Simulation und den nächsten lokalen Timertest.",
                "Définit aussi la référence pour Analyse et Comparer. Modifie la simulation et le prochain test du minuteur local.",
                "También fija la referencia para Análisis y Comparar. Cambia la simulación y la siguiente prueba del temporizador local.",
            ]
        }
        "Policy" => ["Strategie", "Stratégie", "Estrategia"],
        "Cadence" => ["Takt", "Cadence", "Cadencia"],
        "Balanced" => ["Ausgewogen", "Équilibrée", "Equilibrada"],
        "Strict" => ["Strikt", "Stricte", "Estricta"],
        "Keep the schedule. A late frame can shorten the next interval." => [
            "Zeitplan beibehalten. Ein verspätetes Bild kann das nächste Intervall verkürzen.",
            "Conserve le rythme prévu. Une image tardive peut raccourcir l’intervalle suivant.",
            "Mantiene el ritmo previsto. Un fotograma tardío puede acortar el siguiente intervalo.",
        ],
        "Absorb small wake delays. Reset after late work or a large delay." => [
            "Kleine Verzögerungen beim Aufwachen ausgleichen. Bei später Fertigstellung oder großer Verzögerung neu beginnen.",
            "Absorbe les petits retards de réveil. Repart après une fin de tâche tardive ou un retard important.",
            "Compensa pequeños retrasos al despertar. Reinicia tras un trabajo tardío o una demora significativa.",
        ],
        "Allow a full period each time. Late wakes reduce average FPS." => [
            "Immer eine volle Periode abwarten. Spätes Aufwachen senkt die mittlere FPS-Zahl.",
            "Attend une période entière à chaque fois. Un réveil tardif réduit les FPS moyens.",
            "Espera siempre un periodo completo. Los despertares tardíos reducen los FPS medios.",
        ],
        "Workload" => ["Last", "Charge", "Carga"],
        "Steady" => ["Konstant", "Stable", "Constante"],
        "Variable" => ["Variabel", "Variable", "Variable"],
        "Stalls" => ["Aussetzer", "Blocages", "Parones"],
        "From run" => ["Aus Lauf", "Depuis l’essai", "De la prueba"],
        "First row" => ["Erste Zeile", "Première ligne", "Primera fila"],
        "of {}   ·   Up to {} consecutive samples" => [
            "von {}   ·   Bis zu {} aufeinanderfolgende Messwerte",
            "sur {}   ·   Jusqu’à {} mesures consécutives",
            "de {}   ·   Hasta {} muestras consecutivas",
        ],
        "Pacing setup" => [
            "Taktung einstellen",
            "Réglage de la cadence",
            "Configurar ritmo",
        ],
        "Simulation" => ["Simulation", "Simulation", "Simulación"],
        "Experiment here without changing a running game." => [
            "Hier kannst du testen, ohne ein laufendes Spiel zu verändern.",
            "Faites des essais sans modifier le jeu en cours.",
            "Haz pruebas sin modificar el juego en ejecución.",
        ],
        // Game-specific guidance and launch review
        "Engine" => ["Engine", "Moteur", "Motor"],
        "Launcher only" => ["Nur Launcher", "Lanceur uniquement", "Solo lanzador"],
        "Renderer" => ["Renderer", "Moteur de rendu", "Renderizador"],
        "For Source games that accept +fps_max. Some games clamp or save this value." => [
            "Für Source-Spiele, die +fps_max akzeptieren. Einige Spiele begrenzen oder speichern den Wert.",
            "Pour les jeux Source qui acceptent +fps_max. Certains jeux plafonnent ou enregistrent la valeur.",
            "Para juegos de Source que aceptan +fps_max. Algunos juegos restringen o guardan este valor.",
        ],
        "For UE5 builds that allow device profile overrides. Retail builds may ignore the option or replace it with the in-game limit." => {
            [
                "Für UE5-Versionen, die Änderungen am Geräteprofil erlauben. Verkaufsversionen können die Option ignorieren oder das spielinterne Limit verwenden.",
                "Pour les versions UE5 qui autorisent la modification des profils d’appareil. Les versions commerciales peuvent ignorer ce réglage ou utiliser la limite du jeu.",
                "Para versiones de UE5 que permitan modificar el perfil del dispositivo. Las versiones comerciales pueden ignorar la opción o usar el límite del juego.",
            ]
        }
        "For CryEngine games that accept sys_MaxFPS with VSync off. Some games restrict console variables." => {
            [
                "Für CryEngine-Spiele, die sys_MaxFPS bei ausgeschaltetem VSync akzeptieren. Einige Spiele schränken Konsolenvariablen ein.",
                "Pour les jeux CryEngine qui acceptent sys_MaxFPS avec la VSync désactivée. Certains jeux restreignent les variables de console.",
                "Para juegos de CryEngine que aceptan sys_MaxFPS con VSync desactivado. Algunos juegos restringen las variables de consola.",
            ]
        }
        "For ioquake3 and compatible Quake III clients. The game may save the limit. Timer precision can affect the actual rate." => {
            [
                "Für ioquake3 und kompatible Quake III-Clients. Das Spiel kann das Limit speichern. Die Timerpräzision kann die Bildrate beeinflussen.",
                "Pour ioquake3 et les clients Quake III compatibles. Le jeu peut enregistrer la limite. La précision du minuteur peut influer sur la cadence réelle.",
                "Para ioquake3 y clientes compatibles con Quake III. El juego puede guardar el límite. La precisión del temporizador puede afectar a la tasa real.",
            ]
        }
        "For games built with Godot 4.2 or later. The game can override this limit." => [
            "Für Spiele ab Godot 4.2. Das Spiel kann das Limit überschreiben.",
            "Pour les jeux développés avec Godot 4.2 ou une version ultérieure. Le jeu peut modifier cette limite.",
            "Para juegos creados con Godot 4.2 o posterior. El juego puede modificar este límite.",
        ],
        "Use Steam Launch Options or EA app → View properties → Advanced launch options. Check Performance Display in game." => {
            [
                "Nutze die Steam-Startoptionen oder EA app → Eigenschaften anzeigen → Erweiterte Startoptionen. Prüfe die Leistungsanzeige im Spiel.",
                "Utilisez les options de lancement Steam ou EA app → Afficher les propriétés → Options de lancement avancées. Vérifiez l’affichage des performances en jeu.",
                "Usa las opciones de lanzamiento de Steam o EA app → Ver propiedades → Opciones avanzadas de inicio. Comprueba el indicador de rendimiento en el juego.",
            ]
        }
        "Prefer the FPS limit in Video Settings. To set the client limit at startup instead, copy this to Steam Launch Options." => {
            [
                "Nutze möglichst das FPS-Limit in den Videoeinstellungen. Für ein Limit beim Clientstart kopiere die Option in die Steam-Startoptionen.",
                "Privilégiez la limite de FPS des réglages vidéo. Pour limiter le client au démarrage, copiez cette option dans les options de lancement Steam.",
                "Usa preferentemente el límite de FPS de los ajustes de vídeo. Para limitar el cliente al iniciarlo, copia la opción en las opciones de lanzamiento de Steam.",
            ]
        }
        "Use Steam Launch Options for VRChat on PC. This game-specific option overrides the default cap. In VR the default follows the headset." => {
            [
                "Nutze die Steam-Startoptionen für VRChat am PC. Diese Option ersetzt das Standardlimit. In VR richtet es sich nach dem Headset.",
                "Utilisez les options de lancement Steam pour VRChat sur PC. Cette option remplace la limite par défaut. En VR, la limite par défaut suit le casque.",
                "Usa las opciones de lanzamiento de Steam para VRChat en PC. Esta opción sustituye el límite predeterminado. En RV el valor predeterminado depende del visor.",
            ]
        }
        "Only for games already using DXVK 3.x. Replaces DXVK_CONFIG for this launch and its child processes." => {
            [
                "Nur für Spiele, die bereits DXVK 3.x verwenden. Ersetzt DXVK_CONFIG für diesen Start und alle untergeordneten Prozesse.",
                "Uniquement pour les jeux utilisant déjà DXVK 3.x. Remplace DXVK_CONFIG pour ce lancement et ses processus enfants.",
                "Solo para juegos que ya usan DXVK 3.x. Sustituye DXVK_CONFIG durante este inicio y en sus procesos secundarios.",
            ]
        }
        "Only for games already using DXVK 2.x. This launch and its child processes inherit the variable. DXVK 3.0 removed it." => {
            [
                "Nur für Spiele, die bereits DXVK 2.x verwenden. Der gestartete Prozess und seine Unterprozesse erben die Variable. In DXVK 3.0 wurde sie entfernt.",
                "Uniquement pour les jeux utilisant déjà DXVK 2.x. Le processus lancé et ses processus enfants héritent de la variable. DXVK 3.0 l’a supprimée.",
                "Solo para juegos que ya usan DXVK 2.x. El proceso iniciado y sus procesos secundarios heredan la variable. Se eliminó en DXVK 3.0.",
            ]
        }
        "In-game FPS limits" => [
            "FPS-Limits im Spiel",
            "Limites de FPS en jeu",
            "Límites de FPS en el juego",
        ],
        "Choose a foreground limit in the game. Set Frame limit above to the same value, record gameplay, then open Check a recorded frame limit." => {
            [
                "Wähle im Spiel ein FPS-Limit für den Vordergrund. Setze oben dasselbe FPS-Limit, nimm eine Spielszene auf und öffne „Check a recorded frame limit“.",
                "Choisissez une limite de FPS au premier plan dans le jeu. Réglez la même limite ci-dessus, enregistrez une partie puis ouvrez « Check a recorded frame limit ».",
                "Elige un límite de FPS en primer plano en el juego. Fija el mismo límite arriba, graba una partida y abre «Check a recorded frame limit».",
            ]
        }
        "Fortnite → Settings → Video → Display → Frame Rate Limit" => [
            "Fortnite → Einstellungen → Grafik → Anzeige → Begrenzung der Bildfrequenz",
            "Fortnite → Paramètres → Vidéo → Affichage → Limite d’images par seconde",
            "Fortnite → Ajustes → Vídeo → Pantalla → Límite de fotogramas",
        ],
        "Rocket League → Settings → Video → Frames Per Second" => [
            "Rocket League → Einstellungen → Video → Bilder pro Sekunde",
            "Rocket League → Paramètres → Vidéo → Images par seconde",
            "Rocket League → Ajustes → Vídeo → Fotogramas por segundo",
        ],
        "Guild Wars 2 → Options → Graphics Options → Display → Frame Limiter" => [
            "Guild Wars 2 → Optionen → Grafikoptionen → Anzeige → Bildratenbegrenzung",
            "Guild Wars 2 → Options → Options graphiques → Affichage → Limite d’images par seconde",
            "Guild Wars 2 → Opciones → Opciones gráficas → Pantalla → Límite de fotogramas",
        ],
        "Roblox on Windows → Settings → Maximum Framerate" => [
            "Roblox unter Windows → Einstellungen → Maximale Bildrate",
            "Roblox sous Windows → Paramètres → Fréquence d’images maximale",
            "Roblox en Windows → Configuración → Frecuencia máxima de fotogramas",
        ],
        "World of Warcraft → Options → Graphics → Max Foreground FPS" => [
            "World of Warcraft → Optionen → Grafik → Max. FPS im Vordergrund",
            "World of Warcraft → Options → Graphismes → IPS max. au premier plan",
            "World of Warcraft → Opciones → Gráficos → FPS máximos en primer plano",
        ],
        "For other games, look for a gameplay FPS limit in Video or Graphics. Menu and background limits can be separate." => {
            [
                "Suche bei anderen Spielen unter Video oder Grafik nach dem FPS-Limit. Für Menüs und den Hintergrund können eigene Limits gelten.",
                "Dans les autres jeux, cherchez la limite de FPS dans Vidéo ou Graphismes. Les menus et l’arrière-plan peuvent avoir leurs propres limites.",
                "En otros juegos, busca el límite de FPS en Vídeo o Gráficos. Puede haber otros límites para los menús y el segundo plano.",
            ]
        }
        "Game frame limit at launch" => [
            "FPS-Limit beim Spielstart",
            "Limite de FPS au lancement",
            "Límite de FPS al iniciar el juego",
        ],
        "Prefer the game's built-in FPS limit. Use one limiter at a time. Simulation policies apply only to RustCapX." => {
            [
                "Nutze bevorzugt das FPS-Limit im Spiel und nur einen Begrenzer gleichzeitig. Die Simulationsstrategie gilt nur für RustCapX.",
                "Privilégiez la limite de FPS du jeu. N’utilisez qu’un limiteur à la fois. La stratégie de simulation s’applique uniquement à RustCapX.",
                "Da prioridad al límite de FPS del juego. Usa un solo limitador a la vez. La estrategia de simulación solo se aplica a RustCapX.",
            ]
        }
        "Choose a frame limit from 1 to 1000 FPS." => [
            "Wähle ein FPS-Limit zwischen 1 und 1000.",
            "Choisissez une limite de 1 à 1 000 FPS.",
            "Elige un límite de entre 1 y 1000 FPS.",
        ],
        "Copy launch options" => [
            "Startoptionen kopieren",
            "Copier les options de lancement",
            "Copiar opciones de lanzamiento",
        ],
        "Copy environment variable" => [
            "Umgebungsvariable kopieren",
            "Copier la variable d’environnement",
            "Copiar variable de entorno",
        ],
        "Rounded to {} FPS for launch. The analysis target stays unchanged." => [
            "Für den Start auf {} FPS gerundet. Der Zielwert für die Analyse bleibt unverändert.",
            "Valeur arrondie à {} FPS au lancement. La cible d’analyse reste inchangée.",
            "Se redondea a {} FPS al iniciar. El objetivo de análisis se mantiene.",
        ],
        "Record gameplay and use Check a recorded frame limit with the launch FPS. A game can ignore the request." => {
            [
                "Nimm eine Spielszene auf und prüfe das Startlimit unter „Check a recorded frame limit“. Das Spiel kann die Vorgabe ignorieren.",
                "Enregistrez une partie et vérifiez la limite de lancement dans « Check a recorded frame limit ». Le jeu peut ignorer la demande.",
                "Graba una partida y comprueba el límite de inicio en «Check a recorded frame limit». El juego puede ignorar la solicitud.",
            ]
        }
        "Only paste this into a launcher that accepts environment variables. Steam’s Windows Launch Options field takes arguments." => {
            [
                "Nur in einem Launcher mit Unterstützung für Umgebungsvariablen einfügen. Das Feld für Steam-Startoptionen unter Windows erwartet Argumente.",
                "Collez cette valeur uniquement dans un lanceur acceptant les variables d’environnement. Sous Windows, les options de lancement de Steam attendent des arguments.",
                "Pega esto solo en un lanzador que admita variables de entorno. En Windows, el campo de opciones de lanzamiento de Steam recibe argumentos.",
            ]
        }
        "In Steam, open Properties → General → Launch Options. Remove the option to stop requesting the cap. Use the approved launcher for protected games." => {
            [
                "Öffne in Steam Eigenschaften → Allgemein → Startoptionen. Entferne die Option, um das Limit aufzuheben. Nutze für geschützte Spiele den vorgesehenen Launcher.",
                "Dans Steam, ouvrez Propriétés → Général → Options de lancement. Supprimez l’option pour retirer la limite demandée. Utilisez le lanceur autorisé pour les jeux protégés.",
                "En Steam, abre Propiedades → General → Opciones de lanzamiento. Elimina la opción para dejar de solicitar el límite. Usa el lanzador autorizado para juegos protegidos.",
            ]
        }
        "Direct launch is available on Windows." => [
            "Direktstart ist unter Windows verfügbar.",
            "Le lancement direct est disponible sous Windows.",
            "El inicio directo está disponible en Windows.",
        ],
        "Paste the full path to a local game .exe without arguments." => [
            "Füge den vollständigen Pfad zur lokalen .exe-Datei des Spiels ohne Argumente ein.",
            "Collez le chemin complet du fichier .exe local du jeu, sans arguments.",
            "Pega la ruta completa del archivo .exe local del juego sin argumentos.",
        ],
        "Choose the game itself outside Windows system folders." => [
            "Wähle ein Spiel außerhalb der Windows-Systemordner.",
            "Choisissez le jeu en dehors des dossiers système de Windows.",
            "Elige el juego fuera de las carpetas del sistema de Windows.",
        ],
        "Use the game's approved launcher and copy the matching launch option." => [
            "Nutze den vorgesehenen Launcher und kopiere die passende Startoption.",
            "Utilisez le lanceur autorisé du jeu et copiez l’option de lancement correspondante.",
            "Usa el lanzador autorizado del juego y copia la opción de lanzamiento correspondiente.",
        ],
        "Choose the game executable itself. Shells, tools and launchers are unsupported." => [
            "Wähle die ausführbare Datei des Spiels. Shells, Werkzeuge und Launcher werden nicht unterstützt.",
            "Choisissez l’exécutable du jeu. Les interpréteurs de commandes, outils et lanceurs ne sont pas pris en charge.",
            "Elige el ejecutable del juego. No se admiten intérpretes de comandos, herramientas ni lanzadores.",
        ],
        "Choose a game on a local drive." => [
            "Wähle ein Spiel auf einem lokalen Laufwerk.",
            "Choisissez un jeu sur un disque local.",
            "Elige un juego en una unidad local.",
        ],
        "Check that the game path exists" => [
            "Prüfe, ob der Spielpfad existiert",
            "Vérifiez que le chemin du jeu existe",
            "Comprueba que la ruta del juego existe",
        ],
        "Choose a locally stored game without links or junctions." => [
            "Wähle ein lokal gespeichertes Spiel ohne Verknüpfungen oder Verzeichnispunkte.",
            "Choisissez un jeu stocké localement sans lien ni point de jonction.",
            "Elige un juego almacenado localmente sin enlaces ni puntos de unión.",
        ],
        "Cannot open the game executable" => [
            "Die ausführbare Datei des Spiels lässt sich nicht öffnen",
            "Impossible d’ouvrir l’exécutable du jeu",
            "No se puede abrir el ejecutable del juego",
        ],
        "Choose a regular game file." => [
            "Wähle eine reguläre Spieldatei.",
            "Choisissez un fichier de jeu ordinaire.",
            "Elige un archivo de juego normal.",
        ],
        "The game path cannot be displayed" => [
            "Der Spielpfad kann nicht angezeigt werden",
            "Impossible d’afficher le chemin du jeu",
            "No se puede mostrar la ruta del juego",
        ],
        "The executable changed. Review it again." => [
            "Die ausführbare Datei wurde geändert. Prüfe sie erneut.",
            "L’exécutable a changé. Vérifiez-le de nouveau.",
            "El ejecutable ha cambiado. Vuelve a revisarlo.",
        ],
        "Use the game's launcher for this option." => [
            "Nutze für diese Option den Launcher des Spiels.",
            "Utilisez le lanceur du jeu pour cette option.",
            "Usa el lanzador del juego para esta opción.",
        ],
        "Launch failed" => [
            "Start fehlgeschlagen",
            "Échec du lancement",
            "Error al iniciar",
        ],
        "Finish the current session before launching a game." => [
            "Beende die aktuelle Sitzung vor dem Spielstart.",
            "Terminez la session en cours avant de lancer le jeu.",
            "Termina la sesión actual antes de iniciar un juego.",
        ],
        "Only run a game you trust. It inherits RustCapX’s permissions. The game may ignore the limit." => {
            [
                "Starte nur ein vertrauenswürdiges Spiel. Es erbt die Rechte von RustCapX und kann das Limit ignorieren.",
                "Ne lancez qu’un jeu de confiance. Il hérite des autorisations de RustCapX et peut ignorer la limite.",
                "Inicia solo juegos de confianza. Heredan los permisos de RustCapX y pueden ignorar el límite.",
            ]
        }
        "Launch once" => ["Einmal starten", "Lancer une fois", "Iniciar una vez"],
        "For direct launch, run RustCapX as a normal user and paste a trusted game executable that supports standalone play." => {
            [
                "Starte RustCapX für den Direktstart ohne Administratorrechte. Füge den Pfad zur vertrauenswürdigen Spieldatei ein, die ohne Launcher läuft.",
                "Pour un lancement direct, ouvrez RustCapX sans droits administrateur. Collez le chemin de l’exécutable d’un jeu de confiance pouvant démarrer seul.",
                "Para el inicio directo, abre RustCapX sin privilegios de administrador y pega la ruta del ejecutable de un juego de confianza que funcione sin lanzador.",
            ]
        }
        "Review launch" => ["Start prüfen", "Vérifier le lancement", "Revisar inicio"],
        "Started process {}. Check the frame rate in game." => [
            "Prozess {} gestartet. Prüfe die Bildrate im Spiel.",
            "Processus {} lancé. Vérifiez la cadence du jeu.",
            "Proceso {} iniciado. Comprueba los FPS en el juego.",
        ],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Page;

    #[test]
    fn language_choices_have_native_names_and_stable_preference_values() {
        assert_eq!(Language::default(), Language::English);
        assert_eq!(
            Language::ALL.map(Language::name),
            ["English", "Deutsch", "Français", "Español"]
        );
        for (language, key) in Language::ALL
            .into_iter()
            .zip(["english", "german", "french", "spanish"])
        {
            let saved = serde_json::to_value(language).unwrap();
            assert_eq!(saved, key);
            assert_eq!(serde_json::from_value::<Language>(saved).unwrap(), language);
        }
    }

    #[test]
    fn only_exact_english_labels_are_translated() {
        let source = "Open record…";
        assert_eq!(
            Language::ALL.map(|l| l.text(source)),
            [source, "Öffnen…", "Ouvrir…", "Abrir…"]
        );
        for language in Language::ALL {
            for unknown in ["", "Open record...", "open record…", "RustCapX"] {
                assert_eq!(language.text(unknown), unknown);
            }
        }
    }

    #[test]
    fn translated_messages_preserve_inserted_values_verbatim() {
        for lang in Language::ALL {
            for (pattern, count) in [
                ("{} ms · Analysis, Compare and Pacer", 1),
                ("{} toggles capture. {} toggles the overlay.", 2),
                (
                    "{} toggles capture. The overlay is unavailable in opaque mode.",
                    1,
                ),
                (
                    "{}  ·  {} s capture  ·  {} s delay  ·  {} ms sensors  ·  {} FPS",
                    5,
                ),
                ("{} rows  ·  {} s", 2),
                ("{} to start", 1),
                ("{} intervals  ·  {} ms median", 2),
                ("Longest stutter  ·  {} ms at {} s", 2),
                (
                    "Rounded to {} FPS for launch. The analysis target stays unchanged.",
                    1,
                ),
                ("Started process {}. Check the frame rate in game.", 1),
            ] {
                assert_eq!(lang.text(pattern).matches("{}").count(), count);
            }
            let text = lang.message("Track {}  ·  {}", ["34".into(), "Capture {}".into()]);
            assert!(text.ends_with("34  ·  Capture {}"));
        }
    }

    #[test]
    fn every_page_and_primary_action_has_a_complete_entry() {
        let pages = Page::ALL
            .into_iter()
            .flat_map(|page| [page.label(), page.title()]);
        for source in pages.chain([
            "Language",
            "Appearance",
            "Game profiles",
            "Apply profile",
            "Save profile",
            "Confirm deletion",
            "Confirm replacement",
            "Keyboard shortcuts",
            "Global hotkeys",
            "Restore defaults",
            "Insights",
            "Possible CPU limit",
            "What to test next",
            "Inspect ±1 s",
            "How these checks work",
            "Companion",
            "Close companion",
            "Ready for a session",
            "Game frame limit at launch",
            "Copy environment variable",
            "Review launch",
            "Launch once",
            "Light",
            "Dark",
            "Save settings",
            "Check for updates",
            "Install and restart",
            "Save copy",
            "Export…",
            "Large view",
            "Start capture",
            "Stop capture",
            "Start monitoring",
            "Stop monitoring",
            "Start replay",
            "Stop replay",
            "Replay selection",
            "Replay open run",
            "Ready",
            "Preparing",
            "Recording",
            "Monitoring",
            "Offline replay",
        ]) {
            let labels =
                translations(source).unwrap_or_else(|| panic!("Missing entry for {source}"));
            assert!(labels.iter().all(|s| !s.trim().is_empty()), "{source}");
            assert_eq!(Language::English.text(source), source);
        }
    }
}
