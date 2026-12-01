use anyhow::{Context, Result, bail};
use reqwest::{Client, Url};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct Telegram {
    http: Client,
    api: String,
    files: String,
}

#[derive(Debug, Deserialize)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
    pub callback_query: Option<CallbackQuery>,
}

#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    pub id: String,
    pub data: Option<String>,
    pub message: Option<Message>,
}

#[derive(Debug, Deserialize)]
pub struct Message {
    pub message_id: i64,
    pub chat: Chat,
    pub message_thread_id: Option<i64>,
    from: Option<Chat>,
    sender_chat: Option<Chat>,
    pub text: Option<String>,
    pub photo: Option<Vec<Photo>>,
    pub sticker: Option<Sticker>,
}

#[derive(Debug, Deserialize)]
pub struct Chat {
    pub id: i64,
}

#[derive(Debug, Deserialize)]
pub struct Photo {
    file_id: String,
    width: u32,
    height: u32,
}

#[derive(Debug, Deserialize)]
pub struct Sticker {
    file_id: String,
    #[serde(default)]
    is_animated: bool,
    #[serde(default)]
    is_video: bool,
    thumbnail: Option<StickerThumbnail>,
}

#[derive(Debug, Deserialize)]
struct StickerThumbnail {
    file_id: String,
}

pub struct Image {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

#[derive(Deserialize)]
struct Response<T> {
    ok: bool,
    result: Option<T>,
    error_code: Option<u16>,
}

#[derive(Deserialize)]
struct File {
    file_path: Option<String>,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Sender {
    Chat(i64),
    User(i64),
    Unknown(i64),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub struct BatchKey(i64, Option<i64>, Sender);

impl Message {
    pub fn batch_key(&self) -> BatchKey {
        let sender = if let Some(chat) = &self.sender_chat {
            Sender::Chat(chat.id)
        } else if let Some(user) = &self.from {
            Sender::User(user.id)
        } else {
            Sender::Unknown(self.message_id)
        };
        BatchKey(self.chat.id, self.message_thread_id, sender)
    }

    pub fn image_id(&self) -> Option<&str> {
        if let Some(photos) = &self.photo {
            return photos
                .iter()
                .max_by_key(|photo| u64::from(photo.width) * u64::from(photo.height))
                .map(|photo| photo.file_id.as_str());
        }
        let sticker = self.sticker.as_ref()?;
        if sticker.is_animated || sticker.is_video {
            return sticker
                .thumbnail
                .as_ref()
                .map(|image| image.file_id.as_str());
        }
        Some(sticker.file_id.as_str())
    }
}

impl Telegram {
    pub fn new(http: Client, base: &str, token: &str) -> Self {
        Self {
            http,
            api: format!("{base}/bot{token}"),
            files: format!("{base}/file/bot{token}"),
        }
    }

    async fn request<T: DeserializeOwned>(&self, method: &str, payload: Value) -> Result<T> {
        // reqwest's errors can include a URL containing the bot token.
        let response: Response<T> = self
            .http
            .post(format!("{}/{method}", self.api))
            .json(&payload)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)
            .with_context(|| format!("Telegram {method}"))?
            .json()
            .await
            .map_err(reqwest::Error::without_url)
            .with_context(|| format!("Decoding Telegram {method} response"))?;

        if !response.ok {
            bail!("Telegram {method} failed (code {:?})", response.error_code);
        }
        response
            .result
            .with_context(|| format!("Telegram {method} response is missing its result"))
    }

    pub async fn updates(&self, offset: i64) -> Result<Vec<Update>> {
        self.request(
            "getUpdates",
            json!({ "offset": offset, "timeout": 10, "allowed_updates": ["message", "callback_query"] }),
        )
        .await
    }

    pub async fn username(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct BotUser {
            username: String,
        }

        let bot: BotUser = self.request("getMe", json!({})).await?;
        Ok(bot.username)
    }

    pub async fn send_menu(&self, message: &Message, text: &str, keyboard: Value) -> Result<()> {
        let mut payload = json!({
            "chat_id": message.chat.id,
            "text": text,
            "reply_markup": keyboard,
        });
        if let Some(thread_id) = message.message_thread_id {
            payload["message_thread_id"] = json!(thread_id);
        }
        self.request::<Value>("sendMessage", payload).await?;
        Ok(())
    }

    pub async fn edit_menu(&self, message: &Message, text: &str, keyboard: Value) -> Result<()> {
        self.request::<Value>(
            "editMessageText",
            json!({
                "chat_id": message.chat.id,
                "message_id": message.message_id,
                "text": text,
                "reply_markup": keyboard,
            }),
        )
        .await?;
        Ok(())
    }

    pub async fn answer_callback(&self, id: &str) -> Result<()> {
        self.request::<bool>("answerCallbackQuery", json!({"callback_query_id": id}))
            .await?;
        Ok(())
    }

    pub async fn image(&self, file_id: &str) -> Result<Image> {
        let file: File = self
            .request("getFile", json!({ "file_id": file_id }))
            .await?;
        let path = file
            .file_path
            .context("Telegram did not supply a file path")?;
        let extension = match path
            .rsplit('.')
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("jpg" | "jpeg") => "jpg",
            Some("png") => "png",
            Some("webp") => "webp",
            Some("gif") => "gif",
            _ => bail!("Unsupported Telegram image format"),
        };
        let mut url =
            Url::parse(&self.files).map_err(|_| anyhow::anyhow!("Invalid Telegram file base"))?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid Telegram file base"))?
            .extend(path.split('/'));
        let bytes = self
            .http
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)
            .context("Downloading Telegram image")?
            .bytes()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Reading Telegram image")?
            .to_vec();
        Ok(Image { bytes, extension })
    }

    pub async fn reply(&self, message: &Message, text: &str) -> Result<()> {
        let mut payload = json!({
            "chat_id": message.chat.id,
            "text": text,
            "reply_parameters": { "message_id": message.message_id },
        });
        if let Some(thread_id) = message.message_thread_id {
            payload["message_thread_id"] = json!(thread_id);
        }
        self.request::<Value>("sendMessage", payload).await?;
        Ok(())
    }
}
