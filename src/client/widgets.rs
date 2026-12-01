//! Tiny immediate-mode widgets on top of the engine's UI overlay.

use rust_engine::glam::Vec2;
use rust_engine::input::{Input, KeyCode, MouseButton};
use rust_engine::ui::{Color, Ui};

pub const ACCENT: Color = [0.92, 0.62, 0.26, 1.0];
pub const TEXT: Color = [0.95, 0.95, 0.95, 1.0];
pub const DIM: Color = [0.65, 0.67, 0.72, 1.0];

pub struct Gui<'a> {
    pub ui: &'a mut Ui,
    pub mouse: Vec2,
    pub clicked: bool,
    /// UI scale (1.0 at 720p).
    pub s: f32,
    typed: String,
    backspace: bool,
    pub enter: bool,
    tab: bool,
}

impl<'a> Gui<'a> {
    pub fn new(ui: &'a mut Ui, input: &Input) -> Self {
        let s = (ui.size().y / 720.0).max(0.7);
        Self {
            ui,
            mouse: input.cursor_position(),
            clicked: input.mouse_pressed(MouseButton::Left),
            s,
            typed: input.typed_text().to_string(),
            backspace: input.key_pressed(KeyCode::Backspace),
            enter: input.key_pressed(KeyCode::Enter) || input.key_pressed(KeyCode::NumpadEnter),
            tab: input.key_pressed(KeyCode::Tab),
        }
    }

    pub fn size(&self) -> Vec2 {
        self.ui.size()
    }

    fn hovered(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.mouse.x >= x && self.mouse.x <= x + w && self.mouse.y >= y && self.mouse.y <= y + h
    }

    pub fn panel(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.ui.rect(x, y, w, h, [0.09, 0.06, 0.04, 0.95]);
        self.ui.rect_outline(x, y, w, h, 2.0 * self.s, [0.3, 0.21, 0.13, 1.0]);
        self.ui.rect(x, y, w, 3.0 * self.s, ACCENT);
    }

    pub fn label(&mut self, x: f32, y: f32, size: f32, color: Color, text: &str) {
        self.ui.text_shadow(x, y, size * self.s, color, text);
    }

    pub fn label_centered(&mut self, cx: f32, y: f32, size: f32, color: Color, text: &str) {
        self.ui.text_centered(cx, y, size * self.s, color, text);
    }

    /// A clickable button; `selected` draws it highlighted.
    pub fn button_sel(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, selected: bool) -> bool {
        let hover = self.hovered(x, y, w, h);
        let bg = if selected {
            [0.62, 0.36, 0.14, 0.95]
        } else if hover {
            [0.3, 0.21, 0.14, 0.95]
        } else {
            [0.17, 0.12, 0.08, 0.92]
        };
        self.ui.rect(x, y, w, h, bg);
        if hover {
            self.ui.rect_outline(x, y, w, h, 1.5 * self.s, ACCENT);
        }
        let size = (14.0 * self.s).min(h * 0.55);
        self.ui.text_centered(x + w * 0.5, y + (h - size) * 0.5, size, TEXT, label);
        hover && self.clicked
    }

    pub fn button(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str) -> bool {
        self.button_sel(x, y, w, h, label, false)
    }

    /// Single-line text field. `focus` holds the id of the focused field.
    #[allow(clippy::too_many_arguments)]
    pub fn field(&mut self, id: u32, focus: &mut u32, x: f32, y: f32, w: f32, h: f32, value: &mut String, placeholder: &str, secret: bool, max: usize) {
        let hover = self.hovered(x, y, w, h);
        if self.clicked {
            if hover {
                *focus = id;
            } else if *focus == id {
                *focus = 0;
            }
        }
        let focused = *focus == id;
        if focused {
            for c in self.typed.chars() {
                if value.chars().count() < max && (c.is_ascii_graphic() || c == ' ') {
                    value.push(c);
                }
            }
            if self.backspace {
                value.pop();
            }
            if self.tab {
                *focus = id + 1;
                self.tab = false;
            }
        }
        self.ui.rect(x, y, w, h, [0.02, 0.02, 0.04, 0.9]);
        self.ui.rect_outline(x, y, w, h, 1.5 * self.s, if focused { ACCENT } else { [0.3, 0.32, 0.38, 1.0] });
        let size = (13.0 * self.s).min(h * 0.55);
        let ty = y + (h - size) * 0.5;
        let shown: String = if secret { "*".repeat(value.chars().count()) } else { value.clone() };
        if shown.is_empty() && !focused {
            self.ui.text(x + 8.0 * self.s, ty, size, DIM, placeholder);
        } else {
            let caret = if focused { "_" } else { "" };
            self.ui.text(x + 8.0 * self.s, ty, size, TEXT, &format!("{shown}{caret}"));
        }
    }

    /// `label   [-] value [+]`; returns -1, 0 or +1.
    pub fn stepper(&mut self, x: f32, y: f32, w: f32, label: &str, value: &str) -> i32 {
        let s = self.s;
        let h = 30.0 * s;
        self.label(x, y + 8.0 * s, 13.0, DIM, label);
        let bx = x + w - 170.0 * s;
        let mut r = 0;
        if self.button(bx, y, 34.0 * s, h, "-") {
            r = -1;
        }
        self.ui.text_centered(bx + 85.0 * s, y + 8.0 * s, 13.0 * s, TEXT, value);
        if self.button(bx + 136.0 * s, y, 34.0 * s, h, "+") {
            r = 1;
        }
        r
    }
}
