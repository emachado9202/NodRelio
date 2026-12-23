//! Device artwork is generated locally. No remote screen contents are retained.
use crate::{address, i18n::Language, presence::Status, recent::Device};
use eframe::egui::*;

pub enum Action {
    Connect,
    Toggle,
    Rename,
    Forget,
    Copy,
}

fn landscape(p: &Painter, r: Rect, seed: u8) {
    let palettes = [
        [0x4557b4, 0xb5b4ff, 0x6462ae, 0x393e85, 0x1f2655],
        [0x12778a, 0xa6edd6, 0x338e8f, 0x1c656d, 0x103c4e],
        [0xba5371, 0xffcb98, 0xc17179, 0x823f62, 0x482448],
        [0x2860ab, 0xa5dafa, 0x477bb8, 0x284e89, 0x132c59],
    ];
    let [sky, light, far, mid, base] = palettes[seed as usize % 4]
        .map(|n: u32| Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8));
    let point = |x: f32, y: f32| r.min + vec2(x * r.width(), y * r.height());
    p.rect_filled(r, 12, base);
    p.rect_filled(
        r.with_max_y(point(0., 0.65).y),
        CornerRadius {
            nw: 12,
            ne: 12,
            sw: 0,
            se: 0,
        },
        sky,
    );
    let sun = point(0.4 + f32::from(seed % 7) * 0.05, 0.39);
    p.circle_filled(sun, 33., Color32::from_white_alpha(17));
    p.circle_filled(sun, 23., Color32::from_white_alpha(29));
    p.circle_filled(sun, 15., light);
    let hill = |left: f32, top: f32, right: f32, y: f32, color: Color32| {
        let a = point(left, 0.66);
        let b = point(right, 0.66);
        p.add(Shape::convex_polygon(
            vec![a, point(top, y), b],
            color,
            Stroke::NONE,
        ));
    };
    hill(-0.4, 0.20, 0.63, 0.32, far);
    hill(0.23, 0.71, 1.2, 0.27, far);
    hill(-0.3, 0.34, 0.88, 0.42, mid);
    hill(0.40, 0.92, 1.3, 0.34, mid);
    hill(-0.4, 0.03, 0.74, 0.41, base);
    hill(0.17, 0.89, 1.3, 0.47, base);
}

pub fn device(
    ui: &mut Ui,
    item: &Device,
    width: f32,
    l: Language,
    status: Option<Status>,
    enabled: bool,
) -> Option<Action> {
    let (r, response) = ui.allocate_exact_size(vec2(width, 128.), Sense::click());
    let id = ui.scope_id().with(item.id);
    let (key, color) = if !enabled {
        ("paused", Color32::LIGHT_GRAY)
    } else {
        match status {
            Some(Status::Available) => ("available", Color32::from_rgb(72, 239, 165)),
            Some(Status::Busy) => ("in_session", Color32::from_rgb(255, 193, 75)),
            Some(Status::Unreachable) => ("unreachable", Color32::from_rgb(255, 111, 121)),
            None => ("checking", Color32::LIGHT_GRAY),
        }
    };
    let star = ui
        .interact(
            Rect::from_center_size(r.right_top() + vec2(-20., 20.), vec2(34., 34.)),
            id.with("pin"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(l.text(if item.favorite { "unpin" } else { "pin" }));
    let menu = ui
        .interact(
            Rect::from_center_size(r.right_bottom() + vec2(-19., -24.), vec2(32., 38.)),
            id.with("more"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(l.text("manage"));
    let address = address::format(item.id);
    let short = format!("{} … {}", &address[..6], &address[address.len() - 6..]);
    let mut result = None;
    if star.clicked() {
        result = Some(Action::Toggle);
    }
    if response.clicked() && !star.clicked() && !menu.clicked() {
        result = Some(Action::Connect);
    }
    let p = ui.painter_at(r);
    landscape(&p, r, item.id.as_bytes()[0]);
    if response.hovered() {
        p.rect_stroke(
            r,
            12,
            Stroke::new(2_f32, Color32::from_rgb(102, 154, 255)),
            StrokeKind::Inside,
        );
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(&address);
    let white = Color32::WHITE;
    let badge = p.layout_no_wrap(l.text(key).into(), FontId::proportional(12.), white);
    let pill = Rect::from_min_size(r.min + vec2(9., 9.), vec2(badge.size().x + 30., 22.));
    p.rect_filled(pill, 11, Color32::from_black_alpha(154));
    p.circle_filled(pill.left_center() + vec2(11., 0.), 3.8, color);
    p.galley(
        pill.left_center() + vec2(20., -badge.size().y / 2.),
        badge,
        white,
    );
    let center = star.rect.center();
    p.circle_filled(
        center,
        13.,
        Color32::from_black_alpha(if star.hovered() { 170 } else { 72 }),
    );
    let points: Vec<_> = (0..10)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::PI / 5. - std::f32::consts::FRAC_PI_2;
            center + Vec2::angled(angle) * if i % 2 == 0 { 8. } else { 3.8 }
        })
        .collect();
    if item.favorite {
        for i in 0..10 {
            p.add(Shape::convex_polygon(
                vec![center, points[i], points[(i + 1) % 10]],
                Color32::from_rgb(255, 215, 73),
                Stroke::NONE,
            ));
        }
    }
    p.add(Shape::closed_line(
        points,
        Stroke::new(1.3_f32, if item.favorite { Color32::GOLD } else { white }),
    ));
    for dy in [-5., 0., 5.] {
        p.circle_filled(menu.rect.center() + vec2(0., dy), 1.6, white);
    }
    let label = if item.name.is_empty() {
        l.text("remote_device")
    } else {
        &item.name
    };
    let mut job =
        text::LayoutJob::simple_singleline(label.to_owned(), FontId::proportional(16.), white);
    job.wrap.max_width = r.width() - 48.;
    job.wrap.max_rows = 1;
    let text = p.layout_job(job);
    p.galley(r.left_bottom() + vec2(13., -45.), text, white);
    p.text(
        r.left_bottom() + vec2(13., -10.),
        Align2::LEFT_BOTTOM,
        short,
        FontId::monospace(12.),
        Color32::from_white_alpha(210),
    );
    Popup::menu(&menu).show(|ui| {
        for (label, action) in [
            ("connect", Action::Connect),
            ("rename", Action::Rename),
            ("copy", Action::Copy),
            ("forget", Action::Forget),
        ] {
            if ui.button(l.text(label)).clicked() {
                result = Some(action);
                ui.close();
            }
        }
    });
    result
}

#[test]
fn card_and_controls_have_separate_click_targets() {
    use eframe::egui::Event;
    let ctx = Context::default();
    let entry = Device {
        id: iroh::SecretKey::generate().public(),
        name: "Laptop".into(),
        favorite: false,
    };
    let run = |events| {
        let mut action = None;
        let output = ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                    action = device(
                        ui,
                        &entry,
                        200.,
                        Language::default(),
                        Some(Status::Available),
                        true,
                    );
                });
            },
        );
        output.drop_without_applying_deltas();
        action
    };
    let click = |pos| {
        let pointer = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        run(vec![Event::PointerMoved(pos), pointer(true)]);
        run(vec![pointer(false)])
    };
    run(vec![]);
    assert!(matches!(click(pos2(82., 80.)), Some(Action::Connect)));
    assert!(matches!(click(pos2(180., 20.)), Some(Action::Toggle)));
    assert!(click(pos2(181., 104.)).is_none());
    assert!(Popup::is_any_open(&ctx));
}
