pub mod assets;
pub mod view;

use std::{collections::HashMap, sync::Arc};

use anlg_db_execute::DbExecutor;
use desktop_runtime::{Reply, Result, RuntimeHandle, ServiceError};
use serde_json::{Value, json};
use uuid::Uuid;

use super::mutations::{NOW, decode_json_text, failure, statement, transaction};

pub const WORKFLOWS: &str = "automation_workflows";
pub const DRAFT_TEMPLATE: &str = "automation_draft_template";
const MAX_WORKFLOWS: usize = 100;

pub const SETTINGS_SQL: &str = "SELECT id, value_json FROM app_settings WHERE id IN (
    'automation_workflows', 'automation_draft_template',
    'automation_markdown_export_enabled', 'automation_markdown_export_directory',
    'automation_markdown_export_last_run',
    'automation_pre_meeting_brief_enabled', 'automation_pre_meeting_brief_config',
    'automation_pre_meeting_brief_last_run')";

pub const CHATS_SQL: &str = "SELECT g.id, g.title, g.created_at FROM chat_groups AS g
    WHERE g.deleted_at IS NULL AND EXISTS (SELECT 1 FROM chat_messages AS m
        WHERE m.chat_group_id = g.id AND m.deleted_at IS NULL
        AND CASE WHEN json_valid(m.metadata_json)
            THEN json_extract(m.metadata_json, '$.chatScope') ELSE NULL END = 'automations')
    ORDER BY g.created_at DESC, g.id DESC";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trigger {
    BeforeMeeting,
    NoteEnhanced,
    MeetingCompleted,
}

impl Trigger {
    pub fn key(self) -> &'static str {
        match self {
            Self::BeforeMeeting => "before_meeting",
            Self::NoteEnhanced => "note_enhanced",
            Self::MeetingCompleted => "meeting_completed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BeforeMeeting => "Before a meeting starts",
            Self::NoteEnhanced => "After the meeting summary is ready",
            Self::MeetingCompleted => "After the meeting ends",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarkdownOptions {
    pub memo: bool,
    pub summary: bool,
    pub transcript: bool,
    pub action_items: bool,
    pub filename: String,
    pub id_suffix: bool,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            memo: true,
            summary: true,
            transcript: true,
            action_items: true,
            filename: String::new(),
            id_suffix: true,
        }
    }
}

impl MarkdownOptions {
    fn parse(value: &Value) -> Self {
        let flag = |key: &str, default| value[key].as_bool().unwrap_or(default);
        Self {
            memo: flag("include_memo", true),
            summary: flag("include_summary", true),
            transcript: flag("include_transcript", true),
            action_items: flag("include_action_items", true),
            filename: value["filename"].as_str().unwrap_or_default().into(),
            id_suffix: flag("include_id_suffix", true),
        }
    }

    fn to_value(&self) -> Value {
        json!({
            "include_memo": self.memo,
            "include_summary": self.summary,
            "include_transcript": self.transcript,
            "include_action_items": self.action_items,
            "filename": self.filename,
            "include_id_suffix": self.id_suffix,
        })
    }

    pub fn has_content(&self) -> bool {
        self.memo || self.summary || self.transcript || self.action_items
    }
}

pub const DEFAULT_BRIEF_LEAD_MINUTES: u32 = 15;
pub const BRIEF_LEAD_OPTIONS: [u32; 3] = [5, 15, 30];

pub const CRM_PROVIDERS: [(&str, &str); 5] = [
    ("hubspot", "HubSpot"),
    ("attio", "Attio"),
    ("salesforce", "Salesforce"),
    ("pipedrive", "Pipedrive"),
    ("close", "Close"),
];

pub fn parse_brief_config(raw: &str) -> (u32, Option<String>) {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return (DEFAULT_BRIEF_LEAD_MINUTES, None);
    };
    brief_config_from_value(&value)
}

pub fn encode_brief_config(lead_minutes: u32, crm_provider: Option<&str>) -> String {
    let mut value = json!({ "leadMinutes": lead_minutes });
    if let Some(provider) = crm_provider.map(str::trim).filter(|p| !p.is_empty()) {
        value["crmProvider"] = json!(provider);
    }
    value.to_string()
}

