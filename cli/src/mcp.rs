//! Local stdio host for the standalone Reliquary tools.

mod tools;

use crate::{
    error_json, governance_command, invalid,
    local_host::{LocalHost, RelAccess},
    option, repeated_options, required_option, validate_options,
};
use reliquary_memory::{
    ActivePhyRecall, ConfiguredRuntime, GovernedClient, GovernedClientSession,
    GovernedRelOperation, GovernedRelTarget, ProductError, ProductErrorKind, RelDependencyScope,
    StandaloneOperation,
};
use rmcp::{
    RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ErrorData, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    transport::stdio,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use tokio::sync::Mutex;

pub(crate) fn run(args: &[String]) -> Result<(), ProductError> {
    let read_only = args.iter().any(|arg| arg == "--read-only");
    let backend = open(args, read_only)?;
    let stopped = Arc::new(AtomicBool::new(false));
    let server = Server {
        backend: Arc::new(backend),
        read_only,
        packages: Arc::new(std::sync::Mutex::new(tools::Packages::default())),
        stopped: Arc::clone(&stopped),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let running = server
            .serve(stdio())
            .await
            .map_err(|_| unavailable("MCP initialization failed"))?;
        let result = running.waiting().await;
        stopped.store(true, Ordering::Release);
        result.map_err(|_| unavailable("MCP transport stopped unexpectedly"))?;
        Ok(())
    })
}

fn open(args: &[String], read_only: bool) -> Result<Backend, ProductError> {
    validate_options(
        args,
        0,
        &[
            ("--rel", false),
            ("--phy", false),
            ("--config", false),
            ("--mount-rel", true),
            ("--read-only", false),
            ("--governance-config", false),
            ("--scope", false),
        ],
    )?;
    let rel = required_option(args, "--rel")?;
    let phy = option(args, "--phy");
    let parents = repeated_options(args, "--mount-rel");
    let config = option(args, "--config");
    match (option(args, "--governance-config"), option(args, "--scope")) {
        (Some(config_path), Some(scope)) => {
            if phy.is_some() || config.is_some() || !parents.is_empty() {
                return Err(invalid(
                    "Governed MCP uses the service's private owner, model settings and parents",
                ));
            }
            let (client, target) = governance_command::target(Path::new(config_path), rel, scope)?;
            Ok(Backend::Governed(Arc::new(Mutex::new(Governed {
                client,
                target,
                session: None,
                sign_in: None,
            }))))
        }
        (None, None) => {
            let access = if read_only {
                RelAccess::View
            } else {
                RelAccess::Manage
            };
            let (host, _) = LocalHost::open_with_rel_mounts(rel, phy, access, &parents)?;
            let runtime = config
                .map(ConfiguredRuntime::from_path)
                .transpose()
                .map_err(|_| unavailable("The selected model configuration could not be loaded"))?;
            Ok(Backend::Plain { host, runtime })
        }
        _ => Err(invalid(
            "Governed MCP requires both --governance-config and --scope",
        )),
    }
}

