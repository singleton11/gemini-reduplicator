mod luna;
mod responses;
mod telegram;

#[cfg(all(test, unix))]
mod tests;

use anyhow::{Context, Result, bail};
use luna::Luna;
use responses::Responses;
use std::{env, path::PathBuf, time::Duration};
use telegram::{Image, Message, Telegram};
use tokio::task::JoinSet;

const TEXT_PROMPT: &str = include_str!("../resources/prompt-template.txt");
const IMAGE_PROMPT: &str = include_str!("../resources/batch-image-prompt-template.txt");

#[derive(Clone)]
enum Model {
    Codex(Luna),
    OpenAi(Responses),
}

impl Model {
    fn from_env() -> Result<Self> {
        match env::var("OPENAI_API_KEY") {
            Ok(key) if !key.trim().is_empty() => {
                let http = reqwest::Client::builder()
                    .connect_timeout(Duration::from_secs(10))
                    .timeout(Duration::from_secs(60))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()?;
                Ok(Self::OpenAi(Responses::new(
                    http,
                    "https://api.openai.com/v1/responses".to_owned(),
                    key,
                )))
            }
            Ok(_) => bail!("OPENAI_API_KEY is empty"),
            Err(env::VarError::NotPresent) => Ok(Self::Codex(Luna::new("codex".into()))),
            Err(error) => Err(error).context("Reading OPENAI_API_KEY"),
        }
    }

    async fn respond(&self, prompt: &str, image: Option<Image>) -> Result<String> {
        match self {
            Self::Codex(client) => client.respond(prompt, image).await,
            Self::OpenAi(client) => client.respond(prompt, image).await,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let luna = Model::from_env()?;
    let mut args = env::args_os().skip(1);
    if let Some(option) = args.next() {
        if option != "--check-model" {
            bail!("Usage: gemini-reduplicator [--check-model [PNG_IMAGE]]");
        }
        let image = args
            .next()
            .map(|path| {
                Ok::<_, anyhow::Error>(Image {
                    bytes: std::fs::read(PathBuf::from(path)).context("Reading smoke-test PNG")?,
                    extension: "png",
                })
            })
            .transpose()?;
        if args.next().is_some() {
            bail!("Usage: gemini-reduplicator [--check-model [PNG_IMAGE]]");
        }
        let prompt = if image.is_some() {
            "Name the dominant color in the attached image using one English word."
        } else {
            "Reply with exactly LUNA_OK."
        };
        println!("{}", luna.respond(prompt, image).await?);
        return Ok(());
    }

    let token =
        env::var("TELEGRAM_TOKEN").context("Set TELEGRAM_TOKEN to the Telegram bot token")?;
    if token.trim().is_empty() {
        bail!("TELEGRAM_TOKEN is empty");
    }
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let telegram = Telegram::new(http, "https://api.telegram.org", &token);
    eprintln!("Starting Telegram polling with {}", luna::MODEL);

    tokio::select! {
        () = poll(&telegram, &luna) => {}
        result = tokio::signal::ctrl_c() => result.context("Listening for Ctrl-C")?,
    }
    Ok(())
}

async fn poll(telegram: &Telegram, luna: &Model) {
    let mut offset = 0;
    let mut workers = JoinSet::new();
    loop {
        let updates = match telegram.updates(offset).await {
            Ok(updates) => updates,
            Err(error) => {
                eprintln!("{error:#}");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        for update in updates {
            offset = offset.max(update.update_id + 1);
            let Some(message) = update.message else {
                continue;
            };
            while workers.len() >= 16 {
                if let Some(Err(error)) = workers.join_next().await {
                    eprintln!("Message worker failed: {error}");
                }
            }
            let telegram = telegram.clone();
            let luna = luna.clone();
            workers.spawn(async move {
                let message_id = message.message_id;
                if let Err(error) = process_message(&telegram, &luna, message).await {
                    eprintln!("Error processing Telegram message {message_id}: {error:#}");
                }
            });
        }
        while let Some(result) = workers.try_join_next() {
            if let Err(error) = result {
                eprintln!("Message worker failed: {error}");
            }
        }
    }
}

async fn process_message(telegram: &Telegram, luna: &Model, message: Message) -> Result<()> {
    let (prompt, image) = match message
        .text
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        Some(text) => (TEXT_PROMPT.replace("{{ placeholder }}", text), None),
        None => {
            let image = match message.image_id() {
                Some(id) => match telegram.image(id).await {
                    Ok(image) => Some(image),
                    Err(error) => {
                        eprintln!(
                            "Telegram message {} has no usable image: {error:#}",
                            message.message_id
                        );
                        None
                    }
                },
                None => None,
            };
            (IMAGE_PROMPT.replace("{{ text_content }}", ""), image)
        }
    };
    let response = luna.respond(&prompt, image).await?;
    telegram.reply(&message, &response).await
}
