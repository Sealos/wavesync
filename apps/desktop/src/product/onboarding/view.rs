use std::{collections::HashSet, sync::Arc, time::Duration};

use desktop_runtime::{CancellationToken, RuntimeHandle, ServiceError};
use gpui::{Context, EventEmitter, Global, ScrollHandle, Subscription, Task, Window};

use super::{
    Access, OnDevice, Permission, PermissionAction, Step, bgm::Bgm, next, permission_action,
    permissions_complete, steps,
};
use crate::{
    contracts::ProductEvent,
    product::services::{
        Action, Mutation, Operation, Outcome, ProductServices, Request, Scope, Surface,
    },
    workspace::calendar_sidebar::{self, CalendarRow},
};

mod sections;
#[cfg(test)]
mod tests;

const SCROLL_DELAY: Duration = Duration::from_millis(70);
const PERMISSION_POLL: Duration = Duration::from_secs(1);
const SPEECH_POLL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default)]
pub struct State {
    pub microphone: Access,
    pub system_audio: Access,
    pub accessibility: Access,
    pub calendar: Access,
    pub pending: Option<Permission>,
    pub skipped_login: bool,
    pub on_device: Option<OnDevice>,
    pub enabled_calendars: usize,
    pub calendars: Vec<CalendarRow>,
    pub troubleshooting: bool,
    pub finishing: bool,
    pub finish_failed: bool,
    pub muted: bool,
}

#[derive(Clone, Default)]
pub struct OnboardingPreview {
    pub step: Option<Step>,
    pub state: State,
}

impl Global for OnboardingPreview {}

pub struct OnboardingView {
    services: Arc<dyn ProductServices>,
    runtime: RuntimeHandle,
    steps: &'static [Step],
    current: Step,
    permission_refresh: Option<Task<()>>,
    permission_request: Option<Task<()>>,
    state: State,
    live: bool,
    requested: HashSet<Permission>,
    troubleshooting_actions: bool,
    bgm: Option<Bgm>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ProductEvent> for OnboardingView {}

impl OnboardingView {
    pub fn new(
        services: Arc<dyn ProductServices>,
        runtime: RuntimeHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let steps = steps(cfg!(target_os = "macos"));
        let live = !cx.has_global::<OnboardingPreview>();
        let mut this = Self {
            services,
            runtime,
            steps,
            current: steps[0],
            permission_refresh: None,
            permission_request: None,
            state: State::default(),
            live,
            requested: HashSet::new(),
            troubleshooting_actions: false,
            bgm: None,
            scroll: ScrollHandle::new(),
            _subscriptions: Vec::new(),
        };
        if live {
            Self::track_step_event("onboarding_step_viewed", this.current);
            this.bgm = Some(Bgm::play());
            this._subscriptions
                .push(cx.observe_window_activation(window, |this, window, cx| {
                    if window.is_window_active()
                        && matches!(this.current, Step::Permissions | Step::Calendar)
                    {
                        this.refresh_permissions(cx);
                        this.refresh_calendars(cx);
                    }
                }));
            this.refresh_permissions(cx);
            this.refresh_calendars(cx);
            this.check_on_device(cx);
            this.after_change(cx);
        } else {
            this.preview(cx);
            this._subscriptions
                .push(cx.observe_global::<OnboardingPreview>(|this, cx| this.preview(cx)));
        }
        this
    }

    fn preview(&mut self, cx: &mut Context<Self>) {
        let preview = cx.global::<OnboardingPreview>().clone();
        self.state = preview.state;
        if let Some(step) = preview.step {
            self.current = step;
        }
        cx.notify();
    }

    fn request(&self) -> Request {
        Request {
            scope: Scope::default(),
            generation: 0,
            cancel: CancellationToken::new(),
        }
    }

    fn perform(
        &self,
        surface: Surface,
        action: Action,
        target: Option<&str>,
        fields: &[(&str, &str)],
    ) -> futures::future::BoxFuture<'static, desktop_runtime::Result<Outcome>> {
        self.services
            .perform(surface, self.request(), mutation(action, target, fields))
    }

