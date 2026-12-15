use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static TDLIB_SHUTDOWN: AtomicBool = AtomicBool::new(false);
static TDLIB_THREAD: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);
static ACTIVE_CLIENT_IDS: Mutex<Option<HashSet<i32>>> = Mutex::new(None);

use gio::subclass::prelude::*;
use glib::clone;
use glib::subclass::Signal;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use indexmap::IndexMap;

use crate::model;
use crate::types::ClientId;
use crate::utils;

#[derive(Clone, Debug, PartialEq, Eq, glib::Boxed)]
#[boxed_type(name = "ClientManagerConfig", nullable)]
pub(crate) struct ClientManagerConfig {
    pub(crate) data_dir: PathBuf,
    pub(crate) use_test_dc: bool,
    pub(crate) client_id: i32,
    pub(crate) client_secret: String,
}

impl Default for ClientManagerConfig {
    fn default() -> Self {
        Self {
            data_dir: utils::data_dir(),
            use_test_dc: utils::use_test_dc(),
            client_id: utils::client_id(),
            client_secret: utils::client_secret().into_owned(),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ClientManager)]
    pub(crate) struct ClientManager {
        pub(super) clients: RefCell<IndexMap<i32, model::Client>>,
        #[property(get, set, nullable, construct_only)]
        pub(super) config: RefCell<Option<ClientManagerConfig>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientManager {
        const NAME: &'static str = "ClientManager";
        type Type = super::ClientManager;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ClientManager {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }
        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }
        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("client-removed")
                        .param_types([model::Client::static_type()])
                        .build(),
                    Signal::builder("client-logged-in")
                        .param_types([model::Client::static_type()])
                        .build(),
                    Signal::builder("update-notification-group")
                        .param_types([
                            model::BoxedUpdateNotificationGroup::static_type(),
                            model::ClientStateSession::static_type(),
                        ])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();
            let config = obj.effective_config();

            // ####################################################################################
            // # Start the tdlib thread.                                                          #
            // ####################################################################################
            obj.start_tdlib_thread();

