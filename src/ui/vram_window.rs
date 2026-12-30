//! The virtual GPU display: a crisp pixel grid with a pixel inspector.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb as pixel_rgb, rgba, size, Bounds, Context, Div, Entity, FontWeight,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Window,
};

use crate::gpu::{vram, VideoMode, VRAM_BASE, VRAM_SIZE};
use crate::i18n::{self, Language, TextKey};
use crate::state::IdeState;
use crate::theme;
use crate::ui::{badge, button, card, dir_row, on_state_click, rim};

/// Narrowest panel that still fits the controls and the footer.
const MIN_WIDTH: f32 = 350.0;

pub struct VramWindow {
    state: Entity<IdeState>,
    hovered: Option<(usize, usize)>,
    /// The last clicked pixel, shown while nothing is hovered.
    pinned: Option<(usize, usize)>,
    /// Where the screen was last laid out, for mapping the mouse to pixels.
    screen: Rc<Cell<Bounds<Pixels>>>,
}

impl VramWindow {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            hovered: None,
            pinned: None,
            screen: Rc::new(Cell::new(Bounds::default())),
        }
    }

    fn pixel_at(&self, position: Point<Pixels>, cx: &Context<Self>) -> Option<(usize, usize)> {
        let state = self.state.read(cx);
        let side = state.cpu.gpu.mode.side();
        let extent = state.screen_extent();
        let origin = self.screen.get().origin;
        let dx = f32::from(position.x) - f32::from(origin.x);
        let dy = f32::from(position.y) - f32::from(origin.y);
        let inside = |d: f32| (0.0..extent).contains(&d);
        let cell = extent / side as f32;
        (inside(dx) && inside(dy)).then(|| ((dx / cell) as usize, (dy / cell) as usize))
    }

    fn telemetry(&self, mode: VideoMode, memory: &[u8], language: Language) -> String {
        let hint = i18n::display_text(language, TextKey::PixelHint);
        let selected = self.hovered.or(self.pinned);
        let Some((x, y)) = selected else {
            return hint.to_string();
        };
        // A pixel picked in the larger mode may be off the smaller screen.
        let (Some(address), Some([r, g, b, a])) =
            (mode.address(x, y), vram::pixel(memory, mode, x, y))
        else {
            return hint.to_string();
        };
        let mut text =
            format!("X: {x}, Y: {y} | ADDR: {address:#06X} | HEX: #{r:02X}{g:02X}{b:02X}{a:02X}");
        if mode == VideoMode::Indexed128x128 {
            let index = memory[address - VRAM_BASE];
            text.push_str(&format!(" | IDX: {index}"));
        }
        text
    }
}

fn screen_canvas(
    colors: Vec<u32>,
    side: usize,
    cell: f32,
    screen: Rc<Cell<Bounds<Pixels>>>,
) -> impl IntoElement {
    canvas(
        move |bounds, _, _| screen.set(bounds),
        move |bounds, _, window, _| {
            for (y, row) in colors.chunks(side).enumerate() {
                // Equal neighbours share one quad.
                let mut x = 0;
                while x < side {
                    let color = row[x];
                    let run = row[x..].iter().take_while(|&&c| c == color).count();
                    let corner = point(
                        bounds.origin.x + px(x as f32 * cell),
                        bounds.origin.y + px(y as f32 * cell),
                    );
                    let extent = size(px(run as f32 * cell), px(cell));
                    window.paint_quad(fill(Bounds::new(corner, extent), pixel_rgb(color)));
                    x += run;
                }
            }
        },
    )
    .size_full()
}

fn toolbar_row(rtl: bool) -> Div {
    dir_row(rtl).flex_none().flex_wrap().items_center().gap_1()
}

