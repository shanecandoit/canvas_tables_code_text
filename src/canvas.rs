//! The spatial canvas: camera (pan + zoom), world→screen transforms, the
//! dot-grid/origin backdrop, and the movable/resizable text boxes.
//!
//! Panning model (as in Excalidraw): boxes live in unbounded *world*
//! coordinates (`(0, 0)` is the origin; everything is beneath/right of
//! it). The camera has an offset and zoom. Pan gestures change the offset;
//! zoom gestures change the zoom factor. World data never moves.
//!
//! Rendering emits `Msg`s; it never mutates the model.

use egui::{
    Align, Align2, Color32, CursorIcon, FontId, Key, Layout, PointerButton, Pos2, Rect, RichText,
    Sense, Stroke, Vec2,
};

use crate::app::{Badge, BlockContent, CanvasBlock, Msg, RenderSnapshot, RunState, Tone};
use crate::cas::BlockKind;

const INPUT_ARROW: Color32 = Color32::from_rgb(120, 160, 210);
const OUTPUT_ARROW: Color32 = Color32::from_rgb(110, 190, 140);
const OK_COLOR: Color32 = Color32::from_rgb(110, 190, 140);
const ERROR_COLOR: Color32 = Color32::from_rgb(235, 110, 100);
const WARN_COLOR: Color32 = Color32::from_rgb(230, 180, 80);
/// Height of a Code block's Run / Inputs / Snippets row.
const CODE_FOOTER_HEIGHT: f32 = 28.0;
/// Extra height for the error panel under a failed run.
const ERROR_PANEL_HEIGHT: f32 = 84.0;
/// Height of one line of a Code block's input strip.
const INPUT_STRIP_LINE: f32 = 17.0;

/// The color for a status tone chosen by Lua.
/// The coloured left edge that says what a block is, without a word.
pub(crate) fn role_color(block: &CanvasBlock) -> Color32 {
    if block.edit_mode {
        return Color32::from_rgb(120, 180, 255);
    }
    match (block.kind, &block.role) {
        (BlockKind::Text, _) => Color32::from_gray(120),
        (BlockKind::Code, _) => Color32::from_rgb(230, 180, 80),
        (BlockKind::Table, crate::manifest::BlockRole::Have) => Color32::from_rgb(120, 160, 210),
        (BlockKind::Table, crate::manifest::BlockRole::Want) => Color32::from_rgb(110, 190, 140),
        (BlockKind::Table, crate::manifest::BlockRole::Derived) => Color32::from_rgb(170, 140, 210),
        (BlockKind::Table, _) => Color32::from_gray(110),
    }
}

fn tone_color(tone: Tone) -> Color32 {
    match tone {
        Tone::Muted => Color32::from_gray(140),
        Tone::Busy => Color32::from_gray(210),
        Tone::Ok => OK_COLOR,
        Tone::Warn => WARN_COLOR,
        Tone::Error => ERROR_COLOR,
    }
}

/// Camera with offset and zoom. World `(0, 0)` maps to
/// `canvas_min + offset` at zoom 1.0.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Camera {
    pub zoom: f32,
    pub offset: Vec2,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            offset: Vec2::new(20.0, 20.0),
            zoom: 1.0,
        }
    }
}

impl Camera {
    pub fn pan_by(&mut self, delta: Vec2) {
        self.offset += delta;
    }

    pub fn zoom_by(&mut self, _factor: f32, _center_screen: Pos2, _canvas_min: Pos2) {
        // Zoom disabled
    }

    pub fn origin_screen(&self, canvas_min: Pos2) -> Pos2 {
        canvas_min + self.offset
    }

    pub fn world_to_screen(&self, canvas_min: Pos2, world: Pos2) -> Pos2 {
        self.origin_screen(canvas_min) + (world.to_vec2() * self.zoom)
    }

    pub fn screen_to_world(&self, canvas_min: Pos2, screen: Pos2) -> Pos2 {
        let v = (screen - self.origin_screen(canvas_min)) / self.zoom;
        Pos2::new(v.x, v.y)
    }

    pub fn effective(&self, extra: Vec2) -> Camera {
        Camera {
            offset: self.offset + extra,
            zoom: self.zoom,
        }
    }
}

