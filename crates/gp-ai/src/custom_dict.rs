use crate::{AiError, http};
use gp_core::tokens::{TokenKind, tokenize};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EntryType {
    Word,
    Expression,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WordPayload<'a> {
    pub text: &'a str,
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    pub context_sentence: &'a str,
}

pub fn classify_text(text: &str, lang: Option<&str>) -> EntryType {
    let word_count = tokenize(text.trim(), lang)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Word)
        .count();
    if word_count > 1 {
        EntryType::Expression
    } else {
        EntryType::Word
    }
}

#[derive(Clone, Debug)]
pub struct CustomDictClient {
    url: String,
    api_key: String,
}

impl CustomDictClient {
    pub fn new(url: &str, api_key: &str) -> Self {
        CustomDictClient {
            url: url.trim().to_owned(),
            api_key: api_key.trim().to_owned(),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn is_configured(&self) -> bool {
        !self.url.is_empty() && !self.api_key.is_empty()
    }

    fn validate(&self) -> Result<(), AiError> {
        if self.url.is_empty() {
            return Err(AiError::Config(
                "Custom dictionary URL is not configured".into(),
            ));
        }
        if self.api_key.is_empty() {
            return Err(AiError::MissingKey {
                provider: "Custom dictionary".into(),
            });
        }
        Ok(())
    }

    fn auth_headers(&self) -> [(&str, &str); 1] {
        [("X-API-Key", self.api_key.as_str())]
    }

    /// Sends a word or expression and its context sentence to the custom dictionary endpoint.
    pub fn send_word(
        &self,
        text: &str,
        entry_type: EntryType,
        context_sentence: &str,
    ) -> Result<(), AiError> {
        self.send_word_with_audio(text, entry_type, context_sentence, None)
    }

    /// Sends a word or expression with an optional voice-line audio clip (`audio/mpeg`).
    pub fn send_word_with_audio(
        &self,
        text: &str,
        entry_type: EntryType,
        context_sentence: &str,
        audio_path: Option<&Path>,
    ) -> Result<(), AiError> {
        self.validate()?;
        let payload = WordPayload {
            text,
            entry_type,
            context_sentence,
        };
        let headers = self.auth_headers();
        if let Some(path) = audio_path
            && let Ok(bytes) = std::fs::read(path)
            && !bytes.is_empty()
        {
            let payload_json =
                serde_json::to_string(&payload).map_err(|e| AiError::BadResponse(e.to_string()))?;
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("voice_line.mp3");
            return http::post_multipart_empty(
                &self.url,
                &headers,
                &[("payload", &payload_json)],
                ("audio", file_name, "audio/mpeg", &bytes),
            );
        }
        let body: Value =
            serde_json::to_value(&payload).map_err(|e| AiError::BadResponse(e.to_string()))?;
        http::post_json_empty(&self.url, &headers, &body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::TestServer;

    #[test]
    fn send_word_sends_x_api_key_and_expected_json_for_word() {
        let srv = TestServer::start(vec![(200, "".into())]);
        let url = format!("{}/api/words", srv.url);
        let client = CustomDictClient::new(&url, "test-token");
        assert!(client.is_configured());
        client
            .send_word("apple", EntryType::Word, "An apple a day")
            .unwrap();

        let got = srv.received.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, "/api/words");
        assert!(
            got[0].headers.to_lowercase().contains("x-api-key: test-token\r\n"),
            "headers were: {}",
            got[0].headers
        );
        assert!(
            !got[0].headers.to_lowercase().contains("authorization:"),
            "unexpected authorization header: {}",
            got[0].headers
        );

        let body: Value = serde_json::from_str(&got[0].body).unwrap();
        assert_eq!(body["text"], "apple");
        assert_eq!(body["type"], "word");
        assert_eq!(body["contextSentence"], "An apple a day");
        assert_eq!(body.as_object().unwrap().len(), 3);
    }

    #[test]
    fn send_word_sends_expression_and_accepts_204() {
        let srv = TestServer::start(vec![(204, "".into())]);
        let client = CustomDictClient::new(&srv.url, "my-key");
        assert!(
            client
                .send_word("take care of", EntryType::Expression, "Please take care of it.")
                .is_ok()
        );

        let got = srv.received.lock().unwrap();
        let body: Value = serde_json::from_str(&got[0].body).unwrap();
        assert_eq!(body["text"], "take care of");
        assert_eq!(body["type"], "expression");
        assert_eq!(body["contextSentence"], "Please take care of it.");
    }

    #[test]
    fn missing_api_key_is_rejected() {
        let client = CustomDictClient::new("http://127.0.0.1:9999/words", "   ");
        assert!(!client.is_configured());
        assert_eq!(
            client.send_word("cat", EntryType::Word, "A cat."),
            Err(AiError::MissingKey {
                provider: "Custom dictionary".into(),
            })
        );
    }

    #[test]
    fn classify_text_distinguishes_word_and_expression() {
        assert_eq!(classify_text("apple", Some("en")), EntryType::Word);
        assert_eq!(classify_text("don't", Some("en")), EntryType::Word);
        assert_eq!(classify_text("take care of", Some("en")), EntryType::Expression);
        assert_eq!(classify_text("look up", None), EntryType::Expression);
    }

    #[test]
    fn send_word_with_audio_sends_multipart_payload_and_mpeg_clip() {
        let srv = TestServer::start(vec![(201, r#"{"item":{"id":"1"}}"#.into())]);
        let url = format!("{}/api/vocabulary", srv.url);
        let client = CustomDictClient::new(&url, "glosso-key");
        let dir = std::env::temp_dir();
        let clip_path = dir.join(format!("glossplay_slice_{}.mp3", std::process::id()));
        std::fs::write(&clip_path, b"ID3-fake-mp3-bytes").unwrap();

        let res = client.send_word_with_audio(
            "break a leg",
            EntryType::Expression,
            "Break a leg tonight!",
            Some(&clip_path),
        );
        let _ = std::fs::remove_file(&clip_path);
        assert!(res.is_ok(), "unexpected error: {res:?}");

        let got = srv.received.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, "/api/vocabulary");
        let headers_lower = got[0].headers.to_lowercase();
        assert!(headers_lower.contains("x-api-key: glosso-key\r\n"));
        assert!(headers_lower.contains("content-type: multipart/form-data; boundary="));
        assert!(got[0].body.contains("name=\"payload\""));
        assert!(got[0].body.contains("\"text\":\"break a leg\""));
        assert!(got[0].body.contains("\"type\":\"expression\""));
        assert!(got[0].body.contains("\"contextSentence\":\"Break a leg tonight!\""));
        assert!(got[0].body.contains("name=\"audio\""));
        assert!(got[0].body.contains("Content-Type: audio/mpeg"));
        assert!(got[0].body.contains("ID3-fake-mp3-bytes"));
    }
}
