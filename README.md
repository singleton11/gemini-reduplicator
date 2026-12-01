# Gemini Reduplicator

A Telegram bot that replies in Russian using «хуефикация». It reads ordinary message updates by long polling. Messages from the same sender in the same chat and topic are grouped after 1.5 seconds of quiet, or after at most 5 seconds from the first message in a burst. The bot replies to the last message with one line per message in the group. For photos it uses the largest supplied size. For static stickers it uses the sticker image, and for animated and video stickers it uses the Telegram thumbnail when available.

## Run locally

Install Rust 1.94 or newer. Set `OPENAI_API_KEY` to use a project key with access to GPT-6 Luna through the OpenAI Responses API. If the variable is unset, put Codex CLI on your `PATH` and use a saved login or `CODEX_API_KEY` with access to GPT-6 Luna. Both interfaces accept text and images. [GPT-6 Luna in the API](https://developers.openai.com/api/docs/models/gpt-6-luna), [Codex non-interactive mode and authentication](https://learn.chatgpt.com/docs/non-interactive-mode)

```sh
# For a saved Codex login, run codex login status first.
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

With `OPENAI_API_KEY` set in the host environment:

```sh
docker run --rm -e OPENAI_API_KEY gemini-reduplicator:local --check-model
docker run --rm -e OPENAI_API_KEY -e TELEGRAM_TOKEN gemini-reduplicator:local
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

The tests use loopback Telegram and Responses API servers and a local Codex fixture. They exercise text and image prompts, attachment download, reply threading, and failure handling without credentials.