/// Draw the canvas in `rect`. Blocks are windows on the Middle layer, under
/// the toolbar and the UI scale controls, so they slide beneath them.
pub fn render(ui: &mut egui::Ui, rect: Rect, model: &RenderSnapshot, msgs: &mut Vec<Msg>) {
    // --- Pan gestures ----------------------------------------------------
    let (mut pan_delta, panning, space_down) = ui.ctx().input(|i| {
        let middle_down = i.pointer.button_down(PointerButton::Middle);
        let space = i.key_down(Key::Space);
        let panning = middle_down || (space && i.pointer.primary_down());
        let mut delta = if panning {
            i.pointer.delta()
        } else {
            Vec2::ZERO
        };
        if i.pointer.hover_pos().is_some_and(|p| rect.contains(p)) {
            delta += i.smooth_scroll_delta;
        }
        (delta, panning, space)
    });

    // --- Zoom gestures ---------------------------------------------------
    // Zoom disabled - no operation

    let origin = model.camera.origin_screen(rect.min);
    let origin_response = ui.interact(
        Rect::from_center_size(origin, Vec2::splat(20.0)),
        egui::Id::new("canvas-origin-handle"),
        Sense::drag(),
    );
    let origin_drag = origin_response.dragged() && !panning;
    if origin_drag {
        pan_delta += ui.ctx().input(|input| input.pointer.delta());
    }

    if panning || origin_drag {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if origin_response.hovered() || space_down {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    if pan_delta != Vec2::ZERO {
        msgs.push(Msg::PanBy(pan_delta));
    }

    let camera = model.camera.effective(pan_delta);
    let suppress_block_drag = panning || origin_drag;

    let painter = ui.painter_at(rect);
    draw_grid_and_origin(&painter, &rect, &camera);
    // Example frames sit behind every block and arrow; the painter does the
    // body and the title bar gets an Area so its delete button can click.
    draw_example_frames(ui, &painter, rect, &camera, model, msgs);
    // Arrows go on the canvas layer, under the block windows.
    draw_arrows(&painter, rect, &camera, model);

    // --- Boxes -----------------------------------------------------------
    for b in &model.blocks {
        if b.hidden {
            continue;
        }
        let mut interacted = false;

        let screen_pos = camera.world_to_screen(rect.min, b.pos);
        let screen_size = Vec2::new(b.size.x * camera.zoom, b.size.y * camera.zoom);

        if camera.zoom < 0.65 && !b.edit_mode {
            egui::Area::new(egui::Id::new(("compact-block", b.id)))
                .fixed_pos(screen_pos)
                .constrain(false)
                .order(egui::Order::Middle)
                .show(ui.ctx(), |ui| {
                    let (card, response) = ui.allocate_exact_size(screen_size, Sense::click());
                    ui.painter().rect_filled(card, 3.0, Color32::from_gray(42));
                    ui.painter().rect_stroke(
                        card,
                        3.0,
                        Stroke::new(1.0_f32, Color32::from_gray(110)),
                    );
                    ui.painter().with_clip_rect(card).text(
                        card.min + Vec2::splat(4.0),
                        Align2::LEFT_TOP,
                        &b.label,
                        FontId::proportional(10.0),
                        Color32::from_gray(220),
                    );
                    if response
                        .on_hover_text("Click to focus this block at full size")
                        .clicked()
                    {
                        msgs.push(Msg::FocusBlock {
                            id: b.id,
                            width: rect.width(),
                            height: rect.height(),
                        });
                    }
                });
            continue;
        }

        let hovered = ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|p| Rect::from_min_size(screen_pos, screen_size).contains(p));
        egui::Area::new(egui::Id::new(format!("block-{}", b.id)))
            .fixed_pos(screen_pos)
            .constrain(false)
            .order(egui::Order::Middle)
            .show(ui.ctx(), |ui| {
                let selected = model.selection.contains(&b.id);
                let frame_color = if b.edit_mode {
                    Color32::from_rgb(120, 180, 255)
                } else if selected {
                    Color32::from_rgb(160, 200, 250)
                } else {
                    Color32::from_gray(110)
                };
                let card = egui::Frame::none()
                    .fill(Color32::from_gray(38))
                    .stroke(Stroke::new(1.0_f32, frame_color))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        let content_size = Vec2::new(
                            (screen_size.x - 16.0).max(84.0),
                            (screen_size.y - 16.0).max(84.0),
                        );
                        ui.set_width(content_size.x);
                        ui.set_height(content_size.y);
                        let content_rect = Rect::from_min_size(ui.max_rect().min, content_size);

                        // Title bar with drag handle and block type.
                        ui.horizontal(|ui| {
                            // Calm header: the grip, the role word and the two
                            // buttons only show in technical mode or on hover
                            // (editing keeps its buttons so Commit is reachable).
                            let show_controls = hovered || b.edit_mode;
                            let show_role = !b.role_choices.is_empty() && model.technical;
                            let buttons_width = if show_role { 128.0 } else { 64.0 };
                            let header_width = (content_size.x - buttons_width).max(0.0);
                            let (header_rect, response) = ui.allocate_exact_size(
                                Vec2::new(header_width, 18.0),
                                Sense::click_and_drag(),
                            );
                            if show_controls {
                                // Six-dot grip.
                                let dot = Color32::from_gray(150);
                                let grip_x = header_rect.min.x + 3.0;
                                let grip_y = header_rect.center().y;
                                for dx in [0.0_f32, 5.0] {
                                    for dy in [-4.5_f32, 0.0, 4.5] {
                                        ui.painter().circle_filled(
                                            Pos2::new(grip_x + dx, grip_y + dy),
                                            1.4,
                                            dot,
                                        );
                                    }
                                }
                            }
                            let title_left = if show_controls {
                                header_rect.min.x + 16.0
                            } else {
                                header_rect.min.x + 2.0
                            };
                            let mut label_clip = header_rect;
                            if let Some(badge) = &b.badge {
                                let color = tone_color(badge.tone);
                                let galley = ui.painter().layout_no_wrap(
                                    badge.text.clone(),
                                    FontId::proportional(11.0),
                                    color,
                                );
                                let badge_rect = Rect::from_min_size(
                                    Pos2::new(
                                        header_rect.max.x - galley.size().x - 6.0,
                                        header_rect.center().y - galley.size().y * 0.5,
                                    ),
                                    galley.size(),
                                );
                                ui.painter().rect_stroke(
                                    badge_rect.expand2(Vec2::new(4.0, 1.0)),
                                    3.0,
                                    Stroke::new(1.0_f32, color),
                                );
                                ui.painter().galley(badge_rect.min, galley, color);
                                label_clip.max.x = badge_rect.min.x - 10.0;
                                let sense = if b.diff_action.is_some() {
                                    Sense::click()
                                } else {
                                    Sense::hover()
                                };
                                let badge = ui
                                    .interact(badge_rect, egui::Id::new(("badge", b.id)), sense)
                                    .on_hover_text(badge.hint.as_deref().unwrap_or(&badge.text));
                                if badge.clicked() {
                                    msgs.push(b.open_comparison());
                                }
                            }
                            ui.painter().with_clip_rect(label_clip).text(
                                Pos2::new(title_left, header_rect.center().y),
                                Align2::LEFT_CENTER,
                                &b.label,
                                FontId::proportional(13.0),
                                Color32::from_gray(230),
                            );
                            // In simple mode the hovers show the technical
                            // header; in technical mode it is already visible.
                            let response = if !b.detail.is_empty() && b.detail != b.label {
                                response.on_hover_text(&b.detail)
                            } else {
                                response
                            };
                            if response.clicked() {
                                let toggle = ui.ctx().input(|input| {
                                    input.modifiers.shift || input.modifiers.command
                                });
                                msgs.push(Msg::SelectBlock { id: b.id, toggle });
                            }
                            if response.dragged() {
                                interacted = true;
                                if !suppress_block_drag {
                                    let screen_delta =
                                        ui.ctx().input(|input| input.pointer.delta());
                                    let world_delta = screen_delta / camera.zoom;
                                    msgs.push(Msg::DragBlock {
                                        id: b.id,
                                        delta: world_delta,
                                    });
                                }
                            }
                            if show_role {
                                render_role_picker(ui, b, msgs);
                            }
                            ui.scope(|ui| {
                                ui.set_opacity(if show_controls { 1.0 } else { 0.3 });
                                if ui
                                    .small_button("×")
                                    .on_hover_text("Delete block…")
                                    .clicked()
                                {
                                    msgs.push(Msg::RequestDelete(b.id));
                                }
                                if ui
                                    .small_button(if b.edit_mode { "✓" } else { "✏" })
                                    .on_hover_text(if b.edit_mode {
                                        "Commit changes (Ctrl+Enter)"
                                    } else {
                                        "Edit block"
                                    })
                                    .clicked()
                                {
                                    if b.edit_mode {
                                        msgs.push(Msg::CommitEdit(b.id));
                                    } else {
                                        msgs.push(Msg::BeginEdit(b.id));
                                    }
                                }
                            });
                        });

                        ui.separator();

                        // The input strip, then the text edit area.
                        let footer_height = if b.kind == BlockKind::Code {
                            code_footer_height(b)
                        } else {
                            0.0
                        };
                        for line in &b.input_strip {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(line)
                                        .monospace()
                                        .size(11.0)
                                        .color(Color32::from_gray(150)),
                                )
                                .truncate(),
                            );
                        }
                        let strip_height = b.input_strip.len() as f32 * INPUT_STRIP_LINE;
                        let edit_height =
                            (content_size.y - 60.0 - footer_height - strip_height).max(24.0);
                        let content = if b.edit_mode {
                            b.draft.as_ref().unwrap_or(&b.content)
                        } else {
                            &b.content
                        };
                        render_block_content(
                            ui,
                            b,
                            content,
                            b.edit_mode,
                            Vec2::new(content_size.x, edit_height),
                            msgs,
                        );
                        if b.kind == BlockKind::Code {
                            render_code_footer(ui, model, b, msgs);
                        }

                        // Overlay the resize target at the fixed lower-right
                        // corner so its position does not depend on content height.
                        let resize_rect = Rect::from_min_size(
                            content_rect.max - Vec2::splat(16.0),
                            Vec2::splat(16.0),
                        );
                        let resize_response = ui.interact(
                            resize_rect,
                            egui::Id::new(("block-resize", b.id)),
                            Sense::drag(),
                        );
                        let grip = Color32::from_gray(150);
                        for length in [8.0, 5.0, 2.0] {
                            let bottom_right = resize_rect.max - Vec2::splat(3.0);
                            ui.painter().line_segment(
                                [
                                    Pos2::new(bottom_right.x - length, bottom_right.y),
                                    Pos2::new(bottom_right.x, bottom_right.y - length),
                                ],
                                Stroke::new(1.0_f32, grip),
                            );
                        }
                        if resize_response.dragged() {
                            interacted = true;
                            let screen_delta = ui.ctx().input(|input| input.pointer.delta());
                            let world_delta = screen_delta / camera.zoom;
                            let new_size =
                                Vec2::new(b.size.x + world_delta.x, b.size.y + world_delta.y);
                            msgs.push(Msg::ResizeBlock { id: b.id, new_size });
                        }

                        // Handle keyboard in edit mode. Ctrl+Shift+Enter
                        // commits and runs; Lua refuses the run if the
                        // commit fails, because the block is still editing.
                        if b.edit_mode {
                            ui.ctx().input(|i| {
                                if i.modifiers.ctrl && i.key_pressed(Key::Enter) {
                                    msgs.push(Msg::CommitEdit(b.id));
                                    if i.modifiers.shift && b.kind == BlockKind::Code {
                                        msgs.push(Msg::RunCode(b.id));
                                    }
                                }
                                if i.key_pressed(Key::Escape) {
                                    msgs.push(Msg::DiscardEdit(b.id));
                                }
                            });
                            interacted = true;
                        }
                    })
                    .response
                    .rect;
                // The role's coloured left edge, words only in technical mode.
                let edge = Rect::from_min_size(
                    card.min + Vec2::new(0.0, 3.0),
                    Vec2::new(3.0, (card.height() - 6.0).max(0.0)),
                );
                ui.painter().rect_filled(edge, 1.0, role_color(b));
            });

        if interacted {
            msgs.push(Msg::BringToFront(b.id));
        }
    }

    draw_offscreen_indicators(&painter, rect, &camera, &model.blocks);
}

