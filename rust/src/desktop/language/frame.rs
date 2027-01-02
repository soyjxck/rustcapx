//! German, French and Spanish texts of the sidebar, the toolbar, notices and shared controls.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Working…" => Some(["Wird ausgeführt…", "En cours…", "En curso…"]),
        "Copy" => Some(["Kopieren", "Copier", "Copiar"]),
        "Copied" => Some(["Kopiert", "Copié", "Copiado"]),
        "Enter a number from {} to {}." => Some([
            "Gib eine Zahl von {} bis {} ein.",
            "Saisissez un nombre de {} à {}.",
            "Introduce un número de {} a {}.",
        ]),
        "Enter a whole number from {} to {}." => Some([
            "Gib eine ganze Zahl von {} bis {} ein.",
            "Saisissez un nombre entier de {} à {}.",
            "Introduce un número entero de {} a {}.",
        ]),
        "Enter 1 to 1000 FPS, for example 120, 59.94 or 60000/1001." => Some([
            "Gib 1 bis 1000 FPS ein, zum Beispiel 120, 59,94 oder 60000/1001.",
            "Saisissez 1 à 1000 FPS, par exemple 120, 59,94 ou 60000/1001.",
            "Introduce de 1 a 1000 FPS, por ejemplo 120, 59,94 o 60000/1001.",
        ]),
        "Interface size" => Some([
            "Größe der Oberfläche",
            "Taille de l’interface",
            "Tamaño de la interfaz",
        ]),
        "Interface size: {} %" => Some([
            "Größe der Oberfläche: {} %",
            "Taille de l’interface : {} %",
            "Tamaño de la interfaz: {} %",
        ]),
        "Ctrl with +, - or 0 works on every page. A small window sets a limit." => Some([
            "Strg mit +, - oder 0 geht auf jeder Seite. Ein kleines Fenster setzt eine Grenze.",
            "Ctrl avec +, - ou 0 fonctionne sur chaque page. Une petite fenêtre limite la taille.",
            "Ctrl con +, - o 0 funciona en todas las páginas. Una ventana pequeña limita el tamaño.",
        ]),
        "Enlarge the window to make its contents any larger." => Some([
            "Vergrößere das Fenster, damit der Inhalt noch größer werden kann.",
            "Agrandissez la fenêtre pour agrandir davantage son contenu.",
            "Amplía la ventana para poder ampliar más su contenido.",
        ]),
        "Starts in {}s" => Some(["Start in {} s", "Début dans {} s", "Empieza en {} s"]),
        "Checking native events…" => Some([
            "Windows-Ereignisse werden geprüft…",
            "Vérification des événements Windows…",
            "Comprobando eventos de Windows…",
        ]),
        "Checking run {}/{}…" => Some([
            "Lauf {}/{} wird geprüft…",
            "Vérification de l’essai {}/{}…",
            "Comprobando prueba {}/{}…",
        ]),
        "Run {}/{} · {}s" => Some([
            "Lauf {}/{} · {} s",
            "Essai {}/{} · {} s",
            "Prueba {}/{} · {} s",
        ]),
        "Run {}/{} · Checking folder…" => Some([
            "Lauf {}/{} · Ordner wird geprüft…",
            "Essai {}/{} · Vérification du dossier…",
            "Prueba {}/{} · Comprobando carpeta…",
        ]),
        "Run {}/{} in {}s" => Some([
            "Lauf {}/{} in {} s",
            "Essai {}/{} dans {} s",
            "Prueba {}/{} en {} s",
        ]),
        "A session is in progress" => {
            Some(["Eine Sitzung läuft", "Session en cours", "Sesión en curso"])
        }
        "Stop to finish the session before closing. Monitoring sessions discard their frames." => {
            Some([
                "Beende die Sitzung vor dem Schließen. Bei der Überwachung werden keine Frames gespeichert.",
                "Arrêtez la session avant de fermer. Les sessions de suivi ne conservent pas les images.",
                "Detén la sesión antes de cerrar. Las sesiones de monitorización descartan los fotogramas.",
            ])
        }
        "Stop and finish" => Some([
            "Sitzung beenden",
            "Arrêter et terminer",
            "Detener y finalizar",
        ]),
        "Finishing file operations" => Some([
            "Dateivorgänge werden abgeschlossen",
            "Écritures en cours",
            "Finalizando operaciones con archivos",
        ]),
        "Keep this window open until pending files have been written." => Some([
            "Lass dieses Fenster offen, bis alle Dateien geschrieben sind.",
            "Laissez cette fenêtre ouverte jusqu’à la fin de l’écriture des fichiers.",
            "Mantén esta ventana abierta hasta que se terminen de guardar los archivos.",
        ]),
        "Closing now can lose recordings, edits and exports. A file being sent may still arrive." => {
            Some([
                "Beim Schließen können Aufnahmen, Änderungen und Exporte verloren gehen. Eine Datei, die gerade gesendet wird, kann noch ankommen.",
                "Fermer maintenant risque de perdre des captures, des modifications et des exports. Un fichier en cours d’envoi peut encore arriver.",
                "Si cierras ahora, podrías perder capturas, cambios y exportaciones. Un archivo en curso de envío podría llegar de todos modos.",
            ])
        }
        "I accept losing unsaved data" => Some([
            "Ich nehme den Verlust ungespeicherter Daten in Kauf",
            "J’accepte de perdre les données non enregistrées",
            "Acepto perder los datos sin guardar",
        ]),
        "Close without finishing" => Some([
            "Sofort schließen",
            "Fermer sans attendre",
            "Cerrar sin terminar",
        ]),
        "Ready to close" => Some([
            "Bereit zum Schließen",
            "Prêt à fermer",
            "Todo listo para cerrar",
        ]),
        "Close RustCapX" => Some(["RustCapX schließen", "Fermer RustCapX", "Cerrar RustCapX"]),
        "Keep unsaved changes?" => Some([
            "Änderungen speichern?",
            "Conserver les modifications ?",
            "¿Guardar los cambios?",
        ]),
        "Closing discards unsaved copies and pending edits. Your original records are unchanged." => {
            Some([
                "Beim Schließen werden ungespeicherte Kopien und ausstehende Änderungen verworfen. Die Originale bleiben unverändert.",
                "La fermeture supprime les copies non enregistrées et les modifications en attente. Les originaux restent intacts.",
                "Al cerrar se descartan las copias sin guardar y los cambios pendientes. Los originales no cambian.",
            ])
        }
        "An edit is still in progress. Wait to save its result." => Some([
            "Eine Bearbeitung läuft noch. Warte, um das Ergebnis zu speichern.",
            "Une modification est en cours. Attendez avant de sauvegarder le résultat.",
            "Hay un cambio en curso. Espera para guardar el resultado.",
        ]),
        "Save unsaved records" => Some([
            "Alle Aufnahmen sichern",
            "Enregistrer les captures en attente",
            "Guardar capturas pendientes",
        ]),
        "Discard changes and close" => Some([
            "Verwerfen und schließen",
            "Ignorer et fermer",
            "Descartar cambios y cerrar",
        ]),
        "Return to workspace" => Some([
            "Zurück zum Arbeitsbereich",
            "Retour à l’espace de travail",
            "Volver al espacio de trabajo",
        ]),
        "Local timer" => Some(["Lokaler Timer", "Minuteur local", "Temporizador local"]),
        "Measuring timer waits…" => Some([
            "Wartezeiten werden gemessen…",
            "Mesure des temps d’attente…",
            "Midiendo tiempos de espera…",
        ]),
        "Test local timer" => Some([
            "Lokalen Timer testen",
            "Tester le minuteur local",
            "Probar temporizador local",
        ]),
        "Stop capture or replay before testing." => Some([
            "Beende vor dem Test die Aufnahme oder Wiedergabe.",
            "Arrêtez la capture ou la lecture avant le test.",
            "Detén la captura o la repetición antes de la prueba.",
        ]),
        "Measure two seconds of CPU waits without a game or GPU workload." => Some([
            "Zwei Sekunden lang CPU-Wartezeiten messen, ohne Spiel oder GPU-Last.",
            "Mesurer les attentes du CPU pendant deux secondes, sans jeu ni charge GPU.",
            "Mide dos segundos de espera de la CPU sin juego ni carga de GPU.",
        ]),
        "Measured" => Some(["Gemessen", "Mesuré", "Medido"]),
        "Incomplete" => Some(["Unvollständig", "Incomplet", "Incompleto"]),
        "Replace reference" => Some([
            "Referenz ersetzen",
            "Remplacer la référence",
            "Reemplazar referencia",
        ]),
        "Keep as reference" => Some([
            "Als Referenz behalten",
            "Garder comme référence",
            "Guardar como referencia",
        ]),
        "Keep these timer statistics while testing another setting. Cleared on exit." => Some([
            "Behalte diese Messwerte beim Test einer anderen Einstellung. Beim Schließen werden sie gelöscht.",
            "Conservez ces mesures pour essayer un autre réglage. Elles seront effacées à la fermeture.",
            "Conserva estas mediciones mientras pruebas otro ajuste. Se borrarán al salir.",
        ]),
        "Copy timer readings" => Some([
            "Timer-Messwerte kopieren",
            "Copier les mesures",
            "Copiar mediciones",
        ]),
        "Copy all CPU timer samples as tab-separated text." => Some([
            "Alle CPU-Timer-Messwerte als tabulatorgetrennten Text kopieren.",
            "Copier les mesures du minuteur CPU sous forme de texte séparé par des tabulations.",
            "Copia las mediciones del temporizador de la CPU como texto separado por tabuladores.",
        ]),
        "CPU release times only. Scheduling delays can vary between tests." => Some([
            "Nur CPU-Freigabezeiten. Die Verzögerungen durch den Scheduler können zwischen Tests variieren.",
            "Uniquement les heures de libération par le CPU. Les délais d’ordonnancement varient selon les tests.",
            "Solo tiempos de entrega de la CPU. Los retrasos de planificación pueden variar entre pruebas.",
        ]),
        "Reference" => Some(["Referenz", "Référence", "Referencia"]),
        "This reference is kept until you clear it or exit RustCapX." => Some([
            "Diese Referenz bleibt erhalten, bis du sie löschst oder RustCapX schließt.",
            "Cette référence est conservée jusqu’à son effacement ou la fermeture de RustCapX.",
            "La referencia se conserva hasta que la borres o cierres RustCapX.",
        ]),
        "Check a recorded frame limit" => Some([
            "FPS-Limit einer Aufnahme prüfen",
            "Vérifier la limite sur une capture",
            "Comprobar el límite en una captura",
        ]),
        "Using a limiter in an application" => Some([
            "Limiter in einer Anwendung nutzen",
            "Utiliser un limiteur dans une application",
            "Usar un limitador en una aplicación",
        ]),
        "A host app can wait once before each Present via the SDK. Vulkan apps can opt in to the explicit layer. Use one limiter at a time. RustCapX never attaches one to another process." => {
            Some([
                "Eine Anwendung kann über das SDK vor jedem Present warten. Vulkan-Apps können die explizite Schicht aktivieren. Nutze immer nur einen Limiter. RustCapX bindet keinen Limiter in einen fremden Prozess ein.",
                "Une application peut attendre avant chaque Present via le SDK. Les applications Vulkan peuvent activer la couche explicite. Utilisez un seul limiteur à la fois. RustCapX n’en ajoute jamais à un autre processus.",
                "Una aplicación puede esperar antes de cada Present con el SDK. Las aplicaciones Vulkan pueden activar la capa explícita. Usa un solo limitador a la vez. RustCapX nunca lo añade a otro proceso.",
            ])
        }
        "To repeat this CPU timer test in a terminal" => Some([
            "CPU-Timertest im Terminal wiederholen",
            "Reproduire ce test dans un terminal",
            "Repetir la prueba del temporizador en un terminal",
        ]),
        "Copy command" => Some(["Befehl kopieren", "Copier la commande", "Copiar comando"]),
        "Frame intervals" => Some([
            "Frame-Intervalle",
            "Intervalles entre images",
            "Intervalos entre fotogramas",
        ]),
        "Work" => Some(["Arbeit", "Travail", "Trabajo"]),
        "Wait" => Some(["Warten", "Attente", "Espera"]),
        "Late frame" => Some([
            "Verspäteter Frame",
            "Image en retard",
            "Fotograma retrasado",
        ]),
        "Open comparison" => Some([
            "Vergleich öffnen",
            "Ouvrir la comparaison",
            "Abrir comparación",
        ]),
        "Open two new synthetic runs for analysis. Source data stays unchanged." => Some([
            "Zwei neue simulierte Läufe zur Analyse öffnen. Die Quelldaten bleiben unverändert.",
            "Ouvrir deux essais simulés pour les analyser. Les données sources restent intactes.",
            "Abre dos pruebas simuladas para analizarlas. Los datos originales no cambian.",
        ]),
        "Creates two synthetic runs. Assumes serial work and ideal waits. Display and input latency are unknown." => {
            Some([
                "Erstellt zwei simulierte Läufe mit serieller Arbeit und idealen Wartezeiten. Anzeige- und Eingabelatenz sind unbekannt.",
                "Crée deux essais simulés avec un travail séquentiel et des attentes idéales. Les latences d’affichage et de saisie sont inconnues.",
                "Crea dos pruebas simuladas con trabajo secuencial y esperas ideales. Se desconocen las latencias de pantalla y entrada.",
            ])
        }
        "Effective rate" => Some(["Effektive Bildrate", "Fréquence réelle", "Tasa efectiva"]),
        "Count divided by the total simulated time." => Some([
            "Anzahl der Frames geteilt durch die simulierte Gesamtdauer.",
            "Nombre d’images divisé par la durée totale simulée.",
            "Número de fotogramas dividido por el tiempo total simulado.",
        ]),
        "Mean wait" => Some(["Mittlere Wartezeit", "Attente moyenne", "Espera media"]),
        "Average time the limiter would spend waiting per frame." => Some([
            "Zeit, die der Limiter durchschnittlich pro Frame warten würde.",
            "Temps moyen que le limiteur attendrait pour chaque image.",
            "Tiempo medio que el limitador esperaría por fotograma.",
        ]),
        "P99 interval" => Some(["P99-Intervall", "Intervalle P99", "Intervalo P99"]),
        "Nearest-rank 99th percentile of the simulated release intervals." => Some([
            "99. Perzentil der simulierten Freigabeintervalle nach der Nearest-Rank-Methode.",
            "99ᵉ centile des intervalles de libération simulés selon la méthode du rang le plus proche.",
            "Percentil 99 de los intervalos de entrega simulados por el método del rango más cercano.",
        ]),
        "Worst miss" => Some(["Größte Verspätung", "Retard maximal", "Retraso máximo"]),
        "Largest delay beyond a scheduled deadline." => Some([
            "Größte Überschreitung eines geplanten Zeitpunkts.",
            "Plus grand retard par rapport à l’échéance prévue.",
            "Mayor retraso respecto al plazo previsto.",
        ]),
        "{} samples" => Some(["{} Messwerte", "{} échantillons", "{} muestras"]),
        "{} ms budget" => Some([
            "{} ms Zeitbudget",
            "Budget de {} ms",
            "Presupuesto de {} ms",
        ]),
        "{}   ·   {} FPS target   ·   {} FPS achieved   ·   P99 late {} ms   ·   {} waits" => {
            Some([
                "{}   ·   Ziel {} FPS   ·   {} FPS erreicht   ·   P99 verspätet um {} ms   ·   {} Wartezeiten",
                "{}   ·   Cible {} FPS   ·   {} FPS atteints   ·   Retard P99 de {} ms   ·   {} attentes",
                "{}   ·   Objetivo de {} FPS   ·   {} FPS alcanzados   ·   Retraso P99 de {} ms   ·   {} esperas",
            ])
        }
        "Shortest {} ms   ·   {} of {} intervals shorter than the {} ms target by more than {} µs" => {
            Some([
                "Kürzestes Intervall {} ms   ·   {} von {} Intervallen unterschreiten das Ziel von {} ms um mehr als {} µs",
                "Minimum {} ms   ·   {} intervalles sur {} sont plus courts que la cible de {} ms de plus de {} µs",
                "Mínimo de {} ms   ·   {} de {} intervalos están por debajo del objetivo de {} ms en más de {} µs",
            ])
        }
        "Pacer release rate" => Some([
            "Freigaberate des Pacers",
            "Fréquence de libération du régulateur",
            "Frecuencia de entrega del regulador",
        ]),
        "Present rate" => Some([
            "Present-Rate",
            "Fréquence des appels Present",
            "Frecuencia de llamadas a Present",
        ]),
        "Check this run" => Some([
            "Diesen Lauf prüfen",
            "Vérifier cet essai",
            "Comprobar esta prueba",
        ]),
        "Open a game recording in Analysis first. A simulation cannot verify a game limit." => {
            Some([
                "Öffne zuerst eine Spielaufnahme in der Analyse. Eine Simulation kann kein FPS-Limit im Spiel nachweisen.",
                "Ouvrez d’abord une capture de jeu dans Analyse. Une simulation ne permet pas de vérifier la limite d’un jeu.",
                "Abre primero una captura del juego en Análisis. Una simulación no permite comprobar el límite del juego.",
            ])
        }
        "Need a continuous second of usable intervals." => Some([
            "Mindestens eine Sekunde mit lückenlosen, gültigen Intervallen erforderlich.",
            "Il faut une seconde complète d’intervalles valides consécutifs.",
            "Se necesita un segundo continuo de intervalos válidos.",
        ]),
        "Short sample. Record a longer repeatable scene." => Some([
            "Kurze Messung. Nimm eine längere, wiederholbare Szene auf.",
            "Échantillon court. Enregistrez une scène plus longue et reproductible.",
            "Muestra corta. Graba una escena más larga que se pueda repetir.",
        ]),
        "Each block ends at the first complete interval reaching one second. Gaps reset the block. Short bursts may average out. A slower game can stay under target even without a limiter." => {
            Some([
                "Ein Block endet, sobald die vollständigen Intervalle eine Sekunde ergeben. Lücken starten einen neuen Block. Kurze Spitzen können im Mittel verschwinden. Ein langsameres Spiel kann auch ohne Limiter unter dem Ziel bleiben.",
                "Chaque bloc se termine dès que les intervalles complets atteignent une seconde. Les interruptions réinitialisent le bloc. La moyenne peut masquer les pics courts. Un jeu lent peut rester sous la cible même sans limiteur.",
                "Cada bloque termina cuando los intervalos completos alcanzan un segundo. Los huecos reinician el bloque. La media puede ocultar picos breves. Un juego lento puede quedar por debajo del objetivo incluso sin limitador.",
            ])
        }
        "For other games on NVIDIA, choose the game under Manage 3D settings → Program Settings → Max Frame Rate in NVIDIA Control Panel. Use one limiter at a time. RustCapX leaves driver settings unchanged." => {
            Some([
                "Für andere Spiele auf NVIDIA wähle das Spiel in der NVIDIA Systemsteuerung unter 3D-Einstellungen verwalten → Programmeinstellungen → Max. Bildfrequenz. Nutze nur einen Limiter. RustCapX ändert keine Treibereinstellungen.",
                "Pour les autres jeux sur NVIDIA, sélectionnez le jeu dans le panneau de configuration NVIDIA sous Gérer les paramètres 3D → Paramètres de programme → Fréquence d’images maximale. Utilisez un seul limiteur. RustCapX ne modifie pas les paramètres du pilote.",
                "Para otros juegos con NVIDIA, elige el juego en el panel de control de NVIDIA en Controlar la configuración 3D → Configuración de programa → Velocidad máxima de fotogramas. Usa un solo limitador. RustCapX no cambia los ajustes del controlador.",
            ])
        }
        "Full run  ·  {}" => Some([
            "Gesamter Lauf  ·  {}",
            "Essai complet  ·  {}",
            "Prueba completa  ·  {}",
        ]),
        "{} of {} above target +1%" => Some([
            "{} von {} über Ziel +1 %",
            "{} sur {} au-dessus de la cible +1 %",
            "{} de {} por encima del objetivo +1 %",
        ]),
        "{} within ±1%  ·  {} below  ·  Fastest block {} FPS" => Some([
            "{} innerhalb ±1 %  ·  {} darunter  ·  Schnellster Block {} FPS",
            "{} à ±1 %  ·  {} en dessous  ·  Bloc le plus rapide {} FPS",
            "{} dentro del ±1 %  ·  {} por debajo  ·  Bloque más rápido de {} FPS",
        ]),
        "{} of {} intervals covered by complete blocks  ·  {} intervals over 1% shorter than budget" => {
            Some([
                "{} von {} Intervallen in vollständigen Blöcken  ·  {} Intervalle mehr als 1 % unter dem Zeitbudget",
                "{} intervalles sur {} dans les blocs complets  ·  {} intervalles plus courts que le budget de plus de 1 %",
                "{} de {} intervalos en bloques completos  ·  {} intervalos más de un 1 % por debajo del presupuesto",
            ])
        }
        "Unreliable recording · {}" => Some([
            "Unzuverlässige Aufnahme · {}",
            "Capture non fiable · {}",
            "Captura poco fiable · {}",
        ]),
        "{} missing or invalid intervals  ·  {} recording warnings. Check the source before comparing." => {
            Some([
                "{} fehlende oder ungültige Intervalle  ·  {} Aufnahmewarnungen. Prüfe die Quelle vor dem Vergleich.",
                "{} intervalles manquants ou invalides  ·  {} avertissements de capture. Vérifiez la source avant de comparer.",
                "{} intervalos ausentes o no válidos  ·  {} avisos de captura. Comprueba el origen antes de comparar.",
            ])
        }
        "Choose a foreground limit in the game. Set {} above to the same value, record gameplay, then open {}." => {
            Some([
                "Stelle im Spiel ein FPS-Limit für den Vordergrund ein. Setze oben „{}“ auf denselben Wert, nimm das Spiel auf und öffne „{}“.",
                "Choisissez une limite au premier plan dans le jeu. Réglez « {} » ci-dessus sur la même valeur, enregistrez une partie puis ouvrez « {} ».",
                "Elige un límite en primer plano en el juego. Fija el mismo valor en «{}», graba una partida y abre «{}».",
            ])
        }
        "Game executable" => Some(["Spielprogramm", "Exécutable du jeu", "Ejecutable del juego"]),
        "Seconds" => Some(["Sekunden", "Secondes", "Segundos"]),
        _ => None,
    }
}
