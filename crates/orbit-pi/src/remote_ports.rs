//! Detecting loopback dev-server ports in remote shell output. Detection is
//! only an offer: the printed URL is never opened. Orbit constructs its own
//! `http://127.0.0.1:<local>/` URL after the user confirms a forward.

use serde_json::Value;

/// Shell tools whose output may announce a dev server. Diffs, file reads and
/// other tools are ignored so code containing `localhost:3000` is not an offer.
pub fn is_shell_tool(name: &str) -> bool {
    matches!(name, "bash" | "shell" | "terminal" | "exec" | "powershell")
}

/// Extract the text of a `tool_execution_end` event's result payload.
pub fn tool_result_text(value: &Value) -> Option<String> {
    let result = value.get("result").unwrap_or(value);
    if let Some(text) = result.as_str() {
        return (!text.is_empty()).then(|| text.to_owned());
    }
    if let Some(Value::String(text)) = crate::transcript::tool_result_output(result) {
        return Some(text);
    }
    result
        .get("output")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Loopback ports printed in a shell result. Only `localhost`, `127.0.0.1`,
/// `0.0.0.0`, `[::1]` and `[::]` hosts are recognised; arbitrary URLs are not
/// forwarded or opened.
pub fn detect_ports(text: &str) -> Vec<u16> {
    const HOSTS: [&str; 5] = ["localhost:", "127.0.0.1:", "0.0.0.0:", "[::1]:", "[::]:"];
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut ports = Vec::new();
    for host in HOSTS {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(host) {
            let start = from + rel + host.len();
            let digits: String = bytes[start..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .map(|byte| *byte as char)
                .collect();
            if let Ok(port) = digits.parse::<u32>() {
                if (1..=65_535).contains(&port) {
                    let port = port as u16;
                    if !ports.contains(&port) {
                        ports.push(port);
                    }
                }
            }
            from = start.max(from + rel + host.len());
            if from >= lower.len() {
                break;
            }
        }
    }
    ports.truncate(8);
    ports
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_only_loopback_hosts_and_deduplicates() {
        let output = "  Local:   http://localhost:5173/\n  Network: http://192.168.1.5:5173/\n  API http://127.0.0.1:3000/health\n  again localhost:5173\n  ws://[::1]:8080";
        assert_eq!(detect_ports(output), vec![5173, 3000, 8080]);
        assert!(detect_ports("https://example.com:3000 arbitrary").is_empty());
        assert!(detect_ports("localhost:0 localhost:70000").is_empty());
    }

    #[test]
    fn reads_text_and_output_shapes_without_images() {
        let event = json!({
            "toolName": "bash",
            "result": {"content": [
                {"type": "text", "text": "ready at localhost:4000"},
                {"type": "image", "data": "ignored"}
            ]}
        });
        assert!(tool_result_text(&event).unwrap().contains("localhost:4000"));
        assert_eq!(
            tool_result_text(&json!({"result": {"output": "127.0.0.1:5000"}})).unwrap(),
            "127.0.0.1:5000"
        );
        assert!(is_shell_tool("bash") && !is_shell_tool("read"));
    }
}
