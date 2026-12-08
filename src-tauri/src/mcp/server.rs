//! The MCP endpoint Gemini connects to: rmcp Streamable HTTP (stateless JSON) behind axum,
//! bound to 127.0.0.1 and protected by a bearer token.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, InitializeResult,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::host::ToolHost;
use super::tools::{self, fs::ReadTracker, shell::JobManager};

pub struct McpShared {
    pub host: Arc<dyn ToolHost>,
    pub reads: Arc<ReadTracker>,
    pub jobs: Arc<JobManager>,
    tools: Vec<Tool>,
}

impl McpShared {
    pub fn new(host: Arc<dyn ToolHost>, reads: Arc<ReadTracker>, jobs: Arc<JobManager>) -> Arc<McpShared> {
        let tools = tools::definitions()
            .into_iter()
            .map(|d| {
                let t = json!({
                    "name": d.name,
                    "description": d.description,
                    "inputSchema": d.schema,
                    "annotations": {
                        "readOnlyHint": !d.destructive,
                        "destructiveHint": d.destructive,
                        "idempotentHint": !d.destructive,
                        "openWorldHint": false
                    }
                });
                serde_json::from_value::<Tool>(t).expect("tool definition must deserialize")
            })
            .collect();
        Arc::new(McpShared { host, reads, jobs, tools })
    }
}

#[derive(Clone)]
pub struct GcodeServer {
    shared: Arc<McpShared>,
}

impl ServerHandler for GcodeServer {
    fn get_info(&self) -> ServerConfig {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("gcode", env!("CARGO_PKG_VERSION")))
            .with_instructions("GCode local coding tools. Every call must include the session id `sid` from the [GCode sid=...] header of the user message.")
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        self.shared.host.mcp_activity();
        Ok(ListToolsResult::with_all_items(self.shared.tools.clone()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let args = request.arguments.map(Value::Object).unwrap_or_else(|| json!({}));
        let outcome = tools::dispatch(
            self.shared.host.clone(),
            self.shared.reads.clone(),
            self.shared.jobs.clone(),
            &request.name,
            args,
        )
        .await;
        let mut content = vec![ContentBlock::text(outcome.text)];
        for (data, mime) in outcome.images {
            content.push(ContentBlock::image(data, mime));
        }
        let result = if outcome.is_error { CallToolResult::error(content) } else { CallToolResult::success(content) };
        Ok(result.into())
    }
}

#[derive(Clone)]
struct AuthState {
    token: Arc<String>,
}

fn is_loopback_host(h: &str) -> bool {
    let host = h.rsplit_once(':').map(|(a, _)| a).unwrap_or(h);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

async fn guard(
    axum::extract::State(auth): axum::extract::State<AuthState>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    // Browsers always send Origin on cross-site requests; Gemini's client never does.
    if headers.contains_key("origin") {
        return (StatusCode::FORBIDDEN, "origin not allowed").into_response();
    }
    if let Some(h) = headers.get("host").and_then(|v| v.to_str().ok()) {
        if !is_loopback_host(h) {
            return (StatusCode::FORBIDDEN, "host not allowed").into_response();
        }
    }
    let ok = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| constant_time_eq(t.trim().as_bytes(), auth.token.as_bytes()))
        .unwrap_or(false);
    if !ok {
        return (StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response();
    }
    next.run(req).await
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub struct RunningServer {
    pub addr: SocketAddr,
    pub cancel: CancellationToken,
}

/// Bind on 127.0.0.1, trying `port` and the next few ports if it is taken.
pub async fn start(shared: Arc<McpShared>, token: String, port: u16) -> anyhow::Result<RunningServer> {
    let cancel = CancellationToken::new();
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_allowed_hosts(["localhost", "127.0.0.1", "::1"]);
    let mut config = config;
    config.sse_keep_alive = None;
    config.cancellation_token = cancel.child_token();
    let handler = GcodeServer { shared: shared.clone() };
    let service = StreamableHttpService::new(move || Ok(handler.clone()), Arc::new(NeverSessionManager::default()), config);

    let app = Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn_with_state(AuthState { token: Arc::new(token) }, guard));

    let mut last_err = None;
    for p in port..port.saturating_add(20) {
        match tokio::net::TcpListener::bind(("127.0.0.1", p)).await {
            Ok(listener) => {
                let addr = listener.local_addr()?;
                let c = cancel.clone();
                tokio::spawn(async move {
                    let _ = axum::serve(listener, app).with_graceful_shutdown(async move { c.cancelled().await }).await;
                });
                log::info!("MCP server listening on http://{addr}/mcp");
                return Ok(RunningServer { addr, cancel });
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(anyhow::anyhow!("无法绑定 MCP 端口 {port}–{}: {:?}", port + 19, last_err))
}
