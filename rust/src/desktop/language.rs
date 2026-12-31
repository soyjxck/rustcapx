//! Static desktop labels. The English UI text is also the exact lookup key.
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

/// Each entry supplies German, French and Spanish together.
fn translations(source: &str) -> Option<[&'static str; 3]> {
    Some(match source {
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
        "Checking the local RustCap folder" => [
            "Lokaler RustCap-Ordner wird geprüft",
            "Vérification du dossier local RustCap",
            "Comprobando la carpeta local de RustCap",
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
        "Frame budget" => ["Zeit pro Frame", "Temps par image", "Tiempo por fotograma"],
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
        "Save settings to remember these keys. Enable Global hotkeys each time you open RustCap." => {
            [
                "Optionen speichern, um die Tasten zu behalten. Globale Tastenkürzel bei jedem Start von RustCap aktivieren.",
                "Enregistrez les réglages pour conserver ces touches. Activez les raccourcis globaux à chaque démarrage de RustCap.",
                "Guarda los ajustes para conservar estas teclas. Activa los atajos globales cada vez que abras RustCap.",
            ]
        }
        "Swap keys" => ["Tasten tauschen", "Permuter", "Intercambiar"],
        "Default keys" => [
            "Standardtasten",
            "Touches par défaut",
            "Teclas predeterminadas",
        ],
        "Local preferences" => ["Lokale Optionen", "Réglages locaux", "Ajustes locales"],
        "Saves RustCap preferences separately from CapFrameX." => [
            "Speichert die Optionen für RustCap getrennt von CapFrameX.",
            "Les réglages de RustCap sont enregistrés séparément de ceux de CapFrameX.",
            "Guarda los ajustes de RustCap por separado de los de CapFrameX.",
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
        "These switches reset when RustCap closes." => [
            "Diese Schalter werden beim Beenden zurückgesetzt.",
            "Ces options se réinitialisent à la fermeture de RustCap.",
            "Estas opciones se restablecen al cerrar RustCap.",
        ],
        "Global hotkeys" => [
            "Globale Tastenkürzel",
            "Raccourcis globaux",
            "Atajos globales",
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
        "RustCap verifies each update with the project's signing key before installing it." => [
            "RustCap prüft jedes Update vor der Installation mit dem Signaturschlüssel des Projekts.",
            "Avant l’installation, RustCap vérifie chaque mise à jour avec la clé de signature du projet.",
            "RustCap verifica cada actualización con la clave de firma del proyecto antes de instalarla.",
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
        "Installing RustCap" => [
            "RustCap wird installiert",
            "Installation de RustCap",
            "Instalando RustCap",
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
        "No newer RustCap update found." => [
            "Keine neuere Version von RustCap gefunden.",
            "Aucune version plus récente de RustCap trouvée.",
            "No se encontró una versión más reciente de RustCap.",
        ],
        "Update installed. Reopen RustCap to use it." => [
            "Update installiert. RustCap neu öffnen, um es zu verwenden.",
            "Mise à jour installée. Rouvrez RustCap pour l’utiliser.",
            "Actualización instalada. Vuelve a abrir RustCap para usarla.",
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
        "Choose a window outside RustCap." => [
            "Ein Fenster außerhalb von RustCap auswählen.",
            "Choisissez une fenêtre autre que RustCap.",
            "Elige una ventana ajena a RustCap.",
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
            "Seguir el juego sin bordes al cambiar de pantalla",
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
            for unknown in ["", "Open record...", "open record…", "RustCap"] {
                assert_eq!(language.text(unknown), unknown);
            }
        }
    }

    #[test]
    fn every_page_and_primary_action_has_a_complete_entry() {
        let pages = Page::ALL
            .into_iter()
            .flat_map(|page| [page.label(), page.title()]);
        for source in pages.chain([
            "Language",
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
