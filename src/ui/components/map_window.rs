use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::ui;

const DEFAULT_ZOOM_LEVEL: f64 = 16.0;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/components/map_window.ui")]
    pub(crate) struct MapWindow {
        #[template_child]
        pub(super) map: TemplateChild<ui::Map>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MapWindow {
        const NAME: &'static str = "PaplMapWindow";
        type Type = super::MapWindow;
        type ParentType = adw::Window;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action("map-window.center-marker", None, move |_, _, _| {});
            klass.install_action("map-window.zoom-in", None, move |_, _, _| {});
            klass.install_action("map-window.zoom-out", None, move |_, _, _| {});

            klass.install_action("map-window.open", None, move |widget, _, _| {
                widget.open();
            });

            klass.install_action("map-window.close", None, move |widget, _, _| {
                widget.close();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MapWindow {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            obj.action_set_enabled("map-window.center-marker", false);
            obj.action_set_enabled("map-window.zoom-in", false);
            obj.action_set_enabled("map-window.zoom-out", false);
        }
    }

    impl WidgetImpl for MapWindow {}
    impl WindowImpl for MapWindow {}
    impl AdwWindowImpl for MapWindow {}

    #[gtk::template_callbacks]
    impl MapWindow {
        #[template_callback]
        fn on_key_pressed(
            &self,
            key: gdk::Key,
            _: u32,
            modifier: gdk::ModifierType,
            _: &gtk::EventControllerKey,
        ) -> glib::Propagation {
            if key == gdk::Key::Escape
                || (key == gdk::Key::w && modifier == gdk::ModifierType::CONTROL_MASK)
            {
                self.obj().close();
            }

            glib::Propagation::Proceed
        }
    }
}

glib::wrapper! {
    pub(crate) struct MapWindow(ObjectSubclass<imp::MapWindow>)
        @extends gtk::Widget, gtk::Window, adw::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl MapWindow {
    pub(crate) fn new(parent: Option<&gtk::Window>) -> Self {
        glib::Object::builder()
            .property("transient-for", parent)
            .build()
    }

    pub(crate) fn open(&self) {
        let (lat, lon) = self.imp().map.marker_location();

        gtk::UriLauncher::new(&format!(
            "https://www.openstreetmap.org/?mlat={lat}&mlon={lon}"
        ))
        .launch(gtk::Window::NONE, gio::Cancellable::NONE, |_| {});
    }

    pub(crate) fn map(&self) -> ui::Map {
        self.imp().map.get()
    }

    pub(crate) fn center_marker(&self) {
        self.map().center_marker(DEFAULT_ZOOM_LEVEL);
    }
}
