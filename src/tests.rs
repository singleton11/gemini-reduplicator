use super::*;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{Mutex, Notify},
    time::timeout,
};

#[tokio::test]
async fn processes_telegram_messages_with_the_luna_cli() {
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let offset_advanced = Arc::new(Notify::new());
    let all_replied = Arc::new(Notify::new());
    let offset_signal = offset_advanced.clone();
    let reply_signal = all_replied.clone();
    let answered = Arc::new(Notify::new());
    let answer_signal = answered.clone();
    let edited = Arc::new(Notify::new());
    let edit_signal = edited.clone();
    let app = Router::new()
        .route(
            "/bottest/getUpdates",
            post(move |Json(body): Json<Value>| async move {
                assert_eq!(body["allowed_updates"], json!(["message", "callback_query"]));
                if body["offset"] == 109 {
                    offset_signal.notify_one();
                    return std::future::pending().await;
                }
                assert_eq!(body["offset"], 0);
                Json(json!({
                    "ok": true,
                    "result": [
                        {"update_id": 100, "message": {"message_id": 3, "chat": {"id": -1}, "from": {"id": 42}, "message_thread_id": 9, "text": "купил чай"}},
                        {"update_id": 101, "message": {"message_id": 4, "chat": {"id": -2}, "photo": [
                            {"file_id": "small", "width": 50, "height": 50},
                            {"file_id": "large", "width": 100, "height": 200}
                        ]}},
                        {"update_id": 102, "message": {"message_id": 5, "chat": {"id": -2}, "sticker": {
                            "file_id": "static"
                        }}},
                        {"update_id": 103, "message": {"message_id": 6, "chat": {"id": -2}, "sticker": {
                            "file_id": "animated", "is_animated": true, "thumbnail": {"file_id": "preview"}
                        }}},
                        {"update_id": 104, "message": {"message_id": 7, "chat": {"id": -2}, "video": {}}},
                        {"update_id": 105, "message": {"message_id": 8, "chat": {"id": -1}, "from": {"id": 42}, "message_thread_id": 9, "text": "купил кофе"}},
                        {"update_id": 106, "message": {"message_id": 9, "chat": {"id": -3}, "message_thread_id": 10, "text": "/frequency@fixture_bot средне"}},
                        {"update_id": 107, "callback_query": {"id": "set-rare", "data": "frequency:rare", "message": {"message_id": 10, "chat": {"id": -3}}}},
                        {"update_id": 108, "message": {"message_id": 11, "chat": {"id": -3}, "text": "этот батч пропускаем"}}
                    ]
                }))
            }),
        )
        .route(
            "/bottest/getMe",
            post(|| async { Json(json!({"ok": true, "result": {"username": "fixture_bot"}})) }),
        )
        .route(
            "/bottest/answerCallbackQuery",
            post(move |Json(body): Json<Value>| async move {
                assert_eq!(body["callback_query_id"], "set-rare");
                answer_signal.notify_one();
                Json(json!({"ok": true, "result": true}))
            }),
        )
        .route(
            "/bottest/editMessageText",
            post(move |Json(body): Json<Value>| async move {
                assert_eq!(body["chat_id"], -3);
                assert_eq!(body["message_id"], 10);
                assert!(body["text"].as_str().unwrap().contains("редко"));
                assert_eq!(body["reply_markup"]["inline_keyboard"][0][2]["text"], "✓ Редко");
                edit_signal.notify_one();
                Json(json!({"ok": true, "result": {}}))
            }),
        )
        .route(
            "/bottest/getFile",
            post(|Json(body): Json<Value>| async move {
                let path = match body["file_id"].as_str().unwrap() {
                    "large" => "photo.jpg",
                    "static" => "sticker.webp",
                    "preview" => "preview.png",
                    _ => panic!("unexpected requested file"),
                };
                Json(json!({"ok": true, "result": {"file_path": path}}))
            }),
        )
        .route(
            "/file/bottest/{filename}",
            get(|Path(filename): Path<String>| async move { Bytes::from(filename) }),
        )
        .route(
            "/bottest/sendMessage",
            post(
                move |State(sent): State<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
                    if body["chat_id"] == -3 {
                        assert_eq!(body["message_thread_id"], 10);
                        assert!(body["text"].as_str().unwrap().contains("средне"));
                        assert_eq!(body["reply_markup"]["inline_keyboard"][0][1]["text"], "✓ Средне");
                        return Json(json!({"ok": true, "result": {}}));
                    }
                    let mut sent = sent.lock().await;
                    sent.push(body);
                    if sent.len() == 5 {
                        reply_signal.notify_one();
                    }
                    Json(json!({"ok": true, "result": {}}))
                },
            ),
        )
        .with_state(sent.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });

    let fixture = tempfile::tempdir().unwrap();
    let executable = fixture.path().join("codex");
    std::fs::write(
        &executable,
        r#"#!/bin/sh
set -eu
model=
media=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --model) model="$2"; shift ;;
        --image) media="$2"; shift ;;
    esac
    shift
