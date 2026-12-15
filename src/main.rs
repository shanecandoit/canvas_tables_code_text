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
            "Welcome!\n\n- Drag a box by its title bar to move it.\n- Click inside a box to edit its text.\n- Click a box to bring it to the front.",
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
                ui.label("Drag a box's title bar to move it. Click inside to edit.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("{} box(es)", self.boxes.len()));
                });
            });
        });

        // --- Canvas ------------------------------------------------------
        egui::CentralPanel::default().show(ctx, |ui| {
            // Faint dot grid so the panel reads as a canvas.
            let rect = ui.available_rect_before_wrap();
            let painter = ui.painter_at(rect);
            let spacing = 24.0;
            let mut x = rect.min.x + spacing;
            while x < rect.max.x {
                let mut y = rect.min.y + spacing;
                while y < rect.max.y {
                    painter.circle_filled(
                        Pos2::new(x, y),
                        1.0,
                        Color32::from_gray(70),
                    );
                    y += spacing;
                }
                x += spacing;
            }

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
                                    let (header_rect, response) = ui.allocate_exact_size(
                                        Vec2::new(186.0, 18.0),
                                        Sense::drag(),
                                    );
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
                    self.boxes[i].pos += drag_delta;
                }
                if interacted {
                    bring_to_front = Some(id);
                }
            }

            if let Some(id) = to_delete {
                self.boxes.retain(|b| b.id != id);
            }
            if let Some(id) = bring_to_front {
                if let Some(idx) = self.boxes.iter().position(|b| b.id == id) {
                    let b = self.boxes.remove(idx);
                    self.boxes.push(b);
                }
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
