//! German, French and Spanish texts of file dialogs, the exit prompt and failures.
pub(super) fn text(source: &str) -> Option<[&'static str; 3]> {
    match source {
        "Close the open file dialog first. Esc cancels it." => Some([
            "Schließe zuerst den offenen Dateidialog. Esc bricht ihn ab.",
            "Fermez d’abord la boîte de dialogue ouverte. Échap l’annule.",
            "Cierra primero el cuadro de diálogo abierto. Esc lo cancela.",
        ]),
        "{} files could not be opened." => Some([
            "{} Dateien konnten nicht geöffnet werden.",
            "{} fichiers n’ont pas pu être ouverts.",
            "No se pudieron abrir {} archivos.",
        ]),
        _ => None,
    }
}
