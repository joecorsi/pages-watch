use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, Vec2};

#[derive(Clone, Copy)]
pub enum Icon {
    CheckCircle,
    Clock,
    CircleX,
    CircleOff,
    CircleHelp,
    RefreshCw,
    BookOpen,
    LogOut,
    ExternalLink,
    AlertTriangle,
}

pub fn show(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint(ui.painter(), rect.shrink(1.0), icon, color);
    response
}

pub fn button(
    ui: &mut egui::Ui,
    icon: Icon,
    accessible_name: &'static str,
    tooltip: &'static str,
    enabled: bool,
) -> Response {
    button_widget(ui, icon, None, accessible_name, tooltip, enabled)
}

pub fn text_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &'static str,
    tooltip: &'static str,
    enabled: bool,
) -> Response {
    button_widget(ui, icon, Some(label), label, tooltip, enabled)
}

fn button_widget(
    ui: &mut egui::Ui,
    icon: Icon,
    label: Option<&'static str>,
    accessible_name: &'static str,
    tooltip: &'static str,
    enabled: bool,
) -> Response {
    let font_id = FontId::proportional(13.0);
    let text_width = label.map_or(0.0, |text| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font_id.clone(), ui.visuals().text_color())
            .size()
            .x
    });
    let height = ui.spacing().interact_size.y.max(26.0);
    let width = if label.is_some() {
        7.0 + 14.0 + 6.0 + text_width + 8.0
    } else {
        height
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), sense);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, accessible_name)
    });

    let visuals = ui.style().interact(&response);
    ui.painter().rect(
        rect,
        visuals.corner_radius,
        visuals.bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 7.0 + 7.0, rect.center().y),
        Vec2::splat(14.0),
    );
    paint(ui.painter(), icon_rect, icon, visuals.text_color());
    if let Some(label) = label {
        ui.painter().text(
            Pos2::new(rect.left() + 7.0 + 14.0 + 6.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font_id,
            visuals.text_color(),
        );
    }
    response.on_hover_text(tooltip)
}

fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let scale = rect.width().min(rect.height()) / 24.0;
    let center = Pos2::new(rect.center().x, rect.center().y);
    let p = |x: f32, y: f32| Pos2::new(rect.left() + x * scale, rect.top() + y * scale);
    let stroke = Stroke::new(1.8 * scale, color);
    let path = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            stroke,
        ));
    };
    let circle = || painter.circle_stroke(center, 9.0 * scale, stroke);
    match icon {
        Icon::CheckCircle => {
            circle();
            path(&[(7.0, 12.0), (10.0, 15.0), (17.0, 8.0)]);
        }
        Icon::Clock => {
            circle();
            path(&[(12.0, 7.0), (12.0, 12.0), (16.0, 14.0)]);
        }
        Icon::CircleX => {
            circle();
            path(&[(9.0, 9.0), (15.0, 15.0)]);
            path(&[(15.0, 9.0), (9.0, 15.0)]);
        }
        Icon::CircleOff => {
            circle();
            path(&[(5.5, 5.5), (18.5, 18.5)]);
        }
        Icon::CircleHelp => {
            circle();
            path(&[
                (9.5, 9.0),
                (10.0, 7.5),
                (12.0, 7.0),
                (14.0, 8.0),
                (14.0, 10.0),
                (12.0, 12.0),
                (12.0, 13.0),
            ]);
            painter.circle_filled(p(12.0, 16.0), 1.0 * scale, color);
        }
        Icon::RefreshCw => {
            path(&[(20.0, 7.0), (20.0, 12.0), (15.0, 12.0)]);
            path(&[
                (18.0, 7.0),
                (16.5, 5.5),
                (14.0, 4.5),
                (11.0, 4.2),
                (8.0, 5.0),
                (5.8, 7.0),
                (4.5, 10.0),
            ]);
            path(&[(4.0, 17.0), (4.0, 12.0), (9.0, 12.0)]);
            path(&[
                (6.0, 17.0),
                (8.0, 19.0),
                (11.0, 19.8),
                (14.0, 19.0),
                (17.0, 17.0),
                (19.0, 14.0),
            ]);
        }
        Icon::BookOpen => {
            path(&[
                (12.0, 7.0),
                (9.0, 5.0),
                (3.0, 4.0),
                (3.0, 19.0),
                (9.0, 20.0),
                (12.0, 22.0),
                (12.0, 7.0),
            ]);
            path(&[
                (12.0, 7.0),
                (15.0, 5.0),
                (21.0, 4.0),
                (21.0, 19.0),
                (15.0, 20.0),
                (12.0, 22.0),
            ]);
            path(&[(6.0, 8.0), (9.0, 8.5)]);
            path(&[(15.0, 8.5), (18.0, 8.0)]);
        }
        Icon::LogOut => {
            path(&[(10.0, 21.0), (5.0, 21.0), (5.0, 3.0), (10.0, 3.0)]);
            path(&[(10.0, 12.0), (21.0, 12.0), (17.0, 8.0)]);
            path(&[(21.0, 12.0), (17.0, 16.0)]);
        }
        Icon::ExternalLink => {
            path(&[(13.0, 4.0), (20.0, 4.0), (20.0, 11.0)]);
            path(&[(20.0, 4.0), (10.0, 14.0)]);
            path(&[
                (17.0, 13.0),
                (17.0, 20.0),
                (4.0, 20.0),
                (4.0, 7.0),
                (11.0, 7.0),
            ]);
        }
        Icon::AlertTriangle => {
            path(&[(12.0, 3.0), (22.0, 20.0), (2.0, 20.0), (12.0, 3.0)]);
            path(&[(12.0, 9.0), (12.0, 14.0)]);
            painter.circle_filled(p(12.0, 17.0), 1.0 * scale, color);
        }
    }
}
