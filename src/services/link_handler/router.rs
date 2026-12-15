use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use gettextrs::gettext;
use gtk::glib;

use super::parser::is_telegram_link;
use super::parser::normalize_telegram_url;
use super::parser::parse_local_link;
use super::parser::strip_prefix_ci;
use super::parser::strip_tg_scheme;
use super::parser::LocalLink;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::types::ChatId;
use crate::types::UserId;

/// Short grace for an `updateNewChat` that a `getChat` reply overtook on the main loop.
const CHAT_UPDATE_GRACE_TICKS: u32 = 10;
const CHAT_UPDATE_GRACE_TICK: Duration = Duration::from_millis(20);

/// Preferences page name (see `ui::session::preferences`) for a settings deep link.
fn preferences_page_for_section(
    section: Option<&tdlib::enums::SettingsSection>,
) -> Option<&'static str> {
    use tdlib::enums::SettingsSection as S;
    match section? {
        S::Appearance(_) | S::Language(_) => Some("appearance"),
        S::Notifications(_) => Some("notifications"),
        S::PrivacyAndSecurity(_) | S::Devices(_) => Some("privacy"),
        S::DataAndStorage(_) | S::InAppBrowser(_) | S::PowerSaving(_) => Some("data"),
        S::ChatFolders(_) => Some("folders"),
        S::EditProfile(_) | S::QrCode(_) => Some("account"),
        _ => None,
    }
}

fn proxy_type_label(proxy_type: &tdlib::enums::ProxyType) -> &'static str {
    match proxy_type {
        tdlib::enums::ProxyType::Socks5(_) => "SOCKS5",
        tdlib::enums::ProxyType::Http(_) => "HTTP",
        tdlib::enums::ProxyType::Mtproto(_) => "MTProto",
    }
}

fn unix_now() -> i32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i32)
        .unwrap_or(0)
}

fn private_user_id(chat: &tdlib::types::Chat) -> Option<UserId> {
    match &chat.r#type {
        tdlib::enums::ChatType::Private(p) => Some(p.user_id),
        _ => None,
    }
}

fn format_error_toast(context: &str, err: &tdlib::types::Error) -> String {
    log::warn!("{context}: {err:?}");
    if err.message.is_empty() {
        context.to_owned()
    } else {
        format!("{context}: {}", err.message)
    }
}

fn error_toast_intent(context: &str, err: &tdlib::types::Error) -> NavigationIntent {
    NavigationIntent::Toast(format_error_toast(context, err))
}

/// Pure UI context passed by the navigation layer when resolving a link.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LinkContext {
    pub(crate) active_chat_id: Option<ChatId>,
}

/// A request to launch a Mini App, produced by `WebApp` / `MainWebApp` /
/// `AttachmentMenuBot` deep links.
#[derive(Debug, Clone)]
pub(crate) enum WebAppRequest {
    /// `t.me/bot/app?startapp=...` — a named Mini App of a bot.
    Named {
        bot_user_id: UserId,
        bot_username: String,
        web_app_short_name: String,
        start_parameter: String,
        mode: tdlib::enums::WebAppOpenMode,
    },
    /// `t.me/bot?startapp=...` — the bot's main Mini App.
    Main {
        bot_user_id: UserId,
        bot_username: String,
        start_parameter: String,
        mode: tdlib::enums::WebAppOpenMode,
    },
    /// `tg://resolve?domain=bot&startattach` — attachment menu bot.
    Attachment {
        bot_user_id: UserId,
        bot_username: String,
        url: String,
        target_chat: tdlib::enums::TargetChat,
    },
}

/// Follow-up TDLib mutation waiting for user confirmation in the UI.
#[derive(Debug, Clone)]
pub(crate) enum ConfirmAction {
    JoinChatInvite {
        invite_link: String,
    },
    AddChatFolder {
        invite_link: String,
        missing_chat_ids: Vec<ChatId>,
    },
    StartBot {
        bot_user_id: UserId,
        chat_id: ChatId,
        start_parameter: String,
    },
    AddProxy {
        proxy: tdlib::types::Proxy,
    },
}

