//! The editor.
//!
//! One idea carries the design: the Practical-to-Ethereal path runs the full width of the
//! window, and the whole panel changes colour as you travel along it, from bark and leaf-gold
//! at the practical end to mist and lamp-silver at the ethereal end. Everything else is quiet:
//! flat dials, text buttons, whitespace instead of boxes. Light and dark themes are both drawn
//! from the same wood, by day and by night.

use std::f32::consts::PI;
use std::sync::Arc;

use nih_plug::prelude::*;
use nih_plug_egui::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder,
};
use nih_plug_egui::{create_egui_editor, EguiState};

use crate::presets::{self, Preset};
use crate::{Interval, LothlorienParams};

pub const WIDTH: u32 = 940;
pub const HEIGHT: u32 = 672;

const MARGIN: f32 = 28.0;
const CELL_W: f32 = 104.0;
const SECTION_GAP: f32 = 52.0;

/// One theme. Each has two ends, and the path position blends between them.
struct Theme {
    bg_earth: Color32,
    bg_air: Color32,
    text: Color32,
    muted: Color32,
    accent_earth: Color32,
    accent_air: Color32,
    /// How far lines and raised surfaces sit from the background, toward the text colour.
    line_step: f32,
    lift_step: f32,
}

/// The wood at night: bark-brown dusk to blue mist, leaf-gold to lamp-silver.
const DARK: Theme = Theme {
    bg_earth: Color32::from_rgb(0x24, 0x1e, 0x15),
    bg_air: Color32::from_rgb(0x15, 0x20, 0x26),
    text: Color32::from_rgb(0xee, 0xe7, 0xd6),
    muted: Color32::from_rgb(0xad, 0xa5, 0x93),
    accent_earth: Color32::from_rgb(0xdc, 0xa8, 0x47),
    accent_air: Color32::from_rgb(0xa6, 0xcf, 0xdf),
    line_step: 0.2,
    lift_step: 0.07,
};

/// The wood by day: lichen grey to pale mist, bronze to river-teal.
const LIGHT: Theme = Theme {
    bg_earth: Color32::from_rgb(0xdd, 0xd8, 0xc6),
    bg_air: Color32::from_rgb(0xd2, 0xdd, 0xe0),
    text: Color32::from_rgb(0x21, 0x25, 0x1d),
    muted: Color32::from_rgb(0x52, 0x57, 0x4a),
    accent_earth: Color32::from_rgb(0x82, 0x52, 0x0c),
    accent_air: Color32::from_rgb(0x1f, 0x5f, 0x74),
    line_step: 0.26,
    lift_step: 0.08,
};

/// The colours in force this frame, after blending along the path.
#[derive(Clone, Copy)]
struct Look {
    bg: Color32,
    lift: Color32,
    line: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()))
}

impl Theme {
    fn look(&self, air: f32) -> Look {
        let bg = mix(self.bg_earth, self.bg_air, air);
        Look {
            bg,
            lift: mix(bg, self.text, self.lift_step),
            line: mix(bg, self.text, self.line_step),
            text: self.text,
            muted: self.muted,
            accent: mix(self.accent_earth, self.accent_air, air),
        }
    }
}

struct EditorState {
    save_name: String,
    user_presets: Vec<Preset>,
    status: String,
}

pub fn create(params: Arc<LothlorienParams>) -> Option<Box<dyn Editor>> {
    let egui_state: Arc<EguiState> = params.editor_state.clone();
    let state = EditorState {
        save_name: String::new(),
        user_presets: presets::load_user(),
        status: String::new(),
    };

    create_egui_editor(
        egui_state,
        state,
        |ctx, _| install_fonts(ctx),
        move |ctx, setter, state| {
            let dark = params.dark_theme.read().map(|d| *d).unwrap_or(true);
            let theme = if dark { &DARK } else { &LIGHT };
            let look = theme.look(params.ethereal.unmodulated_normalized_value());
            apply_visuals(ctx, &look, dark);

            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(look.bg))
                .show(ctx, |ui| draw(ui, &params, setter, state, &look, dark));
        },
    )
}

/// Use Bahnschrift, the DIN-style face that ships with Windows, when it is there: it reads like
/// lettering on an instrument rather than a web page. Elsewhere egui's own face is the fallback.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| String::from("C:\\Windows"));
    if let Ok(bytes) = std::fs::read(format!("{windir}\\Fonts\\bahnschrift.ttf")) {
        fonts
            .font_data
            .insert("panel".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "panel".to_owned());
    }
    ctx.set_fonts(fonts);
    ctx.style_mut(|style| {
        for (text_style, size) in [
            (egui::TextStyle::Body, 14.0),
            (egui::TextStyle::Button, 14.0),
            (egui::TextStyle::Small, 12.0),
        ] {
            style.text_styles.insert(text_style, FontId::proportional(size));
        }
        style.spacing.button_padding = vec2(10.0, 6.0);
        style.spacing.interact_size.y = 30.0;
    });
}

