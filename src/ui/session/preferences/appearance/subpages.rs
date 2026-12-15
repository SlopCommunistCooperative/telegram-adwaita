use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::super::PreferencesDialog;
use crate::model;
use crate::ui;
use crate::utils;

pub(super) fn open_cloud_backgrounds_subpage(dialog: &PreferencesDialog) {
    let Some(client_id) = dialog.client_id() else {
        dialog.show_toast(&gettext("No active session"));
        return;
    };

    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Installed Backgrounds"))
        .description(gettext("Backgrounds synced with your Telegram account"))
        .build();

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading backgrounds…"))
        .build();
    let spinner = gtk::Spinner::builder().spinning(true).build();
    loading_row.add_suffix(&spinner);
    group.add(&loading_row);
    page.add(&group);

    dialog.push_preferences_subpage(&gettext("Cloud Backgrounds"), &page);

    let for_dark = adw::StyleManager::default().is_dark();
    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        group,
        #[weak]
        loading_row,
        async move {
            match model::SettingsDomain::new(client_id)
                .get_installed_backgrounds(for_dark)
                .await
            {
                Ok(data) => {
                    group.remove(&loading_row);
                    if data.backgrounds.is_empty() {
                        let empty = adw::ActionRow::builder()
                            .title(gettext("No installed backgrounds"))
                            .build();
                        group.add(&empty);
                        return;
                    }

                    for bg in data.backgrounds {
                        let row = build_background_row(&dialog, bg, client_id, for_dark);
                        group.add(&row);
                    }
                }
                Err(err) => {
                    group.remove(&loading_row);
                    let err_row = adw::ActionRow::builder()
                        .title(gettext("Could not load cloud backgrounds"))
                        .subtitle(&err.message)
                        .use_markup(false)
                        .build();
                    group.add(&err_row);
                    dialog.show_error_toast(&gettext("Failed to load backgrounds"), &err);
                }
            }
        }
    ));
}

fn build_background_row(
    dialog: &PreferencesDialog,
    bg: tdlib::types::Background,
    client_id: i32,
    for_dark: bool,
) -> adw::ActionRow {
    let type_label = match &bg.r#type {
        tdlib::enums::BackgroundType::Pattern(_) => gettext("Pattern"),
        tdlib::enums::BackgroundType::Fill(fill) => match &fill.fill {
            tdlib::enums::BackgroundFill::Solid(_) => gettext("Solid Fill"),
            tdlib::enums::BackgroundFill::Gradient(_) => gettext("Gradient"),
            tdlib::enums::BackgroundFill::FreeformGradient(_) => gettext("Freeform Gradient"),
        },
        tdlib::enums::BackgroundType::Wallpaper(_) => gettext("Wallpaper"),
        tdlib::enums::BackgroundType::ChatTheme(theme) => {
            format!("{} ({})", gettext("Chat Theme"), theme.theme_name)
        }
    };

    let title = if bg.name.is_empty() {
        format!("{type_label} #{}", bg.id)
    } else {
        bg.name.clone()
    };

    let mut details = vec![type_label];
    if bg.is_default {
        details.push(gettext("Default"));
    }
    if bg.is_dark {
        details.push(gettext("Dark"));
    } else {
        details.push(gettext("Light"));
    }

    let row = adw::ActionRow::builder()
        .title(&title)
        .subtitle(details.join(" · "))
        .use_markup(false)
        .build();

    let swatch = build_background_swatch(&bg);
    row.add_prefix(&swatch);

    let is_chat_theme = matches!(bg.r#type, tdlib::enums::BackgroundType::ChatTheme(_));
    let apply_btn = gtk::Button::builder()
        .label(gettext("Apply"))
        .valign(gtk::Align::Center)
        .sensitive(!is_chat_theme)
        .build();
    apply_btn.add_css_class("flat");
    if is_chat_theme {
        apply_btn.set_tooltip_text(Some(&gettext(
            "Chat themes cannot be set as default background",
        )));
    }

    apply_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        apply_btn,
        move |_| {
            apply_btn.set_sensitive(false);
            let bg_clone = bg.clone();
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                apply_btn,
                async move {
                    let (input_bg, bg_type) = if bg_clone.id != 0 {
                        (
                            Some(tdlib::enums::InputBackground::Remote(
                                tdlib::types::InputBackgroundRemote {
                                    background_id: bg_clone.id,
                                },
                            )),
                            None,
                        )
                    } else {
                        (None, Some(bg_clone.r#type.clone()))
                    };

                    match model::SettingsDomain::new(client_id)
                        .set_default_background(input_bg, bg_type, for_dark)
                        .await
                    {
                        Ok(applied) => {
                            ui::Background::apply_custom_background(&applied);
                            dialog.show_toast(&gettext("Background applied"));
                        }
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to apply background"), &err);
                        }
                    }
                    apply_btn.set_sensitive(true);
                }
            ));
        }
    ));

    row.add_suffix(&apply_btn);
    row
}