/// Details needed by the UI layer to present a confirmation prompt before
/// calling [`LinkResolver::execute_confirmed`].
#[derive(Debug, Clone)]
pub(crate) struct ConfirmNavigation {
    pub(crate) heading: String,
    pub(crate) body: String,
    pub(crate) confirm_label: String,
    pub(crate) open_chat: Option<(i32, ChatId)>,
    pub(crate) action: ConfirmAction,
}

/// Pure typed outcome produced by [`LinkResolver`] and interpreted by `ui::navigation`.
#[derive(Debug, Clone)]
pub(crate) enum NavigationIntent {
    None,
    OpenExternalUrl {
        url: String,
    },
    OpenChat {
        client_id: i32,
        chat_id: ChatId,
        jump_to_message_id: Option<i64>,
        open_profile: bool,
        model_chat: Option<model::Chat>,
        toast: Option<String>,
    },
    ShowContacts,
    BeginChatsSearch,
    OpenPreferences {
        page: Option<&'static str>,
    },
    ShowStickerSet {
        set_id: i64,
    },
    LaunchWebApp(Box<WebAppRequest>),
    CopyToClipboard {
        text: String,
        toast: String,
    },
    Toast(String),
    ConfirmAndExecute(Box<ConfirmNavigation>),
}

/// Resolves URLs and `tdlib::enums::InternalLinkType` values into typed
/// [`NavigationIntent`] outcomes without touching GTK widgets.
#[derive(Clone)]
pub(crate) struct LinkResolver {
    session: model::ClientStateSession,
}

