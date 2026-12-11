use crate::error::ProtocolError;

use super::Tier2Widget;

pub const MAX_TIER2_HTML_BYTES: usize = 256 * 1024;
pub const TIER2_IFRAME_SANDBOX: &str = "allow-scripts";
pub const TIER2_SRCDOC_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none';";
pub const TIER2_FORBIDDEN_PATTERNS: &[(&str, &str)] = &[
    (
        "100vh",
        "viewport height '100vh' breaks embedded containers",
    ),
    (
        "h-screen",
        "utility class 'h-screen' breaks embedded containers",
    ),
    (
        "allow-same-origin",
        "'allow-same-origin' weakens untrusted iframe isolation",
    ),
    (
        "http://",
        "external HTTP resources are forbidden in offline Tier 2 widgets",
    ),
    (
        "https://",
        "external HTTPS CDN resources are forbidden in offline Tier 2 widgets",
    ),
];

fn validate_height_bounds(
    kind: &str,
    max_height_px: Option<u32>,
    max_inline_height_px: u32,
) -> Result<(), ProtocolError> {
    if let Some(h) = max_height_px.filter(|&h| h == 0 || h > max_inline_height_px.saturating_mul(4))
    {
        return Err(ProtocolError::UnsafeGenUiPayload(format!(
            "{kind} height {h}px is out of allowed bounds"
        )));
    }
    Ok(())
}

pub(super) fn validate_tier2_widget(
    widget: &Tier2Widget,
    max_inline_height_px: u32,
) -> Result<(), ProtocolError> {
    match widget {
        Tier2Widget::UiTemplate {
            template_uri,
            max_height_px,
            ..
        } => {
            if !template_uri.starts_with("ui://") {
                return Err(ProtocolError::UnsafeGenUiPayload(format!(
                    "UiTemplate URI must start with 'ui://', got '{template_uri}'"
                )));
            }
            validate_height_bounds("UiTemplate", *max_height_px, max_inline_height_px)
        }
        Tier2Widget::HtmlWidget {
            html,
            max_height_px,
            summary,
            ..
        } => {
            if summary.trim().is_empty() {
                return Err(ProtocolError::UnsafeGenUiPayload(
                    "HtmlWidget must provide a non-empty summary for UiArtifactRef".to_string(),
                ));
            }
            validate_height_bounds("HtmlWidget", *max_height_px, max_inline_height_px)?;
            validate_tier2_html(html)
        }
    }
}

pub fn validate_tier2_html(html: &str) -> Result<(), ProtocolError> {
    if html.len() > MAX_TIER2_HTML_BYTES {
        return Err(ProtocolError::UnsafeGenUiPayload(format!(
            "Tier 2 HTML exceeds {MAX_TIER2_HTML_BYTES} byte limit (got {} bytes)",
            html.len()
        )));
    }
    if !html.contains("100") && !html.contains('-') && !html.contains("://") {
        return Ok(());
    }
    let bytes = html.as_bytes();
    for &(token, reason) in TIER2_FORBIDDEN_PATTERNS {
        let needle = token.as_bytes();
        if !needle.is_empty()
            && bytes
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle))
        {
            return Err(ProtocolError::UnsafeGenUiPayload(reason.to_string()));
        }
    }
    Ok(())
}
