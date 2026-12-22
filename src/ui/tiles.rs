//! What the review says, in chess.com's layout: a banner on the last move and a tile for each move.

use super::look::{BLACK, WHITE, semibold};
use super::review::{color, ink};
use crate::game::Game;
use crate::review::{Review, Verdict};
use cozy_chess::Color;
use egui::{
    Align, Align2, FontId, Id, Painter, Pos2, Rect, Role, ScrollArea, Sense, Shape, Stroke, Ui, WidgetInfo, pos2,
    vec2,
};

const ROW: f32 = 28.0;
const NUMBER: f32 = 32.0;

/// The verdict's round sign.
pub(super) fn sign(painter: &Painter, center: Pos2, radius: f32, verdict: Verdict) {
    painter.circle_filled(center, radius, color(verdict));
    let ink = ink(verdict);
    let at = |x: f32, y: f32| center + vec2(x, y) * radius;
    let line = Stroke::new(radius * 0.2, ink);
    let polygon = |points: Vec<Pos2>| painter.add(Shape::convex_polygon(points, ink, Stroke::NONE));
    match verdict {
        Verdict::Best => {
            // Five kites make a star; one outline wouldn't be convex.
            let tip = |n: f32, r: f32| {
                let angle = std::f32::consts::TAU * n / 10.0 - std::f32::consts::FRAC_PI_2;
                at(angle.cos() * r, angle.sin() * r)
            };
            for n in 0..5 {
                let n = 2.0 * n as f32;
                polygon(vec![center, tip(n - 1.0, 0.3), tip(n, 0.68), tip(n + 1.0, 0.3)]);
            }
        }
        Verdict::Excellent => {
            // A thumbs up: cuff, fist and thumb.
            painter.rect_filled(Rect::from_min_max(at(-0.58, -0.08), at(-0.32, 0.5)), 0.0, ink);
            painter.rect_filled(Rect::from_min_max(at(-0.22, -0.12), at(0.52, 0.5)), radius * 0.14, ink);
            polygon(vec![at(-0.22, 0.0), at(0.02, -0.62), at(0.22, -0.56), at(0.2, 0.0)]);
        }
        Verdict::Good => {
            painter.line(vec![at(-0.42, 0.04), at(-0.12, 0.36), at(0.44, -0.32)], line);
        }
        Verdict::Book => {
            for side in [-1.0, 1.0] {
                polygon(vec![at(0.06 * side, -0.3), at(0.56 * side, -0.42), at(0.56 * side, 0.3), at(0.06 * side, 0.44)]);
            }
        }
        Verdict::Miss => {
            painter.line_segment([at(-0.34, -0.34), at(0.34, 0.34)], line);
            painter.line_segment([at(-0.34, 0.34), at(0.34, -0.34)], line);
        }
        Verdict::Forced => {
            painter.line_segment([at(-0.46, 0.0), at(0.2, 0.0)], line);
            polygon(vec![at(0.08, -0.36), at(0.54, 0.0), at(0.08, 0.36)]);
        }
        Verdict::Illegal => {
            painter.circle_stroke(center, radius * 0.5, line);
            painter.line_segment([at(-0.34, -0.34), at(0.34, 0.34)], line);
        }
        _ => {
            let font = semibold(radius * 1.35);
            painter.text(center, Align2::CENTER_CENTER, verdict.symbol(), font, ink);
        }
    }
}

/// The size of the board's badge just now, as a share: it grows quickly when a verdict arrives.
/// Never near zero, which egui's text can't draw.
pub(super) fn pop(ui: &Ui, ply: usize, verdict: Verdict) -> f32 {
    const SECONDS: f64 = 0.18;
    let now = ui.input(|i| i.time);
    let began = ui.data_mut(|d| {
        let kept = d.get_temp_mut_or_insert_with(Id::unique("verdict-pop"), || (ply, verdict, now));
        if (kept.0, kept.1) != (ply, verdict) {
            *kept = (ply, verdict, now);
        }
        kept.2
    });
    let t = ((now - began) / SECONDS).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    0.6 + 0.4 * egui::emath::easing::cubic_out(t)
}

