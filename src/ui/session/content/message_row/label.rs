use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use glib::clone;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::ui;

const OBJECT_REPLACEMENT_CHARACTER: char = '\u{FFFC}';
const INDICATORS_SPACING: i32 = 6;

type IndicatorSizeCacheKey = (i32, String, bool, bool, usize);

thread_local! {
    /// Caches measured `(width, height)` of `MessageIndicators` so `GtkListView::bind`
    /// avoids synchronous out-of-band `preferred_size()` layout passes on scroll.
    static INDICATOR_SIZE_CACHE: RefCell<HashMap<IndicatorSizeCacheKey, (i32, i32)>> =
        RefCell::new(HashMap::new());
}

fn cached_indicators_size(indicators: &ui::MessageIndicators) -> (i32, i32) {
    let (info, sending, deleted, reply_digits) = indicators.size_cache_key();
    let key = (indicators.scale_factor(), info, sending, deleted, reply_digits);
    if let Some(hit) = INDICATOR_SIZE_CACHE.with(|c| c.borrow().get(&key).copied()) {
        return hit;
    }

    let (_, nat) = indicators.preferred_size();
    let size = (nat.width(), nat.height());
    if size.0 > 0 && size.1 > 0 {
        INDICATOR_SIZE_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            if map.len() >= 512 {
                map.clear();
            }
            map.insert(key, size);
        });
    }
    size
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/label.ui")]
    pub(crate) struct MessageLabel {
        pub(super) text: RefCell<String>,
        pub(super) indicators: RefCell<Option<ui::MessageIndicators>>,
        pub(super) indicators_size: Cell<Option<(i32, i32)>>,
        pub(super) is_opposite_dir: Cell<bool>,
        #[template_child]
        pub(super) label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageLabel {
        const NAME: &'static str = "PaplMessageLabel";
        type Type = super::MessageLabel;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagelabel");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageLabel {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecString::builder("label")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<ui::MessageIndicators>("indicators")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "label" => obj.set_label(value.get().unwrap()),
                "indicators" => obj.set_indicators(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "label" => obj.label().to_value(),
                "indicators" => obj.indicators().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            // Route every clicked link (t.me / tg:// links, @mentions, text mentions,
            // /commands, hashtags and plain URLs) through the unified link router
            // instead of letting GTK blindly hand it to the external browser.
            let obj = self.obj();
            self.label.connect_activate_link(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, uri| obj.handle_activate_link(uri)
            ));
        }

        fn dispose(&self) {
            self.label.unparent();
            if let Some(indicators) = self.indicators.take() {
                indicators.unparent();
            }
        }
    }

    impl WidgetImpl for MessageLabel {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            // Pure, side-effect-free measurement: never scan text with `pango::find_base_dir`
            // and never mutate `PangoAttrList` inside `measure()`.
            if let Some(indicators) = self.indicators.borrow().as_ref() {
                let (mut minimum, mut natural, minimum_baseline, natural_baseline) =
                    self.label.measure(orientation, for_size);
                let (indicators_min, indicators_nat, _, _) =
                    indicators.measure(orientation, for_size);

                minimum = minimum.max(indicators_min);
                natural = natural.max(indicators_nat);

                if orientation == gtk::Orientation::Vertical && self.is_opposite_dir.get() {
                    minimum += indicators_min;
                    natural += indicators_nat;
                }

                (minimum, natural, minimum_baseline, natural_baseline)
            } else {
                self.label.measure(orientation, for_size)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.label.allocate(width, height, baseline, None);
            if let Some(indicators) = self.indicators.borrow().as_ref() {
                indicators.allocate(width, height, baseline, None);
            }
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.label.request_mode()
        }

        fn direction_changed(&self, _previous_direction: gtk::TextDirection) {
            self.obj().update_label();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageLabel(ObjectSubclass<imp::MessageLabel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageLabel {
    /// Recomputes the Pango shape placeholder attribute only when the indicator
    /// dimensions actually changed (called outside `measure()`).
    pub(crate) fn refresh_indicators_size(&self) {
        let imp = self.imp();
        let Some(indicators) = imp.indicators.borrow().clone() else {
            return;
        };

        let new_size = cached_indicators_size(&indicators);
        if imp.indicators_size.replace(Some(new_size)) != Some(new_size) {
            self.update_label_attributes(new_size.0, new_size.1);
        }
    }

    /// Handles `activate-link` of the inner label. Returns `Stop` when the link has been
    /// routed through `navigation::open_url`; falls back to GTK's default handling when
    /// the label is not inside a session (so no TDLib client is available).
    fn handle_activate_link(&self, uri: &str) -> glib::Propagation {
        let session = self
            .ancestor(ui::Session::static_type())
            .and_downcast::<ui::Session>()
            .and_then(|session| session.model());

        match session {
            Some(session) => {
                ui::navigation::open_url(self, &session, uri.to_owned());
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    }

    fn update_label_attributes(&self, indicators_width: i32, indicators_height: i32) {
        let imp = self.imp();
        if let Some(start_index) = imp.label.text().find(OBJECT_REPLACEMENT_CHARACTER) {
            let attrs = pango::AttrList::new();
            let width = indicators_width + INDICATORS_SPACING;
            let height = indicators_height;
            let logical_rect = pango::Rectangle::new(
                0,
                -(height - (height / 4)) * pango::SCALE,
                width * pango::SCALE,
                height * pango::SCALE,
            );
            let mut shape = pango::AttrShape::new(&logical_rect, &logical_rect);

            shape.set_start_index(start_index as u32);
            shape.set_end_index((start_index + OBJECT_REPLACEMENT_CHARACTER.len_utf8()) as u32);
            attrs.insert(shape);

            imp.label.set_attributes(Some(&attrs));
        } else {
            imp.label.set_attributes(None);
        }
    }

    fn compute_opposite_text_direction(&self, text: &str) -> bool {
        let text_direction = pango::find_base_dir(text);
        let widget_direction = self.direction();

        (text_direction == pango::Direction::Rtl && widget_direction == gtk::TextDirection::Ltr)
            || (text_direction == pango::Direction::Ltr
                && widget_direction == gtk::TextDirection::Rtl)
    }

    fn update_label(&self) {
        let imp = self.imp();
        let text = imp.text.borrow();
        let is_opposite = self.compute_opposite_text_direction(&text);
        imp.is_opposite_dir.set(is_opposite);

        if let Some(indicators) = imp.indicators.borrow().as_ref() {
            if !is_opposite {
                imp.label
                    .set_label(&format!("{text}{OBJECT_REPLACEMENT_CHARACTER}"));
            } else {
                imp.label.set_label(&text);
            }

            let size = cached_indicators_size(indicators);
            imp.indicators_size.set(Some(size));
            self.update_label_attributes(size.0, size.1);
        } else {
            imp.label.set_label(&text);
            imp.label.set_attributes(None);
            imp.indicators_size.set(None);
        }
    }

    pub(crate) fn label(&self) -> String {
        self.imp().text.borrow().clone()
    }

    pub(crate) fn set_label(&self, label: String) {
        let imp = self.imp();
        let old = imp.text.replace(label);
        if old != *imp.text.borrow() {
            self.update_label();
            self.notify("label");
        }
    }

    pub(crate) fn add_label_class(&self, class: &str) {
        self.imp().label.add_css_class(class);
    }

    pub(crate) fn indicators(&self) -> Option<ui::MessageIndicators> {
        self.imp().indicators.borrow().clone()
    }

    pub(crate) fn set_indicators(&self, indicators: Option<ui::MessageIndicators>) {
        let imp = self.imp();
        let old = imp.indicators.replace(indicators);
        if old != *imp.indicators.borrow() {
            if let Some(old) = old {
                old.unparent();
            }

            if let Some(indicators) = imp.indicators.borrow().as_ref() {
                indicators.set_parent(self);
            }

            self.update_label();
            self.notify("indicators");
        }
    }
}
