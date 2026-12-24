//! Model requests are independent of chat import and export. The exact server
//! revision shown for review is required again when unlocking the credential.
use super::{Server, connection};
use crate::openrouter::{Reply, ReplyLimit, StreamIdleTimeout, cost, stream};
use anyhow::{Result, bail, ensure};
use url::Url;

pub(crate) struct Target {
    pub server: Server,
    pub url: Url,
}

pub fn valid_model(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:~+/@".contains(&b))
}

impl Target {
    fn endpoint(server: &Server) -> &'static str {
        if server.is_openai() {
            "chat/completions"
        } else {
            "api/chat/completions"
        }
    }

    pub fn new(server: Server, model: &str) -> Result<Self> {
        ensure!(
            valid_model(model),
            "Enter a valid {} model ID",
            server.provider()
        );
        Self::resolve(server)
    }

    pub(in crate::openrouter) fn resolve(server: Server) -> Result<Self> {
        let url = connection::base(&server.address)?.join(Self::endpoint(&server))?;
        Ok(Self { server, url })
    }

    pub fn submit(
        &self,
        body: &[u8],
        model: &str,
        limit: ReplyLimit,
        idle_timeout: StreamIdleTimeout,
        cancelled: impl Fn() -> bool,
        mut preview: impl FnMut(&str),
    ) -> Result<Reply> {
        let provider = self.server.provider();
        ensure!(!cancelled(), "{provider} request cancelled");
        let (base, mut headers) = connection::model_credentials(&self.server, true)?;
        ensure!(
            base.join(Self::endpoint(&self.server))? == self.url,
            "Review the {provider} destination again"
        );
        headers.extend("Content-Type: application/json\r\n".encode_utf16());
        let mut response = if self.server.is_openai() {
            stream::Response::default()
        } else {
            stream::Response::webui()
        };
        let invalid =
            |_| anyhow::anyhow!("{provider} returned an invalid or incomplete text reply");
        let (status, _) = crate::https::request_into(
            &self.url,
            crate::https::Request::EventStream {
                headers: &headers,
                body,
                idle_timeout,
            },
            limit.stream_bytes(),
            ReplyLimit::STREAM_TIMEOUT,
            &cancelled,
            |bytes| response.push(bytes, &mut preview).map_err(invalid),
        )?;
        model_status(status, provider)?;
        ensure!(!cancelled(), "{provider} request cancelled");
        response
            .finish_for(cost::provider(Some(self)), Some((provider, model)))
            .map_err(|error| {
                if error.is::<crate::openrouter::EmptyAnswer>() {
                    error
                } else {
                    invalid(error)
                }
            })
    }
}

pub(super) fn model_status(status: u32, provider: &str) -> Result<()> {
    match status {
        200 => Ok(()),
        401 | 403 => bail!("Access denied. Check the {provider} API key and model permissions."),
        300..=399 => bail!("{provider} redirected the request. Configure the final server URL."),
        404 => bail!("{provider} returned HTTP 404. Check the API URL and model ID."),
        429 => bail!("{provider} returned HTTP 429. Check the rate limit or account quota."),
        _ => bail!("{provider} returned HTTP {status}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openrouter::{Preferences, Review, Task};
    fn server() -> Server {
        serde_json::from_value(serde_json::json!({
            "address":"https://example.org/workspace/", "name":"Lab", "revision":1
        }))
        .unwrap()
    }
    #[test]
    fn model_ids_allow_local_names_and_reject_empty_or_misleading_values() {
        for model in ["llama3.2:latest", "my-team/dev", "openai.gpt-oss:20b"] {
            assert!(valid_model(model));
        }
        for model in [
            "",
            "not an id",
            "model\n",
            "model\u{202e}",
            &"x".repeat(201),
        ] {
            assert!(!valid_model(model));
        }
    }
    #[test]
    fn only_official_openai_requests_a_final_usage_frame() {
        use crate::openrouter::ledger::Provider;

        for (address, expected) in [
            ("https://api.openai.com/v1/", Provider::OpenAI),
            ("https://openrouter.ai/api/v1/", Provider::OpenRouter),
            ("https://api.openai.com/v2/", Provider::Compatible),
            ("https://example.org/v1/", Provider::Compatible),
        ] {
            let server = serde_json::from_value(serde_json::json!({
                "address": address, "name": "OpenAI", "revision": 1, "is_openai": true
            }))
            .unwrap();
            let review = Review::prepare_via(
                Task::Draft,
                Preferences {
                    model: "gpt-4.1".into(),
                    require_zdr: false,
                },
                "show current load".into(),
                Some(server),
            )
            .unwrap()
            .with_reply_limit(ReplyLimit::CHOICES[2]);
            assert_eq!(review.provider(), expected);
            let body: serde_json::Value = serde_json::from_slice(&review.body().unwrap()).unwrap();
            assert_eq!(body["max_completion_tokens"], 16384);
            assert!(body.get("max_tokens").is_none());
            assert!(body.get("provider").is_none());
            assert_eq!(body["store"], false);
            if expected == Provider::OpenAI {
                assert_eq!(body["stream_options"]["include_usage"], true);
            } else {
                assert!(body.get("stream_options").is_none());
            }
        }
    }

    #[test]
    fn web_request_preserves_the_review_without_router_policy_tools_or_chat_writes() {
        let prefs = Preferences {
            model: "local:latest".into(),
            require_zdr: true,
        };
        assert!(Review::prepare(Task::Draft, prefs.clone(), "test".into()).is_err());
        let review = Review::prepare_via(
            Task::Draft,
            prefs,
            "show current load".into(),
            Some(server()),
        )
        .unwrap()
        .conversation([("why?", None, "old result")], "what next?", None)
        .unwrap();
        assert_eq!(
            review.request_destination(),
            "https://example.org/workspace/api/chat/completions"
        );
        assert!(!review.require_zdr());
        let body: serde_json::Value = serde_json::from_slice(&review.body().unwrap()).unwrap();
        assert_eq!(body.as_object().unwrap().len(), 4);
        assert_eq!(body["model"], "local:latest");
        assert_eq!(body["stream"], true);
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["messages"][0]["content"], review.instructions());
        assert_eq!(body["messages"][1]["content"], "show current load");
        assert_eq!(body["messages"][3]["role"], "assistant");
        assert_eq!(body["messages"][4]["content"], "what next?");
        assert!(!body.to_string().contains("example.org"));
        let ticket = review.ticket();
        let review = review.with_reply_limit(ReplyLimit::CHOICES[1]);
        assert!(!std::sync::Arc::ptr_eq(&ticket, &review.ticket()));
        let expanded: serde_json::Value = serde_json::from_slice(&review.body().unwrap()).unwrap();
        assert_eq!(expanded["max_tokens"], 8192);
        assert_eq!(expanded["messages"], body["messages"]);
        assert!(review.submit(|| true).is_err());
    }
}