pub(crate) fn code_footer_height(block: &CanvasBlock) -> f32 {
    let has_error = block.run.as_ref().is_some_and(|run| run.message.is_some());
    if has_error {
        CODE_FOOTER_HEIGHT + ERROR_PANEL_HEIGHT
    } else {
        CODE_FOOTER_HEIGHT
    }
}

/// Run button, Inputs and Snippets menus and the run status under a Code
/// block, then the error panel when the last run failed.
pub(crate) fn render_code_footer(
    ui: &mut egui::Ui,
    model: &RenderSnapshot,
    block: &CanvasBlock,
    msgs: &mut Vec<Msg>,
) {
    ui.horizontal(|ui| {
        let run = ui
            .add_enabled(block.run_enabled, egui::Button::new("▶ Run").small())
            .on_hover_text(&block.run_hint)
            .on_disabled_hover_text(&block.run_hint);
        if run.clicked() {
            msgs.push(Msg::RunCode(block.id));
        }
        ui.menu_button("Inputs", |ui| render_inputs_menu(ui, block, msgs))
            .response
            .on_hover_text(&block.inputs_hint);
        ui.menu_button("Snippets", |ui| {
            render_snippets_menu(ui, model, block, msgs)
        })
        .response
        .on_hover_text("Replace the code with a starter program for the connected tables");
        if let Some(run) = &block.run {
            render_run_status(ui, run);
        }
    });
    if let Some(message) = block.run.as_ref().and_then(|run| run.message.as_ref()) {
        egui::ScrollArea::both()
            .id_salt(("run-error", block.id))
            .max_height(ERROR_PANEL_HEIGHT - 8.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(message)
                            .monospace()
                            .size(11.0)
                            .color(ERROR_COLOR),
                    )
                    .wrap(),
                );
            });
    }
}

