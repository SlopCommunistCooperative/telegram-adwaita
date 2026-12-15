//! Bot command menu: matching logic and the list widget shared by the "Commands"
//! popover and the `/` autocomplete popover of the `ChatActionBar`.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use gtk::prelude::*;
use tdlib::types::BotCommand;

/// Returns the command query (the text after the leading `/`) if `text` is a command
/// being typed: it has to start with `/` and must not contain any whitespace yet.
///
/// A `/` anywhere else in the text (or after leading whitespace) is not a command.
pub(crate) fn command_query(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('/')?;
    if rest.chars().any(char::is_whitespace) {
        return None;
    }
    Some(rest)
}

/// Strips the optional `@botname` suffix (as in `/help@MyBot`) and lowercases the query.
fn normalize_query(query: &str) -> String {
    query.split('@').next().unwrap_or_default().to_lowercase()
}

/// Filters `commands` by `query` (as returned by [`command_query`]).
///
/// Commands whose name starts with the query come first, followed by commands that
/// contain it in their name and finally commands that match through their description.
/// The relative order of the bot's own command list is preserved inside each group.
pub(crate) fn filter_commands<'a>(commands: &'a [BotCommand], query: &str) -> Vec<&'a BotCommand> {
    let query = normalize_query(query);
    if query.is_empty() {
        return commands.iter().collect();
    }

    let mut by_prefix = Vec::new();
    let mut by_name = Vec::new();
    let mut by_description = Vec::new();

    for command in commands {
        let name = command.command.to_lowercase();
        if name.starts_with(&query) {
            by_prefix.push(command);
        } else if name.contains(&query) {
            by_name.push(command);
        } else if command.description.to_lowercase().contains(&query) {
            by_description.push(command);
        }
    }

    by_prefix.extend(by_name);
    by_prefix.extend(by_description);
    by_prefix
}

/// Returns `true` if `query` is exactly the name of one of the `commands`.
pub(crate) fn is_exact_match(commands: &[BotCommand], query: &str) -> bool {
    let query = normalize_query(query);
    !query.is_empty() && commands.iter().any(|c| c.command.to_lowercase() == query)
}

/// The text that is sent / inserted for `command`.
pub(crate) fn command_text(command: &BotCommand) -> String {
    format!("/{}", command.command)
}

type PickCallback = Rc<dyn Fn(&BotCommand)>;

/// A scrollable list of bot commands.
#[derive(Clone)]
pub(crate) struct CommandList {
    scrolled: gtk::ScrolledWindow,
    list: gtk::ListBox,
    commands: Rc<RefCell<Vec<BotCommand>>>,
    on_pick: Rc<RefCell<Option<PickCallback>>>,
}

impl fmt::Debug for CommandList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandList")
            .field("commands", &self.commands.borrow().len())
            .finish()
    }
}

impl CommandList {
    pub(crate) fn new() -> Self {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Browse)
            .activate_on_single_click(true)
            .css_classes(["navigation-sidebar", "bot-commands-list"])
            .build();

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(280)
            .min_content_width(310)
            .child(&list)
            .build();

        let commands: Rc<RefCell<Vec<BotCommand>>> = Rc::default();
        let on_pick: Rc<RefCell<Option<PickCallback>>> = Rc::default();

        list.connect_row_activated({
            let commands = commands.clone();
            let on_pick = on_pick.clone();
            move |_, row| {
                let command = usize::try_from(row.index())
                    .ok()
                    .and_then(|i| commands.borrow().get(i).cloned());
                let callback = on_pick.borrow().clone();
                if let (Some(command), Some(callback)) = (command, callback) {
                    callback(&command);
                }
            }
        });

        Self {
            scrolled,
            list,
            commands,
            on_pick,
        }
    }

    pub(crate) fn widget(&self) -> &gtk::ScrolledWindow {
        &self.scrolled
    }

    /// Configures this list as a clickable popup menu (no persistent selection highlight).
    pub(crate) fn set_menu_mode(&self, menu_mode: bool) {
        if menu_mode {
            self.list.set_selection_mode(gtk::SelectionMode::None);
            self.list.unselect_all();
        } else {
            self.list.set_selection_mode(gtk::SelectionMode::Browse);
        }
    }

    /// Sets the callback invoked when a command row is clicked.
    pub(crate) fn set_on_pick(&self, callback: impl Fn(&BotCommand) + 'static) {
        self.on_pick.replace(Some(Rc::new(callback)));
    }

    /// Replaces the shown commands and selects the first one (in autocomplete mode).
    pub(crate) fn set_commands<'a>(&self, commands: impl IntoIterator<Item = &'a BotCommand>) {
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }

        let commands: Vec<BotCommand> = commands.into_iter().cloned().collect();
        for command in &commands {
            self.list.append(&build_row(command));
        }
        self.commands.replace(commands);

        if self.list.selection_mode() != gtk::SelectionMode::None {
            self.select_index(0);
        }
    }

    /// Returns the currently highlighted command, if any.
    pub(crate) fn selected_command(&self) -> Option<BotCommand> {
        let index = usize::try_from(self.list.selected_row()?.index()).ok()?;
        self.commands.borrow().get(index).cloned()
    }

    /// Moves the highlighted row by `delta` rows (wrapping around).
    pub(crate) fn move_selection(&self, delta: i32) {
        let len = self.commands.borrow().len() as i32;
        if len == 0 {
            return;
        }
        let current = self.list.selected_row().map(|r| r.index()).unwrap_or(-1);
        let next = if current < 0 {
            if delta >= 0 {
                0
            } else {
                len - 1
            }
        } else {
            (current + delta).rem_euclid(len)
        };
        self.select_index(next);
    }

    fn select_index(&self, index: i32) {
        let Some(row) = self.list.row_at_index(index) else {
            self.list.unselect_all();
            return;
        };
        self.list.select_row(Some(&row));

        // Keep the selected row visible.
        let adjustment = self.scrolled.vadjustment();
        let Some(bounds) = row.compute_bounds(&self.list) else {
            return;
        };
        let (top, bottom) = (
            bounds.y() as f64,
            (bounds.y() + bounds.height()) as f64,
        );
        if top < adjustment.value() {
            adjustment.set_value(top);
        } else if bottom > adjustment.value() + adjustment.page_size() {
            adjustment.set_value(bottom - adjustment.page_size());
        }
    }
}

