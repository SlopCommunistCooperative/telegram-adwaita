//! Development-only D-Bus UI automation bridge for headless end-to-end tests.
//!
//! Registers `auto-*` GActions on [`Application`] ONLY on the `Devel` profile.
//! `GApplication` exports actions on the session bus (`org.gtk.Actions`), so
//! `tests/e2e/run.py` can drive the real GTK 4 UI via `gdbus` against `fake-tdjson`.

use adw::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::application::Application;
use crate::config;
use crate::model;
use crate::strings;
use crate::types::ChatId;
use crate::ui;
use crate::utils;

pub(crate) fn output_dir() -> std::path::PathBuf {
    let dir = std::env::var_os("TELEGRAM_ADWAITA_AUTOMATION_DIR")
        .or_else(|| std::env::var_os("PAPER_PLANE_AUTOMATION_DIR"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            glib::user_cache_dir()
                .join("telegram-adwaita")
                .join("automation")
        });
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("automation: could not create {}: {e:?}", dir.display());
    }
    dir
}

fn is_artifact_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn write_artifact(name: &str, contents: &[u8]) {
    if !is_artifact_name(name) {
        log::warn!("automation: refusing to write artifact {name:?}");
        return;
    }
    let path = output_dir().join(name);
    let tmp = path.with_extension("part");
    match std::fs::write(&tmp, contents).and_then(|_| std::fs::rename(&tmp, &path)) {
        Ok(()) => log::info!("automation: wrote {}", path.display()),
        Err(e) => log::warn!("automation: failed to write {}: {e:?}", path.display()),
    }
}