            // ####################################################################################
            // # Load the sessions from the data directory.                                       #
            // ####################################################################################
            match analyze_data_dir(&config.data_dir) {
                Err(e) => panic!("Could not initialize data directory: {e}"),
                Ok(database_infos) => {
                    if database_infos.is_empty() {
                        obj.add_new_client(config.use_test_dc);
                    } else {
                        let remove_if_auth = database_infos.len() > 1;
                        database_infos.into_iter().for_each(|database_info| {
                            obj.add_client(tdlib::create_client(), database_info, remove_if_auth);
                        });
                    }
                }
            }
        }
    }

    impl ListModelImpl for ClientManager {
        fn item_type(&self) -> glib::Type {
            model::Client::static_type()
        }

        fn n_items(&self) -> u32 {
            self.clients.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.clients
                .borrow()
                .get_index(position as usize)
                .map(|(_, client)| client.to_owned().upcast())
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientManager(ObjectSubclass<imp::ClientManager>) @implements gio::ListModel;
}

impl Default for ClientManager {
    fn default() -> Self {
        glib::Object::builder()
            .property("config", ClientManagerConfig::default())
            .build()
    }
}

impl ClientManager {
    #[allow(dead_code)]
    pub(crate) fn with_config(data_dir: PathBuf, use_test_dc: bool) -> Self {
        let config = ClientManagerConfig {
            data_dir,
            use_test_dc,
            client_id: utils::client_id(),
            client_secret: utils::client_secret().into_owned(),
        };
        glib::Object::builder().property("config", config).build()
    }

    pub(crate) fn effective_config(&self) -> ClientManagerConfig {
        self.config().unwrap_or_default()
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.effective_config().data_dir
    }

    /// Function that returns all currently logged in users.
    pub(crate) fn sessions(&self) -> Vec<model::ClientStateSession> {
        self.imp()
            .clients
            .borrow()
            .values()
            .cloned()
            .filter_map(|client| client.state())
            .filter_map(|client_state| client_state.downcast::<model::ClientStateSession>().ok())
            .collect()
    }

    /// Function that returns all currently logged in users.
    pub(crate) fn logged_in_users(&self) -> Vec<model::User> {
        self.sessions()
            .iter()
            .map(model::ClientStateSession::me_)
            .collect()
    }

    pub(crate) fn first_client(&self) -> Option<model::Client> {
        self.imp().clients.borrow().values().next().cloned()
    }

    pub(crate) fn client_by_directory_base_name(
        &self,
        directory_base_name: &str,
    ) -> Option<model::Client> {
        self.imp()
            .clients
            .borrow()
            .values()
            .find(|client| directory_base_name == client.database_info().0.directory_base_name)
            .cloned()
    }

    /// This function is used to add a new session for a so far unknown account. This means it will
    /// go through the login process.
    pub(crate) fn add_new_client(&self, use_test_dc: bool) -> model::Client {
        let data_dir = self.data_dir();
        self.add_client(
            tdlib::create_client(),
            model::DatabaseInfo {
                directory_base_name: generate_database_dir_base_name(&data_dir),
                use_test_dc,
            },
            false,
        )
    }

    fn add_client(
        &self,
        id: ClientId,
        database_info: model::DatabaseInfo,
        remove_if_auth: bool,
    ) -> model::Client {
        let client = model::Client::new(self, remove_if_auth, id, database_info);
        let (position, _) = self.imp().clients.borrow_mut().insert_full(
            id,
            // Important: Here, we basically say that we just want to wait for
            // `AuthorizationState::Ready` and skip the login process.
            client.clone(),
        );
        if let Ok(mut active) = ACTIVE_CLIENT_IDS.lock() {
            active.get_or_insert_with(HashSet::new).insert(id);
        }
        self.items_changed(position as u32, 0, 1);

        client
    }

    pub(super) fn on_client_logged_in(&self, client: &model::Client) {
        self.emit_by_name::<()>("client-logged-in", &[&client]);
    }

    pub(crate) fn connect_client_removed<F: Fn(&Self, &model::Client) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("client-removed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let client = values[1].get::<model::Client>().unwrap();
            f(&obj, &client);

            None
        })
    }

    pub(crate) fn connect_client_logged_in<F: Fn(&Self, &model::Client) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("client-logged-in", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let client = values[1].get::<model::Client>().unwrap();
            f(&obj, &client);

            None
        })
    }

    pub(crate) fn connect_update_notification_group<
        F: Fn(&Self, model::BoxedUpdateNotificationGroup, &model::ClientStateSession) + 'static,
    >(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("update-notification-group", true, move |values| {
            let obj: &Self = values[0].get().unwrap();
            let notification_group: model::BoxedUpdateNotificationGroup = values[1].get().unwrap();
            let session: &model::ClientStateSession = values[2].get().unwrap();

            f(obj, notification_group, session);

            None
        })
    }

    pub(crate) fn remove_client(&self, client: &model::Client) {
        let mut list = self.imp().clients.borrow_mut();
        if let Some((position, _, _)) = list.swap_remove_full(&client.id()) {
            drop(list);
            if let Ok(mut active) = ACTIVE_CLIENT_IDS.lock() {
                if let Some(set) = active.as_mut() {
                    set.remove(&client.id());
                }
            }
            self.items_changed(position as u32, 1, 0);
            self.emit_by_name::<()>("client-removed", &[&client]);
        }
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update, id: ClientId) {
        let client = {
            let list = self.imp().clients.borrow();
            list.get(&id).cloned()
        };
        let Some(client) = client else {
            return;
        };

        if let tdlib::enums::Update::NotificationGroup(group) = update {
            if let Some(session) = client.state().and_downcast::<model::ClientStateSession>() {
                self.emit_by_name::<()>(
                    "update-notification-group",
                    &[&model::BoxedUpdateNotificationGroup(group), &session],
                );
            } else {
                log::warn!(
                    "Ignoring NotificationGroup update for client {id} before session is ready"
                );
            }
        } else if matches!(
            &update,
            tdlib::enums::Update::AuthorizationState(state)
                if state.authorization_state == tdlib::enums::AuthorizationState::Closed
        ) {
            client.remove();
        } else {
            client.handle_update(update);
        }
    }

    fn start_tdlib_thread(&self) {
        TDLIB_SHUTDOWN.store(false, Ordering::Release);
        let (sender, receiver) = async_channel::unbounded();
        glib::spawn_future_local(clone!(#[weak(rename_to = obj)] self, async move {
            while let Ok((update, client_id)) = receiver.recv().await {
                obj.handle_update(update, client_id);
            }
        }));

        let handle = thread::spawn(move || {
            while !TDLIB_SHUTDOWN.load(Ordering::Acquire) {
                if let Some((update, client_id)) = tdlib::receive_timeout(0.15) {
                    if sender.send_blocking((update, client_id)).is_err() {
                        break;
                    }
                }
            }
        });
        if let Ok(mut slot) = TDLIB_THREAD.lock() {
            *slot = Some(handle);
        }
    }

    /// Stops the background TDLib receive thread, sends `close` to all active TDLib
    /// clients, and drains updates until each reaches `AuthorizationState::Closed`
    /// (bounded by a short deadline) so C++ static destructors in `libtdjson.so`
    /// never abort on live sockets during process exit.
    pub(crate) fn shutdown_tdlib_thread() {
        TDLIB_SHUTDOWN.store(true, Ordering::Release);
        let handle = TDLIB_THREAD.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            let _ = handle.join();
        }

        let mut pending: HashSet<i32> = ACTIVE_CLIENT_IDS
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .unwrap_or_default();

        if pending.is_empty() {
            return;
        }

        for &client_id in &pending {
            tdlib::send_close(client_id);
        }

        let deadline = Instant::now() + Duration::from_secs(2);
        while !pending.is_empty() && Instant::now() < deadline {
            if let Some((update, client_id)) = tdlib::receive_timeout(0.05) {
                if matches!(
                    update,
                    tdlib::enums::Update::AuthorizationState(state)
                        if state.authorization_state == tdlib::enums::AuthorizationState::Closed
                ) {
                    pending.remove(&client_id);
                }
            }
        }
    }
}

