use adw::prelude::BinExt;
use glib::closure;
use glib::subclass::InitializingObject;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, Properties)]
    #[properties(wrapper_type = super::ClientView)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/client_view.ui")]
    pub(crate) struct ClientView {
        #[property(get, set)]
        pub(super) model: glib::WeakRef<model::Client>,
        #[template_child]
        pub(super) bin: TemplateChild<adw::Bin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientView {
        const NAME: &'static str = "PaplClientView";
        type Type = super::ClientView;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ClientView {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }
        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }
        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_expressions();
        }

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for ClientView {}
}

glib::wrapper! {
    pub(crate) struct ClientView(ObjectSubclass<imp::ClientView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl From<&crate::model::Client> for ClientView {
    fn from(model: &crate::model::Client) -> Self {
        glib::Object::builder().property("model", model).build()
    }
}

impl ClientView {
    /// The `ui::Session` currently shown for this client, if it is logged in.
    ///
    /// The child is (re)built synchronously from the client's `state`, so this
    /// is valid immediately after the view was created or the state changed.
    pub(crate) fn session(&self) -> Option<ui::Session> {
        self.imp().bin.child().and_downcast::<ui::Session>()
    }

    fn setup_expressions(&self) {
        Self::this_expression("model")
            .chain_property::<crate::model::Client>("state")
            .chain_closure::<gtk::Widget>(closure!(|_: Self, state: Option<glib::Object>| {
                match state {
                    Some(state) => {
                        if let Some(state) = state.downcast_ref::<model::ClientStateAuth>() {
                            ui::Login::from(state).upcast::<gtk::Widget>()
                        } else if let Some(state) =
                            state.downcast_ref::<model::ClientStateSession>()
                        {
                            ui::Session::from(state).upcast::<gtk::Widget>()
                        } else {
                            // `ClientStateLoggingOut` or any other transitional state:
                            // never panic, show a neutral busy placeholder instead.
                            transitional_placeholder()
                        }
                    }
                    None => transitional_placeholder(),
                }
            }))
            .bind(&*self.imp().bin, "child", Some(self));
    }
}

/// A centered spinner shown while the client is between states (e.g. logging out).
fn transitional_placeholder() -> gtk::Widget {
    let spinner = adw::Spinner::builder()
        .width_request(32)
        .height_request(32)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    adw::Bin::builder()
        .child(&spinner)
        .hexpand(true)
        .vexpand(true)
        .build()
        .upcast()
}
