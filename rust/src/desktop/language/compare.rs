//! German, French and Spanish texts of Compare with its graphs, pacing view and report.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Select runs" => Some(["Läufe wählen", "Choisir des essais", "Elegir pruebas"]),
        "Summary" => Some(["Übersicht", "Résumé", "Resumen"]),
        "Graphs" => Some(["Diagramme", "Graphiques", "Gráficos"]),
        "Report & outliers" => Some([
            "Bericht & Ausreißer",
            "Rapport et valeurs aberrantes",
            "Informe y valores atípicos",
        ]),
        "Comparing work alone with the paced result." => Some([
            "Vergleich der reinen Arbeitszeit mit dem getakteten Ergebnis.",
            "Comparaison du travail seul avec la cadence régulée.",
            "Comparación del trabajo sin regular con el resultado regulado.",
        ]),
        "Back to pacer" => Some([
            "Zurück zum Pacer",
            "Retour au régulateur",
            "Volver al regulador",
        ]),
        "Return to normal comparison" => Some([
            "Zum normalen Vergleich",
            "Retour à la comparaison normale",
            "Volver a la comparación normal",
        ]),
        "Combine pinned" => Some([
            "Angeheftete verbinden",
            "Regrouper les essais épinglés",
            "Combinar pruebas fijadas",
        ]),
        "Clear pins" => Some(["Alle lösen", "Tout détacher", "Desfijar todo"]),
        "Showing the first 32 runs. Pin others below." => Some([
            "Die ersten 32 Läufe werden angezeigt. Weitere unten anheften.",
            "Les 32 premiers essais sont affichés. Épinglez les autres ci-dessous.",
            "Se muestran las primeras 32 pruebas. Fija otras abajo.",
        ]),
        "Shortest sample · {}" => Some([
            "Kürzeste Stichprobe · {}",
            "Échantillon le plus court · {}",
            "Muestra más corta · {}",
        ]),
        "{} runs show bursts or frame generation. For visible stutter, compare measured display intervals." => {
            Some([
                "{} Läufe zeigen Schübe oder Framegenerierung. Für sichtbare Ruckler die gemessenen Bildwechsel vergleichen.",
                "{} essais présentent des rafales ou une génération d’images. Pour les saccades visibles, comparez les intervalles d’affichage mesurés.",
                "{} pruebas muestran ráfagas o generación de fotogramas. Para ver tirones, compara los intervalos de pantalla medidos.",
            ])
        }
        "All selected runs lack separate application timing. Values use present intervals." => {
            Some([
                "Für keinen gewählten Lauf liegen separate Anwendungszeiten vor. Die Werte nutzen Present-Intervalle.",
                "Aucun essai sélectionné ne distingue les temps de l’application. Les valeurs utilisent les intervalles Present.",
                "Ninguna prueba seleccionada distingue los tiempos de aplicación. Se usan los intervalos de Present.",
            ])
        }
        "{} of {} runs lack separate application timing. Choose a common timing or change the selection below." => {
            Some([
                "{} von {} Läufen haben keine separaten Anwendungszeiten. Wähle eine gemeinsame Zeitquelle oder ändere die Auswahl unten.",
                "{} essais sur {} ne distinguent pas les temps de l’application. Choisissez une source commune ou modifiez la sélection ci-dessous.",
                "{} de {} pruebas no distinguen los tiempos de aplicación. Elige una fuente común o cambia la selección de abajo.",
            ])
        }
        "Use present timing" => Some([
            "Present-Zeiten nutzen",
            "Utiliser Present",
            "Usar tiempos de Present",
        ]),
        "Different timing sources" => Some([
            "Verschiedene Zeitquellen",
            "Sources de temps différentes",
            "Distintos orígenes de tiempos",
        ]),
        "Average and P1 FPS" => {
            Some(["Mittlere FPS und P1", "FPS moyens et P1", "FPS medios y P1"])
        }
        "Current record · Choose pins below to compare across records." => Some([
            "Aktuelle Aufnahme · Unten Läufe anheften, um mehrere Aufnahmen zu vergleichen.",
            "Capture actuelle · Épinglez des essais ci-dessous pour comparer plusieurs captures.",
            "Captura actual · Fija pruebas abajo para comparar capturas.",
        ]),
        "Pinned runs · Full runs, one series per row." => Some([
            "Angeheftete Läufe · Ganze Läufe, eine Reihe pro Zeile.",
            "Essais épinglés · Essais complets, une série par ligne.",
            "Pruebas fijadas · Pruebas completas, una serie por fila.",
        ]),
        "No intervals in this timing mode." => Some([
            "Keine Intervalle für diese Zeitquelle.",
            "Aucun intervalle pour ce mode de mesure.",
            "Sin intervalos para estos tiempos.",
        ]),
        "Use as baseline" => Some([
            "Als Referenz",
            "Définir comme référence",
            "Usar como referencia",
        ]),
        "Run" => Some(["Lauf", "Essai", "Prueba"]),
        "Avg FPS" => Some(["Ø FPS", "FPS moy.", "FPS med."]),
        "vs first" => Some(["ggü. 1.", "vs 1er", "vs 1.ª"]),
        "Stutter" => Some(["Ruckelzeit", "Saccades", "Tirones"]),
        "Run details" => Some(["Laufdetails", "Détails de l’essai", "Detalles de prueba"]),
        "Calculating frame pacing…" => Some([
            "Berechne Bildfolge…",
            "Calcul de la cadence…",
            "Calculando ritmo…",
        ]),
        "Retry pacing comparison" => Some([
            "Bildfolge erneut vergleichen",
            "Réessayer la comparaison de cadence",
            "Reintentar comparación del ritmo",
        ]),
        "Change compares adjacent frame times. Late frames exceed the target by more than 1 µs." => {
            Some([
                "Die Änderung vergleicht benachbarte Framezeiten. Verspätete Frames überschreiten das Ziel um mehr als 1 µs.",
                "La variation compare les temps d’images voisines. Les images en retard dépassent la cible de plus de 1 µs.",
                "El cambio compara tiempos de fotogramas contiguos. Los retrasados superan el objetivo en más de 1 µs.",
            ])
        }
        "Baseline" => Some(["Referenz", "Référence", "Referencia"]),
        "{} ms vs baseline" => Some([
            "{} ms zur Referenz",
            "{} ms par rapport à la référence",
            "{} ms respecto a la referencia",
        ]),
        "{} of {} late  ·  {}% of time  ·  longest streak {} {}  ·  Mean absolute error {} ms" => {
            Some([
                "{} von {} verspätet  ·  {}% der Zeit  ·  längste Folge {} {}  ·  Mittlerer absoluter Fehler {} ms",
                "{} sur {} en retard  ·  {}% du temps  ·  série maximale {} {}  ·  Erreur absolue moyenne {} ms",
                "{} de {} con retraso  ·  {}% del tiempo  ·  racha más larga {} {}  ·  Error absoluto medio {} ms",
            ])
        }
        "Total excess {} ms  ·  Longest late streak {} ms" => Some([
            "Überschreitung gesamt {} ms  ·  Längste Verspätungsfolge {} ms",
            "Dépassement cumulé {} ms  ·  Plus longue série de retards {} ms",
            "Exceso total {} ms  ·  Racha de retrasos más larga {} ms",
        ]),
        "No intervals for the selected timing." => Some([
            "Keine Intervalle für die gewählte Zeitquelle.",
            "Aucun intervalle pour la source choisie.",
            "Sin intervalos para la fuente seleccionada.",
        ]),
        "Choose runs to see them side by side." => Some([
            "Wähle Läufe zum Vergleichen.",
            "Choisissez des essais pour les comparer.",
            "Elige pruebas para compararlas.",
        ]),
        "Create combined record" => Some([
            "Gemeinsame Aufnahme erstellen",
            "Créer une capture groupée",
            "Crear captura combinada",
        ]),
        "Included runs together" => Some([
            "Einbezogene Läufe zusammen",
            "Essais inclus regroupés",
            "Pruebas incluidas en conjunto",
        ]),
        "Each interval carries equal weight. The range below each value shows the lowest and highest run." => {
            Some([
                "Alle Intervalle zählen gleich. Unter jedem Wert stehen Minimum und Maximum der Läufe.",
                "Chaque intervalle a le même poids. Les valeurs extrêmes des essais figurent sous chaque résultat.",
                "Cada intervalo tiene el mismo peso. Debajo de cada valor se indican los extremos de las pruebas.",
            ])
        }
        "Columns" => Some(["Spalten", "Colonnes", "Columnas"]),
        "Decimal mark" => Some(["Dezimalzeichen", "Séparateur décimal", "Separador decimal"]),
        "Use this decimal mark when copying to a spreadsheet" => Some([
            "Dieses Dezimalzeichen beim Kopieren in Tabellen verwenden",
            "Utiliser ce séparateur décimal pour copier dans un tableur",
            "Usar este separador decimal al copiar en una hoja de cálculo",
        ]),
        "Copy the visible columns and all rows in their current order" => Some([
            "Sichtbare Spalten und alle Zeilen in aktueller Reihenfolge kopieren",
            "Copier les colonnes visibles et toutes les lignes dans l’ordre actuel",
            "Copiar las columnas visibles y todas las filas en el orden actual",
        ]),
        "Flag runs more than" => Some([
            "Läufe markieren ab",
            "Signaler les écarts de plus de",
            "Marcar pruebas a más del",
        ]),
        "Flag runs more than (%)" => Some([
            "Abweichung ab (%)",
            "Seuil d’écart (%)",
            "Umbral de desviación (%)",
        ]),
        "% from the median" => Some([
            "% Abweichung vom Median",
            "% de la médiane",
            "% de la mediana",
        ]),
        "Choose the metric used to detect outlying runs" => Some([
            "Messwert für die Ausreißererkennung wählen",
            "Choisissez la mesure de détection des essais aberrants",
            "Elige la métrica para detectar pruebas atípicas",
        ]),
        "Undo choices" => Some([
            "Auswahl zurücksetzen",
            "Annuler les choix",
            "Deshacer selección",
        ]),
        "Use the rule again for every run" => Some([
            "Regel erneut auf alle Läufe anwenden",
            "Réappliquer la règle à tous les essais",
            "Volver a aplicar la regla a todas las pruebas",
        ]),
        "Default columns" => Some([
            "Standardspalten",
            "Colonnes par défaut",
            "Columnas predeterminadas",
        ]),
        "Sort by {} {}" => Some([
            "Nach {} {} sortieren",
            "Trier par {} {}",
            "Ordenar por {} {}",
        ]),
        "Include every run" => Some([
            "Alle Läufe einbeziehen",
            "Inclure tous les essais",
            "Incluir todas las pruebas",
        ]),
        "Include every available run or none" => Some([
            "Alle verfügbaren Läufe einbeziehen oder keinen",
            "Inclure tous les essais disponibles ou aucun",
            "Incluir todas las pruebas disponibles o ninguna",
        ]),
        "Select metrics in Columns to show them here." => Some([
            "Unter Spalten Messwerte zur Anzeige wählen.",
            "Choisissez les mesures à afficher dans Colonnes.",
            "Selecciona métricas en Columnas para mostrarlas aquí.",
        ]),
        "Scroll columns" => Some([
            "Spalten verschieben",
            "Défiler par colonne",
            "Desplazar columnas",
        ]),
        "Previous column" => Some(["Vorige Spalte", "Colonne précédente", "Columna anterior"]),
        "Next column" => Some(["Nächste Spalte", "Colonne suivante", "Columna siguiente"]),
        "Copy each included run into a new record in its original order" => Some([
            "Ausgewählte Läufe in ursprünglicher Reihenfolge in eine neue Aufnahme kopieren",
            "Copier les essais inclus dans une nouvelle capture en conservant leur ordre initial",
            "Copiar las pruebas incluidas en una captura nueva en su orden original",
        ]),
        "Include at least two runs to create a combined record" => Some([
            "Mindestens zwei Läufe zum Zusammenführen einbeziehen",
            "Incluez au moins deux essais pour créer une capture groupée",
            "Incluye al menos dos pruebas para crear una captura combinada",
        ]),
        "The report changed. Review the updated rows before combining." => Some([
            "Bericht geändert. Prüfe die neuen Zeilen vor dem Zusammenführen.",
            "Le rapport a changé. Vérifiez les lignes avant de les regrouper.",
            "El informe cambió. Revisa las filas antes de combinar.",
        ]),
        "The report changed. Review the updated rows before copying." => Some([
            "Bericht geändert. Prüfe die neuen Zeilen vor dem Kopieren.",
            "Le rapport a changé. Vérifiez les lignes avant la copie.",
            "El informe cambió. Revisa las filas antes de copiar.",
        ]),
        "Copied the report as a tab-separated table." => Some([
            "Bericht als tabulatorgetrennte Tabelle kopiert.",
            "Rapport copié sous forme de tableau séparé par des tabulations.",
            "Informe copiado como tabla separada por tabuladores.",
        ]),
        "Enter a percentage between 0.1 and 100." => Some([
            "Gib einen Prozentwert von 0,1 bis 100 ein.",
            "Saisissez un pourcentage de 0,1 à 100.",
            "Introduce un porcentaje entre 0,1 y 100.",
        ]),
        "Mark only" => Some(["Nur markieren", "Signaler", "Solo marcar"]),
        "Count outliers until you exclude them" => Some([
            "Ausreißer zählen, bis du sie ausschließt",
            "Compter les valeurs aberrantes tant qu’elles restent incluses",
            "Contar los valores atípicos hasta que los excluyas",
        ]),
        "Leave out" => Some(["Ausschließen", "Exclure", "Excluir"]),
        "Exclude outliers unless you include them" => Some([
            "Ausreißer ausschließen, bis du sie einbeziehst",
            "Exclure les valeurs aberrantes sauf inclusion manuelle",
            "Excluir valores atípicos salvo inclusión manual",
        ]),
        "Sort by run name" => Some([
            "Nach Laufnamen sortieren",
            "Trier par nom d’essai",
            "Ordenar por nombre de prueba",
        ]),
        "Distance from the median of the runs you did not exclude" => Some([
            "Abstand zum Median der nicht ausgeschlossenen Läufe",
            "Écart à la médiane des essais non exclus",
            "Distancia a la mediana de las pruebas no excluidas",
        ]),
        "vs. median" => Some(["zum Median", "vs médiane", "vs mediana"]),
        "Excluded" => Some(["Ausgeschlossen", "Exclu", "Excluida"]),
        "Outlier" => Some(["Ausreißer", "Aberrant", "Atípica"]),
        "No runs to compare." => Some([
            "Keine Läufe zum Vergleichen.",
            "Aucun essai à comparer.",
            "Sin pruebas que comparar.",
        ]),
        "Offsets" => Some(["Versatz", "Décalages", "Desfases"]),
        "Reset offsets" => Some([
            "Versatz zurücksetzen",
            "Réinitialiser les décalages",
            "Restablecer desfases",
        ]),
        "Window (s)" => Some(["Fenster (s)", "Fenêtre (s)", "Ventana (s)"]),
        "Full scale" => Some(["Ganze Skala", "Pleine échelle", "Escala completa"]),
        "Include every peak on the vertical axis, even the slowest frames." => Some([
            "Vertikale Skala für alle Spitzen bis zum langsamsten Frame erweitern.",
            "Inclure tous les pics dans l’échelle verticale, même les images les plus lentes.",
            "Incluir todos los picos en la escala vertical, incluso los fotogramas más lentos.",
        ]),
        "Show all runs" => Some([
            "Alle Läufe zeigen",
            "Afficher tous les essais",
            "Mostrar todas las pruebas",
        ]),
        "Reset zoom" => Some([
            "Zoom zurücksetzen",
            "Réinitialiser le zoom",
            "Restablecer zoom",
        ]),
        "Offset of run {} (s)" => Some([
            "Versatz für Lauf {} (s)",
            "Décalage de l’essai {} (s)",
            "Desfase de la prueba {} (s)",
        ]),
        "Drag or Ctrl + scroll to zoom. Double-click to reset. Click a run to hide it. Double-click or Ctrl + click to isolate it." => {
            Some([
                "Ziehen oder Strg + Mausrad zum Zoomen. Doppelklick zum Zurücksetzen. Klick blendet einen Lauf aus. Doppelklick oder Strg + Klick isoliert ihn.",
                "Glissez ou utilisez Ctrl + molette pour zoomer. Double-cliquez pour réinitialiser. Cliquez sur un essai pour le masquer. Double-clic ou Ctrl + clic pour l’isoler.",
                "Arrastra o usa Ctrl + rueda para ampliar. Doble clic para restablecer. Un clic en una prueba la oculta. Doble clic o Ctrl + clic para aislarla.",
            ])
        }
        "Show as ms" => Some(["In ms anzeigen", "Afficher en ms", "Mostrar en ms"]),
        "Show as FPS" => Some(["In FPS anzeigen", "Afficher en FPS", "Mostrar en FPS"]),
        "L-shape" => Some(["L-Kurve", "Courbe en L", "Curva en L"]),
        "FPS trend" => Some(["FPS-Verlauf", "Tendance FPS", "Tendencia de FPS"]),
        "Frame time" => Some(["Framezeit", "Temps d’image", "Tiempo de fotograma"]),
        "Frame rate" => Some(["Bildrate", "Cadence", "Frecuencia"]),
        "Per frame" => Some(["Pro Frame", "Par image", "Por fotograma"]),
        "Data" => Some(["Daten", "Données", "Datos"]),
        "Average" => Some(["Mittelwert", "Moyenne", "Media"]),
        "1% low" => Some(["1%-Low", "1 % bas", "1 % inferior"]),
        "0.1% low" => Some(["0,1%-Low", "0,1 % bas", "0,1 % inferior"]),
        "Shortest" => Some(["Kürzestes", "Minimum", "Más corto"]),
        "Longest" => Some(["Längstes", "Maximum", "Más largo"]),
        "Std. dev." => Some(["Std.-Abw.", "Écart type", "Desv. est."]),
        "Intervals" => Some(["Intervalle", "Intervalles", "Intervalos"]),
        "Missing" => Some(["Fehlend", "Manquants", "Ausentes"]),
        "% of time" => Some(["% der Zeit", "% du temps", "% del tiempo"]),
        "The frames of each run from the fastest to the slowest. The axis stretches the rare slow ones, and a curve ends at the slowest frame of its run." => {
            Some([
                "Frames jedes Laufs vom schnellsten zum langsamsten. Die Achse dehnt den Bereich seltener langsamer Frames. Jede Kurve endet beim langsamsten Frame ihres Laufs.",
                "Images de chaque essai de la plus rapide à la plus lente. L’axe étire la zone des rares images lentes. Chaque courbe finit à l’image la plus lente de son essai.",
                "Fotogramas de cada prueba del más rápido al más lento. El eje amplía los pocos fotogramas lentos y cada curva termina en el más lento de su prueba.",
            ])
        }
        "Frame times over the run. Where frames share a pixel, the line is their average and the band reaches from the fastest to the slowest." => {
            Some([
                "Framezeiten im Verlauf. Bei mehreren Frames je Pixel zeigt die Linie den Mittelwert und das Band reicht vom schnellsten bis zum langsamsten Frame.",
                "Temps d’image pendant l’essai. Si plusieurs images occupent un pixel, la ligne indique leur moyenne et la bande relie la plus rapide à la plus lente.",
                "Tiempos por fotograma. Si varios comparten píxel, la línea marca su media y la banda abarca del más rápido al más lento.",
            ])
        }
        "1000 / frame time over the run. Where frames share a pixel, the line is their average and the band reaches from the slowest to the fastest." => {
            Some([
                "1000 geteilt durch die Framezeit. Bei mehreren Frames je Pixel zeigt die Linie den Mittelwert und das Band reicht vom langsamsten bis zum schnellsten Frame.",
                "1000 divisé par le temps d’image. Si plusieurs images occupent un pixel, la ligne indique leur moyenne et la bande relie la plus lente à la plus rapide.",
                "1000 dividido por el tiempo de fotograma. Si varios comparten píxel, la línea muestra su media y la banda abarca del más lento al más rápido.",
            ])
        }
        "Frames divided by the time they took, in a window that moves along the run. Where the rate changes within a pixel, the band reaches from the lowest to the highest." => {
            Some([
                "Frames geteilt durch ihre Dauer in einem gleitenden Fenster. Bei Änderungen innerhalb eines Pixels zeigt das Band die niedrigste bis höchste Rate.",
                "Nombre d’images divisé par leur durée sur une fenêtre glissante. La bande donne les fréquences extrêmes à l’intérieur d’un pixel.",
                "Fotogramas divididos por su duración en una ventana móvil. La banda abarca la frecuencia mínima y máxima dentro de cada píxel.",
            ])
        }
        "Frames divided by the time they took" => Some([
            "Anzahl der Frames geteilt durch ihre Gesamtdauer",
            "Nombre d’images divisé par leur durée",
            "Cantidad de fotogramas dividida por su duración",
        ]),
        "The frame rate that 1 % of the frames fall below" => Some([
            "Bildrate, die 1 % der Frames unterschreiten",
            "Cadence en dessous de laquelle se situent 1 % des images",
            "Frecuencia por debajo de la cual queda el 1 % de los fotogramas",
        ]),
        "The frame rate that 0.1 % of the frames fall below" => Some([
            "Bildrate, die 0,1 % der Frames unterschreiten",
            "Cadence en dessous de laquelle se situent 0,1 % des images",
            "Frecuencia por debajo de la cual queda el 0,1 % de los fotogramas",
        ]),
        "The average rate of the slowest 1 % of the frames" => Some([
            "Mittlere Bildrate der langsamsten 1 % der Frames",
            "Cadence moyenne des 1 % d’images les plus lentes",
            "Frecuencia media del 1 % de fotogramas más lentos",
        ]),
        "The average rate of the slowest 0.1 % of the frames" => Some([
            "Mittlere Bildrate der langsamsten 0,1 % der Frames",
            "Cadence moyenne des 0,1 % d’images les plus lentes",
            "Frecuencia media del 0,1 % de fotogramas más lentos",
        ]),
        "The average interval" => Some([
            "Mittlere Intervalldauer",
            "Intervalle moyen",
            "Intervalo medio",
        ]),
        "99 % of the intervals are not longer" => Some([
            "99 % der Intervalle dauern höchstens so lange",
            "99 % des intervalles ne dépassent pas cette durée",
            "El 99 % de los intervalos no supera esta duración",
        ]),
        "99.9 % of the intervals are not longer" => Some([
            "99,9 % der Intervalle dauern höchstens so lange",
            "99,9 % des intervalles ne dépassent pas cette durée",
            "El 99,9 % de los intervalos no supera esta duración",
        ]),
        "The shortest interval" => Some([
            "Kürzestes Intervall",
            "Intervalle le plus court",
            "Intervalo más corto",
        ]),
        "The longest interval" => Some([
            "Längstes Intervall",
            "Intervalle le plus long",
            "Intervalo más largo",
        ]),
        "The standard deviation of the intervals" => Some([
            "Standardabweichung der Intervalle",
            "Écart type des intervalles",
            "Desviación estándar de los intervalos",
        ]),
        "The share of the time spent in stutters, judged within each run" => Some([
            "Zeitanteil der Ruckler, getrennt für jeden Lauf ermittelt",
            "Part du temps en saccades, évaluée pour chaque essai",
            "Proporción de tiempo en tirones, evaluada en cada prueba",
        ]),
        "The number of stutters, judged within each run" => Some([
            "Anzahl der Ruckler, getrennt für jeden Lauf ermittelt",
            "Nombre de saccades évalué pour chaque essai",
            "Número de tirones evaluado en cada prueba",
        ]),
        "The average GPU busy time of the frames that have one, whatever the timing" => Some([
            "Mittlere GPU-Arbeitszeit für Frames mit Messwert, unabhängig von der Zeitquelle",
            "Durée moyenne de travail GPU sur les images mesurées, quelle que soit la source de temps",
            "Tiempo medio de actividad de la GPU en los fotogramas medidos, independientemente de la fuente de tiempo",
        ]),
        "The average CPU busy time of the frames that have one, whatever the timing" => Some([
            "Mittlere CPU-Arbeitszeit für Frames mit Messwert, unabhängig von der Zeitquelle",
            "Durée moyenne de travail CPU sur les images mesurées, quelle que soit la source de temps",
            "Tiempo medio de actividad de la CPU en los fotogramas medidos, independientemente de la fuente de tiempo",
        ]),
        "The average PC latency of the frames that have one, whatever the timing" => Some([
            "Mittlere PC-Latenz für Frames mit Messwert, unabhängig von der Zeitquelle",
            "Latence PC moyenne des images mesurées, quelle que soit la source de temps",
            "Latencia media del PC en los fotogramas medidos, independientemente de la fuente de tiempo",
        ]),
        "The time from the first frame to the last, added up for all runs" => Some([
            "Zeit vom ersten bis zum letzten Frame, über alle Läufe summiert",
            "Temps entre la première et la dernière image, cumulé sur les essais",
            "Tiempo desde el primer fotograma al último, sumado para todas las pruebas",
        ]),
        "The valid intervals of the timing, which the other figures describe" => Some([
            "Gültige Intervalle der Zeitquelle, auf denen die anderen Kennzahlen beruhen",
            "Intervalles valides de la source que décrivent les autres mesures",
            "Intervalos válidos de la fuente descritos por las demás métricas",
        ]),
        "Frames without a valid interval of the timing. No figure counts them" => Some([
            "Frames ohne gültiges Intervall dieser Zeitquelle. Keine Kennzahl zählt sie mit",
            "Images sans intervalle valide pour cette source. Aucune mesure ne les compte",
            "Fotogramas sin intervalo válido para esta fuente. Ninguna métrica los cuenta",
        ]),
        "Fewer than 100 valid intervals. A single frame can dominate P1, P99 and the 1% and 0.1% lows." => {
            Some([
                "Weniger als 100 gültige Intervalle. Ein einzelner Frame kann P1, P99 sowie die 1%- und 0,1%-Lows bestimmen.",
                "Moins de 100 intervalles valides. Une seule image peut dominer P1, P99 et les moyennes basses à 1 % et 0,1 %.",
                "Menos de 100 intervalos válidos. Un solo fotograma puede dominar P1, P99 y las medias del 1 % y 0,1 % inferiores.",
            ])
        }
        "Fewer than 1,000 valid intervals. A single frame can dominate P0.1, P99.9 and the 0.1% low." => {
            Some([
                "Weniger als 1.000 gültige Intervalle. Ein einzelner Frame kann P0,1, P99,9 und das 0,1%-Low bestimmen.",
                "Moins de 1 000 intervalles valides. Une seule image peut dominer P0,1, P99,9 et la moyenne basse à 0,1 %.",
                "Menos de 1000 intervalos válidos. Un solo fotograma puede dominar P0,1, P99,9 y la media del 0,1 % inferior.",
            ])
        }
        "Not prepared yet" => Some([
            "Noch nicht vorbereitet",
            "Préparation en attente",
            "Preparación pendiente",
        ]),
        "{} frames, {}" => Some(["{} Frames, {}", "{} images, {}", "{} fotogramas, {}"]),
        "Preparing the runs…" => Some([
            "Durchläufe werden vorbereitet…",
            "Préparation des essais…",
            "Preparando las pruebas…",
        ]),
        "No frames in this range." => Some([
            "Keine Frames in diesem Bereich.",
            "Aucune image dans cette plage.",
            "No hay fotogramas en este intervalo.",
        ]),
        "Every run with data is hidden." => Some([
            "Alle Durchläufe mit Daten sind ausgeblendet.",
            "Tous les essais avec des données sont masqués.",
            "Todas las pruebas con datos están ocultas.",
        ]),
        "  ·  {} of {} runs" => Some([
            "  ·  {} von {} Durchläufen",
            "  ·  {} essais sur {}",
            "  ·  {} de {} pruebas",
        ]),
        "   ·   slowest {}" => Some([
            "   ·   langsamster Wert {}",
            "   ·   plus lent {}",
            "   ·   más lento {}",
        ]),
        "{}  ·  {}% of the frames are slower" => Some([
            "{}  ·  {} % der Frames sind langsamer",
            "{}  ·  {} % des images sont plus lentes",
            "{}  ·  El {} % de los fotogramas es más lento",
        ]),
        "No {} intervals" => Some([
            "Keine Intervalle für {}",
            "Aucun intervalle de type {}",
            "Sin intervalos de tipo {}",
        ]),
        "present" => Some(["Präsentation", "présentation", "presentación"]),
        "display" => Some(["Anzeige", "affichage", "visualización"]),
        "application" => Some(["Anwendung", "application", "aplicación"]),
        "Included" => Some(["Einbezogen", "Inclus", "Incluido"]),
        "Outlier, included" => Some([
            "Ausreißer, einbezogen",
            "Valeur aberrante incluse",
            "Valor atípico incluido",
        ]),
        "Outlier, included by hand" => Some([
            "Ausreißer, manuell einbezogen",
            "Valeur aberrante ajoutée manuellement",
            "Valor atípico incluido manualmente",
        ]),
        "Outlier, left out" => Some([
            "Ausreißer, ausgeschlossen",
            "Valeur aberrante exclue",
            "Valor atípico excluido",
        ]),
        "Excluded by hand" => Some([
            "Manuell ausgeschlossen",
            "Exclu manuellement",
            "Excluido manualmente",
        ]),
        "{} frame" => Some(["{} Frame", "{} image", "{} fotograma"]),
        "{} frames" => Some(["{} Frames", "{} images", "{} fotogramas"]),
        "{} run" => Some(["{} Durchlauf", "{} essai", "{} prueba"]),
        "{} runs" => Some(["{} Durchläufe", "{} essais", "{} pruebas"]),
        "{} outlier" => Some(["{} Ausreißer", "{} valeur aberrante", "{} valor atípico"]),
        "{} outliers" => Some([
            "{} Ausreißer",
            "{} valeurs aberrantes",
            "{} valores atípicos",
        ]),
        ", none with a valid {} interval" => Some([
            ", keiner mit gültigem Intervall für {}",
            ", aucune avec un intervalle valide de type {}",
            ", ninguno con un intervalo válido de tipo {}",
        ]),
        ", {} valid {} intervals" => Some([
            ", {} gültige Intervalle für {}",
            ", {} intervalles valides de type {}",
            ", {} intervalos válidos de tipo {}",
        ]),
        ", {} without one" => Some([
            ", {} ohne Intervall",
            ", {} sans intervalle",
            ", {} sin intervalo",
        ]),
        ", {} not known as rendered by the game" => Some([
            ", {} ohne Nachweis der Berechnung durch das Spiel",
            ", {} sans confirmation du rendu par le jeu",
            ", {} sin confirmación de que los renderizara el juego",
        ]),
        "{} of {}" => Some(["{} von {}", "{} sur {}", "{} de {}"]),
        "{} with {} of {} {} intervals." => Some([
            "{} mit {} von {} Intervallen für {}.",
            "{} avec {} sur {} intervalles de type {}.",
            "{} con {} de {} intervalos de tipo {}.",
        ]),
        "{} by hand" => Some(["{} manuell", "{} manuellement", "{} manualmente"]),
        "{} without {} intervals" => Some([
            "{} ohne Intervalle für {}",
            "{} sans intervalle de type {}",
            "{} sin intervalos de tipo {}",
        ]),
        " {} omitted: {}." => Some([
            " {} ausgeschlossen: {}.",
            " {} exclus : {}.",
            " {} excluidos: {}.",
        ]),
        "{}: {} % below the median of {} {}" => Some([
            "{}: {} % unter dem Median von {} {}",
            "{} : {} % sous la médiane de {} {}",
            "{}: {} % por debajo de la mediana de {} {}",
        ]),
        "{}: {} % above the median of {} {}" => Some([
            "{}: {} % über dem Median von {} {}",
            "{} : {} % au-dessus de la médiane de {} {}",
            "{}: {} % por encima de la mediana de {} {}",
        ]),
        "No run" => Some(["Kein Durchlauf", "Aucun essai", "Ninguna prueba"]),
        "One run" => Some(["Ein Durchlauf", "Un essai", "Una prueba"]),
        _ => None,
    }
}