/// The status text Lua wrote, in its tone's color, cut to fit the row.
pub(crate) fn render_run_status(ui: &mut egui::Ui, run: &RunState) {
    if run.tone == Tone::Busy {
        ui.spinner();
    }
    let status = ui.add(
        egui::Label::new(
            RichText::new(&run.label)
                .small()
                .color(tone_color(run.tone)),
        )
        .truncate(),
    );
    if let Some(hint) = &run.hint {
        status.on_hover_text(hint);
    }
}

/// The header's role picker for tables. Lua lists the roles, marks the
/// current one and explains each; Rust only draws the menu.
pub(crate) fn render_role_picker(ui: &mut egui::Ui, block: &CanvasBlock, msgs: &mut Vec<Msg>) {
    let current = block
        .role_choices
        .iter()
        .find(|choice| choice.checked)
        .map(|choice| choice.role.as_str())
        .unwrap_or("role");
    ui.menu_button(RichText::new(current).small(), |ui| {
        for choice in &block.role_choices {
            if ui
                .selectable_label(choice.checked, choice.label.as_str())
                .on_hover_text(choice.hint.as_str())
                .clicked()
            {
                msgs.push(Msg::SetRole {
                    id: block.id,
                    role: choice.role.clone(),
                });
                ui.close_menu();
            }
        }
    })
    .response
    .on_hover_text("What this table means: have, want, input or note. Runs set derived.");
}

/// Tick tables to feed them to the Code block as `inputs.<binding>`. Lua
/// lists the choices and says which are connected or unavailable.
pub(crate) fn render_inputs_menu(ui: &mut egui::Ui, block: &CanvasBlock, msgs: &mut Vec<Msg>) {
    if block.input_choices.is_empty() {
        ui.label("Add a Table block to use as an input.");
        return;
    }
    for choice in &block.input_choices {
        let mut checked = choice.checked;
        let response = ui.add_enabled(
            choice.enabled,
            egui::Checkbox::new(&mut checked, choice.label.as_str()),
        );
        if response.changed() {
            msgs.push(Msg::ToggleInput {
                code_id: block.id,
                table_id: choice.table_id,
            });
        }
    }
}