/// Colours for the stock egui widgets (the two menus and the name field).
fn apply_visuals(ctx: &egui::Context, look: &Look, dark: bool) {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = look.bg;
    v.window_fill = look.lift;
    v.window_stroke = stroke(1.0, look.line);
    v.extreme_bg_color = look.lift;
    v.popup_shadow = egui::epaint::Shadow::NONE;
    v.selection.bg_fill = look.accent;
    v.selection.stroke = stroke(1.0, look.bg);
    v.text_cursor.stroke = stroke(2.0, look.accent);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.bg_fill = look.lift;
        w.weak_bg_fill = look.lift;
        w.bg_stroke = stroke(1.0, look.line);
        w.fg_stroke = stroke(1.0, look.text);
        w.expansion = 0.0;
    }
    v.widgets.hovered.bg_stroke = stroke(1.0, look.text);
    v.widgets.active.bg_stroke = stroke(1.0, look.accent);
    v.widgets.open.bg_stroke = stroke(1.0, look.accent);
    ctx.set_visuals(v);
}

fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

fn label(ui: &Ui, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    ui.painter().text(pos, align, text, FontId::proportional(size), color);
}

/// A plain text button. `on` draws it as the selected / engaged state.
fn text_button(ui: &mut Ui, rect: Rect, text: &str, on: bool, look: &Look) -> bool {
    let resp = ui.interact(rect, ui.id().with(("button", text)), Sense::click());
    let (fill, ink, edge) = if on {
        (look.accent, look.bg, look.accent)
    } else if resp.is_pointer_button_down_on() {
        (look.line, look.text, look.text)
    } else if resp.hovered() {
        (look.lift, look.text, look.text)
    } else {
        (look.lift, look.text, look.line)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, fill);
    painter.rect_stroke(rect, 3.0, stroke(1.0, edge), egui::StrokeKind::Inside);
    label(ui, rect.center(), Align2::CENTER_CENTER, text, 14.0, ink);
    resp.clicked()
}

fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let steps = (((to - from).abs() / (PI * 2.0)) * 64.0).ceil().max(2.0) as usize;
    (0..=steps)
        .map(|i| {
            let a = from + (to - from) * i as f32 / steps as f32;
            pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect()
}

/// A flat dial: drag up or down, Shift for fine steps, double-click for the default.
fn dial<P: Param>(ui: &mut Ui, cell: Rect, name: &str, param: &P, setter: &ParamSetter, look: &Look) {
    let resp = ui.interact(cell, ui.id().with(("dial", name)), Sense::click_and_drag());
    let mut value = param.unmodulated_normalized_value();

    if resp.drag_started() {
        setter.begin_set_parameter(param);
    }
    if resp.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let delta = -resp.drag_delta().y / if fine { 1600.0 } else { 220.0 };
        if delta != 0.0 {
            value = (value + delta).clamp(0.0, 1.0);
            setter.set_parameter_normalized(param, value);
        }
    }
    if resp.drag_stopped() {
        setter.end_set_parameter(param);
    }
    if resp.double_clicked() {
        value = param.default_normalized_value();
        setter.begin_set_parameter(param);
        setter.set_parameter_normalized(param, value);
        setter.end_set_parameter(param);
    }

    let active = resp.hovered() || resp.dragged();
    let center = pos2(cell.center().x, cell.top() + 26.0);
    let radius = 22.0;
    let (start, sweep) = (0.75 * PI, 1.5 * PI);
    let angle = start + sweep * value;
    let painter = ui.painter();

    painter.add(Shape::line(arc(center, radius, start, start + sweep), stroke(3.0, look.line)));
    if value > 0.002 {
        painter.add(Shape::line(arc(center, radius, start, angle), stroke(3.0, look.accent)));
    }
    painter.circle_filled(center, radius - 6.0, if active { look.line } else { look.lift });
    let dir = vec2(angle.cos(), angle.sin());
    painter.line_segment(
        [center + dir * 5.0, center + dir * (radius - 8.0)],
        stroke(2.0, look.text),
    );

    label(ui, pos2(center.x, cell.top() + 58.0), Align2::CENTER_TOP, name, 14.0, look.text);
    label(
        ui,
        pos2(center.x, cell.top() + 76.0),
        Align2::CENTER_TOP,
        &param.normalized_value_to_string(value, true),
        13.0,
        if active { look.text } else { look.muted },
    );
}

