use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anlg_calendar::CalendarProviderType;
use anlg_desktop_identity::{Channel, Locations, auth::AuthPaths};
use desktop_runtime::{CancellationToken, Result, RuntimeHandle, ServiceError};
use futures::{
    SinkExt,
    channel::{mpsc, oneshot},
    future::BoxFuture,
};
use serde_json::json;

use crate::{
    launch::Storage,
    meeting::{
        MeetingServices,
        config::{CloudAccess, ProviderServices},
    },
    platform::permissions::NativePermissions,
    product::{
        cloud::{
            ChannelStore, CloudConfig, CloudServices, SecretNames,
            auth::{KeyringStore, SecureStore, SessionStore, ShippingSession},
            host::NativeHost,
        },
        local::{
            HostEffects, LocalServices,
            calendar::{AccessToken, CalendarAuth, CalendarService},
            developers::DeveloperTools,
            failure,
            models::{EngineResources, ModelService},
        },
        services::{Mutation, Outcome, Panel, ProductServices, Request, Surface},
    },
};

const SANDBOX_IDENTIFIER: &str = "app.wavesync.gpui.sandbox";

pub enum HostCommand {
    Flush(oneshot::Sender<Result<()>>),
    Pause(oneshot::Sender<Result<()>>),
    Resume(oneshot::Sender<Result<()>>),
    Relaunch(oneshot::Sender<Result<()>>),
}

pub struct Effects {
    sender: mpsc::Sender<HostCommand>,
    runtime: RuntimeHandle,
    capture: Mutex<Option<Arc<dyn Fn() -> bool + Send + Sync>>>,
}

impl Effects {
    pub fn channel(runtime: RuntimeHandle) -> (Arc<Self>, mpsc::Receiver<HostCommand>) {
        let (sender, receiver) = mpsc::channel(8);
        (
            Arc::new(Self {
                sender,
                runtime,
                capture: Mutex::new(None),
            }),
            receiver,
        )
    }

    pub fn attach(&self, services: &MeetingServices) {
        *self.capture.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(services.capture.active_probe());
    }

    pub fn is_capturing(&self) -> bool {
        let Ok(capture) = self.capture.lock() else {
            return true;
        };
        capture.as_ref().is_some_and(|probe| probe())
    }

    fn idle(&self) -> Result<()> {
        drop(self.capture.lock().map_err(failure)?);
        if self.is_capturing() {
            return Err(failure("Finish the recording before changing models"));
        }
        Ok(())
    }

    fn request(
        &self,
        command: fn(oneshot::Sender<Result<()>>) -> HostCommand,
    ) -> BoxFuture<'static, Result<()>> {
        let mut sender = self.sender.clone();
        Box::pin(async move {
            let (reply, receive) = oneshot::channel();
            sender
                .send(command(reply))
                .await
                .map_err(|_| ServiceError::Closed)?;
            receive.await.map_err(|_| ServiceError::Closed)?
        })
    }
}

impl HostEffects for Effects {
    fn flush_drafts(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Flush)
    }
    fn pause_writers(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Pause)
    }
    fn resume_writers(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Resume)
    }
    fn relaunch(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Relaunch)
    }

    fn use_model(
        &self,
        model: anlg_local_model::LocalModel,
        _: String,
    ) -> BoxFuture<'static, Result<()>> {
        let idle = self.idle();
        let runtime = self.runtime.clone();
        Box::pin(async move {
            idle?;
            let (kind, provider) = match &model {
                anlg_local_model::LocalModel::Soniqo(_) => ("stt", "soniqo"),
                anlg_local_model::LocalModel::AppleSpeech(_) => ("stt", "apple_speech"),
                anlg_local_model::LocalModel::Whisper(_) => ("stt", "local_file"),
                anlg_local_model::LocalModel::GgufLlm(_) => ("llm", "local"),
                _ => ("stt", "anarlog"),
            };
            runtime.submit(move |services| async move {
                let statements = [
                    (format!("current_{kind}_provider"), provider.to_owned()),
                    (format!("current_{kind}_model"), model.cli_name().to_owned()),
                ].into_iter().map(|(key, value)| anlg_db_execute::TransactionStatement {
                    sql: "INSERT INTO app_settings (id,value_json,updated_at) VALUES (?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now')) ON CONFLICT(id) DO UPDATE SET value_json=excluded.value_json,updated_at=excluded.updated_at".into(),
                    params: vec![json!(key), json!(json!(value).to_string())], expected_rows_affected: Some(1),
                }).collect();
                services.executor.execute_transaction(statements).await.map_err(failure)?;
                Ok(())
            })?.receive().await
        })
    }
}