/// Starter programs; Lua writes the chosen one into the draft.
pub(crate) fn render_snippets_menu(
    ui: &mut egui::Ui,
    model: &RenderSnapshot,
    block: &CanvasBlock,
    msgs: &mut Vec<Msg>,
) {
    for snippet in &model.snippets {
        if ui
            .button(snippet.name.as_str())
            .on_hover_text(snippet.hint.as_str())
            .clicked()
        {
            msgs.push(Msg::InsertSnippet {
                code_id: block.id,
                snippet: snippet.id.clone(),
            });
            ui.close_menu();
        }
    }
}

pub(crate) fn render_block_content(
    ui: &mut egui::Ui,
    block: &CanvasBlock,
    content: &BlockContent,
    edit_mode: bool,
    size: Vec2,
    msgs: &mut Vec<Msg>,
) {
    match content {
        BlockContent::Text(text) | BlockContent::Code(text) => {
            let is_code = matches!(content, BlockContent::Code(_));
            if let Some(value) = render_text_or_code(ui, text, is_code, edit_mode, size) {
                let content = if is_code {
                    BlockContent::Code(value)
                } else {
                    BlockContent::Text(value)
                };
                msgs.push(Msg::SetDraft {
                    id: block.id,
                    content,
                });
            }
        }
        BlockContent::Table(table) => {
            render_table(ui, block, table, edit_mode, size.y, table.rows.len(), msgs);
        }
    }
}

pub(crate) fn render_table(
    ui: &mut egui::Ui,
    block: &CanvasBlock,
    table: &crate::app::TableData,
    edit_mode: bool,
    height: f32,
    row_count: usize,
    msgs: &mut Vec<Msg>,
) {
    if edit_mode {
        ui.horizontal(|ui| {
            if ui.small_button("+ row").clicked() {
                msgs.push(Msg::AddTableRow(block.id));
            }
            if ui.small_button("+ column").clicked() {
                msgs.push(Msg::AddTableColumn(block.id));
            }
        });
    }
    if !edit_mode
        && table.columns.is_empty()
        && let Some(hint) = &block.empty_hint
    {
        ui.label(RichText::new(hint).weak());
    }
    let marks = block.diff_marks.as_ref().filter(|_| !edit_mode);
    if let Some(caption) = marks.and_then(|marks| marks.caption.as_deref()) {
        ui.label(RichText::new(caption).small().color(WARN_COLOR));
    }
    // Only visible rows get widgets; cell messages carry small deltas
    // back to the Lua-owned draft instead of copying the whole table.
    egui::ScrollArea::both()
        .id_salt(("table-scroll", block.id))
        .max_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, 22.0, row_count + 1, |ui, rows| {
            egui::Grid::new(("table-grid", block.id))
                .striped(false)
                .min_col_width(104.0)
                .show(ui, |ui| {
                    for row_index in rows {
                        if row_index == 0 {
                            for (column_index, column) in table.columns.iter().enumerate() {
                                if edit_mode {
                                    let mut value = column.clone();
                                    let changed = ui
                                        .push_id(("header", column_index), |ui| {
                                            ui.add_sized(
                                                [104.0, 22.0],
                                                egui::TextEdit::singleline(&mut value),
                                            )
                                            .changed()
                                        })
                                        .inner;
                                    if changed {
                                        msgs.push(Msg::RenameTableColumn {
                                            id: block.id,
                                            column: column_index,
                                            value,
                                        });
                                    }
                                } else {
                                    aligned_cell(
                                        ui,
                                        RichText::new(column).strong(),
                                        block
                                            .numeric_columns
                                            .get(column_index)
                                            .copied()
                                            .unwrap_or(false),
                                        marks.and_then(|marks| marks.column(column_index)),
                                        false,
                                        false,
                                    );
                                }
                            }
                        } else if let Some(row) = table.rows.get(row_index - 1) {
                            let cell_marks =
                                marks.map_or(&[][..], |marks| marks.row_cells(row_index - 1));
                            let row_mark = marks.and_then(|marks| marks.row(row_index - 1));
                            for column_index in 0..table.columns.len() {
                                let cell = row.get(column_index).map(String::as_str).unwrap_or("");
                                if edit_mode {
                                    let mut value = cell.to_owned();
                                    let changed = ui
                                        .push_id(("cell", row_index - 1, column_index), |ui| {
                                            ui.add_sized(
                                                [104.0, 22.0],
                                                egui::TextEdit::singleline(&mut value),
                                            )
                                            .changed()
                                        })
                                        .inner;
                                    if changed {
                                        msgs.push(Msg::SetTableCell {
                                            id: block.id,
                                            row: row_index - 1,
                                            column: column_index,
                                            value,
                                        });
                                    }
                                } else {
                                    let badge = cell_marks
                                        .iter()
                                        .find(|mark| mark.column == column_index)
                                        .map(|mark| &mark.badge)
                                        .or(row_mark)
                                        .or_else(|| {
                                            marks.and_then(|marks| marks.column(column_index))
                                        });
                                    aligned_cell(
                                        ui,
                                        RichText::new(cell).monospace(),
                                        block
                                            .numeric_columns
                                            .get(column_index)
                                            .copied()
                                            .unwrap_or(false),
                                        badge,
                                        marks.is_some(),
                                        false,
                                    );
                                }
                            }
                        }
                        ui.end_row();
                    }
                });
        });
}

