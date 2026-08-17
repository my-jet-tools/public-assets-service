use std::sync::Arc;

use my_http_server::macros::*;
use my_http_server::{HttpContext, HttpFailResult, HttpOkResult, HttpOutput, HttpRequestHeaders};
use my_logger::LogEventCtx;
use serde::Serialize;

use crate::app::AppContext;

#[http_route(
    method: "POST",
    route: "/api/pull/force",
    summary: "Pulls the repository right now",
    description: "Pulls the repository without waiting for the next tick of the timer. Meant to be called by a GitHub webhook of the served repository, and by a human with curl. When 'WebhookSecret' is configured the call has to carry either the GitHub 'X-Hub-Signature-256' signature or an 'X-Api-Key' header equal to the secret.",
    controller: "Pull",
    result:[
        {status_code: 200, description: "State of the repository after the pull"},
        {status_code: 401, description: "The call is not authorized"},
        {status_code: 500, description: "Pull failed"},
    ]
)]
pub struct ForcePullAction {
    app: Arc<AppContext>,
}

impl ForcePullAction {
    pub fn new(app: Arc<AppContext>) -> Self {
        Self { app }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForcePullResponse {
    /// `false` means the remote was already at the commit which is being served, so nothing was
    /// re-read.
    updated: bool,
    commit: String,
    files_amount: usize,
    total_size: usize,
}

async fn handle_request(
    action: &ForcePullAction,
    ctx: &mut HttpContext,
) -> Result<HttpOkResult, HttpFailResult> {
    verify_the_call(&action.app, ctx).await?;

    let sync_result = match crate::operations::sync_repo(&action.app).await {
        Ok(sync_result) => sync_result,
        Err(err) => {
            my_logger::LOGGER.write_error(
                "ForcePull",
                err.as_str(),
                LogEventCtx::new()
                    .add("repoUrl", action.app.settings.repo_url.as_str())
                    .add("branch", action.app.settings.branch.as_str()),
            );

            return HttpOutput::as_fatal_error(err).into_err(false, true);
        }
    };

    let snapshot = action.app.get_snapshot();

    let response = ForcePullResponse {
        updated: sync_result.is_updated(),
        commit: sync_result.get_commit().to_string(),
        files_amount: snapshot
            .as_ref()
            .map(|snapshot| snapshot.files_amount())
            .unwrap_or_default(),
        total_size: snapshot
            .as_ref()
            .map(|snapshot| snapshot.total_size)
            .unwrap_or_default(),
    };

    HttpOutput::as_json(response).into_ok_result(true)
}

/// Two ways in, because there are two callers.
///
/// GitHub can only be configured to sign the body - it does not send arbitrary headers - so the
/// webhook is authenticated by `X-Hub-Signature-256`. A human forcing a pull with curl has no body
/// to sign, so the same secret is accepted as a plain `X-Api-Key`.
///
/// With no secret configured the endpoint is open, which is only safe while the service is not
/// reachable from the outside.
async fn verify_the_call(
    app: &Arc<AppContext>,
    ctx: &mut HttpContext,
) -> Result<(), HttpFailResult> {
    let Some(secret) = app.settings.webhook_secret.as_ref() else {
        return Ok(());
    };

    if let Some(api_key) = ctx
        .request
        .get_headers()
        .try_get_case_insensitive("x-api-key")
    {
        if let Ok(api_key) = api_key.as_str() {
            if constant_time_eq(api_key.as_bytes(), secret.as_bytes()) {
                return Ok(());
            }
        }
    }

    // Copied out before the body is touched: reading the body needs the request mutably, and the
    // header value borrows it.
    let signature = ctx
        .request
        .get_headers()
        .try_get_case_insensitive("x-hub-signature-256")
        .and_then(|value| value.as_str().ok())
        .map(|value| value.to_string());

    let Some(signature) = signature else {
        return Err(unauthorized());
    };

    let body = ctx.request.get_body().await?.as_slice().to_vec();

    if !signature_is_valid(secret.as_str(), body.as_slice(), signature.as_str()) {
        return Err(unauthorized());
    }

    Ok(())
}

fn unauthorized() -> HttpFailResult {
    HttpOutput::as_unauthorized("Invalid webhook secret".into()).into_http_fail_result(true, false)
}

/// `X-Hub-Signature-256` is `sha256=` followed by the hex hmac-sha256 of the raw body, keyed by
/// the webhook secret.
fn signature_is_valid(secret: &str, body: &[u8], signature: &str) -> bool {
    use hmac::Mac;

    let Some(signature) = signature.strip_prefix("sha256=") else {
        return false;
    };

    let Some(signature) = decode_hex(signature) else {
        return false;
    };

    let Ok(mut mac) = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };

    mac.update(body);

    // `verify_slice` compares in constant time - a byte-by-byte comparison of a signature is a
    // timing oracle for forging one.
    mac.verify_slice(signature.as_slice()).is_ok()
}

fn decode_hex(src: &str) -> Option<Vec<u8>> {
    if src.len() % 2 != 0 {
        return None;
    }

    let src = src.as_bytes();

    let mut result = Vec::with_capacity(src.len() / 2);

    let mut position = 0;

    while position < src.len() {
        let high = hex_digit(src[position])?;
        let low = hex_digit(src[position + 1])?;
        result.push(high * 16 + low);
        position += 2;
    }

    Some(result)
}

fn hex_digit(src: u8) -> Option<u8> {
    match src {
        b'0'..=b'9' => Some(src - b'0'),
        b'a'..=b'f' => Some(src - b'a' + 10),
        b'A'..=b'F' => Some(src - b'A' + 10),
        _ => None,
    }
}

/// The api key is a secret as well, and comparing it with `==` leaks how much of it a caller
/// guessed right.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }

    let mut difference = 0u8;

    for index in 0..left.len() {
        difference |= left[index] ^ right[index];
    }

    difference == 0
}

#[cfg(test)]
mod tests {
    use super::{constant_time_eq, decode_hex, signature_is_valid};

    /// The vector GitHub itself publishes in "Validating webhook deliveries".
    const SECRET: &'static str = "It's a Secret to Everybody";
    const BODY: &'static str = "Hello, World!";
    const SIGNATURE: &'static str =
        "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";

    #[test]
    fn github_reference_signature_is_accepted() {
        assert!(signature_is_valid(SECRET, BODY.as_bytes(), SIGNATURE));
    }

    #[test]
    fn signature_of_another_body_is_rejected() {
        assert!(!signature_is_valid(
            SECRET,
            "Hello, World?".as_bytes(),
            SIGNATURE
        ));
    }

    #[test]
    fn signature_made_with_another_secret_is_rejected() {
        assert!(!signature_is_valid(
            "another secret",
            BODY.as_bytes(),
            SIGNATURE
        ));
    }

    #[test]
    fn signature_without_the_algorithm_prefix_is_rejected() {
        assert!(!signature_is_valid(
            SECRET,
            BODY.as_bytes(),
            "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"
        ));
    }

    #[test]
    fn signature_which_is_not_hex_is_rejected() {
        assert!(!signature_is_valid(SECRET, BODY.as_bytes(), "sha256=zzzz"));
    }

    #[test]
    fn hex_is_decoded() {
        assert_eq!(decode_hex("00ff10").unwrap(), vec![0u8, 255u8, 16u8]);
    }

    #[test]
    fn odd_length_hex_is_rejected() {
        assert!(decode_hex("abc").is_none());
    }

    #[test]
    fn equal_slices_compare_equal() {
        assert!(constant_time_eq(b"secret", b"secret"));
    }

    #[test]
    fn different_slices_do_not_compare_equal() {
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret-and-more"));
    }
}
