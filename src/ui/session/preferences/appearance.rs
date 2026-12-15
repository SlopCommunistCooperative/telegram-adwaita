mod subpages;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::utils;

use super::{form_kit, PreferencesDialog};

const COLOR_SCHEME_KEYS: &[&str] = &["default", "light", "dark"];
const BACKGROUND_STYLE_KEYS: &[&str] = &["default", "gradient", "plain"];
const TIME_FORMAT_KEYS: &[&str] = &["system", "24h", "12h"];

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("appearance")
        .title(gettext("Appearance"))
        .icon_name("preferences-desktop-appearance-symbolic")
        .build();

    let settings = dialog.settings();

    page.add(&build_theme_group(&settings));
    page.add(&build_background_group(dialog, &settings));
    page.add(&build_display_group(&settings));
    page.add(&build_messaging_group(&settings));
    page.add(&build_language_group(dialog, &settings));

    page
}

fn build_theme_group(settings: &gio::Settings) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Theme"))
        .build();

    let model = gtk::StringList::new(&[
        &gettext("Follow System"),
        &gettext("Light"),
        &gettext("Dark"),
    ]);

    let color_row = adw::ComboRow::builder()
        .title(gettext("Color Scheme"))
        .subtitle(gettext("Choose light, dark, or match the system style"))
        .model(&model)
        .build();

    form_kit::bind_gsettings_combo(settings, "color-scheme", &color_row, COLOR_SCHEME_KEYS, 0);
    color_row.connect_selected_notify(|row| {
        let adw_scheme = match row.selected() {
            1 => adw::ColorScheme::ForceLight,
            2 => adw::ColorScheme::ForceDark,
            _ => adw::ColorScheme::PreferLight,
        };
        adw::StyleManager::default().set_color_scheme(adw_scheme);
    });

    group.add(&color_row);
    group
}

fn build_background_group(
    dialog: &PreferencesDialog,
    settings: &gio::Settings,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Chat Background"))
        .build();

    let style_model = gtk::StringList::new(&[
        &gettext("Default Gradient & Pattern"),
        &gettext("Gradient Only"),
        &gettext("Plain System Color"),
    ]);

    let style_row = adw::ComboRow::builder()
        .title(gettext("Background Style"))
        .subtitle(gettext(
            "Customize the wallpaper style behind chat messages",
        ))
        .model(&style_model)
        .build();

    form_kit::bind_gsettings_combo(
        settings,
        "chat-background-style",
        &style_row,
        BACKGROUND_STYLE_KEYS,
        0,
    );

    let cloud_bg_row = adw::ActionRow::builder()
        .title(gettext("Cloud Backgrounds"))
        .subtitle(gettext(
            "Browse and apply Telegram wallpapers and gradients",
        ))
        .activatable(true)
        .build();
    cloud_bg_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    cloud_bg_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            subpages::open_cloud_backgrounds_subpage(&dialog);
        }
    ));

    group.add(&style_row);
    group.add(&cloud_bg_row);
    group
}

fn build_display_group(settings: &gio::Settings) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Text & Display")))
        .build();

    let current_scale = settings.int("message-font-scale").clamp(75, 160) as f64;
    let adjustment = gtk::Adjustment::new(current_scale, 75.0, 160.0, 5.0, 10.0, 0.0);
    let font_scale_row = adw::SpinRow::builder()
        .title(gettext("Message Text Size"))
        .subtitle(gettext("Scale chat message text percentage (75%–160%)"))
        .adjustment(&adjustment)
        .digits(0)
        .numeric(true)
        .build();
    form_kit::bind_gsettings_spin(settings, "message-font-scale", &font_scale_row, 75, 160);

    let time_model = gtk::StringList::new(&[
        &gettext("System Default"),
        &gettext("24-Hour"),
        &gettext("12-Hour"),
    ]);
    let time_format_row = adw::ComboRow::builder()
        .title(gettext("Time Format"))
        .subtitle(gettext(
            "Timestamp style used in chat list and message bubbles",
        ))
        .model(&time_model)
        .build();
    form_kit::bind_gsettings_combo(settings, "time-format", &time_format_row, TIME_FORMAT_KEYS, 0);

    let autoplay_row = adw::SwitchRow::builder()
        .title(glib::markup_escape_text(&gettext(
            "Autoplay Animations & GIFs",
        )))
        .subtitle(gettext(
            "Automatically play GIFs and animated media in chat history",
        ))
        .build();
    form_kit::bind_gsettings_switch(settings, "autoplay-animations", &autoplay_row);

    group.add(&font_scale_row);
    group.add(&time_format_row);
    group.add(&autoplay_row);
    group
}

fn build_messaging_group(settings: &gio::Settings) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Messaging"))
        .build();

    let ctrl_enter_row = adw::SwitchRow::builder()
        .title(gettext("Send with Ctrl+Enter"))
        .subtitle(gettext(
            "When enabled, Ctrl+Enter sends messages and Enter inserts a newline",
        ))
        .build();
    form_kit::bind_gsettings_switch(settings, "send-with-ctrl-enter", &ctrl_enter_row);

    group.add(&ctrl_enter_row);
    group
}

fn build_language_group(
    dialog: &PreferencesDialog,
    settings: &gio::Settings,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Language & Translation")))
        .build();

    let saved_id = settings.string("language-pack-id").to_string();
    let initial_subtitle = if saved_id.is_empty() {
        gettext("System Default")
    } else {
        saved_id.clone()
    };

    let language_row = adw::ActionRow::builder()
        .title(gettext("Language"))
        .subtitle(&initial_subtitle)
        .use_markup(false)
        .activatable(true)
        .build();
    language_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    if let Some(client_id) = dialog.client_id() {
        let settings_domain = model::SettingsDomain::new(client_id);
        utils::spawn(clone!(
            #[weak]
            language_row,
            async move {
                if let Ok(Some(id)) = settings_domain.get_option_string("language_pack_id").await {
                    if id.is_empty() {
                        language_row.set_subtitle(&gettext("System Default"));
                        return;
                    }
                    if let Ok(info) = settings_domain.get_language_pack_info(id.clone()).await {
                        let label = subpages::format_language_title(&info);
                        language_row.set_subtitle(&label);
                    } else {
                        language_row.set_subtitle(&id);
                    }
                }
            }
        ));
    }

    language_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[weak]
        language_row,
        #[strong]
        settings,
        move |_| {
            subpages::open_language_subpage(&dialog, &language_row, settings.clone());
        }
    ));

    let translate_row = adw::SwitchRow::builder()
        .title(gettext("Show Translate Button"))
        .subtitle(gettext("Display message translation controls in chats"))
        .build();
    form_kit::bind_gsettings_switch(settings, "show-translate-button", &translate_row);

    group.add(&language_row);
    group.add(&translate_row);
    group
}