fn render_text_or_code(
    ui: &mut egui::Ui,
    text: &str,
    is_code: bool,
    edit_mode: bool,
    size: Vec2,
) -> Option<String> {
    if edit_mode {
        let mut value = text.to_owned();
        let mut editor = egui::TextEdit::multiline(&mut value)
            .desired_width(size.x)
            .desired_rows(1);
        if is_code {
            editor = editor.font(egui::TextStyle::Monospace);
        }
        ui.add_sized(size, editor).changed().then_some(value)
    } else {
        egui::ScrollArea::both()
            .max_height(size.y)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if is_code {
                    ui.add(egui::Label::new(RichText::new(text).monospace()).extend());
                } else {
                    ui.add(egui::Label::new(RichText::new(text)).wrap());
                }
            });
        None
    }
}

pub(crate) const TABLE_CELL_WIDTH: f32 = 104.0;
pub(crate) const TABLE_ROW_HEIGHT: f32 = 22.0;

pub(crate) fn aligned_cell(
    ui: &mut egui::Ui,
    text: RichText,
    right: bool,
    mark: Option<&Badge>,
    compared: bool,
    selected: bool,
) {
    let direction = if right {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let brush = ui.painter().clone();
    let background = brush.add(egui::Shape::Noop);
    let response = ui
        .allocate_ui_with_layout(
            Vec2::new(TABLE_CELL_WIDTH, TABLE_ROW_HEIGHT),
            direction,
            |ui| {
                ui.set_width(TABLE_CELL_WIDTH);
                ui.add(egui::Label::new(text).truncate());
            },
        )
        .response;
    if let Some(color) = mark
        .map(|mark| tone_color(mark.tone))
        .or(compared.then_some(OK_COLOR))
    {
        brush.set(
            background,
            egui::Shape::rect_filled(
                response.rect,
                2.0,
                color.gamma_multiply(if mark.is_some() { 0.23 } else { 0.08 }),
            ),
        );
    }
    if selected {
        brush.rect_stroke(
            response.rect,
            2.0,
            Stroke::new(1.0_f32, Color32::LIGHT_BLUE),
        );
    }
    if let Some(mark) = mark {
        response.on_hover_text(&mark.text);
    }
}

/// Route vertically stacked blocks through the gap between them. Edges that
/// skip over a block use a lane outside the stack, so they stay visible.
/// Example frames: a title bar and two lanes (Have | Want) drawn behind
/// their member blocks. Membership and the title text come from Lua; this
/// only draws the frame and a delete button on its title bar.
fn draw_example_frames(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    viewport: Rect,
    camera: &Camera,
    model: &RenderSnapshot,
    msgs: &mut Vec<Msg>,
) {
    const TITLE_HEIGHT: f32 = 26.0;
    let lane_names = ["Have", "Want"];
    for example in &model.examples {
        let pos = camera.world_to_screen(viewport.min, Pos2::new(example.x, example.y));
        let size = Vec2::new(example.width, example.height) * camera.zoom;
        let frame = Rect::from_min_size(pos, size);
        if !frame.intersects(viewport) {
            continue;
        }
        let title_height = TITLE_HEIGHT * camera.zoom;
        painter.rect_filled(frame, 4.0, Color32::from_rgba_unmultiplied(70, 90, 120, 40));
        painter.rect_stroke(
            frame,
            4.0,
            Stroke::new(1.5_f32, Color32::from_rgb(120, 150, 190)),
        );
        // Two lanes split the body: have tables on the left, want on the right.
        let half = frame.width() / 2.0;
        for (index, name) in lane_names.iter().enumerate() {
            let lane = Rect::from_min_size(
                Pos2::new(
                    frame.left() + half * index as f32,
                    frame.top() + title_height,
                ),
                Vec2::new(half, frame.height() - title_height),
            );
            if index == 0 {
                painter.vline(
                    frame.left() + half,
                    frame.top() + title_height..=frame.bottom(),
                    Stroke::new(1.0_f32, Color32::from_rgb(90, 110, 140)),
                );
            }
            painter.text(
                lane.min + Vec2::new(8.0 * camera.zoom, 4.0 * camera.zoom),
                Align2::LEFT_TOP,
                name,
                FontId::proportional(11.0 * camera.zoom),
                Color32::from_rgb(150, 175, 205),
            );
        }
        painter.text(
            frame.min + Vec2::new(10.0 * camera.zoom, 4.0 * camera.zoom),
            Align2::LEFT_TOP,
            &example.label,
            FontId::proportional(13.0 * camera.zoom),
            Color32::from_rgb(210, 220, 235),
        );
        if camera.zoom < 0.5 {
            continue;
        }
        let hint = if example.hints.is_empty() {
            "Example frame. Its tables keep their roles when moved out.".to_owned()
        } else {
            example.hints.join(" · ")
        };
        egui::Area::new(egui::Id::new(("example-header", example.id.as_str())))
            .fixed_pos(frame.min + Vec2::new(0.0, 0.0))
            .constrain(false)
            .order(egui::Order::Background)
            .show(ui.ctx(), |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(frame.width(), title_height),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let title = ui
                            .add(egui::Label::new(&example.label).sense(Sense::click_and_drag()))
                            .on_hover_text(&hint)
                            .on_hover_text("Drag to move the frame with its members");
                        if title.dragged() {
                            let screen_delta = ui.ctx().input(|input| input.pointer.delta());
                            let world_delta = screen_delta / camera.zoom;
                            msgs.push(Msg::MoveExample {
                                example_id: example.id.clone(),
                                delta: world_delta,
                            });
                        }
                        let delete = ui
                            .small_button("Delete frame…")
                            .on_hover_text(&hint)
                            .on_hover_text("Delete this frame; its tables are kept");
                        if delete.clicked() {
                            msgs.push(Msg::DeleteExample {
                                example_id: example.id.clone(),
                            });
                        }
                    },
                );
            });
    }
}

