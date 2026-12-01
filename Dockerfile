FROM rust:1.94-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY resources ./resources
RUN cargo build --locked --release

FROM node:24-bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && apt-get clean \
    && npm install --global @openai/codex@0.172.0 \
    && install -d -o node -g node /home/node/.codex
COPY --from=build /app/target/release/gemini-reduplicator /usr/local/bin/gemini-reduplicator
ENV CODEX_HOME=/home/node/.codex
USER node
WORKDIR /home/node
STOPSIGNAL SIGINT
ENTRYPOINT ["gemini-reduplicator"]