fn descendant<T: IsA<gtk::Widget>>(widget: &gtk::Widget) -> Option<T> {
    if let Some(found) = widget.downcast_ref::<T>() {
        return Some(found.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = descendant::<T>(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

impl Application {
    /// Registers development-only automation actions. No-op on release builds.
    pub(crate) fn setup_automation(&self) {
        if config::PROFILE != "Devel" {
            return;
        }

        log::info!(
            "Automation bridge enabled; artifacts dir: {}",
            output_dir().display()
        );

        self.add_auto_action(
            "auto-screenshot",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let name = p
                    .and_then(|p| p.get::<String>())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "screenshot".to_owned());
                app.auto_screenshot(&name);
            },
        );
        self.add_auto_action("auto-state", None, |app, _| app.auto_state());
        self.add_auto_action("auto-list-chats", None, |app, _| app.auto_list_chats());
        self.add_auto_action(
            "auto-open-chat",
            Some(glib::VariantTy::INT64),
            |app, p| {
                if let Some(chat_id) = p.and_then(|p| p.get::<i64>()) {
                    app.auto_open_chat(chat_id);
                }
            },
        );
        self.add_auto_action(
            "auto-send-text",
            Some(glib::VariantTy::STRING),
            |app, p| {
                if let Some(text) = p.and_then(|p| p.get::<String>()) {
                    app.auto_send_text(&text);
                }
            },
        );
        self.add_auto_action(
            "auto-set-boolean",
            Some(glib::VariantTy::new("(sb)").unwrap()),
            |_, p| {
                if let Some((key, value)) = p.and_then(|p| p.get::<(String, bool)>()) {
                    let settings = gio::Settings::new(config::APP_ID);
                    if let Err(e) = settings.set_boolean(&key, value) {
                        log::warn!("auto-set-boolean({key}): {e}");
                    }
                }
            },
        );
        self.add_auto_action(
            "auto-set-string",
            Some(glib::VariantTy::new("(ss)").unwrap()),
            |_, p| {
                if let Some((key, value)) = p.and_then(|p| p.get::<(String, String)>()) {
                    let settings = gio::Settings::new(config::APP_ID);
                    if let Err(e) = settings.set_string(&key, &value) {
                        log::warn!("auto-set-string({key}): {e}");
                    }
                }
            },
        );
        self.add_auto_action("auto-close-window", None, |app, _| {
            if let Some(window) = app.maybe_main_window() {
                window.close();
            }
        });
        self.add_auto_action(
            "auto-submit-phone",
            Some(glib::VariantTy::STRING),
            |app, p| {
                if let Some(phone) = p.and_then(|p| p.get::<String>()) {
                    app.auto_submit_phone(phone);
                }
            },
        );
        self.add_auto_action(
            "auto-submit-code",
            Some(glib::VariantTy::STRING),
            |app, p| {
                if let Some(code) = p.and_then(|p| p.get::<String>()) {
                    app.auto_submit_code(code);
                }
            },
        );
    }

    fn add_auto_action(
        &self,
        name: &str,
        parameter_type: Option<&glib::VariantTy>,
        handler: impl Fn(&Application, Option<&glib::Variant>) + 'static,
    ) {
        let action = gio::SimpleAction::new(name, parameter_type);
        action.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, parameter| handler(&app, parameter)
        ));
        self.add_action(&action);
    }

    fn active_client(&self) -> Option<model::Client> {
        let window = self.maybe_main_window()?;
        let manager = window.client_manager_view().client_manager();
        manager
            .item(0)
            .and_downcast::<model::Client>()
    }

    fn active_session(&self) -> Option<model::ClientStateSession> {
        self.active_client()?
            .state()
            .and_downcast::<model::ClientStateSession>()
    }

    fn auto_screenshot(&self, name: &str) {
        let Some(window) = self.maybe_main_window() else {
            return;
        };
        let Some(renderer) = window.renderer() else {
            log::warn!("auto-screenshot: window is not realized");
            return;
        };
        let paintable = gtk::WidgetPaintable::new(Some(&window));
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, window.width() as f64, window.height() as f64);
        let Some(node) = snapshot.to_node() else {
            return;
        };
        let texture = renderer.render_texture(&node, None);
        write_artifact(&format!("{name}.png"), &texture.save_to_png_bytes());
    }

    fn auto_list_chats(&self) {
        let mut out = String::new();
        if let Some(session) = self.active_session() {
            let list = session.main_chat_list();
            for i in 0..list.n_items() {
                if let Some(item) = list.item(i).and_downcast::<model::ChatListItem>() {
                    let chat = item.chat_();
                    let title = chat.title().replace(['\t', '\n'], " ");
                    out.push_str(&format!("{}\t{}\t{}\n", chat.id(), title, chat.unread_count()));
                }
            }
        }
        write_artifact("chats.txt", out.as_bytes());
    }

    fn auto_open_chat(&self, chat_id: ChatId) {
        let (Some(window), Some(client)) = (self.maybe_main_window(), self.active_client()) else {
            return;
        };
        window.select_chat(client.id(), chat_id);
    }

    fn auto_send_text(&self, text: &str) {
        let Some(window) = self.maybe_main_window() else {
            return;
        };
        if let Some(bar) = descendant::<ui::ChatActionBar>(window.upcast_ref()) {
            bar.prefill_text(text);
            let _ = bar.activate_action("chat-action-bar.send-text-message", None);
        }
    }

    fn auto_submit_phone(&self, phone: String) {
        let Some(client) = self.active_client() else {
            return;
        };
        if let Some(auth) = client.state().and_downcast::<model::ClientStateAuth>() {
            if let Some(state) = auth
                .state()
                .and_downcast::<model::ClientStateAuthPhoneNumber>()
            {
                utils::spawn(async move {
                    let _ = state.send_phone_number(&phone).await;
                });
            }
        }
    }

    fn auto_submit_code(&self, code: String) {
        let Some(client) = self.active_client() else {
            return;
        };
        if let Some(auth) = client.state().and_downcast::<model::ClientStateAuth>() {
            if let Some(state) = auth.state().and_downcast::<model::ClientStateAuthCode>() {
                utils::spawn(async move {
                    if let Err(e) = state.send_code(code).await {
                        log::warn!("auto-submit-code failed: {e:?}");
                    }
                });
            }
        }
    }

    fn auto_state(&self) {
        let mut out = String::new();
        if let Some(client) = self.active_client() {
            let state_name = client
                .state()
                .map(|s| s.type_().name().to_owned())
                .unwrap_or_else(|| "None".to_owned());
            out.push_str(&format!("client-state\t{state_name}\n"));
            if let Some(auth) = client.state().and_downcast::<model::ClientStateAuth>() {
                let auth_name = auth
                    .state()
                    .map(|s| s.type_().name().to_owned())
                    .unwrap_or_else(|| "None".to_owned());
                out.push_str(&format!("auth-state\t{auth_name}\n"));
            }
        } else {
            out.push_str("client-state\tNone\n");
        }

        if let Some(window) = self.maybe_main_window() {
            if let Some(history) = descendant::<ui::ChatHistory>(window.upcast_ref()) {
                if let Some(chat) = history.chat() {
                    let title = chat.title().replace(['\t', '\n'], " ");
                    out.push_str(&format!("open-chat\t{}\t{}\n", chat.id(), title));
                }
                if let Some(list_view) = descendant::<gtk::ListView>(history.upcast_ref()) {
                    if let Some(model) = list_view.model() {
                        for i in (0..model.n_items()).rev() {
                            if let Some(item) = model.item(i).and_downcast::<model::ChatHistoryItem>() {
                                if let Some(message) = item.message() {
                                    let text = strings::message_content(&message)
                                        .replace(['\t', '\n'], " ");
                                    out.push_str(&format!("message\t{}\t{}\n", message.id(), text));
                                    out.push_str(&format!(
                                        "archive\t{}\t{}\t{}\n",
                                        message.id(),
                                        if message.is_deleted() { "deleted" } else { "-" },
                                        if message.is_edited() { "edited" } else { "-" },
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }

        write_artifact("state.txt", out.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_names_reject_path_traversal() {
        assert!(is_artifact_name("state.txt"));
        assert!(is_artifact_name("shot-01_a.png"));
        assert!(!is_artifact_name(""));
        assert!(!is_artifact_name(".hidden"));
        assert!(!is_artifact_name("../escape.txt"));
        assert!(!is_artifact_name("sub/dir.png"));
    }
}
