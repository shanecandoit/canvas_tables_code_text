use egui::{Align2, Color32, FontId, Pos2, Sense, Stroke, Vec2};

/// A single movable text box on the canvas.
struct TextBox {
    id: u64,
    /// Top-left position on the canvas, in points.
    pos: Pos2,
    text: String,
}

struct CanvasApp {
    boxes: Vec<TextBox>,
    next_id: u64,
}

impl Default for CanvasApp {
    fn default() -> Self {
        let mut app = Self {
            boxes: Vec::new(),
            next_id: 1,
        };
        app.add_box(
            Pos2::new(40.0, 60.0),
            "Welcome!\n\n- Drag a box by its title bar to move it.\n- Click inside a box to edit its text.\n- Click a box to bring it to the front.\n- Everything stays beneath/right of the (0, 0) origin.\n  Drag a box past it and the others get pushed down/right.",
        );
        app.add_box(
            Pos2::new(340.0, 120.0),
            "Drag me around.\n\nThis is a plain text box.\nAdd more with the button above.",
        );
        app.add_box(
            Pos2::new(140.0, 320.0),
            "HAVE example\nsku, qty, price\nA-100, 4, 12.50\nB-205, 2, 30.00",
        );
        app
    }
}

impl CanvasApp {
    fn add_box(&mut self, pos: Pos2, text: &str) {
        let id = self.next_id;
        self.next_id += 1;
        self.boxes.push(TextBox {
            id,
            pos,
            text: text.to_owned(),
        });
    }

    fn add_box_at_cascade(&mut self) {
        // Offset each new box so they don't all land on top of each other.
        let n = self.boxes.len() as f32;
        let offset = (n % 8.0) * 28.0;
        self.add_box(
            Pos2::new(80.0 + offset, 80.0 + offset),
            "New text box\n\nEdit me...",
        );
    }
}

impl eframe::App for CanvasApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // --- Toolbar -----------------------------------------------------
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("+ Add text box").clicked() {
                    self.add_box_at_cascade();
                }
                ui.separator();
                ui.label("Drag a box's title bar to move it. Boxes stay beneath/right of (0, 0) — pushing one past the origin shoves the others down/right.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("{} box(es)", self.boxes.len()));
                });
            });
        });

        // --- Canvas ------------------------------------------------------
        egui::CentralPanel::default().show(ctx, |ui| {
            // Faint dot grid anchored at the (0, 0) origin, so the panel
            // reads as a canvas: every box lives beneath and to the right
            // of the origin (pos >= origin on both axes).
            let rect = ui.available_rect_before_wrap();
            let painter = ui.painter_at(rect);
            let origin = rect.min + Vec2::new(20.0, 20.0);
            let spacing = 24.0;
            let mut x = origin.x;
            while x < rect.max.x {
                let mut y = origin.y;
                while y < rect.max.y {
                    painter.circle_filled(Pos2::new(x, y), 1.0, Color32::from_gray(70));
                    y += spacing;
                }
                x += spacing;
            }

            // Axes out of the origin, plus a marker and label for (0, 0).
            let axis = Stroke::new(1.0, Color32::from_gray(90));
            painter.line_segment([origin, Pos2::new(rect.max.x, origin.y)], axis);
            painter.line_segment([origin, Pos2::new(origin.x, rect.max.y)], axis);
            let accent = Color32::from_rgb(120, 180, 255);
            painter.circle_filled(origin, 3.5, accent);
            painter.circle_stroke(origin, 6.0, Stroke::new(1.0, accent));
            painter.text(
                origin + Vec2::new(10.0, 10.0),
                Align2::LEFT_TOP,
                "(0, 0)",
                FontId::proportional(11.0),
                Color32::from_gray(170),
            );

            let mut to_delete: Option<u64> = None;
            let mut bring_to_front: Option<u64> = None;

            for i in 0..self.boxes.len() {
                let id = self.boxes[i].id;
                let mut drag_delta = Vec2::ZERO;
                let mut interacted = false;

                egui::Area::new(egui::Id::new(format!("textbox-{id}")))
                    .fixed_pos(self.boxes[i].pos)
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(Color32::from_gray(38))
                            .stroke(Stroke::new(1.0, Color32::from_gray(110)))
                            .inner_margin(egui::Margin::same(8.0))
                            .show(ui, |ui| {
                                ui.set_min_width(220.0);

                                // Title bar: this is the drag handle.
                                ui.horizontal(|ui| {
                                    let (header_rect, response) = ui
                                        .allocate_exact_size(Vec2::new(186.0, 18.0), Sense::drag());
                                    ui.painter().text(
                                        Pos2::new(header_rect.min.x + 2.0, header_rect.center().y),
                                        Align2::LEFT_CENTER,
                                        "⠿  Text box",
                                        FontId::proportional(13.0),
                                        Color32::from_gray(200),
                                    );
                                    if response.dragged() {
                                        drag_delta = response.drag_delta();
                                        interacted = true;
                                    }
                                    if ui.small_button("×").clicked() {
                                        to_delete = Some(id);
                                    }
                                });

                                ui.separator();

                                let edit = ui.add(
                                    egui::TextEdit::multiline(&mut self.boxes[i].text)
                                        .desired_width(220.0)
                                        .desired_rows(4)
                                        .hint_text("Type here..."),
                                );
                                if edit.has_focus() || edit.clicked() {
                                    interacted = true;
                                }
                            });
                    });

                if drag_delta != Vec2::ZERO {
                    // Boxes must stay beneath and to the right of the
                    // origin. If this drag would take the box above/left
                    // of (0, 0), pin it at the origin edge and push every
                    // *other* box down/right by the overflow instead.
                    let desired = self.boxes[i].pos + drag_delta;
                    let overflow = Vec2::new(
                        (origin.x - desired.x).max(0.0),
                        (origin.y - desired.y).max(0.0),
                    );
                    self.boxes[i].pos = Pos2::new(desired.x.max(origin.x), desired.y.max(origin.y));
                    if overflow != Vec2::ZERO {
                        for (j, other) in self.boxes.iter_mut().enumerate() {
                            if j != i {
                                other.pos += overflow;
                            }
                        }
                    }
                }
                if interacted {
                    bring_to_front = Some(id);
                }
            }

            if let Some(id) = to_delete {
                self.boxes.retain(|b| b.id != id);
            }
            if let Some(id) = bring_to_front
                && let Some(idx) = self.boxes.iter().position(|b| b.id == id)
            {
                let b = self.boxes.remove(idx);
                self.boxes.push(b);
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 600.0])
            .with_min_inner_size([400.0, 300.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Canvas Text Boxes",
        options,
        Box::new(|_cc| Ok(Box::new(CanvasApp::default()))),
    )
}
