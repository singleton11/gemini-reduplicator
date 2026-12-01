mod frequency;
mod luna;
mod responses;
mod telegram;

#[cfg(all(test, unix))]
mod tests;

use anyhow::{Context, Result, bail};
use frequency::Frequency;
use luna::Luna;
use responses::Responses;
use std::{
    collections::{HashMap, VecDeque},
    env,
    path::PathBuf,
    time::Duration,
};
use telegram::{BatchKey, Image, Message, Telegram};
use tokio::{
    task::JoinSet,
    time::{Instant, sleep_until},
};

const TEXT_PROMPT: &str = include_str!("../resources/prompt-template.txt");
const BATCH_PROMPT: &str = include_str!("../resources/batch-prompt-template.txt");
const QUIET_PERIOD: Duration = Duration::from_millis(1500);
const MAX_BATCH_WAIT: Duration = Duration::from_secs(5);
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

    async fn respond(&self, prompt: &str, images: Vec<Image>) -> Result<String> {
        match self {
            Self::Codex(client) => client.respond(prompt, images).await,
            Self::OpenAi(client) => client.respond(prompt, images).await,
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
        println!(
            "{}",
            luna.respond(prompt, image.into_iter().collect()).await?
        );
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

struct PendingBatch {
    messages: Vec<Message>,
    deadline: Instant,
    max_deadline: Instant,
}

async fn poll(telegram: &Telegram, luna: &Model) {
    let mut offset = 0;
    let mut frequency = Frequency::default();
    let mut workers = JoinSet::new();
    let mut pending = HashMap::<BatchKey, PendingBatch>::new();
    let mut ready = VecDeque::new();

    loop {
        let updates = next_updates(telegram, offset);
        tokio::pin!(updates);
        let updates = loop {
            while workers.len() < 16 {
                let Some(messages) = ready.pop_front() else {
                    break;
                };
                let telegram = telegram.clone();
                let luna = luna.clone();
                workers.spawn(async move {
                    if let Err(error) = process_batch(&telegram, &luna, messages).await {
                        eprintln!("Error processing Telegram batch: {error:#}");
                    }
                });
            }

            let next_batch = pending
                .iter()
                .min_by_key(|(_, batch)| batch.deadline)
                .map(|(key, batch)| (*key, batch.deadline));

            tokio::select! {
                biased;
                key = wait_for_batch(next_batch) => {
                    if let Some(batch) = pending.remove(&key)
                        && frequency.should_reply(batch.messages[0].chat.id)
                    {
                        ready.push_back(batch.messages);
                    }
                }
                result = workers.join_next(), if !workers.is_empty() => {
                    if let Some(Err(error)) = result {
                        eprintln!("Message worker failed: {error}");
                    }
                }
                updates = &mut updates, if ready.is_empty() => break updates,
            }
        };

        let now = Instant::now();
        for update in updates {
            offset = offset.max(update.update_id + 1);
            if let Some(query) = update.callback_query {
                if let Err(error) = frequency.handle_callback(telegram, query).await {
                    eprintln!("Handling frequency button: {error:#}");
                }
                continue;
            }
            let Some(message) = update.message else {
                continue;
            };
            match frequency.handle_command(telegram, &message).await {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    eprintln!("Handling frequency command: {error:#}");
                    continue;
                }
            }
            let batch = pending
                .entry(message.batch_key())
                .or_insert_with(|| PendingBatch {
                    messages: Vec::new(),
                    deadline: now,
                    max_deadline: now + MAX_BATCH_WAIT,
                });
            batch.messages.push(message);
            batch.deadline = (now + QUIET_PERIOD).min(batch.max_deadline);
        }
    }
}

async fn next_updates(telegram: &Telegram, offset: i64) -> Vec<telegram::Update> {
    loop {
        match telegram.updates(offset).await {
            Ok(updates) => return updates,
            Err(error) => {
                eprintln!("{error:#}");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

async fn wait_for_batch(next_batch: Option<(BatchKey, Instant)>) -> BatchKey {
    match next_batch {
        Some((key, deadline)) => {
            sleep_until(deadline).await;
            key
        }
        None => std::future::pending().await,
    }
}

async fn process_batch(telegram: &Telegram, luna: &Model, messages: Vec<Message>) -> Result<()> {
    let last = messages.last().context("Empty Telegram batch")?;
    let mut images = Vec::new();
    let mut inputs = Vec::new();
    for message in &messages {
        if let Some(text) = message
            .text
            .as_deref()
            .filter(|text| !text.trim().is_empty())
        {
            inputs.push(text.to_owned());
        } else {
            if let Some(id) = message.image_id() {
                match telegram.image(id).await {
                    Ok(image) => {
                        images.push(image);
                        inputs.push(format!("[изображение {}]", images.len()));
                        continue;
                    }
                    Err(error) => eprintln!(
                        "Telegram message {} has no usable image: {error:#}",
                        message.message_id
                    ),
                }
            }
            inputs.push("[сообщение без текста или доступного изображения]".to_owned());
        }
    }

    let prompt = if inputs.len() > 1 {
        let list = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| format!("{}. {input}", index + 1))
            .collect::<Vec<_>>()
            .join("\n\n");
        BATCH_PROMPT.replace("{{ placeholder }}", &list)
    } else if last
        .text
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty())
    {
        TEXT_PROMPT.replace("{{ placeholder }}", &inputs[0])
    } else {
        IMAGE_PROMPT.replace("{{ text_content }}", "")
    };

    let response = luna.respond(&prompt, images).await?;
    telegram.reply(last, &response).await
}
