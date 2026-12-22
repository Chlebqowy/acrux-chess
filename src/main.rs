use acrux_chess::ui::ChessApp;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Acrux Chess")
            .with_app_id("acrux-chess")
            .with_inner_size([1200.0, 820.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native("Acrux Chess", options, Box::new(|cc| Ok(Box::new(ChessApp::new(&cc.egui_ctx)?))))
}
