use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::super::PreferencesDialog;
use crate::model;
use crate::utils;

const MB: i64 = 1024 * 1024;
const AUTO_DOWNLOAD_MAX_SIZES_MB: &[i64] = &[1, 5, 10, 25, 50, 100];

fn nearest_max_size_index(settings: &tdlib::types::AutoDownloadSettings) -> u32 {
    let reference = [
        settings.max_video_file_size,
        settings.max_other_file_size,
        i64::from(settings.max_photo_file_size),
    ]
    .into_iter()
    .filter(|&v| v > 0)
    .max()
    .unwrap_or(10 * MB);

    AUTO_DOWNLOAD_MAX_SIZES_MB
        .iter()
        .enumerate()
        .min_by_key(|&(_, mb)| (mb * MB - reference).abs())
        .map(|(idx, _)| idx as u32)
        .unwrap_or(2)
}

#[derive(Clone)]
struct AutoDownloadControls {
    preset_row: glib::WeakRef<adw::ComboRow>,
    master_row: glib::WeakRef<adw::SwitchRow>,
    photos_row: glib::WeakRef<adw::SwitchRow>,
    videos_row: glib::WeakRef<adw::SwitchRow>,
    files_row: glib::WeakRef<adw::SwitchRow>,
    max_size_row: glib::WeakRef<adw::ComboRow>,
    preload_videos_row: glib::WeakRef<adw::SwitchRow>,
    preload_audio_row: glib::WeakRef<adw::SwitchRow>,
}

impl AutoDownloadControls {
    fn set_controls_sensitive(&self, master_enabled: bool) {
        for row in [
            &self.photos_row,
            &self.videos_row,
            &self.files_row,
            &self.preload_videos_row,
            &self.preload_audio_row,
        ] {
            if let Some(w) = row.upgrade() {
                w.set_sensitive(master_enabled);
            }
        }
        if let Some(w) = self.max_size_row.upgrade() {
            w.set_sensitive(master_enabled);
        }
    }

    fn apply_preset_to_ui(&self, s: &tdlib::types::AutoDownloadSettings) {
        if let Some(w) = self.master_row.upgrade() {
            w.set_active(s.is_auto_download_enabled);
        }
        if let Some(w) = self.photos_row.upgrade() {
            w.set_active(s.max_photo_file_size > 0);
        }
        if let Some(w) = self.videos_row.upgrade() {
            w.set_active(s.max_video_file_size > 0);
        }
        if let Some(w) = self.files_row.upgrade() {
            w.set_active(s.max_other_file_size > 0);
        }
        if let Some(w) = self.max_size_row.upgrade() {
            w.set_selected(nearest_max_size_index(s));
        }
        if let Some(w) = self.preload_videos_row.upgrade() {
            w.set_active(s.preload_large_videos);
        }
        if let Some(w) = self.preload_audio_row.upgrade() {
            w.set_active(s.preload_next_audio);
        }
        self.set_controls_sensitive(s.is_auto_download_enabled);
    }

    fn build_settings(
        &self,
        baseline: Option<&tdlib::types::AutoDownloadSettings>,
    ) -> tdlib::types::AutoDownloadSettings {
        let max_idx = self
            .max_size_row
            .upgrade()
            .map(|w| w.selected() as usize)
            .unwrap_or(2);
        let max_mb = AUTO_DOWNLOAD_MAX_SIZES_MB
            .get(max_idx)
            .copied()
            .unwrap_or(10);
        let max_bytes = max_mb * MB;
        let max_photo_bytes = max_bytes.min(i64::from(i32::MAX)) as i32;
        let base = baseline.cloned().unwrap_or_default();

        let is_active = |r: &glib::WeakRef<adw::SwitchRow>| -> bool {
            r.upgrade().is_some_and(|w| w.is_active())
        };

        tdlib::types::AutoDownloadSettings {
            is_auto_download_enabled: is_active(&self.master_row),
            max_photo_file_size: if is_active(&self.photos_row) {
                max_photo_bytes
            } else {
                0
            },
            max_video_file_size: if is_active(&self.videos_row) {
                max_bytes
            } else {
                0
            },
            max_other_file_size: if is_active(&self.files_row) {
                max_bytes
            } else {
                0
            },
            video_upload_bitrate: base.video_upload_bitrate,
            preload_large_videos: is_active(&self.preload_videos_row),
            preload_next_audio: is_active(&self.preload_audio_row),
            preload_stories: base.preload_stories,
            use_less_data_for_calls: base.use_less_data_for_calls,
        }
    }
}

