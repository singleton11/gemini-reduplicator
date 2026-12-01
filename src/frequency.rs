use crate::telegram::{CallbackQuery, Message, Telegram};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Often,
    Medium,
    Rare,
}

impl Mode {
    const ALL: [Self; 3] = [Self::Often, Self::Medium, Self::Rare];

    fn settings(self) -> (&'static str, &'static str, u8) {
        match self {
            Self::Often => ("often", "Часто", 1),
            Self::Medium => ("medium", "Средне", 3),
            Self::Rare => ("rare", "Редко", 8),
        }
    }

    fn from_argument(argument: &str) -> Option<Self> {
        let argument = argument.to_lowercase();
        Self::ALL.into_iter().find(|mode| {
            let (name, label, _) = mode.settings();
            argument == name || argument == label.to_lowercase()
        })
    }

    fn menu_text(self) -> String {
        let (_, label, batches) = self.settings();
        let cadence = if batches == 1 {
            "на каждый батч".to_owned()
        } else {
            format!("на каждый {batches}-й батч")
        };
        format!("Частота хуефикации — {} ({cadence}).", label.to_lowercase())
    }

    fn keyboard(self) -> Value {
        let row: Vec<_> = Self::ALL
            .into_iter()
            .map(|mode| {
                let (name, label, _) = mode.settings();
                let text = if self == mode {
                    format!("✓ {label}")
                } else {
                    label.to_owned()
                };
                json!({"text": text, "callback_data": format!("frequency:{name}")})
            })
            .collect();
        json!({"inline_keyboard": [row]})
    }
}

#[derive(Default)]
pub struct Frequency {
    chats: HashMap<i64, (Mode, u8)>,
    bot_username: Option<String>,
}

impl Frequency {
    fn mode(&self, chat_id: i64) -> Mode {
        self.chats
            .get(&chat_id)
            .map_or(Mode::Often, |state| state.0)
    }

    fn set_mode(&mut self, chat_id: i64, mode: Mode) {
        if self.mode(chat_id) != mode {
            if mode == Mode::Often {
                self.chats.remove(&chat_id);
            } else {
                self.chats.insert(chat_id, (mode, 0));
            }
        }
    }

    pub fn should_reply(&mut self, chat_id: i64) -> bool {
        let Some((mode, count)) = self.chats.get_mut(&chat_id) else {
            return true;
        };
        *count += 1;
        if *count < mode.settings().2 {
            return false;
        }
        *count = 0;
        true
    }

    pub async fn handle_command(&mut self, telegram: &Telegram, message: &Message) -> Result<bool> {
        let Some(text) = message.text.as_deref().filter(|text| text.starts_with('/')) else {
            return Ok(false);
        };
        let (command, argument) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let (name, recipient) = command.split_once('@').unwrap_or((command, ""));
        if name != "/frequency" {
            return Ok(false);
        }
        if !recipient.is_empty() {
            if self.bot_username.is_none() {
                self.bot_username = Some(telegram.username().await?);
            }
            if !self
                .bot_username
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(recipient))
            {
                return Ok(true);
            }
        }

        let argument = argument.trim();
        let selected = Mode::from_argument(argument);
        let chat_id = message.chat.id;
        if let Some(mode) = selected {
            self.set_mode(chat_id, mode);
        }
        let mode = self.mode(chat_id);
        let mut text = mode.menu_text();
        if !argument.is_empty() && selected.is_none() {
            text = format!("Выбери один из режимов ниже.\n\n{text}");
        }
        telegram.send_menu(message, &text, mode.keyboard()).await?;
        Ok(true)
    }

    pub async fn handle_callback(
        &mut self,
        telegram: &Telegram,
        query: CallbackQuery,
    ) -> Result<()> {
        let Some(name) = query
            .data
            .as_deref()
            .and_then(|data| data.strip_prefix("frequency:"))
        else {
            return Ok(());
        };
        let selection = Mode::ALL.into_iter().find(|mode| mode.settings().0 == name);
        let update = selection.zip(query.message);
        if let Some((mode, message)) = &update {
            self.set_mode(message.chat.id, *mode);
        }

        let acknowledged = telegram.answer_callback(&query.id).await;
        if let Some((mode, message)) = update {
            let text = mode.menu_text();
            if message.text.as_deref() != Some(&text) {
                telegram.edit_menu(&message, &text, mode.keyboard()).await?;
            }
        }
        acknowledged
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_batches_per_chat_and_resets_only_when_mode_changes() {
        let mut frequency = Frequency::default();
        frequency.set_mode(1, Mode::Medium);
        frequency.set_mode(2, Mode::Rare);
        for batch in 1..=16 {
            assert_eq!(frequency.should_reply(1), batch % 3 == 0);
            assert_eq!(frequency.should_reply(2), batch % 8 == 0);
            assert!(frequency.should_reply(3));
        }
        frequency.set_mode(1, Mode::Medium);
        assert!(!frequency.should_reply(1));
        assert!(frequency.should_reply(1));
        frequency.set_mode(1, Mode::Rare);
        assert!((1..8).all(|_| !frequency.should_reply(1)));
        assert!(frequency.should_reply(1));
        frequency.set_mode(1, Mode::Often);
        assert!(frequency.should_reply(1));
    }
}
