# Gemini Reduplicator

A Telegram bot that replies in Russian using «хуефикация». It reads ordinary message updates by long polling and replies to each original message. For photos it uses the largest supplied size. For static stickers it uses the sticker image, and for animated and video stickers it uses the Telegram thumbnail when available.

## Run locally

Install Rust 1.94 or newer and put Codex CLI on your `PATH`. The bot calls the official non-interactive command `codex exec --model gpt-6-luna` with text and optional image input. It uses the saved Codex login or a `CODEX_API_KEY` with access to GPT-6 Luna. [Non-interactive mode and authentication](https://learn.chatgpt.com/docs/non-interactive-mode), [GPT-6 Luna in Codex](https://learn.chatgpt.com/docs/models#6-luna)

```sh
codex login status
# If needed, run codex login before starting the bot.
cargo build --locked --release
target/release/gemini-reduplicator --check-model
target/release/gemini-reduplicator --check-model /path/to/test-image.png
```

The model checks use synthetic prompts and do not contact Telegram. The text check should print `LUNA_OK`. The optional PNG check asks for its dominant color.

With `TELEGRAM_TOKEN` set to the token for the intended bot, start polling with:

```sh
target/release/gemini-reduplicator
```

## Docker

```sh
docker buildx build --load --platform linux/amd64 -t gemini-reduplicator:local .
```

With a suitable `CODEX_API_KEY` set in the host environment:

```sh
docker run --rm -e CODEX_API_KEY gemini-reduplicator:local --check-model
docker run --rm -e CODEX_API_KEY -e TELEGRAM_TOKEN gemini-reduplicator:local
```

To use a ChatGPT sign-in in the container instead, sign in with device authentication and reuse the credential volume across runs. [Codex authentication on headless devices](https://learn.chatgpt.com/docs/auth#login-on-headless-devices)

```sh
docker run --rm -it -v gemini-codex:/home/node/.codex --entrypoint codex gemini-reduplicator:local login --device-auth
docker run --rm -v gemini-codex:/home/node/.codex gemini-reduplicator:local --check-model
docker run --rm -v gemini-codex:/home/node/.codex -e TELEGRAM_TOKEN gemini-reduplicator:local
```

## Tests

```sh
cargo test --locked
```

The tests use a loopback Telegram server and a local Codex fixture. They exercise text and image prompts, attachment download, reply threading, and failure handling without credentials.