done
[ "$model" = gpt-6-luna ]
[ -z "${TELEGRAM_TOKEN:-}" ]
prompt=$(/bin/cat)
case "$prompt" in
    *'купил чай'*'купил кофе'*) answer='хуечай\nхуекофе' ;;
    *'купил чай'*) answer='хуечай' ;;
    *'купил кофе'*) answer='хуекофе' ;;
    *'содержимое всех фотографий'*)
        if [ -z "$media" ]; then
            answer='без вложения'
        else
            case "$(/bin/cat "$media")" in
                photo.jpg) answer='фото' ;;
                sticker.webp) answer='стикер' ;;
                preview.png) answer='превью' ;;
                *) exit 2 ;;
            esac
        fi ;;
    *) exit 2 ;;
esac
printf '{"type":"item.completed","item":{"type":"agent_message","text":"черновик"}}\n'
printf '{"type":"item.completed","item":{"type":"agent_message","text":"%s"}}\n' "$answer"
printf '{"type":"turn.completed"}\n'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();

    let telegram = Telegram::new(reqwest::Client::new(), &base, "test");
    let luna = Model::Codex(Luna::new(executable));
    let poller = tokio::spawn(async move { poll(&telegram, &luna).await });
    timeout(Duration::from_secs(5), async {
        offset_advanced.notified().await;
        all_replied.notified().await;
        answered.notified().await;
        edited.notified().await;
    })
    .await
    .unwrap();
    poller.abort();
    let mut sent = sent.lock().await;
    sent.sort_by_key(|reply| reply["reply_parameters"]["message_id"].as_i64());
    assert_eq!(sent.len(), 5);
    for ((message_id, chat_id), (reply, answer)) in [(4, -2), (5, -2), (6, -2), (7, -2), (8, -1)]
        .into_iter()
        .zip(sent.iter().zip([
            "фото",
            "стикер",
            "превью",
            "без вложения",
            "хуечай\nхуекофе",
        ]))
    {
        assert_eq!(reply["reply_parameters"]["message_id"], message_id);
        assert_eq!(reply["chat_id"], chat_id);
        assert_eq!(reply["text"], answer);
        if message_id == 8 {
            assert_eq!(reply["message_thread_id"], 9);
        }
    }
    server.abort();
}

#[tokio::test]
async fn telegram_errors_do_not_expose_the_bot_token() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(|| async { StatusCode::UNAUTHORIZED });
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let telegram = Telegram::new(reqwest::Client::new(), &base, "secret-token");
    let error = format!("{:#}", telegram.updates(0).await.unwrap_err());
    assert!(error.contains("401"));
    assert!(!error.contains("secret-token"));
    server.abort();
}

#[tokio::test]
async fn model_failure_suppresses_drafts() {
    let fixture = tempfile::tempdir().unwrap();
    let executable = fixture.path().join("codex");
    std::fs::write(&executable, r#"#!/bin/sh
/bin/cat >/dev/null
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"draft"}}' '{"type":"turn.failed","error":{"message":"denied"}}'
exit 1
"#).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let error = Luna::new(executable)
        .respond("test", Vec::new())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("failed"));
}

#[tokio::test]
async fn project_key_uses_gpt6_luna_responses_for_text_and_images() {
    let app = Router::new().route(
        "/v1/responses",
        post(
            |headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer fake-project-key");
                assert_eq!(body["model"], "gpt-6-luna");
                assert_eq!(body["store"], false);
                assert_eq!(body["input"][0]["content"][0]["text"], "test");
                assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
                assert_eq!(
                    body["input"][0]["content"][1]["image_url"],
                    "data:image/png;base64,AAECAw=="
                );
                Json(json!({
                    "status": "completed",
                    "output": [
                        {"type": "reasoning"},
                        {"type": "message", "content": [{"type": "output_text", "text": "LUNA_OK"}]}
                    ]
                }))
            },
        ),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/responses", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let api = Responses::new(reqwest::Client::new(), url, "fake-project-key".to_owned());
    let answer = api
        .respond(
            "test",
            vec![Image {
                bytes: vec![0, 1, 2, 3],
                extension: "png",
            }],
        )
        .await
        .unwrap();
    assert_eq!(answer, "LUNA_OK");
    server.abort();
}
