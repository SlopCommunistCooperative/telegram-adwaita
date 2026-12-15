use crate::model;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ChatInfoDomain {
    client_id: i32,
}

impl ChatInfoDomain {
    pub(crate) fn new(client_id: i32) -> Self {
        Self { client_id }
    }

    pub(crate) fn from_session(session: &model::ClientStateSession) -> Self {
        Self {
            client_id: session.client_().id(),
        }
    }

    pub(crate) async fn search_chat_messages(
        &self,
        chat_id: i64,
        from_message_id: i64,
        limit: i32,
        filter: tdlib::enums::SearchMessagesFilter,
    ) -> Result<tdlib::types::FoundChatMessages, tdlib::types::Error> {
        let tdlib::enums::FoundChatMessages::FoundChatMessages(found) =
            tdlib::functions::search_chat_messages(
                chat_id,
                None,
                String::new(),
                None,
                from_message_id,
                0,
                limit,
                Some(filter),
                self.client_id,
            )
            .await?;
        Ok(found)
    }

    pub(crate) async fn get_user(
        &self,
        user_id: i64,
    ) -> Result<tdlib::types::User, tdlib::types::Error> {
        let tdlib::enums::User::User(user) =
            tdlib::functions::get_user(user_id, self.client_id).await?;
        Ok(user)
    }

    pub(crate) async fn get_user_full_info(
        &self,
        user_id: i64,
    ) -> Result<tdlib::types::UserFullInfo, tdlib::types::Error> {
        let tdlib::enums::UserFullInfo::UserFullInfo(info) =
            tdlib::functions::get_user_full_info(user_id, self.client_id).await?;
        Ok(info)
    }

    pub(crate) async fn get_chat(
        &self,
        chat_id: i64,
    ) -> Result<tdlib::types::Chat, tdlib::types::Error> {
        let tdlib::enums::Chat::Chat(chat) =
            tdlib::functions::get_chat(chat_id, self.client_id).await?;
        Ok(chat)
    }

    pub(crate) async fn get_basic_group_full_info(
        &self,
        basic_group_id: i64,
    ) -> Result<tdlib::types::BasicGroupFullInfo, tdlib::types::Error> {
        let tdlib::enums::BasicGroupFullInfo::BasicGroupFullInfo(info) =
            tdlib::functions::get_basic_group_full_info(basic_group_id, self.client_id).await?;
        Ok(info)
    }

    pub(crate) async fn get_supergroup(
        &self,
        supergroup_id: i64,
    ) -> Result<tdlib::types::Supergroup, tdlib::types::Error> {
        let tdlib::enums::Supergroup::Supergroup(sg) =
            tdlib::functions::get_supergroup(supergroup_id, self.client_id).await?;
        Ok(sg)
    }

    pub(crate) async fn get_supergroup_full_info(
        &self,
        supergroup_id: i64,
    ) -> Result<tdlib::types::SupergroupFullInfo, tdlib::types::Error> {
        let tdlib::enums::SupergroupFullInfo::SupergroupFullInfo(info) =
            tdlib::functions::get_supergroup_full_info(supergroup_id, self.client_id).await?;
        Ok(info)
    }

    pub(crate) async fn get_supergroup_members(
        &self,
        supergroup_id: i64,
        filter: tdlib::enums::SupergroupMembersFilter,
        offset: i32,
        limit: i32,
    ) -> Result<tdlib::types::ChatMembers, tdlib::types::Error> {
        let tdlib::enums::ChatMembers::ChatMembers(members) =
            tdlib::functions::get_supergroup_members(
                supergroup_id,
                Some(filter),
                offset,
                limit,
                self.client_id,
            )
            .await?;
        Ok(members)
    }

    pub(crate) async fn set_chat_notification_settings(
        &self,
        chat_id: i64,
        settings: tdlib::types::ChatNotificationSettings,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::set_chat_notification_settings(chat_id, settings, self.client_id).await
    }

    pub(crate) async fn set_message_sender_block_list(
        &self,
        sender: tdlib::enums::MessageSender,
        block_list: Option<tdlib::enums::BlockList>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::set_message_sender_block_list(sender, block_list, self.client_id).await
    }

    pub(crate) async fn leave_chat(&self, chat_id: i64) -> Result<(), tdlib::types::Error> {
        tdlib::functions::leave_chat(chat_id, self.client_id).await
    }
}
