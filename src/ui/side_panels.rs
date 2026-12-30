//! The Git and Extensions drawers, which take over the Explorer column.

use gpui::{div, prelude::*, px, AnyElement, Div, Entity, Stateful};

use crate::i18n::{self, TextKey};
use crate::state::{ChangeKind, IdeState, SideDrawer};
use crate::theme::{self, rgb};
use crate::ui::{badge, button, card, dir_row, on_state_click, rim};

pub const WIDTH: f32 = 235.0;

pub fn render(state: &Entity<IdeState>, app: &IdeState) -> Div {
    let title = match app.side_drawer {
        SideDrawer::Extensions => TextKey::Extensions,
        SideDrawer::GitHub | SideDrawer::None => TextKey::GitHub,
    };
    let body = match app.side_drawer {
        SideDrawer::GitHub => Some(source_control(state, app).into_any_element()),
        SideDrawer::Extensions => Some(extensions(state, app).into_any_element()),
        SideDrawer::None => None::<AnyElement>,
    };
    div().flex().flex_none().w(px(WIDTH)).min_h_0().child(
        card()
            .w_full()
            .p_2()
            .gap_1()
            .child(rim())
            .child(dir_row(app.is_rtl()).child(i18n::display_text(app.language, title)))
            .children(body),
    )
}

fn source_control(state: &Entity<IdeState>, app: &IdeState) -> Div {
    let language = app.language;
    let rtl = app.is_rtl();
    let t = |key| i18n::display_text(language, key);
    let changes = app.changed_ra_bins();
    let clean = changes.is_empty();
    let rows = changes.into_iter().map(|(kind, path)| {
        let (letter, accent) = match kind {
            ChangeKind::Added => ("A", theme::ACCENT_EMERALD),
            ChangeKind::Modified => ("M", theme::ACCENT_AMBER),
            ChangeKind::Deleted => ("D", theme::ACCENT_ROSE),
        };
        // Paths stay left to right in every language.
        div()
            .flex()
            .gap_2()
            .text_xs()
            .child(div().text_color(rgb(accent)).child(letter))
            .child(path)
    });
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_1()
        .child(app.workspace.name.clone())
        .child(
            dir_row(rtl)
                .justify_between()
                .child(t(TextKey::Snapshots))
                .child(badge(
                    format!("#{}", app.snapshot_count),
                    theme::ACCENT_VIOLET,
                )),
        )
        .child(
            div()
                .id("changes")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap_1()
                .when(clean, |list| list.child(t(TextKey::NoChanges)))
                .children(rows),
        )
        .child(
            button(
                "commit",
                t(TextKey::StageCommit),
                theme::ACCENT_EMERALD,
                false,
            )
            .on_click(on_state_click(state, IdeState::commit_snapshot)),
        )
        .child(if let Some(user) = &app.account.connected_user {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .when(rtl, |d| d.text_right())
                .child(div().text_xs().child(format!(
                    "{} {}",
                    t(TextKey::ConnectedAs),
                    user.email_or_handle
                )))
                .child(dir_row(rtl).child(badge(user.provider.name(), theme::ACCENT_EMERALD)))
        } else {
            dir_row(rtl).child(badge(t(TextKey::NotConnected), theme::ACCENT_AMBER))
        })
        .child(
            button(
                "connect-github",
                t(TextKey::ConnectGitHub),
                theme::ACCENT_CYAN,
                false,
            )
            .on_click(on_state_click(state, IdeState::open_account)),
        )
}

fn extensions(state: &Entity<IdeState>, app: &IdeState) -> Stateful<Div> {
    let language = app.language;
    let rtl = app.is_rtl();
    let t = |key| i18n::display_text(language, key);
    let entry = |name, status, accent| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .py_1()
            .when(rtl, |d| d.text_right())
            .child(t(name))
            .child(dir_row(rtl).child(badge(t(status), accent)))
    };
    div()
        .id("extensions")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .gap_2()
        .child(
            entry(
                TextKey::ExtTranslator,
                TextKey::Enabled,
                theme::ACCENT_EMERALD,
            )
            .child(
                button(
                    "ext-translator",
                    t(TextKey::OpenTranslator),
                    theme::ACCENT_CYAN,
                    app.python_translator_open,
                )
                .on_click(on_state_click(state, |s| {
                    s.python_translator_open = true;
                })),
            ),
        )
        .child(entry(
            TextKey::ExtDisassembler,
            TextKey::Enabled,
            theme::ACCENT_EMERALD,
        ))
        .child(
            entry(TextKey::ExtBuilder, TextKey::Enabled, theme::ACCENT_EMERALD).child(
                button("ext-build", t(TextKey::BuildExe), theme::ACCENT_CYAN, false)
                    .on_click(on_state_click(state, IdeState::build_exe)),
            ),
        )
        .child(
            entry(TextKey::ExtThemes, TextKey::Enabled, theme::ACCENT_EMERALD).child(
                button(
                    "ext-theme",
                    t(TextKey::SwitchTheme),
                    theme::ACCENT_VIOLET,
                    false,
                )
                .on_click(on_state_click(state, IdeState::toggle_theme)),
            ),
        )
}
