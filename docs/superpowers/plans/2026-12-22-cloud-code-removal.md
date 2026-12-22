Read-only plan, nothing compiled. Paths are under /Users/stefanodecolli/git/wavesync/apps/desktop/src unless noted.

**Verdict:** feasible in one task. Only a few small types need moving. Do the steps in order and delete the two directories last.

## 1. Looks like cloud, needed locally
- `application/cloud_api.rs::start` sets the `Developers` global **before** its cloud check. Move that `cx.set_global(Developers{runtime, tools})` into application.rs where `cloud_api::start` is called, or Developers settings break.
- `application/instruction.rs` holds `ApplicationView::main_window_hidden` and `sync_product_window_hidden`, called by lifecycle.rs. Move both to lifecycle.rs, minus the `instruction.update` line.
- `product/sharing/assets.rs` serves `sharing/TrashIcon.svg` (developers_view) and `sharing/TriangleAlertIcon.svg` (open_note/versions.rs). Move both SVGs into the `product/assets.rs` table under the same keys.
- `editor::holds::EditorRevisions`: read by summary.rs, and used by an auto_title.rs test. Keep.
- `product/account.rs`: `Account`, `current`, `is_pro` and `is_paid` are used everywhere. Keep.
- `CalendarAuth` in local/calendar.rs is implemented by `CloudConnection`, and `CalendarService::new` requires it.
- `ProviderServices.cloud` / `CloudAccess` in meeting/config.rs: keep, with a resolver that always errors.
- `e2ee_field_conflicts` / `e2ee_local_device` queries in versions.rs: keep.
- `Storage::shipping_webview` is also used by main.rs for zoom. Keep.
- `Integrations`, `Installed` and `fake` in integrations.rs: used by local/imports_view.rs.

## 2. Moves
**`editor/attachments.rs`** (replaces its `pub use …cloud::attachments`):
```rust
pub enum AttachmentHydrationState { Ready, Missing }
pub struct AttachmentResolution { pub id: String, pub name: String, pub mime: String,
  pub size: u64, pub state: AttachmentHydrationState, pub path: Option<Arc<PathBuf>> }
pub const MAX_BYTES: u64 = 512 * 1024 * 1024; // verify against anlg_e2ee constant
```
- Keep `valid_sha256` from attachment-sync-core.
- Drop the `backup` fields on preview, error and resolution, `cloud_backup`, `set_cloud_sync_enabled`, `back_up_new_attachment`, `forget_backup_states`, and the transfer-job insert in import.
- Simplify `load_catalog_attachment` and `resolve_missing_local_attachment`. A row with a cloud key but no local file becomes `Missing`.

**You do not need to move `cloud_sync_enabled`.** It defaults to **true** with no global set. Nothing gets queued today only because `can_manage_cloud_backup_base` requires sign-in. Delete the feature instead. If you want a smaller first commit, use `pub fn cloud_sync_enabled(_: &App) -> bool { false }`.

**`application_services.rs`:** replace `CloudConnection` with a unit struct `NoCloud`. It implements `ProductServices` and `CalendarAuth`, and every method returns `failure("Wavesync has no cloud account…")`.
- `LocalServices.cloud` and `CalendarService` take `Arc::new(NoCloud)`.
- Remove `NativeServices.cloud` and the `host: Arc<NativeHost>` parameter.

## 3. Edits by file
**application.rs**
- Delete fields `trial_dialogs`, `device_approval`, `instruction`, with their constructors, subscriptions and render children.
- Delete `NativeHost::install`, `flush_effects`, `trial_mirror`, `watch_cloud`, `open_shared`, `mount_shared`, the `AttachmentsSynced` observer, and the cloud branches in `resume_writers` / `pause_writers`.
- **Keep** the `pause_writers` drain, flush and WAL checkpoint.
- `native_event` DeepLink: Integration, Share*, Auth and Billing all fall to one "not supported" status.
- `instruction_active` becomes false. Remove it from the focus logic carefully; the startup and lock gates share it.