/// The path from practical to ethereal.
fn path(ui: &mut Ui, rect: Rect, params: &LothlorienParams, setter: &ParamSetter, look: &Look) {
    let param = &params.ethereal;
    let resp = ui.interact(rect, ui.id().with("path"), Sense::click_and_drag());
    let (x0, x1) = (rect.left() + 8.0, rect.right() - 8.0);
    let at = |pos: Pos2| ((pos.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
    let mut value = param.unmodulated_normalized_value();

    if resp.drag_started() {
        setter.begin_set_parameter(param);
    }
    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            value = at(pos);
            setter.set_parameter_normalized(param, value);
        }
    }
    if resp.drag_stopped() {
        setter.end_set_parameter(param);
    }
    if resp.double_clicked() {
        value = param.default_normalized_value();
        setter.begin_set_parameter(param);
        setter.set_parameter_normalized(param, value);
        setter.end_set_parameter(param);
    } else if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            value = at(pos);
            setter.begin_set_parameter(param);
            setter.set_parameter_normalized(param, value);
            setter.end_set_parameter(param);
        }
    }

    let y = rect.top() + 44.0;
    let x = x0 + (x1 - x0) * value;
    let painter = ui.painter();

    label(ui, pos2(x0, rect.top()), Align2::LEFT_TOP, "Practical", 17.0, look.text);
    label(ui, pos2(x1, rect.top()), Align2::RIGHT_TOP, "Ethereal", 17.0, look.text);

    // The way itself, with a notch every twentieth and a waypoint every quarter.
    painter.line_segment([pos2(x0, y), pos2(x1, y)], stroke(1.0, look.line));
    for i in 0..=20 {
        let tx = x0 + (x1 - x0) * i as f32 / 20.0;
        let tall = i % 5 == 0;
        painter.line_segment(
            [pos2(tx, y), pos2(tx, y + if tall { 12.0 } else { 6.0 })],
            stroke(1.0, look.line),
        );
    }
    for (i, name) in ["Room", "Hall", "Mist", "Glade", "Sky"].iter().enumerate() {
        let f = i as f32 / 4.0;
        let align = match i {
            0 => Align2::LEFT_TOP,
            4 => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        let near = (value - f).abs() < 0.125;
        label(
            ui,
            pos2(x0 + (x1 - x0) * f, y + 17.0),
            align,
            name,
            13.0,
            if near { look.text } else { look.muted },
        );
    }

    // Ground covered so far, and the walker.
    painter.line_segment([pos2(x0, y), pos2(x, y)], stroke(4.0, look.accent));
    let grip = Rect::from_center_size(pos2(x, y), vec2(10.0, 34.0));
    let held = resp.hovered() || resp.dragged();
    painter.rect_filled(grip, 2.0, if held { look.accent } else { look.text });
    painter.rect_filled(grip.shrink2(vec2(4.0, 5.0)), 0.0, look.bg);

    // Keep the readout clear of the two end labels.
    let readout = param.normalized_value_to_string(value, true);
    let rx = x.clamp(x0 + 110.0, x1 - 100.0);
    label(ui, pos2(rx, rect.top() + 2.0), Align2::CENTER_TOP, &readout, 14.0, look.accent);
}

fn all_presets<'a>(state: &'a EditorState) -> impl Iterator<Item = &'a Preset> + Clone {
    presets::factory().iter().chain(state.user_presets.iter())
}

fn load(params: &LothlorienParams, setter: &ParamSetter, preset: &Preset) {
    presets::apply(params, setter, preset);
    if let Ok(mut name) = params.preset_name.write() {
        *name = preset.name.clone();
    }
}

