//! How the window looks: slate surfaces that go with the board, one white that serves as the
//! accent too, and Inter as the typeface.

use egui::{
    Button, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Response,
    RichText, Stroke, TextStyle, Ui, Visuals, vec2,
};
use std::sync::Arc;

/// White's colour wherever it appears: pieces, evaluation bar, graph, signs, and as the accent.
pub const WHITE: Color32 = Color32::from_rgb(0xf0, 0xf0, 0xec);
/// Black's side of the bar and graph, text on [`WHITE`], and the cards.
pub const BLACK: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x36);
/// The outline of the pieces, also around arrows.
pub const OUTLINE: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);

const TEXT: Color32 = Color32::from_rgb(0xe4, 0xe5, 0xe6);
const QUIET: Color32 = Color32::from_rgb(0x9d, 0xa1, 0xaa);
pub const PANEL: Color32 = Color32::from_rgb(0x1f, 0x22, 0x29);
/// Inside text fields.
const DEEP: Color32 = Color32::from_rgb(0x18, 0x1a, 0x20);
pub const LINE: Color32 = Color32::from_rgb(0x3b, 0x40, 0x4c);
const BUTTON: Color32 = Color32::from_rgb(0x38, 0x3d, 0x49);
const HOVER: Color32 = Color32::from_rgb(0x47, 0x4d, 0x5b);
const PRESSED: Color32 = Color32::from_rgb(0x59, 0x60, 0x70);

const SEMIBOLD: &str = "semibold";

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let regular: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
    let bold: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(regular)));
    fonts.font_data.insert(SEMIBOLD.into(), Arc::new(FontData::from_static(bold)));
    let family = fonts.families.entry(FontFamily::Proportional).or_default();
    family.insert(0, "inter".into());
    // The rest stays behind it for symbols that Inter lacks.
    let mut strong = family.clone();
    strong.insert(0, SEMIBOLD.into());
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), strong);
    ctx.set_fonts(fonts);
    ctx.set_visuals(visuals());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(6.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.menu_margin = Margin::same(10);
        style.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(13.0));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
        style.text_styles.insert(TextStyle::Heading, semibold(17.0));
    });
}

fn visuals() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = BLACK;
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(10);
    v.faint_bg_color = BLACK;
    v.extreme_bg_color = DEEP;
    v.weak_text_color = Some(QUIET);
    v.selection.bg_fill = WHITE;
    v.selection.stroke.color = BLACK;
    v.hyperlink_color = WHITE;
    v.text_cursor.stroke.color = WHITE;
    v.slider_trailing_fill = true;
    let w = &mut v.widgets;
    for (state, fill, line, text) in [
        (&mut w.noninteractive, PANEL, LINE, TEXT),
        (&mut w.inactive, BUTTON, Color32::TRANSPARENT, TEXT),
        (&mut w.hovered, HOVER, Color32::TRANSPARENT, WHITE),
        (&mut w.active, PRESSED, Color32::TRANSPARENT, WHITE),
        (&mut w.open, HOVER, Color32::TRANSPARENT, WHITE),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, line);
        state.expansion = 0.0;
        state.fg_stroke.color = text;
        state.corner_radius = CornerRadius::same(6);
    }
    // Checkboxes and slider handles, which use this one, need to show up on cards.
    v.widgets.inactive.bg_fill = PRESSED;
    v
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// A surface for things that belong together.
pub fn card() -> Frame {
    Frame::new().fill(BLACK).corner_radius(10).inner_margin(Margin::same(10))
}

/// A switch that fills with the accent when on.
pub fn chip(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let mut response = ui.add(Button::selectable(*on, RichText::new(label).size(12.5)).corner_radius(13).frame_when_inactive(true));
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// The one button that matters most, across the whole width.
pub fn main_button(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).font(semibold(15.0)).color(BLACK)).fill(WHITE).corner_radius(8)
}
