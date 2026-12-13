//! The provider credential never leaves in a request or comes back in a reply.
use super::{Context, Request, Turn};

/// A short local-provider token can also occur inside an ordinary word.
fn includes_credential(text: &str, key: &str) -> bool {
    const MIN_DISTINCT_TOKEN_BYTES: usize = 8;
    if key.len() >= MIN_DISTINCT_TOKEN_BYTES {
        return text.contains(key);
    }
    text.match_indices(key).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + key.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

pub struct Credential(Box<str>);

impl Credential {
    pub fn new(key: &str) -> Self {
        Self(key.into())
    }

    /// The `Authorization` value; the one place the key leaves this type.
    pub fn bearer(&self) -> String {
        format!("Bearer {}", self.0)
    }

    pub fn validate(&self, text: &str) -> Result<(), &'static str> {
        if includes_credential(text, &self.0) {
            return Err("Input contains the provider credential");
        }
        Ok(())
    }

    pub fn chart(&self, context: &Context) -> Result<(), &'static str> {
        for text in [&context.feed, &context.symbol, &context.bars]
            .into_iter()
            .chain(&context.indicators)
            .chain(&context.drawings)
            .chain(&context.availability)
        {
            self.validate(text)?;
        }
        Ok(())
    }

    pub fn request(&self, request: &Request) -> Result<(), &'static str> {
        self.chart(&request.context)?;
        for turn in &request.transcript {
            let (Turn::Trader(text) | Turn::Assistant(text)) = turn;
            self.validate(text)?;
        }
        if let Some((source, diagnostics)) = &request.repair {
            self.validate(source)?;
            for diagnostic in diagnostics {
                self.validate(&diagnostic.code)?;
                self.validate(&diagnostic.message)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "credential_tests.rs"]
mod credential_tests;