fn preset_bar(
    ui: &mut Ui,
    origin: Pos2,
    params: &LothlorienParams,
    setter: &ParamSetter,
    state: &mut EditorState,
    look: &Look,
) {
    let current = params.preset_name.read().map(|n| n.clone()).unwrap_or_default();
    let h = 30.0;
    let prev = Rect::from_min_size(origin, vec2(84.0, h));
    let menu = Rect::from_min_size(pos2(prev.right() + 8.0, origin.y), vec2(300.0, h));
    let next = Rect::from_min_size(pos2(menu.right() + 8.0, origin.y), vec2(84.0, h));

    let step = |by: isize| {
        let list: Vec<&Preset> = all_presets(state).collect();
        let here = list.iter().position(|p| p.name == current);
        let n = list.len() as isize;
        let target = match here {
            Some(i) => (i as isize + by).rem_euclid(n),
            None => 0,
        };
        list.get(target as usize).map(|p| (*p).clone())
    };
    let mut chosen: Option<Preset> = None;
    if text_button(ui, prev, "Previous", false, look) {
        chosen = step(-1);
    }
    if text_button(ui, next, "Next", false, look) {
        chosen = step(1);
    }

    ui.scope_builder(UiBuilder::new().max_rect(menu), |ui| {
        egui::ComboBox::from_id_salt("presets")
            .selected_text(current.as_str())
            .width(menu.width())
            .height(440.0)
            .show_ui(ui, |ui| {
                let mut category = "";
                for preset in all_presets(state) {
                    if preset.category != category {
                        if !category.is_empty() {
                            ui.add_space(6.0);
                        }
                        category = &preset.category;
                        ui.label(
                            egui::RichText::new(category).color(look.muted).size(13.0),
                        );
                    }
                    if ui.selectable_label(preset.name == current, preset.name.as_str()).clicked() {
                        chosen = Some(preset.clone());
                    }
                }
            });
    });

    if let Some(preset) = chosen {
        load(params, setter, &preset);
        state.status.clear();
    }
}

fn save_bar(
    ui: &mut Ui,
    origin: Pos2,
    params: &LothlorienParams,
    state: &mut EditorState,
    look: &Look,
) {
    let h = 30.0;
    let field = Rect::from_min_size(origin, vec2(220.0, h));
    let button = Rect::from_min_size(pos2(field.right() + 8.0, origin.y), vec2(110.0, h));

    ui.put(
        field,
        egui::TextEdit::singleline(&mut state.save_name)
            .hint_text("Name for a new preset")
            .margin(vec2(8.0, 6.0)),
    );
    if text_button(ui, button, "Save preset", false, look) {
        let name = state.save_name.trim().to_string();
        if name.is_empty() {
            state.status = String::from("Type a name for the preset, then save.");
        } else {
            let preset = presets::capture(params, &name);
            match presets::save_user(&preset) {
                Ok(path) => {
                    state.status = format!("Saved to {}", path.display());
                    state.user_presets = presets::load_user();
                    if let Ok(mut current) = params.preset_name.write() {
                        *current = name;
                    }
                    state.save_name.clear();
                }
                Err(err) => {
                    state.status = format!(
                        "Could not save ({err}). Check that Documents/Lothlorien is writable."
                    );
                }
            }
        }
    }

    let note = if state.status.is_empty() {
        "Drag a dial up or down. Hold Shift for fine steps. Double-click to reset."
    } else {
        state.status.as_str()
    };
    label(
        ui,
        pos2(button.right() + 16.0, origin.y + h * 0.5),
        Align2::LEFT_CENTER,
        note,
        13.0,
        look.muted,
    );
}

