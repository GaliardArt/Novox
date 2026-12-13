fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([760.0, 560.0])
            .with_title("NOVOX — Your Voice. Your Instrument."),
        ..Default::default()
    };

    eframe::run_native(
        "NOVOX",
        options,
        Box::new(|creation_context| {
            Ok(Box::new(novox::app::NovoxApp::new(creation_context)))
        }),
    )
}
