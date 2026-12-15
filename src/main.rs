// TODO: This has been added because of the gettext macros. Remove this
// when the macros are either fixed or removed (check #94).
#![allow(clippy::format_push_string)]

mod application;
mod automation;
mod ui;
#[rustfmt::skip]
#[allow(clippy::all)]
mod config;
mod expressions;
mod file_verifier;
mod i18n;
mod link_handler;
mod media_playback;
mod model;
#[cfg(feature = "showcase")]
mod showcase;
mod strings;
mod texture_cache;
mod tgs_renderer;
mod types;
mod utils;
mod voice_recorder;
mod web_app_storage;

use std::borrow::Cow;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::OnceLock;

use gettextrs::gettext;
use gettextrs::LocaleCategory;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use temp_dir::TempDir;

use self::application::Application;

pub(crate) static APPLICATION_OPTS: OnceLock<ApplicationOptions> = OnceLock::new();
pub(crate) static TEMP_DIR: OnceLock<PathBuf> = OnceLock::new();

fn main() -> glib::ExitCode {
    ensure_uninstalled_gsettings_schema_dir();

    let app = setup_cli(Application::default());

    // Command line handling
    app.connect_handle_local_options(|_, dict| {
        if dict.contains("version") {
            // Print version ...
            println!("telegram-adwaita {}", config::VERSION);
            // ... and exit application.
            ControlFlow::Break(glib::ExitCode::SUCCESS)
        } else {
            adw::init().expect("Failed to init GTK/libadwaita");
            ui::init();

            // Prepare i18n
            // SAFETY: Called once during single-threaded startup before spawning worker threads.
            unsafe {
                gettextrs::setlocale(LocaleCategory::LcAll, "");
            }
            gettextrs::bindtextdomain(config::GETTEXT_PACKAGE, config::LOCALEDIR)
                .expect("Unable to bind the text domain");
            gettextrs::textdomain(config::GETTEXT_PACKAGE)
                .expect("Unable to switch to the text domain");

            glib::set_application_name("Telegram Adwaita");

            gio::resources_register(&load_resource(
                config::RESOURCES_FILE,
                &[
                    "../data/resources/resources.gresource",
                    "resources.gresource",
                    "../../_build/data/resources/resources.gresource",
                ],
                "resources.gresource",
                "Could not load gresource file",
            ));
            gio::resources_register(&load_resource(
                config::UI_RESOURCES_FILE,
                &[
                    "ui/ui-resources.gresource",
                    "ui-resources.gresource",
                    "../../_build/src/ui/ui-resources.gresource",
                ],
                "ui-resources.gresource",
                "Could not load UI gresource file",
            ));

            if let Some(out_dir) = dict.lookup::<String>("capture-showcase").unwrap() {
                #[cfg(feature = "showcase")]
                {
                    let path = PathBuf::from(out_dir);
                    return match showcase::run_capture_showcase(&path) {
                        Ok(()) => ControlFlow::Break(glib::ExitCode::SUCCESS),
                        Err(e) => {
                            eprintln!("Failed to capture showcase: {e:?}");
                            ControlFlow::Break(glib::ExitCode::FAILURE)
                        }
                    };
                }
                #[cfg(not(feature = "showcase"))]
                {
                    let _ = out_dir;
                    eprintln!("--capture-showcase requires building with `--features showcase`");
                    return ControlFlow::Break(glib::ExitCode::FAILURE);
                }
            }

            let log_level = match dict.lookup::<String>("log-level").unwrap() {
                Some(level) => log::Level::from_str(&level).expect("Error on parsing log-level"),
                // Standard log levels if not specified by user
                None => log::Level::Warn,
            };

            let mut application_opts = ApplicationOptions::default();

            std::env::set_var("RUST_LOG", log_level.as_str());
            pretty_env_logger::init();

            if dict.contains("test-dc") {
                application_opts.test_dc = true;
            }

            let client_id = dict.lookup("client-id").unwrap();
            let client_secret = dict.lookup("client-secret").unwrap();

            match (client_id, client_secret) {
                (Some(client_id), Some(client_secret)) => {
                    application_opts.client_id = client_id;
                    application_opts.client_secret = Cow::Owned(client_secret);
                }
                (None, None) => {
                    match (
                        std::env::var("TELEGRAM_API_ID"),
                        std::env::var("TELEGRAM_API_HASH"),
                    ) {
                        (Ok(env_id), Ok(env_hash)) if !env_id.is_empty() && !env_hash.is_empty() => {
                            match env_id.parse::<i32>() {
                                Ok(id) => {
                                    application_opts.client_id = id;
                                    application_opts.client_secret = Cow::Owned(env_hash);
                                }
                                Err(e) => {
                                    log::error!("Invalid TELEGRAM_API_ID: {e}");
                                    return ControlFlow::Break(glib::ExitCode::FAILURE);
                                }
                            }
                        }
                        (Ok(_), Err(_)) | (Err(_), Ok(_)) => {
                            log::error!(
                                "Both TELEGRAM_API_ID and TELEGRAM_API_HASH must be set together"
                            );
                            return ControlFlow::Break(glib::ExitCode::FAILURE);
                        }
                        _ => (),
                    }
                }
                _ => {
                    log::error!("Both client-id and client-secret must be set together");
                    return ControlFlow::Break(glib::ExitCode::FAILURE);
                }
            };

            APPLICATION_OPTS.set(application_opts).unwrap();

            ControlFlow::Continue(())
        }
    });

    // Create temp directory.
    // This value must live during the entire execution of the app.
    let temp_dir = TempDir::with_prefix("telegram-adwaita");
    match &temp_dir {
        Ok(temp_dir) => {
            TEMP_DIR.set(temp_dir.path().to_path_buf()).unwrap();
        }
        Err(e) => {
            log::warn!("Error creating temp directory: {e:?}");
        }
    }

    app.run()
}