impl Render for VramWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let mode = state.cpu.gpu.mode;
        let writes = state.cpu.gpu.vram_write_count;
        let zoom = state.gpu_zoom;
        let docked = state.gpu_docked;
        let extent = state.screen_extent();
        let memory = &state.cpu.memory.bytes()[VRAM_BASE..VRAM_BASE + VRAM_SIZE];
        let colors = vram::frame(memory, mode);
        let language = state.language;
        let rtl = language.is_rtl();
        let t = |key| i18n::display_text(language, key);
        let tokens = theme::tokens().vram();
        let telemetry = self.telemetry(mode, memory, language);
        // The pixel readout is code; only the hint is translated text.
        let hinting = telemetry == t(TextKey::PixelHint);
        let side = mode.side();
        let cell = extent / side as f32;

        let header = toolbar_row(rtl)
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgba(tokens.title))
                    .child(t(TextKey::VirtualGpu)),
            )
            .child(
                toolbar_row(rtl)
                    .child(
                        button(
                            "gpu-dock",
                            t(if docked { TextKey::Float } else { TextKey::Dock }),
                            theme::ACCENT_VIOLET,
                            docked,
                        )
                        .on_click(on_state_click(&self.state, IdeState::toggle_gpu_dock)),
                    )
                    .child(
                        button(
                            "gpu-close",
                            format!("✕ {}", t(TextKey::Close)),
                            theme::ACCENT_ROSE,
                            false,
                        )
                            .on_click(on_state_click(&self.state, IdeState::toggle_vram)),
                    ),
            );

        let mode_button = |id: &'static str, label: String, target: VideoMode| {
            button(id, label, theme::ACCENT_CYAN, mode == target).on_click(on_state_click(
                &self.state,
                move |state| state.cpu.gpu.select_mode(target),
            ))
        };
        let zoom_button = |id: &'static str, label: &'static str, target: u32| {
            button(id, label, theme::ACCENT_EMERALD, zoom == target).on_click(on_state_click(
                &self.state,
                move |state| state.gpu_zoom = target,
            ))
        };
        let controls = toolbar_row(rtl)
            .child(mode_button("gpu-rgba", "64×64 RGBA".into(), VideoMode::Rgba64x64))
            .child(mode_button(
                "gpu-indexed",
                format!("128×128 {}", t(TextKey::Colors256)),
                VideoMode::Indexed128x128,
            ))
            .child(zoom_button("gpu-4x", "4x", 4))
            .child(zoom_button("gpu-6x", "6x", 6))
            .child(
                button("gpu-clear", t(TextKey::ClearVram), theme::ACCENT_AMBER, false)
                    .on_click(on_state_click(&self.state, IdeState::clear_vram)),
            );

        let marker = self
            .hovered
            .or(self.pinned)
            .filter(|&(x, y)| x < side && y < side)
            .map(|(x, y)| {
                div()
                    .absolute()
                    .left(px(x as f32 * cell - 1.0))
                    .top(px(y as f32 * cell - 1.0))
                    .size(px(cell + 2.0))
                    .border_1()
                    .border_color(rgba(tokens.marker))
            });

        let screen = div()
            .id("gpu-screen")
            .relative()
            .flex_none()
            .size(px(extent))
            .bg(pixel_rgb(0x000000))
            .cursor_pointer()
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                let hovered = view.pixel_at(event.position, cx);
                if hovered != view.hovered {
                    view.hovered = hovered;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|view, inside: &bool, _, cx| {
                if !inside {
                    view.hovered = None;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    view.pinned = view.pixel_at(event.position, cx);
                    cx.notify();
                }),
            )
            .child(screen_canvas(colors, side, cell, self.screen.clone()))
            .children(marker);

        card()
            .id("gpu-panel")
            .flex_none()
            .gap_2()
            .p_3()
            .w(px((extent + 26.0).max(MIN_WIDTH)))
            .max_h_full()
            .overflow_y_scroll()
            .border_color(rgba(tokens.border))
            .bg(rgba(if docked {
                tokens.panel
            } else {
                tokens.floating_panel
            }))
            .font_family(theme::FONT_MONO)
            .text_xs()
            .child(header)
            .child(controls)
            .child(
                toolbar_row(rtl)
                    .child(badge(mode.label(), theme::ACCENT_CYAN))
                    .child(badge(format!("{writes} {}", t(TextKey::Writes)), theme::ACCENT_EMERALD)),
            )
            .child(div().flex().flex_none().justify_center().child(screen))
            .child(
                div()
                    .flex_none()
                    .text_color(rgba(tokens.footer))
                    .when(rtl && hinting, |footer| footer.text_right())
                    .child(telemetry),
            )
            .child(rim())
    }
}
