//! German, French and Spanish texts of Analysis, Sync & latency, Consistency, Insights and Sensors.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Power from {}" => Some([
            "Leistung laut {}",
            "Puissance selon {}",
            "Potencia según {}",
        ]),
        "Valid / gap" => Some(["Gültig / Lücke", "Valides / manquants", "Válidos / huecos"]),
        "Select range" => Some(["Bereich wählen", "Choisir une plage", "Elegir intervalo"]),
        "From" => Some(["Von", "De", "De"]),
        "to" => Some(["bis", "à", "a"]),
        "Choose a start and a later end between {} and {} s." => Some([
            "Wähle einen Anfang und ein späteres Ende zwischen {} und {} s.",
            "Choisissez un début et une fin ultérieure entre {} et {} s.",
            "Elige un inicio y un final posterior entre {} y {} s.",
        ]),
        "Runs" => Some(["Läufe", "Essais", "Pruebas"]),
        "Earlier snapshot" => Some(["Früherer Stand", "Version antérieure", "Versión anterior"]),
        "Slower: {} of {} intervals, {} ms or longer" => Some([
            "Langsamer: {} von {} Intervallen, ab {} ms",
            "Plus lents : {} intervalles sur {}, {} ms ou plus",
            "Más lentos: {} de {} intervalos, {} ms o más",
        ]),
        "Timing" => Some(["Zeitquelle", "Chronométrage", "Tiempos"]),
        "Intervals between Present calls, including generated events when recorded." => Some([
            "Abstände zwischen Present-Aufrufen einschließlich erfasster generierter Frames.",
            "Intervalles entre les appels Present, y compris les images générées si elles ont été enregistrées.",
            "Intervalos entre llamadas a Present, incluidos los fotogramas generados si se registraron.",
        ]),
        "Measured display changes only. Availability depends on the capture source." => Some([
            "Nur gemessene Bildwechsel, abhängig von der Aufnahmequelle.",
            "Uniquement les changements affichés et mesurés, selon la source de capture.",
            "Solo cambios medidos en pantalla. Su disponibilidad depende del origen de la captura.",
        ]),
        "Application timestamps where labels distinguish them. Otherwise uses present intervals." => {
            Some([
                "Zeitstempel der Anwendung, sofern gekennzeichnet. Sonst gelten die Present-Intervalle.",
                "Horodatage de l’application si les étiquettes le permettent. Sinon, intervalles Present.",
                "Marcas de tiempo de la aplicación cuando se distinguen por etiquetas. En caso contrario, intervalos de Present.",
            ])
        }
        "{}  ·  {} ms target  ·  1 µs allowance" => Some([
            "{}  ·  Ziel {} ms  ·  1 µs Toleranz",
            "{}  ·  cible {} ms  ·  tolérance de 1 µs",
            "{}  ·  objetivo de {} ms  ·  margen de 1 µs",
        ]),
        "Keep selection" => Some([
            "Auswahl behalten",
            "Garder la sélection",
            "Conservar selección",
        ]),
        "Exclude selection" => Some([
            "Auswahl ausschließen",
            "Exclure la sélection",
            "Excluir selección",
        ]),
        "Open a copy without the selected interval. The original stays unchanged." => Some([
            "Eine Kopie ohne den gewählten Bereich öffnen. Das Original bleibt unverändert.",
            "Ouvrir une copie sans la plage sélectionnée. L’original reste intact.",
            "Abrir una copia sin el intervalo seleccionado. El original se conserva.",
        ]),
        "Open a copy of just the selected interval. The original stays unchanged." => Some([
            "Nur den gewählten Bereich als Kopie öffnen. Das Original bleibt unverändert.",
            "Ouvrir une copie limitée à la plage sélectionnée. L’original reste intact.",
            "Abrir una copia de solo el intervalo seleccionado. El original se conserva.",
        ]),
        "This run cannot separate application and generated frames. Showing present intervals." => {
            Some([
                "Dieser Lauf unterscheidet nicht zwischen berechneten und generierten Frames. Angezeigt werden Present-Intervalle.",
                "Impossible de distinguer les images générées dans cet essai. Les intervalles Present sont affichés.",
                "No se distinguen los fotogramas de la aplicación de los generados en esta prueba. Se muestran los intervalos de Present.",
            ])
        }
        "Present timing can overstate visible stutter." => Some([
            "Die Present-Zeiten können sichtbare Ruckler überzeichnen.",
            "Les temps Present peuvent exagérer les saccades visibles.",
            "Los tiempos de Present pueden exagerar los tirones visibles.",
        ]),
        "Use display timing" => Some([
            "Bildwechsel nutzen",
            "Utiliser l’affichage",
            "Usar tiempos de pantalla",
        ]),
        "No display intervals were measured here." => Some([
            "Hier wurden keine Bildwechsel gemessen.",
            "Aucun intervalle d’affichage mesuré ici.",
            "No se midieron intervalos de pantalla aquí.",
        ]),
        "No usable intervals for this selection" => Some([
            "Keine verwertbaren Intervalle in der Auswahl",
            "Aucun intervalle exploitable dans la sélection",
            "Sin intervalos válidos en esta selección",
        ]),
        "Check the time range and timing source." => Some([
            "Prüfe Zeitbereich und Zeitquelle.",
            "Vérifiez la plage de temps et la source de mesure.",
            "Comprueba el intervalo y el origen de los tiempos.",
        ]),
        "Show all presents" => Some([
            "Alle Present-Aufrufe anzeigen",
            "Afficher tous les appels Present",
            "Mostrar todas las llamadas a Present",
        ]),
        "Average FPS" => Some(["FPS im Mittel", "FPS moyens", "FPS medios"]),
        "Valid intervals divided by their total duration in seconds." => Some([
            "Gültige Intervalle geteilt durch ihre Gesamtdauer in Sekunden.",
            "Nombre d’intervalles valides divisé par leur durée totale en secondes.",
            "Número de intervalos válidos dividido por su duración total en segundos.",
        ]),
        "P1 FPS" => Some(["P1 FPS", "FPS P1", "FPS P1"]),
        "First percentile of frame rates. The 1% low average instead uses the slowest 1% of intervals." => {
            Some([
                "Erstes Perzentil der Bildrate. Der 1%-Low-Mittelwert nutzt die langsamsten 1 % der Intervalle.",
                "Premier centile des fréquences. La moyenne basse à 1 % porte sur les 1 % d’intervalles les plus lents.",
                "Primer percentil de los FPS. La media del 1 % inferior usa el 1 % de los intervalos más lentos.",
            ])
        }
        "P99 frame time" => Some([
            "Framezeit P99",
            "Temps d’image P99",
            "Tiempo de fotograma P99",
        ]),
        "99th percentile of interval lengths. Longer intervals mean slower frames." => Some([
            "99. Perzentil der Intervalldauer. Längere Intervalle bedeuten langsamere Frames.",
            "99ᵉ centile de la durée des intervalles. Les images lentes prennent plus de temps.",
            "Percentil 99 de la duración de los intervalos. Los intervalos más largos indican fotogramas más lentos.",
        ]),
        "Frame times" => Some(["Framezeiten", "Temps par image", "Tiempos de fotograma"]),
        "Drag to select  ·  Double-click to reset" => Some([
            "Ziehen zum Auswählen  ·  Doppelklick zum Zurücksetzen",
            "Glisser pour sélectionner  ·  Double-clic pour réinitialiser",
            "Arrastra para seleccionar  ·  Doble clic para restablecer",
        ]),
        "Budget  {} ms" => Some(["Budget  {} ms", "Budget  {} ms", "Presupuesto  {} ms"]),
        "Show the interval at the target FPS as a horizontal line. This does not limit the game." => {
            Some([
                "Das Intervall der Ziel-FPS als waagerechte Linie zeigen. Das Spiel wird nicht begrenzt.",
                "Afficher l’intervalle des FPS cibles par une ligne horizontale, sans limiter le jeu.",
                "Mostrar el intervalo de los FPS objetivo con una línea horizontal, sin limitar el juego.",
            ])
        }
        "Fit Y" => Some(["Y anpassen", "Ajuster Y", "Ajustar Y"]),
        "Fit the vertical scale to the selected frame times." => Some([
            "Die vertikale Skala an die ausgewählten Framezeiten anpassen.",
            "Adapter l’échelle verticale aux temps d’image sélectionnés.",
            "Ajustar la escala vertical a los tiempos de fotograma seleccionados.",
        ]),
        "{} valid intervals   ·   Mean {} ms   ·   Max {} ms" => Some([
            "{} gültige Intervalle   ·   Mittel {} ms   ·   Max. {} ms",
            "{} intervalles valides   ·   Moyenne {} ms   ·   Max. {} ms",
            "{} intervalos válidos   ·   Media {} ms   ·   Máx. {} ms",
        ]),
        "{} unavailable" => Some([
            "{} nicht verfügbar",
            "{} indisponibles",
            "{} no disponibles",
        ]),
        "Distribution" => Some(["Verteilung", "Répartition", "Distribución"]),
        "Pacing details" => Some([
            "Details zur Bildfolge",
            "Détails de cadence",
            "Detalles del ritmo",
        ]),
        "1% low average" => Some([
            "1%-Low-Mittelwert",
            "Moyenne basse à 1 %",
            "Media del 1 % inferior",
        ]),
        "0.1% low average" => Some([
            "0,1%-Low-Mittelwert",
            "Moyenne basse à 0,1 %",
            "Media del 0,1 % inferior",
        ]),
        "P99.9 frame time" => Some([
            "Framezeit P99,9",
            "Temps d’image P99,9",
            "Tiempo de fotograma P99,9",
        ]),
        "Standard deviation" => Some(["Standardabweichung", "Écart type", "Desviación estándar"]),
        "Stutter count" => Some(["Ruckler", "Nombre de saccades", "Número de tirones"]),
        "Frame budget" => Some([
            "Zeitbudget pro Frame",
            "Budget par image",
            "Presupuesto por fotograma",
        ]),
        "Frames over budget" => Some([
            "Frames über Budget",
            "Images hors budget",
            "Fotogramas fuera de presupuesto",
        ]),
        "Time over budget" => Some([
            "Zeit über Budget",
            "Temps hors budget",
            "Tiempo fuera de presupuesto",
        ]),
        "Frames over by >10%" => Some([
            "Frames >10 % über Budget",
            "Dépassement de plus de 10 %",
            "Fotogramas con exceso >10 %",
        ]),
        "Mean absolute error" => Some([
            "Mittlerer absoluter Fehler",
            "Erreur absolue moyenne",
            "Error absoluto medio",
        ]),
        "Mean frame-to-frame change" => Some([
            "Mittlere Änderung pro Frame",
            "Variation moyenne entre images",
            "Cambio medio entre fotogramas",
        ]),
        "GPU efficiency" => Some(["GPU-Effizienz", "Efficacité GPU", "Eficiencia de GPU"]),
        "Capture details" => Some([
            "Aufnahmedetails",
            "Détails de capture",
            "Detalles de captura",
        ]),
        "Mean elapsed time from the start of CPU work to Present." => Some([
            "Mittlere Zeit vom Beginn der CPU-Arbeit bis zum Present-Aufruf.",
            "Durée moyenne entre le début du travail CPU et l’appel Present.",
            "Tiempo medio desde el inicio del trabajo de CPU hasta Present.",
        ]),
        "Mean time the GPU spent working on each frame." => Some([
            "Mittlere Arbeitszeit der GPU je Frame.",
            "Durée moyenne du travail GPU par image.",
            "Tiempo medio de trabajo de la GPU por fotograma.",
        ]),
        "Average FPS per 10 watts of measured graphics power." => Some([
            "Mittlere FPS je 10 Watt gemessener Grafikleistung.",
            "FPS moyens par tranche de 10 watts de puissance graphique mesurée.",
            "FPS medios por cada 10 vatios de potencia gráfica medida.",
        ]),
        "Mean absolute difference between adjacent intervals. Gaps break the sequence." => Some([
            "Mittlere absolute Differenz benachbarter Intervalle. Lücken trennen die Folge.",
            "Différence absolue moyenne entre intervalles voisins. Les lacunes interrompent la série.",
            "Diferencia absoluta media entre intervalos contiguos. Los huecos interrumpen la serie.",
        ]),
        "Mean distance from the target interval. Early and late frames both count." => Some([
            "Mittlerer Abstand zum Zielintervall. Frühe und späte Frames zählen.",
            "Écart moyen par rapport à l’intervalle cible. Les images en avance et en retard comptent.",
            "Distancia media al intervalo objetivo. Cuentan los fotogramas adelantados y retrasados.",
        ]),
        "Share of intervals more than 1 µs above the target." => Some([
            "Anteil der Intervalle mehr als 1 µs über dem Ziel.",
            "Part des intervalles dépassant la cible de plus de 1 µs.",
            "Proporción de intervalos que superan el objetivo en más de 1 µs.",
        ]),
        "Share of total time spent in over-budget intervals." => Some([
            "Zeitanteil der Intervalle über dem Budget.",
            "Part du temps total passée dans les intervalles hors budget.",
            "Proporción del tiempo total en intervalos fuera de presupuesto.",
        ]),
        "Share of intervals more than 10% above the target." => Some([
            "Anteil der Intervalle mehr als 10 % über dem Ziel.",
            "Part des intervalles dépassant la cible de plus de 10 %.",
            "Proporción de intervalos que superan el objetivo en más del 10 %.",
        ]),
        "Import a power log below or enable hardware sampling before your next capture." => Some([
            "Importiere unten ein Leistungsprotokoll oder aktiviere die Hardwaremessung vor der nächsten Aufnahme.",
            "Importez un journal de puissance ci-dessous ou activez les capteurs avant la prochaine capture.",
            "Importa un registro de potencia abajo o activa los sensores antes de la próxima captura.",
        ]),
        "No sensor samples in this run" => Some([
            "Keine Sensorwerte in diesem Lauf",
            "Aucun relevé de capteur dans cet essai",
            "No hay muestras de sensores en esta prueba",
        ]),
        "Raw" => Some(["Rohdaten", "Brut", "Sin filtrar"]),
        "Change sensor  ▾" => Some([
            "Sensor wechseln  ▾",
            "Changer de capteur  ▾",
            "Cambiar sensor  ▾",
        ]),
        "Moving average · Gaps stay unfilled · Drag to select" => Some([
            "Gleitender Mittelwert · Lücken bleiben erhalten · Ziehen zum Auswählen",
            "Moyenne mobile · Lacunes conservées · Glisser pour sélectionner",
            "Media móvil · Se conservan los huecos · Arrastra para seleccionar",
        ]),
        "No available readings." => Some([
            "Keine Messwerte verfügbar.",
            "Aucun relevé disponible.",
            "Sin lecturas disponibles.",
        ]),
        "Readings" => Some(["Messwerte", "Relevés", "Lecturas"]),
        "Selected interval" => Some([
            "Gewählter Bereich",
            "Plage sélectionnée",
            "Intervalo seleccionado",
        ]),
        "1 sensor" => Some(["1 Sensor", "1 capteur", "1 sensor"]),
        "{} sensors" => Some(["{} Sensoren", "{} capteurs", "{} sensores"]),
        "Copy table" => Some(["Tabelle kopieren", "Copier le tableau", "Copiar tabla"]),
        "Copy samples" => Some([
            "Messwerte kopieren",
            "Copier les échantillons",
            "Copiar muestras",
        ]),
        "Copied sensor data as a tab-separated table." => Some([
            "Sensordaten als tabulatorgetrennte Tabelle kopiert.",
            "Relevés copiés dans un tableau séparé par des tabulations.",
            "Datos de sensores copiados como tabla separada por tabuladores.",
        ]),
        "Coverage {}%  ·  Longest gap {} s" => Some([
            "Abdeckung {}%  ·  Längste Lücke {} s",
            "Couverture {}%  ·  Plus longue lacune {} s",
            "Cobertura {}%  ·  Hueco máximo {} s",
        ]),
        "  ·  Energy {} J" => Some([
            "  ·  Energie {} J",
            "  ·  Énergie {} J",
            "  ·  Energía {} J",
        ]),
        "  ·  GPU load ≥97% in {}% of valid readings" => Some([
            "  ·  GPU-Last ≥97% bei {}% der gültigen Messwerte",
            "  ·  Charge GPU ≥97% pour {}% des relevés valides",
            "  ·  Carga de GPU ≥97% en el {}% de las lecturas válidas",
        ]),
        "Offset (s)" => Some(["Versatz (s)", "Décalage (s)", "Desfase (s)"]),
        "Choose CSV…" => Some(["CSV wählen…", "Choisir un CSV…", "Elegir CSV…"]),
        "Align a CSV sensor log with this run. A positive offset shifts the log later. A copy opens for review." => {
            Some([
                "Ein CSV-Sensorprotokoll mit diesem Lauf abgleichen. Ein positiver Versatz verschiebt es nach hinten. Eine Kopie wird zur Prüfung geöffnet.",
                "Alignez un journal CSV sur cet essai. Un décalage positif retarde le journal. Une copie s’ouvre pour vérification.",
                "Alinea un registro CSV con esta prueba. Un desfase positivo retrasa el registro. Se abre una copia para revisar.",
            ])
        }
        "Attach a power log" => Some([
            "Leistungsprotokoll anhängen",
            "Joindre un journal de puissance",
            "Adjuntar un registro de potencia",
        ]),
        "No data" => Some(["Keine Daten", "Sans données", "Sin datos"]),
        "Unit" => Some(["Einheit", "Unité", "Unidad"]),
        "Mean" => Some(["Mittel", "Moyenne", "Media"]),
        "{} ms mean  ·  Mean frame-to-frame change {} ms" => Some([
            "Mittel {} ms  ·  Mittlere Änderung pro Frame {} ms",
            "Moyenne {} ms  ·  Variation moyenne entre images {} ms",
            "Media {} ms  ·  Cambio medio entre fotogramas {} ms",
        ]),
        "{} ms mean  ·  {} ms change" => Some([
            "Mittel {} ms  ·  Änderung {} ms",
            "Moyenne {} ms  ·  Variation {} ms",
            "Media {} ms  ·  Cambio {} ms",
        ]),
        "{} ms mean  ·  No adjacent pair" => Some([
            "Mittel {} ms  ·  Kein benachbartes Paar",
            "Moyenne {} ms  ·  Aucune paire adjacente",
            "Media {} ms  ·  Sin pares contiguos",
        ]),
        "No usable intervals" => Some([
            "Keine verwertbaren Intervalle",
            "Aucun intervalle exploitable",
            "Sin intervalos válidos",
        ]),
        "No instrumented samples" => Some([
            "Keine Messwerte erfasst",
            "Aucun relevé instrumenté",
            "Sin muestras instrumentadas",
        ]),
        "Insufficient coverage (below 40%)" => Some([
            "Zu geringe Abdeckung (unter 40 %)",
            "Couverture insuffisante (moins de 40 %)",
            "Cobertura insuficiente (menos del 40 %)",
        ]),
        "{} ms mean  ·  Sampled rows only" => Some([
            "Mittel {} ms  ·  Nur gemessene Zeilen",
            "Moyenne {} ms  ·  Lignes mesurées uniquement",
            "Media {} ms  ·  Solo filas medidas",
        ]),
        "Mean unavailable" => Some([
            "Mittelwert nicht verfügbar",
            "Moyenne indisponible",
            "Media no disponible",
        ]),
        "{} unclassified  ·  None labelled as generated" => Some([
            "{} ohne Zuordnung  ·  Keine als generiert markiert",
            "{} sans catégorie  ·  Aucune image marquée comme générée",
            "{} sin clasificar  ·  Ninguno marcado como generado",
        ]),
        "None labelled as generated" => Some([
            "Keine als generiert markiert",
            "Aucune image marquée comme générée",
            "Ninguno marcado como generado",
        ]),
        "{} generated ({} of rows)" => Some([
            "{} generiert ({} der Zeilen)",
            "{} générées ({} des lignes)",
            "{} generados ({} de las filas)",
        ]),
        "{}  ·  {} application  ·  {} repeated  ·  {} unclassified" => Some([
            "{}  ·  {} Anwendung  ·  {} wiederholt  ·  {} ohne Zuordnung",
            "{}  ·  {} de l’application  ·  {} répétées  ·  {} sans catégorie",
            "{}  ·  {} de la aplicación  ·  {} repetidos  ·  {} sin clasificar",
        ]),
        "Drop status unavailable" => Some([
            "Verwerfungsstatus unbekannt",
            "État de rejet indisponible",
            "Estado de descarte no disponible",
        ]),
        "{} of {} marked dropped" => Some([
            "{} von {} als verworfen markiert",
            "{} sur {} marquées comme rejetées",
            "{} de {} marcados como descartados",
        ]),
        "{} of {} marked dropped  ·  {} without status" => Some([
            "{} von {} als verworfen markiert  ·  {} ohne Status",
            "{} sur {} marquées comme rejetées  ·  {} sans état",
            "{} de {} marcados como descartados  ·  {} sin estado",
        ]),
        "{}/{} rows  ·  {}" => Some([
            "{}/{} Zeilen  ·  {}",
            "{}/{} lignes  ·  {}",
            "{}/{} filas  ·  {}",
        ]),
        "Frame delivery" => Some([
            "Bildausgabe",
            "Présentation des images",
            "Presentación de fotogramas",
        ]),
        "Selection" => Some(["Auswahl", "Sélection", "Selección"]),
        "Frame labels" => Some([
            "Frame-Kennzeichnung",
            "Étiquettes d’image",
            "Etiquetas de fotograma",
        ]),
        "FPS alone cannot confirm frame generation or measure input latency." => Some([
            "FPS allein können weder Framegenerierung bestätigen noch Eingabelatenz messen.",
            "Les FPS seuls ne permettent pas de confirmer la génération d’images ni de mesurer la latence d’entrée.",
            "Los FPS por sí solos no confirman la generación de fotogramas ni miden la latencia de entrada.",
        ]),
        "Pacer intervals" => Some([
            "Pacer-Intervalle",
            "Intervalles du régulateur",
            "Intervalos del regulador",
        ]),
        "Present intervals" => Some([
            "Present-Intervalle",
            "Intervalles Present",
            "Intervalos de Present",
        ]),
        "Display intervals" => Some([
            "Bildwechsel",
            "Intervalles d’affichage",
            "Intervalos de pantalla",
        ]),
        "PC latency" => Some(["PC-Latenz", "Latence du PC", "Latencia del PC"]),
        "Change is the mean absolute difference between adjacent intervals. Gaps break the sequence." => {
            Some([
                "Änderung ist die mittlere absolute Differenz benachbarter Intervalle. Lücken trennen die Folge.",
                "La variation est la différence absolue moyenne entre intervalles voisins. Les lacunes interrompent la série.",
                "El cambio es la diferencia absoluta media entre intervalos contiguos. Los huecos interrumpen la serie.",
            ])
        }
        "Change is the mean absolute difference between successive display intervals. A missing interval alone cannot establish a drop." => {
            Some([
                "Änderung ist die mittlere absolute Differenz benachbarter Anzeigeintervalle. Eine Lücke allein belegt keinen verworfenen Frame.",
                "La variation est la différence absolue moyenne entre intervalles d’affichage voisins. Une lacune ne suffit pas à prouver un rejet.",
                "El cambio es la diferencia absoluta media entre intervalos de pantalla contiguos. Un intervalo ausente por sí solo no demuestra un descarte.",
            ])
        }
        "PC latency uses game markers and excludes mouse and monitor delay. The mean requires positive, finite samples on at least 40% of these rows. Open Sync & latency to inspect individual readings." => {
            Some([
                "PC-Latenz nutzt Spielmarken ohne Maus- und Monitorverzögerung. Der Mittelwert erfordert positive, endliche Messwerte in mindestens 40 % der Zeilen. Einzelwerte unter Sync & Latenz.",
                "La latence PC utilise les marqueurs du jeu et exclut les délais de la souris et de l’écran. La moyenne exige des valeurs positives et finies sur au moins 40 % des lignes. Consultez les relevés sous Synchro et latence.",
                "La latencia del PC usa marcas del juego y excluye el retardo del ratón y el monitor. La media requiere valores positivos y finitos en al menos el 40 % de las filas. Consulta las lecturas en Sincronización y latencia.",
            ])
        }
        "{} ms  ·  Analysis only" => Some([
            "{} ms  ·  Nur Analyse",
            "{} ms  ·  Analyse uniquement",
            "{} ms  ·  Solo análisis",
        ]),
        "Frame time changes" => Some([
            "Änderungen der Framezeit",
            "Variations du temps d’image",
            "Cambios del tiempo de fotograma",
        ]),
        "At least two adjacent valid intervals are needed." => Some([
            "Mindestens zwei benachbarte gültige Intervalle nötig.",
            "Deux intervalles valides adjacents au minimum sont requis.",
            "Se necesitan al menos dos intervalos válidos contiguos.",
        ]),
        "No usable intervals for this selection." => Some([
            "Keine verwertbaren Intervalle in dieser Auswahl.",
            "Aucun intervalle exploitable dans cette sélection.",
            "Sin intervalos válidos en esta selección.",
        ]),
        "Late frames" => Some([
            "Verspätete Frames",
            "Images en retard",
            "Fotogramas retrasados",
        ]),
        "Intervals up to 1 µs over budget count as on time." => Some([
            "Bis zu 1 µs über Budget gilt als pünktlich.",
            "Un dépassement maximal de 1 µs reste dans les temps.",
            "Un exceso de hasta 1 µs se considera puntual.",
        ]),
        "Total excess" => Some([
            "Überschreitung gesamt",
            "Dépassement cumulé",
            "Exceso total",
        ]),
        "Most consecutive" => Some(["Längste Folge", "Maximum consécutif", "Máximo consecutivo"]),
        "Longest streak" => Some([
            "Längste Folgedauer",
            "Série la plus longue",
            "Racha más larga",
        ]),
        "Largest frame time changes" => Some([
            "Größte Framezeitänderungen",
            "Plus fortes variations du temps d’image",
            "Mayores cambios de tiempo de fotograma",
        ]),
        "Only pairs within the selection count. Inspect opens one second of context on the pacing chart." => {
            Some([
                "Nur Paare in der Auswahl zählen. Prüfen zeigt eine Sekunde im Diagramm der Bildfolge.",
                "Seules les paires sélectionnées comptent. Examiner affiche une seconde de contexte dans le graphique de cadence.",
                "Solo cuentan los pares de la selección. Inspeccionar muestra un segundo de contexto en la gráfica de ritmo.",
            ])
        }
        "No frame time changes in this range." => Some([
            "Keine Framezeitänderung in diesem Bereich.",
            "Aucune variation du temps d’image dans cette plage.",
            "Sin cambios de tiempo en este intervalo.",
        ]),
        "Inspect" => Some(["Prüfen", "Examiner", "Inspeccionar"]),
        "{} regular  ·  {} slow  ·  {} stutters. Slow means below 25 FPS. Stutters exceed 2.5 times their moving baseline." => {
            Some([
                "{} regulär  ·  {} langsam  ·  {} Ruckler. Langsam bedeutet unter 25 FPS. Ruckler überschreiten das 2,5-Fache ihrer gleitenden Referenz.",
                "{} normales  ·  {} lentes  ·  {} saccades. Une image lente passe sous 25 FPS. Les saccades dépassent 2,5 fois leur référence mobile.",
                "{} normales  ·  {} lentos  ·  {} tirones. Lento significa menos de 25 FPS. Los tirones superan 2,5 veces su referencia móvil.",
            ])
        }
        "If frames are generated, use measured display intervals to judge what reached the screen." => {
            Some([
                "Bei Framegenerierung zeigen gemessene Bildwechsel, was auf dem Bildschirm ankam.",
                "Pour les images générées, vérifiez les intervalles d’affichage mesurés afin de juger le rendu à l’écran.",
                "Si se generan fotogramas, usa los intervalos de pantalla medidos para evaluar lo que se mostró.",
            ])
        }
        "P99 change" => Some(["Änderung P99", "Variation P99", "Cambio P99"]),
        "Adaptive SD" => Some([
            "Adaptive Std.-Abw.",
            "Écart type adaptatif",
            "Desv. estándar adaptativa",
        ]),
        "99th percentile of absolute differences between adjacent intervals." => Some([
            "99. Perzentil der absoluten Differenzen benachbarter Intervalle.",
            "99e centile des différences absolues entre intervalles voisins.",
            "Percentil 99 de las diferencias absolutas entre intervalos contiguos.",
        ]),
        "Standard deviation of FPS from the 500 ms moving average." => Some([
            "Standardabweichung der FPS vom gleitenden 500-ms-Mittelwert.",
            "Écart type des FPS par rapport à la moyenne mobile sur 500 ms.",
            "Desviación estándar de los FPS respecto a la media móvil de 500 ms.",
        ]),
        "Successive change" => Some([
            "Änderung pro Frame",
            "Variation successive",
            "Cambio sucesivo",
        ]),
        "Absolute target error" => Some([
            "Absoluter Zielfehler",
            "Écart absolu à la cible",
            "Error absoluto del objetivo",
        ]),
        "500 ms FPS" => Some(["FPS über 500 ms", "FPS sur 500 ms", "FPS en 500 ms"]),
        "Under 2 ms" => Some(["Unter 2 ms", "Moins de 2 ms", "Menos de 2 ms"]),
        "2 to <4 ms" => Some(["2 bis <4 ms", "2 à <4 ms", "2 a <4 ms"]),
        "4 to <8 ms" => Some(["4 bis <8 ms", "4 à <8 ms", "4 a <8 ms"]),
        "8 to <12 ms" => Some(["8 bis <12 ms", "8 à <12 ms", "8 a <12 ms"]),
        "12 ms or more" => Some(["Ab 12 ms", "12 ms et plus", "12 ms o más"]),
        "A high point means two successive intervals had different lengths." => Some([
            "Ein hoher Punkt zeigt einen großen Unterschied zwischen aufeinanderfolgenden Intervallen.",
            "Un point haut indique un grand écart entre deux intervalles successifs.",
            "Un punto alto indica una gran diferencia entre dos intervalos seguidos.",
        ]),
        "Distance from the reference period. Both early and late frames count." => Some([
            "Abstand zum Sollintervall. Frühe und verspätete Frames zählen.",
            "Distance à l’intervalle de référence. Les images en avance et en retard comptent.",
            "Distancia al intervalo de referencia. Cuentan los fotogramas adelantados y retrasados.",
        ]),
        "Rate over the last 500 ms of valid frame intervals." => Some([
            "Bildrate der letzten 500 ms gültiger Frameintervalle.",
            "Cadence sur les 500 dernières ms d’intervalles valides.",
            "Tasa en los últimos 500 ms de intervalos válidos.",
        ]),
        "No frames in this run" => Some([
            "Keine Frames in diesem Lauf",
            "Aucune image dans cet essai",
            "Sin fotogramas en esta prueba",
        ]),
        "{} – {} s, only in this view" => Some([
            "{} – {} s, nur in dieser Ansicht",
            "{} – {} s, dans cette vue uniquement",
            "{} – {} s, solo en esta vista",
        ]),
        "Timing (ms)" => Some(["Messzeit (ms)", "Temps (ms)", "Tiempo (ms)"]),
        "Usable" => Some(["Nutzbar", "Utilisable", "Válido"]),
        "No usable timings in this run" => Some([
            "Keine nutzbaren Zeitmessungen in diesem Lauf",
            "Aucune mesure exploitable dans cet essai",
            "Sin tiempos válidos en esta prueba",
        ]),
        "Presentation" => Some(["Bildausgabe", "Présentation", "Presentación"]),
        "No rows in this range" => Some([
            "Keine Zeilen in diesem Bereich",
            "Aucune ligne dans cette plage",
            "Sin filas en este intervalo",
        ]),
        "{} of {} rows usable ({})" => Some([
            "{} von {} Zeilen nutzbar ({})",
            "{} lignes sur {} utilisables ({})",
            "{} de {} filas válidas ({})",
        ]),
        "without a value" => Some(["ohne Wert", "sans valeur", "sin valor"]),
        "with an unusable one" => Some([
            "mit ungültigem Wert",
            "avec valeur inutilisable",
            "con un valor no válido",
        ]),
        "  ·  {} to {} with its sign" => Some([
            "  ·  {} bis {} mit Vorzeichen",
            "  ·  {} à {} avec signe",
            "  ·  {} a {} con signo",
        ]),
        "Until displayed" => Some([
            "Bis zur Anzeige",
            "Jusqu’à l’affichage",
            "Hasta la pantalla",
        ]),
        "Until render complete" => Some([
            "Bis zum Renderende",
            "Jusqu’à la fin du rendu",
            "Hasta terminar el renderizado",
        ]),
        "Between presents" => Some([
            "Zwischen Present-Aufrufen",
            "Entre appels Present",
            "Entre llamadas a Present",
        ]),
        "Between pacing releases" => Some([
            "Zwischen Pacer-Freigaben",
            "Entre libérations du régulateur",
            "Entre liberaciones del regulador",
        ]),
        "Between display changes" => Some([
            "Zwischen Bildwechseln",
            "Entre changements à l’écran",
            "Entre cambios de pantalla",
        ]),
        "Inside Present" => Some(["In Present", "Dans Present", "Dentro de Present"]),
        "Animation error" => Some([
            "Animationsfehler",
            "Erreur d’animation",
            "Error de animación",
        ]),
        "Deviation" => Some(["Abweichung", "Écart", "Desviación"]),
        "from one moment of a frame to a later one" => Some([
            "zwischen zwei Zeitpunkten desselben Frames",
            "entre deux instants de la même image",
            "entre dos instantes del mismo fotograma",
        ]),
        "from one event to the next of its kind" => Some([
            "zwischen zwei gleichartigen Ereignissen",
            "entre deux événements du même type",
            "entre dos eventos del mismo tipo",
        ]),
        "how long one step of a frame took" => Some([
            "Dauer eines Arbeitsschritts pro Frame",
            "durée d’une étape de traitement de l’image",
            "duración de una etapa del fotograma",
        ]),
        "a difference with a sign, not a length of time" => Some([
            "eine vorzeichenbehaftete Differenz, keine Dauer",
            "différence signée, sans notion de durée",
            "diferencia con signo, no una duración",
        ]),
        "Usable is the share of the rows with a value that counts. 95% of these values are at or below P95, 99% at or below P99." => {
            Some([
                "Nutzbar ist der Anteil der Zeilen mit gültigem Messwert. 95 % dieser Werte liegen bei oder unter P95, 99 % bei oder unter P99.",
                "Utilisable indique la part des lignes valides. 95 % de ces valeurs ne dépassent pas P95, 99 % ne dépassent pas P99.",
                "Válido indica la proporción de filas con un valor medible. El 95 % no supera P95 y el 99 % no supera P99.",
            ])
        }
        "Timings overlap and start at different moments. Adding them does not measure latency." => {
            Some([
                "Die Zeiten überlappen und beginnen zu unterschiedlichen Zeitpunkten. Ihre Summe ergibt keine Latenz.",
                "Les mesures se chevauchent et démarrent à des instants différents. Leur somme ne donne pas la latence.",
                "Los tiempos se solapan y empiezan en momentos distintos. Su suma no mide la latencia.",
            ])
        }
        "From an input reaching the PC to its frame reaching the display, as the capture tool reports it from markers in the game. The delay of the mouse and of the screen is not included." => {
            Some([
                "Vom Eingang einer Eingabe am PC bis zum Eintreffen des Frames am Monitor, laut den Markierungen des Spiels. Die Verzögerung von Maus und Monitor fehlt.",
                "De l’arrivée de l’entrée au PC à celle de l’image à l’écran, selon les marqueurs du jeu. Les délais de la souris et de l’écran sont exclus.",
                "Desde que la entrada llega al PC hasta que el fotograma llega al monitor, según las marcas del juego. No incluye el retardo del ratón ni de la pantalla.",
            ])
        }
        "From the Present call until the frame was on screen. What came before the call is not included, so this is not the whole latency." => {
            Some([
                "Vom Present-Aufruf bis zur Bildanzeige. Die Zeit davor fehlt, daher ist dies nur ein Teil der Gesamtlatenz.",
                "De l’appel Present à l’affichage de l’image. La latence antérieure à l’appel est exclue.",
                "Desde la llamada a Present hasta mostrar el fotograma. Excluye el tiempo anterior a la llamada y solo mide parte de la latencia.",
            ])
        }
        "From the Present call until the GPU had finished the frame. Below zero, the GPU was done before the call." => {
            Some([
                "Vom Present-Aufruf bis zum Abschluss der GPU-Arbeit. Ein negativer Wert bedeutet, dass die GPU vorher fertig war.",
                "De l’appel Present à la fin du rendu GPU. Une valeur négative indique que le GPU a terminé avant l’appel.",
                "Desde la llamada a Present hasta que la GPU termina el fotograma. Un valor negativo indica que la GPU terminó antes de la llamada.",
            ])
        }
        "From one Present call to the next. Generated frames count where the capture has a row for them." => {
            Some([
                "Von einem Present-Aufruf zum nächsten. Generierte Frames zählen bei eigener Zeile in der Aufnahme.",
                "D’un appel Present au suivant. Les images générées comptent si elles ont une ligne dans la capture.",
                "De una llamada a Present a la siguiente. Los fotogramas generados cuentan si tienen una fila propia.",
            ])
        }
        "From one release of the pacing wait to the next. The frame pacer that recorded this run does not see Present calls." => {
            Some([
                "Vom Ende einer Pacer-Wartezeit zur nächsten Freigabe. Der aufzeichnende Pacer sieht keine Present-Aufrufe.",
                "De la fin d’une attente du régulateur à la suivante. Le régulateur qui a enregistré cet essai ne voit pas les appels Present.",
                "Desde el final de una espera del regulador al de la siguiente. El regulador que registró esta prueba no ve las llamadas a Present.",
            ])
        }
        "From one change of the picture on the screen to the next. A frame that was not shown has none." => {
            Some([
                "Von einem Bildwechsel zum nächsten. Für nicht angezeigte Frames fehlt dieser Wert.",
                "D’un changement à l’écran au suivant. Une image non affichée n’a pas cette mesure.",
                "De un cambio de imagen en pantalla al siguiente. Los fotogramas que no se muestran carecen de esta medida.",
            ])
        }
        "From the start of the CPU's work on a frame to its Present call. This is elapsed time, not processor load." => {
            Some([
                "Vom Beginn der CPU-Arbeit am Frame bis zum Present-Aufruf. Dies misst Zeit, keine Prozessorauslastung.",
                "Du début du travail CPU sur une image à son appel Present. C’est un temps écoulé, sans mesure de charge CPU.",
                "Desde el inicio del trabajo de CPU en un fotograma hasta su llamada a Present. Mide tiempo transcurrido, no carga de CPU.",
            ])
        }
        "How long the GPU worked on a frame. With frame generation, one row can carry the work for several." => {
            Some([
                "Arbeitszeit der GPU am Frame. Bei Framegenerierung kann eine Zeile die Arbeit mehrerer Frames enthalten.",
                "Durée du travail GPU sur une image. Avec la génération d’images, une ligne peut regrouper le travail de plusieurs images.",
                "Tiempo de trabajo de la GPU en un fotograma. Con la generación de fotogramas, una fila puede incluir el trabajo de varios.",
            ])
        }
        "How long the Present call took. It returns late when it has to wait, as with V-Sync or a full queue." => {
            Some([
                "Dauer des Present-Aufrufs. Wartezeiten durch V-Sync oder eine volle Warteschlange verlängern ihn.",
                "Durée de l’appel Present. Une attente due à la synchronisation verticale ou à une file pleine le prolonge.",
                "Duración de la llamada a Present. Puede prolongarse por V-Sync o por una cola llena.",
            ])
        }
        "How far the step of the animation is from the step on the screen, with a sign. The statistics describe its size without the sign." => {
            Some([
                "Abweichung des Animationsschritts vom angezeigten Schritt mit Vorzeichen. Die Statistik nutzt den Betrag.",
                "Écart signé entre le pas d’animation et le pas affiché. Les statistiques utilisent sa valeur absolue.",
                "Diferencia con signo entre el paso de animación y el mostrado. Las estadísticas usan su valor absoluto.",
            ])
        }
        "Present mode" => Some([
            "Present-Modus",
            "Mode de présentation",
            "Modo de presentación",
        ]),
        "Frame type" => Some(["Frame-Typ", "Type d’image", "Tipo de fotograma"]),
        "Requested sync interval" => Some([
            "Angefordertes Sync-Intervall",
            "Intervalle de synchronisation demandé",
            "Intervalo de sincronización solicitado",
        ]),
        "Tearing allowed" => Some([
            "Tearing erlaubt",
            "Déchirement autorisé",
            "Desgarro permitido",
        ]),
        "Dropped frames" => Some([
            "Verworfene Frames",
            "Images rejetées",
            "Fotogramas descartados",
        ]),
        "Display layer" => Some(["Anzeigeebene", "Couche d’affichage", "Capa de pantalla"]),
        "How a frame got to the screen, in the words of the capture tool." => Some([
            "Wie der Frame laut Aufnahmewerkzeug auf den Bildschirm gelangte.",
            "Mode d’affichage de l’image selon l’outil de capture.",
            "Cómo llegó el fotograma a la pantalla según la herramienta de captura.",
        ]),
        "Who made a frame, in the words of the capture tool." => Some([
            "Wer den Frame laut Aufnahmewerkzeug erzeugt hat.",
            "Origine de l’image selon l’outil de capture.",
            "Quién creó el fotograma según la herramienta de captura.",
        ]),
        "How many vertical blanks the game asked its Present call to wait for. The driver can override that." => {
            Some([
                "Anzahl vertikaler Austastintervalle, die das Spiel bei Present abwarten wollte. Der Treiber kann dies ändern.",
                "Nombre de périodes de suppression verticale que le jeu a demandé d’attendre à Present. Le pilote peut le modifier.",
                "Número de periodos de borrado vertical que el juego pide esperar a Present. El controlador puede modificarlo.",
            ])
        }
        "Whether a present was allowed to tear. The capture does not say whether the picture tore." => {
            Some([
                "Gibt an, ob Tearing erlaubt war. Ob es auftrat, zeigt die Aufnahme nicht.",
                "Indique si un déchirement était autorisé. La capture ne dit pas s’il s’est produit.",
                "Indica si se permitía el desgarro de imagen. La captura no indica si ocurrió.",
            ])
        }
        "Whether the capture tool marked a frame as never shown." => Some([
            "Ob das Aufnahmewerkzeug den Frame als nie angezeigt markiert hat.",
            "Indique si l’outil de capture a marqué l’image comme jamais affichée.",
            "Indica si la herramienta marcó el fotograma como nunca mostrado.",
        ]),
        "The hardware layer that a frame was shown on. Windows reports it for some flips only." => {
            Some([
                "Hardwareebene der Frameanzeige. Windows meldet sie nur für bestimmte Bildwechsel.",
                "Couche matérielle utilisée pour afficher l’image. Windows ne la signale que pour certains changements d’image.",
                "Capa de hardware en la que se mostró el fotograma. Windows solo la indica en algunos intercambios.",
            ])
        }
        "{}. Mean {}, minimum {}, maximum {}, P95 {} {}. Valid {}, missing {}." => Some([
            "{}. Mittel {}, Minimum {}, Maximum {}, P95 {} {}. Gültig {}, fehlend {}.",
            "{}. Moyenne {}, minimum {}, maximum {}, P95 {} {}. Valides {}, manquants {}.",
            "{}. Media {}, mínimo {}, máximo {}, P95 {} {}. Válidos {}, ausentes {}.",
        ]),
        _ => None,
    }
}
