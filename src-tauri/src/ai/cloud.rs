use serde::Deserialize;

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
    // null when the model declined to answer
    content: Option<String>,
}

// Anthropic Messages API response
#[derive(Deserialize)]
struct AnthropicResponse {
    content: Vec<AnthropicBlock>,
    stop_reason: Option<String>,
}

/// An answer cut off at the length limit is not an answer: for an edited selection it
/// would replace the whole text with its beginning.
pub(crate) const TRUNCATED: &str = "Ответ ИИ не поместился целиком. Выделите фрагмент короче.";

const UNFINISHED: &str = "ИИ прервал ответ, не закончив его. Попробуйте другой текст.";
const EMPTY: &str = "ИИ вернул пустой ответ. Попробуйте ещё раз.";
const TIMED_OUT: &str = "ИИ не ответил вовремя. Попробуйте ещё раз.";

/// The text of a finished answer. An empty one is an error too: accepted as an edit it
/// would erase the selection, and the next provider would never be tried.
pub(crate) fn not_empty(text: &str) -> Result<String, String> {
    match text.trim() {
        "" => Err(EMPTY.into()),
        text => Ok(text.to_string()),
    }
}

pub(crate) fn request_error(e: reqwest::Error) -> String {
    if e.is_timeout() { TIMED_OUT.into() } else { e.to_string() }
}

// Only a normal ending is accepted. A filter, a refusal or an ending added to the API
// later leaves a part of the text.
fn openai_answer(r: ChatResponse) -> Result<String, String> {
    let choice = r.choices.into_iter().next().ok_or(EMPTY)?;
    match choice.finish_reason.as_deref() {
        Some("stop") => not_empty(&choice.message.content.unwrap_or_default()),
        Some("length") => Err(TRUNCATED.into()),
        _ => Err(UNFINISHED.into()),
    }
}

fn anthropic_answer(r: AnthropicResponse) -> Result<String, String> {
    match r.stop_reason.as_deref() {
        Some("end_turn" | "stop_sequence") => {
            not_empty(&r.content.into_iter().map(|b| b.text).collect::<String>())
        }
        Some("max_tokens" | "model_context_window_exceeded") => Err(TRUNCATED.into()),
        _ => Err(UNFINISHED.into()),
    }
}

#[derive(Deserialize)]
struct AnthropicBlock {
    // Absent in blocks that are not text.
    #[serde(default)]
    text: String,
}

/// The answer comes in one piece, so the limit covers the whole of the generation.
fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())
}

pub async fn ask_openai(api_key: &str, model: &str, system: &str, user: &str) -> Result<String, String> {
    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user",   "content": user}
        ]
    });

    let resp = client()?
        .post("https://api.openai.com/v1/chat/completions")
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .await
        .map_err(request_error)?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("OpenAI error {status}: {text}"));
    }

    openai_answer(resp.json().await.map_err(request_error)?)
}

pub async fn ask_anthropic(api_key: &str, model: &str, system: &str, user: &str) -> Result<String, String> {
    let body = serde_json::json!({
        "model": model,
        // Required by this API. Room for several pages of text.
        "max_tokens": 4096,
        "system": system,
        "messages": [
            {"role": "user", "content": user}
        ]
    });

    let resp = client()?
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await
        .map_err(request_error)?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("Anthropic error {status}: {text}"));
    }

    anthropic_answer(resp.json().await.map_err(request_error)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_off_answer_is_an_error() {
        let openai = |reason: &str| openai_answer(serde_json::from_value(serde_json::json!({
            "choices": [{"message": {"content": " начало "}, "finish_reason": reason}]
        })).unwrap());
        assert_eq!(openai("stop").unwrap(), "начало");
        assert_eq!(openai("length").unwrap_err(), TRUNCATED);

        let anthropic = |reason: &str| anthropic_answer(serde_json::from_value(serde_json::json!({
            "content": [{"type": "text", "text": " начало "}], "stop_reason": reason
        })).unwrap());
        assert_eq!(anthropic("end_turn").unwrap(), "начало");
        assert_eq!(anthropic("max_tokens").unwrap_err(), TRUNCATED);
        assert_eq!(anthropic("model_context_window_exceeded").unwrap_err(), TRUNCATED);

        assert_eq!(openai("content_filter").unwrap_err(), UNFINISHED);
        assert_eq!(anthropic("refusal").unwrap_err(), UNFINISHED);
        assert_eq!(anthropic("something_new").unwrap_err(), UNFINISHED);
    }

    #[test]
    fn an_empty_answer_is_an_error() {
        for content in [serde_json::json!(null), serde_json::json!(" \n")] {
            let r = serde_json::from_value(serde_json::json!({
                "choices": [{"message": {"content": content}, "finish_reason": "stop"}]
            })).unwrap();
            assert_eq!(openai_answer(r).unwrap_err(), EMPTY);
        }
        let r = serde_json::from_value(serde_json::json!({"content": [], "stop_reason": "end_turn"})).unwrap();
        assert_eq!(anthropic_answer(r).unwrap_err(), EMPTY);
    }

    #[test]
    fn an_answer_in_several_blocks_is_read_whole() {
        let r = serde_json::from_value(serde_json::json!({
            "content": [{"type": "thinking", "thinking": "…"}, {"type": "text", "text": "один "}, {"type": "text", "text": "два"}],
            "stop_reason": "end_turn"
        })).unwrap();
        assert_eq!(anthropic_answer(r).unwrap(), "один два");
    }
}