pub(super) fn build_auto_download_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Automatic Media Download"))
        .build();

    let preset_labels = [
        gettext("Low"),
        gettext("Medium"),
        gettext("High"),
        gettext("Custom"),
    ];
    let preset_refs: Vec<&str> = preset_labels.iter().map(String::as_str).collect();
    let preset_row = adw::ComboRow::builder()
        .title(gettext("Auto-Download Preset"))
        .model(&gtk::StringList::new(&preset_refs))
        .selected(2)
        .sensitive(false)
        .build();

    let master_row = adw::SwitchRow::builder()
        .title(gettext("Auto-Download Media"))
        .sensitive(false)
        .build();
    let photos_row = adw::SwitchRow::builder()
        .title(gettext("Photos"))
        .sensitive(false)
        .build();
    let videos_row = adw::SwitchRow::builder()
        .title(gettext("Videos"))
        .sensitive(false)
        .build();
    let files_row = adw::SwitchRow::builder()
        .title(glib::markup_escape_text(&gettext("Files & Documents")))
        .sensitive(false)
        .build();

    let max_size_labels: Vec<String> = AUTO_DOWNLOAD_MAX_SIZES_MB
        .iter()
        .map(|&mb| format!("{mb} MB"))
        .collect();
    let max_size_refs: Vec<&str> = max_size_labels.iter().map(String::as_str).collect();
    let max_size_row = adw::ComboRow::builder()
        .title(gettext("Max File Size"))
        .model(&gtk::StringList::new(&max_size_refs))
        .selected(2)
        .sensitive(false)
        .build();

    let preload_videos_row = adw::SwitchRow::builder()
        .title(gettext("Preload Large Videos"))
        .sensitive(false)
        .build();
    let preload_audio_row = adw::SwitchRow::builder()
        .title(gettext("Preload Next Audio"))
        .sensitive(false)
        .build();

    group.add(&preset_row);
    group.add(&master_row);
    group.add(&photos_row);
    group.add(&videos_row);
    group.add(&files_row);
    group.add(&max_size_row);
    group.add(&preload_videos_row);
    group.add(&preload_audio_row);

    let controls = AutoDownloadControls {
        preset_row: preset_row.downgrade(),
        master_row: master_row.downgrade(),
        photos_row: photos_row.downgrade(),
        videos_row: videos_row.downgrade(),
        files_row: files_row.downgrade(),
        max_size_row: max_size_row.downgrade(),
        preload_videos_row: preload_videos_row.downgrade(),
        preload_audio_row: preload_audio_row.downgrade(),
    };

    let loading = Rc::new(Cell::new(true));
    let presets_state: Rc<RefCell<Option<tdlib::types::AutoDownloadSettingsPresets>>> =
        Rc::new(RefCell::new(None));

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(glib::clone!(
            #[weak]
            dialog,
            #[strong]
            controls,
            #[strong]
            loading,
            #[strong]
            presets_state,
            async move {
                match model::SettingsDomain::new(client_id)
                    .get_auto_download_settings_presets()
                    .await
                {
                    Ok(presets) => {
                        loading.set(true);
                        if let Some(w) = controls.preset_row.upgrade() {
                            w.set_selected(2);
                            w.set_sensitive(true);
                        }
                        if let Some(w) = controls.master_row.upgrade() {
                            w.set_sensitive(true);
                        }
                        controls.apply_preset_to_ui(&presets.high);
                        *presets_state.borrow_mut() = Some(presets);
                        loading.set(false);
                    }
                    Err(err) => {
                        dialog.show_error_toast(
                            &gettext("Failed to load auto-download presets"),
                            &err,
                        );
                    }
                }
            }
        ));
    }

    let send_settings = {
        let dialog = dialog.downgrade();
        move |settings_to_apply: tdlib::types::AutoDownloadSettings| {
            let Some(dialog) = dialog.upgrade() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                async move {
                    let settings_domain = model::SettingsDomain::new(client_id);
                    if let Err(err) = settings_domain
                        .set_auto_download_settings(
                            settings_to_apply.clone(),
                            tdlib::enums::NetworkType::WiFi,
                        )
                        .await
                    {
                        dialog.show_error_toast(
                            &gettext("Failed to update Wi-Fi auto-download settings"),
                            &err,
                        );
                        return;
                    }
                    if let Err(err) = settings_domain
                        .set_auto_download_settings(
                            settings_to_apply,
                            tdlib::enums::NetworkType::Other,
                        )
                        .await
                    {
                        dialog.show_error_toast(
                            &gettext("Failed to update auto-download settings"),
                            &err,
                        );
                    }
                }
            ));
        }
    };

    preset_row.connect_selected_notify({
        let controls = controls.clone();
        let loading = loading.clone();
        let presets_state = presets_state.clone();
        let send_settings = send_settings.clone();
        move |row| {
            if loading.get() {
                return;
            }
            let borrowed = presets_state.borrow();
            let Some(presets) = borrowed.as_ref() else {
                return;
            };
            let settings_to_apply = match row.selected() {
                0 => {
                    loading.set(true);
                    controls.apply_preset_to_ui(&presets.low);
                    loading.set(false);
                    presets.low.clone()
                }
                1 => {
                    loading.set(true);
                    controls.apply_preset_to_ui(&presets.medium);
                    loading.set(false);
                    presets.medium.clone()
                }
                2 => {
                    loading.set(true);
                    controls.apply_preset_to_ui(&presets.high);
                    loading.set(false);
                    presets.high.clone()
                }
                _ => controls.build_settings(Some(&presets.high)),
            };
            send_settings(settings_to_apply);
        }
    });

    let on_custom_change = {
        let controls = controls.clone();
        let loading = loading.clone();
        let presets_state = presets_state.clone();
        let send_settings = send_settings;
        move || {
            if loading.get() {
                return;
            }
            loading.set(true);
            if let Some(w) = controls.preset_row.upgrade() {
                w.set_selected(3);
            }
            let master_active = controls.master_row.upgrade().is_some_and(|w| w.is_active());
            controls.set_controls_sensitive(master_active);
            loading.set(false);

            let borrowed = presets_state.borrow();
            let baseline = borrowed.as_ref().map(|p| &p.high);
            let settings_to_apply = controls.build_settings(baseline);
            send_settings(settings_to_apply);
        }
    };

    for switch in [
        &master_row,
        &photos_row,
        &videos_row,
        &files_row,
        &preload_videos_row,
        &preload_audio_row,
    ] {
        let cb = on_custom_change.clone();
        switch.connect_active_notify(move |_| cb());
    }

    max_size_row.connect_selected_notify(move |_| on_custom_change());

    group
}