/// Global options for the application
#[derive(Debug)]
pub(crate) struct ApplicationOptions {
    pub(crate) data_dir: PathBuf,
    pub(crate) test_dc: bool,
    pub(crate) client_id: i32,
    pub(crate) client_secret: Cow<'static, str>,
}
impl Default for ApplicationOptions {
    fn default() -> Self {
        Self {
            data_dir: glib::user_data_dir().join("telegram-adwaita"),
            test_dc: Default::default(),
            client_id: config::TG_API_ID,
            client_secret: Cow::Borrowed(config::TG_API_HASH),
        }
    }
}

fn load_resource(
    installed_path: &str,
    exe_relative_paths: &[&str],
    filename: &str,
    err_msg: &str,
) -> gio::Resource {
    if Path::new(installed_path).exists() {
        return gio::Resource::load(installed_path).expect(err_msg);
    }

    if let Some(data_dir) = std::env::var_os("TELEGRAM_ADWAITA_DATA_DIR") {
        let candidate = PathBuf::from(data_dir).join(filename);
        if candidate.exists() {
            return gio::Resource::load(&candidate).expect(err_msg);
        }
    }

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            for rel in exe_relative_paths {
                let candidate = exe_dir.join(rel);
                if candidate.exists() {
                    return gio::Resource::load(&candidate).expect(err_msg);
                }
            }
        }
    }

    gio::Resource::load(installed_path).expect(err_msg)
}

fn ensure_uninstalled_gsettings_schema_dir() {
    if std::env::var_os("GSETTINGS_SCHEMA_DIR").is_some() {
        return;
    }

    if Path::new(config::PKGDATADIR).exists() {
        return;
    }

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            for rel in ["../data", "../../_build/data"] {
                let candidate = exe_dir.join(rel);
                if candidate.join("gschemas.compiled").exists() {
                    std::env::set_var("GSETTINGS_SCHEMA_DIR", candidate);
                    return;
                }
            }
        }
    }
}

fn setup_cli<A: IsA<gio::Application>>(app: A) -> A {
    app.add_main_option(
        "version",
        b'v'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        &gettext("Prints application version"),
        None,
    );

    app.add_main_option(
        "log-level",
        b'l'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        &gettext("Specify the minimum log level"),
        Some("error|warn|info|debug|trace"),
    );

    app.add_main_option(
        "client-id",
        b'c'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::Int,
        &gettext("Override the builtin client id"),
        None,
    );

    app.add_main_option(
        "client-secret",
        b's'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        &gettext("Override the builtin client secret"),
        None,
    );

    app.add_main_option(
        "test-dc",
        b't'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        &gettext("Whether to use a test data center on first account"),
        None,
    );

    app.add_main_option(
        "capture-showcase",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        &gettext("Render UI showcase screenshots and animations into DIR and exit"),
        Some("DIR"),
    );

    app
}

#[cfg(test)]
mod tests {
    #[test]
    fn tdlib_gift_deserializes_without_background_field() {
        let json = serde_json::json!({
            "@type": "gift",
            "id": "1234567890",
            "publisher_chat_id": 0,
            "sticker": {
                "@type": "sticker",
                "id": "1",
                "set_id": "2",
                "width": 512,
                "height": 512,
                "emoji": "🎁",
                "format": { "@type": "stickerFormatWebp" },
                "full_type": { "@type": "stickerFullTypeRegular" },
                "sticker": {
                    "@type": "file",
                    "id": 10,
                    "size": 100,
                    "expected_size": 100,
                    "local": { "@type": "localFile" },
                    "remote": { "@type": "remoteFile" }
                }
            },
            "star_count": 25,
            "default_sell_star_count": 21,
            "upgrade_star_count": 0,
            "upgrade_variant_count": 0,
            "has_colors": false,
            "is_for_birthday": false,
            "is_premium": false,
            "next_send_date": 0,
            "first_send_date": 0,
            "last_send_date": 0
        });

        let gift: tdlib::types::Gift =
            serde_json::from_value(json).expect("Gift without `background` must deserialize");
        assert_eq!(gift.id, 1234567890);
        assert_eq!(gift.background, Default::default());
    }

    #[test]
    fn tdlib_gift_deserializes_with_null_and_missing_defaultable_fields() {
        let json = serde_json::json!({
            "@type": "gift",
            "id": "42",
            "sticker": {
                "@type": "sticker",
                "format": { "@type": "stickerFormatWebp" },
                "full_type": { "@type": "stickerFullTypeRegular" },
                "sticker": { "@type": "file" }
            },
            "background": null
        });

        let gift: tdlib::types::Gift = serde_json::from_value(json)
            .expect("Gift with null background and omitted defaultable fields must deserialize");
        assert_eq!(gift.id, 42);
        assert_eq!(gift.background, Default::default());
    }
}
