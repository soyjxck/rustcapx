//! German, French and Spanish texts of Capture, monitoring, replay, game profiles and game media.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Nothing recorded yet" => Some([
            "Noch nichts aufgenommen",
            "Aucun enregistrement",
            "Aún no hay grabaciones",
        ]),
        "Mode" => Some(["Modus", "Mode", "Modo"]),
        "Start series" => Some(["Serie starten", "Lancer la série", "Iniciar serie"]),
        "Start replay series" => Some([
            "Wiedergabeserie starten",
            "Lancer la série de lectures",
            "Iniciar serie de repeticiones",
        ]),
        "Final run" => Some(["Letzter Lauf", "Dernier essai", "Última prueba"]),
        "{} runs left · {} s pause" => Some([
            "Noch {} Läufe · {} s Pause",
            "Encore {} essais · {} s de pause",
            "Quedan {} pruebas · {} s de pausa",
        ]),
        "{} planned" => Some([
            "{} geplant",
            "Durée prévue de {}",
            "Duración prevista de {}",
        ]),
        "Enter whole seconds from {} to {}." => Some([
            "Gib eine ganze Zahl zwischen {} und {} Sekunden ein.",
            "Saisissez un nombre entier de secondes entre {} et {}.",
            "Introduce un número entero de segundos entre {} y {}.",
        ]),
        "Enter a RustBurner GPU index from 0 to 31." => Some([
            "Gib einen GPU-Index für RustBurner von 0 bis 31 ein.",
            "Saisissez un indice de GPU RustBurner entre 0 et 31.",
            "Introduce un índice de GPU de RustBurner entre 0 y 31.",
        ]),
        "No application windows found. You can enter a process ID." => Some([
            "Keine Anwendungsfenster gefunden. Du kannst eine Prozess-ID eingeben.",
            "Aucune fenêtre d’application trouvée. Vous pouvez saisir un ID de processus.",
            "No se encontraron ventanas de aplicaciones. Puedes introducir un ID de proceso.",
        ]),
        "No matching windows." => Some([
            "Keine passenden Fenster.",
            "Aucune fenêtre ne correspond au filtre.",
            "Ninguna ventana coincide con el filtro.",
        ]),
        "Auto · Stop disables auto-monitoring" => Some([
            "Auto · „Überwachung stoppen“ deaktiviert die automatische Überwachung",
            "Auto · « Arrêter le suivi » désactive le suivi automatique",
            "Auto · «Detener monitorización» desactiva la monitorización automática",
        ]),
        "Use the capture shortcut to record this PID for {} instead of stopping monitoring" => {
            Some([
                "Mit dem Aufnahme-Hotkey diese PID für {} aufzeichnen, statt die Überwachung zu stoppen",
                "Utiliser le raccourci de capture pour enregistrer ce PID pendant {} au lieu d’arrêter le suivi",
                "Usar el atajo de captura para grabar este PID durante {} en vez de detener la monitorización",
            ])
        }
        "The window fills its display. If the HUD is hidden, try borderless or windowed mode." => {
            Some([
                "Das Fenster füllt den Bildschirm aus. Falls das HUD nicht sichtbar ist, versuche es im randlosen Modus oder im Fenstermodus.",
                "La fenêtre occupe tout l’écran. Si le HUD est masqué, essayez le mode sans bordure ou le mode fenêtré.",
                "La ventana ocupa toda la pantalla. Si el HUD no se ve, prueba el modo sin bordes o en ventana.",
            ])
        }
        "Waiting for PresentMon. The first batch can take several seconds. Stopping now may leave no frames to save." => {
            Some([
                "Warte auf PresentMon. Die ersten Daten können einige Sekunden auf sich warten lassen. Wenn du jetzt stoppst, gibt es womöglich keine Frames zum Speichern.",
                "En attente de PresentMon. Les premières données peuvent mettre plusieurs secondes à arriver. Si vous arrêtez maintenant, il se peut qu’aucune image ne soit enregistrée.",
                "Esperando a PresentMon. Los primeros datos pueden tardar varios segundos en llegar. Si detienes la captura ahora, es posible que no haya fotogramas que guardar.",
            ])
        }
        "Filter the HUD and OBS readings for this session. A missing feed shows dashes. This never starts a sensor or changes the saved recording." => {
            Some([
                "Filtere die Messwerte für HUD und OBS in dieser Sitzung. Fehlen Daten, erscheinen Striche. Der Filter aktiviert keine Sensoren und ändert die gespeicherte Aufnahme nicht.",
                "Filtrez les mesures du HUD et d’OBS pour cette session. Des tirets indiquent les données manquantes. Le filtre n’active aucun capteur et ne modifie pas la capture enregistrée.",
                "Filtra las lecturas del HUD y de OBS para esta sesión. Los guiones indican que faltan datos. El filtro no activa sensores ni modifica la grabación guardada.",
            ])
        }

        // Messages in the game, whose first line is a title
        "Not recording" => Some([
            "Keine Aufnahme",
            "Aucune capture en cours",
            "No se está grabando",
        ]),
        "Recording cancelled" => Some([
            "Aufnahme abgebrochen",
            "Capture annulée",
            "Grabación cancelada",
        ]),
        "Recording not saved" => Some([
            "Aufnahme nicht gespeichert",
            "Capture non enregistrée",
            "Grabación no guardada",
        ]),
        "Monitoring stopped" => Some([
            "Überwachung beendet",
            "Suivi arrêté",
            "Monitorización detenida",
        ]),
        "Series stopped" => Some(["Serie gestoppt", "Série arrêtée", "Serie detenida"]),
        "No frames yet" => Some([
            "Noch keine Frames",
            "Aucune image pour l’instant",
            "Aún no hay fotogramas",
        ]),
        "Nothing was recorded." => Some([
            "Es wurde nichts aufgenommen.",
            "Rien n’a été capturé.",
            "No se ha grabado nada.",
        ]),
        "No further run starts." => Some([
            "Es startet kein weiterer Lauf.",
            "Aucun autre essai ne démarre.",
            "No se inicia ninguna prueba más.",
        ]),
        "No frames have arrived since the recording started. If the game was still loading, stop and record again." => {
            Some([
                "Seit dem Start der Aufnahme sind keine Frames angekommen. Falls das Spiel noch geladen hat, stoppe und nimm erneut auf.",
                "Aucune image n’est arrivée depuis le début de la capture. Si le jeu chargeait encore, arrêtez puis relancez la capture.",
                "No ha llegado ningún fotograma desde que empezó la grabación. Si el juego aún estaba cargando, detenla y vuelve a grabar.",
            ])
        }
        "Vulkan and OpenGL games need PresentMon." => Some([
            "Spiele mit Vulkan oder OpenGL brauchen PresentMon.",
            "Les jeux Vulkan ou OpenGL nécessitent PresentMon.",
            "Los juegos con Vulkan u OpenGL necesitan PresentMon.",
        ]),
        "Close the open dialog in RustCapX first." => Some([
            "Schließe zuerst den offenen Dialog in RustCapX.",
            "Fermez d’abord la boîte de dialogue ouverte dans RustCapX.",
            "Cierra primero el cuadro de diálogo abierto en RustCapX.",
        ]),
        "Recording cancelled while a dialog was open." => Some([
            "Aufnahme abgebrochen, weil ein Dialog offen war.",
            "Capture annulée, car une boîte de dialogue était ouverte.",
            "Grabación cancelada porque había un cuadro de diálogo abierto.",
        ]),
        "Still finishing the previous capture. Start again once it has been saved." => Some([
            "Die vorige Aufnahme wird noch abgeschlossen. Starte erneut, sobald sie gespeichert ist.",
            "La capture précédente se termine encore. Relancez une fois qu’elle est enregistrée.",
            "La captura anterior aún se está cerrando. Vuelve a iniciar cuando se haya guardado.",
        ]),
        "Wait for the two-second timer check to finish before starting a capture." => Some([
            "Warte, bis die zweisekündige Timer-Prüfung fertig ist, und starte dann die Aufnahme.",
            "Attendez la fin du test de minuterie de deux secondes avant de lancer une capture.",
            "Espera a que termine la comprobación de dos segundos del temporizador antes de iniciar una captura.",
        ]),
        "No native frames so far. Recording with the approved PresentMon console." => Some([
            "Bisher keine nativen Frames. Die Aufnahme nutzt die zugelassene PresentMon-Konsole.",
            "Aucune image native jusqu’ici. La capture utilise la console PresentMon autorisée.",
            "Sin fotogramas nativos hasta ahora. La grabación usa la consola de PresentMon autorizada.",
        ]),
        _ => None,
    }
}
