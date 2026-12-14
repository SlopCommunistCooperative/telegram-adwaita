use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Snow;

    #[glib::object_subclass]
    impl ObjectSubclass for Snow {
        const NAME: &'static str = "PaplSnow";
        type Type = super::Snow;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Snow {
        fn constructed(&self) {
            self.parent_constructed();
            // Deprecated GLShader seasonal snow effect disabled for Vulkan/NGL performance.
            self.obj().set_visible(false);
        }
    }

    impl WidgetImpl for Snow {}
}

glib::wrapper! {
    pub struct Snow(ObjectSubclass<imp::Snow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}
