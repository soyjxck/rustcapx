//! German, French and Spanish texts of the Library and its dialogs.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Open records" => Some([
            "Geöffnete Aufnahmen",
            "Captures ouvertes",
            "Capturas abiertas",
        ]),
        "Earlier snapshot" => Some(["Ältere Version", "Version précédente", "Versión anterior"]),
        "Includes synthetic data" => Some([
            "Enthält synthetische Daten",
            "Contient des données synthétiques",
            "Incluye datos sintéticos",
        ]),
        "In memory" => Some(["Im Speicher", "En mémoire", "En memoria"]),
        "{} runs  ·  {} frames  ·  {}" => Some([
            "{} Läufe  ·  {} Frames  ·  {}",
            "{} essais  ·  {} images  ·  {}",
            "{} pruebas  ·  {} fotogramas  ·  {}",
        ]),
        "1 run  ·  {} frames  ·  {}" => Some([
            "1 Lauf  ·  {} Frames  ·  {}",
            "1 essai  ·  {} images  ·  {}",
            "1 prueba  ·  {} fotogramas  ·  {}",
        ]),
        "Compare pinned ({})" => Some([
            "Angeheftete vergleichen ({})",
            "Comparer les essais épinglés ({})",
            "Comparar pruebas fijadas ({})",
        ]),
        "Drop CSV or JSON files into any view. Editing always creates a separate copy." => Some([
            "CSV- oder JSON-Dateien auf eine Ansicht ziehen. Änderungen erzeugen immer eine Kopie.",
            "Déposez des fichiers CSV ou JSON dans une vue. Les modifications créent toujours une copie.",
            "Suelta archivos CSV o JSON en cualquier vista. Al editar se crea una copia.",
        ]),
        "Browse…" => Some(["Durchsuchen…", "Parcourir…", "Examinar…"]),
        "Save recordings to" => Some([
            "Speicherordner",
            "Dossier de destination",
            "Guardar capturas en",
        ]),
        "Change…" => Some(["Ändern…", "Modifier…", "Cambiar…"]),
        "Browse older CapFrameX JSON or CSV recordings without changing the save folder." => {
            Some([
                "Ältere JSON- oder CSV-Aufnahmen aus CapFrameX öffnen, ohne den Speicherordner zu ändern.",
                "Parcourir des captures CapFrameX JSON ou CSV sans changer le dossier de destination.",
                "Explora capturas JSON o CSV de CapFrameX sin cambiar la carpeta de destino.",
            ])
        }
        "Browsing this session" => Some([
            "Ordner dieser Sitzung",
            "Dossier de cette session",
            "Carpeta de esta sesión",
        ]),
        "Pin" => Some(["Anheften", "Épingler", "Fijar"]),
        "{} run {}" => Some(["{} · Lauf {}", "{} · essai {}", "{} · prueba {}"]),
        "View" => Some(["Ansehen", "Afficher", "Ver"]),
        "Toggle this run in Compare. The first pin is the baseline." => Some([
            "Lauf zum Vergleich hinzufügen oder entfernen. Der erste Lauf ist die Referenz.",
            "Ajouter ou retirer cet essai de la comparaison. Le premier est la référence.",
            "Añade o quita esta prueba de la comparación. La primera es la referencia.",
        ]),
        "Save" => Some(["Speichern", "Enregistrer", "Guardar"]),
        "Discard…" => Some(["Verwerfen…", "Abandonner…", "Descartar…"]),
        "Discard this unsaved workspace copy only" => Some([
            "Nur diese ungespeicherte Kopie verwerfen",
            "Abandonner seulement cette copie non enregistrée",
            "Descartar solo esta copia sin guardar",
        ]),
        "Remove from the workspace only" => Some([
            "Nur aus dem Arbeitsbereich entfernen",
            "Retirer de l’espace de travail uniquement",
            "Quitar solo del espacio de trabajo",
        ]),
        "Export record" => Some([
            "Aufnahme exportieren",
            "Exporter la capture",
            "Exportar captura",
        ]),
        "Edit a copy" => Some(["Kopie bearbeiten", "Modifier une copie", "Editar una copia"]),
        "Discard this unsaved record?" => Some([
            "Ungespeicherte Aufnahme verwerfen?",
            "Abandonner cette capture non enregistrée ?",
            "¿Descartar esta captura sin guardar?",
        ]),
        "Only this workspace copy will be lost. Files on disk and other records will stay unchanged." => {
            Some([
                "Nur diese Kopie geht verloren. Dateien und andere Aufnahmen bleiben unverändert.",
                "Seule cette copie sera perdue. Les fichiers sur disque et les autres captures resteront intacts.",
                "Solo se perderá esta copia. Los archivos del disco y las demás capturas seguirán intactos.",
            ])
        }
        "Keep record" => Some(["Behalten", "Conserver", "Conservar"]),
        "Discard record" => Some(["Verwerfen", "Abandonner", "Descartar"]),
        "Hardware labels" => Some([
            "Hardwarebezeichnungen",
            "Libellés du matériel",
            "Etiquetas de hardware",
        ]),
        "Use this CPU" => Some(["Diese CPU verwenden", "Utiliser ce CPU", "Usar esta CPU"]),
        "Use {}" => Some(["{} verwenden", "Utiliser {}", "Usar {}"]),
        "Title" => Some(["Titel", "Titre", "Título"]),
        "Comment" => Some(["Kommentar", "Commentaire", "Comentario"]),
        "Comments stay in the local record and are omitted from summary exports." => Some([
            "Kommentare bleiben in der lokalen Aufnahme und fehlen in exportierten Zusammenfassungen.",
            "Les commentaires restent dans la capture locale et sont exclus des résumés exportés.",
            "Los comentarios se quedan en la captura local y se omiten en los resúmenes exportados.",
        ]),
        "Create copy" => Some(["Kopie erstellen", "Créer une copie", "Crear copia"]),
        "Include names, hardware and date in summary reports" => Some([
            "Namen, Hardware und Datum in Berichte aufnehmen",
            "Inclure les noms, le matériel et la date dans les résumés",
            "Incluir nombres, hardware y fecha en los resúmenes",
        ]),
        "Run {} of {}" => Some(["Lauf {} von {}", "Essai {} sur {}", "Prueba {} de {}"]),
        "Standalone charts and measurements for sharing" => Some([
            "Eigenständige Diagramme und Messwerte zum Teilen",
            "Graphiques et mesures autonomes à partager",
            "Gráficos y mediciones para compartir",
        ]),
        "One spreadsheet row per run" => Some([
            "Eine Tabellenzeile pro Lauf",
            "Une ligne de tableau par essai",
            "Una fila por prueba",
        ]),
        "Structured metrics for other tools" => Some([
            "Strukturierte Messwerte für andere Programme",
            "Mesures structurées pour d’autres outils",
            "Métricas estructuradas para otras herramientas",
        ]),
        "Selected run only. Review raw identifiers before sharing." => Some([
            "Nur der gewählte Lauf. Kennungen vor dem Teilen prüfen.",
            "Essai sélectionné uniquement. Vérifiez les identifiants avant le partage.",
            "Solo la prueba seleccionada. Revisa los identificadores antes de compartir.",
        ]),
        "Selected run only. Includes all local sensor labels." => Some([
            "Nur der gewählte Lauf. Enthält alle lokalen Sensornamen.",
            "Essai sélectionné uniquement. Contient les noms des capteurs locaux.",
            "Solo la prueba seleccionada. Incluye todos los nombres de sensores locales.",
        ]),
        "Full RustCapX record with comments, hardware and identifiers." => Some([
            "Vollständige Aufnahme mit Kommentaren, Hardware und Kennungen.",
            "Capture RustCapX complète avec commentaires, matériel et identifiants.",
            "Captura completa con comentarios, hardware e identificadores.",
        ]),
        "Window PNG" => Some(["Fenster als PNG", "Fenêtre en PNG", "Ventana en PNG"]),
        "Includes all visible labels and paths in this window." => Some([
            "Enthält alle sichtbaren Bezeichnungen und Pfade dieses Fensters.",
            "Inclut tous les libellés et chemins visibles dans cette fenêtre.",
            "Incluye todas las etiquetas y rutas visibles en esta ventana.",
        ]),
        "The workspace changed. This export still uses the original selection." => Some([
            "Arbeitsbereich geändert. Der Export verwendet weiterhin die ursprüngliche Auswahl.",
            "L’espace de travail a changé. L’export conserve la sélection initiale.",
            "El espacio de trabajo cambió. Se exportará la selección original.",
        ]),
        "Output folder" => Some(["Zielordner", "Dossier de sortie", "Carpeta de salida"]),
        "Choose…" => Some(["Auswählen…", "Choisir…", "Elegir…"]),
        "Up one level" => Some(["Eine Ebene höher", "Dossier parent", "Subir un nivel"]),
        "Back to save folder" => Some([
            "Zum Speicherordner",
            "Revenir au dossier de destination",
            "Volver a la carpeta de destino",
        ]),
        "Choose Browse to start from a deeper folder." => Some([
            "Über „Durchsuchen“ einen tieferen Ordner wählen.",
            "Utilisez « Parcourir » pour partir d’un sous-dossier.",
            "Usa «Examinar» para empezar desde una subcarpeta.",
        ]),
        "Subfolders ({})" => Some(["Unterordner ({})", "Sous-dossiers ({})", "Subcarpetas ({})"]),
        "Subfolders" => Some(["Unterordner", "Sous-dossiers", "Subcarpetas"]),
        "Filter by filename" => Some([
            "Nach Dateiname filtern",
            "Filtrer par nom de fichier",
            "Filtrar por nombre de archivo",
        ]),
        "Newest" => Some(["Neueste", "Plus récents", "Más recientes"]),
        "Auto-refresh" => Some([
            "Automatisch aktualisieren",
            "Actualisation automatique",
            "Actualización automática",
        ]),
        "List filenames every five seconds while this page is open and idle. No records open automatically." => {
            Some([
                "Dateiliste auf dieser Seite alle fünf Sekunden bei Inaktivität aktualisieren. Dateien werden nicht automatisch geöffnet.",
                "Actualiser la liste toutes les cinq secondes si la page est ouverte et inactive. Aucun fichier ne s’ouvre automatiquement.",
                "Actualiza la lista cada cinco segundos mientras la página está abierta e inactiva. No se abre ningún archivo automáticamente.",
            ])
        }
        "Select {} for opening" => Some([
            "{} zum Öffnen auswählen",
            "Sélectionner {} pour l’ouvrir",
            "Seleccionar {} para abrir",
        ]),
        "Select for opening" => Some([
            "Zum Öffnen auswählen",
            "Sélectionner pour ouvrir",
            "Seleccionar para abrir",
        ]),
        "Open" => Some(["Öffnen", "Ouvrir", "Abrir"]),
        "Open {}" => Some(["{} öffnen", "Ouvrir {}", "Abrir {}"]),
        "Open selected ({})" => Some([
            "Auswahl öffnen ({})",
            "Ouvrir la sélection ({})",
            "Abrir selección ({})",
        ]),
        "Clear selection" => Some(["Auswahl aufheben", "Désélectionner", "Borrar selección"]),
        "Open in selection order, including checked files outside this filter." => Some([
            "In Auswahlreihenfolge öffnen, auch markierte Dateien außerhalb des Filters.",
            "Ouvrir dans l’ordre de sélection, y compris les fichiers cochés masqués par le filtre.",
            "Abrir en orden de selección, incluidos los archivos marcados que oculta el filtro.",
        ]),
        "No matches" => Some(["Keine Treffer", "Aucun résultat", "Sin resultados"]),
        "Try a shorter filename or clear the filter." => Some([
            "Kürzeren Dateinamen eingeben oder Filter löschen.",
            "Essayez un nom plus court ou effacez le filtre.",
            "Prueba un nombre más corto o borra el filtro.",
        ]),
        "Choose Refresh to list captures from this folder." => Some([
            "Mit „Aktualisieren“ die Aufnahmen dieses Ordners anzeigen.",
            "Choisissez « Actualiser » pour afficher les captures du dossier.",
            "Elige «Actualizar» para ver las capturas de esta carpeta.",
        ]),
        "Reading folder…" => Some([
            "Ordner wird gelesen…",
            "Lecture du dossier…",
            "Leyendo carpeta…",
        ]),
        "Looking for compatible recordings." => Some([
            "Suche nach kompatiblen Aufnahmen.",
            "Recherche de captures compatibles.",
            "Buscando capturas compatibles.",
        ]),
        "Folder not found" => Some([
            "Ordner nicht gefunden",
            "Dossier introuvable",
            "Carpeta no encontrada",
        ]),
        "Your first recording creates it. If it was there before, connect its drive or choose where it is now." => {
            Some([
                "Die erste Aufnahme erstellt den Ordner. Falls er schon existiert, Laufwerk verbinden oder neuen Ort wählen.",
                "La première capture crée le dossier. S’il existait déjà, reconnectez son lecteur ou choisissez son nouvel emplacement.",
                "La primera captura crea la carpeta. Si ya existía, conecta la unidad o elige la nueva ubicación.",
            ])
        }
        "Folder unavailable" => Some([
            "Ordner nicht verfügbar",
            "Dossier indisponible",
            "Carpeta no disponible",
        ]),
        "Check the folder path or choose another folder, then refresh." => Some([
            "Pfad prüfen oder anderen Ordner wählen und aktualisieren.",
            "Vérifiez le chemin ou choisissez un autre dossier puis actualisez.",
            "Comprueba la ruta o elige otra carpeta y actualiza.",
        ]),
        "No recordings in this folder" => Some([
            "Keine Aufnahmen in diesem Ordner",
            "Aucune capture dans ce dossier",
            "No hay capturas en esta carpeta",
        ]),
        "Choose a folder with CSV or JSON recordings." => Some([
            "Ordner mit CSV- oder JSON-Aufnahmen auswählen.",
            "Sélectionnez un dossier avec des captures CSV ou JSON.",
            "Elige una carpeta con capturas CSV o JSON.",
        ]),
        "Clear filter" => Some(["Filter löschen", "Effacer le filtre", "Borrar filtro"]),
        "{} of {} files" => Some([
            "{} von {} Dateien",
            "{} fichiers sur {}",
            "{} de {} archivos",
        ]),
        "Select up to {} to open together." => Some([
            "Bis zu {} Dateien zusammen öffnen.",
            "Sélectionnez jusqu’à {} fichiers à ouvrir ensemble.",
            "Selecciona hasta {} archivos para abrirlos juntos.",
        ]),
        "Edited copy ready. Save a copy to keep it." => Some([
            "Bearbeitete Kopie bereit. Mit „Kopie sichern“ behalten.",
            "Copie modifiée prête. Utilisez « Enreg. copie » pour la conserver.",
            "Copia editada lista. Usa «Guardar copia» para conservarla.",
        ]),
        "Summaries include all runs in this record. Save a selection or combine pinned runs first to export a subset." => {
            Some([
                "Zusammenfassungen enthalten alle Durchläufe der Aufnahme. Für einen Teilauszug zuerst eine Auswahl speichern oder angeheftete Durchläufe kombinieren.",
                "Les résumés incluent tous les essais de cet enregistrement. Pour en exporter une partie, enregistrez une sélection ou regroupez des essais épinglés.",
                "Los resúmenes incluyen todas las pasadas de esta grabación. Para exportar solo algunas, guarda una selección o combina las pasadas fijadas.",
            ])
        }
        "Showing the first {} folders by name. Use {} to choose another." => Some([
            "Die ersten {} Ordner nach Name. Mit „{}“ einen anderen auswählen.",
            "Les {} premiers dossiers par nom. Utilisez « {} » pour en choisir un autre.",
            "Se muestran las primeras {} carpetas por nombre. Usa «{}» para elegir otra.",
        ]),
        "Showing the newest {} files. Open the other {} files with {}" => Some([
            "Die neuesten {} Dateien. Die übrigen {} Dateien sind über „{}“ verfügbar.",
            "Les {} fichiers les plus récents. Accédez aux {} autres avec « {} »",
            "Se muestran los {} archivos más recientes. Accede a los otros {} con «{}»",
        ]),
        _ => None,
    }
}
