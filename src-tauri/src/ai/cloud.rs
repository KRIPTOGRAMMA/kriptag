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
    content: String,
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

fn openai_answer(r: ChatResponse) -> Result<String, String> {
    let choice = r.choices.into_iter().next().ok_or("empty response from OpenAI")?;
    if choice.finish_reason.as_deref() == Some("length") {
        return Err(TRUNCATED.into());
    }
    Ok(choice.message.content.trim().to_string())
}

fn anthropic_answer(r: AnthropicResponse) -> Result<String, String> {
    if r.stop_reason.as_deref() == Some("max_tokens") {
        return Err(TRUNCATED.into());
    }
    let block = r.content.into_iter().next().ok_or("empty response from Anthropic")?;
    Ok(block.text.trim().to_string())
}

#[derive(Deserialize)]
struct AnthropicBlock {
    text: String,
}

pub async fn ask_openai(api_key: &str, model: &str, system: &str, user: &str) -> Result<String, String> {
    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user",   "content": user}
        ]
    });

    let resp = reqwest::Client::new()
        .post("https://api.openai.com/v1/chat/completions")
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("OpenAI error {status}: {text}"));
    }

    openai_answer(resp.json().await.map_err(|e| e.to_string())?)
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

    let resp = reqwest::Client::new()
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("Anthropic error {status}: {text}"));
    }

    anthropic_answer(resp.json().await.map_err(|e| e.to_string())?)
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
    }
}
