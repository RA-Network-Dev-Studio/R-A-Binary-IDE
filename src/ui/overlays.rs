//! The File menu dropdown and the settings modal, drawn over the workspace.

use gpui::{div, prelude::*, px, rgba, Div, Entity, Stateful};

use crate::auth::AuthProvider;
use crate::i18n::Language;
use crate::i18n::{self, TextKey};
use crate::palette::ThemeMode;
use crate::state::{DangerAction, IdeState, SettingsTab, ShortcutAction, SPEEDS};
use crate::theme;
use crate::ui::badge;
use crate::ui::titlebar::{FILE_BUTTON_OFFSET, TRAFFIC_LIGHT_GUTTER};
use crate::ui::{button, card, dir_row, on_state_click, rim};

const MENU_WIDTH: f32 = 310.0;
const MODAL_WIDTH: f32 = 780.0;

/// A card with its own translucent fill, so it reads over the panes below.
fn sheet() -> Div {
    card()
        .bg(rgba(theme::tokens().overlay))
        .p_2()
        .gap_1()
        .child(rim())
}

/// Clicking outside the menu closes it.
pub fn file_menu(state: &Entity<IdeState>, app: &IdeState) -> Stateful<Div> {
    let language = app.language;
    let rtl = app.is_rtl();
    let entries: [(&'static str, TextKey, fn(&mut IdeState)); 11] = [
        (
            "menu-new-file",
            TextKey::MenuNewFile,
            IdeState::new_untitled_file,
        ),
        (
            "menu-new-folder",
            TextKey::NewFolder,
            IdeState::new_untitled_folder,
        ),
        (
            "menu-save",
            TextKey::SaveRaBin,
            IdeState::save_ra_bin_to_disk,
        ),
        (
            "menu-load",
            TextKey::LoadRaBin,
            IdeState::load_ra_bin_from_disk,
        ),
        (
            "menu-save-project",
            TextKey::MenuSaveProject,
            IdeState::save_encrypted_project_to_disk,
        ),
        (
            "menu-open-project",
            TextKey::MenuOpenProject,
            IdeState::load_encrypted_project_from_disk,
        ),
        ("menu-workspace-save", TextKey::Save, IdeState::save_workspace),
        ("menu-workspace-load", TextKey::Load, IdeState::load_workspace),
        ("menu-export", TextKey::ExportBin, IdeState::export_bin),
        ("menu-build", TextKey::BuildExe, IdeState::build_exe),
        (
            "menu-release",
            TextKey::BuildReleaseSuite,
            IdeState::build_release_suite,
        ),
    ];
    let items = entries.into_iter().map(|(id, key, action)| {
        button(id, i18n::display_text(language, key), theme::ACCENT_CYAN, false).on_click(on_state_click(
            state,
            move |s| {
                s.close_file_menu();
                action(s);
            },
        ))
    });
    // Traffic lights always occupy the physical left, even in RTL.
    let padding = 12.0 + if rtl { 0.0 } else { TRAFFIC_LIGHT_GUTTER };
    let offset = px(padding + FILE_BUTTON_OFFSET);
    div()
        .id("file-menu-backdrop")
        .absolute()
        .top(px(theme::TITLEBAR_HEIGHT))
        .bottom_0()
        .left_0()
        .right_0()
        .occlude()
        .on_click(on_state_click(state, IdeState::close_file_menu))
        .child(
            div()
                .absolute()
                .top_0()
                .map(|menu| {
                    if rtl {
                        menu.right(offset)
                    } else {
                        menu.left(offset)
                    }
                })
                .w(px(MENU_WIDTH))
                .occlude()
                .child(sheet().children(items)),
        )
}

pub fn settings_modal(state: &Entity<IdeState>, app: &IdeState) -> Div {
    let language = app.language;
    let rtl = app.is_rtl();
    let t = |key| i18n::display_text(language, key);
    let tabs = [
        ("tab-account", TextKey::Account, SettingsTab::Account),
        ("tab-settings", TextKey::Settings, SettingsTab::Settings),
        ("tab-danger", TextKey::DangerZone, SettingsTab::DangerZone),
    ]
    .into_iter()
    .map(|(id, key, tab)| {
        let accent = if tab == SettingsTab::DangerZone {
            theme::ACCENT_ROSE
        } else {
            theme::ACCENT_CYAN
        };
        button(id, t(key), accent, app.settings_tab == tab)
            .on_click(on_state_click(state, move |s| s.select_settings_tab(tab)))
    });
    let page = match app.settings_tab {
        SettingsTab::Account => account_page(state, app),
        SettingsTab::Settings => general_page(state, app),
        SettingsTab::DangerZone => danger_page(state, app),
    };
    div()
        .absolute()
        .top(px(theme::TITLEBAR_HEIGHT))
        .bottom_0()
        .left_0()
        .right_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::alpha(theme::BG_PRIMARY, 0xCC))
        .occlude()
        .child(
            div()
                .w(px(MODAL_WIDTH))
                .h_full()
                .max_h(px(650.0))
                .p_3()
                .child(
                    sheet()
                        .h_full()
                        .p_4()
                        .gap_3()
                        .child(dir_row(rtl).gap_2().children(tabs))
                        .child(
                            div()
                                .id("settings-scroll")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .gap_3()
                                .child(page),
                        )
                        .child(
                            button(
                                "modal-close",
                                t(TextKey::CloseEsc),
                                theme::ACCENT_CYAN,
                                false,
                            )
                            .on_click(on_state_click(state, IdeState::close_settings)),
                        ),
                ),
        )
}

