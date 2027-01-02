//! German, French and Spanish texts of the overlay editor, designs and dashboards.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Metrics" => Some(["Messwerte", "Mesures", "Métricas"]),
        "Layout saved. Imported tile designs and the overlay switch reset on exit." => Some([
            "Layout gespeichert. Importierte Kachel-Designs und der Overlay-Schalter werden beim Beenden zurückgesetzt.",
            "Disposition enregistrée. Les modèles à tuiles importés et l’activation du HUD sont réinitialisés à la fermeture.",
            "Diseño guardado. Los diseños de mosaicos importados y el interruptor del HUD se restablecen al salir.",
        ]),
        "Review imported layout" => Some([
            "Importiertes Layout prüfen",
            "Vérifier la disposition importée",
            "Revisar diseño importado",
        ]),
        "Apply replaces the current editor layout." => Some([
            "Anwenden ersetzt das aktuelle Layout im Editor.",
            "Appliquer remplace la disposition en cours.",
            "Al aplicar se reemplaza el diseño actual del editor.",
        ]),
        "Apply to editor" => Some([
            "Im Editor anwenden",
            "Appliquer à l’éditeur",
            "Aplicar al editor",
        ]),
        "Editor" => Some(["Editor", "Éditeur", "Editor"]),
        "Design" => Some(["Design", "Modèle", "Diseño"]),
        "Design in use" => Some(["Design aktiv", "Modèle actif", "Diseño activo"]),
        "Dashboards" => Some(["Anzeigen", "Tableaux de bord", "Paneles"]),
        "Import design…" => Some([
            "Design importieren…",
            "Importer un modèle…",
            "Importar diseño…",
        ]),
        "Export layout" => Some([
            "Layout exportieren",
            "Exporter la disposition",
            "Exportar diseño",
        ]),
        "Use this design for this session" => Some([
            "Dieses Design für diese Sitzung verwenden",
            "Utiliser ce modèle pour cette session",
            "Usar este diseño durante esta sesión",
        ]),
        "Size" => Some(["Größe", "Taille", "Tamaño"]),
        "Design notes" => Some(["Hinweise zum Design", "Notes du modèle", "Notas del diseño"]),
        "Show fewer notes" => Some([
            "Weniger anzeigen",
            "Afficher moins de notes",
            "Mostrar menos notas",
        ]),
        "Remove design" => Some(["Design entfernen", "Retirer le modèle", "Quitar diseño"]),
        "Display cadence" => Some(["Anzeigetakt", "Cadence d’affichage", "Cadencia de pantalla"]),
        "GPU vitals" => Some(["GPU-Werte", "Mesures du GPU", "Métricas de GPU"]),
        "GPU cooling" => Some([
            "GPU-Kühlung",
            "Refroidissement du GPU",
            "Refrigeración de GPU",
        ]),
        "Memory and clocks" => Some([
            "Speicher und Taktraten",
            "Mémoire et fréquences",
            "Memoria y frecuencias",
        ]),
        "Processor activity" => Some([
            "Prozessoraktivität",
            "Activité du processeur",
            "Actividad del procesador",
        ]),
        "Benchmark series" => Some(["Benchmark-Serie", "Série de tests", "Serie de pruebas"]),
        "Frame times, current rate and 1% low. The low needs at least 100 frames." => Some([
            "Framezeiten, aktuelle FPS und 1% Low. Der Tiefwert benötigt mindestens 100 Frames.",
            "Temps par image, fréquence actuelle et 1 % bas. Le minimum nécessite au moins 100 images.",
            "Tiempos de fotograma, tasa actual y 1 % bajo. El mínimo requiere al menos 100 fotogramas.",
        ]),
        "Display intervals and instrumented PC latency need a compatible recording. Native Windows capture supplies Present times only." => {
            Some([
                "Anzeigeintervalle und PC-Latenz erfordern eine kompatible Aufnahme. Die native Windows-Aufnahme liefert nur Present-Zeiten.",
                "Les intervalles d’affichage et la latence PC nécessitent une capture compatible. La capture native Windows fournit uniquement les temps Present.",
                "Los intervalos de pantalla y la latencia del PC requieren una captura compatible. La captura nativa solo registra los tiempos de Present.",
            ])
        }
        "GPU activity, temperature, power and rate. Needs a sensor feed." => Some([
            "GPU-Aktivität, Temperatur, Leistung und Bildrate. Sensordaten erforderlich.",
            "Activité, température, puissance du GPU et fréquence. Nécessite des capteurs.",
            "Actividad de GPU, temperatura, potencia y tasa. Requiere sensores.",
        ]),
        "Select HWiNFO for hot spot, memory temperature or measured RPM. NVIDIA fan target is a requested percentage." => {
            Some([
                "Für Hotspot, Speichertemperatur oder Drehzahl HWiNFO wählen. Das NVIDIA-Lüfterziel ist eine Prozentvorgabe.",
                "Utilisez HWiNFO pour le point chaud, la température mémoire ou le régime mesuré. La consigne NVIDIA est un pourcentage.",
                "Usa HWiNFO para el punto caliente, la temperatura de memoria o las RPM medidas. El objetivo de NVIDIA es un porcentaje.",
            ])
        }
        "Memory use and clock readings. A dash means no reading is available." => Some([
            "Speicherverbrauch und Taktraten. Ein Strich steht für einen fehlenden Messwert.",
            "Mémoire utilisée et fréquences. Un tiret indique une mesure absente.",
            "Uso de memoria y frecuencias. Un guion indica que falta la lectura.",
        ]),
        "Choose Logical CPU loads before capturing, or open a recording with individual processor readings." => {
            Some([
                "Vor der Aufnahme logische CPU-Lasten wählen oder eine Aufnahme mit einzelnen CPU-Werten öffnen.",
                "Sélectionnez les charges logiques du CPU avant la capture ou ouvrez une capture avec ces mesures.",
                "Elige las cargas lógicas de CPU antes de grabar o abre una captura con lecturas por procesador.",
            ])
        }
        "Completed benchmark runs and the median of the usable results." => Some([
            "Abgeschlossene Läufe und Median der nutzbaren Ergebnisse.",
            "Essais terminés et médiane des résultats utilisables.",
            "Pruebas terminadas y mediana de los resultados válidos.",
        ]),
        "Position" => Some(["Position", "Position", "Posición"]),
        "Graph & history" => Some([
            "Diagramm und Verlauf",
            "Graphique et historique",
            "Gráfico e historial",
        ]),
        "Presets" => Some(["Voreinstellungen", "Préréglages", "Preajustes"]),
        "Preview" => Some(["Vorschau", "Aperçu", "Vista previa"]),
        "Dark scene" => Some(["Dunkle Szene", "Scène sombre", "Escena oscura"]),
        "Bright scene" => Some(["Helle Szene", "Scène claire", "Escena clara"]),
        "Undo" => Some(["Rückgängig", "Annuler", "Deshacer"]),
        "Reset" => Some(["Zurücksetzen", "Réinitialiser", "Restablecer"]),
        "Graphite and Classic change colors only. Undo restores the layout before your last preset or reset." => {
            Some([
                "Graphite und Classic ändern nur die Farben. Rückgängig stellt das vorherige Layout wieder her.",
                "Graphite et Classic modifient uniquement les couleurs. Annuler restaure la disposition précédente.",
                "Graphite y Classic solo cambian los colores. Deshacer recupera el diseño anterior.",
            ])
        }
        "Move up" => Some(["Nach oben", "Monter", "Subir"]),
        "Move down" => Some(["Nach unten", "Descendre", "Bajar"]),
        "Select a row to edit its color. Drag it or use the arrows to change the order." => Some([
            "Zeile zum Ändern der Farbe wählen. Durch Ziehen oder mit den Pfeilen umordnen.",
            "Sélectionnez une ligne pour changer sa couleur. Faites-la glisser ou utilisez les flèches pour la déplacer.",
            "Selecciona una fila para cambiar su color. Arrástrala o usa las flechas para moverla.",
        ]),
        "Default" => Some(["Standard", "Par défaut", "Predeterminado"]),
        "Done" => Some(["Fertig", "Terminé", "Listo"]),
        "Red" => Some(["Rot", "Rouge", "Rojo"]),
        "Green" => Some(["Grün", "Vert", "Verde"]),
        "Blue" => Some(["Blau", "Bleu", "Azul"]),
        "List" => Some(["Liste", "Liste", "Lista"]),
        "Tiles" => Some(["Kacheln", "Tuiles", "Mosaicos"]),
        "Strip" => Some(["Leiste", "Bandeau", "Franja"]),
        "Interface" => Some(["Oberfläche", "Interface", "Interfaz"]),
        "Monospace" => Some(["Festbreite", "Chasse fixe", "Monoespaciada"]),
        "Graph width" => Some([
            "Diagrammbreite",
            "Largeur du graphique",
            "Ancho del gráfico",
        ]),
        "Width" => Some(["Breite", "Largeur", "Ancho"]),
        "Arrangement" => Some(["Anordnung", "Disposition", "Distribución"]),
        "Large first metric" => Some([
            "Ersten Wert vergrößern",
            "Agrandir la première mesure",
            "Ampliar la primera métrica",
        ]),
        "Colors and opacity" => Some([
            "Farben und Deckkraft",
            "Couleurs et opacité",
            "Colores y opacidad",
        ]),
        "Panel" => Some(["Fläche", "Panneau", "Panel"]),
        "Labels" => Some(["Beschriftungen", "Libellés", "Etiquetas"]),
        "Text" => Some(["Text", "Texte", "Texto"]),
        "Frame time graph" => Some([
            "Framezeitdiagramm",
            "Temps par image",
            "Tiempos de fotograma",
        ]),
        "Line" => Some(["Linie", "Courbe", "Línea"]),
        "Area" => Some(["Fläche", "Aire", "Área"]),
        "Bars" => Some(["Balken", "Barres", "Barras"]),
        "Height" => Some(["Höhe", "Hauteur", "Alto"]),
        "Frames" => Some(["Frames", "Images", "Fotogramas"]),
        "Auto" => Some(["Automatisch", "Auto", "Automático"]),
        "Fixed" => Some(["Fest", "Fixe", "Fijo"]),
        "Ceiling" => Some(["Obergrenze", "Plafond", "Límite superior"]),
        "Target line" => Some(["Ziellinie", "Ligne cible", "Línea de referencia"]),
        "Target" => Some(["Ziel", "Cible", "Objetivo"]),
        "The frame time graph is hidden. Enable it in Metrics." => Some([
            "Framezeitdiagramm ausgeblendet. Unter Messwerte aktivieren.",
            "Graphique masqué. Activez-le dans Mesures.",
            "Gráfico oculto. Actívalo en Métricas.",
        ]),
        "Run history" => Some([
            "Laufverlauf",
            "Historique des essais",
            "Historial de pruebas",
        ]),
        "Completed runs of a benchmark series. P1 and 1% low need at least 100 frames." => Some([
            "Abgeschlossene Läufe einer Serie. P1 und 1% Low benötigen mindestens 100 Frames.",
            "Essais terminés de la série. P1 et 1 % bas nécessitent au moins 100 images.",
            "Pruebas terminadas de una serie. P1 y 1 % bajo requieren al menos 100 fotogramas.",
        ]),
        "Runs" => Some(["Läufe", "Essais", "Pruebas"]),
        "The run history is hidden. Enable it in Metrics." => Some([
            "Laufverlauf ausgeblendet. Unter Messwerte aktivieren.",
            "Historique masqué. Activez-le dans Mesures.",
            "Historial oculto. Actívalo en Métricas.",
        ]),
        "Main monitor" => Some(["Hauptmonitor", "Écran principal", "Monitor principal"]),
        "X offset" => Some(["X-Versatz", "Décalage X", "Desplazamiento X"]),
        "Y offset" => Some(["Y-Versatz", "Décalage Y", "Desplazamiento Y"]),
        "Scale" => Some(["Skalierung", "Échelle", "Escala"]),
        "OLED pixel orbit" => Some([
            "OLED-Pixelverschiebung",
            "Décalage des pixels OLED",
            "Desplazamiento de píxeles OLED",
        ]),
        "Interval" => Some(["Intervall", "Intervalle", "Intervalo"]),
        "Range" => Some(["Bereich", "Plage", "Rango"]),
        "Drag to position the overlay." => Some([
            "Zum Positionieren ziehen.",
            "Faites glisser pour placer la superposition.",
            "Arrastra para colocar la superposición.",
        ]),
        "{} metrics" => Some(["{} Messwerte", "{} mesures", "{} métricas"]),
        "{} rows omitted" => Some([
            "{} Zeilen ausgelassen",
            "{} lignes omises",
            "{} filas omitidas",
        ]),
        "Supported CapFrameX rows keep their colors. Average rows show current readings in the editor. Groups, custom formats and unsupported rows are omitted." => {
            Some([
                "Unterstützte CapFrameX-Zeilen behalten ihre Farben. Durchschnittszeilen zeigen im Editor aktuelle Werte. Gruppen, eigene Formate und nicht unterstützte Zeilen entfallen.",
                "Les lignes CapFrameX prises en charge conservent leurs couleurs. Les lignes de moyennes affichent les valeurs actuelles dans l’éditeur. Les groupes, les formats personnalisés et les lignes non prises en charge sont omis.",
                "Las filas de CapFrameX compatibles conservan sus colores. Las filas de promedios muestran los valores actuales en el editor. Se omiten los grupos, los formatos personalizados y las filas no compatibles.",
            ])
        }
        "Layout applied." => Some([
            "Layout übernommen.",
            "Disposition appliquée.",
            "Diseño aplicado.",
        ]),
        "Uses the editor’s position and monitor. The preview shrinks to fit. Turn on External overlay for a floating window." => {
            Some([
                "Position und Monitor aus dem Editor. Die Vorschau passt sich an. Aktiviere das externe Overlay für ein schwebendes Fenster.",
                "Utilise la position et l’écran de l’éditeur. L’aperçu s’adapte à l’espace disponible. Activez la superposition externe pour une fenêtre flottante.",
                "Usa la posición y el monitor del editor. La vista previa se ajusta al espacio disponible. Activa la superposición externa para abrir una ventana flotante.",
            ])
        }
        "Enter a six-digit hex color, such as #54E0B1." => Some([
            "Gib eine sechsstellige Hex-Farbe ein, z. B. #54E0B1.",
            "Saisissez un code couleur à six chiffres hexadécimaux, par exemple #54E0B1.",
            "Introduce un color hexadecimal de seis dígitos, como #54E0B1.",
        ]),
        "Show {}" => Some(["{} anzeigen", "Afficher {}", "Mostrar {}"]),
        _ => None,
    }
}