impl Default for CommandList {
    fn default() -> Self {
        Self::new()
    }
}

fn build_row(command: &BotCommand) -> gtk::ListBoxRow {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(8)
        .margin_end(8)
        .build();

    content.append(
        &gtk::Label::builder()
            .label(command_text(command))
            .xalign(0.0)
            .css_classes(["heading", "accent"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build(),
    );

    if !command.description.is_empty() {
        content.append(
            &gtk::Label::builder()
                .label(command.description.as_str())
                .xalign(0.0)
                .css_classes(["caption", "dim-label"])
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        );
    }

    let row = gtk::ListBoxRow::builder()
        .child(&content)
        .focusable(false)
        .build();
    row.set_tooltip_text(Some(&command_text(command)));
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(command: &str, description: &str) -> BotCommand {
        BotCommand {
            command: command.into(),
            description: description.into(),
        }
    }

    fn names<'a>(commands: &[&'a BotCommand]) -> Vec<&'a str> {
        commands.iter().map(|c| c.command.as_str()).collect()
    }

    #[test]
    fn command_query_requires_a_leading_slash() {
        assert_eq!(command_query("/"), Some(""));
        assert_eq!(command_query("/he"), Some("he"));
        assert_eq!(command_query("/help@MyBot"), Some("help@MyBot"));
        assert_eq!(command_query("hello /he"), None);
        assert_eq!(command_query(" /he"), None);
        assert_eq!(command_query("he/lp"), None);
        assert_eq!(command_query(""), None);
    }

    #[test]
    fn command_query_stops_at_whitespace() {
        assert_eq!(command_query("/help me"), None);
        assert_eq!(command_query("/start\n"), None);
        assert_eq!(command_query("/start "), None);
    }

    #[test]
    fn filter_matches_prefix_of_command_name() {
        let commands = vec![
            cmd("start", "Begin"),
            cmd("help", "Get info"),
            cmd("settings", "Change options"),
        ];

        assert_eq!(names(&filter_commands(&commands, "he")), ["help"]);
        assert_eq!(names(&filter_commands(&commands, "HE")), ["help"]);
        assert_eq!(
            names(&filter_commands(&commands, "s")),
            ["start", "settings"]
        );
        assert!(filter_commands(&commands, "zzz").is_empty());
    }

    #[test]
    fn filter_returns_everything_for_an_empty_query() {
        let commands = vec![cmd("a", ""), cmd("b", "")];
        assert_eq!(names(&filter_commands(&commands, "")), ["a", "b"]);
    }

    #[test]
    fn filter_ranks_prefix_then_name_then_description() {
        let commands = vec![
            cmd("about", "Info about the bot"),
            cmd("settings", "Preferences"),
            cmd("set_lang", "Language"),
            cmd("info", "Show settings overview"),
        ];

        // "set": prefix matches (settings, set_lang), then description match (info).
        assert_eq!(
            names(&filter_commands(&commands, "set")),
            ["settings", "set_lang", "info"]
        );
        // "tin": name-contains (settings) before description matches (info).
        assert_eq!(
            names(&filter_commands(&commands, "tin")),
            ["settings", "info"]
        );
    }

    #[test]
    fn filter_ignores_the_bot_username_suffix() {
        let commands = vec![cmd("help", "Show help"), cmd("start", "Start")];
        assert_eq!(names(&filter_commands(&commands, "help@MyBot")), ["help"]);
        assert_eq!(
            names(&filter_commands(&commands, "@MyBot")),
            ["help", "start"]
        );
    }

    #[test]
    fn exact_match_is_case_insensitive() {
        let commands = vec![cmd("help", ""), cmd("start", "")];
        assert!(is_exact_match(&commands, "help"));
        assert!(is_exact_match(&commands, "HELP@MyBot"));
        assert!(!is_exact_match(&commands, "hel"));
        assert!(!is_exact_match(&commands, ""));
    }

    #[test]
    fn command_text_adds_the_slash() {
        assert_eq!(command_text(&cmd("start", "")), "/start");
    }
}