fn brief_config_from_value(value: &Value) -> (u32, Option<String>) {
    let lead_minutes = value["leadMinutes"]
        .as_u64()
        .and_then(|minutes| u32::try_from(minutes).ok())
        .filter(|minutes| (1..=120).contains(minutes))
        .unwrap_or(DEFAULT_BRIEF_LEAD_MINUTES);
    let crm_provider = value["crmProvider"]
        .as_str()
        .map(str::trim)
        .filter(|provider| {
            *provider == "none" || CRM_PROVIDERS.iter().any(|(id, _)| id == provider)
        })
        .map(str::to_owned);
    (lead_minutes, crm_provider)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepType {
    PreMeetingBrief,
    Markdown,
}

impl StepType {
    pub const ALL: [Self; 2] = [Self::PreMeetingBrief, Self::Markdown];

    fn key(self) -> &'static str {
        match self {
            Self::PreMeetingBrief => "pre_meeting_brief",
            Self::Markdown => "markdown_export",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PreMeetingBrief => "Prepare a pre-meeting brief",
            Self::Markdown => "Export the meeting as Markdown",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::PreMeetingBrief => "Pre-meeting brief",
            Self::Markdown => "Markdown export",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Step {
    Brief {
        id: Arc<str>,
        lead_minutes: u32,
        crm_provider: Option<String>,
    },
    Markdown {
        id: Arc<str>,
        directory: String,
        options: Option<MarkdownOptions>,
    },
}

impl Step {
    pub fn new(kind: StepType) -> Self {
        let id: Arc<str> = Uuid::new_v4().to_string().into();
        match kind {
            StepType::PreMeetingBrief => Self::Brief {
                id,
                lead_minutes: DEFAULT_BRIEF_LEAD_MINUTES,
                crm_provider: None,
            },
            StepType::Markdown => Self::Markdown {
                id,
                directory: String::new(),
                options: Some(MarkdownOptions::default()),
            },
        }
    }

    pub fn id(&self) -> &Arc<str> {
        match self {
            Self::Brief { id, .. } | Self::Markdown { id, .. } => id,
        }
    }

    pub fn kind(&self) -> StepType {
        match self {
            Self::Brief { .. } => StepType::PreMeetingBrief,
            Self::Markdown { .. } => StepType::Markdown,
        }
    }

    fn parse(value: &Value) -> Option<Self> {
        let id: Arc<str> = value["id"].as_str()?.into();
        Some(match StepType::from_key(value["type"].as_str()?)? {
            StepType::PreMeetingBrief => {
                let (lead_minutes, crm_provider) = brief_config_from_value(value);
                Self::Brief {
                    id,
                    lead_minutes,
                    crm_provider,
                }
            }
            StepType::Markdown => Self::Markdown {
                id,
                directory: value["directory"].as_str().unwrap_or_default().into(),
                options: (!value["options"].is_null())
                    .then(|| MarkdownOptions::parse(&value["options"])),
            },
        })
    }

    fn to_value(&self) -> Value {
        match self {
            Self::Brief {
                id,
                lead_minutes,
                crm_provider,
            } => {
                let mut value = json!({
                    "id": id,
                    "type": StepType::PreMeetingBrief.key(),
                    "leadMinutes": lead_minutes,
                });
                if let Some(provider) = crm_provider.as_deref().filter(|p| !p.is_empty()) {
                    value["crmProvider"] = json!(provider);
                }
                value
            }
            Self::Markdown {
                id,
                directory,
                options,
            } => {
                let mut value =
                    json!({"id": id, "type": "markdown_export", "directory": directory});
                if let Some(options) = options {
                    value["options"] = options.to_value();
                }
                value
            }
        }
    }

    pub fn ready(&self) -> bool {
        match self {
            Self::Brief { lead_minutes, .. } => (1..=120).contains(lead_minutes),
            Self::Markdown {
                directory, options, ..
            } => {
                !directory.trim().is_empty()
                    && options.as_ref().is_none_or(MarkdownOptions::has_content)
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunRecord {
    pub at: Arc<str>,
    pub success: bool,
    pub detail: Arc<str>,
}

impl RunRecord {
    fn parse(value: &Value) -> Option<Self> {
        let success = match value["status"].as_str()? {
            "success" => true,
            "error" => false,
            _ => return None,
        };
        Some(Self {
            at: value["at"].as_str()?.into(),
            success,
            detail: value["detail"].as_str()?.into(),
        })
    }

    pub fn parse_stored(raw: &str) -> Option<Self> {
        Self::parse(&serde_json::from_str(raw).ok()?)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Workflow {
    pub id: Arc<str>,
    pub title: String,
    pub enabled: bool,
    pub trigger: Trigger,
    pub steps: Vec<Step>,
    pub last_run: Option<RunRecord>,
    pub chat_group_id: Option<Arc<str>>,
}

impl Workflow {
    pub fn empty(id: Option<Arc<str>>, chat_group_id: Option<Arc<str>>, title: &str) -> Self {
        Self {
            id: id.unwrap_or_else(|| Uuid::new_v4().to_string().into()),
            title: title.into(),
            enabled: false,
            trigger: Trigger::NoteEnhanced,
            steps: Vec::new(),
            last_run: None,
            chat_group_id,
        }
    }

    fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            id: value["id"].as_str()?.into(),
            title: value["title"]
                .as_str()
                .unwrap_or("Untitled automation")
                .into(),
            enabled: value["enabled"] == true,
            trigger: match value["trigger"].as_str() {
                Some("before_meeting") => Trigger::BeforeMeeting,
                Some("meeting_completed") => Trigger::MeetingCompleted,
                _ => Trigger::NoteEnhanced,
            },
            steps: value["steps"]
                .as_array()
                .map(|steps| steps.iter().filter_map(Step::parse).collect())
                .unwrap_or_default(),
            last_run: RunRecord::parse(&value["lastRun"]),
            chat_group_id: value["chatGroupId"].as_str().map(Arc::from),
        })
    }

    fn merge_into(&self, stored: Option<&Value>) -> Value {
        let mut value = stored
            .cloned()
            .unwrap_or_else(|| json!({"lastRun": null, "processedSessionIds": []}));
        value["id"] = json!(self.id);
        value["title"] = json!(self.title);
        value["enabled"] = json!(self.enabled && self.ready());
        value["trigger"] = json!(self.trigger.key());
        value["steps"] = Value::Array(self.steps.iter().map(Step::to_value).collect());
        value["chatGroupId"] = json!(self.chat_group_id);
        value
    }

    pub fn ready(&self) -> bool {
        !self.steps.is_empty()
            && self.steps.iter().all(Step::ready)
            && (self.trigger == Trigger::BeforeMeeting
                || !self
                    .steps
                    .iter()
                    .any(|step| step.kind() == StepType::PreMeetingBrief))
            && (self.trigger != Trigger::BeforeMeeting
                || self
                    .steps
                    .iter()
                    .all(|step| step.kind() == StepType::PreMeetingBrief))
    }

    pub fn display_title(&self) -> &str {
        match self.title.trim() {
            "" => "Untitled automation",
            title => title,
        }
    }

    pub fn localized_display_title(&self, cx: &gpui::App) -> &str {
        match self.title.trim() {
            "" => crate::i18n::t("Untitled automation", cx),
            title => title,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepKind {
    Trigger,
    Ai,
    Action,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StarterId {
    PreMeetingBrief,
    MarkdownExport,
}

impl StarterId {
    fn key(self) -> &'static str {
        match self {
            Self::PreMeetingBrief => "pre-meeting-brief",
            Self::MarkdownExport => "markdown-export",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        STARTERS
            .iter()
            .map(|starter| starter.id)
            .find(|id| id.key() == key)
    }

    pub fn keys(self) -> [&'static str; 3] {
        match self {
            Self::PreMeetingBrief => [
                "automation_pre_meeting_brief_enabled",
                "automation_pre_meeting_brief_config",
                "automation_pre_meeting_brief_last_run",
            ],
            Self::MarkdownExport => [
                "automation_markdown_export_enabled",
                "automation_markdown_export_directory",
                "automation_markdown_export_last_run",
            ],
        }
    }
}

pub struct Starter {
    pub id: StarterId,
    pub title: &'static str,
    pub description: &'static str,
    pub steps: [(StepKind, &'static str, &'static str); 3],
    pub preview: &'static str,
}

pub const STARTERS: [Starter; 2] = [
    Starter {
        id: StarterId::PreMeetingBrief,
        title: "Prepare pre-meeting briefs",
        description: "Generate a brief from past notes before calendar meetings start.",
        steps: [
            (
                StepKind::Trigger,
                "Before meeting starts",
                "Runs automatically ahead of upcoming calendar meetings with attendees.",
            ),
            (
                StepKind::Ai,
                "Combine past notes",
                "Pull related past notes with the people you are about to meet.",
            ),
            (
                StepKind::Action,
                "Write to empty note",
                "Save the brief into the upcoming meeting's empty note before you join.",
            ),
        ],
        preview: "A concise pre-meeting brief saved in the upcoming meeting's empty note.",
    },
    Starter {
        id: StarterId::MarkdownExport,
        title: "Export every meeting as Markdown",
        description: "Save completed meetings as local Markdown files.",
        steps: [
            (
                StepKind::Trigger,
                "Meeting ends",
                "Wait until the transcript and note are complete.",
            ),
            (
                StepKind::Action,
                "Render canonical Markdown",
                "Combine metadata, summary, notes, and transcript.",
            ),
            (
                StepKind::Action,
                "Write to a folder",
                "Use a stable filename in the configured export directory.",
            ),
        ],
        preview: "A Markdown file with the note, summary, and transcript.",
    },
];

pub fn starter(id: StarterId) -> &'static Starter {
    STARTERS
        .iter()
        .find(|starter| starter.id == id)
        .expect("every starter id has a starter")
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChatAutomation {
    pub id: Arc<str>,
    pub title: Arc<str>,
    pub created_at: Arc<str>,
}

pub fn decode_chats(rows: &[Value]) -> Vec<ChatAutomation> {
    rows.iter()
        .filter_map(|row| {
            Some(ChatAutomation {
                id: row["id"].as_str()?.into(),
                title: row["title"].as_str().unwrap_or_default().into(),
                created_at: row["created_at"].as_str().unwrap_or_default().into(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    values: HashMap<String, Value>,
    pub workflows: Vec<Workflow>,
}

impl Settings {
    pub fn decode(rows: &[Value]) -> Self {
        let values: HashMap<String, Value> = rows
            .iter()
            .filter_map(|row| {
                let value = serde_json::from_str(row["value_json"].as_str()?).ok()?;
                Some((row["id"].as_str()?.to_owned(), value))
            })
            .collect();
        let workflows = values
            .get(WORKFLOWS)
            .and_then(Value::as_str)
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|list| list.as_array().cloned())
            .map(|list| list.iter().filter_map(Workflow::parse).collect())
            .unwrap_or_default();
        Self { values, workflows }
    }

    pub fn flag(&self, key: &str) -> bool {
        self.values.get(key) == Some(&Value::Bool(true))
    }

    pub fn text(&self, key: &str) -> &str {
        self.values
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn draft_template(&self) -> Option<StarterId> {
        StarterId::parse(self.text(DRAFT_TEMPLATE))
    }

    pub fn workflow(&self, id: &str) -> Option<&Workflow> {
        self.workflows
            .iter()
            .find(|workflow| workflow.id.as_ref() == id)
    }

    pub fn starter_enabled(&self, id: StarterId) -> bool {
        let [enabled, ..] = id.keys();
        self.flag(enabled)
    }

    pub fn brief_starter_config(&self) -> (u32, Option<String>) {
        parse_brief_config(self.text("automation_pre_meeting_brief_config"))
    }

    pub(super) fn set_setting_value(&mut self, key: &str, value: Value) {
        self.values.insert(key.to_owned(), value);
    }

    pub fn starter_ready(&self, id: StarterId) -> bool {
        match id {
            StarterId::PreMeetingBrief => true,
            StarterId::MarkdownExport => {
                let [_, directory, _] = id.keys();
                !self.text(directory).trim().is_empty()
            }
        }
    }

    pub fn starter_last_run(&self, id: StarterId) -> Option<RunRecord> {
        let [_, _, last_run] = id.keys();
        RunRecord::parse_stored(self.text(last_run))
    }
}

pub async fn stored_workflow(executor: &DbExecutor, id: &str) -> Result<Option<Value>> {
    let (_, list) = stored_workflows(executor).await?;
    Ok(list.into_iter().find(|workflow| workflow["id"] == id))
}

pub fn clear_shared_state(workflow: &mut Value) {
    for step in workflow["steps"].as_array_mut().into_iter().flatten() {
        match step["type"].as_str() {
            Some("google_drive_export") => {
                step["connectionId"] = json!("");
                step["target"] = Value::Null;
            }
            Some("markdown_export") => step["directory"] = json!(""),
            Some("pre_meeting_brief") => {}
            _ => step["target"] = Value::Null,
        }
    }
    workflow["enabled"] = json!(false);
    workflow["lastRun"] = Value::Null;
    workflow["processedSessionIds"] = json!([]);
    workflow["driveExports"] = json!([]);
    workflow["chatGroupId"] = Value::Null;
}

pub async fn import_shared(executor: &DbExecutor, workflow: &Value) -> Result<Arc<str>> {
    if Workflow::parse(workflow).is_none() {
        return Err(failure("This shared automation is invalid"));
    }
    let id: Arc<str> = Uuid::new_v4().to_string().into();
    let mut copy = workflow.clone();
    copy["id"] = json!(id);
    clear_shared_state(&mut copy);
    mutate_workflows(executor, |list| {
        list.insert(0, copy.clone());
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn stored_workflows(executor: &DbExecutor) -> Result<(Option<String>, Vec<Value>)> {
    let rows = executor
        .execute(
            "SELECT value_json FROM app_settings WHERE id='automation_workflows'".into(),
            vec![],
        )
        .await
        .map_err(failure)?;
    let raw = rows
        .first()
        .and_then(|row| row["value_json"].as_str())
        .map(str::to_owned);
    let list = match raw.as_deref() {
        None => Vec::new(),
        Some(raw) => decode_json_text(raw)?
            .as_array()
            .cloned()
            .ok_or_else(|| failure("Invalid automation workflow storage"))?,
    };
    Ok((raw, list))
}

async fn mutate_workflows(
    executor: &DbExecutor,
    mut update: impl FnMut(&mut Vec<Value>) -> Result<()>,
) -> Result<()> {
    for _ in 0..3 {
        let (raw, mut list) = stored_workflows(executor).await?;
        update(&mut list)?;
        if list.len() > MAX_WORKFLOWS {
            return Err(failure("Automations are limited to 100 workflows"));
        }
        let encoded = json!(serde_json::to_string(&list).map_err(failure)?).to_string();
        let write = match &raw {
            Some(raw) => statement(
                format!("UPDATE app_settings SET value_json=?,updated_at={NOW} WHERE id='automation_workflows' AND value_json=?"),
                vec![json!(encoded), json!(raw)],
                Some(1),
            ),
            None => statement(
                "INSERT INTO app_settings(id,value_json) SELECT 'automation_workflows',? WHERE NOT EXISTS(SELECT 1 FROM app_settings WHERE id='automation_workflows')".into(),
                vec![json!(encoded)],
                Some(1),
            ),
        };
        match transaction(executor, vec![write]).await {
            Err(ServiceError::Conflict) => continue,
            result => return result,
        }
    }
    Err(ServiceError::Conflict)
}

pub(super) async fn set_settings(
    executor: &DbExecutor,
    values: Vec<(&'static str, Value)>,
) -> Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    transaction(
        executor,
        values
            .into_iter()
            .map(|(key, value)| {
                statement(
                    format!("INSERT INTO app_settings(id,value_json) VALUES (?,?) ON CONFLICT(id) DO UPDATE SET value_json=excluded.value_json,updated_at={NOW}"),
                    vec![json!(key), json!(value.to_string())],
                    Some(1),
                )
            })
            .collect(),
    )
    .await
}

pub fn save(runtime: &RuntimeHandle, workflow: Workflow) -> Result<Reply<()>> {
    runtime.submit(move |services| async move {
        mutate_workflows(&services.executor, |list| {
            match list
                .iter_mut()
                .find(|item| item["id"] == workflow.id.as_ref())
            {
                Some(item) => *item = workflow.merge_into(Some(item)),
                None => list.insert(0, workflow.merge_into(None)),
            }
            Ok(())
        })
        .await
    })
}

pub fn ensure(runtime: &RuntimeHandle, workflow: Workflow) -> Result<Reply<()>> {
    runtime.submit(move |services| async move {
        mutate_workflows(&services.executor, |list| {
            let exists = list.iter().any(|item| {
                item["id"] == workflow.id.as_ref()
                    || workflow
                        .chat_group_id
                        .as_ref()
                        .is_some_and(|group| item["chatGroupId"] == group.as_ref())
            });
            if !exists {
                list.insert(0, workflow.merge_into(None));
            }
            Ok(())
        })
        .await
    })
}

pub fn delete(
    runtime: &RuntimeHandle,
    workflow_id: Option<Arc<str>>,
    chat_group_id: Option<Arc<str>>,
) -> Result<Reply<()>> {
    runtime.submit(move |services| async move {
        let mut group = chat_group_id.clone();
        mutate_workflows(&services.executor, |list| {
            if let Some(id) = &workflow_id
                && group.is_none()
                && let Some(item) = list.iter().find(|item| item["id"] == id.as_ref())
            {
                group = item["chatGroupId"].as_str().map(Arc::from);
            }
            list.retain(|item| {
                workflow_id.as_ref().is_none_or(|id| item["id"] != id.as_ref())
                    && chat_group_id
                        .as_ref()
                        .is_none_or(|group| item["chatGroupId"] != group.as_ref())
            });
            Ok(())
        })
        .await?;
        let Some(group) = group else { return Ok(()) };
        transaction(
            &services.executor,
            vec![
                statement(
                    format!("UPDATE chat_groups SET deleted_at={NOW},updated_at={NOW} WHERE id=? AND deleted_at IS NULL"),
                    vec![json!(group)],
                    None,
                ),
                statement(
                    format!("UPDATE chat_messages SET deleted_at={NOW},updated_at={NOW} WHERE chat_group_id=? AND deleted_at IS NULL"),
                    vec![json!(group)],
                    None,
                ),
            ],
        )
        .await
    })
}

#[derive(Clone, Debug)]
pub enum StarterCommand {
    SaveDraft,
    SetEnabled(bool),
    Remove,
    SetTarget(String),
    SetBriefLead(u32),
}

pub fn starter_command(
    runtime: &RuntimeHandle,
    id: StarterId,
    command: StarterCommand,
) -> Result<Reply<()>> {
    runtime.submit(move |services| async move {
        let executor = &services.executor;
        let mut settings = Vec::new();
        match command {
            StarterCommand::SaveDraft => {
                settings.push((DRAFT_TEMPLATE, json!(id.key())));
            }
            StarterCommand::SetEnabled(enabled) => {
                settings.push((DRAFT_TEMPLATE, json!(id.key())));
                let [key, ..] = id.keys();
                settings.push((key, json!(enabled)));
            }
            StarterCommand::Remove => {
                let [key, ..] = id.keys();
                settings.push((key, json!(false)));
                let rows = executor
                    .execute(
                        "SELECT value_json FROM app_settings WHERE id='automation_draft_template'"
                            .into(),
                        vec![],
                    )
                    .await
                    .map_err(failure)?;
                if rows.first().and_then(|row| row["value_json"].as_str())
                    == Some(json!(id.key()).to_string().as_str())
                {
                    settings.push((DRAFT_TEMPLATE, json!("")));
                }
            }
            StarterCommand::SetTarget(target) => {
                let [_, key, _] = id.keys();
                settings.push((key, json!(target)));
            }
            StarterCommand::SetBriefLead(lead_minutes) => {
                let rows = executor
                    .execute(
                        "SELECT value_json FROM app_settings WHERE id='automation_pre_meeting_brief_config'"
                            .into(),
                        vec![],
                    )
                    .await
                    .map_err(failure)?;
                let current_raw = rows
                    .first()
                    .and_then(|row| row["value_json"].as_str())
                    .and_then(|raw| serde_json::from_str::<String>(raw).ok())
                    .unwrap_or_default();
                let (_, current_crm) = parse_brief_config(&current_raw);
                settings.push((
                    "automation_pre_meeting_brief_config",
                    json!(encode_brief_config(lead_minutes, current_crm.as_deref())),
                ));
            }
        }
        set_settings(executor, settings).await
    })
}

pub fn step_configured(step: &Value) -> bool {
    Step::parse(step).is_some_and(|step| step.ready())
}

pub fn workflow_configured(workflow: &Value) -> bool {
    Workflow::parse(workflow).is_some_and(|parsed| {
        parsed.steps.len() == workflow["steps"].as_array().map_or(0, Vec::len) && parsed.ready()
    })
}

pub fn already_processed(workflow: &Value, session_id: &str) -> bool {
    workflow["processedSessionIds"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(session_id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_export_false_options_differ_from_legacy_defaults() {
        let mut step = json!({"id":"s","type":"markdown_export","directory":"/exports"});
        assert!(step_configured(&step));
        step["options"] = json!({"include_memo":false,"include_summary":false,"include_transcript":false,"include_action_items":false});
        assert!(!step_configured(&step));
        step["options"]["include_summary"] = json!(true);
        assert!(step_configured(&step));
        step["directory"] = json!(" ");
        assert!(!step_configured(&step));
    }

    #[test]
    fn workflows_with_hosted_or_unknown_steps_load_but_are_not_executable() {
        for kind in [
            "slack_recap",
            "google_drive_export",
            "crm_update",
            "unknown",
        ] {
            let mut workflow = json!({"trigger":"meeting_completed","id":"w","enabled":true,"steps":[
                {"id":"a","type":"markdown_export","directory":"/exports"},
                {"id":"b","type":kind,"target":{"id":"channel","name":"general"}}
            ],"driveExports":[{"stepId":"b"}],"processedSessionIds":["saved"]});
            assert!(!workflow_configured(&workflow), "{kind}");
            let loaded = Workflow::parse(&workflow).unwrap();
            assert_eq!(loaded.steps.len(), 1, "{kind}");
            assert!(already_processed(&workflow, "saved"));
            assert!(!already_processed(&workflow, "retryable"));
            workflow["steps"].as_array_mut().unwrap().pop();
            assert!(workflow_configured(&workflow));
        }
    }

    #[test]
    fn saving_keeps_run_history_and_never_enables_an_unready_workflow() {
        let stored = json!({"id":"w","title":"Old","enabled":true,"trigger":"note_enhanced",
            "steps":[],"lastRun":{"at":"2026-01-01T00:00:00Z","status":"running","detail":""},
            "processedSessionIds":["s1"],"driveExports":[],"chatGroupId":null,"custom":1});
        let mut workflow = Workflow::parse(&stored).unwrap();
        assert_eq!(
            workflow.last_run, None,
            "unfinished runs are hidden like shipping"
        );
        workflow.title = "New".into();
        workflow.enabled = true;
        let merged = workflow.merge_into(Some(&stored));
        assert_eq!(merged["title"], "New");
        assert_eq!(merged["enabled"], false);
        assert_eq!(merged["processedSessionIds"], json!(["s1"]));
        assert_eq!(merged["lastRun"]["status"], "running");
        assert_eq!(merged["custom"], 1);
        workflow.steps.push(Step::new(StepType::Markdown));
        if let Step::Markdown { directory, .. } = &mut workflow.steps[0] {
            *directory = "/exports".into();
        }
        assert_eq!(workflow.merge_into(Some(&stored))["enabled"], true);
    }

    #[test]
    fn settings_decode_shipping_string_settings_and_starter_state() {
        let workflows =
            json!([{"id":"w1","title":" ","steps":[{"id":"x","type":"zap"}]}]).to_string();
        let rows = [
            json!({"id": WORKFLOWS, "value_json": json!(workflows).to_string()}),
            json!({"id": DRAFT_TEMPLATE, "value_json": "\"markdown-export\""}),
            json!({"id": "automation_markdown_export_enabled", "value_json": "true"}),
            json!({"id": "automation_markdown_export_directory", "value_json": "\"/notes\""}),
            json!({"id": "automation_markdown_export_last_run", "value_json": json!(r#"{"at":"2026-01-01T00:00:00Z","status":"error","detail":"no summary"}"#).to_string()}),
        ];
        let settings = Settings::decode(&rows);
        assert_eq!(settings.workflows.len(), 1);
        assert_eq!(settings.workflows[0].display_title(), "Untitled automation");
        assert!(settings.workflows[0].steps.is_empty());
        assert_eq!(settings.draft_template(), Some(StarterId::MarkdownExport));
        assert!(settings.starter_enabled(StarterId::MarkdownExport));
        assert!(settings.starter_ready(StarterId::MarkdownExport));
        assert!(!settings.starter_enabled(StarterId::PreMeetingBrief));
        let run = settings
            .starter_last_run(StarterId::MarkdownExport)
            .unwrap();
        assert!(!run.success);
    }

    #[test]
    fn brief_steps_run_only_before_a_meeting() {
        let brief = Step::new(StepType::PreMeetingBrief);
        assert!(brief.ready());

        let mut workflow = Workflow::empty(None, None, "Brief");
        workflow.trigger = Trigger::BeforeMeeting;
        workflow.steps.push(brief);
        assert!(workflow.ready());

        workflow.trigger = Trigger::NoteEnhanced;
        assert!(!workflow.ready());

        workflow.steps = vec![Step::Markdown {
            id: "export".into(),
            directory: "/exports".into(),
            options: None,
        }];
        assert!(workflow.ready());

        workflow.trigger = Trigger::BeforeMeeting;
        assert!(!workflow.ready());
    }
}