fn draw(
    ui: &mut Ui,
    params: &LothlorienParams,
    setter: &ParamSetter,
    state: &mut EditorState,
    look: &Look,
    dark: bool,
) {
    let full = ui.max_rect();
    let left = full.left() + MARGIN;
    let right = full.right() - MARGIN;
    let top = full.top();

    // --- Name, presets, theme -----------------------------------------------------------------
    label(ui, pos2(left, top + 39.0), Align2::LEFT_CENTER, "Lothlorien", 28.0, look.text);
    preset_bar(ui, pos2(left + 190.0, top + 24.0), params, setter, state, look);

    let seg = vec2(62.0, 30.0);
    let dark_rect = Rect::from_min_size(pos2(right - seg.x, top + 24.0), seg);
    let light_rect = Rect::from_min_size(pos2(dark_rect.left() - seg.x + 1.0, top + 24.0), seg);
    let mut want_dark = dark;
    if text_button(ui, light_rect, "Light", !dark, look) {
        want_dark = false;
    }
    if text_button(ui, dark_rect, "Dark", dark, look) {
        want_dark = true;
    }
    if want_dark != dark {
        if let Ok(mut d) = params.dark_theme.write() {
            *d = want_dark;
        }
    }

    // --- The path -----------------------------------------------------------------------------
    let path_rect = Rect::from_min_max(pos2(left, top + 88.0), pos2(right, top + 170.0));
    path(ui, path_rect, params, setter, look);

    // --- Sections -----------------------------------------------------------------------------
    let col_a = left;
    let col_b = left + CELL_W * 4.0 + SECTION_GAP;
    let rows = [top + 204.0, top + 342.0, top + 480.0];
    let cell = |col: f32, row: f32, i: usize| {
        Rect::from_min_size(pos2(col + CELL_W * i as f32, row + 28.0), vec2(CELL_W, 98.0))
    };
    let heading = |ui: &Ui, col: f32, row: f32, text: &str| {
        label(ui, pos2(col + 8.0, row), Align2::LEFT_TOP, text, 16.0, look.text);
        ui.painter().line_segment(
            [pos2(col + 8.0, row + 22.0), pos2(col + CELL_W * 4.0 - 8.0, row + 22.0)],
            stroke(1.0, look.line),
        );
    };

    heading(ui, col_a, rows[0], "Space");
    dial(ui, cell(col_a, rows[0], 0), "Size", &params.size, setter, look);
    dial(ui, cell(col_a, rows[0], 1), "Decay", &params.decay, setter, look);
    dial(ui, cell(col_a, rows[0], 2), "Pre-delay", &params.predelay, setter, look);
    dial(ui, cell(col_a, rows[0], 3), "Early", &params.early, setter, look);

    heading(ui, col_b, rows[0], "Texture");
    dial(ui, cell(col_b, rows[0], 0), "Diffusion", &params.diffusion, setter, look);
    dial(ui, cell(col_b, rows[0], 1), "Bloom", &params.bloom, setter, look);
    dial(ui, cell(col_b, rows[0], 2), "Drift depth", &params.mod_depth, setter, look);
    dial(ui, cell(col_b, rows[0], 3), "Drift rate", &params.mod_rate, setter, look);

    heading(ui, col_a, rows[1], "Tone");
    dial(ui, cell(col_a, rows[1], 0), "High cut", &params.high_cut, setter, look);
    dial(ui, cell(col_a, rows[1], 1), "Low cut", &params.low_cut, setter, look);
    dial(ui, cell(col_a, rows[1], 2), "Width", &params.width, setter, look);
    dial(ui, cell(col_a, rows[1], 3), "Duck", &params.duck, setter, look);

    heading(ui, col_b, rows[1], "Shimmer");
    dial(ui, cell(col_b, rows[1], 0), "Amount", &params.shimmer, setter, look);
    let interval_cell = cell(col_b, rows[1], 1);
    label(
        ui,
        pos2(interval_cell.left() + 12.0, interval_cell.top() + 4.0),
        Align2::LEFT_TOP,
        "Interval",
        14.0,
        look.text,
    );
    let interval_rect = Rect::from_min_size(
        pos2(interval_cell.left() + 12.0, interval_cell.top() + 26.0),
        vec2(190.0, 30.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(interval_rect), |ui| {
        let current = params.interval.value();
        egui::ComboBox::from_id_salt("interval")
            .selected_text(Interval::variants()[current.to_index()])
            .width(interval_rect.width())
            .show_ui(ui, |ui| {
                for (i, name) in Interval::variants().iter().enumerate() {
                    if ui.selectable_label(i == current.to_index(), *name).clicked() {
                        setter.begin_set_parameter(&params.interval);
                        setter.set_parameter(&params.interval, Interval::from_index(i));
                        setter.end_set_parameter(&params.interval);
                    }
                }
            });
    });

    heading(ui, col_a, rows[2], "Echo");
    dial(ui, cell(col_a, rows[2], 0), "Time", &params.echo_time, setter, look);
    dial(ui, cell(col_a, rows[2], 1), "Feedback", &params.echo_feedback, setter, look);
    dial(ui, cell(col_a, rows[2], 2), "Level", &params.echo_level, setter, look);

    heading(ui, col_b, rows[2], "Output");
    dial(ui, cell(col_b, rows[2], 0), "Mix", &params.mix, setter, look);
    dial(ui, cell(col_b, rows[2], 1), "Output", &params.gain, setter, look);
    let frozen = params.freeze.value();
    let freeze_cell = cell(col_b, rows[2], 2);
    let freeze_rect = Rect::from_min_size(
        pos2(freeze_cell.left() + 12.0, freeze_cell.top() + 10.0),
        vec2(170.0, 34.0),
    );
    let freeze_text = if frozen { "Tail frozen" } else { "Freeze tail" };
    if text_button(ui, freeze_rect, freeze_text, frozen, look) {
        setter.begin_set_parameter(&params.freeze);
        setter.set_parameter(&params.freeze, !frozen);
        setter.end_set_parameter(&params.freeze);
    }
    label(
        ui,
        pos2(freeze_rect.left(), freeze_rect.bottom() + 8.0),
        Align2::LEFT_TOP,
        "Holds what is ringing now",
        13.0,
        look.muted,
    );

    // --- Saving -------------------------------------------------------------------------------
    save_bar(ui, pos2(left + 8.0, top + 622.0), params, state, look);
}