#[derive(Clone)]
pub struct CloudConnection {
    pub service: Option<CloudServices>,
    pub error: ServiceError,
}

impl CloudConnection {
    /// Wavesync keeps everything on this Mac, so no build or environment setting connects a cloud account.
    pub fn disabled() -> Self {
        Self {
            service: None,
            error: failure("Wavesync has no cloud account. Your notes stay on this Mac."),
        }
    }

    fn configured(&self) -> Result<CloudServices> {
        self.service.clone().ok_or_else(|| self.error.clone())
    }
}

impl ProductServices for CloudConnection {
    fn load(&self, surface: Surface, request: Request) -> BoxFuture<'static, Result<Panel>> {
        let service = self.configured();
        Box::pin(async move { service?.load(surface, request).await })
    }
    fn perform(
        &self,
        surface: Surface,
        request: Request,
        mutation: Mutation,
    ) -> BoxFuture<'static, Result<Outcome>> {
        let service = self.configured();
        Box::pin(async move { service?.perform(surface, request, mutation).await })
    }
}

impl CalendarAuth for CloudConnection {
    fn token(&self, cancel: CancellationToken) -> BoxFuture<'static, Result<AccessToken>> {
        let service = self.configured();
        Box::pin(async move { service?.token(cancel).await })
    }
    fn connect(
        &self,
        provider: CalendarProviderType,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<()>> {
        let service = self.configured();
        Box::pin(async move { service?.connect(provider, cancel).await })
    }
    fn disconnect(
        &self,
        provider: CalendarProviderType,
        connection: String,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<()>> {
        let service = self.configured();
        Box::pin(async move { service?.disconnect(provider, connection, cancel).await })
    }
}

pub struct NativeServices {
    pub local: Arc<LocalServices>,
    pub cloud: CloudConnection,
    pub providers: ProviderServices,
}

impl NativeServices {
    pub async fn new(
        runtime: RuntimeHandle,
        storage: Storage,
        effects: Arc<Effects>,
        host: Arc<NativeHost>,
    ) -> Result<Self> {
        let shipping_store = storage.shipping_store();
        let profile = storage.root;
        let identifier = storage
            .channel
            .map_or(SANDBOX_IDENTIFIER, Channel::identifier);
        let cloud = CloudConnection::disabled();
        let resources = crate::platform::package::Resources::current();
        let executable = |name| {
            resources
                .as_ref()
                .map(|resources| resources.executable(name))
                .unwrap_or_default()
        };
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or_else(|| failure("No home directory configured"))?;
        let capture_effects = Arc::downgrade(&effects);
        let languages_runtime = runtime.clone();
        let models = Arc::new(
            ModelService::new(
                profile.join("models"),
                EngineResources {
                    argmax: executable("argmax"),
                    llama_server: executable("llama-server"),
                    argmax_api_key: std::env::var("ARGMAX_API_KEY").unwrap_or_default(),
                },
            )
            .with_capture_active(Arc::new(move || {
                capture_effects
                    .upgrade()
                    .is_some_and(|effects| effects.is_capturing())
            }))
            .with_meeting_languages(Arc::new(move || {
                let runtime = languages_runtime.clone();
                Box::pin(async move {
                    crate::meeting::config::preferences(&runtime)
                        .await?
                        .languages()
                })
            })),
        );
        let model_runtime = runtime.clone();
        let model_service = models.clone();
        let on_device_runtime = runtime.clone();
        let on_device_models = models.clone();
        let provider_cloud = cloud.clone();
        let antigravity = desktop_antigravity::Antigravity::new(
            profile.join("antigravity"),
            crate::platform::package::VERSION,
        );
        let providers = ProviderServices {
            runtime: runtime.clone(),
            api_url: String::new(),
            cloud: Arc::new(move || {
                let cloud = provider_cloud.configured();
                Box::pin(async move { cloud?.provider_access().await })
                    as BoxFuture<'static, Result<CloudAccess>>
            }),
            local: Arc::new(move |request| {
                let models = model_service.clone();
                let runtime = model_runtime.clone();
                Box::pin(async move {
                    runtime
                        .service(move |services| async move {
                            if let Some(path) = request.file {
                                return models.start_file(&path).await;
                            }
                            let model = ModelService::resolve(&request.model)?;
                            let cancel = services.shutdown_requested.clone();
                            if request.batch {
                                models.batch(model, cancel).await
                            } else {
                                models.start(model, cancel).await
                            }
                        })?
                        .receive()
                        .await
                })
            }),
            on_device: Arc::new(move || {
                let runtime = on_device_runtime.clone();
                let models = on_device_models.clone();
                Box::pin(async move {
                    let result = async {
                        runtime
                            .service(move |services| async move {
                                tokio::select! {
                                    biased;
                                    _ = services.shutdown_requested.cancelled() => {
                                        Err(ServiceError::Cancelled)
                                    }
                                    status = on_device_status(models) => status,
                                }
                            })?
                            .receive()
                            .await
                    }
                    .await;
                    result.unwrap_or_default()
                })
            }),
            secret: crate::meeting::config::keyring_secrets(identifier.into()),
            secret_write: crate::meeting::subscription::keyring_writer(identifier.into()),
            subscription_coordinator: Default::default(),
            antigravity: Some(antigravity.clone()),
        };
        let stop_models = models.clone();
        runtime
            .register_shutdown(
                desktop_runtime::ShutdownPhase::StopServices,
                Box::new(move || Box::pin(async move { stop_models.stop().await })),
            )?
            .receive()
            .await?;
        runtime
            .register_shutdown(
                desktop_runtime::ShutdownPhase::StopServices,
                Box::new(move || {
                    Box::pin(async move {
                        let closed = tokio::time::timeout(
                            std::time::Duration::from_secs(8),
                            antigravity.close(),
                        )
                        .await;
                        if closed.is_err() {
                            tracing::warn!(
                                "Google Antigravity didn't stop within 8 seconds of quit; its session files may remain until sign-out"
                            );
                        }
                        Ok(())
                    })
                }),
            )?
            .receive()
            .await?;
        let local = Arc::new(LocalServices {
            runtime,
            cloud: Arc::new(cloud.clone()),
            host: effects,
            permissions: NativePermissions::new(Arc::new(anlg_audio_actual::ActualAudio)),
            models,
            calendar: CalendarService::new("".into(), Arc::new(cloud.clone())),
            developers: DeveloperTools {
                bundled_cli: executable("anarlog-cli"),
                home,
                command_name: crate::platform::package::channel()
                    .map_or("anarlog", anlg_desktop_identity::Channel::executable),
                version: crate::platform::package::VERSION,
            },
            storage_root: profile,
            database_dir: storage.database_dir.clone(),
            storage_pointer: storage.pointer,
            shipping_store,
        });
        Ok(Self {
            local,
            cloud,
            providers,
        })
    }
}

async fn on_device_status(
    models: Arc<ModelService>,
) -> Result<crate::meeting::config::OnDeviceStatus> {
    let soniqo_available =
        anlg_local_model::SoniqoModel::ParakeetStreaming.is_available_on_current_platform();
    let apple_speech_available = tokio::task::spawn_blocking(|| {
        anlg_transcribe_speechanalyzer::AppleSpeechModel::Default.is_available_on_current_platform()
    })
    .await
    .unwrap_or(false);
    let mut installed_stt_models = std::collections::BTreeSet::new();
    let mut stt_downloads = std::collections::BTreeMap::new();
    for model in ModelService::registry() {
        if !matches!(
            model,
            anlg_local_model::LocalModel::Soniqo(_)
                | anlg_local_model::LocalModel::AppleSpeech(_)
                | anlg_local_model::LocalModel::Whisper(_)
        ) {
            continue;
        }
        let Ok(state) = models.state(model.clone()).await else {
            continue;
        };
        if state.installed {
            installed_stt_models.insert(model.cli_name().to_owned());
        }
        if let Some(progress) = state.progress {
            stt_downloads.insert(model.cli_name().to_owned(), progress);
        }
    }
    let apple_foundation_unavailable = match crate::meeting::foundation::availability().await {
        crate::meeting::foundation::Availability::Available => None,
        crate::meeting::foundation::Availability::Unavailable(reason) => Some(reason),
    };
    Ok(crate::meeting::config::OnDeviceStatus {
        soniqo_available,
        apple_speech_available,
        installed_stt_models,
        stt_downloads,
        apple_foundation_unavailable,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn fingerprint_matches_the_shipping_toolchain() {
        for (machine_uid, expected) in [
            ("", "30406ea523c53def"),
            ("00000000-0000-0000-0000-000000000000", "c104447f85eea341"),
            ("6F8E2A0C-3B1D-4E5F-9A7B-1C2D3E4F5A6B", "5681594ddfa3a7"),
            ("{6F8E2A0C-3B1D-4E5F-9A7B-1C2D3E4F5A6B}", "8136fff4c7357ff5"),
            ("0123456789abcdef0123456789abcdef", "b7fc4b7cafcbcea0"),
        ] {
            assert_eq!(
                anlg_desktop_identity::device::fingerprint_from(machine_uid),
                expected,
                "{machine_uid:?}"
            );
        }
    }
}
