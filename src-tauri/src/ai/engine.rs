use serde::Deserialize;
use super::cloud::{not_empty, request_error, TRUNCATED};

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

// End-of-turn special tokens from various chat templates (ChatML/Phi/Llama/
// Gemma/...). The llama.cpp server starts without --chat-template (we do no
// capability detection on the model itself — the sidecar does not know which
// model it was handed), so it uses a default template that need not match the one
// the model was trained on. As a result the model sometimes fails to stop at its
// own stop token in time and that token breaks through into the answer as
// ordinary text, followed by whatever the model went on to invent: the next turn of
// the conversation, usually. We fix it on the way out by ending the answer at the
// first such token.
const KNOWN_STOP_TOKENS: [&str; 5] = [
    "<|end|>", "<|endoftext|>", "<|im_end|>", "<|eot_id|>", "<end_of_turn>",
];
// Also a stop token, but in a note it is the HTML tag closing a strikethrough.
const AMBIGUOUS_STOP_TOKEN: &str = "</s>";

/// The local model runs on the user's processor and may take minutes, but a small one can
/// also start repeating itself and never stop.
const MAX_ANSWER_TOKENS: u32 = 4096;
const ANSWER_BUDGET: std::time::Duration = std::time::Duration::from_secs(20 * 60);

const TOO_LONG: &str = "Текст слишком длинный для локальной модели. Выделите фрагмент короче.";

fn strip_stop_tokens(s: &str) -> String {
    let end = KNOWN_STOP_TOKENS.iter().filter_map(|tok| s.find(tok)).min().unwrap_or(s.len());
    let mut out = s[..end].trim();
    while let Some(rest) = out.strip_suffix(AMBIGUOUS_STOP_TOKEN) {
        if out.matches(AMBIGUOUS_STOP_TOKEN).count() <= out.matches("<s>").count() {
            break;
        }
        out = rest.trim_end();
    }
    out.to_string()
}

fn refusal(status: reqwest::StatusCode, body: &str) -> String {
    // A really large request is turned away before it is read, with an empty body.
    if status == reqwest::StatusCode::PAYLOAD_TOO_LARGE || body.contains("exceed_context_size") {
        return TOO_LONG.into();
    }
    format!("llamafile error {status}: {body}")
}

pub async fn ask(port: u16, system: &str, user: &str) -> Result<String, String> {
    let body = serde_json::json!({
        "model": "local",
        "messages": [
            {"role": "system", "content": system},
            {"role": "user",   "content": user}
        ],
        "max_tokens": MAX_ANSWER_TOKENS
    });

    let resp = reqwest::Client::builder()
        // Our own server on this machine: a system proxy would look for it elsewhere.
        .no_proxy()
        .timeout(ANSWER_BUDGET)
        .build()
        .map_err(|e| e.to_string())?
        .post(format!("http://127.0.0.1:{}/v1/chat/completions", port))
        .json(&body)
        .send()
        .await
        .map_err(request_error)?;

    if !resp.status().is_success() {
        let status = resp.status();
        return Err(refusal(status, &resp.text().await.unwrap_or_default()));
    }

    let resp: ChatResponse = resp.json().await.map_err(request_error)?;
    let choice = resp.choices.into_iter().next().ok_or("empty response from model")?;
    if choice.finish_reason.as_deref() == Some("length") {
        return Err(TRUNCATED.into());
    }
    not_empty(&strip_stop_tokens(&choice.message.content.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_trailing_end_token() {
        assert_eq!(strip_stop_tokens("Готовый ответ<|end|>"), "Готовый ответ");
    }

    #[test]
    fn strips_various_known_stop_tokens() {
        assert_eq!(strip_stop_tokens("текст<|endoftext|>"), "текст");
        assert_eq!(strip_stop_tokens("текст<|im_end|>"), "текст");
        assert_eq!(strip_stop_tokens("текст<|eot_id|>"), "текст");
        assert_eq!(strip_stop_tokens("текст</s>"), "текст");
        assert_eq!(strip_stop_tokens("текст<end_of_turn>"), "текст");
    }

    #[test]
    fn what_follows_a_stop_token_is_not_the_answer() {
        assert_eq!(strip_stop_tokens("Готово<|im_end|>\n<|im_start|>user ещё"), "Готово");
        assert_eq!(strip_stop_tokens("<|im_end|>"), "");
    }

    #[test]
    fn a_strikethrough_in_a_note_stays_whole() {
        for text in ["<s>старая цена</s> 500", "цена <s>700</s>"] {
            assert_eq!(strip_stop_tokens(text), text);
        }
        assert_eq!(strip_stop_tokens("цена <s>700</s></s>"), "цена <s>700</s>");
    }

    // A one-shot server standing in for llamafile.
    async fn served(status: &str, body: &str) -> Result<String, String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let reply = format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0u8; 8192]).await;
            let _ = socket.write_all(reply.as_bytes()).await;
        });
        ask(port, "система", "текст").await
    }

    #[tokio::test]
    async fn the_server_says_why_it_refused() {
        let body = r#"{"error":{"code":400,"message":"too big","type":"exceed_context_size_error"}}"#;
        assert_eq!(served("400 Bad Request", body).await.unwrap_err(), TOO_LONG);
        assert_eq!(served("413 Payload Too Large", "").await.unwrap_err(), TOO_LONG);
        let other = served("500 Internal Server Error", r#"{"error":{"message":"out of memory"}}"#).await.unwrap_err();
        assert!(other.contains("out of memory"), "{other}");
    }

    #[tokio::test]
    async fn an_empty_answer_is_an_error() {
        let answer = |text: &str| format!(r#"{{"choices":[{{"message":{{"content":"{text}"}},"finish_reason":"stop"}}]}}"#);
        assert_eq!(served("200 OK", &answer("да<|end|>")).await.unwrap(), "да");
        assert!(served("200 OK", &answer("<|im_end|>")).await.is_err());
    }

    #[test]
    fn leaves_clean_text_untouched() {
        assert_eq!(strip_stop_tokens("обычный текст без токенов"), "обычный текст без токенов");
    }

    #[test]
    fn does_not_touch_similar_but_different_tags() {
        // it must not accidentally cut text where the user writes something
        // tag-like that is not one of the model's special tokens
        assert_eq!(strip_stop_tokens("<|not-a-real-token|>"), "<|not-a-real-token|>");
    }
}
