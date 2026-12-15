use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use gtk::glib;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/sidebar/avatar.ui")]
    pub(crate) struct Avatar {
        /// A `Chat` or `User`
        pub(super) item: RefCell<Option<glib::Object>>,
        pub(super) user_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) is_online: Cell<bool>,
        #[template_child]
        pub(super) avatar: TemplateChild<ui::Avatar>,
        #[template_child]
        pub(super) online_indicator_mask: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) online_indicator_dot: TemplateChild<adw::Bin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Avatar {
        const NAME: &'static str = "PaplSidebarAvatar";
        type Type = super::Avatar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Avatar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("item")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("is-online")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.set_item(value.get().unwrap()),
                "is-online" => obj.set_is_online(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.item().to_value(),
                "is-online" => obj.is_online().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            let user_signal_group = glib::SignalGroup::new::<model::User>();
            user_signal_group.connect_notify_local(
                Some("status"),
                clone!(
                    #[weak]
                    obj,
                    move |user, _| {
                        let user = user.downcast_ref::<model::User>().unwrap();
                        obj.update_is_online(user);
                    }
                ),
            );
            self.user_signal_group.set(user_signal_group).unwrap();
        }

        fn dispose(&self) {
            self.avatar.unparent();
            self.online_indicator_mask.unparent();
            self.online_indicator_dot.unparent();
        }
    }

    impl WidgetImpl for Avatar {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();

            if !obj.is_online() {
                obj.snapshot_child(&*self.avatar, snapshot);
                return;
            }

            snapshot.push_mask(gsk::MaskMode::InvertedAlpha);

            obj.snapshot_child(&*self.online_indicator_mask, snapshot);
            snapshot.pop();

            obj.snapshot_child(&*self.avatar, snapshot);
            snapshot.pop();

            obj.snapshot_child(&*self.online_indicator_dot, snapshot);
        }
    }
}

glib::wrapper! {
    pub(crate) struct Avatar(ObjectSubclass<imp::Avatar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Avatar {
    fn default() -> Self {
        Self::new()
    }
}

impl Avatar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn update_is_online(&self, user: &model::User) {
        let is_online = matches!(user.user_type().0, tdlib::enums::UserType::Regular)
            && matches!(user.status().0, tdlib::enums::UserStatus::Online(_))
            && user.session_().me_().id() != user.id();
        self.set_is_online(is_online);
    }

    pub(crate) fn item(&self) -> Option<glib::Object> {
        self.imp().item.borrow().to_owned()
    }

    pub(crate) fn set_item(&self, item: Option<glib::Object>) {
        if self.item() == item {
            return;
        }

        let imp = self.imp();
        let user_signal_group = imp.user_signal_group.get().unwrap();

        if let Some(ref item) = item {
            if let Some(chat) = item.downcast_ref::<model::Chat>() {
                if chat.is_own_chat() {
                    user_signal_group.set_target(None::<&model::User>);
                    self.set_is_online(false);
                    imp.avatar.set_item(Some(item.clone()));
                } else {
                    match chat.chat_type().user() {
                        Some(user) => {
                            user_signal_group.set_target(Some(&user));
                            self.update_is_online(&user);
                            imp.avatar.set_item(Some(user.clone().upcast()));
                        }
                        None => {
                            user_signal_group.set_target(None::<&model::User>);
                            self.set_is_online(false);
                            imp.avatar.set_item(Some(item.clone()));
                        }
                    }
                }
            } else if let Some(user) = item.downcast_ref::<model::User>() {
                user_signal_group.set_target(Some(user));
                self.update_is_online(user);
                imp.avatar.set_item(Some(user.clone().upcast()));
            } else {
                unreachable!("Unexpected item type: {:?}", item);
            }
        } else {
            user_signal_group.set_target(None::<&model::User>);
            self.set_is_online(false);
            imp.avatar.set_item(None);
        }

        imp.item.replace(item);
        self.notify("item");
    }

    pub(crate) fn is_online(&self) -> bool {
        self.imp().is_online.get()
    }

    pub(crate) fn set_is_online(&self, is_online: bool) {
        if self.is_online() == is_online {
            return;
        }
        self.imp().is_online.set(is_online);
        self.notify("is-online");
    }
}
