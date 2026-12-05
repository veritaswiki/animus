//! Binary entrypoint for the Animus GPUI desktop workbench.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use animus_protocol::ChannelSpec;
use animus_ui_gpui::app::AnimusWorkbenchApp;
use animus_ui_gpui::client::DaemonEndpoint;
use anyhow::Result;
use gpui::{px, size, AppContext, Application, Bounds, WindowBounds, WindowOptions};

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let spec = ChannelSpec::resolve_isolated(&home, None, None)?;
    let endpoint = DaemonEndpoint::from_spec(spec);
    tracing::info!(
        channel = %endpoint.spec.channel.as_str(),
        http = %endpoint.http_base_url,
        uds = %endpoint.preferred_uds.display(),
        "starting animus-ui-gpui desktop workbench"
    );

    Application::new().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        let endpoint = endpoint.clone();
        let _ = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            },
            |_window, cx| cx.new(|cx| AnimusWorkbenchApp::new(endpoint, cx)),
        );
    });

    Ok(())
}