fn build_background_swatch(bg: &tdlib::types::Background) -> gtk::DrawingArea {
    let swatch = gtk::DrawingArea::builder()
        .content_width(32)
        .content_height(32)
        .valign(gtk::Align::Center)
        .build();

    let colors = extract_swatch_colors(bg);
    swatch.set_draw_func(move |_, cr, width, height| {
        let w = width as f64;
        let h = height as f64;
        let r = 6.0_f64.min(w / 2.0).min(h / 2.0);

        cr.new_sub_path();
        cr.arc(w - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
        cr.arc(w - r, h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
        cr.arc(
            r,
            h - r,
            r,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        );
        cr.arc(
            r,
            r,
            r,
            std::f64::consts::PI,
            3.0 * std::f64::consts::FRAC_PI_2,
        );
        cr.close_path();

        if colors.len() >= 2 {
            let grad = gtk::cairo::LinearGradient::new(0.0, 0.0, w, h);
            let last = (colors.len() - 1) as f64;
            for (idx, &[red, green, blue]) in colors.iter().enumerate() {
                grad.add_color_stop_rgb(idx as f64 / last, red, green, blue);
            }
            let _ = cr.set_source(&grad);
        } else if let Some(&[red, green, blue]) = colors.first() {
            cr.set_source_rgb(red, green, blue);
        }
        let _ = cr.fill_preserve();

        cr.set_source_rgba(0.5, 0.5, 0.5, 0.35);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });

    swatch
}

fn extract_swatch_colors(bg: &tdlib::types::Background) -> Vec<[f64; 3]> {
    let unpack = |c: i32| -> [f64; 3] {
        [
            ((c >> 16) & 0xFF) as f64 / 255.0,
            ((c >> 8) & 0xFF) as f64 / 255.0,
            (c & 0xFF) as f64 / 255.0,
        ]
    };
    let from_fill = |fill: &tdlib::enums::BackgroundFill| -> Vec<[f64; 3]> {
        match fill {
            tdlib::enums::BackgroundFill::Solid(s) => vec![unpack(s.color)],
            tdlib::enums::BackgroundFill::Gradient(g) => {
                vec![unpack(g.top_color), unpack(g.bottom_color)]
            }
            tdlib::enums::BackgroundFill::FreeformGradient(g) => {
                if g.colors.is_empty() {
                    vec![[0.5, 0.6, 0.8]]
                } else {
                    g.colors.iter().copied().map(unpack).collect()
                }
            }
        }
    };

    match &bg.r#type {
        tdlib::enums::BackgroundType::Pattern(p) => from_fill(&p.fill),
        tdlib::enums::BackgroundType::Fill(f) => from_fill(&f.fill),
        _ => {
            if bg.is_dark {
                vec![unpack(0x4280d7), unpack(0xbc40db)]
            } else {
                vec![unpack(0x94dae9), unpack(0xac96f7)]
            }
        }
    }
}

pub(super) fn open_language_subpage(
    dialog: &PreferencesDialog,
    language_row: &adw::ActionRow,
    settings: gio::Settings,
) {
    let Some(client_id) = dialog.client_id() else {
        dialog.show_toast(&gettext("No active session"));
        return;
    };

    let page = adw::PreferencesPage::new();

    let search_group = adw::PreferencesGroup::new();
    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search languages…"))
        .hexpand(true)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    search_group.add(&search_entry);
    page.add(&search_group);

    let list_group = adw::PreferencesGroup::builder()
        .title(gettext("Available Languages"))
        .build();

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading languages…"))
        .build();
    loading_row.add_suffix(&gtk::Spinner::builder().spinning(true).build());
    list_group.add(&loading_row);
    page.add(&list_group);

    dialog.push_preferences_subpage(&gettext("Language"), &page);

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        language_row,
        #[weak]
        list_group,
        #[weak]
        loading_row,
        #[weak]
        search_entry,
        async move {
            let settings_domain = model::SettingsDomain::new(client_id);
            let current_tdlib_id =
                match settings_domain.get_option_string("language_pack_id").await {
                    Ok(Some(val)) => val,
                    _ => settings.string("language-pack-id").to_string(),
                };

            match settings_domain.get_localization_target_info(false).await {
                Ok(info) => {
                    list_group.remove(&loading_row);

                    let active_id = Rc::new(RefCell::new(current_tdlib_id));
                    type RowEntry = (
                        String,
                        String,
                        glib::WeakRef<adw::ActionRow>,
                        glib::WeakRef<gtk::Image>,
                    );
                    let entries: Rc<RefCell<Vec<RowEntry>>> = Rc::new(RefCell::new(Vec::new()));

                    let add_lang_row =
                        |id: String, title: String, subtitle: String, search_text: String| {
                            let row = adw::ActionRow::builder()
                                .title(&title)
                                .subtitle(&subtitle)
                                .use_markup(false)
                                .activatable(true)
                                .build();
                            let check = gtk::Image::from_icon_name("object-select-symbolic");
                            check.set_visible(*active_id.borrow() == id);
                            row.add_suffix(&check);

                            entries.borrow_mut().push((
                                id.clone(),
                                search_text.to_lowercase(),
                                row.downgrade(),
                                check.downgrade(),
                            ));
                            list_group.add(&row);

                            let display_name = title;
                            row.connect_activated(clone!(
                                #[weak]
                                dialog,
                                #[weak]
                                language_row,
                                #[strong]
                                settings,
                                #[strong]
                                active_id,
                                #[strong]
                                entries,
                                move |_| {
                                    let id_for_rpc = id.clone();
                                    let display_for_rpc = display_name.clone();
                                    utils::spawn(clone!(
                                        #[weak]
                                        dialog,
                                        #[weak]
                                        language_row,
                                        #[strong]
                                        settings,
                                        #[strong]
                                        active_id,
                                        #[strong]
                                        entries,
                                        async move {
                                            let opt_value = if id_for_rpc.is_empty() {
                                                None
                                            } else {
                                                Some(id_for_rpc.clone())
                                            };

                                            match settings_domain
                                                .set_option_string("language_pack_id", opt_value)
                                                .await
                                            {
                                                Ok(()) => {
                                                    if let Err(e) = settings.set_string(
                                                        "language-pack-id",
                                                        &id_for_rpc,
                                                    ) {
                                                        log::warn!(
                                                            "Failed to save language-pack-id: {e:?}"
                                                        );
                                                    }
                                                    *active_id.borrow_mut() = id_for_rpc.clone();
                                                    for (entry_id, _, _, check_weak) in
                                                        entries.borrow().iter()
                                                    {
                                                        if let Some(check_img) =
                                                            check_weak.upgrade()
                                                        {
                                                            check_img.set_visible(
                                                                *entry_id == id_for_rpc,
                                                            );
                                                        }
                                                    }
                                                    language_row.set_subtitle(&display_for_rpc);
                                                    dialog.show_toast(&gettext(
                                                        "Language updated. Restart the app to apply all UI translations.",
                                                    ));
                                                }
                                                Err(err) => {
                                                    dialog.show_error_toast(
                                                        &gettext("Failed to change language"),
                                                        &err,
                                                    );
                                                }
                                            }
                                        }
                                    ));
                                }
                            ));
                        };

                    add_lang_row(
                        String::new(),
                        gettext("System Default"),
                        gettext("Use system locale"),
                        format!("system default {}", gettext("System Default")),
                    );

                    for pack in info.language_packs {
                        let title = format_language_title(&pack);
                        let mut meta = vec![pack.id.clone()];
                        if pack.is_official {
                            meta.push(gettext("Official"));
                        }
                        if pack.is_beta {
                            meta.push(gettext("Beta"));
                        }
                        if pack.total_string_count > 0 {
                            let pct = (pack.translated_string_count as i64 * 100
                                / pack.total_string_count as i64)
                                .clamp(0, 100);
                            meta.push(format!("{pct}%"));
                        }
                        let search_text = format!("{} {} {}", pack.name, pack.native_name, pack.id);
                        add_lang_row(pack.id, title, meta.join(" · "), search_text);
                    }

                    search_entry.connect_search_changed(clone!(
                        #[strong]
                        entries,
                        move |entry| {
                            let query = entry.text().trim().to_lowercase();
                            for (_, search_text, row_weak, _) in entries.borrow().iter() {
                                if let Some(row) = row_weak.upgrade() {
                                    row.set_visible(
                                        query.is_empty() || search_text.contains(&query),
                                    );
                                }
                            }
                        }
                    ));
                }
                Err(err) => {
                    list_group.remove(&loading_row);
                    let err_row = adw::ActionRow::builder()
                        .title(gettext("Could not load available languages"))
                        .subtitle(&err.message)
                        .use_markup(false)
                        .build();
                    list_group.add(&err_row);
                    dialog.show_error_toast(&gettext("Failed to load languages"), &err);
                }
            }
        }
    ));
}

pub(super) fn format_language_title(info: &tdlib::types::LanguagePackInfo) -> String {
    if info.native_name.is_empty() || info.native_name == info.name {
        info.name.clone()
    } else if info.name.is_empty() {
        info.native_name.clone()
    } else {
        format!("{} ({})", info.native_name, info.name)
    }
}
