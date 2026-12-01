use crate::{AiError, http};
use gp_core::tokens::{TokenKind, tokenize};
use serde::Serialize;
use serde_json::Value;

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
        self.validate()?;
        let payload = WordPayload {
            text,
            entry_type,
            context_sentence,
        };
        let body: Value =
            serde_json::to_value(&payload).map_err(|e| AiError::BadResponse(e.to_string()))?;
        let headers = self.auth_headers();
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
}