**application/\***
- lifecycle.rs: `viewer` = None in the event-start function.
- meeting_schedule.rs: `viewer()` returns None.
- notifications.rs: drop the instruction check, `cloud`/`account`, and `Act::SignIn`.

**editor/pane.rs**
- Delete all `attachment_backup_*` and `device_cloud_sync_enabled` state, both cloud observers, `read_cloud_sync_enabled`, the `*_cloud_backup*` functions, and the backup focus/Tab functions with their render callers.

**workspace/open_note.rs**
- Delete share and comment fields and functions: `share`, `share_comments`, `published_share_*`, `deferred_share_reconciliation`, `comments_*`, `share_lookup_cancel`, `load_active_share`, `confirm_published_summary_id`, `attach_share_comments_to_summary`, `retry_deferred_share_reconciliation`, the auto-publish function, and the header comments button.
- Keep `record_title_edit` calls.

**open_note/home.rs**
- Delete the whole file: every visible path requires sign-in or Pro. Also remove `HOME_SQL`, `details.home`, `MenuAction::Home`, and the chip/dialog callers.

**Other workspace files**
- meeting_records.rs: delete the `AttachmentsSynced` observer and `_sync_subscription`.
- undo_delete.rs: delete `revoked`; **keep** `finalize`.
- folders_view, templates_view, automations/view: delete the `sharing` and `shared_library` fields, share actions and dialogs. In automations also delete the `open_integration` call and `import_shared` / `clear_shared_state`.
- calendar_accounts.rs: `HostCalendarAccounts::new(runtime, local)`. `connections()` returns `Ok(vec![])`, `open()` errors, and `sync()` keeps only the Apple branch. Today `connections()` errors, so check that the sidebar treats an empty list as normal.

**product/\***
- mod.rs: drop the `cloud` field, `ReferralState`, `referrals*`, and the parameter in `with_services`.
- surface_view.rs: drop `Mounted::{Cloud,Teams,Sync}`, `note_homes`, `select_workspace`, and the cloud parameter.
- account_view.rs: delete `account_action`, `open_web`, referrals, and the profile/plan/team/sync bodies. **Keep** the developers, imports and insights arms, and `plan_gate` until developers_view stops using it.
- account.rs: delete `open_checkout`; reduce or remove `notify_plan_required`.
- integrations.rs: `installed()` returns only the `Installed` global.
- onboarding/view.rs: drop `cloud`, `trial_hold`, identity watching, trial and work-email functions; remove sign-in/trial steps and `TrialPhase` from onboarding.rs. **Keep** permissions, calendar, model and completion steps.
- local/developers_view.rs: delete the Cloud API section, keys and sign-in. **Keep** CLI, skills and webhooks.
- shipping_webview.rs: delete the file and its call.

**meeting/capture.rs**
- Only tests reference cloud. Remove the `load_session_share_attachments` / `share_audio_item` assertions and keep the catalogue-row assertions.

## 4. Whole files to delete
- application/: `account_refresh`, `attachment_sync`, `cloud_api`, `device_approval`, `enterprise_capture`, `shared_notes`, `team_invitations`, `instruction` (after the moves above).
- product/: `trial.rs`, `cloud/`, `sharing/`.
- `product/crm.rs` and `product/ticket.rs` do **not** import cloud; they use the `Integrations` trait. Delete them in a separate commit. That also touches `contacts/{mod,person}.rs` (`Enrichment`, `load_crm`) and `preferences_view` (`ticket`). ticket.rs contains the only Apple Reminders code.

## 5. Enums that lose variants
- `Route`: `SharedSession`, `SharedPreview`. Touches navigation, picker (including the `'shared'` UNION in its query), search, chat/state, shell. `pins::decode` already ignores these pins.
- `WorkspaceAction::OpenShared`.
- `ProductRoute`: `Account`, `Billing`, `CloudSync`, `Share`. **Keep** `Integrations`, which maps to Developers. Fix emitters in summary.rs, shell.rs, templates_view and automations/view.
- `Surface`: `Account`, `Billing`, `Teams`, `CloudSync`, `Sharing`.
- `Action`: Cloud API and account actions. Check webhook actions first: `LocalServices::perform` routes them to cloud.