fn section(app: &IdeState, key: TextKey) -> Div {
    card()
        .p_3()
        .gap_2()
        .child(rim())
        .when(app.is_rtl(), |d| d.text_right())
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(app.t(key)),
        )
}

fn account_page(state: &Entity<IdeState>, app: &IdeState) -> Div {
    let t = |key| i18n::display_text(app.language, key);
    let rtl = app.is_rtl();
    let mut page = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(section(app, TextKey::Account).child(
            if let Some(user) = &app.account.connected_user {
                dir_row(rtl)
                    .items_center()
                    .gap_2()
                    .child(badge(
                        user.avatar_initials.clone(),
                        user.avatar_accent_color,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .child(user.display_name.clone())
                            .child(div().text_xs().child(user.email_or_handle.clone())),
                    )
                    .child(badge(user.provider.name(), theme::ACCENT_EMERALD))
                    .when(user.demo, |d| {
                        d.child(badge(t(TextKey::DemoProfile), theme::ACCENT_AMBER))
                    })
                    .child(
                        button("sign-out", t(TextKey::SignOut), theme::ACCENT_ROSE, false)
                            .on_click(on_state_click(state, IdeState::sign_out)),
                    )
            } else {
                dir_row(rtl).child(badge(t(TextKey::NotConnected), theme::ACCENT_AMBER))
            },
        ));
    for (id, demo_id, provider, key) in [
        (
            "google-sign",
            "google-demo",
            AuthProvider::Google,
            TextKey::SignGoogle,
        ),
        (
            "github-sign",
            "github-demo",
            AuthProvider::GitHub,
            TextKey::SignGitHub,
        ),
    ] {
        page = page.child(
            section(app, key).child(
                dir_row(rtl)
                    .gap_2()
                    .child(
                        button(id, t(key), theme::ACCENT_CYAN, false)
                            .on_click(on_state_click(state, move |s| s.oauth_sign_in(provider))),
                    )
                    .child(
                        button(demo_id, t(TextKey::QuickDemo), theme::ACCENT_VIOLET, false)
                            .on_click(on_state_click(state, move |s| s.demo_sign_in(provider))),
                    ),
            ),
        );
    }
    page.when_some(app.account_status.clone(), |page, message| {
        page.child(badge(message, theme::ACCENT_ROSE))
    })
    .child(
        div()
            .text_xs()
            .when(rtl, |d| d.text_right())
            .child(if app.account.pending() {
                t(TextKey::OAuthPending)
            } else {
                t(TextKey::OAuthConfig)
            }),
    )
}

fn general_page(state: &Entity<IdeState>, app: &IdeState) -> Div {
    let rtl = app.is_rtl();
    let t = |key| i18n::display_text(app.language, key);
    let themes = [
        ("dark-theme", ThemeMode::NeonMidnightDark),
        ("light-theme", ThemeMode::FrostedIceLight),
    ]
    .into_iter()
    .map(|(id, mode)| {
        let tokens = mode.tokens();
        dir_row(rtl)
            .items_center()
            .gap_1()
            .child(
                div()
                    .size(px(24.))
                    .rounded(px(7.))
                    .bg(rgba(tokens.overlay))
                    .border_1()
                    .border_color(rgba(tokens.cyan)),
            )
            .child(
                button(
                    id,
                    mode.label(),
                    theme::ACCENT_VIOLET,
                    app.theme_mode == mode,
                )
                .on_click(on_state_click(state, move |s| s.set_theme(mode))),
            )
    });
    let languages = [
        ("lang-he", Language::Hebrew),
        ("lang-en", Language::English),
        ("lang-es", Language::Spanish),
    ]
    .into_iter()
    .map(|(id, language)| {
        button(
            id,
            language.display_label(),
            theme::ACCENT_CYAN,
            app.language == language,
        )
        .on_click(on_state_click(state, move |s| s.set_language(language)))
    });
    let rows = ShortcutAction::ALL
        .into_iter()
        .enumerate()
        .map(|(index, action)| {
            dir_row(rtl)
                .items_center()
                .gap_2()
                .child(div().flex_1().child(t(action.text())))
                .child(badge(app.shortcuts.key(action), theme::ACCENT_VIOLET))
                .child(
                    button(
                        ("shortcut", index),
                        t(TextKey::CyclePreset),
                        theme::ACCENT_CYAN,
                        false,
                    )
                    .on_click(on_state_click(state, move |s| s.cycle_shortcut(action))),
                )
        });
    let speeds = SPEEDS.into_iter().map(|(label, speed)| {
        button(label, label, theme::ACCENT_CYAN, app.default_speed == speed)
            .on_click(on_state_click(state, move |s| s.set_default_speed(speed)))
    });
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(section(app, TextKey::Appearance)
            .child(dir_row(rtl).gap_3().children(themes))
            .child(dir_row(rtl).items_center().gap_3().child(div().flex_1().child(t(TextKey::GlassEffect)))
                .child(button("glass-effect", t(if app.glass_enabled { TextKey::GlassOn } else { TextKey::GlassOff }), theme::ACCENT_BLUE, app.glass_enabled)
                    .on_click(on_state_click(state, IdeState::toggle_glass)))))
        .child(section(app, TextKey::LanguageLayout).child(
            dir_row(rtl).gap_2().children(languages).child(badge(
                if rtl { "RTL" } else { "LTR" },
                theme::ACCENT_EMERALD,
            )),
        ))
        .child(
            section(app, TextKey::KeyboardShortcuts)
                .children(rows)
                .child(
                    dir_row(rtl).child(
                        button(
                            "reset-shortcuts",
                            t(TextKey::ResetDefaults),
                            theme::ACCENT_VIOLET,
                            false,
                        )
                        .on_click(on_state_click(state, IdeState::reset_shortcuts)),
                    ),
                ),
        )
        .child(
            section(app, TextKey::ExecutionEncryption)
                .child(
                    dir_row(rtl)
                        .gap_2()
                        .child(t(TextKey::DefaultSpeed))
                        .children(speeds),
                )
                .child(dir_row(rtl).gap_2().child(t(TextKey::Cipher)).child(badge(
                    "ChaCha20-Poly1305 + PBKDF2-HMAC-SHA256",
                    theme::ACCENT_EMERALD,
                ))),
        )
}

fn danger_page(state: &Entity<IdeState>, app: &IdeState) -> Div {
    let t = |key| i18n::display_text(app.language, key);
    let reset_armed = app.danger_confirmation == Some(DangerAction::Reset);
    let uninstall_armed = app.danger_confirmation == Some(DangerAction::Uninstall);
    let rose = theme::ACCENT_ROSE;
    let handle = state.clone();
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            section(app, TextKey::FactoryReset)
                .border_color(theme::alpha(rose, 0xAA))
                .child(t(TextKey::FactoryNote))
                .child(
                    button(
                        "factory-reset",
                        t(if reset_armed {
                            TextKey::ConfirmReset
                        } else {
                            TextKey::FactoryReset
                        }),
                        rose,
                        reset_armed,
                    )
                    .on_click(on_state_click(state, IdeState::factory_reset)),
                ),
        )
        .child(
            section(app, TextKey::Uninstall)
                .border_color(theme::alpha(rose, 0xAA))
                .child(t(TextKey::UninstallNote))
                .child(
                    button(
                        "uninstall",
                        t(if uninstall_armed {
                            TextKey::ConfirmUninstall
                        } else {
                            TextKey::Uninstall
                        }),
                        rose,
                        uninstall_armed,
                    )
                    .on_click(move |_, _, cx| {
                        let launched = handle.update(cx, |s, cx| {
                            let launched = s.launch_uninstaller();
                            cx.notify();
                            launched
                        });
                        if launched {
                            cx.quit();
                        }
                    }),
                ),
        )
        .when_some(app.danger_status.clone(), |page, message| {
            page.child(badge(message, rose))
        })
}