    fn step_id(step: Step) -> &'static str {
        match step {
            Step::Permissions => "permissions",
            Step::Login => "login",
            Step::Calendar => "calendar",
            Step::Final => "final",
        }
    }

    fn access_status(access: Access) -> &'static str {
        match access {
            Access::Authorized => "authorized",
            Access::Denied => "denied",
            Access::NeverRequested => "neverRequested",
        }
    }

    fn track_step_event(event: &'static str, step: Step) {
        crate::telemetry::track(
            event,
            &[
                ("step", serde_json::json!(Self::step_id(step))),
                ("platform", serde_json::json!(std::env::consts::OS)),
            ],
        );
    }

    fn step_next(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = next(self.steps, self.current) {
            self.go_to(step, cx);
        }
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        if self.live {
            Self::track_step_event("onboarding_step_completed", self.current);
        }
        self.step_next(cx);
    }

    fn go_to(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.current != step && self.current == Step::Permissions {
            self.permission_refresh = None;
            self.permission_request = None;
            self.state.pending = None;
        }
        self.current = step;
        if self.live {
            Self::track_step_event("onboarding_step_viewed", step);
        }
        self.after_change(cx);
        let index = self
            .steps
            .iter()
            .position(|candidate| *candidate == step)
            .unwrap_or(0);
        let scroll = self.scroll.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SCROLL_DELAY).await;
            let _ = this.update(cx, |_, cx| {
                scroll.scroll_to_top_of_item(index);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn after_change(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        if self.current == Step::Permissions
            && permissions_complete(
                self.state.microphone,
                self.state.system_audio,
                self.state.accessibility,
            )
        {
            self.advance(cx);
        }
    }

    fn skip(&mut self, on_device: bool, cx: &mut Context<Self>) {
        if self.live {
            if self.current == Step::Login {
                let choice = if on_device { "on_device" } else { "skip" };
                crate::telemetry::track(
                    "onboarding_login_skipped",
                    &[("choice", serde_json::json!(choice))],
                );
            }
            Self::track_step_event("onboarding_step_skipped", self.current);
        }
        if self.current == Step::Login {
            self.state.skipped_login = true;
        }
        self.step_next(cx);
    }

    fn check_on_device(&mut self, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            if super::on_device_offered(&runtime).await {
                let _ = this.update(cx, |this, cx| {
                    this.state.on_device.get_or_insert(OnDevice::Offered);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn use_on_device(&mut self, cx: &mut Context<Self>) {
        if !self.live
            || !matches!(
                self.state.on_device,
                Some(OnDevice::Offered | OnDevice::Failed)
            )
        {
            return;
        }
        self.state.on_device = Some(OnDevice::Preparing(None));
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let mut started = false;
            let result = loop {
                match super::prepare_apple_speech(&runtime, started).await {
                    Ok(None) => break super::use_on_device(&runtime).await,
                    Ok(Some(progress)) => {
                        started = true;
                        let _ = this.update(cx, |this, cx| {
                            this.state.on_device = Some(OnDevice::Preparing(progress));
                            cx.notify();
                        });
                    }
                    Err(error) => break Err(error),
                }
                cx.background_executor().timer(SPEECH_POLL).await;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.state.on_device = Some(OnDevice::Chosen);
                        if this.current == Step::Login {
                            this.skip(true, cx);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "on-device AI setup failed");
                        this.state.on_device = Some(OnDevice::Failed);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_muted(&mut self, cx: &mut Context<Self>) {
        self.state.muted = !self.state.muted;
        if let Some(bgm) = &self.bgm {
            bgm.set_muted(self.state.muted);
        }
        cx.notify();
    }

    fn fail(&mut self, error: ServiceError, cx: &mut Context<Self>) {
        cx.emit(ProductEvent::Failed(error));
        cx.notify();
    }

    fn refresh_permissions(&mut self, cx: &mut Context<Self>) {
        if !self.live || !self.steps.contains(&Step::Permissions) {
            return;
        }
        let load = self.services.load(Surface::Permissions, self.request());
        self.permission_refresh = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            let poll = this.update(cx, |this, cx| match result {
                Ok(panel) => {
                    let mut changed = false;
                    for row in panel.rows.iter() {
                        let Some(permission) = [
                            Permission::Microphone,
                            Permission::SystemAudio,
                            Permission::Accessibility,
                            Permission::Calendar,
                        ]
                        .into_iter()
                        .find(|permission| permission.id() == &*row.id) else {
                            continue;
                        };
                        let requested = this.requested.contains(&permission);
                        let access = permission.access(&row.detail, requested);
                        if this.state.pending == Some(permission) && access != Access::Authorized {
                            continue;
                        }
                        let current = this.access_mut(permission);
                        if *current == access {
                            continue;
                        }
                        *current = access;
                        changed = true;
                        if requested {
                            crate::telemetry::track(
                                "permission_resolved",
                                &[
                                    ("permission", serde_json::json!(permission.id())),
                                    ("status", serde_json::json!(Self::access_status(access))),
                                    ("entry_point", serde_json::json!("onboarding")),
                                ],
                            );
                        }
                    }
                    if changed {
                        this.after_change(cx);
                        cx.notify();
                    }
                    this.current == Step::Permissions
                }
                Err(ServiceError::Busy) if this.current == Step::Permissions => true,
                Err(error) => {
                    this.fail(error, cx);
                    false
                }
            });
            if poll.unwrap_or(false) {
                cx.background_executor().timer(PERMISSION_POLL).await;
                let _ = this.update(cx, |this, cx| this.refresh_permissions(cx));
            }
        }));
    }

    fn access_mut(&mut self, permission: Permission) -> &mut Access {
        match permission {
            Permission::Microphone => &mut self.state.microphone,
            Permission::SystemAudio => &mut self.state.system_audio,
            Permission::Accessibility => &mut self.state.accessibility,
            Permission::Calendar => &mut self.state.calendar,
        }
    }

    fn act_on_permission(&mut self, permission: Permission, cx: &mut Context<Self>) {
        let access = *self.access_mut(permission);
        if !self.live
            || self.current != Step::Permissions
            || self.state.pending.is_some()
            || access == Access::Authorized
        {
            return;
        }
        let action = match permission_action(access, self.steps.contains(&Step::Permissions)) {
            PermissionAction::Request => Action::RequestPermission,
            PermissionAction::OpenSettings => Action::OpenPermissionSettings,
        };
        let action_name = match action {
            Action::RequestPermission => "request",
            _ => "open_settings",
        };
        crate::telemetry::track(
            "permission_requested",
            &[
                ("permission", serde_json::json!(permission.id())),
                (
                    "previous_status",
                    serde_json::json!(Self::access_status(access)),
                ),
                ("entry_point", serde_json::json!("onboarding")),
                ("action", serde_json::json!(action_name)),
            ],
        );
        self.requested.insert(permission);
        self.state.pending = Some(permission);
        self.run_permission_action(permission, action, cx);
        cx.notify();
    }

    fn run_permission_action(
        &mut self,
        permission: Permission,
        action: Action,
        cx: &mut Context<Self>,
    ) {
        let job = self.perform(
            Surface::Permissions,
            action.clone(),
            Some(permission.id()),
            &[],
        );
        self.permission_request = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    if action == Action::RequestPermission {
                        if !matches!(error, ServiceError::Failed(_)) {
                            this.requested.remove(&permission);
                        } else if permission == Permission::Accessibility {
                            this.run_permission_action(
                                permission,
                                Action::OpenPermissionSettings,
                                cx,
                            );
                            return;
                        }
                    }
                    this.fail(error, cx);
                }
                this.state.pending = None;
                this.refresh_permissions(cx);
                cx.notify();
            });
        }));
    }

    fn refresh_calendars(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        let reply = self
            .runtime
            .read(CancellationToken::new(), |services| async move {
                services
                    .executor
                    .execute(calendar_sidebar::CALENDAR_QUERY.into(), vec![])
                    .await
                    .map_err(|error| ServiceError::Failed(error.to_string().into()))
            });
        cx.spawn(async move |this, cx| {
            let result = async { reply?.receive().await }.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(rows) => {
                    let calendars = calendar_sidebar::rows(&rows);
                    this.state.enabled_calendars =
                        calendars.iter().filter(|row| row.enabled).count();
                    this.state.calendars = calendars;
                    cx.notify();
                }
                Err(error) => this.fail(error, cx),
            });
        })
        .detach();
    }

    pub(super) fn toggle_calendar(&mut self, id: Arc<str>, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        let Some(row) = self.state.calendars.iter_mut().find(|row| row.id == id) else {
            return;
        };
        row.enabled = !row.enabled;
        let enabled = row.enabled;
        self.state.enabled_calendars = self
            .state
            .calendars
            .iter()
            .filter(|row| row.enabled)
            .count();
        cx.notify();
        let reply = calendar_sidebar::set_enabled(&self.runtime, id, enabled);
        cx.spawn(async move |this, cx| {
            let result = async { reply?.receive().await }.await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_calendars(cx);
                if let Err(error) = result {
                    this.fail(error, cx);
                }
            });
        })
        .detach();
    }

    fn connect_apple(&mut self, cx: &mut Context<Self>) {
        if !self.live || self.state.pending.is_some() {
            return;
        }
        if self.state.calendar == Access::Authorized {
            let job = self.perform(
                Surface::Permissions,
                Action::OpenPermissionSettings,
                Some(Permission::Calendar.id()),
                &[],
            );
            cx.spawn(async move |this, cx| {
                if let Err(error) = job.await {
                    let _ = this.update(cx, |this, cx| this.fail(error, cx));
                }
            })
            .detach();
            return;
        }
        self.state.troubleshooting = true;
        self.request_calendar(cx);
    }

    fn request_calendar(&mut self, cx: &mut Context<Self>) {
        self.requested.insert(Permission::Calendar);
        self.state.pending = Some(Permission::Calendar);
        let job = self.perform(
            Surface::Calendar,
            Action::ConnectCalendar,
            Some("apple"),
            &[],
        );
        cx.spawn(async move |this, cx| {
            let _ = job.await;
            let _ = this.update(cx, |this, cx| {
                this.state.pending = None;
                this.refresh_permissions(cx);
                this.refresh_calendars(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_calendar_settings(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        let job = self.perform(
            Surface::Permissions,
            Action::OpenPermissionSettings,
            Some(Permission::Calendar.id()),
            &[],
        );
        cx.spawn(async move |this, cx| {
            if let Err(error) = job.await {
                let _ = this.update(cx, |this, cx| this.fail(error, cx));
            }
        })
        .detach();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if !self.live || self.state.finishing {
            return;
        }
        self.state.finishing = true;
        self.state.finish_failed = false;
        self.bgm = None;
        let job = self.perform(Surface::Onboarding, Action::CompleteOnboarding, None, &[]);
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.state.finishing = false;
                match result {
                    Ok(Outcome::OpenSession(session)) => {
                        Self::track_step_event("onboarding_step_completed", Step::Final);
                        crate::telemetry::track("onboarding_completed", &[]);
                        cx.emit(ProductEvent::OpenSession(session))
                    }
                    _ => this.state.finish_failed = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn mutation(action: Action, target: Option<&str>, fields: &[(&str, &str)]) -> Mutation {
    Mutation {
        operation: Operation {
            id: format!("onboarding-{action:?}").into(),
            label: "".into(),
            action,
            target_id: target.map(Into::into),
            disabled_reason: None,
            confirmation: None,
        },
        fields: fields
            .iter()
            .map(|(key, value)| (Arc::from(*key), Arc::from(*value)))
            .collect(),
    }
}
