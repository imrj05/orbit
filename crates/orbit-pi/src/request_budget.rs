//! Whether a session's images already outgrow what its provider accepts in one
//! request. Images stay in the history as base64 and ride every later request,
//! so past the cap each send fails and retrying cannot help (see
//! `docs/provider-request-limits.md`).
//!
//! A cap is only ever read from pi's catalog or from that document's measured
//! table. A model with neither has no known cap, and nothing is claimed.

use serde_json::Value;

use crate::transcript::ChatMessage;

/// The largest body `ollama.com` was measured to accept. pi's catalog does not
/// declare one for it. Source: the table in `docs/provider-request-limits.md`.
const OLLAMA_COM_MAX_BYTES: usize = 7_500_000;

/// The request-body cap of one `get_available_models` entry, when known.
pub(crate) fn request_cap(model: &Value) -> Option<usize> {
    let declared = model
        .get("inputLimits")
        .and_then(|limits| limits.get("maxRequestBytes"))
        .and_then(Value::as_u64)
        .filter(|bytes| *bytes > 0)
        .and_then(|bytes| usize::try_from(bytes).ok());
    declared.or_else(|| {
        let url = model.get("baseUrl").and_then(Value::as_str)?;
        let host = url.split_once("://")?.1.split(['/', ':']).next()?;
        (host == "ollama.com").then_some(OLLAMA_COM_MAX_BYTES)
    })
}

/// Base64 bytes of every image the next request carries from the history:
/// attached ones and those tools returned, since the last compaction.
pub(crate) fn history_image_bytes(messages: &[ChatMessage]) -> usize {
    let start = messages
        .iter()
        .rposition(|message| message.summary.as_ref().is_some_and(|row| !row.branch))
        .map_or(0, |ix| ix + 1);
    messages[start..]
        .iter()
        .map(|message| {
            let attached: usize = message
                .images
                .iter()
                .map(|image| crate::attachments::base64_len(image.bytes.len()))
                .sum();
            let returned: usize = message
                .steps
                .iter()
                .flat_map(|step| &step.tools)
                .filter_map(|tool| tool.output.as_ref()?.get("content")?.as_array())
                .flatten()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("image"))
                .filter_map(|block| block.get("data")?.as_str())
                .map(str::len)
                .sum();
            attached + returned
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_cap_comes_from_pi_first_then_the_measured_host() {
        let declared = json!({
            "baseUrl": "https://ollama.com/v1",
            "inputLimits": { "maxRequestBytes": 33_554_432u64 },
        });
        assert_eq!(request_cap(&declared), Some(33_554_432));
        let measured = json!({ "baseUrl": "https://ollama.com/v1" });
        assert_eq!(request_cap(&measured), Some(OLLAMA_COM_MAX_BYTES));
        // No declared or measured cap: nothing is guessed.
        for model in [
            json!({ "baseUrl": "http://127.0.0.1:11434/v1" }),
            json!({ "baseUrl": "https://notollama.com/v1" }),
            json!({ "inputLimits": { "maxRequestBytes": 0 } }),
            json!({}),
        ] {
            assert_eq!(request_cap(&model), None, "{model}");
        }
    }

    #[test]
    fn only_images_since_the_last_compaction_count() {
        let image = |data: &str| {
            json!({ "role": "user", "content": [
                { "type": "text", "text": "look" },
                { "type": "image", "mimeType": "image/png", "data": data },
            ]})
        };
        let parse = |values: Vec<Value>| -> Vec<ChatMessage> {
            values.iter().filter_map(ChatMessage::from_value).collect()
        };
        assert_eq!(history_image_bytes(&parse(vec![])), 0);
        let text = json!({ "role": "user", "content": [{ "type": "text", "text": "hi" }] });
        assert_eq!(history_image_bytes(&parse(vec![text])), 0);
        assert_eq!(
            history_image_bytes(&parse(vec![image("AAAAAAAA"), image("AAAA")])),
            12
        );
        let compacted = json!({
            "role": "compactionSummary", "summary": "earlier", "tokensBefore": 9,
        });
        assert_eq!(
            history_image_bytes(&parse(vec![image("AAAAAAAA"), compacted, image("AAAA")])),
            4
        );
    }

    #[test]
    fn images_a_tool_returned_count_as_stored() {
        let mut message = ChatMessage::from_value(&json!({
            "role": "assistant",
            "content": [{ "type": "toolCall", "id": "r", "name": "read", "arguments": { "path": "a.png" } }],
        }))
        .unwrap();
        message.steps[0].tools[0].output = Some(json!({ "content": [
            { "type": "text", "text": "Read image" },
            { "type": "image", "mimeType": "image/png", "data": "AAAAAAAA" },
        ]}));
        assert_eq!(history_image_bytes(&[message]), 8);
    }
}