fn draw_arrows(painter: &egui::Painter, viewport: Rect, camera: &Camera, model: &RenderSnapshot) {
    let screen_rect = |block: &CanvasBlock| {
        Rect::from_min_size(
            camera.world_to_screen(viewport.min, block.pos),
            block.size * camera.zoom,
        )
    };
    let visible: Vec<_> = model.blocks.iter().filter(|block| !block.hidden).collect();
    let rightmost = visible
        .iter()
        .map(|block| screen_rect(block).right())
        .fold(f32::NEG_INFINITY, f32::max);
    let leftmost = visible
        .iter()
        .map(|block| screen_rect(block).left())
        .fold(f32::INFINITY, f32::min);
    let mut routes = Vec::new();
    for (index, arrow) in model.arrows.iter().enumerate() {
        let (Some(from), Some(to)) = (
            visible.iter().find(|block| block.id == arrow.from),
            visible.iter().find(|block| block.id == arrow.to),
        ) else {
            continue;
        };
        let a = screen_rect(from);
        let b = screen_rect(to);
        let vertically_separated = a.bottom() <= b.top() || b.bottom() <= a.top();
        let aligned = a.left() < b.right() && b.left() < a.right();
        let (points, vertical) = if vertically_separated && aligned {
            let downward = a.center().y < b.center().y;
            let start = if downward {
                a.center_bottom()
            } else {
                a.center_top()
            };
            let end = if downward {
                b.center_top()
            } else {
                b.center_bottom()
            };
            let upper = start.y.min(end.y);
            let lower = start.y.max(end.y);
            let blocked = visible.iter().any(|other| {
                let r = screen_rect(other);
                other.id != from.id
                    && other.id != to.id
                    && r.bottom() > upper
                    && r.top() < lower
                    && r.left() < start.x.max(end.x)
                    && r.right() > start.x.min(end.x)
            });
            if blocked {
                let use_right = viewport.right() - rightmost >= leftmost - viewport.left();
                let lane = 16.0 + (index % 8) as f32 * 9.0;
                let (x, start, end) = if use_right {
                    (
                        (rightmost + lane).min(viewport.right() - 4.0),
                        a.right_center(),
                        b.right_center(),
                    )
                } else {
                    (
                        (leftmost - lane).max(viewport.left() + 4.0),
                        a.left_center(),
                        b.left_center(),
                    )
                };
                (
                    vec![start, Pos2::new(x, start.y), Pos2::new(x, end.y), end],
                    false,
                )
            } else {
                (vec![start, end], true)
            }
        } else {
            let left_to_right = a.center().x <= b.center().x;
            let start = if left_to_right {
                a.right_center()
            } else {
                a.left_center()
            };
            let end = if left_to_right {
                b.left_center()
            } else {
                b.right_center()
            };
            let bend =
                ((end.x - start.x).abs() * 0.5).max(40.0) * if left_to_right { 1.0 } else { -1.0 };
            let controls = [
                start,
                start + Vec2::new(bend, 0.0),
                end - Vec2::new(bend, 0.0),
                end,
            ];
            let points = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0;
                    let s = 1.0 - t;
                    let value = controls[0].to_vec2() * s * s * s
                        + controls[1].to_vec2() * 3.0 * s * s * t
                        + controls[2].to_vec2() * 3.0 * s * t * t
                        + controls[3].to_vec2() * t * t * t;
                    Pos2::new(value.x, value.y)
                })
                .collect();
            (points, false)
        };
        routes.push((arrow, from.kind == BlockKind::Code, a, b, points, vertical));
    }
    let hovered = painter
        .ctx()
        .pointer_hover_pos()
        .filter(|p| viewport.contains(*p))
        .and_then(|pointer| {
            routes
                .iter()
                .enumerate()
                .filter_map(|(index, (_, _, _, _, points, _))| {
                    let distance = points
                        .windows(2)
                        .map(|line| crate::flow::distance_to_segment(pointer, line[0], line[1]))
                        .fold(f32::INFINITY, f32::min);
                    (distance < 7.0).then_some((index, distance))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(index, _)| index)
        });
    for (index, (arrow, output, a, b, points, vertical)) in routes.iter().enumerate() {
        let active = hovered == Some(index);
        let color = if active {
            Color32::from_rgb(255, 218, 120)
        } else if *output {
            OUTPUT_ARROW
        } else {
            INPUT_ARROW
        };
        painter.add(egui::Shape::line(
            points.clone(),
            Stroke::new(if active { 2.5_f32 } else { 1.5_f32 }, color),
        ));
        let end = *points.last().unwrap();
        let direction = (end - points[points.len() - 2]).normalized();
        let side = Vec2::new(-direction.y, direction.x);
        painter.add(egui::Shape::convex_polygon(
            vec![
                end,
                end - direction * 9.0 + side * 4.5,
                end - direction * 9.0 - side * 4.5,
            ],
            color,
            Stroke::NONE,
        ));
        let middle = if *vertical {
            points[0] + (end - points[0]) * 0.5
        } else {
            points[points.len() / 2]
        };
        let galley =
            painter.layout_no_wrap(arrow.binding.clone(), FontId::proportional(10.0), color);
        let label = Rect::from_center_size(
            middle
                + if *vertical {
                    Vec2::new(galley.size().x * 0.5 + 7.0, 0.0)
                } else {
                    Vec2::ZERO
                },
            galley.size() + Vec2::new(6.0, 2.0),
        );
        // Binding labels only for the hovered arrow; the rest stay quiet.
        if active {
            painter.rect_filled(label, 3.0, Color32::from_gray(27));
            painter.galley(label.min + Vec2::new(3.0, 1.0), galley, color);
        }
        if active {
            let overlay = painter
                .ctx()
                .layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("arrow-highlight"),
                ))
                .with_clip_rect(viewport);
            overlay.rect_stroke(*a, 3.0, Stroke::new(2.0_f32, color));
            overlay.rect_stroke(*b, 3.0, Stroke::new(2.0_f32, color));
            egui::show_tooltip_at_pointer(
                painter.ctx(),
                painter.layer_id(),
                egui::Id::new(("canvas-edge", arrow.id)),
                |ui| {
                    ui.label(format!(
                        "#{} → #{} · {}",
                        arrow.from, arrow.to, arrow.binding
                    ));
                },
            );
        }
    }
}

