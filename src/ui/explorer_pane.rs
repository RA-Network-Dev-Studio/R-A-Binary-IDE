//! File tree of the project workspace.
use gpui::{div, prelude::*, px, Context, Entity, Window};

use crate::i18n::{self, TextKey};
use crate::project::crypto_format::ProjectNode;
use crate::state::IdeState;
use crate::theme;
use crate::ui::{badge, button, card, dir_row, hint, on_state_click, rim};

pub struct ExplorerPane {
    state: Entity<IdeState>,
    /// The entry whose delete button was pressed once.
    pending_delete: Option<String>,
}

impl ExplorerPane {
    pub fn new(state: Entity<IdeState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state, pending_delete: None }
    }
}

impl Render for ExplorerPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        if !state.explorer_open {
            return div();
        }
        let language = state.language;
        let rtl = language.is_rtl();
        let t = move |key| i18n::display_text(language, key);
        let name = state.workspace.name.clone();
        let active = state.workspace.active.clone();
        let nodes: Vec<(String, bool)> = state
            .workspace
            .nodes
            .iter()
            .map(|(path, node)| (path.clone(), *node == ProjectNode::Folder))
            .collect();

        let tool = |id: &'static str, label: &'static str, key, action: fn(&mut IdeState)| {
            button(id, label, theme::ACCENT_CYAN, false)
                .tooltip(hint(t(key)))
                .on_click(on_state_click(&self.state, action))
        };
        let tools = dir_row(rtl)
            .gap_1()
            .child(tool("new-file", "+ .ra-bin", TextKey::NewRaBinFile,
                IdeState::new_untitled_file))
            .child(tool("new-folder", "+ 📁", TextKey::NewFolder,
                IdeState::new_untitled_folder))
            .child(tool("save-project", "💾", TextKey::SaveEncryptedProject,
                IdeState::save_encrypted_project_to_disk))
            .child(tool("open-project", "📂", TextKey::OpenEncryptedProject,
                IdeState::load_encrypted_project_from_disk));

        let rows = nodes.into_iter().enumerate().map(|(index, (path, folder))| {
            let depth = path.matches('/').count() as f32;
            let label = path.rsplit('/').next().unwrap_or(&path).to_string();
            let icon = if folder { "📁" } else { "📄" };
            let selected = active.as_deref() == Some(path.as_str());
            let armed = self.pending_delete.as_deref() == Some(path.as_str());
            let open_path = path.clone();
            div()
                .flex()
                .gap_1()
                .pl(px(depth * 14.0))
                .child(
                    button(("node", index), format!("{icon} {label}"), theme::ACCENT_CYAN, selected)
                        .on_click(on_state_click(&self.state, move |s| {
                            s.open_workspace_node(&open_path)
                        })),
                )
                .child(div().flex_1())
                .child(
                    button(("delete", index), if armed { "✕?" } else { "✕" }, theme::ACCENT_ROSE, armed)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.pending_delete.as_deref() == Some(path.as_str()) {
                                view.pending_delete = None;
                                view.state.update(cx, |s, cx| {
                                    s.delete_workspace_node(&path);
                                    cx.notify();
                                });
                            } else {
                                view.pending_delete = Some(path.clone());
                            }
                            cx.notify();
                        })),
                )
        });

        div().flex().flex_none().w(px(225.0)).min_h_0().child(
            card()
                .w_full()
                .p_2()
                .gap_1()
                .child(rim())
                .child(dir_row(rtl).justify_between().child(t(TextKey::Explorer))
                    .child(badge("ChaCha20", theme::ACCENT_CYAN)))
                .child(name)
                .child(tools)
                .child(div().id("tree").flex().flex_col().flex_1().min_h_0()
                    .overflow_y_scroll().gap_1().children(rows)),
        )
    }
}
