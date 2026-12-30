//! Root layout: toolbar, editor + inspector row, and console.

use std::time::Duration;

use gpui::{div, prelude::*, px, Context, Entity, FocusHandle, KeyDownEvent, Task, Window};

use crate::i18n::Language;
use crate::state::{ExecutionStatus, IdeState, SideDrawer, MAX_SPEED_BATCH};
use crate::theme::{self, rgb};
use crate::ui::activity_bar::ActivityBar;
use crate::ui::console_pane::ConsolePane;
use crate::ui::dir_row;
use crate::ui::editor_pane::EditorPane;
use crate::ui::explorer_pane::ExplorerPane;
use crate::ui::inspector_pane::InspectorPane;
use crate::ui::python_translator_pane::PythonTranslatorPane;
use crate::ui::snippets_drawer::SnippetsDrawer;
use crate::ui::titlebar;
use crate::ui::toolbar::Toolbar;
use crate::ui::vram_window::VramWindow;
use crate::ui::{overlays, side_panels};

pub struct WorkspaceView {
    state: Entity<IdeState>,
    /// Keeps shortcuts working when the editor does not have focus.
    focus: FocusHandle,
    toolbar: Entity<Toolbar>,
    glass: bool,
    editor: Entity<EditorPane>,
    inspector: Entity<InspectorPane>,
    python: Entity<PythonTranslatorPane>,
    ai_poll: Option<Task<()>>,
    release_poll: Option<Task<()>>,
    console: Entity<ConsolePane>,
    /// Where the console was last drawn: docked or popped out.
    console_expanded: bool,
    vram: Entity<VramWindow>,
    snippets: Entity<SnippetsDrawer>,
    explorer: Entity<ExplorerPane>,
    activity: Entity<ActivityBar>,
    /// Whether the snippets library was last drawn.
    snippets_open: bool,
    /// The language the layout was last mirrored for.
    language: Language,
    /// (open, docked) as last drawn.
    display: (bool, bool),
    /// The run loop and the Run press it belongs to. Replacing it cancels it.
    runner: Option<(u64, Task<()>)>,
    auth_poll: Option<Task<()>>,
}

/// Pause between batches at MAX speed, roughly one frame.
const FRAME: Duration = Duration::from_millis(16);