struct Server {
    backend: Arc<Backend>,
    read_only: bool,
    packages: Arc<std::sync::Mutex<tools::Packages>>,
    stopped: Arc<AtomicBool>,
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions("Ask memory_context_retrieval for sourced context. Exact reads accept known owner-qualified sources directly.");
        config.server_info.name = "reliquary".into();
        config.server_info.version = env!("CARGO_PKG_VERSION").into();
        config
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools::definitions(
            self.read_only,
        )))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let backend = Arc::clone(&self.backend);
        let packages = Arc::clone(&self.packages);
        let read_only = self.read_only;
        let stopped = Arc::clone(&self.stopped);
        let cancelled = context.ct;
        let result = async move {
            let continue_now = !cancelled.is_cancelled() && !stopped.load(Ordering::Acquire);
            if !continue_now {
                return Err(unavailable("MCP call was interrupted"));
            }
            let operation = {
                let guard = packages
                    .lock()
                    .map_err(|_| unavailable("MCP package cache is unavailable"))?;
                tools::operation(request, &guard)?
            };
            if read_only && operation.is_write() {
                return Err(ProductError::new(
                    ProductErrorKind::Unauthorized,
                    "MCP is mounted read-only",
                ));
            }
            let context = matches!(operation, StandaloneOperation::Context { .. });
            let reply = match &*backend {
                Backend::Plain { .. } => {
                    let backend = Arc::clone(&backend);
                    tokio::task::spawn_blocking(move || {
                        let continue_work =
                            || !cancelled.is_cancelled() && !stopped.load(Ordering::Acquire);
                        let Backend::Plain { host, runtime } = &*backend else {
                            unreachable!();
                        };
                        host.instance.standalone_operation(
                            host.rel,
                            host.phy.map(ActivePhyRecall::new),
                            RelDependencyScope::All,
                            runtime.as_ref(),
                            operation,
                            continue_work,
                        )
                    })
                    .await
                    .map_err(|_| unavailable("MCP tool execution failed"))??
                }
                Backend::Governed(governed) => {
                    let mut guard = Arc::clone(governed).lock_owned().await;
                    if cancelled.is_cancelled() || stopped.load(Ordering::Acquire) {
                        return Err(unavailable("MCP call was interrupted"));
                    }
                    let mut task =
                        std::pin::pin!(tokio::task::spawn_blocking(move || guard.call(operation)));
                    let mut cancel = std::pin::pin!(cancelled.cancelled());
                    std::future::poll_fn(|cx| {
                        use std::future::Future;
                        if stopped.load(Ordering::Acquire) || cancel.as_mut().poll(cx).is_ready() {
                            return std::task::Poll::Ready(Err(unavailable(
                                "MCP call was interrupted",
                            )));
                        }
                        match task.as_mut().poll(cx) {
                            std::task::Poll::Ready(joined) => std::task::Poll::Ready(
                                joined.map_err(|_| unavailable("MCP tool execution failed"))?,
                            ),
                            std::task::Poll::Pending => std::task::Poll::Pending,
                        }
                    })
                    .await?
                }
            };
            if context && let Ok(mut guard) = packages.lock() {
                guard.retain(&reply);
            }
            Ok(reply)
        }
        .await;
        Ok(match result {
            Ok(value) => CallToolResult::structured(value),
            Err(error) => CallToolResult::structured_error(json!({"error": error_json(&error)})),
        }
        .into())
    }
}

enum Backend {
    Plain {
        host: LocalHost,
        runtime: Option<ConfiguredRuntime>,
    },
    Governed(Arc<Mutex<Governed>>),
}

struct Governed {
    client: GovernedClient,
    target: GovernedRelTarget,
    session: Option<GovernedClientSession>,
    sign_in: Option<JoinHandle<Result<GovernedClientSession, ProductError>>>,
}

impl Governed {
    fn call(&mut self, operation: StandaloneOperation) -> Result<Value, ProductError> {
        self.admit()?;
        let session = self.session.as_ref().ok_or_else(sign_in_pending)?;
        let result = self.client.operate_rel(
            session,
            self.target,
            GovernedRelOperation::Standalone(operation),
        );
        if result.as_ref().is_err_and(|error| {
            error.kind() == ProductErrorKind::Revoked
                || (error.kind() == ProductErrorKind::Unauthorized
                    && self.client.current_revision(session).is_err())
        }) {
            self.session = None;
        }
        result
    }

    fn admit(&mut self) -> Result<(), ProductError> {
        if self.session.is_some() {
            return Ok(());
        }
        match self.sign_in.take() {
            Some(pending) if pending.is_finished() => {
                self.session = Some(
                    pending
                        .join()
                        .map_err(|_| unavailable("Governed sign-in failed"))??,
                );
                Ok(())
            }
            Some(pending) => {
                self.sign_in = Some(pending);
                Err(sign_in_pending())
            }
            None => {
                let client = self.client.clone();
                self.sign_in = Some(
                    thread::Builder::new()
                        .name("reliquary-sign-in".into())
                        .spawn(move || governance_command::sign_in(&client, open_browser))?,
                );
                Err(sign_in_pending())
            }
        }
    }
}

fn sign_in_pending() -> ProductError {
    unavailable("Complete the Reliquary sign-in in your browser, then retry the tool")
}

fn unavailable(message: &str) -> ProductError {
    ProductError::new(ProductErrorKind::Unavailable, message)
}

fn open_browser(url: &str) -> Result<(), ProductError> {
    if !url.starts_with("https://")
        || url
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '"')
    {
        return Err(unavailable(
            "The service did not return a usable sign-in URL",
        ));
    }
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("rundll32.exe");
        command
            .arg("url.dll,FileProtocolHandler")
            .creation_flags(0x08000000);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    let status = command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| unavailable("Could not open a browser for Reliquary sign-in"))?;
    if status.success() {
        Ok(())
    } else {
        Err(unavailable(
            "Could not open a browser for Reliquary sign-in",
        ))
    }
}