/// This function analyzes the data directory.
///
/// First, it checks whether the directory exists. It will create it and return immediately if
/// it doesn't.
///
/// If the data directory exists, information about the sessions is gathered. This is reading the
/// recently used sessions file and checking the individual session's database directory.
fn analyze_data_dir(data_dir: &Path) -> Result<Vec<model::DatabaseInfo>, anyhow::Error> {
    if !data_dir.exists() {
        // Create the Telegrand data directory if it does not exist and return.
        fs::create_dir_all(data_dir)?;
        return Ok(Vec::new());
    }

    // All directories with the result of reading the session info file.
    let database_infos = fs::read_dir(data_dir)?
        // Remove entries with error
        .filter_map(|res| res.ok())
        // Only consider directories.
        .filter(|entry| entry.path().is_dir())
        // Only consider directories with a "*.binlog" file
        .filter_map(|entry| {
            if entry.path().join("td.binlog").is_file() {
                return Some((entry, false));
            } else if entry.path().join("td_test.binlog").is_file() {
                return Some((entry, true));
            }
            None
        })
        .map(|(entry, use_test_dc)| model::DatabaseInfo {
            directory_base_name: entry.file_name().to_string_lossy().into_owned(),
            use_test_dc,
        })
        .collect::<Vec<_>>();

    Ok(database_infos)
}

/// This function generates a new database directory name based on the current UNIX system time
/// (e.g. db1638487692420). In the very unlikely case that a name is already taken it tries to
/// append a number at the end.
fn generate_database_dir_base_name(data_dir: &Path) -> String {
    let database_dir_base_name = format!(
        "db{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("Time went backwards")
            .as_millis()
    );

    // Just to be sure!
    if data_dir.join(&database_dir_base_name).exists() {
        (2..)
            .map(|count| format!("{database_dir_base_name}_{count}"))
            .find(|alternative_base_name| !data_dir.join(alternative_base_name).exists())
            .unwrap()
    } else {
        database_dir_base_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_manager_config_nullable_gvalue_roundtrip() {
        let null_value = glib::Value::from_type(ClientManagerConfig::static_type());
        assert_eq!(null_value.get::<Option<ClientManagerConfig>>().unwrap(), None);

        let none_value = Option::<ClientManagerConfig>::None.to_value();
        assert_eq!(none_value.get::<Option<ClientManagerConfig>>().unwrap(), None);

        let cfg = ClientManagerConfig {
            data_dir: PathBuf::from("/tmp/tg-test-data"),
            use_test_dc: true,
            client_id: 42,
            client_secret: "secret".to_string(),
        };
        let some_value = Some(cfg.clone()).to_value();
        assert_eq!(
            some_value.get::<Option<ClientManagerConfig>>().unwrap(),
            Some(cfg.clone())
        );

        let direct_value = cfg.to_value();
        assert_eq!(
            direct_value.get::<Option<ClientManagerConfig>>().unwrap(),
            Some(cfg)
        );
    }
}