/// "12. Nxe5 is brilliant" with its sign and the evaluation; below, what would have been better or
/// the opening's name.
pub(super) fn banner(ui: &mut Ui, review: &Review, ply: usize, height: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    let judged = ply.checked_sub(1).and_then(|n| review.judged[n].as_ref());
    let title = match judged {
        _ if ply == 0 => "Starting position".to_owned(),
        Some(j) => format!("{} {}", review.positions[ply].moves()[ply - 1].shown, j.verdict.phrase()),
        None => review.positions[ply].moves()[ply - 1].shown.clone(),
    };
    let detail = match judged {
        Some(j) if j.better.is_some() => {
            let lead = if j.verdict.is_error() { "Best was" } else { "The engine preferred" };
            format!("{lead} {}", j.better.as_ref().map_or("", |b| b.san.as_str()))
        }
        _ => review.opening(ply).unwrap_or_default().to_owned(),
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{title}. {detail}")));
    painter.rect_filled(rect, 8.0, BLACK);

    let mut left = rect.left() + 12.0;
    if let Some(judged) = judged {
        sign(&painter, pos2(left + 15.0, rect.center().y), 15.0, judged.verdict);
        left += 42.0;
    }
    let mut right = rect.right() - 12.0;
    if let Some(eval) = &review.evals[ply] {
        let (white, black) = (WHITE, BLACK);
        let (back, ink) = if eval.chance >= 50.0 { (white, black) } else { (black, white) };
        let galley = painter.layout_no_wrap(eval.text.clone(), FontId::proportional(13.0), ink);
        let size = galley.size() + vec2(12.0, 6.0);
        let pill = Rect::from_center_size(pos2(right - size.x / 2.0, rect.center().y), size);
        painter.rect_filled(pill, 4.0, back);
        painter.galley(pill.center() - galley.size() / 2.0, galley, ink);
        right = pill.left() - 10.0;
    }
    let y = if detail.is_empty() { [0.0, 0.0] } else { [-9.0, 11.0] };
    let inks = [ui.visuals().strong_text_color(), ui.visuals().text_color()];
    for (n, text) in [title, detail].into_iter().enumerate() {
        let mut job = egui::text::LayoutJob::simple_singleline(text, [semibold(16.0), FontId::proportional(12.5)][n].clone(), inks[n]);
        job.wrap = egui::text::TextWrapping::truncate_at_width(right - left);
        let galley = painter.layout_job(job);
        painter.galley(pos2(left, rect.center().y + y[n] - galley.size().y / 2.0), galley, inks[n]);
    }
}

/// Two columns of moves, with their verdicts if there is a review. Returns the one that was clicked.
pub(super) fn moves(ui: &mut Ui, game: &Game, review: Option<&Review>, current: usize, height: f32) -> Option<usize> {
    let mut clicked = None;
    ScrollArea::vertical().id_salt("move-tiles").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let last = review.map_or(game.moves().len(), |r| r.positions.len() - 1).min(game.moves().len());
        if last == 0 {
            ui.weak("No moves yet");
            return;
        }
        let seen = Id::unique("move-tiles-seen");
        let follow = ui.data(|d| d.get_temp::<usize>(seen)) != Some(current);
        // A game may start with Black.
        let first = usize::from(game.start().side_to_move() == Color::Black);
        for row in 0..(last + first).div_ceil(2) {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let number = game.start().fullmove_number() as usize + row;
            let ink = ui.visuals().weak_text_color();
            let font = FontId::proportional(13.0);
            ui.painter().text(rect.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, format!("{number}."), font, ink);
            let width = (rect.width() - NUMBER - 4.0) / 2.0;
            for column in 0..2 {
                let Some(ply) = (row * 2 + column + 1).checked_sub(first).filter(|p| (1..=last).contains(p)) else { continue };
                let min = rect.min + vec2(NUMBER + column as f32 * (width + 4.0), 0.0);
                let response = tile(ui, game, review, ply, Rect::from_min_size(min, vec2(width, ROW)), ply == current);
                if ply == current && follow {
                    response.scroll_to_me(Some(Align::Center));
                    ui.data_mut(|d| d.insert_temp(seen, current));
                }
                if response.clicked() {
                    clicked = Some(ply);
                }
            }
        }
    });
    clicked
}

fn tile(ui: &Ui, game: &Game, review: Option<&Review>, ply: usize, rect: Rect, current: bool) -> egui::Response {
    let sense = if review.is_some() { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.scope_id().with(("tile", ply)), sense);
    let san = &game.moves()[ply - 1].shown;
    let verdict = review.and_then(|r| r.judged[ply - 1].as_ref()).map(|j| j.verdict);
    response.widget_info(|| {
        WidgetInfo::labeled(Role::Button, true, format!("{san}, {}", verdict.map_or("not judged", Verdict::name)))
    });
    let painter = ui.painter_at(rect.expand(1.0));
    // Only the sign is coloured; the current move is the one that stands out.
    let widgets = &ui.visuals().widgets;
    let fill = if current {
        widgets.active.weak_bg_fill
    } else if response.hovered() {
        widgets.hovered.weak_bg_fill
    } else {
        widgets.inactive.weak_bg_fill.gamma_multiply(0.55)
    };
    painter.rect_filled(rect, 4.0, fill);
    if let Some(verdict) = verdict {
        sign(&painter, pos2(rect.left() + 15.0, rect.center().y), 9.0, verdict);
    }
    let strong = ui.visuals().strong_text_color();
    let indent = if review.is_some() { 31.0 } else { 11.0 };
    let mut right = rect.right() - 7.0;
    if let Some(eval) = review.and_then(|r| r.evals[ply].as_ref()) {
        let font = FontId::proportional(11.0);
        right = painter.text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, &eval.text, font, ui.visuals().text_color()).left() - 6.0;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(san.clone(), FontId::proportional(14.0), strong);
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - rect.left() - indent);
    let text = painter.layout_job(job);
    let cut = text.elided;
    painter.galley(pos2(rect.left() + indent, rect.center().y - text.size().y / 2.0), text, strong);
    if cut { response.on_hover_text(san) } else { response }
}
