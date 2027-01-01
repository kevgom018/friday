//! The server's side: what `fridayd serve-account` runs. It speaks MCP over its standard input
//! and output, and ends when its input does.

use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use friday_domain::integrations::Account;
use friday_domain::work::{ImportWindow, parse_date};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use super::{google, mac_mail, moodle, outlook};

/// The method of the first message, which carries what's needed to sign in.
pub const CREDENTIAL: &str = "friday/credential";
/// The tool that returns [`Items`](super::Items). Only the daemon knows it.
pub const IMPORT: &str = "import";
/// The same, for accounts that may leave events out: takes [`MissingItem`](super::MissingItem)s as
/// `events` and the ids of the `calendars` that are read, and returns
/// [`WhereaboutsItem`](super::WhereaboutsItem)s.
pub const LOOK_FOR: &str = "look_for";
/// The same, for accounts with mail: takes a [`MailSearch`](super::MailSearch) and returns
/// [`FoundMailItem`](super::FoundMailItem).
pub const FIND_MAIL: &str = "find_mail";
/// Takes an `id` and returns one [`MailItem`](super::MailItem) with all its text.
pub const READ_MAIL: &str = "read_mail";
/// For the Mail app alone: returns its accounts, as [`MailAccountItem`](super::mac_mail::MailAccountItem)s.
pub const MAIL_ACCOUNTS: &str = "mail_accounts";
const LONGEST_CREDENTIAL: u64 = 64 * 1024;

/// Reads one account. Nothing here can change anything.
#[async_trait]
pub trait Reader: Send + Sync {
    /// Name, description and input schema of each tool for the model. Those for the daemon alone
    /// (`IMPORT` and the rest) aren't listed.
    fn tools(&self) -> Vec<(&'static str, &'static str, Value)>;
    /// The answer, as text or JSON.
    async fn call(&self, tool: &str, input: &Value) -> Result<Value>;
}

/// The days that [`IMPORT`] is asked for.
pub fn window(input: &Value) -> Result<ImportWindow> {
    let day = |field: &str| parse_date(input[field].as_str().unwrap_or_default());
    Ok(ImportWindow {
        from: day("from")?,
        to: day("to")?,
    })
}

pub async fn run(account: Account) -> Result<()> {
    let mut input = BufReader::new(tokio::io::stdin());
    let mut line = String::new();
    (&mut input).take(LONGEST_CREDENTIAL).read_line(&mut line).await?;
    // Its errors could quote the credential, so none is passed on.
    let first: Value = serde_json::from_str(&line).map_err(|_| anyhow!("started without a credential"))?;
    if first["method"] != CREDENTIAL {
        bail!("started without a credential");
    }
    let credential = first["params"].clone();
    drop(line);
    let reader: Arc<dyn Reader> = match account {
        Account::Moodle => Arc::new(moodle::MoodleReader::new(credential)?),
        Account::Google => Arc::new(google::GoogleReader::new(credential)?),
        Account::Outlook => outlook::reader(credential)?,
        Account::Mail => mac_mail::reader(credential)?,
    };
    let server = Served(reader).serve((input, tokio::io::stdout()));
    server.await.context("could not start")?.waiting().await?;
    Ok(())
}

struct Served(Arc<dyn Reader>);

impl ServerHandler for Served {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("friday-account", env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = self.0.tools().into_iter().map(|(name, description, schema)| {
            let schema: JsonObject = serde_json::from_value(schema).unwrap_or_default();
            Tool::new(name, description, Arc::new(schema)).with_annotations(ToolAnnotations::new().read_only(true))
        });
        Ok(ListToolsResult::with_all_items(tools.collect()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let input = Value::Object(request.arguments.unwrap_or_default());
        let result = match self.0.call(&request.name, &input).await {
            Ok(Value::String(text)) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
            Err(err) => CallToolResult::error(vec![ContentBlock::text(format!("{err:#}"))]),
        };
        Ok(CallToolResponse::Complete(result))
    }
}