## 6. Tests
**Delete**
- All tests inside removed files.
- open_note.rs: `anchored_comments_attach_only…`, `deferred_reconciliation_retries…`, `standalone_title_rename_schedules_auto_publish…`, `confirm_published_summary_id_matches…`.
- product/mod.rs: `LapsedCloud`, `Checkout`, `after_pro_lapses…`, `the_pro_toasts_upgrade…`.
- meeting_schedule.rs: `crm_reconnect_callback…`, `crm_brief_recovers_after_offline…`.
- pane_tests.rs: the backup toggle, retry-control, backup-focus, Tab-traversal and `pasted_attachment_backs_up…` tests.
- tests/screens.rs: `sharing`, `instruction`, `teams_and_sync`, `device_approval`, `FakeCloud`, trial parts of `polish` / `account_states`, and `110-sharing.sql`.
- tests/a11y/scenarios.rs: the two `cloud_api` tests.

**Rewrite**
- editor/attachments.rs: keep the 512 MiB limit and the edited-file-stays-ready checks, minus cloud states.
- `read_only_guards_paste_image…` and `external_shared_editor…` in pane_tests.rs: keep the non-cloud assertions.
- `searching_for_webhooks…`; both capture.rs catalogue tests.
- tests/screens.rs `sync_versions` (drop `AccountCloud`, keep versions).
- tests/a11y/journey.rs: it starts from the trial dialog, but it is the record → summary → export test. **Do not delete it.**

## 7. SQL
Change no migrations and drop no tables. Triggers and `crates/db-app` still use them: `attachment_transfer_jobs`, `attachment_local_state`, `session_attachments` (including `cloud_*` columns), `shared_session*_cache`, `session_share_*`, `note_home_*`, `e2ee_*`, `cloudsync_*`, `synced_preferences`, `local_library_*`.

`attachment_local_state`, `note_home_*` and the `cloudsync_workspace_binding` setting are still queried by live code (calendar, upload, retention, correction, library). Keep the `shared()` check in meeting/correction.rs.

## 8. Cargo.toml
- **Unused after deletion:** `anlg-db-sync`, `anlg-supabase-auth`, `anlg-session-ingest`; `anlg-e2ee` once `MAX_BYTES` is inlined; `zeroize` once its tests go.
- `anlg-apple-todo`: only after ticket.rs goes.
- `futures-util`: move to dev-dependencies.
- **Keep:** `anlg-attachment-sync-core` (`valid_sha256`, upload.rs tests), `anlg-api-client` (calendar.rs), `keyring`, `rsa`, `reqwest`, `wiremock`, `base64`.
- Do not delete `crates/e2ee`: db-app depends on it.

## 9. Order
1. Merge both UI workers first; they overlap in the same files.
2. Moves (section 1–2), then build.
3. application* edits and deletions.
4. editor.
5. workspace.
6. product, then delete `cloud/`, `sharing/`, `trial.rs`.
7. crm/ticket, routes and enums.
8. Cargo, then dead-code warnings.

Build and test after each step. Finish with a manual check: record → stop → summary, paste an image and reopen, delete/undo a note, Apple calendar sync, search, chat, export, fresh-profile onboarding.

**Main risks:** gate/focus logic in `ApplicationView::render`, the `pause_writers` drain, onboarding step order, picker query columns.

### Critical Files for Implementation
- /Users/stefanodecolli/git/wavesync/apps/desktop/src/application.rs
- /Users/stefanodecolli/git/wavesync/apps/desktop/src/application_services.rs
- /Users/stefanodecolli/git/wavesync/apps/desktop/src/editor/attachments.rs
- /Users/stefanodecolli/git/wavesync/apps/desktop/src/workspace/open_note.rs
- /Users/stefanodecolli/git/wavesync/apps/desktop/src/product/mod.rs