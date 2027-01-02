//! German, French and Spanish texts of Share.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Shared folder" => Some([
            "Gemeinsamer Ordner",
            "Dossier partagé",
            "Carpeta compartida",
        ]),
        "Send one run" => Some(["Einen Lauf senden", "Envoyer un essai", "Enviar una prueba"]),
        "Summary" => Some(["Zusammenfassung", "Résumé", "Resumen"]),
        "Full archive" => Some([
            "Vollständiges Archiv",
            "Archive complète",
            "Archivo completo",
        ]),
        "Preview copy" => Some([
            "Kopie prüfen",
            "Aperçu de la copie",
            "Vista previa de la copia",
        ]),
        "Write shared copy" => Some([
            "Kopie schreiben",
            "Enregistrer la copie partagée",
            "Crear copia compartida",
        ]),
        "Rounded measurements and your optional public note. Game and hardware names are omitted. Summaries cannot be reopened as recordings." => {
            Some([
                "Gerundete Messwerte und optionale öffentliche Notiz ohne Spiel- und Hardwarenamen. Zusammenfassungen lassen sich nicht als Aufnahme öffnen.",
                "Mesures arrondies et note publique facultative, sans les noms du jeu et du matériel. Le résumé ne peut pas être rouvert comme capture.",
                "Mediciones redondeadas y nota pública opcional, sin nombres de juegos ni hardware. Los resúmenes no se pueden abrir como capturas.",
            ])
        }
        "Check a folder first and wait for recording or file operations to finish." => Some([
            "Zuerst einen Ordner prüfen und das Ende der Aufnahme oder Dateivorgänge abwarten.",
            "Vérifiez un dossier et attendez la fin des captures et des opérations sur les fichiers.",
            "Verifica una carpeta y espera a que termine la captura o la operación de archivos.",
        ]),
        "Online-only copy found. Contents have not been compared." => Some([
            "Nur online verfügbar. Inhalt nicht verglichen.",
            "Copie disponible en ligne uniquement. Contenu non comparé.",
            "Copia disponible solo en línea. No se ha comparado el contenido.",
        ]),
        "Identical copy already present" => Some([
            "Identische Kopie vorhanden",
            "Une copie identique existe déjà",
            "Ya existe una copia idéntica",
        ]),
        "I want to share the full run, including identifying data." => Some([
            "Den ganzen Lauf einschließlich identifizierender Daten teilen.",
            "Je souhaite partager tout l’essai, y compris les données d’identification.",
            "Quiero compartir toda la prueba, incluidos los datos de identificación.",
        ]),
        "Your sync app may send this file immediately and keep copies, including the file date." => {
            Some([
                "Die Synchronisierung kann die Datei sofort senden und Kopien mit Dateidatum speichern.",
                "La synchronisation peut envoyer le fichier immédiatement et conserver des copies avec sa date.",
                "Tu aplicación puede sincronizar el archivo de inmediato y conservar copias con su fecha.",
            ])
        }
        "Use OneDrive" => Some(["OneDrive verwenden", "Utiliser OneDrive", "Usar OneDrive"]),
        "Choose synced or local folder…" => Some([
            "Synchronisierten oder lokalen Ordner wählen…",
            "Choisir un dossier synchronisé ou local…",
            "Elegir carpeta sincronizada o local…",
        ]),
        "Forget folder" => Some(["Ordner vergessen", "Oublier le dossier", "Olvidar carpeta"]),
        "Personal cloud" => Some(["Private Cloud", "Cloud personnel", "Nube personal"]),
        "Manual · this session" => Some([
            "Manuell · diese Sitzung",
            "Manuel · cette session",
            "Manual · esta sesión",
        ]),
        "Paused during capture or replay" => Some([
            "Während Aufnahme oder Wiedergabe pausiert",
            "En pause pendant la capture ou la lecture",
            "En pausa durante la captura o reproducción",
        ]),
        "Set up another computer or work offline" => Some([
            "Weiteren PC einrichten oder offline arbeiten",
            "Configurer un autre ordinateur ou travailler hors ligne",
            "Configurar otro equipo o trabajar sin conexión",
        ]),
        "Refresh list" => Some([
            "Liste aktualisieren",
            "Actualiser la liste",
            "Actualizar lista",
        ]),
        "Check folder & list" => Some([
            "Ordner prüfen und auflisten",
            "Vérifier le dossier et lister",
            "Comprobar carpeta y listar",
        ]),
        "Check the account, path and permissions. Listing reads names, dates and sizes only." => {
            Some([
                "Konto, Pfad und Rechte prüfen. Nur Namen, Daten und Größen werden gelesen.",
                "Vérifiez le compte, le chemin et les droits. Seuls les noms, dates et tailles sont lus.",
                "Verifica la cuenta, la ruta y los permisos. Solo se leen nombres, fechas y tamaños.",
            ])
        }
        "Found locally" => Some(["Lokal gefunden", "Trouvé en local", "Encontrado localmente"]),
        "New folder" => Some(["Neuer Ordner", "Nouveau dossier", "Nueva carpeta"]),
        "Create empty folder" => Some([
            "Leeren Ordner erstellen",
            "Créer un dossier vide",
            "Crear carpeta vacía",
        ]),
        "Local copy confirmed. Refresh to see current files." => Some([
            "Lokale Kopie bestätigt. Für aktuelle Dateien die Liste aktualisieren.",
            "Copie locale confirmée. Actualisez la liste pour voir les fichiers à jour.",
            "Copia local confirmada. Actualiza la lista para ver los archivos actuales.",
        ]),
        "Unavailable" => Some(["Nicht verfügbar", "Indisponible", "No disponible"]),
        "Online only" => Some(["Nur online", "En ligne uniquement", "Solo en línea"]),
        "Wrong size" => Some(["Falsche Größe", "Taille incorrecte", "Tamaño incorrecto"]),
        "Open only" => Some(["Nur öffnen", "Ouvrir uniquement", "Solo abrir"]),
        "Read summary" => Some(["Zusammenfassung lesen", "Lire le résumé", "Leer resumen"]),
        "Save original" => Some([
            "Original speichern",
            "Enregistrer l’original",
            "Guardar original",
        ]),
        "Unknown date" => Some(["Unbekanntes Datum", "Date inconnue", "Fecha desconocida"]),
        "Find a record" => Some([
            "Aufnahme suchen",
            "Rechercher une capture",
            "Buscar una captura",
        ]),
        "Open only trusted copies. RustCapX checks the contents against the ID when you open a file. Anyone can generate an ID." => {
            Some([
                "Nur vertrauenswürdige Kopien öffnen. RustCapX vergleicht beim Öffnen den Inhalt mit der ID. Jeder kann eine ID erzeugen.",
                "Ouvrez uniquement des copies fiables. RustCapX compare le contenu à l’identifiant lors de l’ouverture. Tout le monde peut générer un identifiant.",
                "Abre solo copias de confianza. RustCapX comprueba el contenido con el ID al abrir un archivo. Cualquiera puede generar un ID.",
            ])
        }
        "Choose a folder above to list its copies and search them by record ID." => Some([
            "Oben einen Ordner wählen, um Kopien nach ID zu suchen.",
            "Choisissez un dossier ci-dessus pour lister les copies et les chercher par identifiant.",
            "Elige una carpeta arriba para ver las copias y buscarlas por ID.",
        ]),
        "Paste a record ID or its first 8+ characters" => Some([
            "ID oder mindestens die ersten 8 Zeichen einfügen",
            "Collez un identifiant ou ses 8 premiers caractères au minimum",
            "Pega un ID o al menos sus primeros 8 caracteres",
        ]),
        "Check the folder or refresh to load a local snapshot." => Some([
            "Ordner prüfen oder die lokale Liste aktualisieren.",
            "Vérifiez le dossier ou actualisez la liste locale.",
            "Comprueba la carpeta o actualiza la lista local.",
        ]),
        "No copies found. After your sync app finishes, refresh this list." => Some([
            "Keine Kopien gefunden. Liste nach dem Synchronisieren aktualisieren.",
            "Aucune copie trouvée. Actualisez la liste après la synchronisation.",
            "No se encontraron copias. Actualiza esta lista tras la sincronización.",
        ]),
        "Shared copies" => Some(["Geteilte Kopien", "Copies partagées", "Copias compartidas"]),
        "Verified summary" => Some([
            "Geprüfte Zusammenfassung",
            "Résumé vérifié",
            "Resumen verificado",
        ]),
        "No local OneDrive path was supplied by the client. Choose its synced folder manually or use a local folder." => {
            Some([
                "OneDrive hat keinen lokalen Pfad angegeben. Den synchronisierten Ordner von Hand auswählen oder einen lokalen Ordner verwenden.",
                "OneDrive n’a fourni aucun chemin local. Sélectionnez son dossier synchronisé manuellement ou utilisez un dossier local.",
                "OneDrive no ha indicado una ruta local. Elige manualmente su carpeta sincronizada o usa una carpeta local.",
            ])
        }
        "Enter 8 to 64 hexadecimal characters from the beginning of a record ID." => Some([
            "Die ersten 8 bis 64 Hexadezimalzeichen der Aufnahme-ID eingeben.",
            "Saisissez les 8 à 64 premiers caractères hexadécimaux de l’identifiant de capture.",
            "Introduce los primeros 8 a 64 caracteres hexadecimales del ID de la captura.",
        ]),
        "No match in this list. Check the folder and sync app, then refresh." => Some([
            "Kein Treffer. Ordner und Synchronisierung prüfen, dann die Liste aktualisieren.",
            "Aucun résultat. Vérifiez le dossier et l’application de synchronisation, puis actualisez la liste.",
            "No hay coincidencias. Comprueba la carpeta y la aplicación de sincronización y actualiza la lista.",
        ]),
        "Several copies match. Paste more of the ID or clear the filter to browse." => Some([
            "Mehrere Treffer. Mehr Zeichen der ID einfügen oder den Filter löschen, um alle Kopien zu sehen.",
            "Plusieurs résultats. Collez davantage de caractères de l’identifiant ou effacez le filtre pour voir toutes les copies.",
            "Hay varias coincidencias. Pega más caracteres del ID o borra el filtro para ver todas las copias.",
        ]),
        "Cleared this session’s path, preview, IDs and list. Existing files stay in place." => {
            Some([
                "Pfad, Vorschau, IDs und Liste dieser Sitzung gelöscht. Alle Dateien bleiben erhalten.",
                "Le chemin, l’aperçu, les identifiants et la liste de cette session ont été effacés. Les fichiers restent en place.",
                "Se han borrado la ruta, la vista previa, los ID y la lista de esta sesión. Los archivos se mantienen en su ubicación.",
            ])
        }
        "Choose your sync app’s local folder or an offline folder. Anyone with access can read copies. RustCapX never signs in, watches folders or confirms cloud delivery." => {
            Some([
                "Den lokalen Ordner der Synchronisierungs-App oder einen Offlineordner wählen. Wer Zugriff hat, kann die Kopien lesen. RustCapX meldet sich bei keinem Dienst an, überwacht keine Ordner und bestätigt keine Cloud-Übertragung.",
                "Choisissez le dossier local de votre application de synchronisation ou un dossier hors ligne. Toute personne qui y a accès peut lire les copies. RustCapX ne se connecte à aucun compte, ne surveille aucun dossier et ne confirme pas le transfert vers le cloud.",
                "Elige la carpeta local de tu aplicación de sincronización o una carpeta sin conexión. Cualquiera con acceso puede leer las copias. RustCapX no inicia sesión, no supervisa carpetas ni confirma la entrega en la nube.",
            ])
        }
        "Use OneDrive suggests the local path supplied by %OneDriveConsumer% or %OneDrive%. Verify the account and path before continuing." => {
            Some([
                "„OneDrive verwenden“ schlägt den lokalen Pfad aus %OneDriveConsumer% oder %OneDrive% vor. Vor dem Fortfahren Konto und Pfad prüfen.",
                "« Utiliser OneDrive » propose le chemin local fourni par %OneDriveConsumer% ou %OneDrive%. Vérifiez le compte et le chemin avant de continuer.",
                "«Usar OneDrive» sugiere la ruta local de %OneDriveConsumer% o %OneDrive%. Comprueba la cuenta y la ruta antes de continuar.",
            ])
        }
        "On the first computer, check the destination and preview one run. You can create RustCapX-Share empty or with the first copy. Your sync app controls permissions and transfer." => {
            Some([
                "Auf dem ersten PC das Ziel prüfen und die Vorschau eines Laufs ansehen. RustCapX-Share lässt sich leer oder mit der ersten Kopie erstellen. Die Synchronisierungs-App regelt Zugriffsrechte und Übertragung.",
                "Sur le premier ordinateur, vérifiez la destination et prévisualisez un essai. Vous pouvez créer le dossier RustCapX-Share vide ou lors de la première copie. Votre application de synchronisation gère les droits d’accès et le transfert.",
                "En el primer equipo, comprueba el destino y revisa la vista previa de una prueba. Puedes crear RustCapX-Share vacía o al guardar la primera copia. Tu aplicación de sincronización gestiona los permisos y la transferencia.",
            ])
        }
        "On another computer, choose the same synced parent or RustCapX-Share itself. Keep it available offline, refresh the list and paste the record ID. The ID grants no access." => {
            Some([
                "Auf dem anderen PC denselben synchronisierten übergeordneten Ordner oder RustCapX-Share direkt wählen. Den Ordner offline verfügbar halten, die Liste aktualisieren und die Aufnahme-ID einfügen. Die ID gewährt keinen Zugriff.",
                "Sur l’autre ordinateur, choisissez le même dossier parent synchronisé ou directement RustCapX-Share. Gardez-le disponible hors ligne, actualisez la liste et collez l’identifiant de capture. L’identifiant ne donne aucun droit d’accès.",
                "En el otro equipo, elige la misma carpeta superior sincronizada o directamente RustCapX-Share. Mantenla disponible sin conexión, actualiza la lista y pega el ID de la captura. El ID no concede acceso.",
            ])
        }
        "For a previous RustCap inbox, choose RustCap-Share itself. This keeps its original filenames and summary format." => {
            Some([
                "Für einen früheren RustCap-Posteingang direkt RustCap-Share wählen. Dateinamen und Format der Zusammenfassungen bleiben erhalten.",
                "Pour une ancienne boîte de réception RustCap, choisissez directement RustCap-Share. Les noms de fichiers et le format des résumés d’origine sont conservés.",
                "Para una bandeja de entrada anterior de RustCap, elige directamente RustCap-Share. Se conservan los nombres de archivo y el formato de los resúmenes originales.",
            ])
        }
        "For offline use, choose an unsynced local folder and copy RustCapX-Share yourself. Avoid virtual drives that fetch files on read. Only Windows reports supported online-only files." => {
            Some([
                "Für den Offlinebetrieb einen lokalen Ordner ohne Synchronisierung wählen und RustCapX-Share selbst kopieren. Virtuelle Laufwerke vermeiden, die Dateien beim Lesen herunterladen. Nur Windows erkennt unterstützte reine Onlinedateien.",
                "Hors ligne, choisissez un dossier local non synchronisé et copiez vous-même RustCapX-Share. Évitez les lecteurs virtuels qui téléchargent les fichiers à la lecture. Seul Windows signale les fichiers compatibles disponibles uniquement en ligne.",
                "Para trabajar sin conexión, elige una carpeta local sin sincronizar y copia RustCapX-Share manualmente. Evita las unidades virtuales que descargan archivos al leerlos. Solo Windows indica qué archivos compatibles están disponibles únicamente en línea.",
            ])
        }
        "Saved locally. Check your sync app for delivery." => Some([
            "Lokal gespeichert. Die Übertragung in der Synchronisierungs-App prüfen.",
            "Copie enregistrée localement. Vérifiez le transfert dans votre application de synchronisation.",
            "Copia guardada localmente. Comprueba la entrega en tu aplicación de sincronización.",
        ]),
        "An identical copy already exists locally." => Some([
            "Eine identische Kopie ist bereits lokal vorhanden.",
            "Une copie identique existe déjà en local.",
            "Ya existe una copia idéntica en este equipo.",
        ]),
        "Check the selected location and offline availability, then retry or choose another folder." => {
            Some([
                "Speicherort und Offlineverfügbarkeit prüfen. Dann erneut versuchen oder einen anderen Ordner wählen.",
                "Vérifiez l’emplacement et sa disponibilité hors ligne, puis réessayez ou choisissez un autre dossier.",
                "Comprueba la ubicación y su disponibilidad sin conexión. Vuelve a intentarlo o elige otra carpeta.",
            ])
        }
        "Create the empty folder now or wait until the first approved write." => Some([
            "Den leeren Ordner jetzt erstellen oder bis zur ersten bestätigten Kopie warten.",
            "Créez le dossier vide maintenant ou attendez la première copie autorisée.",
            "Crea la carpeta vacía ahora o espera a la primera copia autorizada.",
        ]),
        "Opened shared run {} in memory. Use Save original on Share to preserve unknown fields." => {
            Some([
                "Geteilter Lauf {} im Speicher geöffnet. Unter „Teilen“ mit „Original speichern“ auch unbekannte Felder erhalten.",
                "Essai partagé {} ouvert en mémoire. Dans « Partager », utilisez « Enregistrer l’original » pour conserver les champs inconnus.",
                "Se ha abierto la prueba compartida {} en memoria. Usa «Guardar original» en «Compartir» para conservar los campos desconocidos.",
            ])
        }
        "Skipped entries include unrelated names, links and conflict copies. RustCapX leaves them in place." => {
            Some([
                "Andere Dateinamen, Links und Konfliktkopien werden übersprungen. RustCapX lässt diese Einträge unverändert.",
                "Les noms sans rapport, les liens et les copies en conflit sont ignorés. RustCapX les laisse en place.",
                "Se omiten nombres ajenos, enlaces y copias en conflicto. RustCapX los deja en su sitio.",
            ])
        }
        "Save original keeps every byte in {}. Open only loads known fields into memory. Saving that version later can omit newer fields." => {
            Some([
                "„Original speichern“ legt eine unveränderte Kopie in {} ab. „Nur öffnen“ lädt nur bekannte Felder in den Speicher. Beim späteren Speichern können neuere Felder fehlen.",
                "« Enregistrer l’original » conserve le fichier intact dans {}. « Ouvrir uniquement » charge les champs connus en mémoire. Un enregistrement ultérieur peut omettre les champs plus récents.",
                "«Guardar original» conserva el archivo intacto en {}. «Solo abrir» carga en memoria los campos conocidos. Si guardas esa versión más adelante, se pueden perder campos más recientes.",
            ])
        }
        "The sync program keeps this online, and RustCapX downloads nothing. Tell it to keep the selected folder on this computer (in Explorer: Always keep on this device), then list the files again." => {
            Some([
                "Die Synchronisierungs-App speichert diese Datei nur online. RustCapX lädt sie nicht herunter. Im Explorer für den Ordner „Immer auf diesem Gerät behalten“ wählen und die Liste aktualisieren.",
                "Le fichier est disponible uniquement en ligne. RustCapX ne le télécharge pas. Dans l’Explorateur, choisissez « Toujours conserver sur cet appareil » pour le dossier, puis actualisez la liste.",
                "El archivo solo está disponible en línea. RustCapX no lo descarga. En el Explorador, selecciona «Mantener siempre en este dispositivo» para la carpeta y actualiza la lista.",
            ])
        }
        "RustCapX writes no file of this size, so it is not read." => Some([
            "RustCapX schreibt keine Dateien dieser Größe und liest diese Datei daher nicht.",
            "RustCapX ne crée pas de fichiers de cette taille et ignore donc ce fichier.",
            "RustCapX no crea archivos de este tamaño y por eso no lee este archivo.",
        ]),
        "Saved the exact shared archive at {}" => Some([
            "Geteiltes Archiv unverändert gespeichert unter {}",
            "Archive partagée enregistrée à l’identique dans {}",
            "Archivo compartido guardado sin cambios en {}",
        ]),
        "An identical archive was already saved at {}" => Some([
            "Ein identisches Archiv wurde bereits hier gespeichert · {}",
            "Une archive identique a déjà été enregistrée dans {}",
            "Ya se había guardado un archivo idéntico en {}",
        ]),
        "Public note · up to {} characters · avoid private details" => Some([
            "Öffentliche Notiz · bis zu {} Zeichen · keine privaten Angaben",
            "Note publique · {} caractères maximum · évitez les informations privées",
            "Nota pública · hasta {} caracteres · evita los datos privados",
        ]),
        "{} bytes" => Some(["{} Byte", "{} octets", "{} bytes"]),
        "Archive" => Some(["Archiv", "Archive", "Archivo"]),
        "Destination · {}" => Some(["Ziel · {}", "Destination · {}", "Destino · {}"]),
        "Last checked {}" => Some([
            "Zuletzt geprüft am {}",
            "Dernière vérification le {}",
            "Última comprobación el {}",
        ]),
        "Last saved {} · {} bytes" => Some([
            "Zuletzt gespeichert · {} · {} Byte",
            "Dernière copie · {} · {} octets",
            "Última copia · {} · {} bytes",
        ]),
        "Copy ID" => Some(["ID kopieren", "Copier l’identifiant", "Copiar ID"]),
        "Copied the full record ID." => Some([
            "Vollständige Aufnahme-ID kopiert.",
            "Identifiant complet de la capture copié.",
            "Se ha copiado el ID completo de la captura.",
        ]),
        "Copy full record ID {}" => Some([
            "Vollständige Aufnahme-ID {} kopieren",
            "Copier l’identifiant complet de la capture {}",
            "Copiar el ID completo de la captura {}",
        ]),
        "{} local   ·   {} online only   ·   {} wrong size   ·   {} skipped" => Some([
            "{} lokal   ·   {} nur online   ·   {} falsche Größe   ·   {} übersprungen",
            "{} en local   ·   {} en ligne uniquement   ·   {} de taille incorrecte   ·   {} ignorés",
            "{} locales   ·   {} solo en línea   ·   {} con tamaño incorrecto   ·   {} omitidas",
        ]),
        crate::sharing::PRIVACY => Some([
            "Die Datei enthält die gesamte Aufnahme mit Programm und Prozess-ID, Titel und Kommentar, Datum und Uhrzeit, Hardware, gegebenenfalls Computername sowie allen Frames und Sensordaten. Alle mit Zugriff auf den gemeinsamen Ordner können die Datei lesen und kopieren. RustCapX kann sie nicht zurückholen. Eine Zusammenfassung teilen, wenn nicht alle diese Informationen erhalten sollen.",
            "Ce fichier contient la capture complète, y compris le programme et son identifiant de processus, le titre et le commentaire, la date et l’heure, le matériel, le nom de l’ordinateur s’il est enregistré, toutes les images et toutes les données des capteurs. Toute personne ayant accès au dossier partagé peut le lire et le copier. RustCapX ne peut pas le récupérer. Si vous ne faites pas confiance à toutes ces personnes, partagez un résumé.",
            "Este archivo contiene toda la captura, incluidos el programa y su ID de proceso, el título y el comentario, la fecha y la hora, el hardware, el nombre del equipo si se registró, todos los fotogramas y todos los datos de los sensores. Cualquier persona con acceso a la carpeta compartida puede leerlo y copiarlo. RustCapX no puede retirarlo. Si no confías en todas esas personas, comparte un resumen.",
        ]),
        _ => None,
    }
}
