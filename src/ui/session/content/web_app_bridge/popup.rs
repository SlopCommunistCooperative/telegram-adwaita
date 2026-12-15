use serde_json::Value;

pub(crate) enum PopupButtonKind {
    Default,
    Ok,
    Close,
    Cancel,
    Destructive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PopupButton {
    pub(crate) id: String,
    pub(crate) kind: PopupButtonKind,
    /// Label from the Mini App (only used by `default` and `destructive` buttons).
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PopupParams {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) buttons: Vec<PopupButton>,
}

pub(crate) const MAX_POPUP_BUTTONS: usize = 3;

/// Validates the payload of `web_app_open_popup`.
pub(crate) fn parse_popup(data: &Value) -> Option<PopupParams> {
    let message = data.get("message")?.as_str()?.trim();
    if message.is_empty() {
        return None;
    }

    let buttons = data.get("buttons")?.as_array()?;
    if buttons.is_empty() || buttons.len() > MAX_POPUP_BUTTONS {
        return None;
    }

    let buttons = buttons
        .iter()
        .map(|button| {
            let kind = match button.get("type").and_then(Value::as_str).unwrap_or("default") {
                "default" => PopupButtonKind::Default,
                "ok" => PopupButtonKind::Ok,
                "close" => PopupButtonKind::Close,
                "cancel" => PopupButtonKind::Cancel,
                "destructive" => PopupButtonKind::Destructive,
                _ => return None,
            };
            let text = button.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
            if matches!(kind, PopupButtonKind::Default | PopupButtonKind::Destructive)
                && text.trim().is_empty()
            {
                return None;
            }

            Some(PopupButton {
                id: button.get("id").and_then(Value::as_str).unwrap_or_default().to_owned(),
                kind,
                text,
            })
        })
        .collect::<Option<Vec<_>>>()?;

    Some(PopupParams {
        title: data.get("title").and_then(Value::as_str).unwrap_or_default().to_owned(),
        message: message.to_owned(),
        buttons,
    })
}

// ─── Storage events ──────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]

#[cfg(test)]
mod tests {
    use super::*;

    // Popups

    #[test]
    fn popup_parsing() {
        let popup = parse_popup(&json!({
            "title": "T",
            "message": " Sure? ",
            "buttons": [
                {"id": "y", "type": "destructive", "text": "Delete"},
                {"id": "n", "type": "cancel"},
            ],
        }))
        .unwrap();
        assert_eq!(popup.title, "T");
        assert_eq!(popup.message, "Sure?");
        assert_eq!(popup.buttons.len(), 2);
        assert_eq!(popup.buttons[0].kind, PopupButtonKind::Destructive);
        assert_eq!(popup.buttons[1].id, "n");

        // Defaults: button type "default", missing title.
        let popup = parse_popup(&json!({"message": "m", "buttons": [{"id": "1", "text": "Go"}]})).unwrap();
        assert_eq!(popup.title, "");
        assert_eq!(popup.buttons[0].kind, PopupButtonKind::Default);
    }

    #[test]
    fn popup_validation() {
        let btn = json!({"id": "a", "type": "ok"});
        assert!(parse_popup(&json!({"message": "", "buttons": [btn]})).is_none());
        assert!(parse_popup(&json!({"message": "m"})).is_none());
        assert!(parse_popup(&json!({"message": "m", "buttons": []})).is_none());
        assert!(parse_popup(&json!({"message": "m", "buttons": [btn, btn, btn, btn]})).is_none());
        assert!(parse_popup(&json!({"message": "m", "buttons": [{"id": "a", "type": "bogus"}]})).is_none());
        // default/destructive buttons need a label.
        assert!(parse_popup(&json!({"message": "m", "buttons": [{"id": "a", "type": "default"}]})).is_none());
    }

}