impl LinkResolver {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        Self {
            session: session.clone(),
        }
    }

    fn domain(&self) -> Result<model::LinkDomain, tdlib::types::Error> {
        model::LinkDomain::from_session(&self.session)
    }

    /// Resolves `url`: Telegram links are resolved via TDLib / local rules,
    /// everything else becomes [`NavigationIntent::OpenExternalUrl`].
    pub(crate) async fn resolve_url(&self, url: String, ctx: LinkContext) -> NavigationIntent {
        let url = url.trim().to_owned();
        if url.is_empty() {
            return NavigationIntent::None;
        }

        if let Some(local) = parse_local_link(&url) {
            return self.handle_local(local, ctx).await;
        }

        if !is_telegram_link(&url) {
            return NavigationIntent::OpenExternalUrl { url };
        }

        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };

        let normalized = normalize_telegram_url(&url);
        match domain.get_internal_link_type(normalized.clone()).await {
            Ok(link) => self.resolve_internal_link(link, &normalized, ctx).await,
            Err(err) => {
                log::warn!("getInternalLinkType({normalized}) failed: {err:?}");
                if strip_tg_scheme(&normalized).is_some() {
                    NavigationIntent::Toast(gettext("This link is not valid"))
                } else {
                    NavigationIntent::OpenExternalUrl { url: normalized }
                }
            }
        }
    }

    /// Resolves an already-decoded `InternalLinkType`.
    pub(crate) async fn resolve_internal_link(
        &self,
        link: tdlib::enums::InternalLinkType,
        original_url: &str,
        ctx: LinkContext,
    ) -> NavigationIntent {
        use tdlib::enums::InternalLinkType as L;

        match link {
            L::PublicChat(d) => {
                let chat = match self.resolve_public_chat(&d.chat_username).await {
                    Ok(chat) => chat,
                    Err(intent) => return intent,
                };
                self.set_draft(chat.id, &d.draft_text).await;
                self.open_chat_intent(chat.id, d.open_profile).await
            }
            L::DirectMessagesChat(d) => {
                let chat = match self.resolve_public_chat(&d.channel_username).await {
                    Ok(chat) => chat,
                    Err(intent) => return intent,
                };
                self.open_chat_intent(chat.id, false).await
            }
            L::Message(d) => self.open_message_link(&d.url).await,
            L::MessageDraft(d) => match ctx.active_chat_id {
                Some(chat_id) => {
                    self.set_draft(chat_id, &d.text.text).await;
                    NavigationIntent::None
                }
                None => NavigationIntent::Toast(gettext("Open a chat to insert the shared text")),
            },
            L::ChatInvite(d) => self.handle_chat_invite(d.invite_link).await,
            L::ChatFolderInvite(d) => self.handle_folder_invite(d.invite_link).await,
            L::BotStart(d) => self.handle_bot_start(d).await,
            L::BotStartInGroup(d) => {
                let chat = match self.resolve_public_chat(&d.bot_username).await {
                    Ok(chat) => chat,
                    Err(intent) => return intent,
                };
                self.open_chat_with_toast(
                    chat.id,
                    gettext(
                        "To add this bot to a group, open its profile and choose “Add to Group”",
                    ),
                )
                .await
            }
            L::BotAddToChannel(d) => {
                let chat = match self.resolve_public_chat(&d.bot_username).await {
                    Ok(chat) => chat,
                    Err(intent) => return intent,
                };
                self.open_chat_with_toast(
                    chat.id,
                    gettext(
                        "To add this bot to a channel, open its profile and choose “Add to Channel”",
                    ),
                )
                .await
            }
            L::WebApp(d) => match self.resolve_bot(&d.bot_username).await {
                Ok(bot_user_id) => NavigationIntent::LaunchWebApp(Box::new(WebAppRequest::Named {
                    bot_user_id,
                    bot_username: d.bot_username,
                    web_app_short_name: d.web_app_short_name,
                    start_parameter: d.start_parameter,
                    mode: d.mode,
                })),
                Err(intent) => intent,
            },
            L::MainWebApp(d) => match self.resolve_bot(&d.bot_username).await {
                Ok(bot_user_id) => NavigationIntent::LaunchWebApp(Box::new(WebAppRequest::Main {
                    bot_user_id,
                    bot_username: d.bot_username,
                    start_parameter: d.start_parameter,
                    mode: d.mode,
                })),
                Err(intent) => intent,
            },
            L::AttachmentMenuBot(d) => {
                let d = *d;
                match self.resolve_bot(&d.bot_username).await {
                    Ok(bot_user_id) => {
                        NavigationIntent::LaunchWebApp(Box::new(WebAppRequest::Attachment {
                            bot_user_id,
                            bot_username: d.bot_username,
                            url: d.url,
                            target_chat: d.target_chat,
                        }))
                    }
                    Err(intent) => intent,
                }
            }
            L::StickerSet(d) => self.handle_sticker_set(&d.sticker_set_name).await,
            L::Proxy(d) => Self::handle_proxy(d.proxy),
            L::UserPhoneNumber(d) => {
                let Ok(domain) = self.domain() else {
                    return NavigationIntent::None;
                };
                let phone = d.phone_number.trim().trim_start_matches('+').to_owned();
                match domain.search_user_by_phone_number(phone).await {
                    Ok(user) => match domain.create_private_chat(user.id).await {
                        Ok(chat) => {
                            self.set_draft(chat.id, &d.draft_text).await;
                            self.open_chat_intent(chat.id, d.open_profile).await
                        }
                        Err(err) => error_toast_intent(&gettext("Could not open the chat"), &err),
                    },
                    Err(err) => error_toast_intent(&gettext("User not found"), &err),
                }
            }
            L::SavedMessages => {
                let Some(me) = self.session.me() else {
                    return NavigationIntent::None;
                };
                self.open_user_chat(me.id()).await
            }
            L::Search => NavigationIntent::BeginChatsSearch,
            L::ContactsPage(_) | L::NewPrivateChat => NavigationIntent::ShowContacts,
            L::Settings(d) => NavigationIntent::OpenPreferences {
                page: preferences_page_for_section(d.section.as_ref()),
            },
            L::Theme(_) | L::LanguagePack(_) => NavigationIntent::OpenPreferences {
                page: Some("appearance"),
            },
            L::MyProfilePage(_) => NavigationIntent::OpenPreferences {
                page: Some("account"),
            },
            L::InstantView(d) => {
                let target = if d.fallback_url.is_empty() {
                    d.url
                } else {
                    d.fallback_url
                };
                NavigationIntent::OpenExternalUrl { url: target }
            }
            L::UnknownDeepLink(_) => Self::unsupported(original_url),
            L::NewGroupChat | L::NewChannelChat => {
                NavigationIntent::Toast(gettext("Creating chats from links is not supported yet"))
            }
            _ => Self::unsupported(original_url),
        }
    }

    /// Executes the TDLib mutation after the UI confirmed a [`ConfirmNavigation`].
    pub(crate) async fn execute_confirmed(&self, action: ConfirmAction) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };

        match action {
            ConfirmAction::JoinChatInvite { invite_link } => {
                match domain.join_chat_by_invite_link(invite_link).await {
                    Ok(chat) => match self.wait_for_chat(chat.id).await {
                        Some(model_chat) => NavigationIntent::OpenChat {
                            client_id: domain.client_id(),
                            chat_id: chat.id,
                            jump_to_message_id: None,
                            open_profile: false,
                            model_chat: Some(model_chat),
                            toast: None,
                        },
                        None => NavigationIntent::Toast(gettext(
                            "Joined, but the chat could not be opened",
                        )),
                    },
                    Err(err) if err.message.contains("INVITE_REQUEST_SENT") => {
                        NavigationIntent::Toast(gettext("Join request sent"))
                    }
                    Err(err) => error_toast_intent(&gettext("Could not join the chat"), &err),
                }
            }
            ConfirmAction::AddChatFolder {
                invite_link,
                missing_chat_ids,
            } => {
                match domain
                    .add_chat_folder_by_invite_link(invite_link, missing_chat_ids)
                    .await
                {
                    Ok(()) => NavigationIntent::Toast(gettext("Folder added")),
                    Err(err) => error_toast_intent(&gettext("Could not add the folder"), &err),
                }
            }
            ConfirmAction::StartBot {
                bot_user_id,
                chat_id,
                start_parameter,
            } => {
                if let Err(err) = domain
                    .send_bot_start_message(bot_user_id, chat_id, start_parameter)
                    .await
                {
                    error_toast_intent(&gettext("Could not start the bot"), &err)
                } else {
                    NavigationIntent::None
                }
            }
            ConfirmAction::AddProxy { proxy } => match domain.add_proxy(proxy).await {
                Ok(()) => NavigationIntent::Toast(gettext("Proxy added and enabled")),
                Err(err) => error_toast_intent(&gettext("Could not add the proxy"), &err),
            },
        }
    }

    async fn wait_for_chat(&self, chat_id: ChatId) -> Option<model::Chat> {
        if let Some(chat) = self.session.try_chat(chat_id) {
            return Some(chat);
        }
        let domain = self.domain().ok()?;
        if let Err(err) = domain.get_chat(chat_id).await {
            log::warn!("getChat({chat_id}) failed: {err:?}");
            return None;
        }
        for _ in 0..CHAT_UPDATE_GRACE_TICKS {
            if let Some(chat) = self.session.try_chat(chat_id) {
                return Some(chat);
            }
            glib::timeout_future(CHAT_UPDATE_GRACE_TICK).await;
        }
        let chat = self.session.try_chat(chat_id);
        if chat.is_none() {
            log::warn!("Chat {chat_id} did not reach the session");
        }
        chat
    }

    async fn open_chat_intent(&self, chat_id: ChatId, open_profile: bool) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        match self.wait_for_chat(chat_id).await {
            Some(model_chat) => NavigationIntent::OpenChat {
                client_id: domain.client_id(),
                chat_id,
                jump_to_message_id: None,
                open_profile,
                model_chat: Some(model_chat),
                toast: None,
            },
            None => NavigationIntent::Toast(gettext("Could not open the chat")),
        }
    }

    async fn open_chat_with_toast(&self, chat_id: ChatId, toast: String) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        match self.wait_for_chat(chat_id).await {
            Some(model_chat) => NavigationIntent::OpenChat {
                client_id: domain.client_id(),
                chat_id,
                jump_to_message_id: None,
                open_profile: false,
                model_chat: Some(model_chat),
                toast: Some(toast),
            },
            None => NavigationIntent::Toast(toast),
        }
    }

    async fn open_user_chat(&self, user_id: UserId) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        match domain.create_private_chat(user_id).await {
            Ok(chat) => self.open_chat_intent(chat.id, false).await,
            Err(err) => error_toast_intent(&gettext("Could not open the chat"), &err),
        }
    }

    async fn resolve_public_chat(&self, username: &str) -> Result<tdlib::types::Chat, NavigationIntent> {
        let domain = self.domain().map_err(|_| NavigationIntent::None)?;
        let username = username.trim().trim_start_matches('@').to_owned();
        if username.is_empty() {
            return Err(NavigationIntent::None);
        }
        match domain.search_public_chat(username.clone()).await {
            Ok(chat) => Ok(chat),
            Err(err) => {
                log::warn!("search_public_chat({username}) failed: {err:?}");
                Err(NavigationIntent::Toast(gettext_f(
                    "“@{username}” was not found",
                    &[("username", &username)],
                )))
            }
        }
    }

    async fn resolve_bot(&self, username: &str) -> Result<UserId, NavigationIntent> {
        let chat = self.resolve_public_chat(username).await?;
        match private_user_id(&chat) {
            Some(id) => Ok(id),
            None => Err(NavigationIntent::Toast(gettext(
                "This link does not point to a bot",
            ))),
        }
    }

    async fn set_draft(&self, chat_id: ChatId, text: &str) {
        if text.is_empty() {
            return;
        }
        let Ok(domain) = self.domain() else {
            return;
        };
        if let Err(err) = domain
            .set_chat_draft_text(chat_id, text.to_owned(), unix_now())
            .await
        {
            log::warn!("Failed to set draft in chat {chat_id}: {err:?}");
        }
    }

    fn unsupported(original_url: &str) -> NavigationIntent {
        let trimmed = original_url.trim();
        let is_web = strip_prefix_ci(trimmed, "http://").is_some()
            || strip_prefix_ci(trimmed, "https://").is_some();
        if is_web {
            NavigationIntent::OpenExternalUrl {
                url: original_url.to_owned(),
            }
        } else {
            NavigationIntent::Toast(gettext("This link type is not supported yet"))
        }
    }

    async fn handle_local(&self, link: LocalLink, ctx: LinkContext) -> NavigationIntent {
        match link {
            LocalLink::User(user_id) => self.open_user_chat(user_id).await,
            LocalLink::OpenMessage {
                user_id,
                chat_id,
                message_id,
            } => {
                let Ok(domain) = self.domain() else {
                    return NavigationIntent::None;
                };
                let resolved_chat_id = match (chat_id, user_id) {
                    (Some(chat_id), _) => match domain.get_chat(chat_id).await {
                        Ok(chat) => chat.id,
                        Err(err) => {
                            return error_toast_intent(&gettext("Could not open the chat"), &err)
                        }
                    },
                    (None, Some(user_id)) => match domain.create_private_chat(user_id).await {
                        Ok(chat) => chat.id,
                        Err(err) => {
                            return error_toast_intent(&gettext("Could not open the chat"), &err)
                        }
                    },
                    (None, None) => return NavigationIntent::None,
                };
                let Some(model_chat) = self.wait_for_chat(resolved_chat_id).await else {
                    return NavigationIntent::None;
                };
                NavigationIntent::OpenChat {
                    client_id: domain.client_id(),
                    chat_id: resolved_chat_id,
                    jump_to_message_id: message_id.filter(|id| *id > 0),
                    open_profile: false,
                    model_chat: Some(model_chat),
                    toast: None,
                }
            }
            LocalLink::BotCommand(command) => self.send_command(&command, ctx).await,
            LocalLink::Search(_) => NavigationIntent::BeginChatsSearch,
            LocalLink::BankCard(number) => NavigationIntent::CopyToClipboard {
                text: number.trim().to_owned(),
                toast: gettext("Card number copied"),
            },
            LocalLink::Timestamp(_) => NavigationIntent::None,
        }
    }

    async fn send_command(&self, command: &str, ctx: LinkContext) -> NavigationIntent {
        let Some(chat_id) = ctx.active_chat_id else {
            return NavigationIntent::Toast(gettext("Open a chat to send a command"));
        };
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        if let Err(err) = domain.send_text_message(chat_id, command.to_owned()).await {
            error_toast_intent(&gettext("Could not send the command"), &err)
        } else {
            NavigationIntent::None
        }
    }

    async fn open_message_link(&self, url: &str) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        match domain.get_message_link_info(url.to_owned()).await {
            Ok(info) => {
                if info.chat_id == 0 {
                    return NavigationIntent::Toast(gettext("This message is not accessible"));
                }
                let Some(model_chat) = self.wait_for_chat(info.chat_id).await else {
                    return NavigationIntent::Toast(gettext("Could not open the chat"));
                };
                let (jump_to_message_id, toast) = match info.message {
                    Some(message) => (Some(message.id).filter(|id| *id > 0), None),
                    None => (None, Some(gettext("The message is no longer available"))),
                };
                NavigationIntent::OpenChat {
                    client_id: domain.client_id(),
                    chat_id: info.chat_id,
                    jump_to_message_id,
                    open_profile: false,
                    model_chat: Some(model_chat),
                    toast,
                }
            }
            Err(err) => error_toast_intent(&gettext("Could not open the message link"), &err),
        }
    }

    async fn handle_chat_invite(&self, invite_link: String) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        let info = match domain.check_chat_invite_link(invite_link.clone()).await {
            Ok(info) => info,
            Err(err) => {
                return error_toast_intent(
                    &gettext("This invite link is invalid or has expired"),
                    &err,
                );
            }
        };

        if info.chat_id != 0 && info.accessible_for == 0 {
            return self.open_chat_intent(info.chat_id, false).await;
        }

        let members = info.member_count.max(0);
        let mut body = ngettext_f(
            "{count} member",
            "{count} members",
            members as u32,
            &[("count", &members.to_string())],
        );
        if !info.description.is_empty() {
            body.push_str("\n\n");
            body.push_str(&info.description);
        }
        let (heading, confirm_label) = if info.creates_join_request {
            (
                gettext_f("Request to join “{title}”?", &[("title", &info.title)]),
                gettext("Request to Join"),
            )
        } else {
            (
                gettext_f("Join “{title}”?", &[("title", &info.title)]),
                gettext("Join"),
            )
        };

        NavigationIntent::ConfirmAndExecute(Box::new(ConfirmNavigation {
            heading,
            body,
            confirm_label,
            open_chat: None,
            action: ConfirmAction::JoinChatInvite { invite_link },
        }))
    }

    async fn handle_folder_invite(&self, invite_link: String) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        let info = match domain.check_chat_folder_invite_link(invite_link.clone()).await {
            Ok(info) => info,
            Err(err) => {
                return error_toast_intent(
                    &gettext("This folder link is invalid or has expired"),
                    &err,
                );
            }
        };

        if info.missing_chat_ids.is_empty() {
            return NavigationIntent::Toast(gettext("You already have this folder"));
        }

        let name = info.chat_folder_info.name.text.text.clone();
        let count = info.missing_chat_ids.len();
        let heading = gettext_f("Add folder “{name}”?", &[("name", &name)]);
        let body = ngettext_f(
            "{count} chat will be added to your chat list.",
            "{count} chats will be added to your chat list.",
            count as u32,
            &[("count", &count.to_string())],
        );

        NavigationIntent::ConfirmAndExecute(Box::new(ConfirmNavigation {
            heading,
            body,
            confirm_label: gettext("Add Folder"),
            open_chat: None,
            action: ConfirmAction::AddChatFolder {
                invite_link,
                missing_chat_ids: info.missing_chat_ids,
            },
        }))
    }

    async fn handle_bot_start(&self, d: tdlib::types::InternalLinkTypeBotStart) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        let chat = match self.resolve_public_chat(&d.bot_username).await {
            Ok(chat) => chat,
            Err(intent) => return intent,
        };
        let bot_user_id = private_user_id(&chat);

        let Some(model_chat) = self.wait_for_chat(chat.id).await else {
            return NavigationIntent::Toast(gettext("Could not open the chat"));
        };
        let Some(bot_user_id) = bot_user_id else {
            return NavigationIntent::OpenChat {
                client_id: domain.client_id(),
                chat_id: chat.id,
                jump_to_message_id: None,
                open_profile: false,
                model_chat: Some(model_chat),
                toast: None,
            };
        };

        if d.autostart {
            let toast = match domain
                .send_bot_start_message(bot_user_id, chat.id, d.start_parameter)
                .await
            {
                Ok(()) => None,
                Err(err) => Some(format_error_toast(&gettext("Could not start the bot"), &err)),
            };
            NavigationIntent::OpenChat {
                client_id: domain.client_id(),
                chat_id: chat.id,
                jump_to_message_id: None,
                open_profile: false,
                model_chat: Some(model_chat),
                toast,
            }
        } else if !d.start_parameter.is_empty() {
            let heading = gettext_f("Start @{bot}?", &[("bot", &d.bot_username)]);
            NavigationIntent::ConfirmAndExecute(Box::new(ConfirmNavigation {
                heading,
                body: gettext("The bot will receive the parameter from this link."),
                confirm_label: gettext("Start"),
                open_chat: Some((domain.client_id(), chat.id)),
                action: ConfirmAction::StartBot {
                    bot_user_id,
                    chat_id: chat.id,
                    start_parameter: d.start_parameter,
                },
            }))
        } else {
            NavigationIntent::OpenChat {
                client_id: domain.client_id(),
                chat_id: chat.id,
                jump_to_message_id: None,
                open_profile: false,
                model_chat: Some(model_chat),
                toast: None,
            }
        }
    }

    async fn handle_sticker_set(&self, name: &str) -> NavigationIntent {
        let Ok(domain) = self.domain() else {
            return NavigationIntent::None;
        };
        match domain.search_sticker_set(name.to_owned()).await {
            Ok(set) => NavigationIntent::ShowStickerSet { set_id: set.id },
            Err(err) => error_toast_intent(&gettext("Sticker set not found"), &err),
        }
    }

    fn handle_proxy(proxy: Option<tdlib::types::Proxy>) -> NavigationIntent {
        let Some(proxy) = proxy else {
            return NavigationIntent::Toast(gettext("This proxy link is not valid"));
        };

        let server = format!("{}:{}", proxy.server, proxy.port);
        let heading = gettext("Add Proxy?");
        let body = gettext_f(
            "Connect through the {kind} proxy server {server}?",
            &[
                ("kind", proxy_type_label(&proxy.r#type)),
                ("server", &server),
            ],
        );

        NavigationIntent::ConfirmAndExecute(Box::new(ConfirmNavigation {
            heading,
            body,
            confirm_label: gettext("Add and Enable"),
            open_chat: None,
            action: ConfirmAction::AddProxy { proxy },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_page_maps_known_sections() {
        use tdlib::enums::SettingsSection as S;

        assert_eq!(
            preferences_page_for_section(Some(&S::Appearance(Default::default()))),
            Some("appearance")
        );
        assert_eq!(
            preferences_page_for_section(Some(&S::Notifications(Default::default()))),
            Some("notifications")
        );
        assert_eq!(
            preferences_page_for_section(Some(&S::ChatFolders(Default::default()))),
            Some("folders")
        );
        assert_eq!(preferences_page_for_section(None), None);
    }

    #[test]
    fn proxy_type_label_formats_variants() {
        assert_eq!(
            proxy_type_label(&tdlib::enums::ProxyType::Socks5(Default::default())),
            "SOCKS5"
        );
        assert_eq!(
            proxy_type_label(&tdlib::enums::ProxyType::Http(Default::default())),
            "HTTP"
        );
        assert_eq!(
            proxy_type_label(&tdlib::enums::ProxyType::Mtproto(Default::default())),
            "MTProto"
        );
    }
}
