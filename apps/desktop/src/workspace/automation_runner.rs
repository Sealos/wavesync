use std::{
    collections::HashSet,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Duration,
};

use anlg_agent_access::MeetingExport;
use anlg_db_execute::DbExecutor;
use desktop_runtime::{
    CancellationToken, Reply, Result, RuntimeHandle, ServiceError, Services, SessionId,
};
use futures::future::BoxFuture;
use reqwest::{Client, Method, StatusCode, Url};
use serde_json::{Value, json};

use super::{
    automations::{already_processed, workflow_configured},
    mutations::{NOW, decode_json_text, failure, statement, transaction},
    open_note::brief::{BriefOutcome, CrmSourceFilter},
};
use crate::product::local::export::sanitize_file_name;

fn active_runs() -> &'static Mutex<HashSet<String>> {
    static RUNS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    RUNS.get_or_init(Mutex::default)
}

pub(crate) struct RunGuard(String);

impl RunGuard {
    fn acquire(workflow: &str, session: &SessionId) -> Result<Self> {
        let key = format!("{workflow}:{}", session.0);
        if !active_runs()
            .lock()
            .map_err(|_| failure("Automation execution state is unavailable"))?
            .insert(key.clone())
        {
            return Err(failure("This automation is already running for the note"));
        }
        Ok(Self(key))
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if let Ok(mut runs) = active_runs().lock() {
            runs.remove(&self.0);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    BeforeMeeting,
    NoteEnhanced,
    MeetingCompleted,
}

pub fn matching_workflows(
    runtime: &RuntimeHandle,
    trigger: Trigger,
    session: SessionId,
) -> Result<Reply<Vec<Arc<str>>>> {
    runtime.read(
        desktop_runtime::CancellationToken::new(),
        move |services| async move {
            let rows = services
                .executor
                .execute(
                    "SELECT value_json FROM app_settings WHERE id='automation_workflows'".into(),
                    vec![],
                )
                .await
                .map_err(failure)?;
            let Some(raw) = rows.first().and_then(|row| row["value_json"].as_str()) else {
                return Ok(Vec::new());
            };
            let workflows = decode_json_text(raw)?;
            let trigger = match trigger {
                Trigger::BeforeMeeting => "before_meeting",
                Trigger::NoteEnhanced => "note_enhanced",
                Trigger::MeetingCompleted => "meeting_completed",
            };
            let workflows = workflows
                .as_array()
                .ok_or_else(|| failure("Invalid automation workflow storage"))?;
            if workflows.len() > 100 {
                return Err(failure("Automation dispatch exceeds 100 workflows"));
            }
            Ok(workflows
                .iter()
                .filter(|workflow| {
                    workflow["enabled"] == true
                        && workflow["trigger"] == trigger
                        && workflow_configured(workflow)
                        && !already_processed(workflow, &session.0)
                })
                .filter_map(|workflow| workflow["id"].as_str().map(Arc::from))
                .collect())
        },
    )
}

type TokenProvider = Arc<dyn Fn() -> BoxFuture<'static, Result<Arc<str>>> + Send + Sync>;

#[derive(Clone)]
pub struct AutomationClient {
    client: Client,
    base: Url,
    token_provider: TokenProvider,
}

impl AutomationClient {
    pub fn new(base: &str, access_token: Arc<str>) -> Result<Self> {
        let token_provider: TokenProvider = Arc::new(move || {
            let token = access_token.clone();
            Box::pin(async move { Ok(token) })
        });
        Self::with_token_provider(base, token_provider)
    }

    pub fn with_token_provider(base: &str, token_provider: TokenProvider) -> Result<Self> {
        let base = Url::parse(base).map_err(failure)?;
        if (base.scheme() != "https"
            && !(base.scheme() == "http"
                && crate::product::providers::is_private_network_url(&base)))
            || !base.username().is_empty()
            || base.password().is_some()
        {
            return Err(failure("Automation API requires HTTPS"));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(failure)?;
        Ok(Self {
            client,
            base,
            token_provider,
        })
    }

    async fn acquire_token(&self) -> Result<Arc<str>> {
        (self.token_provider)().await
    }

    async fn send_status_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: &str,
    ) -> Result<(StatusCode, Value)> {
        let url = self.base.join(path).map_err(failure)?;
        let mut request = self.client.request(method, url).bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| failure("Automation API could not be reached"))?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| failure("Automation response was interrupted"))?
        {
            if bytes.len() + chunk.len() > 1024 * 1024 {
                return Err(failure("Automation response exceeds 1 MiB"));
            }
            bytes.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let parsed = if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap_or(Value::Null)
            };
            return Ok((status, parsed));
        }
        let parsed = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).map_err(failure)?
        };
        Ok((status, parsed))
    }

    async fn request_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: &str,
    ) -> Result<Value> {
        let (status, parsed) = self
            .send_status_with_token(method, path, body, token)
            .await?;
        if !status.is_success() {
            return Err(failure(format!(
                "Automation API returned HTTP {}",
                status.as_u16()
            )));
        }
        Ok(parsed)
    }

    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let token = self.acquire_token().await?;
        self.request_with_token(method, path, body, token.as_ref())
            .await
    }

    async fn request_crm_with_token(
        &self,
        path: &str,
        body: Value,
        token: &str,
    ) -> Result<CrmCallOutcome> {
        let (status, parsed) = self
            .send_status_with_token(Method::POST, path, Some(body), token)
            .await?;
        match status {
            StatusCode::NOT_FOUND
                if parsed["error"]["code"].as_str() == Some("contact_not_found") =>
            {
                Ok(CrmCallOutcome::NotFound)
            }
            StatusCode::CONFLICT
                if parsed["error"]["code"].as_str() == Some("ambiguous_contact") =>
            {
                Ok(CrmCallOutcome::Ambiguous)
            }
            StatusCode::FAILED_DEPENDENCY => Ok(CrmCallOutcome::ReconnectRequired),
            status if status.is_success() => Ok(CrmCallOutcome::Ok(parsed)),
            status => Err(failure(format!(
                "Automation API returned HTTP {}",
                status.as_u16()
            ))),
        }
    }

    async fn request_crm(&self, path: &str, body: Value) -> Result<CrmCallOutcome> {
        let token = self.acquire_token().await?;
        self.request_crm_with_token(path, body, token.as_ref())
            .await
    }

    pub async fn crm_contact_context(&self, body: Value) -> Result<CrmCallOutcome> {
        self.request_crm("/crm/contact-context", body).await
    }

    pub async fn connections(&self) -> Result<Vec<Connection>> {
        let response = self
            .request(Method::GET, "/nango/connections", None)
            .await?;
        Ok(response["connections"]
            .as_array()
            .ok_or_else(|| failure("Failed to load integrations"))?
            .iter()
            .filter_map(|row| {
                Some(Connection {
                    integration: row["integration_id"].as_str()?.into(),
                    id: row["connection_id"].as_str()?.into(),
                    reconnect: row["status"] == "reconnect_required",
                })
            })
            .collect())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrmCallOutcome {
    Ok(Value),
    NotFound,
    Ambiguous,
    ReconnectRequired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub integration: Arc<str>,
    pub id: Arc<str>,
    pub reconnect: bool,
}

pub fn run(
    runtime: &RuntimeHandle,
    workflow_id: Arc<str>,
    session: SessionId,
) -> Result<Reply<String>> {
    runtime.service(move |database| async move {
        let _guard = RunGuard::acquire(&workflow_id, &session)?;
        let (workflow, export) = {
            let (workflow_id, session) = (workflow_id.clone(), session.clone());
            database
                .submit(move |services| async move {
                    let rows = services
                        .executor
                        .execute(
                            "SELECT value_json FROM app_settings WHERE id='automation_workflows'"
                                .into(),
                            vec![],
                        )
                        .await
                        .map_err(failure)?;
                    let raw = rows
                        .first()
                        .and_then(|row| row["value_json"].as_str())
                        .ok_or_else(|| failure("Automation was removed"))?;
                    let workflows = decode_json_text(raw)?;
                    let workflow = workflows
                        .as_array()
                        .and_then(|rows| rows.iter().find(|row| row["id"] == workflow_id.as_ref()))
                        .ok_or_else(|| failure("Automation was removed"))?
                        .clone();
                    if workflow["enabled"] != true {
                        return Err(failure("Enable this automation before running it"));
                    }
                    if !workflow_configured(&workflow) {
                        return Err(failure("Configure each automation step first"));
                    }
                    if already_processed(&workflow, &session.0) {
                        return Err(failure(
                            "This automation already processed the note; automatic replay is blocked",
                        ));
                    }
                    let export = anlg_agent_access::get_meeting_export(
                        services.db.pool(),
                        session.0.to_string(),
                    )
                    .await
                    .map_err(failure)?;
                    Ok((workflow, export))
                })?
                .receive()
                .await?
        };
        let steps = workflow["steps"]
            .as_array()
            .ok_or_else(|| failure("Invalid steps"))?;
        if steps.len() > 32 {
            return Err(failure("Automation exceeds 32 steps"));
        }
        let record = |event: RunEvent| {
            Ledger::Workflow(workflow_id.clone()).submit(&database, session.clone(), event)
        };
        let mut results = Vec::new();
        let quitting = || database.shutdown_requested.is_cancelled();
        if quitting() {
            return Err(failure("Wavesync is quitting; run the automation again later"));
        }
        record(RunEvent::Reserve(Some((
            "running",
            "Dispatch started; verify destinations before retrying an interrupted run".into(),
        ))))
        .await?;
        for (index, step) in steps.iter().enumerate() {
            let result = if quitting() {
                Err(failure("Wavesync quit before this step"))
            } else {
                execute_step(step, &export)
            };
            match result {
                Ok(detail) => results.push(detail),
                Err(error) => {
                    let detail = format!(
                        "Step {}: {}. Completed: {}. Verify destinations before allowing a retry.",
                        index + 1,
                        error,
                        results.join(" · ")
                    );
                    record(RunEvent::Record("error", detail.clone())).await?;
                    return Err(failure(detail));
                }
            }
        }
        record(RunEvent::Record("success", results.join(" · "))).await?;
        Ok(results.join(" · "))
    })
}

enum Delivery {
    Open,
    Reserved,
}

enum RunEvent {
    Reserve(Option<(&'static str, String)>),
    Record(&'static str, String),
    Release,
}

fn transition(ids: &mut Vec<Value>, session: &SessionId, event: &RunEvent) -> Option<bool> {
    let delivery = if ids.iter().any(|id| id.as_str() == Some(&session.0)) {
        Delivery::Reserved
    } else {
        Delivery::Open
    };
    match (delivery, event) {
        (Delivery::Reserved, RunEvent::Reserve(_)) => return None,
        (Delivery::Open, RunEvent::Reserve(_)) => {
            ids.push(json!(session.0));
            ids.drain(..ids.len().saturating_sub(50));
        }
        (Delivery::Reserved, RunEvent::Release) => ids.retain(|id| id.as_str() != Some(&session.0)),
        (Delivery::Open, RunEvent::Release) | (_, RunEvent::Record(..)) => return Some(false),
    }
    Some(true)
}

enum Ledger {
    Workflow(Arc<str>),
    Starter(&'static str),
}

impl Ledger {
    fn submit(
        self,
        runtime: &Services,
        session: SessionId,
        event: RunEvent,
    ) -> impl Future<Output = Result<()>> + 'static {
        let reply = runtime.submit(move |services| async move {
            self.apply(&services.executor, session, event).await
        });
        async move { reply?.receive().await }
    }

    async fn apply(self, executor: &DbExecutor, session: SessionId, event: RunEvent) -> Result<()> {
        let key = match &self {
            Self::Workflow(_) => "automation_workflows",
            Self::Starter(key) => key,
        };
        let rows = executor
            .execute(
                "SELECT value_json FROM app_settings WHERE id=?".into(),
                vec![json!(key)],
            )
            .await
            .map_err(failure)?;
        let raw = rows.first().and_then(|row| row["value_json"].as_str());
        let id = match self {
            Self::Workflow(id) => id,
            Self::Starter(key) => {
                let stored = raw.and_then(|raw| serde_json::from_str(raw).ok());
                let mut ids = nested(stored.unwrap_or_default())
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                return match transition(&mut ids, &session, &event) {
                    None => Err(failure("This automation already ran for the note")),
                    Some(false) => Ok(()),
                    Some(true) => {
                        super::automations::set_settings(
                            executor,
                            vec![(key, json!(Value::Array(ids).to_string()))],
                        )
                        .await
                    }
                };
            }
        };
        let raw = raw.ok_or(ServiceError::Conflict)?;
        let mut workflows = decode_json_text(raw)?;
        let workflow = workflows
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|row| row["id"] == id.as_ref()))
            .ok_or(ServiceError::Conflict)?;
        let mut ids = workflow["processedSessionIds"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let changed = transition(&mut ids, &session, &event).ok_or(ServiceError::Conflict)?;
        match event {
            RunEvent::Reserve(Some((status, detail))) | RunEvent::Record(status, detail) => {
                let date = executor
                    .execute(format!("SELECT {NOW} AS value"), vec![])
                    .await
                    .map_err(failure)?;
                workflow["lastRun"] = json!({"at":date[0]["value"],"status":status,"detail":detail,"sessionId":session.0});
            }
            RunEvent::Reserve(None) | RunEvent::Release if !changed => return Ok(()),
            RunEvent::Reserve(None) | RunEvent::Release => {}
        }
        if changed {
            workflow["processedSessionIds"] = json!(ids);
        }
        let encoded = serde_json::to_string(&workflows).map_err(failure)?;
        let encoded = if serde_json::from_str::<Value>(raw).is_ok_and(|value| value.is_string()) {
            json!(encoded).to_string()
        } else {
            encoded
        };
        transaction(executor,vec![statement(format!("UPDATE app_settings SET value_json=?,updated_at={NOW} WHERE id='automation_workflows' AND value_json=?"),vec![json!(encoded),json!(raw)],Some(1))]).await
    }
}

pub fn allow_retry(
    runtime: &RuntimeHandle,
    workflow_id: Arc<str>,
    session: SessionId,
) -> Result<Reply<()>> {
    runtime.submit(move |services| async move {
        let _guard = RunGuard::acquire(&workflow_id, &session)?;
        Ledger::Workflow(workflow_id)
            .apply(&services.executor, session, RunEvent::Release)
            .await
    })
}

fn execute_step(step: &Value, export: &MeetingExport) -> Result<String> {
    match step["type"].as_str().unwrap_or("") {
        "markdown_export" => write_export(step, export),
        "pre_meeting_brief" => Err(failure(
            "Pre-meeting brief steps run before a meeting starts",
        )),
        _ => Err(failure("Unknown automation step")),
    }
}

pub fn run_starters(
    runtime: &RuntimeHandle,
    trigger: Trigger,
    session: SessionId,
) -> Result<Reply<Vec<String>>> {
    runtime.service(move |database| async move {
        if trigger != Trigger::MeetingCompleted || database.shutdown_requested.is_cancelled() {
            return Ok(Vec::new());
        }
        let rows = database
            .submit(|services| async move {
                services
                    .executor
                    .execute(
                        "SELECT id, value_json FROM app_settings WHERE id LIKE 'automation\\_%' ESCAPE '\\'"
                            .into(),
                        vec![],
                    )
                    .await
                    .map_err(failure)
            })?
            .receive()
            .await?;
        let [enabled, directory, last_run] =
            super::automations::StarterId::MarkdownExport.keys();
        if starter_setting(&rows, enabled) != true {
            return Ok(Vec::new());
        }
        let directory = starter_setting(&rows, directory);
        let Some(directory) = directory
            .as_str()
            .map(str::trim)
            .filter(|directory| !directory.is_empty())
        else {
            return Ok(Vec::new());
        };
        let step = json!({"type": "markdown_export", "directory": directory});
        let _guard = RunGuard::acquire("markdown_export", &session)?;
        let export = database
            .submit(move |services| async move {
                anlg_agent_access::get_meeting_export(services.db.pool(), session.0.to_string())
                    .await
                    .map_err(failure)
            })?
            .receive()
            .await?;
        let (status, detail) = match execute_step(&step, &export) {
            Ok(detail) => ("success", detail),
            Err(error) => ("error", error.to_string()),
        };
        record_starter_last_run(&database, last_run, status, detail.clone()).await?;
        Ok(vec![detail])
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BriefAutomationSchedule {
    pub max_lead_minutes: Option<u32>,
    pub(crate) crm_filter: CrmSourceFilter,
}

pub const AUTO_BRIEF_LEAD_MINUTES: u32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BriefAccess {
    pub auto: bool,
    pub automations: bool,
}

pub fn brief_access(setting: impl Fn(&str) -> Value, pro: bool) -> BriefAccess {
    let text = |key: &str| setting(key).as_str().unwrap_or_default().trim().to_owned();
    let provider = text("current_llm_provider");
    let ready = setting("intelligence_disabled") != Value::Bool(true)
        && !provider.is_empty()
        && !text("current_llm_model").is_empty()
        && (pro || !matches!(provider.as_str(), "anarlog" | "hyprnote"));
    BriefAccess {
        auto: ready && setting("auto_pre_meeting_brief") != Value::Bool(false),
        automations: ready && pro,
    }
}

#[derive(Default)]
pub struct PreparingBrief(Option<Arc<str>>);

impl gpui::Global for PreparingBrief {}

impl PreparingBrief {
    pub fn set(event_id: Option<Arc<str>>, cx: &mut gpui::App) {
        if cx.try_global::<Self>().map(|preparing| &preparing.0) != Some(&event_id) {
            cx.set_global(Self(event_id));
        }
    }

    pub fn event(cx: &gpui::App) -> Option<&str> {
        cx.try_global::<Self>()?.0.as_deref()
    }
}

pub(crate) fn hold_pre_meeting_brief(session: &SessionId) -> Option<RunGuard> {
    RunGuard::acquire("pre_meeting_brief", session).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreMeetingBriefRun {
    Written,
    DoneNoOp,
    RetryLater,
}

pub fn brief_automation_schedule(
    runtime: &RuntimeHandle,
) -> Result<Reply<BriefAutomationSchedule>> {
    runtime.read(
        desktop_runtime::CancellationToken::new(),
        move |services| async move {
            let rows = services
                .executor
                .execute(
                    "SELECT id, value_json FROM app_settings WHERE id IN (
                        'automation_pre_meeting_brief_enabled',
                        'automation_pre_meeting_brief_config',
                        'automation_workflows'
                    )"
                    .into(),
                    vec![],
                )
                .await
                .map_err(failure)?;
            let configs = collect_active_brief_configs(&rows, None);
            let max_lead_minutes = configs.iter().map(|config| config.lead_minutes).max();
            let crm_filter = CrmSourceFilter::merge(
                configs
                    .into_iter()
                    .flat_map(|config| config.crm_sources.into_iter()),
            );
            Ok(BriefAutomationSchedule {
                max_lead_minutes,
                crm_filter,
            })
        },
    )
}

enum BriefSource {
    Starter,
    Workflow(Arc<str>),
    Auto,
}

struct BriefConfigEntry {
    source: BriefSource,
    lead_minutes: u32,
    crm_sources: Vec<Option<String>>,
}

impl BriefConfigEntry {
    fn auto() -> Self {
        Self {
            source: BriefSource::Auto,
            lead_minutes: AUTO_BRIEF_LEAD_MINUTES,
            crm_sources: vec![Some("none".into())],
        }
    }
}

fn collect_active_brief_configs(
    rows: &[Value],
    existing_session: Option<&SessionId>,
) -> Vec<BriefConfigEntry> {
    let setting = |key: &str| starter_setting(rows, key);
    let mut configs = Vec::new();
    if setting("automation_pre_meeting_brief_enabled") == true
        && existing_session.is_none_or(|session| {
            !delivered(&setting("automation_pre_meeting_brief_processed"), session)
        })
    {
        let (lead_minutes, crm) = super::automations::parse_brief_config(
            setting("automation_pre_meeting_brief_config")
                .as_str()
                .unwrap_or_default(),
        );
        configs.push(BriefConfigEntry {
            source: BriefSource::Starter,
            lead_minutes,
            crm_sources: vec![crm],
        });
    }
    if let Some(raw) = setting("automation_workflows").as_str()
        && let Ok(workflows) = serde_json::from_str::<Value>(raw)
    {
        for workflow in workflows.as_array().into_iter().flatten() {
            if workflow["enabled"] != true
                || workflow["trigger"] != "before_meeting"
                || !workflow_configured(workflow)
                || existing_session.is_some_and(|session| already_processed(workflow, &session.0))
            {
                continue;
            }
            let Some(id) = workflow["id"].as_str().map(Arc::<str>::from) else {
                continue;
            };
            let mut max_lead: Option<u32> = None;
            let mut crm_sources = Vec::new();
            for step in workflow["steps"].as_array().into_iter().flatten() {
                if step["type"] == "pre_meeting_brief" {
                    let lead_minutes = step["leadMinutes"]
                        .as_u64()
                        .and_then(|m| u32::try_from(m).ok())
                        .filter(|m| (1..=120).contains(m))
                        .unwrap_or(super::automations::DEFAULT_BRIEF_LEAD_MINUTES);
                    max_lead = Some(max_lead.map_or(lead_minutes, |best| best.max(lead_minutes)));
                    let crm = step["crmProvider"]
                        .as_str()
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned);
                    crm_sources.push(crm);
                }
            }
            if let Some(lead_minutes) = max_lead {
                configs.push(BriefConfigEntry {
                    source: BriefSource::Workflow(id),
                    lead_minutes,
                    crm_sources,
                });
            }
        }
    }
    configs
}

async fn record_brief_outcome(
    database: &Services,
    configs: &[BriefConfigEntry],
    session: Option<&SessionId>,
    status: &'static str,
    detail: &str,
    reserve: bool,
) {
    for config in configs {
        match &config.source {
            BriefSource::Auto => {}
            BriefSource::Starter => {
                if reserve
                    && let Some(session) = session
                    && let Err(error) = Ledger::Starter("automation_pre_meeting_brief_processed")
                        .submit(database, session.clone(), RunEvent::Reserve(None))
                        .await
                {
                    tracing::warn!(%error, "failed to reserve pre-meeting brief starter");
                }
                if let Err(error) = record_starter_last_run(
                    database,
                    "automation_pre_meeting_brief_last_run",
                    status,
                    detail.to_owned(),
                )
                .await
                {
                    tracing::warn!(%error, "failed to record pre-meeting brief starter status");
                }
            }
            BriefSource::Workflow(workflow_id) => {
                if let Some(session) = session
                    && let Err(error) = Ledger::Workflow(workflow_id.clone())
                        .submit(
                            database,
                            session.clone(),
                            if reserve {
                                RunEvent::Reserve(Some((status, detail.to_owned())))
                            } else {
                                RunEvent::Record(status, detail.to_owned())
                            },
                        )
                        .await
                {
                    tracing::warn!(
                        %error,
                        workflow_id = %workflow_id,
                        "failed to record pre-meeting brief workflow run"
                    );
                }
            }
        }
    }
}

fn combine_cancellation(
    caller: &CancellationToken,
    shutdown: &CancellationToken,
) -> (CancellationToken, Option<tokio::task::JoinHandle<()>>) {
    let combined = CancellationToken::new();
    if caller.is_cancelled() || shutdown.is_cancelled() {
        combined.cancel();
        return (combined, None);
    }
    let caller = caller.clone();
    let shutdown = shutdown.clone();
    let target = combined.clone();
    let forwarder = tokio::spawn(async move {
        tokio::select! {
            _ = caller.cancelled() => target.cancel(),
            _ = shutdown.cancelled() => target.cancel(),
            _ = target.cancelled() => {}
        }
    });
    (combined, Some(forwarder))
}

pub fn run_pre_meeting_briefs(
    runtime: &RuntimeHandle,
    ai: Arc<crate::meeting::ai::AiServices>,
    session: SessionId,
    client: Option<AutomationClient>,
    minutes_until_start: i64,
) -> Result<Reply<PreMeetingBriefRun>> {
    run_pre_meeting_briefs_with_options(
        runtime,
        ai,
        session,
        client,
        minutes_until_start,
        None,
        CancellationToken::new(),
    )
}

pub fn run_pre_meeting_briefs_with_options(
    runtime: &RuntimeHandle,
    ai: Arc<crate::meeting::ai::AiServices>,
    session: SessionId,
    client: Option<AutomationClient>,
    minutes_until_start: i64,
    start_ms: Option<i64>,
    cancel: CancellationToken,
) -> Result<Reply<PreMeetingBriefRun>> {
    let handle = runtime.clone();
    runtime.service(move |database| async move {
        let rows = database
            .submit(|services| async move {
                services
                    .executor
                    .execute(
                        "SELECT id, value_json FROM app_settings WHERE id LIKE 'automation\\_%' ESCAPE '\\'"
                            .into(),
                        vec![],
                    )
                    .await
                    .map_err(failure)
            })?
            .receive()
            .await?;
        let active = collect_active_brief_configs(&rows, Some(&session));
        if active.is_empty() {
            return Ok(PreMeetingBriefRun::DoneNoOp);
        }
        if !active
            .iter()
            .any(|config| minutes_until_start <= i64::from(config.lead_minutes))
        {
            return Ok(PreMeetingBriefRun::RetryLater);
        }

        let crm_filter = CrmSourceFilter::merge(
            active
                .iter()
                .flat_map(|config| config.crm_sources.iter().cloned()),
        );
        let _guard = RunGuard::acquire("pre_meeting_brief", &session)?;
        let (combined_cancel, forwarder) =
            combine_cancellation(&cancel, &database.shutdown_requested);
        let outcome = super::open_note::brief::prepare_brief_for_session(
            &handle,
            &ai,
            client.as_ref(),
            session.clone(),
            &crm_filter,
            start_ms,
            combined_cancel,
        )
        .await;
        if let Some(forwarder) = forwarder {
            forwarder.abort();
        }
        match outcome {
            Ok(BriefOutcome::Written) => {
                record_brief_outcome(
                    &database,
                    &active,
                    Some(&session),
                    "success",
                    "Prepared pre-meeting brief",
                    true,
                )
                .await;
                Ok(PreMeetingBriefRun::Written)
            }
            Ok(BriefOutcome::SkippedNonEmpty) => {
                record_brief_outcome(
                    &database,
                    &active,
                    Some(&session),
                    "success",
                    "Skipped: note already has content",
                    true,
                )
                .await;
                Ok(PreMeetingBriefRun::DoneNoOp)
            }
            Ok(BriefOutcome::SkippedNoContext | BriefOutcome::SkippedExpired) => {
                Ok(PreMeetingBriefRun::DoneNoOp)
            }
            Ok(BriefOutcome::SkippedRescheduled)
            | Err(ServiceError::Cancelled) => Ok(PreMeetingBriefRun::RetryLater),
            Err(error) => {
                record_brief_outcome(
                    &database,
                    &active,
                    Some(&session),
                    "error",
                    &error.to_string(),
                    false,
                )
                .await;
                Err(error)
            }
        }
    })
}

pub fn run_pre_meeting_briefs_for_event(
    runtime: &RuntimeHandle,
    ai: Arc<crate::meeting::ai::AiServices>,
    event_id: Arc<str>,
    viewer: Option<Arc<str>>,
    client: Option<AutomationClient>,
    minutes_until_start: i64,
    start_ms: Option<i64>,
    access: BriefAccess,
    cancel: CancellationToken,
) -> Result<Reply<PreMeetingBriefRun>> {
    let handle = runtime.clone();
    runtime.service(move |database| async move {
        let existing_session = {
            let event_id = event_id.clone();
            database
                .submit(move |services| async move {
                    super::calendar::find_event_session(&services.executor, &event_id).await
                })?
                .receive()
                .await?
        };
        let rows = database
            .submit(|services| async move {
                services
                    .executor
                    .execute(
                        "SELECT id, value_json FROM app_settings
                         WHERE id LIKE 'automation\\_%' ESCAPE '\\'
                            OR id IN ('intelligence_disabled', 'auto_pre_meeting_brief')"
                            .into(),
                        vec![],
                    )
                    .await
                    .map_err(failure)
            })?
            .receive()
            .await?;
        if starter_setting(&rows, "intelligence_disabled") == true {
            return Ok(PreMeetingBriefRun::DoneNoOp);
        }
        let mut active = if access.automations {
            collect_active_brief_configs(&rows, existing_session.as_ref())
        } else {
            Vec::new()
        };
        if access.auto && starter_setting(&rows, "auto_pre_meeting_brief") != false {
            active.push(BriefConfigEntry::auto());
        }
        if active.is_empty() {
            return Ok(PreMeetingBriefRun::DoneNoOp);
        }
        if !active
            .iter()
            .any(|config| minutes_until_start <= i64::from(config.lead_minutes))
        {
            return Ok(PreMeetingBriefRun::RetryLater);
        }

        let crm_filter = CrmSourceFilter::merge(
            active
                .iter()
                .flat_map(|config| config.crm_sources.iter().cloned()),
        );
        let guard_session = existing_session
            .clone()
            .unwrap_or_else(|| SessionId(format!("event:{event_id}").into()));
        let Some(_guard) = hold_pre_meeting_brief(&guard_session) else {
            return Ok(PreMeetingBriefRun::RetryLater);
        };
        let (combined_cancel, forwarder) =
            combine_cancellation(&cancel, &database.shutdown_requested);
        let auto_only = active
            .iter()
            .all(|config| matches!(config.source, BriefSource::Auto));
        let outcome = super::open_note::brief::prepare_brief_for_event(
            &handle,
            &ai,
            client.as_ref(),
            event_id,
            viewer,
            &crm_filter,
            start_ms,
            auto_only,
            combined_cancel,
        )
        .await;
        if let Some(forwarder) = forwarder {
            forwarder.abort();
        }
        match outcome {
            Ok((BriefOutcome::Written, session)) => {
                record_brief_outcome(
                    &database,
                    &active,
                    session.as_ref(),
                    "success",
                    "Prepared pre-meeting brief",
                    true,
                )
                .await;
                Ok(PreMeetingBriefRun::Written)
            }
            Ok((BriefOutcome::SkippedNonEmpty, session)) => {
                record_brief_outcome(
                    &database,
                    &active,
                    session.as_ref(),
                    "success",
                    "Skipped: note already has content",
                    true,
                )
                .await;
                Ok(PreMeetingBriefRun::DoneNoOp)
            }
            Ok((BriefOutcome::SkippedNoContext | BriefOutcome::SkippedExpired, _)) => {
                Ok(PreMeetingBriefRun::DoneNoOp)
            }
            Ok((BriefOutcome::SkippedRescheduled, _)) | Err(ServiceError::Cancelled) => {
                Ok(PreMeetingBriefRun::RetryLater)
            }
            Err(error) => {
                record_brief_outcome(
                    &database,
                    &active,
                    existing_session.as_ref(),
                    "error",
                    &error.to_string(),
                    false,
                )
                .await;
                Err(error)
            }
        }
    })
}

async fn record_starter_last_run(
    database: &Services,
    last_run_key: &'static str,
    status: &str,
    detail: String,
) -> Result<()> {
    let record = json!({
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "status": status,
        "detail": detail,
    });
    database
        .submit(move |services| async move {
            super::automations::set_settings(
                &services.executor,
                vec![(last_run_key, json!(record.to_string()))],
            )
            .await
        })?
        .receive()
        .await
}

fn starter_setting(rows: &[Value], key: &str) -> Value {
    rows.iter()
        .find(|row| row["id"] == key)
        .and_then(|row| serde_json::from_str(row["value_json"].as_str()?).ok())
        .unwrap_or(Value::Null)
}

fn nested(setting: Value) -> Value {
    setting
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .unwrap_or(Value::Null)
}

fn delivered(processed: &Value, session: &SessionId) -> bool {
    nested(processed.clone())
        .as_array()
        .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(&session.0)))
}

fn write_export(step: &Value, export: &MeetingExport) -> Result<String> {
    let directory = step["directory"]
        .as_str()
        .filter(|directory| !directory.trim().is_empty())
        .ok_or_else(|| failure("Choose an export directory"))?;
    let options = &step["options"];
    let include = |key| options[key].as_bool().unwrap_or(true);
    let mut filtered = export.clone();
    if !include("include_memo") {
        filtered.meeting.note = None;
    }
    if !include("include_summary") {
        filtered.meeting.summaries.clear();
    }
    if !include("include_transcript") {
        filtered.transcripts.clear();
    }
    if !include("include_action_items") {
        filtered.meeting.action_items.clear();
    }
    if filtered.meeting.note.is_none()
        && filtered.meeting.summaries.is_empty()
        && filtered.transcripts.is_empty()
        && filtered.meeting.action_items.is_empty()
    {
        return Err(failure("No selected content to export"));
    }
    let date = export
        .meeting
        .started_at
        .get(..10)
        .filter(|date| !date.is_empty())
        .unwrap_or_else(|| export.meeting.created_at.get(..10).unwrap_or(""));
    let title = if export.meeting.title.trim().is_empty() {
        "Untitled meeting"
    } else {
        export.meeting.title.trim()
    };
    let custom = options["filename"].as_str().unwrap_or("").trim();
    let stem = if custom.is_empty() {
        format!("{date} {title}")
    } else {
        custom
            .split("{title}")
            .map(|part| part.replace("{date}", date))
            .collect::<Vec<_>>()
            .join(title)
    };
    let stem = if stem.to_lowercase().ends_with(".md") {
        &stem[..stem.len() - 3]
    } else {
        &stem
    };
    let id = &export.meeting.id;
    let short_id = id.chars().take(8).collect::<String>();
    let short_id = include("include_id_suffix").then_some(short_id.as_str());
    let header = format!("# {title}\n\n- ID: `{id}`\n- Date:");
    let directory = PathBuf::from(directory);
    static EXPORTING: Mutex<()> = Mutex::new(());
    let _exporting = EXPORTING.lock().unwrap_or_else(PoisonError::into_inner);
    std::fs::create_dir_all(&directory).map_err(failure)?;
    let path = directory.join(markdown_file_name(stem, short_id));
    let legacy = short_id
        .is_none_or(|short_id| !short_id.contains(['/', '\\', ':']))
        .then(|| directory.join(legacy_markdown_file_name(stem, short_id)))
        .filter(|legacy| *legacy != path)
        .and_then(|legacy| Some((export_permissions(&legacy, id, &header)?, legacy)));
    let exists = if legacy.is_some() {
        match std::fs::symlink_metadata(&path) {
            Ok(_) => {
                return Err(failure(
                    "Both the old and the new export filename exist; remove one",
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(failure(error)),
        }
    } else {
        match std::fs::read_to_string(&path) {
            Ok(content) if is_export_of(&content, id) => true,
            Ok(_) => return Err(failure("Export filename belongs to another file")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(failure(error)),
        }
    };
    let mut temporary = tempfile::Builder::new()
        .prefix(".anlg-export-")
        .tempfile_in(&directory)
        .map_err(failure)?;
    temporary
        .write_all(format!("{}\n", filtered.to_markdown()).as_bytes())
        .map_err(failure)?;
    temporary.as_file().sync_all().map_err(failure)?;
    let permissions = if exists {
        Some(std::fs::metadata(&path).map_err(failure)?.permissions())
    } else {
        legacy.as_ref().map(|(permissions, _)| permissions.clone())
    };
    if let Some(permissions) = permissions {
        temporary
            .as_file()
            .set_permissions(permissions)
            .map_err(failure)?;
    }
    if exists {
        temporary.persist(&path).map_err(failure)?;
    } else {
        temporary.persist_noclobber(&path).map_err(failure)?;
    }
    if let Some((_, legacy)) = legacy {
        remove_legacy_export(&directory, &legacy, id, &header)?;
    }
    Ok(path.to_string_lossy().into_owned())
}

fn is_export_of(content: &str, id: &str) -> bool {
    let marker = format!("- ID: `{id}`");
    let mut lines = content.lines();
    lines.find(|line| line.starts_with("- ID: `")) == Some(marker.as_str())
        && lines
            .next()
            .is_some_and(|line| line.starts_with("- Date: "))
}

fn export_permissions(path: &Path, id: &str, header: &str) -> Option<std::fs::Permissions> {
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut content = String::new();
    file.read_to_string(&mut content).ok()?;
    let comment = format!("<!-- anarlog:legacy-markdown-export {id:?} -->\n\n");
    let date = content
        .strip_prefix(comment.as_str())
        .unwrap_or(&content)
        .strip_prefix(header)?;
    if !(date.is_empty() || date.starts_with([' ', '\n'])) {
        return None;
    }
    Some(file.metadata().ok()?.permissions())
}

fn remove_legacy_export(directory: &Path, legacy: &Path, id: &str, header: &str) -> Result<()> {
    let (_, claimed) = tempfile::Builder::new()
        .prefix(".anlg-export-")
        .tempfile_in(directory)
        .and_then(|file| file.keep().map_err(|error| error.error))
        .map_err(failure)?;
    if let Err(error) = std::fs::rename(legacy, &claimed) {
        let _ = std::fs::remove_file(&claimed);
        return match error.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(failure(error)),
        };
    }
    if export_permissions(&claimed, id, header).is_some() {
        return std::fs::remove_file(&claimed).map_err(failure);
    }
    std::fs::hard_link(&claimed, legacy)
        .and_then(|()| std::fs::remove_file(&claimed))
        .map_err(|error| failure(format!("Kept {} aside: {error}", claimed.display())))
}

fn markdown_file_name(stem: &str, short_id: Option<&str>) -> String {
    let mut safe = sanitize_file_name(stem, "Untitled meeting");
    while safe.len() > 180 {
        safe.pop();
    }
    let mut safe = sanitize_file_name(safe.trim_start_matches([' ', '.']), "Untitled meeting");
    if is_windows_device_name(&safe) {
        safe.insert(0, '_');
    }
    match short_id {
        Some(short_id) => format!("{safe} ({}).md", sanitize_file_name(short_id, "_")),
        None => format!("{safe}.md"),
    }
}

fn legacy_markdown_file_name(stem: &str, short_id: Option<&str>) -> String {
    let mut safe = stem
        .chars()
        .map(|ch| {
            if ch.is_control() || "<>:\"/\\|?*".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect::<String>();
    while safe.len() > 180 {
        safe.pop();
    }
    safe = safe.trim_matches([' ', '.']).to_owned();
    if safe.is_empty() {
        safe = "Untitled meeting".into();
    }
    if is_windows_device_name(&safe) {
        safe.insert(0, '_');
    }
    match short_id {
        Some(short_id) => format!("{safe} [{short_id}].md"),
        None => format!("{safe}.md"),
    }
}

fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_briefs_follow_the_buttons_model_gate_and_their_own_switch() {
        let access = |settings: Value, pro: bool| brief_access(|key| settings[key].clone(), pro);
        let byok = json!({"current_llm_provider": "openai", "current_llm_model": "gpt-5"});
        let hosted = json!({"current_llm_provider": "anarlog", "current_llm_model": "auto"});

        assert_eq!(
            access(byok.clone(), false),
            BriefAccess {
                auto: true,
                automations: false
            }
        );
        assert_eq!(
            access(byok.clone(), true),
            BriefAccess {
                auto: true,
                automations: true
            }
        );
        assert!(!access(hosted.clone(), false).auto);
        assert!(access(hosted, true).auto);

        let mut off = byok.clone();
        off["auto_pre_meeting_brief"] = json!(false);
        assert_eq!(
            access(off, true),
            BriefAccess {
                auto: false,
                automations: true
            }
        );
        for blocked in [
            json!({"current_llm_provider": "openai", "current_llm_model": "gpt-5", "intelligence_disabled": true}),
            json!({"current_llm_provider": "openai", "current_llm_model": ""}),
            json!({"current_llm_provider": "", "current_llm_model": "gpt-5"}),
        ] {
            assert_eq!(
                access(blocked.clone(), true),
                BriefAccess {
                    auto: false,
                    automations: false
                },
                "{blocked}"
            );
        }
    }

    #[test]
    fn automation_client_accepts_https_and_local_network_http_only() {
        for allowed in [
            "https://api.anarlog.so",
            "http://localhost:8787",
            "http://127.0.0.1:8787",
            "http://[::1]:8787",
            "http://192.168.1.2:8787",
            "http://10.0.0.5:8787",
            "http://172.16.4.2:8787",
            "http://169.254.10.20:8787",
            "http://100.100.1.1:8787",
            "http://studio.local:8787",
            "http://[fd00::2]:8787",
            "http://[fe80::1]:8787",
            "http://[::ffff:192.168.1.2]:8787",
        ] {
            assert!(
                AutomationClient::new(allowed, "tok".into()).is_ok(),
                "expected allowed automation base URL: {allowed}"
            );
        }
        for rejected in [
            "http://api.anarlog.so",
            "http://8.8.8.8:8787",
            "http://172.32.0.1:8787",
            "http://[2606:4700::1111]:8787",
            "ftp://localhost:8787",
            "https://user:pass@api.anarlog.so",
        ] {
            assert!(
                AutomationClient::new(rejected, "tok".into()).is_err(),
                "expected rejected automation base URL: {rejected}"
            );
        }
    }

    #[test]
    fn ledger_transitions_reserve_once_release_on_request_and_keep_order_on_record() {
        let note = SessionId("note".into());
        let ids = |ids: &[&str]| ids.iter().map(|id| json!(id)).collect::<Vec<_>>();
        let older: Vec<String> = (0..50).map(|n| format!("older-{n}")).collect();
        let older: Vec<&str> = older.iter().map(String::as_str).collect();
        let capped: Vec<&str> = older[1..].iter().copied().chain(["note"]).collect();
        let record = || RunEvent::Record("success", "done".into());
        for (row, (from, event, outcome, to)) in [
            (
                ids(&[]),
                RunEvent::Reserve(None),
                Some(true),
                ids(&["note"]),
            ),
            (
                ids(&["other"]),
                RunEvent::Reserve(Some(("running", "started".into()))),
                Some(true),
                ids(&["other", "note"]),
            ),
            (
                ids(&["note"]),
                RunEvent::Reserve(None),
                None,
                ids(&["note"]),
            ),
            (
                ids(&["note"]),
                RunEvent::Reserve(Some(("running", "started".into()))),
                None,
                ids(&["note"]),
            ),
            (
                ids(&older),
                RunEvent::Reserve(None),
                Some(true),
                ids(&capped),
            ),
            (
                ids(&["note", "other"]),
                record(),
                Some(false),
                ids(&["note", "other"]),
            ),
            (ids(&["other"]), record(), Some(false), ids(&["other"])),
            (
                ids(&["other", "note"]),
                RunEvent::Release,
                Some(true),
                ids(&["other"]),
            ),
            (
                ids(&["note", "other", "note"]),
                RunEvent::Release,
                Some(true),
                ids(&["other"]),
            ),
            (
                ids(&["other"]),
                RunEvent::Release,
                Some(false),
                ids(&["other"]),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut ids = from;
            assert_eq!(transition(&mut ids, &note, &event), outcome, "row {row}");
            assert_eq!(ids, to, "row {row}");
        }
    }

    const NOTE_ID: &str = "0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";

    fn note(id: &str, title: &str) -> MeetingExport {
        serde_json::from_value(json!({
            "id": id,
            "title": title,
            "kind": "meeting",
            "status": "completed",
            "created_at": "2026-12-08T09:00:00Z",
            "updated_at": "2026-12-08T09:30:00Z",
            "started_at": "2026-12-08T09:00:00Z",
            "ended_at": "2026-12-08T09:30:00Z",
            "timezone": "UTC",
            "language": "en",
            "series_id": "",
            "note": {
                "id": "memo",
                "kind": "memo",
                "template_id": "",
                "title": "",
                "markdown": "Agenda",
                "sort_order": 0,
                "created_at": "",
                "updated_at": "",
            },
            "summaries": [],
            "participants": [],
            "action_items": [],
            "transcripts": [],
        }))
        .unwrap()
    }

    fn file_names(directory: &std::path::Path) -> Vec<String> {
        let mut names = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn markdown_export_file_names_keep_obsidian_wikilinks_working() {
        let directory = tempfile::tempdir().unwrap();
        let long = format!("{}\u{85}z", "a".repeat(178));
        let long_name = format!("{}_z.md", "a".repeat(178));
        for (title, options, expected) in [
            (
                "Weekly sync",
                json!(null),
                "2026-12-08 Weekly sync (0193a1b2).md",
            ),
            (
                "a[b]c#d^e|f/g\\h:i*j?k\"l<m>n\u{7}o",
                json!({"filename": "{title}", "include_id_suffix": false}),
                "a_b_c_d_e_f_g_h_i_j_k_l_m_n_o.md",
            ),
            (
                "Q4 plan — 日本 (draft) v1.2",
                json!({"include_id_suffix": false}),
                "2026-12-08 Q4 plan — 日本 (draft) v1.2.md",
            ),
            (
                "Retro",
                json!({"filename": "{date}-{title}.MD", "include_id_suffix": false}),
                "2026-12-08-Retro.md",
            ),
            (
                "Retro [ ]. ",
                json!({"filename": "{title}", "include_id_suffix": false}),
                "Retro _ _.md",
            ),
            (
                "...",
                json!({"filename": "{title}", "include_id_suffix": false}),
                "Untitled meeting.md",
            ),
            (
                long.as_str(),
                json!({"filename": "{title}", "include_id_suffix": false}),
                long_name.as_str(),
            ),
        ] {
            let step = json!({"type": "markdown_export", "directory": directory.path(), "options": options});
            let path = write_export(&step, &note(NOTE_ID, title)).unwrap();
            assert_eq!(Path::new(&path).file_name().unwrap(), expected, "{title}");
        }
        let step = json!({"type": "markdown_export", "directory": directory.path()});
        let path = write_export(&step, &note("ref#20/6-import", "Weekly sync")).unwrap();
        assert_eq!(
            Path::new(&path).file_name().unwrap(),
            "2026-12-08 Weekly sync (ref_20_6).md"
        );
    }

    #[test]
    fn markdown_export_replaces_its_bracketed_file_and_never_another_file() {
        let directory = tempfile::tempdir().unwrap();
        let step = json!({"type": "markdown_export", "directory": directory.path()});
        let export = note(NOTE_ID, "Weekly sync");
        let legacy = directory
            .path()
            .join("2026-12-08 Weekly sync [0193a1b2].md");
        let current = directory
            .path()
            .join("2026-12-08 Weekly sync (0193a1b2).md");
        std::fs::write(&legacy, format!("{}\n\nEdited\n", export.to_markdown())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&legacy, std::fs::Permissions::from_mode(0o640)).unwrap();
        }
        write_export(&step, &export).unwrap();
        assert_eq!(
            file_names(directory.path()),
            ["2026-12-08 Weekly sync (0193a1b2).md"]
        );
        assert_eq!(
            std::fs::read_to_string(&current).unwrap(),
            format!("{}\n", export.to_markdown())
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&current).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o640);
        }

        let quoted =
            format!("# Weekly sync\nQuoted from it:\n\n- ID: `{NOTE_ID}`\n- Date: 2026-12-08\n");
        std::fs::write(&legacy, &quoted).unwrap();
        write_export(&step, &export).unwrap();
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), quoted);
        let header = format!("# Weekly sync\n\n- ID: `{NOTE_ID}`\n- Date:");
        remove_legacy_export(directory.path(), &legacy, NOTE_ID, &header).unwrap();
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), quoted);
        assert!(
            file_names(directory.path())
                .iter()
                .all(|name| !name.starts_with(".anlg-export-"))
        );
        #[cfg(unix)]
        {
            std::fs::remove_file(&legacy).unwrap();
            std::os::unix::fs::symlink(&current, &legacy).unwrap();
            write_export(&step, &export).unwrap();
            assert!(legacy.symlink_metadata().unwrap().is_symlink());
        }

        let imported = note("ref#2026-import", "Weekly\nsync");
        let old = directory
            .path()
            .join("2026-12-08 Weekly_sync [ref#2026].md");
        std::fs::write(
            &old,
            format!(
                "<!-- anarlog:legacy-markdown-export \"ref#2026-import\" -->\n\n{}\n",
                imported.to_markdown()
            ),
        )
        .unwrap();
        let path = write_export(&step, &imported).unwrap();
        assert!(!old.exists());
        assert_eq!(
            Path::new(&path).file_name().unwrap(),
            "2026-12-08 Weekly_sync (ref_2026).md"
        );

        let step = json!({
            "type": "markdown_export",
            "directory": directory.path(),
            "options": {"include_id_suffix": false},
        });
        let old = directory.path().join("2026-12-08 Plan #1.md");
        let new = directory.path().join("2026-12-08 Plan _1.md");
        let plan = note(NOTE_ID, "Plan #1");
        std::fs::write(&old, format!("{}\n", plan.to_markdown())).unwrap();
        std::fs::write(&new, &quoted).unwrap();
        assert!(write_export(&step, &plan).is_err());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), quoted);
        assert!(old.exists());

        let first = write_export(&step, &note(NOTE_ID, "Plan [draft]")).unwrap();
        let other = note("0193ffff-0000-7000-8000-000000000000", "Plan _draft_");
        let error = write_export(&step, &other).unwrap_err().to_string();
        assert!(error.contains("belongs to another file"), "{error}");
        assert!(
            std::fs::read_to_string(first)
                .unwrap()
                .contains(&format!("- ID: `{NOTE_ID}`"))
        );
    }
}
