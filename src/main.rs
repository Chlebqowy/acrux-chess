use acrux_games::ui::Games;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Acrux Games")
            .with_app_id("acrux-games")
            .with_inner_size([1200.0, 820.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native("Acrux Games", options, Box::new(|cc| Ok(Box::new(Games::new(&cc.egui_ctx)?))))
}
