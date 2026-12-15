use crate::model;
use crate::types::{ChatId, UserId};

type TdResult<T> = Result<T, tdlib::types::Error>;

/// Domain facade for TDLib RPCs used when resolving deep links and navigation intents.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LinkDomain {
    client_id: i32,
}

impl LinkDomain {
    #[allow(dead_code)]
    pub(crate) fn new(client_id: i32) -> Self {
        Self { client_id }
    }

    pub(crate) fn from_session(session: &model::ClientStateSession) -> TdResult<Self> {
        let client_id = session.client_id();
        if client_id == 0 || session.client().is_none() {
            return Err(tdlib::types::Error {
                code: -1,
                message: "Client session is no longer available".into(),
            });
        }
        Ok(Self { client_id })
    }

    pub(crate) fn client_id(&self) -> i32 {
        self.client_id
    }

    pub(crate) async fn get_internal_link_type(
        &self,
        link: String,
    ) -> TdResult<tdlib::enums::InternalLinkType> {
        tdlib::functions::get_internal_link_type(link, self.client_id).await
    }

    pub(crate) async fn get_chat(&self, chat_id: ChatId) -> TdResult<tdlib::types::Chat> {
        let tdlib::enums::Chat::Chat(chat) =
            tdlib::functions::get_chat(chat_id, self.client_id).await?;
        Ok(chat)
    }

    pub(crate) async fn create_private_chat(
        &self,
        user_id: UserId,
    ) -> TdResult<tdlib::types::Chat> {
        let tdlib::enums::Chat::Chat(chat) =
            tdlib::functions::create_private_chat(user_id, false, self.client_id).await?;
        Ok(chat)
    }

    pub(crate) async fn search_public_chat(
        &self,
        username: String,
    ) -> TdResult<tdlib::types::Chat> {
        let tdlib::enums::Chat::Chat(chat) =
            tdlib::functions::search_public_chat(username, self.client_id).await?;
        Ok(chat)
    }

    pub(crate) async fn search_user_by_phone_number(
        &self,
        phone_number: String,
    ) -> TdResult<tdlib::types::User> {
        let tdlib::enums::User::User(user) =
            tdlib::functions::search_user_by_phone_number(phone_number, false, self.client_id)
                .await?;
        Ok(user)
    }

    pub(crate) async fn set_chat_draft_text(
        &self,
        chat_id: ChatId,
        text: String,
        date: i32,
    ) -> TdResult<()> {
        let draft = tdlib::types::DraftMessage {
            reply_to: None,
            date,
            input_message_text: tdlib::enums::InputMessageContent::InputMessageText(
                tdlib::types::InputMessageText {
                    text: tdlib::types::FormattedText {
                        text,
                        entities: vec![],
                    },
                    link_preview_options: None,
                    clear_draft: false,
                },
            ),
            effect_id: 0,
            suggested_post_info: None,
        };
        tdlib::functions::set_chat_draft_message(chat_id, None, Some(draft), self.client_id).await
    }

    pub(crate) async fn send_text_message(&self, chat_id: ChatId, text: String) -> TdResult<()> {
        let content =
            tdlib::enums::InputMessageContent::InputMessageText(tdlib::types::InputMessageText {
                text: tdlib::types::FormattedText {
                    text,
                    entities: vec![],
                },
                link_preview_options: None,
                clear_draft: false,
            });
        tdlib::functions::send_message(chat_id, None, None, None, content, self.client_id)
            .await
            .map(|_| ())
    }

    pub(crate) async fn get_message_link_info(
        &self,
        url: String,
    ) -> TdResult<tdlib::types::MessageLinkInfo> {
        let tdlib::enums::MessageLinkInfo::MessageLinkInfo(info) =
            tdlib::functions::get_message_link_info(url, self.client_id).await?;
        Ok(info)
    }

    pub(crate) async fn check_chat_invite_link(
        &self,
        invite_link: String,
    ) -> TdResult<tdlib::types::ChatInviteLinkInfo> {
        let tdlib::enums::ChatInviteLinkInfo::ChatInviteLinkInfo(info) =
            tdlib::functions::check_chat_invite_link(invite_link, self.client_id).await?;
        Ok(info)
    }

    pub(crate) async fn join_chat_by_invite_link(
        &self,
        invite_link: String,
    ) -> TdResult<tdlib::types::Chat> {
        let tdlib::enums::Chat::Chat(chat) =
            tdlib::functions::join_chat_by_invite_link(invite_link, self.client_id).await?;
        Ok(chat)
    }

    pub(crate) async fn check_chat_folder_invite_link(
        &self,
        invite_link: String,
    ) -> TdResult<tdlib::types::ChatFolderInviteLinkInfo> {
        let tdlib::enums::ChatFolderInviteLinkInfo::ChatFolderInviteLinkInfo(info) =
            tdlib::functions::check_chat_folder_invite_link(invite_link, self.client_id).await?;
        Ok(info)
    }

    pub(crate) async fn add_chat_folder_by_invite_link(
        &self,
        invite_link: String,
        chat_ids: Vec<ChatId>,
    ) -> TdResult<()> {
        tdlib::functions::add_chat_folder_by_invite_link(invite_link, chat_ids, self.client_id)
            .await
    }

    pub(crate) async fn send_bot_start_message(
        &self,
        bot_user_id: UserId,
        chat_id: ChatId,
        parameter: String,
    ) -> TdResult<()> {
        tdlib::functions::send_bot_start_message(bot_user_id, chat_id, parameter, self.client_id)
            .await?;
        Ok(())
    }

    pub(crate) async fn search_sticker_set(
        &self,
        name: String,
    ) -> TdResult<tdlib::types::StickerSet> {
        let tdlib::enums::StickerSet::StickerSet(set) =
            tdlib::functions::search_sticker_set(name, false, self.client_id).await?;
        Ok(set)
    }

    pub(crate) async fn add_proxy(&self, proxy: tdlib::types::Proxy) -> TdResult<()> {
        tdlib::functions::add_proxy(proxy, true, self.client_id)
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_domain_stores_client_id() {
        assert_eq!(LinkDomain::new(42).client_id(), 42);
    }
}