fn draw_offscreen_indicators(
    painter: &egui::Painter,
    viewport: Rect,
    camera: &Camera,
    blocks: &[CanvasBlock],
) {
    let safe_rect = viewport.shrink(18.0);
    let center = safe_rect.center();
    let color = Color32::from_rgba_unmultiplied(180, 190, 205, 105);
    for block in blocks.iter().filter(|block| !block.hidden) {
        let target = camera.world_to_screen(
            viewport.min,
            block.pos + Vec2::new(block.size.x * 0.5, block.size.y * 0.5),
        );
        if safe_rect.contains(target) {
            continue;
        }
        let delta = target - center;
        if delta.length_sq() <= f32::EPSILON {
            continue;
        }
        let direction = delta.normalized();
        let half = safe_rect.size() * 0.5;
        let distance_x = if direction.x.abs() > f32::EPSILON {
            half.x / direction.x.abs()
        } else {
            f32::INFINITY
        };
        let distance_y = if direction.y.abs() > f32::EPSILON {
            half.y / direction.y.abs()
        } else {
            f32::INFINITY
        };
        let edge = center + direction * distance_x.min(distance_y);
        let perpendicular = Vec2::new(-direction.y, direction.x);
        let base = edge - direction * 10.0;
        painter.line_segment([edge - direction * 22.0, base], Stroke::new(1.0_f32, color));
        painter.add(egui::Shape::convex_polygon(
            vec![edge, base + perpendicular * 4.0, base - perpendicular * 4.0],
            color,
            Stroke::NONE,
        ));
    }
}

fn draw_grid_and_origin(painter: &egui::Painter, rect: &Rect, camera: &Camera) {
    let origin = camera.origin_screen(rect.min);
    // Keep the projected grid sparse when Fit all zooms far out.
    let mut step = 24.0;
    while step * camera.zoom < 16.0 {
        step *= 2.0;
    }
    let screen_step = step * camera.zoom;
    let mut x = rect.min.x - (rect.min.x - origin.x).rem_euclid(screen_step);
    while x < rect.max.x {
        let mut y = rect.min.y - (rect.min.y - origin.y).rem_euclid(screen_step);
        while y < rect.max.y {
            painter.circle_filled(
                Pos2::new(x, y),
                (1.0 * camera.zoom).max(0.5),
                Color32::from_gray(70),
            );
            y += screen_step;
        }
        x += screen_step;
    }

    let axis = Stroke::new(1.0_f32, Color32::from_gray(90));
    painter.line_segment([origin, Pos2::new(rect.max.x, origin.y)], axis);
    painter.line_segment([origin, Pos2::new(origin.x, rect.max.y)], axis);

    let accent = Color32::from_rgb(120, 180, 255);
    painter.circle_filled(origin, 3.5 * camera.zoom, accent);
    painter.circle_stroke(origin, 6.0 * camera.zoom, Stroke::new(1.0_f32, accent));
}
