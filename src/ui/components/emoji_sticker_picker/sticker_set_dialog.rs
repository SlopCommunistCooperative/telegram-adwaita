use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui::components::sticker::Sticker;
use crate::utils;

/// Opens an `adw::Dialog` previewing a Telegram sticker pack and allowing the user
/// to add or remove the pack via `ClientStateSession::change_sticker_set`.
pub(crate) fn show_sticker_set_dialog(
    parent: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    set_id: i64,
) {
    if set_id == 0 {
        return;
    }

    let dialog = adw::Dialog::builder()
        .title(gettext("Sticker Pack"))
        .content_width(420)
        .content_height(520)
        .build();

    let toolbar_view = adw::ToolbarView::new();
    let window_title = adw::WindowTitle::new(&gettext("Sticker Pack"), "");
    let header_bar = adw::HeaderBar::builder().title_widget(&window_title).build();
    toolbar_view.add_top_bar(&header_bar);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .build();

    let body_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();

    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .margin_top(48)
        .build();

    let status_label = gtk::Label::builder()
        .css_classes(["dim-label"])
        .halign(gtk::Align::Center)
        .margin_top(48)
        .visible(false)
        .build();

    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .max_children_per_line(5)
        .min_children_per_line(4)
        .row_spacing(8)
        .column_spacing(8)
        .valign(gtk::Align::Start)
        .visible(false)
        .build();

    body_box.append(&spinner);
    body_box.append(&status_label);
    body_box.append(&flow);
    scrolled.set_child(Some(&body_box));
    toolbar_view.set_content(Some(&scrolled));

    let action_btn = gtk::Button::builder()
        .label(gettext("Loading…"))
        .sensitive(false)
        .hexpand(true)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .build();
    let bottom_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .build();
    bottom_bar.append(&action_btn);
    toolbar_view.add_bottom_bar(&bottom_bar);

    dialog.set_child(Some(&toolbar_view));

    let dialog_stickers: Rc<RefCell<Vec<glib::WeakRef<Sticker>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let is_installed_state: Rc<Cell<bool>> = Rc::new(Cell::new(false));

    dialog.connect_closed(clone!(
        #[strong]
        dialog_stickers,
        move |_| {
            let list = dialog_stickers.borrow().clone();
            for weak in list {
                if let Some(s) = weak.upgrade() {
                    s.pause_animation();
                }
            }
        }
    ));

    action_btn.connect_clicked(clone!(
        #[weak]
        session,
        #[weak]
        action_btn,
        #[strong]
        is_installed_state,
        move |_| {
            let target_install = !is_installed_state.get();
            action_btn.set_sensitive(false);

            utils::spawn(clone!(
                #[weak]
                session,
                #[weak]
                action_btn,
                #[strong]
                is_installed_state,
                async move {
                    match session
                        .change_sticker_set(set_id, target_install, false)
                        .await
                    {
                        Ok(()) => {
                            is_installed_state.set(target_install);
                            update_pack_action_button(&action_btn, target_install);
                        }
                        Err(e) => {
                            log::warn!("Failed to update sticker set {set_id}: {e:?}");
                        }
                    }
                    action_btn.set_sensitive(true);
                }
            ));
        }
    ));

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        session,
        #[weak]
        window_title,
        #[weak]
        spinner,
        #[weak]
        status_label,
        #[weak]
        flow,
        #[weak]
        action_btn,
        #[strong]
        dialog_stickers,
        #[strong]
        is_installed_state,
        async move {
            let res = session.get_sticker_set(set_id).await;
            spinner.set_spinning(false);
            spinner.set_visible(false);

            match res {
                Ok(set) => {
                    dialog.set_title(&set.title);
                    window_title.set_title(&set.title);
                    let count_str = set.stickers.len().to_string();
                    window_title.set_subtitle(&gettext_f(
                        "{count} stickers",
                        &[("count", &count_str)],
                    ));

                    is_installed_state.set(set.is_installed);
                    update_pack_action_button(&action_btn, set.is_installed);
                    action_btn.set_sensitive(true);

                    for sticker in set.stickers {
                        let s = Sticker::with_size_static(68);
                        s.update_sticker(sticker.clone(), false, session.clone());
                        if !sticker.emoji.is_empty() {
                            s.set_tooltip_text(Some(&sticker.emoji));
                        }
                        dialog_stickers.borrow_mut().push(s.downgrade());
                        flow.insert(&s, -1);
                    }
                    flow.set_visible(true);
                }
                Err(e) => {
                    log::warn!("Failed to load sticker set {set_id}: {e:?}");
                    status_label.set_label(&gettext("Failed to load sticker pack"));
                    status_label.set_visible(true);
                }
            }
        }
    ));

    dialog.present(Some(parent.as_ref()));
}

fn update_pack_action_button(button: &gtk::Button, is_installed: bool) {
    button.remove_css_class("suggested-action");
    button.remove_css_class("destructive-action");
    if is_installed {
        button.set_label(&gettext("Remove Stickers"));
        button.add_css_class("destructive-action");
    } else {
        button.set_label(&gettext("Add Stickers"));
        button.add_css_class("suggested-action");
    }
}