impl WorkspaceView {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, Self::drive).detach();
        // The overlays below are placed around the side panels.
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            explorer: cx.new(|cx| ExplorerPane::new(state.clone(), cx)),
            activity: cx.new(|cx| ActivityBar::new(state.clone(), cx)),
            state: state.clone(),
            focus: cx.focus_handle(),
            runner: None,
            auth_poll: None,
            console_expanded: false,
            display: (false, false),
            snippets_open: false,
            language: Language::default(),
            snippets: cx.new(|cx| SnippetsDrawer::new(state.clone(), cx)),
            vram: cx.new(|cx| VramWindow::new(state.clone(), cx)),
            toolbar: cx.new(|cx| Toolbar::new(state.clone(), cx)),
            glass: false,
            editor: cx.new(|cx| EditorPane::new(state.clone(), cx)),
            inspector: cx.new(|cx| InspectorPane::new(state.clone(), cx)),
            python: cx.new(|cx| PythonTranslatorPane::new(state.clone(), cx)),
            ai_poll: None,
            release_poll: None,
            console: cx.new(|cx| ConsolePane::new(state, cx)),
        }
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }

    fn command(&mut self, cx: &mut Context<Self>, action: fn(&mut IdeState)) {
        self.state.update(cx, |state, cx| {
            action(state);
            cx.notify();
        });
    }

    /// Starts a timer loop whenever a new run begins.
    fn drive(&mut self, state: Entity<IdeState>, cx: &mut Context<Self>) {
        let (status, generation, expanded) = {
            let state = state.read(cx);
            (state.status, state.run_generation, state.console_expanded)
        };
        let display = {
            let state = state.read(cx);
            (state.vram_window_open, state.gpu_docked)
        };
        let snippets_open = state.read(cx).snippets_open;
        let language = state.read(cx).language;
        if expanded != self.console_expanded
            || language != self.language
            || display != self.display
            || snippets_open != self.snippets_open
        {
            self.snippets_open = snippets_open;
            self.language = language;
            self.console_expanded = expanded;
            self.display = display;
            cx.notify();
        }
        if state.read(cx).account.pending() && self.auth_poll.is_none() {
            let account_state = state.clone();
            self.auth_poll = Some(cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let pending = account_state.update(cx, |s, cx| {
                        if s.poll_account() {
                            cx.notify();
                        }
                        s.account.pending()
                    });
                    if !matches!(pending, Ok(true)) {
                        break;
                    }
                }
                let _ = view.update(cx, |view, _| view.auth_poll = None);
            }));
        }
        if state.read(cx).ai_session.pending() && self.ai_poll.is_none() {
            let ai_state = state.clone();
            self.ai_poll = Some(cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    let pending = ai_state.update(cx, |s, cx| {
                        if s.ai_session.poll() {
                            cx.notify();
                        }
                        s.ai_session.pending()
                    });
                    if !matches!(pending, Ok(true)) {
                        break;
                    }
                }
                let _ = view.update(cx, |view, _| view.ai_poll = None);
            }));
        }
        if state.read(cx).release_build.pending() && self.release_poll.is_none() {
            let build_state = state.clone();
            self.release_poll = Some(cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    let pending = build_state.update(cx, |state, cx| {
                        if state.poll_release_build() {
                            cx.notify();
                        }
                        state.release_build.pending()
                    });
                    if !matches!(pending, Ok(true)) {
                        break;
                    }
                }
                let _ = view.update(cx, |view, cx| {
                    view.release_poll = None;
                    if view.state.read(cx).release_build.pending() {
                        view.drive(view.state.clone(), cx);
                    }
                });
            }));
        }
        let current = self.runner.as_ref().map(|(g, _)| *g);
        if status != ExecutionStatus::Running || current == Some(generation) {
            return;
        }
        let task = cx.spawn(async move |_, cx| loop {
            let Ok(delay) = state.read_with(cx, |state, _| state.execution_speed_ms) else {
                break;
            };
            let (wait, batch) = if delay == 0 {
                (FRAME, MAX_SPEED_BATCH)
            } else {
                (Duration::from_millis(delay), 1)
            };
            cx.background_executor().timer(wait).await;
            let running = state.update(cx, |state, cx| {
                if state.run_generation != generation || state.status != ExecutionStatus::Running {
                    return false;
                }
                let running = state.tick(batch);
                cx.notify();
                running
            });
            if !matches!(running, Ok(true)) {
                break;
            }
        });
        self.runner = Some((generation, task));
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let language = self.language;
        let rtl = language.is_rtl();
        let expanded = self.console_expanded;
        let (display_open, docked) = self.display;
        let floating = display_open && !docked;
        let state = self.state.read(cx);
        theme::set_mode(state.theme_mode);
        theme::set_glass(state.glass_enabled);
        if self.glass != state.glass_enabled {
            self.glass = state.glass_enabled;
            window.set_background_appearance(if self.glass { gpui::WindowBackgroundAppearance::Blurred } else { gpui::WindowBackgroundAppearance::Opaque });
        }
        let inspector_open = state.inspector_open;
        let drawer_open = state.side_drawer != SideDrawer::None;
        let left_side = if drawer_open {
            side_panels::WIDTH + theme::GAP
        } else if state.explorer_open {
            225.0 + theme::GAP
        } else {
            0.0
        };
        let right_side = theme::GAP
            + if state.activity_bar_expanded {
                185.0
            } else {
                48.0
            };
        let title_bar = titlebar::render(&self.state, state, window);
        let side_panel = drawer_open.then(|| side_panels::render(&self.state, state));
        let file_menu = state
            .file_menu_open
            .then(|| overlays::file_menu(&self.state, state));
        let settings = state
            .settings_open
            .then(|| overlays::settings_modal(&self.state, state));
        div()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                let modifiers = key.modifiers;
                let mut binding = String::new();
                if modifiers.secondary() {
                    binding.push_str("Ctrl+");
                }
                if modifiers.shift {
                    binding.push_str("Shift+");
                }
                binding.push_str(&key.key);
                if modifiers.alt || (modifiers.platform && !modifiers.secondary()) {
                    return;
                }
                let action = view.state.read(cx).shortcuts.action(&binding);
                if key.key == "escape" {
                    view.command(cx, IdeState::escape);
                } else if let Some(action) = action {
                    view.state.update(cx, |s, cx| {
                        s.execute_shortcut(action);
                        cx.notify();
                    });
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG_PRIMARY))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .text_sm()
            .font_family("Segoe UI")
            .child(title_bar)
            .child(
                // Mirrored in RTL: inspector on the left, editor on the right.
                dir_row(rtl)
                    .gap(px(theme::GAP))
                    .p(px(theme::GAP))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(side_panel)
                    .when(!drawer_open, |row| row.child(self.explorer.clone()))
                    .when(!state.python_translator_open, |row| {
                        row.child(self.editor.clone())
                    })
                    .when(state.python_translator_open, |row| {
                        row.child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w(px(500.0))
                                .h_full()
                                .child(self.editor.clone()),
                        )
                        .child(self.python.clone())
                    })
                    .when(display_open && docked, |row| row.child(self.vram.clone()))
                    .when(inspector_open, |row| row.child(self.inspector.clone()))
                    .child(self.activity.clone())
                    .id("workspace-panes")
                    .when(state.python_translator_open, |row| row.overflow_x_scroll()),
            )
            .when(!expanded, |root| {
                root.child(
                    div()
                        .flex_none()
                        .w_full()
                        .px(px(theme::GAP))
                        .pb(px(theme::GAP))
                        .child(self.console.clone()),
                )
            })
            .child(self.toolbar.clone())
            // Over the editor, under a popped-out console.
            .when(self.snippets_open, |root| {
                root.child(
                    div()
                        .absolute()
                        .top(px(theme::TITLEBAR_HEIGHT
                            + theme::TOOLBAR_HEIGHT
                            + theme::ACTION_BAR_HEIGHT
                            + theme::GAP))
                        .bottom(px(theme::CONSOLE_HEIGHT + 25.0 + 2.0 * theme::GAP))
                        // Over the editor, whichever side it is on.
                        .map(|drawer| {
                            if rtl {
                                drawer.right(px(theme::GAP + left_side))
                            } else {
                                drawer.left(px(theme::GAP + left_side))
                            }
                        })
                        .w(px(theme::SNIPPETS_WIDTH))
                        .occlude()
                        .child(self.snippets.clone()),
                )
            })
            // Holds the console's place so the editor does not jump.
            .when(expanded, |root| {
                root.child(
                    div()
                        .flex_none()
                        .w_full()
                        .h(px(theme::CONSOLE_HEIGHT + theme::GAP)),
                )
            })
            .when(expanded, |root| {
                root.child(
                    div()
                        .absolute()
                        // The titlebar stays usable.
                        .top(px(theme::TITLEBAR_HEIGHT))
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .p(px(48.0))
                        .bg(theme::alpha(theme::BG_PRIMARY, 0xCC))
                        // Keeps clicks away from the panes underneath.
                        .occlude()
                        .child(self.console.clone()),
                )
            })
            // Drawn last, so the screen stays visible over a popped-out console.
            .when(floating, |root| {
                root.child(
                    div()
                        .absolute()
                        .top(px(theme::TITLEBAR_HEIGHT
                            + theme::TOOLBAR_HEIGHT
                            + theme::ACTION_BAR_HEIGHT
                            + theme::GAP))
                        // Leaves the registers in view.
                        .map(|screen| {
                            let inset = px(theme::INSPECTOR_WIDTH + 2.0 * theme::GAP + right_side);
                            if rtl {
                                screen.left(inset)
                            } else {
                                screen.right(inset)
                            }
                        })
                        .occlude()
                        .child(self.vram.clone()),
                )
            })
            // Menus and modals sit above everything else.
            .children(file_menu)
            .children(titlebar::menu(&self.state, state))
            .children(settings)
    }
}
