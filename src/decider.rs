//! Quick yes/no judgments ("is the task done?") in a single forward pass,
//! read from the first token's probabilities. Falls back to a plain answer
//! when the server has no logprobs.

use anyhow::Result;
use serde::Serialize;

use crate::provider::{Provider, Request};

#[derive(Debug, Clone, Serialize)]
pub struct Judgment {
    pub yes: f32,
    pub source: &'static str,
    pub ms: u64,
}

pub struct Decider {
    pub provider: Provider,
}

const SYSTEM: &str = "You judge a computer screen. Answer with exactly one word: yes or no.";

impl Decider {
    pub async fn yes_no(&self, question: &str, jpeg: Option<&[u8]>) -> Result<Judgment> {
        let t0 = std::time::Instant::now();
        let req = Request { system: SYSTEM, text: question, jpeg };
        if let Ok(p) = self.provider.first_token_probs(&req, &["yes", "no"]).await {
            return Ok(Judgment { yes: p[0], source: "logprobs", ms: t0.elapsed().as_millis() as u64 });
        }
        let text = self.provider.complete(&req).await?.to_ascii_lowercase();
        let yes = if text.trim_start().starts_with("yes") {
            0.9
        } else if text.trim_start().starts_with("no") {
            0.1
        } else {
            0.5
        };
        Ok(Judgment { yes, source: "text", ms: t0.elapsed().as_millis() as u64 })
    }
}
