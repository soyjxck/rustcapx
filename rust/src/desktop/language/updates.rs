//! German, French and Spanish texts of updates.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    Some(match source {
        "RustCapX {} available" => [
            "RustCapX {} verfügbar",
            "RustCapX {} disponible",
            "RustCapX {} disponible",
        ],
        "RustCapX {} verified" => [
            "RustCapX {} geprüft",
            "RustCapX {} vérifié",
            "RustCapX {} verificado",
        ],
        "RustCapX {} is available. Open Settings → Updates." => [
            "RustCapX {} ist verfügbar. Öffne Optionen → Updates.",
            "RustCapX {} est disponible. Ouvrez Réglages → Mises à jour.",
            "RustCapX {} está disponible. Abre Ajustes → Actualizaciones.",
        ],
        "RustCapX {} verified. Open Settings → Updates." => [
            "RustCapX {} geprüft. Öffne Optionen → Updates.",
            "RustCapX {} vérifié. Ouvrez Réglages → Mises à jour.",
            "RustCapX {} verificado. Abre Ajustes → Actualizaciones.",
        ],
        "Update installed. Close RustCapX and reopen it manually." => [
            "Update installiert. Schließe RustCapX und öffne es von Hand neu.",
            "Mise à jour installée. Fermez RustCapX et rouvrez-le manuellement.",
            "Actualización instalada. Cierra RustCapX y vuelve a abrirlo manualmente.",
        ],
        "RustCapX runs as administrator and can only check for updates. Start it without administrator rights to install them." => {
            [
                "RustCapX läuft mit Administratorrechten und kann nur nach Updates suchen. Starte es zum Installieren ohne Administratorrechte.",
                "RustCapX s’exécute en tant qu’administrateur et peut seulement rechercher des mises à jour. Pour les installer, lancez-le sans droits administrateur.",
                "RustCapX se ejecuta como administrador y solo puede buscar actualizaciones. Para instalarlas, ábrelo sin privilegios de administrador.",
            ]
        }
        "Older backups: {} ({} MB). The newest backup stays." => [
            "Ältere Sicherungen: {} ({} MB). Die neueste Sicherung bleibt erhalten.",
            "Anciennes sauvegardes : {} ({} Mo). La plus récente est conservée.",
            "Copias de seguridad anteriores: {} ({} MB). Se conserva la más reciente.",
        ],
        "Delete older backups" => [
            "Ältere Sicherungen löschen",
            "Supprimer les anciennes sauvegardes",
            "Eliminar las copias anteriores",
        ],

        // Failures
        "The Windows temporary folder (TEMP) must be on a local drive, without links or junctions." => {
            [
                "Der temporäre Ordner von Windows (TEMP) muss auf einem lokalen Laufwerk liegen, ohne Verknüpfungen oder Verzeichnispunkte.",
                "Le dossier temporaire de Windows (TEMP) doit se trouver sur un disque local, sans lien ni point de jonction.",
                "La carpeta temporal de Windows (TEMP) debe estar en una unidad local, sin enlaces ni puntos de unión.",
            ]
        }
        "Update folders must be local, without links or junctions." => [
            "Update-Ordner müssen lokal sein, ohne Verknüpfungen oder Verzeichnispunkte.",
            "Les dossiers de mise à jour doivent être locaux, sans lien ni point de jonction.",
            "Las carpetas de actualización deben ser locales, sin enlaces ni puntos de unión.",
        ],
        "Could not download from GitHub. Check your connection and try again." => [
            "Der Download von GitHub ist fehlgeschlagen. Prüfe deine Verbindung und versuche es erneut.",
            "Échec du téléchargement depuis GitHub. Vérifiez votre connexion et réessayez.",
            "No se pudo descargar de GitHub. Comprueba tu conexión e inténtalo de nuevo.",
        ],
        "GitHub has limited requests. Try again later." => [
            "GitHub hat die Anfragen begrenzt. Versuche es später erneut.",
            "GitHub a limité les requêtes. Réessayez plus tard.",
            "GitHub ha limitado las solicitudes. Inténtalo más tarde.",
        ],
        "This release is no longer available. Check again." => [
            "Diese Version ist nicht mehr verfügbar. Suche erneut nach Updates.",
            "Cette version n’est plus disponible. Relancez la recherche.",
            "Esta versión ya no está disponible. Vuelve a buscar actualizaciones.",
        ],
        "RustCapX could not verify the project signature or package. Check for a new release." => [
            "RustCapX konnte die Projektsignatur oder das Paket nicht bestätigen. Suche nach einer neuen Version.",
            "RustCapX n’a pas pu vérifier la signature du projet ou le paquet. Recherchez une nouvelle version.",
            "RustCapX no pudo verificar la firma del proyecto o el paquete. Busca una versión nueva.",
        ],
        "Update canceled or timed out." => [
            "Das Update wurde abgebrochen oder hat zu lange gedauert.",
            "Mise à jour annulée ou délai dépassé.",
            "La actualización se canceló o tardó demasiado.",
        ],
        _ => return None,
    })
}
