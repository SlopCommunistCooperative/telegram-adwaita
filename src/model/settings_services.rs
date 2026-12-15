use tdlib::{enums, functions, types};

type TdResult<T> = Result<T, types::Error>;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SettingsDomain {
    client_id: i32,
}

impl SettingsDomain {
    pub(crate) fn new(client_id: i32) -> Self {
        Self { client_id }
    }

    // === Shared / Options ===

    pub(crate) async fn get_user(&self, user_id: i64) -> TdResult<types::User> {
        let enums::User::User(v) = functions::get_user(user_id, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn get_user_full_info(&self, user_id: i64) -> TdResult<types::UserFullInfo> {
        let enums::UserFullInfo::UserFullInfo(v) = functions::get_user_full_info(user_id, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn get_chat(&self, chat_id: i64) -> TdResult<types::Chat> {
        let enums::Chat::Chat(v) = functions::get_chat(chat_id, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn get_option_string(&self, name: &str) -> TdResult<Option<String>> {
        match functions::get_option(name.to_string(), self.client_id).await? {
            enums::OptionValue::String(opt) => Ok(Some(opt.value)),
            _ => Ok(None),
        }
    }

    pub(crate) async fn get_option_integer(&self, name: &str) -> TdResult<Option<i64>> {
        match functions::get_option(name.to_string(), self.client_id).await? {
            enums::OptionValue::Integer(opt) => Ok(Some(opt.value)),
            _ => Ok(None),
        }
    }

    pub(crate) async fn get_option_boolean(&self, name: &str) -> TdResult<Option<bool>> {
        match functions::get_option(name.to_string(), self.client_id).await? {
            enums::OptionValue::Boolean(opt) => Ok(Some(opt.value)),
            _ => Ok(None),
        }
    }

    pub(crate) async fn set_option_string(&self, name: &str, value: Option<String>) -> TdResult<()> {
        let opt = value.map(|v| enums::OptionValue::String(types::OptionValueString { value: v }));
        functions::set_option(name.to_string(), opt, self.client_id).await
    }

    // === Account & Profile ===

    pub(crate) async fn set_profile_photo(&self, photo: enums::InputChatPhoto, is_public: bool) -> TdResult<()> {
        functions::set_profile_photo(photo, is_public, self.client_id).await
    }

    pub(crate) async fn get_user_profile_photos(&self, user_id: i64, offset: i32, limit: i32) -> TdResult<types::ChatPhotos> {
        let enums::ChatPhotos::ChatPhotos(v) = functions::get_user_profile_photos(user_id, offset, limit, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn delete_profile_photo(&self, photo_id: i64) -> TdResult<()> {
        functions::delete_profile_photo(photo_id, self.client_id).await
    }

    pub(crate) async fn set_name(&self, first_name: String, last_name: String) -> TdResult<()> {
        functions::set_name(first_name, last_name, self.client_id).await
    }

    pub(crate) async fn set_bio(&self, bio: String) -> TdResult<()> {
        functions::set_bio(bio, self.client_id).await
    }

    pub(crate) async fn set_username(&self, username: String) -> TdResult<()> {
        functions::set_username(username, self.client_id).await
    }

    pub(crate) async fn set_birthdate(&self, birthdate: Option<types::Birthdate>) -> TdResult<()> {
        functions::set_birthdate(birthdate, self.client_id).await
    }

    pub(crate) async fn get_suitable_personal_chats(&self) -> TdResult<types::Chats> {
        let enums::Chats::Chats(v) = functions::get_suitable_personal_chats(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_personal_chat(&self, chat_id: i64) -> TdResult<()> {
        functions::set_personal_chat(chat_id, self.client_id).await
    }

    pub(crate) async fn log_out(&self) -> TdResult<()> {
        functions::log_out(self.client_id).await
    }

    // === Notifications ===

    pub(crate) async fn reset_all_notification_settings(&self) -> TdResult<()> {
        functions::reset_all_notification_settings(self.client_id).await
    }

    pub(crate) async fn get_chat_notification_settings_exceptions(
        &self,
        scope: Option<enums::NotificationSettingsScope>,
        compare_sound: bool,
    ) -> TdResult<types::Chats> {
        let enums::Chats::Chats(v) = functions::get_chat_notification_settings_exceptions(scope, compare_sound, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_chat_notification_settings(&self, chat_id: i64, settings: types::ChatNotificationSettings) -> TdResult<()> {
        functions::set_chat_notification_settings(chat_id, settings, self.client_id).await
    }

    pub(crate) async fn get_scope_notification_settings(&self, scope: enums::NotificationSettingsScope) -> TdResult<types::ScopeNotificationSettings> {
        let enums::ScopeNotificationSettings::ScopeNotificationSettings(v) = functions::get_scope_notification_settings(scope, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_scope_notification_settings(
        &self,
        scope: enums::NotificationSettingsScope,
        settings: types::ScopeNotificationSettings,
    ) -> TdResult<()> {
        functions::set_scope_notification_settings(scope, settings, self.client_id).await
    }

    // === Appearance & Language ===

    pub(crate) async fn get_language_pack_info(&self, language_pack_id: String) -> TdResult<types::LanguagePackInfo> {
        let enums::LanguagePackInfo::LanguagePackInfo(v) = functions::get_language_pack_info(language_pack_id, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn get_localization_target_info(&self, only_local: bool) -> TdResult<types::LocalizationTargetInfo> {
        let enums::LocalizationTargetInfo::LocalizationTargetInfo(v) = functions::get_localization_target_info(only_local, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn get_installed_backgrounds(&self, for_dark_theme: bool) -> TdResult<types::Backgrounds> {
        let enums::Backgrounds::Backgrounds(v) = functions::get_installed_backgrounds(for_dark_theme, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_default_background(
        &self,
        background: Option<enums::InputBackground>,
        r#type: Option<enums::BackgroundType>,
        for_dark_theme: bool,
    ) -> TdResult<types::Background> {
        let enums::Background::Background(v) = functions::set_default_background(background, r#type, for_dark_theme, self.client_id).await?;
        Ok(v)
    }

    // === Proxy ===

    pub(crate) async fn get_proxies(&self) -> TdResult<types::AddedProxies> {
        let enums::AddedProxies::AddedProxies(v) = functions::get_proxies(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn enable_proxy(&self, proxy_id: i32) -> TdResult<()> {
        functions::enable_proxy(proxy_id, self.client_id).await
    }

    pub(crate) async fn disable_proxy(&self) -> TdResult<()> {
        functions::disable_proxy(self.client_id).await
    }

    pub(crate) async fn ping_proxy(&self, proxy: Option<types::Proxy>) -> TdResult<types::Seconds> {
        let enums::Seconds::Seconds(v) = functions::ping_proxy(proxy, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn remove_proxy(&self, proxy_id: i32) -> TdResult<()> {
        functions::remove_proxy(proxy_id, self.client_id).await
    }

    pub(crate) async fn test_proxy(&self, proxy: types::Proxy, dc_id: i32, timeout: f64) -> TdResult<()> {
        functions::test_proxy(proxy, dc_id, timeout, self.client_id).await
    }

    pub(crate) async fn add_proxy(&self, proxy: types::Proxy, enable: bool) -> TdResult<types::AddedProxy> {
        let enums::AddedProxy::AddedProxy(v) = functions::add_proxy(proxy, enable, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn edit_proxy(&self, proxy_id: i32, proxy: types::Proxy, enable: bool) -> TdResult<types::AddedProxy> {
        let enums::AddedProxy::AddedProxy(v) = functions::edit_proxy(proxy_id, proxy, enable, self.client_id).await?;
        Ok(v)
    }

    // === Privacy ===

    pub(crate) async fn get_user_privacy_setting_rules(&self, setting: enums::UserPrivacySetting) -> TdResult<types::UserPrivacySettingRules> {
        let enums::UserPrivacySettingRules::UserPrivacySettingRules(v) = functions::get_user_privacy_setting_rules(setting, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_user_privacy_setting_rules(&self, setting: enums::UserPrivacySetting, rules: types::UserPrivacySettingRules) -> TdResult<()> {
        functions::set_user_privacy_setting_rules(setting, rules, self.client_id).await
    }

    pub(crate) async fn get_read_date_privacy_settings(&self) -> TdResult<types::ReadDatePrivacySettings> {
        let enums::ReadDatePrivacySettings::ReadDatePrivacySettings(v) = functions::get_read_date_privacy_settings(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_read_date_privacy_settings(&self, settings: types::ReadDatePrivacySettings) -> TdResult<()> {
        functions::set_read_date_privacy_settings(settings, self.client_id).await
    }

    pub(crate) async fn get_new_chat_privacy_settings(&self) -> TdResult<types::NewChatPrivacySettings> {
        let enums::NewChatPrivacySettings::NewChatPrivacySettings(v) = functions::get_new_chat_privacy_settings(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_new_chat_privacy_settings(&self, settings: types::NewChatPrivacySettings) -> TdResult<()> {
        functions::set_new_chat_privacy_settings(settings, self.client_id).await
    }

    pub(crate) async fn get_blocked_message_senders(&self, block_list: enums::BlockList, offset: i32, limit: i32) -> TdResult<types::MessageSenders> {
        let enums::MessageSenders::MessageSenders(v) = functions::get_blocked_message_senders(block_list, offset, limit, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_message_sender_block_list(&self, sender: enums::MessageSender, block_list: Option<enums::BlockList>) -> TdResult<()> {
        functions::set_message_sender_block_list(sender, block_list, self.client_id).await
    }

    pub(crate) async fn get_default_message_auto_delete_time(&self) -> TdResult<types::MessageAutoDeleteTime> {
        let enums::MessageAutoDeleteTime::MessageAutoDeleteTime(v) = functions::get_default_message_auto_delete_time(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_default_message_auto_delete_time(&self, settings: types::MessageAutoDeleteTime) -> TdResult<()> {
        functions::set_default_message_auto_delete_time(settings, self.client_id).await
    }

    pub(crate) async fn get_account_ttl(&self) -> TdResult<types::AccountTtl> {
        let enums::AccountTtl::AccountTtl(v) = functions::get_account_ttl(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_account_ttl(&self, ttl: types::AccountTtl) -> TdResult<()> {
        functions::set_account_ttl(ttl, self.client_id).await
    }

    // === Folders ===

    pub(crate) async fn reorder_chat_folders(&self, chat_folder_ids: Vec<i32>, main_chat_list_position: i32) -> TdResult<()> {
        functions::reorder_chat_folders(chat_folder_ids, main_chat_list_position, self.client_id).await
    }

    pub(crate) async fn get_chat_folder(&self, folder_id: i32) -> TdResult<types::ChatFolder> {
        let enums::ChatFolder::ChatFolder(v) = functions::get_chat_folder(folder_id, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn delete_chat_folder(&self, folder_id: i32, leave_chat_ids: Vec<i64>) -> TdResult<()> {
        functions::delete_chat_folder(folder_id, leave_chat_ids, self.client_id).await
    }

    pub(crate) async fn get_recommended_chat_folders(&self) -> TdResult<types::RecommendedChatFolders> {
        let enums::RecommendedChatFolders::RecommendedChatFolders(v) = functions::get_recommended_chat_folders(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn create_chat_folder(&self, folder: types::ChatFolder) -> TdResult<types::ChatFolderInfo> {
        let enums::ChatFolderInfo::ChatFolderInfo(v) = functions::create_chat_folder(folder, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn edit_chat_folder(&self, folder_id: i32, folder: types::ChatFolder) -> TdResult<types::ChatFolderInfo> {
        let enums::ChatFolderInfo::ChatFolderInfo(v) = functions::edit_chat_folder(folder_id, folder, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn check_chat_folder_invite_link(&self, invite_link: String) -> TdResult<types::ChatFolderInviteLinkInfo> {
        let enums::ChatFolderInviteLinkInfo::ChatFolderInviteLinkInfo(v) = functions::check_chat_folder_invite_link(invite_link, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn add_chat_folder_by_invite_link(&self, invite_link: String, chat_ids: Vec<i64>) -> TdResult<()> {
        functions::add_chat_folder_by_invite_link(invite_link, chat_ids, self.client_id).await
    }

    pub(crate) async fn get_chats_for_chat_folder_invite_link(&self, folder_id: i32) -> TdResult<types::Chats> {
        let enums::Chats::Chats(v) = functions::get_chats_for_chat_folder_invite_link(folder_id, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn create_chat_folder_invite_link(
        &self,
        folder_id: i32,
        name: String,
        chat_ids: Vec<i64>,
    ) -> TdResult<types::ChatFolderInviteLink> {
        let enums::ChatFolderInviteLink::ChatFolderInviteLink(v) =
            functions::create_chat_folder_invite_link(folder_id, name, chat_ids, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn get_chat_folder_invite_links(&self, folder_id: i32) -> TdResult<types::ChatFolderInviteLinks> {
        let enums::ChatFolderInviteLinks::ChatFolderInviteLinks(v) = functions::get_chat_folder_invite_links(folder_id, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn delete_chat_folder_invite_link(&self, folder_id: i32, invite_link: String) -> TdResult<()> {
        functions::delete_chat_folder_invite_link(folder_id, invite_link, self.client_id).await
    }

    // === Data & Storage ===

    pub(crate) async fn get_storage_statistics_fast(&self) -> TdResult<types::StorageStatisticsFast> {
        let enums::StorageStatisticsFast::StorageStatisticsFast(v) = functions::get_storage_statistics_fast(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn get_storage_statistics(&self, chat_limit: i32) -> TdResult<types::StorageStatistics> {
        let enums::StorageStatistics::StorageStatistics(v) = functions::get_storage_statistics(chat_limit, self.client_id).await?;
        Ok(v)
    }

    #[allow(clippy::too_many_arguments)]
    async fn optimize_storage_raw(
        &self,
        size: i64,
        ttl: i32,
        count: i32,
        immunity_delay: i32,
        file_types: Vec<enums::FileType>,
        chat_ids: Vec<i64>,
        chat_limit: i32,
    ) -> TdResult<types::StorageStatistics> {
        let enums::StorageStatistics::StorageStatistics(v) = functions::optimize_storage(
            size,
            ttl,
            count,
            immunity_delay,
            file_types,
            chat_ids,
            vec![],
            false,
            chat_limit,
            self.client_id,
        )
        .await?;
        Ok(v)
    }

    pub(crate) async fn optimize_storage_limits(&self, size_bytes: i64, ttl_secs: i32, chat_limit: i32) -> TdResult<types::StorageStatistics> {
        self.optimize_storage_raw(size_bytes, ttl_secs, -1, -1, vec![], vec![], chat_limit).await
    }

    pub(crate) async fn clear_all_storage(&self) -> TdResult<types::StorageStatistics> {
        self.optimize_storage_raw(0, 0, 0, 0, vec![], vec![], 0).await
    }

    pub(crate) async fn clear_storage_file_types(&self, file_types: Vec<enums::FileType>, chat_limit: i32) -> TdResult<types::StorageStatistics> {
        self.optimize_storage_raw(0, 0, 0, 0, file_types, vec![], chat_limit).await
    }

    pub(crate) async fn clear_storage_chat(&self, chat_id: i64, chat_limit: i32) -> TdResult<types::StorageStatistics> {
        self.optimize_storage_raw(0, 0, 0, 0, vec![], vec![chat_id], chat_limit).await
    }

    pub(crate) async fn get_auto_download_settings_presets(&self) -> TdResult<types::AutoDownloadSettingsPresets> {
        let enums::AutoDownloadSettingsPresets::AutoDownloadSettingsPresets(v) = functions::get_auto_download_settings_presets(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_auto_download_settings(&self, settings: types::AutoDownloadSettings, network_type: enums::NetworkType) -> TdResult<()> {
        functions::set_auto_download_settings(settings, network_type, self.client_id).await
    }

    pub(crate) async fn get_archive_chat_list_settings(&self) -> TdResult<types::ArchiveChatListSettings> {
        let enums::ArchiveChatListSettings::ArchiveChatListSettings(v) = functions::get_archive_chat_list_settings(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_archive_chat_list_settings(&self, settings: types::ArchiveChatListSettings) -> TdResult<()> {
        functions::set_archive_chat_list_settings(settings, self.client_id).await
    }

    // === Security & Devices ===

    pub(crate) async fn get_active_sessions(&self) -> TdResult<types::Sessions> {
        let enums::Sessions::Sessions(v) = functions::get_active_sessions(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_inactive_session_ttl(&self, days: i32) -> TdResult<()> {
        functions::set_inactive_session_ttl(days, self.client_id).await
    }

    pub(crate) async fn terminate_all_other_sessions(&self) -> TdResult<()> {
        functions::terminate_all_other_sessions(self.client_id).await
    }

    pub(crate) async fn toggle_session_can_accept_calls(&self, session_id: i64, can_accept_calls: bool) -> TdResult<()> {
        functions::toggle_session_can_accept_calls(session_id, can_accept_calls, self.client_id).await
    }

    pub(crate) async fn toggle_session_can_accept_secret_chats(&self, session_id: i64, can_accept_secret_chats: bool) -> TdResult<()> {
        functions::toggle_session_can_accept_secret_chats(session_id, can_accept_secret_chats, self.client_id).await
    }

    pub(crate) async fn terminate_session(&self, session_id: i64) -> TdResult<()> {
        functions::terminate_session(session_id, self.client_id).await
    }

    pub(crate) async fn get_password_state(&self) -> TdResult<types::PasswordState> {
        let enums::PasswordState::PasswordState(v) = functions::get_password_state(self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn check_recovery_email_address_code(&self, code: String) -> TdResult<types::PasswordState> {
        let enums::PasswordState::PasswordState(v) = functions::check_recovery_email_address_code(code, self.client_id).await?;
        Ok(v)
    }

    pub(crate) async fn set_password(
        &self,
        old_password: String,
        new_password: String,
        new_hint: String,
        set_recovery_email_address: bool,
        new_recovery_email_address: String,
    ) -> TdResult<types::PasswordState> {
        let enums::PasswordState::PasswordState(v) = functions::set_password(
            old_password,
            new_password,
            new_hint,
            set_recovery_email_address,
            new_recovery_email_address,
            self.client_id,
        )
        .await?;
        Ok(v)
    }

    pub(crate) async fn set_recovery_email_address(&self, password: String, new_recovery_email_address: String) -> TdResult<types::PasswordState> {
        let enums::PasswordState::PasswordState(v) = functions::set_recovery_email_address(password, new_recovery_email_address, self.client_id).await?;
        Ok(v)
    }
}
