use std::{path::PathBuf, sync::Arc, time::Duration};

use anlg_listener_core::LiveTranscriptSegment;
use anlg_transcript::{ChannelProfile, SegmentKey, SegmentWord};
use desktop_gpui::{
    application::ApplicationView,
    chat::{ChatView, state::ChatEvent},
    meeting::{
        floating::{FloatingBar, container_size, shows_expand},
        live::{CaptureMode, LiveMeeting, LiveState, SessionMode},
        upload::{Progress, Transcriber, TranscriberGlobal, Transcription, Warn},
    },
    ui::theme::{UiFonts, radius},
    workspace::{assets::Assets, navigation::Route},
    zoom::{self, Zoom},
};
use desktop_runtime::{CancellationToken, Profile, RuntimeHandle, ServiceError, SessionId};
use gpui::{
    AnyWindowHandle, AppContext, Focusable, HeadlessAppContext, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent,
    ScrollSource, TouchPhase, WindowHandle, point, px, size,
};

const WINDOW: (f32, f32) = (910., 600.);
const STAR_PROMPT_STAR: (f32, f32) = (710., 79.);

fn main() {
    let Some(out) = std::env::var_os("ANLG_SCREENS_DIR").map(PathBuf::from) else {
        return;
    };
    unsafe { std::env::set_var("TZ", "UTC") };
    desktop_gpui::platform::os::go_headless();
    std::fs::create_dir_all(&out).unwrap();
    let profile = tempfile::tempdir().unwrap();
    let (runtime, ready) = desktop_gpui::runtime_bridge::start(Profile {
        database: profile.path().join("library.sqlite"),
    })
    .unwrap();
    finish_onboarding(&runtime);
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("updates") {
        last_seen_version(&runtime, "2.0.11");
    }

    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(UiFonts::init);
    cx.update(|cx| cx.set_corner_smoothing(radius::SMOOTHING));
    cx.update(|cx| cx.bind_keys(desktop_gpui::native_events::workspace_bindings(cx)));
    cx.update(|cx| {
        cx.set_global(Zoom::load(profile.path().join("zoom.json")));
        desktop_gpui::i18n::set_locale("en", cx);
    });
    cx.update(|cx| {
        use desktop_gpui::{meeting::upload::FilesGlobal, product, workspace::task};
        cx.set_global(product::local::imports::InstalledAppsOverride(Arc::new(
            Apps(vec![]),
        )));
        cx.set_global(task::GithubOverride(Arc::new(Github)));
        cx.set_global(FilesGlobal(std::rc::Rc::new(NoFiles)));
    });
    #[cfg(debug_assertions)]
    let held_startup =
        (std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("startup-error")).then(|| {
            let (release, held) = futures::channel::oneshot::channel();
            cx.update(|cx| {
                cx.set_global(desktop_gpui::application::HeldStartup(
                    std::sync::Mutex::new(Some(held)),
                ))
            });
            release
        });
    let window = {
        let runtime = runtime.clone();
        let profile = profile.path().to_path_buf();
        cx.open_window(size(px(WINDOW.0), px(WINDOW.1)), move |window, cx| {
            cx.new(|cx| {
                ApplicationView::new(
                    runtime,
                    ready,
                    desktop_gpui::launch::Storage {
                        channel: None,
                        root: profile.clone(),
                        database_dir: profile.clone(),
                        pointer: Some(profile.with_extension("storage.json")),
                    },
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    };
    settle(&mut cx);
    capture(&mut cx, window, &out, "home-empty");
    pointer(&mut cx, window, 520., 277.);
    capture(&mut cx, window, &out, "empty-hover");
    pointer(&mut cx, window, 600., 30.);
    chat(&mut cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(&mut cx, window, &out, "chat-setup");
    chat(&mut cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    seed(&runtime, &out);
    settle(&mut cx);
    #[cfg(debug_assertions)]
    if let Some(release) = held_startup {
        startup_error(&mut cx, window, release, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("chat-edits") {
        chat_edits(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("ai-features") {
        ai_features(&mut cx, window, &runtime, profile.path(), &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("zoom") {
        zoom(&mut cx, window, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("navigation") {
        navigation(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("drawer") {
        drawer(&mut cx, window, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("list-sidebars") {
        list_sidebars(&mut cx, window, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("dictation") {
        dictation(&mut cx, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("toasts") {
        toasts(&mut cx, window, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("updates") {
        updates(&mut cx, window, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("note-title") {
        note_title(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("settings") {
        settings_pages(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("language-chips") {
        language_chips(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("note-menu") {
        note_menu(&mut cx, window, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("self-label") {
        self_label(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("meeting-info-self") {
        meeting_info_self(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("header-tabs") {
        header_tabs(&mut cx, window, &runtime, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("sync-versions") {
        sync_versions(&mut cx, window, &out);
        return;
    }
    if std::env::var("ANLG_SCREENS_ONLY").as_deref() == Ok("star-prompt") {
        star_prompt(&mut cx, window, &out);
        return;
    }

    capture(&mut cx, window, &out, "main");
    type_text(&mut cx, window, &["secondary-k"]);
    capture(&mut cx, window, &out, "search");
    type_text(&mut cx, window, &["s", "y", "n", "c"]);
    capture(&mut cx, window, &out, "search-query");
    type_text(&mut cx, window, &["x"]);
    capture(&mut cx, window, &out, "search-none");
    type_text(&mut cx, window, &["escape"]);
    click(&mut cx, window, 90., 23.);
    capture(&mut cx, window, &out, "sidebar-collapsed");
    click(&mut cx, window, 90., 23.);
    pointer(&mut cx, window, 700., 590.);
    scroll(&mut cx, window, -260.);
    capture(&mut cx, window, &out, "timeline-scrolled");
    scroll(&mut cx, window, 1000.);
    chat(&mut cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(&mut cx, window, &out, "chat-empty");
    chat(&mut cx, window, |chat, _, cx| chat.toggle_history(cx));
    capture(&mut cx, window, &out, "chat-history");
    chat(&mut cx, window, |chat, _, cx| {
        chat.select_group("g-launch".into(), cx)
    });
    capture(&mut cx, window, &out, "chat-thread");
    chat(&mut cx, window, |chat, _, cx| {
        chat.select_group("g-hiring".into(), cx)
    });
    capture(&mut cx, window, &out, "chat-activity");
    chat(&mut cx, window, |chat, _, cx| {
        chat.select_group("g-launch".into(), cx)
    });
    chat(&mut cx, window, |chat, window, cx| {
        chat.event(ChatEvent::OpenRightPanel, window, cx)
    });
    capture(&mut cx, window, &out, "chat-right");
    chat(&mut cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    chat_composer(&mut cx, window, &runtime, &out);
    open(&mut cx, window, Route::Session(SessionId("s-sync".into())));
    click(&mut cx, window, 888., 23.);
    capture(&mut cx, window, &out, "note-menu");
    open(
        &mut cx,
        window,
        Route::Session(SessionId("s-critique".into())),
    );
    capture(&mut cx, window, &out, "note-summary");
    click(&mut cx, window, 781., 23.);
    capture(&mut cx, window, &out, "note-memos");
    click(&mut cx, window, 818., 23.);
    capture(&mut cx, window, &out, "note-transcript");
    type_text(&mut cx, window, &["secondary-\\"]);
    capture(&mut cx, window, &out, "note-sidebar-shown");
    type_text(&mut cx, window, &["secondary-\\"]);
    open(
        &mut cx,
        window,
        Route::Session(SessionId("s-customer".into())),
    );
    click(&mut cx, window, 850., 117.);
    type_text(&mut cx, window, &["space", "/"]);
    capture(&mut cx, window, &out, "note-slash");
    type_text(&mut cx, window, &["escape", "backspace", "backspace"]);
    for id in ["s-hiring", "s-pricing", "s-offsite", "s-customer", "s-sync"] {
        open(&mut cx, window, Route::Session(SessionId(id.into())));
    }
    type_text(&mut cx, window, &["secondary-k"]);
    capture(&mut cx, window, &out, "search-recent");
    type_text(&mut cx, window, &["down", "down"]);
    capture(&mut cx, window, &out, "search-keyboard");
    type_text(&mut cx, window, &["escape"]);
    meeting(&mut cx, window, &runtime, profile.path(), &out);
    transcript_files(&mut cx, window, profile.path(), &out);
    dictation(&mut cx, &out);
    contacts(&mut cx, window, &out);
    timeline_details(&mut cx, window, &out);
    calendar_depth(&mut cx, window, &out);
    note_depth(&mut cx, window, &out);
    toasts(&mut cx, window, &out);
    meeting_records(&mut cx, window, &runtime, profile.path(), &out);
    locks(&mut cx, window, &runtime, &out);
    note_header(&mut cx, window, &out);
    note_windows(&mut cx, window, &out);
    find_replace(&mut cx, window, &out);
    for (name, route) in [
        ("note", Route::Session(SessionId("s-sync".into()))),
        (
            "note-markdown",
            Route::Session(SessionId("s-korean".into())),
        ),
        (
            "note-typography",
            Route::Session(SessionId("s-typography".into())),
        ),
        ("note-empty", Route::Session(SessionId("s-welcome".into()))),
        ("calendar", Route::Calendar),
        ("templates", Route::Templates),
        ("folders", Route::Folders),
        ("automations", Route::Automations),
        ("settings", Route::Settings("app".into())),
    ] {
        open(&mut cx, window, route);
        capture(&mut cx, window, &out, name);
        if name == "folders" {
            templates_and_folders(&mut cx, window, &out);
        }
        if name == "automations" {
            automations(&mut cx, window, &out);
        }
    }
    settings_pages(&mut cx, window, &runtime, &out);
    developers(&mut cx, window, &runtime, &out);
    chat_edits(&mut cx, window, &runtime, &out);
    detection(&mut cx, window, &out);
    polish(&mut cx, window, &out);
    imports_and_task(&mut cx, window, &out);
    app_links_and_transcript_selection(&mut cx, window, &out);
    ai_features(&mut cx, window, &runtime, profile.path(), &out);
    zoom(&mut cx, window, &out);
    memo_templates_narrow(&mut cx, window, &runtime, &out);
    capture_onboarding(&mut cx, window, &out);
}

fn navigation(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    let toggle_sidebar = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| {
            window
                .update(cx, |root, _, cx| {
                    root.workspace()
                        .clone()
                        .update(cx, |workspace, cx| workspace.toggle_sidebar(cx))
                })
                .unwrap()
        });
        settle(cx);
    };
    let resize = |cx: &mut HeadlessAppContext, width: f32| {
        cx.update_window(window.into(), |_, window, cx| {
            window.resize(size(px(width), px(WINDOW.1)));
            window.bounds_changed(cx);
        })
        .unwrap();
        settle(cx);
    };
    #[cfg(all(target_os = "linux", debug_assertions))]
    {
        use desktop_gpui::application::DesktopDecorations;
        use gpui::{Decorations, WindowButtonLayout};
        open(cx, window, Route::Home);
        let client = Decorations::Client {
            tiling: Default::default(),
        };
        for (name, decorations, layout) in [
            ("title-bar-gnome", client, "appmenu:close"),
            ("title-bar-left", client, "close,minimize,maximize:"),
            ("title-bar-server", Decorations::Server, "appmenu:close"),
        ] {
            cx.update(|cx| {
                cx.set_global(DesktopDecorations(
                    decorations,
                    WindowButtonLayout::parse(layout).unwrap(),
                ));
                cx.refresh_windows();
            });
            capture(cx, window, out, name);
        }
        cx.update(|cx| {
            cx.set_global(DesktopDecorations(
                client,
                WindowButtonLayout::parse("appmenu:close").unwrap(),
            ))
        });
        pointer(cx, window, WINDOW.0 - 20., 20.);
        capture(cx, window, out, "title-bar-gnome-hover");
        pointer(cx, window, 600., 30.);
        cx.update(|cx| cx.remove_global::<DesktopDecorations>());
    }
    for (name, route) in [
        ("nav-home", Route::Home),
        ("nav-note", Route::Session(SessionId("s-sync".into()))),
        ("nav-calendar", Route::Calendar),
        ("nav-templates", Route::Templates),
        ("nav-folders", Route::Folders),
        ("nav-folder", Route::Folder("f-northwind".into())),
    ] {
        open(cx, window, route);
        capture(cx, window, out, name);
    }
    open(cx, window, Route::Home);
    pointer(cx, window, 60., 95.);
    capture(cx, window, out, "nav-home-hover");
    click(
        cx,
        window,
        186.,
        if cfg!(target_os = "macos") { 23. } else { 58. },
    );
    pointer(cx, window, 600., 30.);
    capture(cx, window, out, "nav-new-folder");
    type_text(cx, window, &["w", "o", "r", "k"]);
    capture(cx, window, out, "nav-new-folder-typed");
    type_text(cx, window, &["escape"]);
    open(cx, window, Route::Home);
    scroll(cx, window, -640.);
    scroll(cx, window, -40.);
    capture(cx, window, out, "nav-home-scrolled");
    home_top(cx, window);
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    toggle_sidebar(cx);
    capture(cx, window, out, "nav-note-sidebar-shown");
    open(cx, window, Route::Home);
    toggle_sidebar(cx);
    capture(cx, window, out, "nav-home-collapsed");
    toggle_sidebar(cx);
    resize(cx, 640.);
    home_top(cx, window);
    capture(cx, window, out, "nav-home-narrow");
    resize(cx, 500.);
    capture(cx, window, out, "nav-home-min");
    resize(cx, WINDOW.0);
    toggle_sidebar(cx);
    script(
        runtime,
        "UPDATE calendars SET enabled = 0;
        UPDATE events SET deleted_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
        WHERE julianday(COALESCE(NULLIF(ended_at, ''), started_at)) > julianday('now');",
    );
    settle(cx);
    capture(cx, window, out, "nav-home-no-upcoming");
    open(cx, window, Route::settings("app"));
    capture(cx, window, out, "nav-settings");
}

fn drawer(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    let toggle = if cfg!(target_os = "macos") {
        (90., 23.)
    } else if cfg!(target_os = "windows") {
        (22., 63.)
    } else {
        (22., 23.)
    };
    let resize = |cx: &mut HeadlessAppContext, width: f32| {
        cx.update_window(window.into(), |_, window, cx| {
            window.resize(size(px(width), px(WINDOW.1)));
            window.bounds_changed(cx);
        })
        .unwrap();
        settle(cx);
    };
    open(cx, window, Route::Home);
    for width in [704., 1280.] {
        resize(cx, width);
        home_top(cx, window);
        pointer(cx, window, width - 40., 300.);
        capture(cx, window, out, &format!("drawer-{width}-closed"));
        pointer(cx, window, toggle.0, toggle.1);
        capture(cx, window, out, &format!("drawer-{width}-peek"));
        pointer(cx, window, 120., 200.);
        capture(cx, window, out, &format!("drawer-{width}-peek-inside"));
        click(cx, window, toggle.0, toggle.1);
        pointer(cx, window, width - 40., 300.);
        capture(cx, window, out, &format!("drawer-{width}-pinned"));
        type_text(cx, window, &["escape"]);
        capture(cx, window, out, &format!("drawer-{width}-dismissed"));
    }
    resize(cx, 704.);
    pointer(cx, window, 664., 300.);
    let window_handle: AnyWindowHandle = window.into();
    cx.update_window(window_handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let keystroke =
            gpui::Keystroke::parse_with_os("secondary-\\", cx.platform_info().os).unwrap();
        window.dispatch_keystroke(keystroke, cx);
    })
    .unwrap();
    cx.run_until_parked();
    for frame in 0..8 {
        capture(cx, window, out, &format!("drawer-motion-{frame}"));
        cx.advance_clock(Duration::from_millis(24));
        cx.run_until_parked();
    }
    settle(cx);
    type_text(cx, window, &["escape"]);
}

fn list_sidebars(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    for (name, route) in [
        ("list-sidebar-main", Route::Home),
        ("list-sidebar-folders", Route::Folders),
        ("list-sidebar-templates", Route::Templates),
        ("list-sidebar-automations", Route::Automations),
        ("list-sidebar-contacts", Route::Contacts),
    ] {
        open(cx, window, route);
        capture(cx, window, out, name);
    }
}

fn language_chips(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    open(cx, window, Route::Settings("app".into()));
    scroll_content(cx, window, -400.);
    capture(cx, window, out, "language-chips-empty");
    sql(
        runtime,
        r#"INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('spoken_languages', '"[\"ko\"]"')"#,
    );
    settle(cx);
    capture(cx, window, out, "language-chips-one");
    click(cx, window, 700., 210.);
    write(cx, window, "x");
    capture(cx, window, out, "language-chips-typed");
    sql(
        runtime,
        r#"INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('spoken_languages', '"[\"ko\",\"ja\",\"de\",\"fr\",\"es\",\"pt\",\"it\",\"nl\",\"sv\"]"')"#,
    );
    settle(cx);
    capture(cx, window, out, "language-chips-wrapped");
}

fn star_prompt(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    let frame = |cx: &mut HeadlessAppContext, event: PlatformInput| {
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_event(event, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    let step = Duration::from_millis(40);
    capture(cx, window, out, "star-prompt-rest");
    frame(
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(STAR_PROMPT_STAR.0), px(STAR_PROMPT_STAR.1)),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
    );
    for at in (0..=320).step_by(40) {
        capture(cx, window, out, &format!("star-prompt-hover-{at:03}ms"));
        cx.advance_clock(step);
        cx.run_until_parked();
    }
    let position = point(px(STAR_PROMPT_STAR.0), px(STAR_PROMPT_STAR.1));
    frame(
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
    );
    frame(
        cx,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    );
    for at in (0..=480).step_by(40) {
        capture(cx, window, out, &format!("star-prompt-click-{at:03}ms"));
        cx.advance_clock(step);
        cx.run_until_parked();
    }
}

fn header_tabs(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    open(cx, window, Route::Session(SessionId("s-vendor".into())));
    capture(cx, window, out, "header-tabs-summary");
    click(cx, window, TRANSCRIPT_TAB_AFTER.0, TRANSCRIPT_TAB_AFTER.1);
    capture(cx, window, out, "header-tabs-transcript");
    pointer(cx, window, 455., 300.);
    sql(
        runtime,
        "UPDATE sessions SET title = 'Vendor review with Northwind procurement, security, legal and finance on the analytics renewal' WHERE id = 's-vendor'",
    );
    open(cx, window, Route::Session(SessionId("s-critique".into())));
    open(cx, window, Route::Session(SessionId("s-vendor".into())));
    capture(cx, window, out, "header-tabs-long");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::OpenRightPanel, window, cx)
    });
    capture(cx, window, out, "header-tabs-chat-docked");
    for (width, docked) in [(820., true), (740., true), (500., true), (420., false)] {
        if !docked {
            chat(cx, window, |chat, window, cx| {
                chat.event(ChatEvent::Close, window, cx)
            });
        }
        cx.update_window(window.into(), |_, window, cx| {
            window.resize(size(px(width), px(WINDOW.1)));
            window.bounds_changed(cx);
        })
        .unwrap();
        settle(cx);
        let name = if docked {
            format!("header-tabs-chat-docked-{width}")
        } else {
            format!("header-tabs-{width}")
        };
        capture(cx, window, out, &name);
    }
}

fn self_label(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    sql(
        runtime,
        r#"INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('self_human_id', '"00000000-0000-0000-0000-000000000000"')"#,
    );
    open(cx, window, Route::Session(SessionId("s-vendor".into())));
    click(cx, window, TRANSCRIPT_TAB_AFTER.0, TRANSCRIPT_TAB_AFTER.1);
    capture(cx, window, out, "self-label-transcript");
    click(cx, window, 44., 152.);
    capture(cx, window, out, "self-label-speaker");
    type_text(cx, window, &["escape"]);
    let standup = SessionId("s-standup".into());
    let mut live = LiveMeeting::new(standup.clone(), SessionMode::Active);
    live.segments = live_segments().into();
    set_live(cx, Some(live));
    open(cx, window, Route::Session(standup));
    click(cx, window, TRANSCRIPT_TAB_LIVE.0, TRANSCRIPT_TAB_LIVE.1);
    capture(cx, window, out, "self-label-live-transcript");
    floating(cx, out, "self-label-floating", true, false);
}

fn meeting_info_self(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    script(
        runtime,
        r#"INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('self_human_id', '"00000000-0000-0000-0000-000000000000"');
        INSERT INTO events (id, calendar_id, title, started_at, ended_at, provider, participants_json)
        VALUES ('evt-ops-sync', 'cal-work', 'Ops sync',
          strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-2 days', 'start of day', '+15 hours'),
          strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-2 days', 'start of day', '+15 hours', '+30 minutes'),
          'apple',
          '[{"name":"Maya Chen","email":"maya@northwind.example"},{"name":"Alex Rivera","email":"alex@lumen.example","is_current_user":true}]');
        INSERT INTO sessions (id, title, created_at, event_id, event_json, folder_path)
        VALUES ('s-ops-sync', 'Ops sync', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-2 days'), 'evt-ops-sync',
          json_object('title', 'Ops sync',
            'started_at', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-2 days', 'start of day', '+15 hours'),
            'ended_at', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-2 days', 'start of day', '+15 hours', '+30 minutes')),
          '');
        INSERT INTO session_participants (id, session_id, human_id, display_name, email, source)
        VALUES ('sp-ops-maya', 's-ops-sync', 'h-maya', 'Maya Chen', 'maya@northwind.example', 'auto');"#,
    );
    open(cx, window, Route::Session(SessionId("s-ops-sync".into())));
    click(cx, window, 888., 23.);
    click(cx, window, 800., 65.);
    capture(cx, window, out, "meeting-info-self");
}

#[cfg(debug_assertions)]
fn startup_error(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    release: futures::channel::oneshot::Sender<desktop_runtime::Result<()>>,
    out: &std::path::Path,
) {
    open(cx, window, Route::settings("app"));
    release
        .send(Err(ServiceError::Failed("disk is full".into())))
        .unwrap();
    settle(cx);
    capture(cx, window, out, "startup-error");
}

fn zoom(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, out: &std::path::Path) {
    use desktop_gpui::dictation::{
        controller::Phase,
        overlay::{self, DictationBar, Panel},
    };
    let main: AnyWindowHandle = window.into();
    let real = size(px(WINDOW.0), px(WINDOW.1));
    for (factor, route, name) in [
        (
            0.5,
            Route::Session(SessionId("s-sync".into())),
            "zoom-50-note",
        ),
        (
            1.5,
            Route::Session(SessionId("s-sync".into())),
            "zoom-150-note",
        ),
        (
            2.,
            Route::Session(SessionId("s-sync".into())),
            "zoom-200-note",
        ),
        (
            3.,
            Route::Session(SessionId("s-sync".into())),
            "zoom-300-note",
        ),
        (1.5, Route::Calendar, "zoom-150-calendar"),
        (1.5, Route::Settings("app".into()), "zoom-150-settings"),
    ] {
        open(cx, window, route);
        zoom_window(cx, main, real, factor);
        shoot(cx, main, out, name);
    }
    zoom_window(cx, main, real, 1.);

    let before = cx.update(|cx| cx.windows());
    let id = SessionId("s-sync".into());
    cx.update(|cx| {
        window
            .update(cx, |root, _, cx| {
                root.workspace().update(cx, |_, cx| {
                    cx.emit(desktop_gpui::workspace::WorkspaceAction::OpenNoteWindow(id))
                })
            })
            .unwrap()
    });
    settle(cx);
    let note = cx
        .update(|cx| cx.windows())
        .into_iter()
        .find(|candidate| !before.contains(candidate))
        .expect("the note opens in a new window");
    let real = cx
        .update_window(note, |_, window, _| window.bounds().size)
        .unwrap();
    zoom_window(cx, note, real, 1.5);
    shoot(cx, note, out, "zoom-150-note-window");
    cx.update_window(note, |_, window, _| window.remove_window())
        .unwrap();

    let panel = Panel {
        owner: "system-dictation:screens".into(),
        phase: Phase::Recording,
        amplitude: 0.45,
        microphone: "Default microphone".into(),
        preview_enabled: true,
        text: "Let's move the launch review to Thursday so design can join, and".into(),
        partial: "send the agenda to".into(),
        expanded: true,
        ..Panel::default()
    };
    let size = cx.update(|cx| zoom::window_size(overlay::size(&panel, cx), cx));
    let bar = cx
        .open_window(size, move |_, cx| cx.new(|_| DictationBar::new(panel)))
        .unwrap();
    zoom_window(cx, bar.into(), size, 1.5);
    shoot(cx, bar.into(), out, "zoom-150-dictation");
    cx.update_window(bar.into(), |_, window, _| window.remove_window())
        .unwrap();

    let mut live = LiveMeeting::new(SessionId("s-standup".into()), SessionMode::Active);
    live.amplitude = 0.35;
    set_live(cx, Some(live));
    let state = cx.update(|cx| LiveState::global(cx).unwrap());
    let shows = cx.update(|cx| state.read(cx).current().is_some_and(shows_expand));
    let size = cx.update(|cx| zoom::window_size(container_size(false, shows), cx));
    let bar = cx
        .open_window(size, move |_, cx| cx.new(|cx| FloatingBar::new(state, cx)))
        .unwrap();
    zoom_window(cx, bar.into(), size, 1.5);
    shoot(cx, bar.into(), out, "zoom-150-floating");
    cx.update_window(bar.into(), |_, window, _| window.remove_window())
        .unwrap();
    set_live(cx, None);
    cx.update(|cx| zoom::set(1., cx));
    settle(cx);
}

fn zoom_window(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    real: gpui::Size<gpui::Pixels>,
    factor: f32,
) {
    cx.update(|cx| zoom::set(factor, cx));
    cx.update_window(window, |_, _, _| {}).unwrap();
    cx.update_window(window, |_, window, cx| {
        window.resize(real.map(|length| length / factor));
        window.bounds_changed(cx);
        window.set_scale_factor(2. * factor);
        window.resize(real);
    })
    .unwrap();
    settle(cx);
}

fn app_links_and_transcript_selection(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    click(cx, window, 90., 23.);
    open(cx, window, Route::Session(SessionId("s-links".into())));
    capture(cx, window, out, "note-app-links");
    open(cx, window, Route::Session(SessionId("s-vendor".into())));
    click(cx, window, TRANSCRIPT_TAB_AFTER.0, TRANSCRIPT_TAB_AFTER.1);
    click(cx, window, 777., 23.);
    click(cx, window, 20., 460.);
    click(cx, window, 20., 529.);
    capture(cx, window, out, "transcript-selection-bar");
    click(cx, window, 393., 521.);
    capture(cx, window, out, "transcript-selection-speaker");
    type_text(cx, window, &["escape"]);
    click(cx, window, 777., 23.);
}

fn settings_pages(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    let chrome = if cfg!(target_os = "windows") { 40. } else { 0. };
    for page in [
        "insights",
        "appearance",
        "notifications",
        "shortcuts",
        "transcription",
        "intelligence",
        "dictation",
        "meetings",
        "imports",
        "privacy",
        "permissions",
        "developers",
    ] {
        open(cx, window, Route::Settings(page.into()));
        capture(cx, window, out, &format!("settings-{page}"));
        if page == "shortcuts" {
            scroll_content(cx, window, -600.);
            capture(cx, window, out, "settings-shortcuts-scrolled");
            scroll_content(cx, window, -1200.);
            capture(cx, window, out, "settings-shortcuts-end");
            scroll_content(cx, window, 1800.);
        }
        if page == "meetings" {
            click(cx, window, 100., chrome + 75.);
            capture(cx, window, out, "settings-search-focused");
            click(cx, window, 600., chrome + 23.);
        }
        if page == "transcription" {
            provider_menus(cx, window, runtime, out);
            click(cx, window, 774., chrome + 228.);
            capture(cx, window, out, "settings-provider-search-focused");
            click(cx, window, 600., chrome + 23.);
            click(cx, window, 835., chrome + 23.);
            capture(cx, window, out, "settings-transcription-add-model");
            click(cx, window, 580., chrome + 496.);
        }
    }
}

fn provider_menus(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    click(cx, window, 350., 170.);
    capture(cx, window, out, "settings-transcription-provider-menu");
    type_text(cx, window, &["escape"]);
    click(cx, window, 350., 170.);
    click(cx, window, 350., 389.);
    click(cx, window, 700., 170.);
    capture(cx, window, out, "settings-transcription-model-menu");
    type_text(cx, window, &["escape"]);
    sql(
        runtime,
        "DELETE FROM app_settings WHERE id IN ('current_stt_provider', 'current_stt_model', 'ai_provider:stt:deepgram')",
    );
}

struct NoFiles;

impl desktop_gpui::meeting::upload::Files for NoFiles {
    fn pick(
        &self,
        _: desktop_gpui::platform::dialogs::Picker,
        _: &mut gpui::App,
    ) -> futures::future::LocalBoxFuture<'static, desktop_runtime::Result<Option<PathBuf>>> {
        Box::pin(async { Ok(None) })
    }

    fn open_folder(&self, _: &std::path::Path, _: &mut gpui::App) {}
}

static BRIEF_GATE: std::sync::LazyLock<tokio::sync::watch::Sender<bool>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::Sender::new(false));
static SUMMARY_GATE: std::sync::LazyLock<tokio::sync::watch::Sender<bool>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::Sender::new(false));

fn gated(
    first: &'static str,
    rest: &'static str,
    gate: &'static tokio::sync::watch::Sender<bool>,
) -> futures::stream::BoxStream<
    'static,
    desktop_runtime::Result<desktop_gpui::meeting::ai::ProviderEvent>,
> {
    use desktop_gpui::meeting::ai::ProviderEvent;
    use futures::StreamExt;
    let mut open = gate.subscribe();
    let rest = futures::stream::once(async move {
        let _ = open.wait_for(|open| *open).await;
        Ok(ProviderEvent::Text(rest.into()))
    });
    futures::stream::iter([Ok(ProviderEvent::Text(first.into()))])
        .chain(rest)
        .boxed()
}

struct ScreensModel;

impl desktop_gpui::meeting::ai::ProviderAdapter for ScreensModel {
    fn stream(
        &self,
        request: desktop_gpui::meeting::ai::Request,
    ) -> futures::future::BoxFuture<
        'static,
        desktop_runtime::Result<
            futures::stream::BoxStream<
                'static,
                desktop_runtime::Result<desktop_gpui::meeting::ai::ProviderEvent>,
            >,
        >,
    > {
        let structured = request.structured.is_some();
        Box::pin(async move {
            Ok(if structured {
                gated(
                    r#"{"opener": "Confirm the 15% annual discount holds through Q3", "bullets": ["Maya owns the revised pricing page copy", "#,
                    r#""Legal still has to approve the reseller terms", "Listen for whether Sam needs the discount in writing"]}"#,
                    &BRIEF_GATE,
                )
            } else {
                gated(
                    "## Vendor terms\n\n- Globex offered net-60 payment terms for the annual contract.\n- Support moves to a shared Slack channel next month.\n",
                    "\n## Next steps\n\n- Send the signed order form by Friday.",
                    &SUMMARY_GATE,
                )
            })
        })
    }
}

fn ai_features(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    profile: &std::path::Path,
    out: &std::path::Path,
) {
    script(runtime, include_str!("screens/late/ai-features.sql"));
    let copy = out.join("ai-features.sqlite");
    let _ = std::fs::remove_file(&copy);
    let copy = copy.to_string_lossy().into_owned();
    let reply = runtime
        .submit(move |services| async move {
            sqlx::query("VACUUM INTO ?")
                .bind(copy)
                .execute(services.db.pool())
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
    cx.update(|cx| {
        use desktop_gpui::meeting::{ai, ai_view::AiViewServices, context, tools};
        let approvals = tools::Approvals::default();
        cx.set_global(AiViewServices {
            ai: Arc::new(
                ai::AiServices::new(
                    runtime.clone(),
                    Arc::new(|_| {
                        Box::pin(async {
                            Ok(Arc::new(ScreensModel) as Arc<dyn ai::ProviderAdapter>)
                        })
                    }),
                    tools::executor(runtime.clone(), approvals.clone()),
                    Arc::new(|_| false),
                )
                .unwrap(),
            ),
            context: context::resolver(runtime.clone()),
            approvals,
        });
    });
    open(
        cx,
        window,
        Route::Session(SessionId("s-ai-followup".into())),
    );
    capture(cx, window, out, "ai-brief-suggestion");
    click(cx, window, 888., 23.);
    click(cx, window, MEETING_INFO.0, MEETING_INFO.1);
    capture(cx, window, out, "ai-meeting-info");
    click(cx, window, ENHANCE_SAM.0, ENHANCE_SAM.1);
    capture(cx, window, out, "ai-contact-enhanced");
    type_text(cx, window, &["escape"]);
    click(cx, window, BRIEF.0, BRIEF.1);
    capture(cx, window, out, "ai-brief-streaming");
    BRIEF_GATE.send_replace(true);
    settle(cx);
    capture(cx, window, out, "ai-brief");

    let recording = profile.join("Vendor call.wav");
    std::fs::write(&recording, wav(8)).unwrap();
    let words = "Globex offered net sixty payment terms for the annual contract and support moves to a shared Slack channel next month so please send the signed order form by Friday";
    let transcriber: Transcriber = Arc::new(
        move |_: SessionId,
              _: PathBuf,
              progress: Progress,
              _: Warn,
              _: CancellationToken|
              -> Pending {
            use owhisper_interface::batch::{Alternatives, Channel, Response, Results, Word};
            let response = Response {
                metadata: serde_json::json!({}),
                results: Results {
                    channels: vec![Channel {
                        alternatives: vec![Alternatives {
                            transcript: words.into(),
                            confidence: 1.,
                            words: words
                                .split(' ')
                                .enumerate()
                                .map(|(index, word)| Word {
                                    word: word.to_lowercase(),
                                    start: index as f64 * 0.3,
                                    end: index as f64 * 0.3 + 0.25,
                                    confidence: 1.,
                                    channel: 0,
                                    speaker: Some(index / 12 % 2),
                                    punctuated_word: Some(word.into()),
                                })
                                .collect(),
                        }],
                    }],
                },
            };
            progress(1.);
            Box::pin(async move {
                Ok(Transcription {
                    response,
                    provider: "deepgram".into(),
                    model: "nova-3".into(),
                    coverage: None,
                })
            })
        },
    );
    cx.update(|cx| cx.set_global(TranscriberGlobal(transcriber)));
    let upload = SessionId("s-blank-upload".into());
    open(cx, window, Route::Session(upload.clone()));
    cx.update(|cx| {
        let uploads = desktop_gpui::meeting::upload::Uploads::global(cx);
        uploads.update(cx, |uploads, cx| {
            uploads.drop_audio(runtime, upload.clone(), recording.clone(), cx)
        });
    });
    settle(cx);
    settle(cx);
    capture(cx, window, out, "ai-upload-summary");
    SUMMARY_GATE.send_replace(true);
    let saved = || {
        let reply = runtime
            .submit(|services| async move {
                services
                    .executor
                    .execute(
                        "SELECT id FROM session_documents WHERE session_id = 's-blank-upload' AND body LIKE '%Next steps%'".into(),
                        vec![],
                    )
                    .await
                    .map_err(|error| ServiceError::Failed(error.to_string().into()))
            })
            .unwrap();
        !futures::executor::block_on(reply.receive())
            .unwrap()
            .is_empty()
    };
    assert!(
        (0..30).any(|_| {
            settle(cx);
            saved()
        }),
        "the generated summary was never saved"
    );
    settle(cx);
    capture(cx, window, out, "ai-upload-summary-saved");

    script(
        runtime,
        "DELETE FROM session_participants WHERE id IN ('sp-ai-maya', 'sp-ai-sam');
         DELETE FROM sessions WHERE id = 's-ai-followup';
         DELETE FROM events WHERE id = 'evt-ai-followup';
         DELETE FROM humans WHERE id = 'h-ai-sam';
         DELETE FROM session_documents WHERE id = 'd-ai-pricing-summary' OR session_id IN ('s-ai-followup', 's-blank-upload');
         DELETE FROM transcripts WHERE session_id = 's-blank-upload';",
    );
}

const BRIEF: (f32, f32) = (150., 150.);
const MEETING_INFO: (f32, f32) = (790., 64.);
const ENHANCE_SAM: (f32, f32) = (589., 199.);
fn toasts(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    use desktop_gpui::application::toasts::{self, Toast};
    past_notes(cx, window);
    right_click(cx, window, 335., 207.);
    type_text(cx, window, &["down", "down", "enter"]);
    capture(cx, window, out, "toast-undo");
    pointer(cx, window, 734., 560.);
    capture(cx, window, out, "toast-undo-hover");
    click(cx, window, 858., 561.);
    capture(cx, window, out, "toast-undo-restored");
    past_notes(cx, window);
    modified_click(cx, window, 335., 152.);
    modified_click(cx, window, 335., 207.);
    type_text(cx, window, &["backspace"]);
    capture(cx, window, out, "delete-confirm");
    type_text(cx, window, &["escape"]);
    click(cx, window, 895., 150.);
    cx.update(|cx| {
        toasts::show(Toast::success("Note copied to clipboard").id("copied"), cx);
        toasts::show(
            Toast::error("Could not delete this note. Please try again.").id("failed"),
            cx,
        );
    });
    pointer(cx, window, 600., 30.);
    capture(cx, window, out, "toast-stack");
    pointer(cx, window, 734., 560.);
    capture(cx, window, out, "toast-stack-hover");
    cx.update(|cx| {
        toasts::dismiss("copied", cx);
        toasts::dismiss("failed", cx);
    });
    pointer(cx, window, 600., 30.);
    for (name, toast) in [
        (
            "toast-gauge",
            Toast::info("Note deleted")
                .id("undo")
                .duration(Duration::from_secs(5))
                .dismissible(false)
                .action("Undo", |_, _| {}),
        ),
        (
            "toast-info",
            Toast::info("Updated to Wavesync 2.0.14")
                .id("updated:2.0.14")
                .action("What's new", |_, _| {}),
        ),
        (
            "toast-success",
            Toast::success("Note copied to clipboard").id("copied"),
        ),
        (
            "toast-warning",
            Toast::warning("Recording saved without a transcript")
                .id("capture-setup")
                .description("Transcription isn't set up. Choose a provider in Settings.")
                .action("Open Settings", |_, _| {}),
        ),
        (
            "toast-error",
            Toast::error("Could not delete this note. Please try again.").id("failed"),
        ),
        (
            "toast-loading",
            Toast::loading("Downloading Wavesync 2.0.15 (42%)").id("desktop-update:2.0.15"),
        ),
        (
            "toast-sticky",
            Toast::error("Your session has expired. Sign in again to reconnect.")
                .id("session-expired")
                .action("Sign in again", |_, _| {})
                .sticky(),
        ),
    ] {
        let id = toast.id_ref().clone();
        cx.update(|cx| toasts::show(toast, cx));
        pointer(cx, window, 600., 30.);
        capture(cx, window, out, name);
        cx.update(|cx| toasts::dismiss(&id, cx));
        pointer(cx, window, 600., 30.);
    }
}

fn past_notes(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>) {
    open(cx, window, Route::Home);
    home_top(cx, window);
    for _ in 0..3 {
        scroll(cx, window, -120.);
    }
}

fn home_top(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>) {
    for _ in 0..3 {
        scroll(cx, window, 5000.);
    }
}

fn modified_click(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    x: f32,
    y: f32,
) {
    let position = point(px(x), px(y));
    let modifiers = Modifiers::command();
    input(
        cx,
        window,
        [
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers,
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers,
                click_count: 1,
            }),
        ],
    );
}

fn detection(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Settings("meetings".into()));
    click(cx, window, 100., 105.);
    type_text(cx, window, &["d", "e", "t", "e", "c", "t", "i", "o", "n"]);
    type_text(cx, window, &["escape"]);
    input(
        cx,
        window,
        [PlatformInput::Scroll(ScrollEvent {
            position: point(px(600.), px(300.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        })],
    );
    capture(cx, window, out, "settings-meetings-detection");
    click(cx, window, 600., 540.);
    capture(cx, window, out, "settings-meetings-exclude");
    type_text(cx, window, &["escape"]);
}

fn meeting_records(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    profile: &std::path::Path,
    out: &std::path::Path,
) {
    sql(runtime, include_str!("screens/late/meeting-records.sql"));
    let copy = out.join("meeting-records.sqlite");
    let _ = std::fs::remove_file(&copy);
    let copy = copy.to_string_lossy().into_owned();
    let reply = runtime
        .submit(move |services| async move {
            sqlx::query("VACUUM INTO ?")
                .bind(copy)
                .execute(services.db.pool())
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    capture(cx, window, out, "note-meeting-records");
    wheel(cx, window, (600., 350.), -233.);
    capture(cx, window, out, "note-meeting-records-scrolled");
    sql(
        runtime,
        "UPDATE session_documents SET deleted_at = '2026-11-17T11:00:00Z'
        WHERE kind IN ('meeting_chat', 'meeting_screen')",
    );
    const NOTE: &str = "6b3f7a52-1c4e-4f0a-9d2b-7e5c8a1f3d40";
    sql(
        runtime,
        "INSERT INTO sessions (id, title, created_at, started_at, ended_at, folder_path) VALUES
            ('6b3f7a52-1c4e-4f0a-9d2b-7e5c8a1f3d40', 'Design review', '2026-11-17T10:00:00Z',
             '2026-11-17T10:00:00Z', '', '')",
    );
    sql(
        runtime,
        "INSERT INTO session_documents (id, session_id, kind, body_format, body) VALUES
            ('6b3f7a52-1c4e-4f0a-9d2b-7e5c8a1f3d40', '6b3f7a52-1c4e-4f0a-9d2b-7e5c8a1f3d40',
             'note', 'prosemirror_json',
             '{\"type\":\"doc\",\"content\":[{\"type\":\"paragraph\",\"content\":[{\"type\":\"text\",\"text\":\"Walked through the new onboarding flow.\"}]}]}')",
    );
    let attachments =
        desktop_gpui::editor::AttachmentService::new(runtime.clone(), profile.join("vault"));
    let mut frame = image::RgbaImage::from_pixel(640, 360, image::Rgba([241, 245, 249, 255]));
    for (x, y, pixel) in frame.enumerate_pixels_mut() {
        if (40..600).contains(&x) && (40..90).contains(&y) {
            *pixel = image::Rgba([30, 41, 59, 255]);
        } else if (40..380).contains(&x) && (130..320).contains(&y) {
            *pixel = image::Rgba([99, 102, 241, 255]);
        }
    }
    let mut png = Vec::new();
    frame
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let saved = futures::executor::block_on(attachments.import_bytes(
        SessionId(NOTE.into()),
        "shared-screen-2026-11-17T10-04-00-000Z.png".into(),
        png,
    ))
    .unwrap();
    let id = saved.id.clone();
    let reply = runtime
        .submit(move |services| async move {
            services
                .executor
                .execute_transaction(vec![
                    desktop_gpui::meeting::schedule::records::screen_statement(
                        NOTE,
                        &id,
                        Some(&desktop_gpui::meeting::schedule::apps::MeetingPlatform::Zoom),
                        640,
                        360,
                        "2026-11-17T10:04:00.000Z",
                        9,
                    ),
                ])
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
    open(cx, window, Route::Session(SessionId(NOTE.into())));
    capture(cx, window, out, "note-meeting-records-image");
    sql(
        runtime,
        "UPDATE sessions SET deleted_at = '2026-11-17T11:00:00Z'
        WHERE id = '6b3f7a52-1c4e-4f0a-9d2b-7e5c8a1f3d40'",
    );
    open(cx, window, Route::Session(SessionId("s-sync".into())));
}

struct DecliningAuth;

impl desktop_gpui::platform::device_auth::DeviceAuth for DecliningAuth {
    fn available(&self) -> bool {
        true
    }

    fn authenticate(&self, _: &str) -> futures::channel::oneshot::Receiver<bool> {
        let (sender, receiver) = futures::channel::oneshot::channel();
        let _ = sender.send(false);
        receiver
    }
}

fn locks(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    use desktop_gpui::{application::lock, platform::device_auth};
    cx.update(|cx| {
        cx.set_global(device_auth::Installed(Arc::new(DecliningAuth)));
        lock::refresh_availability(cx);
    });
    sql(
        runtime,
        "UPDATE sessions SET locked = 1 WHERE id = 's-standup'",
    );
    past_notes(cx, window);
    capture(cx, window, out, "lock-timeline");
    right_click(cx, window, 335., 152.);
    capture(cx, window, out, "lock-context-menu");
    type_text(cx, window, &["escape"]);
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    click(cx, window, 888., 23.);
    capture(cx, window, out, "lock-note-menu");
    type_text(cx, window, &["escape"]);
    open(cx, window, Route::Session(SessionId("s-standup".into())));
    capture(cx, window, out, "lock-note");
    sql(
        runtime,
        "INSERT INTO app_settings (id, value_json) VALUES ('lock_app', 'true') ON CONFLICT(id) DO UPDATE SET value_json = 'true'",
    );
    settle(cx);
    capture(cx, window, out, "lock-app");
    sql(
        runtime,
        "UPDATE app_settings SET value_json = 'false' WHERE id = 'lock_app'",
    );
    sql(
        runtime,
        "UPDATE sessions SET locked = 0 WHERE id = 's-standup'",
    );
    cx.update(|cx| {
        cx.remove_global::<device_auth::Installed>();
        lock::refresh_availability(cx);
    });
    settle(cx);
}

struct EditingModel;

impl desktop_gpui::meeting::ai::ProviderAdapter for EditingModel {
    fn stream(
        &self,
        request: desktop_gpui::meeting::ai::Request,
    ) -> futures::future::BoxFuture<
        'static,
        desktop_runtime::Result<
            futures::stream::BoxStream<
                'static,
                desktop_runtime::Result<desktop_gpui::meeting::ai::ProviderEvent>,
            >,
        >,
    > {
        use desktop_gpui::meeting::ai::{Part, ProviderEvent};
        use futures::StreamExt;
        let decided = request
            .messages
            .iter()
            .flat_map(|message| &message.parts)
            .any(|part| matches!(part, Part::Tool { .. }));
        let correction = request
            .messages
            .iter()
            .flat_map(|message| &message.parts)
            .any(|part| matches!(part, Part::Text { text } if text.contains("critique notes")));
        Box::pin(async move {
            let event = if decided && correction {
                ProviderEvent::Text("I fixed Mina's name in **Design critique**.".into())
            } else if decided {
                ProviderEvent::Text("I shortened the **Design critique** summary.".into())
            } else if correction {
                ProviderEvent::Tool {
                    call_id: "call-live-correction".into(),
                    name: "apply_session_correction".into(),
                    input: serde_json::json!({"sessionId": "s-critique", "target": "summary", "oldText": "Mina", "newText": "Mina Park", "dictionaryTerms": ["Mina Park"]}),
                }
            } else {
                ProviderEvent::Tool {
                    call_id: "call-live-summary".into(),
                    name: "edit_summary".into(),
                    input: serde_json::json!({"content": "## Decisions\n\n- Ship the simplified onboarding next release.\n- The calendar step stays optional.\n\n## Follow-ups\n\nMina shares updated mocks by Friday."}),
                }
            };
            Ok(futures::stream::iter([Ok(event)]).boxed())
        })
    }
}

fn chat_edits(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    let fixture = include_str!("screens/chat-edits/fixture.sql");
    let reply = runtime
        .submit(move |services| async move {
            sqlx::raw_sql(sqlx::AssertSqlSafe(fixture))
                .execute(services.db.pool())
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    capture(cx, window, out, "note-pending-edits");
    open(cx, window, Route::Edit("p-sync-memo".into()));
    capture(cx, window, out, "edit-review-memo");
    open(cx, window, Route::Edit("p-critique-summary".into()));
    capture(cx, window, out, "edit-review-summary");

    open(cx, window, Route::Home);
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    chat(cx, window, |chat, _, cx| {
        chat.select_group("g-edits".into(), cx)
    });
    capture(cx, window, out, "chat-tools");
    chat(cx, window, |chat, _, cx| {
        chat.toggle_activity("m-edits-2", cx)
    });
    wheel(cx, window, (500., 300.), 5000.);
    capture(cx, window, out, "chat-tools-activity");
    chat(cx, window, |chat, window, cx| {
        chat.new_chat(cx);
        chat.event(ChatEvent::Close, window, cx)
    });

    cx.update(|cx| {
        use desktop_gpui::meeting::{ai, ai_view::AiViewServices, context, tools};
        let approvals = tools::Approvals::default();
        let services = AiViewServices {
            ai: Arc::new(
                ai::AiServices::new(
                    runtime.clone(),
                    Arc::new(|_| {
                        Box::pin(async {
                            Ok(Arc::new(EditingModel) as Arc<dyn ai::ProviderAdapter>)
                        })
                    }),
                    tools::executor(runtime.clone(), approvals.clone()),
                    Arc::new(|_| false),
                )
                .unwrap(),
            ),
            context: context::resolver(runtime.clone()),
            approvals,
        };
        cx.set_global(services);
    });
    open(cx, window, Route::Session(SessionId("s-critique".into())));
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    write(cx, window, "Make the summary shorter");
    type_text(cx, window, &["enter"]);
    capture(cx, window, out, "chat-edit-pending");
    cx.update(|cx| {
        let workspace = window
            .update(cx, |root, _, _| root.workspace().downgrade())
            .unwrap();
        desktop_gpui::workspace::edit_review::decide(
            runtime.clone(),
            workspace,
            "call-live-summary".into(),
            true,
            cx,
        )
        .detach();
    });
    settle(cx);
    capture(cx, window, out, "note-edit-applied");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(cx, window, out, "chat-edit-applied");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });

    open(cx, window, Route::Session(SessionId("s-sync".into())));
    chat(cx, window, |chat, window, cx| {
        chat.new_chat(cx);
        chat.event(ChatEvent::Open, window, cx)
    });
    write(cx, window, "Fix Mina's name in the design critique notes");
    type_text(cx, window, &["enter"]);
    capture(cx, window, out, "chat-correction-pending");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    capture(cx, window, out, "edit-review-correction");
    cx.update(|cx| {
        let workspace = window
            .update(cx, |root, _, _| root.workspace().downgrade())
            .unwrap();
        desktop_gpui::workspace::edit_review::decide(
            runtime.clone(),
            workspace,
            "call-live-correction".into(),
            true,
            cx,
        )
        .detach();
    });
    settle(cx);
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(cx, window, out, "chat-correction-applied");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
}

fn find_replace(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Session(SessionId("s-customer".into())));
    click(cx, window, 850., 117.);
    type_text(cx, window, &["secondary-f"]);
    write(cx, window, "an");
    capture(cx, window, out, "note-find");
    type_text(cx, window, &["enter"]);
    capture(cx, window, out, "note-find-next");
    type_text(cx, window, &["secondary-h"]);
    capture(cx, window, out, "note-find-replace");
    type_text(cx, window, &["escape"]);
    let window_handle: AnyWindowHandle = window.into();
    let handled = cx
        .update_window(window_handle, |root, window, cx| {
            let root = root.downcast::<ApplicationView>().unwrap();
            let focus = root.read(cx).workspace().focus_handle(cx);
            window.focus(&focus, cx);
            window.draw(cx).clear(cx);
            let keystroke =
                gpui::Keystroke::parse_with_os("secondary-h", cx.platform_info().os).unwrap();
            window.dispatch_keystroke(keystroke, cx)
        })
        .unwrap();
    assert!(handled, "⌘H over a note fell through to the app menu");
    settle(cx);
    capture(cx, window, out, "note-replace-from-workspace");
    type_text(cx, window, &["escape"]);
}

fn polish(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Settings("insights".into()));
    pointer(cx, window, 600., 400.);
    input(
        cx,
        window,
        [PlatformInput::Scroll(ScrollEvent {
            position: point(px(600.), px(400.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-1400.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        })],
    );
    capture(cx, window, out, "settings-insights-badges");
    let badge = std::env::var("ANLG_SCREENS_BADGE")
        .ok()
        .and_then(|at| {
            at.split_once(',')
                .map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()))
        })
        .unwrap_or((470., 300.));
    click(cx, window, badge.0, badge.1);
    capture(cx, window, out, "badge-dialog");
    type_text(cx, window, &["escape"]);
    click(cx, window, 94., 23.);
    click(cx, window, 94., 23.);
}

struct Apps(Vec<&'static str>);

impl desktop_gpui::product::local::imports::InstalledApps for Apps {
    fn list(
        &self,
    ) -> desktop_runtime::Result<Vec<desktop_gpui::product::local::imports::InstalledApp>> {
        Ok(self
            .0
            .iter()
            .map(|name| desktop_gpui::product::local::imports::InstalledApp {
                id: (*name).into(),
                name: (*name).into(),
            })
            .collect())
    }
}

struct Github;

impl desktop_gpui::workspace::task::Github for Github {
    fn get(
        &self,
        path: String,
    ) -> futures::future::BoxFuture<'static, desktop_runtime::Result<serde_json::Value>> {
        let value = match path.as_str() {
            "/repos/acme/app/issues/42" => serde_json::json!({
                "title": "Calendar sync drops recurring events", "number": 42, "state": "open",
                "user": {"login": "maya"}, "created_at": "2026-11-02T10:00:00Z", "comments": 2,
                "labels": [{"name": "bug", "color": "d73a4a"}, {"name": "calendar", "color": "0e8a16"}],
                "assignees": [{"login": "jordan"}],
                "body": "Recurring events created in **Outlook** disappear after the second sync.\n\n- Happens on every account\n- Started after 1.4.10",
                "pull_request": null,
            }),
            "/repos/acme/app/issues/42/comments" => serde_json::json!([
                {"user": {"login": "jordan"}, "created_at": "2026-11-03T08:30:00Z", "body": "I can reproduce this with a weekly series."},
                {"user": {"login": "maya"}, "created_at": "2026-11-04T16:10:00Z", "body": "Fix is in #43."},
            ]),
            "/repos/acme/app/issues/43" => serde_json::json!({
                "title": "Keep recurrence rules when syncing", "number": 43, "state": "closed",
                "user": {"login": "maya"}, "created_at": "2026-11-04T15:00:00Z", "comments": 0,
                "labels": [], "assignees": [], "body": null,
                "pull_request": {"merged_at": "2026-11-05T09:00:00Z"},
            }),
            "/repos/acme/app/issues/43/comments" => serde_json::json!([]),
            _ => {
                return Box::pin(async {
                    Err(ServiceError::Failed(
                        "GitHub API returned 404 Not Found".into(),
                    ))
                });
            }
        };
        Box::pin(async move { Ok(value) })
    }
}

fn imports_and_task(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    use desktop_gpui::product::local::imports;
    cx.update(|cx| {
        cx.set_global(imports::InstalledAppsOverride(Arc::new(Apps(vec![
            "Granola", "Fathom", "Notion", "Krisp", "Otter", "Slack",
        ]))));
    });
    open(cx, window, Route::Settings("imports".into()));
    capture(cx, window, out, "settings-imports-detected");
    click(cx, window, 90., 23.);
    open(
        cx,
        window,
        Route::Task("github_issue:acme/app#42 github_pr:acme/app#43".into()),
    );
    capture(cx, window, out, "task");
}
fn calendar_cell(day: chrono::NaiveDate) -> Option<(f32, f32)> {
    use chrono::Datelike;
    let today = chrono::Local::now().date_naive();
    let days = desktop_gpui::workspace::calendar::month_days(today.with_day(1)?, 0);
    let index = days.iter().position(|candidate| *candidate == day)?;
    let width = (WINDOW.0 - CALENDAR_LEFT) / 7.;
    let height = (WINDOW.1 - CALENDAR_TOP) / (days.len() / 7) as f32;
    Some((
        CALENDAR_LEFT + width * (index % 7) as f32,
        CALENDAR_TOP + height * (index / 7) as f32,
    ))
}

const CALENDAR_LEFT: f32 = 209.;
const CALENDAR_TOP: f32 = 81.;

fn popover_origin(chip: (f32, f32), size: (f32, f32)) -> (f32, f32) {
    (
        chip.0.min(WINDOW.0 - 16. - size.0),
        (chip.1 + 19.).min(WINDOW.1 - 16. - size.1),
    )
}

fn calendar_depth(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    let today = chrono::Local::now().date_naive();
    let critique = (chrono::Utc::now().date_naive() + chrono::Days::new(7))
        .and_hms_opt(6, 0, 0)
        .unwrap()
        .and_utc()
        .with_timezone(&chrono::Local)
        .date_naive();
    let Some(cell) = calendar_cell(critique) else {
        return;
    };
    open(cx, window, Route::Calendar);
    let chip = (cell.0 + 6., cell.1 + 38.);
    click(cx, window, chip.0 + 40., chip.1 + 7.);
    capture(cx, window, out, "calendar-event-popover");
    let main = popover_origin(chip, (320., 197.));
    click(cx, window, main.0 + 160., main.1 + 117.);
    type_text(cx, window, &["R", "e", "s", "e", "a", "r", "c", "h"]);
    capture(cx, window, out, "calendar-folder-picker");
    let picker = popover_origin(chip, (320., 163.));
    click(cx, window, picker.0 + 160., picker.1 + 98.);
    capture(cx, window, out, "calendar-auto-add");
    let prompt = popover_origin(chip, (320., 156.));
    click(cx, window, prompt.0 + 88., prompt.1 + 120.);
    click(cx, window, main.0 + 160., main.1 + 117.);
    capture(cx, window, out, "calendar-manage");
    type_text(cx, window, &["escape"]);
    capture(cx, window, out, "calendar-escape");
    if let Some(cell) = calendar_cell(today) {
        right_click(cx, window, cell.0 + 46., cell.1 + 45.5 + 2. * 17.);
        capture(cx, window, out, "calendar-note-menu");
        type_text(cx, window, &["escape"]);
    }
}

fn right_click(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, x: f32, y: f32) {
    let position = point(px(x), px(y));
    input(
        cx,
        window,
        [
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Right,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Right,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        ],
    );
}

fn timeline_details(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    past_notes(cx, window);
    let mut live = LiveMeeting::new(SessionId("s-standup".into()), SessionMode::Active);
    live.amplitude = 0.35;
    set_live(cx, Some(live));
    pointer(cx, window, 335., 152.);
    capture(cx, window, out, "timeline-live-hover");
    set_live(cx, None);
}

fn note_depth(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Session(SessionId("s-critique".into())));
    click(cx, window, 703., 23.);
    capture(cx, window, out, "summary-picker");
    type_text(cx, window, &["escape"]);
    open(cx, window, Route::Session(SessionId("s-vendor".into())));
    capture(cx, window, out, "summary-generate");
    click(cx, window, TRANSCRIPT_TAB_AFTER.0, TRANSCRIPT_TAB_AFTER.1);
    capture(cx, window, out, "transcript-vendor");
    click(cx, window, 777., 23.);
    capture(cx, window, out, "transcript-edit");
    click(cx, window, 44., 152.);
    capture(cx, window, out, "transcript-speaker");
    type_text(cx, window, &["escape"]);
    click(cx, window, 777., 23.);
    open(cx, window, Route::Session(SessionId("s-intro".into())));
    capture(cx, window, out, "memo-templates");
}

fn memo_templates_narrow(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    let resize = |cx: &mut HeadlessAppContext, width: f32| {
        cx.update_window(window.into(), |_, window, cx| {
            window.resize(size(px(width), px(WINDOW.1)));
            window.bounds_changed(cx);
        })
        .unwrap();
        settle(cx);
    };
    click(cx, window, 94., 23.);
    open(cx, window, Route::Session(SessionId("s-intro".into())));
    resize(cx, 420.);
    capture(cx, window, out, "memo-templates-narrow");
    sql(
        runtime,
        "UPDATE templates SET title = 'Weekly team sync with design, research, platform and customer success' WHERE id = 't-1-sync'",
    );
    settle(cx);
    capture(cx, window, out, "memo-templates-narrow-long");
    sql(
        runtime,
        "UPDATE templates SET title = 'Weekly team sync' WHERE id = 't-1-sync'",
    );
    resize(cx, WINDOW.0);
    click(cx, window, 100., 23.);
}

fn note_header(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    click(cx, window, 888., 23.);
    click(cx, window, 800., 179.);
    capture(cx, window, out, "folder-picker");
    type_text(cx, window, &["n", "e", "w"]);
    capture(cx, window, out, "folder-picker-create");
    type_text(cx, window, &["escape"]);
    click(cx, window, 888., 23.);
    click(cx, window, 800., 65.);
    capture(cx, window, out, "meeting-info");
    click(cx, window, 520., 163.);
    type_text(cx, window, &["p", "r"]);
    capture(cx, window, out, "meeting-info-search");
    type_text(cx, window, &["escape", "escape"]);
    open(cx, window, Route::Session(SessionId("s-hiring".into())));
    click(cx, window, 888., 23.);
    click(cx, window, 800., 65.);
    capture(cx, window, out, "meeting-info-event");
    type_text(cx, window, &["escape"]);
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    click(cx, window, 888., 23.);
    click(cx, window, 800., 211.);
    capture(cx, window, out, "export-modal");
    type_text(cx, window, &["escape"]);
    open(cx, window, Route::Session(SessionId("s-critique".into())));
    right_click(cx, window, 703., 23.);
    capture(cx, window, out, "summary-tab-menu");
    click(cx, window, 700., 400.);
}

fn note_menu(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    capture(cx, window, out, "note-header-filed");
    open(cx, window, Route::Session(SessionId("s-critique".into())));
    capture(cx, window, out, "note-header-summary");
    open(cx, window, Route::Session(SessionId("s-sync".into())));
    click(cx, window, 888., 23.);
    click(cx, window, 800., 179.);
    capture(cx, window, out, "note-menu-move-to");
    type_text(cx, window, &["escape"]);
    for (session, name) in [
        ("s-sync", "note-menu-meeting-info"),
        ("s-hiring", "note-menu-meeting-info-event"),
    ] {
        open(cx, window, Route::Session(SessionId(session.into())));
        click(cx, window, 888., 23.);
        click(cx, window, 800., 65.);
        capture(cx, window, out, name);
        type_text(cx, window, &["escape"]);
    }
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::OpenRightPanel, window, cx)
    });
    click(cx, window, 568., 23.);
    click(cx, window, 480., 65.);
    capture(cx, window, out, "note-menu-meeting-info-chat-docked");
    type_text(cx, window, &["escape"]);
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    for width in [500., 420.] {
        cx.update_window(window.into(), |_, window, cx| {
            window.resize(size(px(width), px(WINDOW.1)));
            window.bounds_changed(cx);
        })
        .unwrap();
        settle(cx);
        click(cx, window, width - 22., 23.);
        click(cx, window, width - 110., 65.);
        capture(cx, window, out, &format!("note-menu-meeting-info-{width}"));
        type_text(cx, window, &["escape"]);
        click(cx, window, width - 22., 23.);
        click(cx, window, width - 110., 243.);
        capture(cx, window, out, &format!("note-menu-move-to-{width}"));
        type_text(cx, window, &["escape"]);
    }
}

fn developers(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    use desktop_gpui::product::local::developers_view::Developers;
    cx.update(|cx| {
        cx.set_global(Developers {
            runtime: runtime.clone(),
        })
    });
    open(cx, window, Route::Settings("developers".into()));
    capture(cx, window, out, "developers");
}

fn meeting(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    profile: &std::path::Path,
    out: &std::path::Path,
) {
    let audio = profile.join("vault/sessions/s-retro");
    std::fs::create_dir_all(&audio).unwrap();
    std::fs::write(audio.join("audio.wav"), wav(60)).unwrap();
    open(cx, window, Route::Session(SessionId("s-retro".into())));
    capture(cx, window, out, "meeting-after");
    click(cx, window, TRANSCRIPT_TAB_AFTER.0, TRANSCRIPT_TAB_AFTER.1);
    capture(cx, window, out, "meeting-after-transcript");

    let standup = SessionId("s-standup".into());
    let mut live = LiveMeeting::new(standup.clone(), SessionMode::Active);
    live.amplitude = 0.35;
    set_live(cx, Some(live.clone()));
    open(cx, window, Route::Session(standup.clone()));
    capture(cx, window, out, "meeting-live-memos");
    click(cx, window, TRANSCRIPT_TAB_LIVE.0, TRANSCRIPT_TAB_LIVE.1);
    capture(cx, window, out, "meeting-listening");
    live.segments = live_segments().into();
    set_live(cx, Some(live.clone()));
    capture(cx, window, out, "meeting-live-transcript");
    floating(cx, out, "floating-compact", false, false);
    floating(cx, out, "floating-hover", false, true);
    floating(cx, out, "floating-expanded", true, false);
    sql(
        runtime,
        "INSERT INTO humans (id, name) VALUES ('h-standup-ana', 'Ana Lima')",
    );
    sql(
        runtime,
        "INSERT INTO session_participants (id, session_id, human_id, source) VALUES ('p-standup-ana', 's-standup', 'h-standup-ana', 'auto')",
    );
    settle(cx);
    capture(cx, window, out, "meeting-live-transcript-participant");
    floating(cx, out, "floating-expanded-participant", true, false);
    sql(
        runtime,
        "UPDATE session_participants SET deleted_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = 'p-standup-ana'",
    );
    settle(cx);

    let mut paused = live.clone();
    paused.capture = CaptureMode::FallbackRecordOnly;
    paused.paused = Some(
        "Live transcript paused because Deepgram is having an outage. Your audio is still being saved, and the missing part will be filled in from the recording."
            .into(),
    );
    paused.warning = Some("Microphone unavailable. System audio continues".into());
    set_live(cx, Some(paused));
    capture(cx, window, out, "meeting-paused");
    floating(cx, out, "floating-warning", true, false);

    let mut batch = LiveMeeting::new(standup.clone(), SessionMode::Active);
    batch.capture = CaptureMode::RecordOnly;
    batch.amplitude = 0.35;
    set_live(cx, Some(batch));
    capture(cx, window, out, "meeting-batch");
    floating(cx, out, "floating-batch", false, false);

    set_live(
        cx,
        Some(LiveMeeting::new(standup.clone(), SessionMode::Finalizing)),
    );
    capture(cx, window, out, "meeting-finalizing");
    set_live(cx, None);
    capture(cx, window, out, "meeting-stopped");
}

fn note_title(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    sql(
        runtime,
        "UPDATE sessions SET title = '' WHERE id IN ('s-standup', 's-vendor')",
    );
    let new =
        futures::executor::block_on(runtime.create_note("".into()).unwrap().receive()).unwrap();
    open(cx, window, Route::Session(new.summary.id));
    capture(cx, window, out, "note-title-new");
    let standup = SessionId("s-standup".into());
    let mut live = LiveMeeting::new(standup.clone(), SessionMode::Active);
    live.amplitude = 0.35;
    set_live(cx, Some(live));
    open(cx, window, Route::Session(standup));
    capture(cx, window, out, "note-title-live");
    set_live(cx, None);
    open(cx, window, Route::Session(SessionId("s-vendor".into())));
    capture(cx, window, out, "note-title-recorded");
    click(cx, window, 40., 63.);
    write(cx, window, "Vendor review");
    type_text(cx, window, &["enter"]);
    capture(cx, window, out, "note-title-recorded-typed");
    open(cx, window, Route::Session(SessionId("s-critique".into())));
    capture(cx, window, out, "note-title-summary");
    click(cx, window, 781., 63.);
    capture(cx, window, out, "note-title-summary-memos");
}

fn transcript_files(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    profile: &std::path::Path,
    out: &std::path::Path,
) {
    let audio = profile.join("vault/sessions/s-voice-memo");
    std::fs::create_dir_all(&audio).unwrap();
    std::fs::write(audio.join("audio.wav"), wav(20)).unwrap();
    open(cx, window, Route::Session(SessionId("s-voice-memo".into())));
    click(cx, window, TRANSCRIPT_TAB_AFTER.0, TRANSCRIPT_TAB_AFTER.1);
    capture(cx, window, out, "transcript-audio-empty");
    click(cx, window, 888., 23.);
    capture(cx, window, out, "note-menu-audio");
    type_text(cx, window, &["escape"]);

    let waiting: Transcriber = Arc::new(
        |_: SessionId,
         _: PathBuf,
         progress: Progress,
         _: Warn,
         cancellation: CancellationToken|
         -> Pending {
            Box::pin(async move {
                progress(0.42);
                cancellation.cancelled().await;
                Err(ServiceError::Cancelled)
            })
        },
    );
    cx.update(|cx| cx.set_global(TranscriberGlobal(waiting)));
    click(cx, window, RETRANSCRIBE.0, RETRANSCRIBE.1);
    capture(cx, window, out, "transcript-batching");
    click(cx, window, STOP_TRANSCRIPTION.0, STOP_TRANSCRIPTION.1);
    let failing: Transcriber = Arc::new(
        |_: SessionId, _: PathBuf, _: Progress, _: Warn, _: CancellationToken| -> Pending {
            Box::pin(async {
                Err(ServiceError::Failed(
                    "Deepgram rejected the API key (401).".into(),
                ))
            })
        },
    );
    cx.update(|cx| cx.set_global(TranscriberGlobal(failing)));
    click(cx, window, RETRANSCRIBE.0, RETRANSCRIBE.1);
    capture(cx, window, out, "transcript-failed");

    open(
        cx,
        window,
        Route::Session(SessionId("s-blank-upload".into())),
    );
    click(cx, window, 888., 23.);
    capture(cx, window, out, "note-menu-upload");
    type_text(cx, window, &["escape"]);
    let position = point(px(600.), px(300.));
    let paths = gpui::ExternalPaths(vec![profile.join("Interview.m4a")].into());
    input(
        cx,
        window,
        [
            PlatformInput::FileDrop(gpui::FileDropEvent::Entered { position, paths }),
            PlatformInput::FileDrop(gpui::FileDropEvent::Pending { position }),
        ],
    );
    capture(cx, window, out, "note-audio-drop");
    input(
        cx,
        window,
        [PlatformInput::FileDrop(gpui::FileDropEvent::Exited)],
    );

    open(cx, window, Route::Session(SessionId("s-retro".into())));
    click(cx, window, 818., 23.);
    right_click(cx, window, 777., 23.);
    capture(cx, window, out, "transcript-tab-menu");
    right_click(cx, window, 600., 157.);
    capture(cx, window, out, "timeline-menu");
    click(cx, window, 600., 400.);
    click(cx, window, 777., 23.);
    click(cx, window, 19., 205.);
    type_text(cx, window, &["secondary-shift-down"]);
    capture(cx, window, out, "transcript-selection");
    type_text(cx, window, &["escape"]);
    click(cx, window, 777., 23.);
}

type Pending = futures::future::BoxFuture<'static, desktop_runtime::Result<Transcription>>;

const RETRANSCRIBE: (f32, f32) = (391., 446.);
const STOP_TRANSCRIPTION: (f32, f32) = (455., 449.);

const TRANSCRIPT_TAB_AFTER: (f32, f32) = (818., 23.);
const TRANSCRIPT_TAB_LIVE: (f32, f32) = (845., 23.);

fn set_live(cx: &mut HeadlessAppContext, live: Option<LiveMeeting>) {
    cx.update(|cx| {
        LiveState::global(cx)
            .unwrap()
            .update(cx, |state, cx| state.set(live, cx))
    });
    settle(cx);
}

fn floating(
    cx: &mut HeadlessAppContext,
    out: &std::path::Path,
    name: &str,
    expanded: bool,
    hover: bool,
) {
    assert!(
        cx.update(|cx| cx
            .windows()
            .into_iter()
            .any(|window| window.downcast::<FloatingBar>().is_some())),
        "the application shows a floating bar while listening"
    );
    let live = cx.update(|cx| LiveState::global(cx).unwrap());
    let shows = cx.update(|cx| live.read(cx).current().is_some_and(shows_expand));
    let size = container_size(expanded && shows, shows);
    let bar = cx
        .open_window(size, move |_, cx| {
            cx.new(|cx| {
                let mut bar = FloatingBar::new(live, cx);
                bar.set_expanded(expanded, cx);
                bar
            })
        })
        .unwrap();
    settle(cx);
    let window: AnyWindowHandle = bar.into();
    let position = if hover {
        point(size.width / 2., size.height - px(10.))
    } else {
        point(px(-20.), px(-20.))
    };
    cx.update_window(window, |_, window, cx| {
        window.draw(cx).clear(cx);
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
    })
    .unwrap();
    settle(cx);
    cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let image = cx.capture_screenshot(window).unwrap();
    let path = out.join(format!("{name}.png"));
    image.save(&path).unwrap();
    println!("{}", path.display());
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
}

fn dictation(cx: &mut HeadlessAppContext, out: &std::path::Path) {
    use desktop_gpui::dictation::{
        controller::Phase,
        overlay::{self, DictationBar, Panel},
    };
    cx.update(|cx| cx.set_reduce_motion(true));
    let listening = Panel {
        owner: "system-dictation:screens".into(),
        phase: Phase::Recording,
        amplitude: 0.45,
        microphone: "Default microphone".into(),
        preview_enabled: true,
        shortcut: "Ctrl+Alt+Space".into(),
        ..Panel::default()
    };
    let words = Panel {
        text: "Let's move the launch review to Thursday so design can join, and".into(),
        partial: "send the agenda to".into(),
        ..listening.clone()
    };
    let states = [
        (
            "dictation-starting",
            Panel {
                phase: Phase::Starting,
                ..listening.clone()
            },
            false,
        ),
        ("dictation-listening", listening.clone(), false),
        ("dictation-hover", listening.clone(), true),
        (
            "dictation-hands-free",
            Panel {
                hands_free: true,
                ..listening.clone()
            },
            false,
        ),
        (
            "dictation-words",
            Panel {
                text: "Move the review to".into(),
                partial: "Thursday".into(),
                ..listening.clone()
            },
            false,
        ),
        ("dictation-words-overflow", words.clone(), false),
        (
            "dictation-finishing",
            Panel {
                phase: Phase::Transcribing,
                ..words.clone()
            },
            false,
        ),
        (
            "dictation-error",
            Panel {
                error: Some(
                    "Dictation is unavailable while Wavesync is recording a meeting.".into(),
                ),
                ..words.clone()
            },
            false,
        ),
        (
            "dictation-preview-off",
            Panel {
                preview_enabled: false,
                ..listening.clone()
            },
            false,
        ),
        (
            "dictation-preview-unavailable",
            Panel {
                preview_unavailable: true,
                expanded: true,
                ..listening.clone()
            },
            false,
        ),
        (
            "dictation-preview-words",
            Panel {
                expanded: true,
                ..words.clone()
            },
            false,
        ),
        (
            "dictation-preview-finishing",
            Panel {
                phase: Phase::Transcribing,
                expanded: true,
                ..words
            },
            false,
        ),
    ];
    for (name, panel, hover) in states {
        let size = cx.update(|cx| overlay::size(&panel, cx));
        let bar = cx
            .open_window(size, move |_, cx| cx.new(|_| DictationBar::new(panel)))
            .unwrap();
        settle(cx);
        let window: AnyWindowHandle = bar.into();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        settle(cx);
        let size = cx
            .update_window(window, |_, window, _| window.viewport_size())
            .unwrap();
        let position = if hover {
            point(
                size.width / 2. + px(overlay::BAR_WIDTH / 2. - 32.),
                size.height - px(overlay::SHADOW_BOTTOM + overlay::BAR_HEIGHT / 2.),
            )
        } else {
            point(px(-20.), px(-20.))
        };
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        })
        .unwrap();
        settle(cx);
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let image = cx.capture_screenshot(window).unwrap();
        let path = out.join(format!("{name}.png"));
        image.save(&path).unwrap();
        println!("{}", path.display());
        cx.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
    }
}

fn segment(
    id: &str,
    channel: ChannelProfile,
    speaker: Option<i32>,
    start_ms: i64,
    words: &[(&str, bool)],
) -> Arc<LiveTranscriptSegment> {
    let words: Vec<SegmentWord> = words
        .iter()
        .enumerate()
        .map(|(index, (text, is_final))| SegmentWord {
            text: (*text).into(),
            start_ms: start_ms + index as i64 * 300,
            end_ms: start_ms + index as i64 * 300 + 280,
            channel,
            is_final: *is_final,
            id: is_final.then(|| format!("{id}-{index}")),
        })
        .collect();
    Arc::new(LiveTranscriptSegment {
        id: id.into(),
        key: SegmentKey {
            channel,
            speaker_index: speaker,
            speaker_human_id: None,
        },
        start_ms,
        end_ms: words.last().map_or(start_ms, |word| word.end_ms),
        text: String::new(),
        words,
    })
}

fn live_segments() -> Vec<Arc<LiveTranscriptSegment>> {
    fn words(text: &'static str) -> Vec<(&'static str, bool)> {
        text.split(' ').map(|word| (word, true)).collect()
    }
    vec![
        segment(
            "l1",
            ChannelProfile::DirectMic,
            None,
            0,
            &words("Okay, let's get started with the launch checklist."),
        ),
        segment(
            "l2",
            ChannelProfile::RemoteParty,
            Some(0),
            4000,
            &words("Marketing assets are ready and the press note goes out Thursday."),
        ),
        segment(
            "l3",
            ChannelProfile::DirectMic,
            None,
            9000,
            &words("Great. What is still blocking the beta invites?"),
        ),
        segment(
            "l4",
            ChannelProfile::RemoteParty,
            Some(1),
            13000,
            &[
                ("We", true),
                ("still", true),
                ("need", true),
                ("the", true),
                ("updated", false),
                ("pricing", false),
                ("page", false),
            ],
        ),
    ]
}

fn wav(seconds: u32) -> Vec<u8> {
    const RATE: u32 = 16_000;
    let frames = RATE * seconds;
    let mut bytes = Vec::with_capacity(44 + frames as usize * 4);
    let data = frames * 4;
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for frame in 0..frames {
        let time = frame as f32 / RATE as f32;
        let tone = (time * 220. * std::f32::consts::TAU).sin();
        let envelope = |offset: f32| {
            let phase = ((time + offset) * 0.7).sin() * ((time + offset) * 2.3).sin();
            phase.max(0.)
        };
        for offset in [0., 1.9] {
            let sample = (tone * envelope(offset) * 12_000.) as i16;
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
    }
    bytes
}

fn finish_onboarding(runtime: &RuntimeHandle) {
    let mut state = runtime.state();
    while !matches!(
        *state.borrow_and_update(),
        desktop_runtime::RuntimeState::Ready
    ) {
        futures::executor::block_on(state.changed()).unwrap();
    }
    let reply = runtime
        .submit(|services| async move {
            sqlx::query("INSERT INTO app_settings (id, value_json) VALUES (?, 'false')")
                .bind(desktop_gpui::product::onboarding::NEEDED_KEY)
                .execute(services.db.pool())
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            sqlx::query(
                "INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('ai_language', '\"en\"')",
            )
            .execute(services.db.pool())
            .await
            .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            if std::env::var("ANLG_SCREENS_ONLY").as_deref() != Ok("star-prompt") {
                sqlx::query(
                    "INSERT INTO app_settings (id, value_json) VALUES ('github_star_prompt_answered', 'true')",
                )
                .execute(services.db.pool())
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            }
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
}

fn last_seen_version(runtime: &RuntimeHandle, version: &'static str) {
    let reply = runtime
        .submit(move |services| async move {
            sqlx::query(
                "INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('gpui_last_seen_version', ?)",
            )
            .bind(serde_json::json!(version).to_string())
            .execute(services.db.pool())
            .await
            .map(|_| ())
            .map_err(|error| ServiceError::Failed(error.to_string().into()))
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
}

fn updates(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    pointer(cx, window, 600., 30.);
    capture(cx, window, out, "update-notice");
    cx.update(|cx| {
        window
            .update(cx, |root, _, cx| root.show_ready_update("2.0.13", cx))
            .unwrap()
    });
    pointer(cx, window, 600., 30.);
    capture(cx, window, out, "update-ready-toast");
    click(cx, window, 612., 560.);
    capture(cx, window, out, "update-restarting");
    click(cx, window, 612., 560.);
    pointer(cx, window, 600., 30.);
    capture(cx, window, out, "update-restart-cancelled");
    open(cx, window, Route::Settings("app".into()));
    pointer(cx, window, 600., 30.);
    capture(cx, window, out, "settings-update-ready");
}

fn capture_onboarding(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    use desktop_gpui::product::onboarding::{Access, OnboardingPreview, State, Step};
    let granted = State {
        microphone: Access::Authorized,
        system_audio: Access::Authorized,
        accessibility: Access::Authorized,
        enabled_calendars: 1,
        ..State::default()
    };
    let skipped = State {
        skipped_login: true,
        ..granted.clone()
    };
    let preview = |cx: &mut HeadlessAppContext, step, state: State| {
        cx.update(|cx| {
            cx.set_global(OnboardingPreview {
                step: Some(step),
                state,
            })
        });
        pointer(cx, window, 905., 595.);
    };
    preview(cx, Step::Permissions, State::default());
    open(cx, window, Route::Onboarding);
    pointer(cx, window, 905., 595.);
    capture(cx, window, out, "onboarding-permissions");
    preview(
        cx,
        Step::Permissions,
        State {
            microphone: Access::Authorized,
            system_audio: Access::Denied,
            ..State::default()
        },
    );
    capture(cx, window, out, "onboarding-permissions-partial");
    for (name, step, state) in [
        ("onboarding-login", Step::Login, granted),
        ("onboarding-calendar", Step::Calendar, skipped.clone()),
        ("onboarding-final", Step::Final, skipped),
    ] {
        preview(cx, step, state);
        capture(cx, window, out, name);
    }
    cx.update(|cx| cx.remove_global::<OnboardingPreview>());
}

fn templates_and_folders(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Templates);
    click(cx, window, 100., 126.);
    capture(cx, window, out, "templates-favorite");
    click(cx, window, 100., 96.);
    capture(cx, window, out, "templates-auto");
    click(cx, window, 100., 216.);
    click(cx, window, 150., 23.);
    capture(cx, window, out, "templates-sort");
    click(cx, window, 150., 23.);
    click(cx, window, 178., 23.);
    capture(cx, window, out, "templates-new");
    click(cx, window, 100., 126.);
    pointer(cx, window, 500., 200.);
    capture(cx, window, out, "templates-hover");
    open(cx, window, Route::Folders);
    click(cx, window, 178., 23.);
    capture(cx, window, out, "folders-new");
    click(cx, window, 10., 590.);
    click(cx, window, 100., 186.);
    capture(cx, window, out, "folders-research");
    click(cx, window, 231., 24.);
    capture(cx, window, out, "folders-picker");
    click(cx, window, 231., 24.);
    click(cx, window, 892., 24.);
    click(cx, window, 840., 66.);
    capture(cx, window, out, "folders-delete");
    click(cx, window, 10., 590.);
}

fn automations(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    for (name, y) in [
        ("automations-drive", 122.),
        ("automations-slack", 152.),
        ("automations-markdown", 242.),
        ("automations-workflow", 314.),
        ("automations-archive", 360.),
        ("automations-blank", 406.),
    ] {
        click(cx, window, 100., y);
        pointer(cx, window, 500., 590.);
        capture(cx, window, out, name);
        if matches!(name, "automations-drive" | "automations-archive") {
            input(
                cx,
                window,
                [PlatformInput::Scroll(ScrollEvent {
                    position: point(px(500.), px(300.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-1000.))),
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                })],
            );
            capture(cx, window, out, &format!("{name}-end"));
        }
    }
    click(cx, window, 100., 314.);
    click(cx, window, 466., 266.);
    capture(cx, window, out, "automations-trigger-menu");
    click(cx, window, 466., 266.);
    click(cx, window, 891., 24.);
    capture(cx, window, out, "automations-actions-menu");
    click(cx, window, 891., 24.);
    input(
        cx,
        window,
        [PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Right,
            position: point(px(100.), px(360.)),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        })],
    );
    capture(cx, window, out, "automations-context");
    click(cx, window, 10., 590.);
    click(cx, window, 100., 314.);
    click(cx, window, 840., 24.);
    pointer(cx, window, 500., 590.);
    capture(cx, window, out, "automations-disabled");
    click(cx, window, 840., 24.);
    pointer(cx, window, 500., 590.);
    capture(cx, window, out, "automations-enabled");
    click(cx, window, 100., 452.);
    pointer(cx, window, 500., 590.);
    capture(cx, window, out, "automations-chat");
}

fn contacts(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    for (name, route) in [
        ("contacts", Route::Contacts),
        ("contacts-person", Route::Human("h-maya".into())),
        ("contacts-duplicate", Route::Human("h-jordan".into())),
        ("contacts-photo", Route::Human("h-priya".into())),
        (
            "contacts-organization",
            Route::Organization("org-northwind".into()),
        ),
        ("contacts-team", Route::Organization("org-team".into())),
    ] {
        open(cx, window, route);
        capture(cx, window, out, name);
    }
    open(cx, window, Route::Human("h-maya".into()));
    click(cx, window, 892., 24.);
    capture(cx, window, out, "contacts-options");
    click(cx, window, 892., 24.);
    pointer(cx, window, 847., 24.);
    capture(cx, window, out, "contacts-enrich");
    open(cx, window, Route::Human("h-taylor".into()));
    click(cx, window, 393., 293.);
    capture(cx, window, out, "contacts-company");
    click(cx, window, 700., 580.);
    click(cx, window, 178., 23.);
    capture(cx, window, out, "contacts-new-person");
    type_text(cx, window, &["escape"]);
    open(cx, window, Route::Human("h-maya".into()));
    pointer(cx, window, 600., 400.);
    input(
        cx,
        window,
        [PlatformInput::Scroll(ScrollEvent {
            position: point(px(600.), px(400.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-700.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        })],
    );
    capture(cx, window, out, "contacts-scrolled");
}

fn chat_composer(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    sql(
        runtime,
        "INSERT INTO app_settings (id, value_json) VALUES ('current_stt_provider', '\"deepgram\"'), ('current_stt_model', '\"nova-3\"')",
    );
    open(cx, window, Route::Home);
    chat(cx, window, |chat, window, cx| {
        chat.new_chat(cx);
        chat.event(ChatEvent::Open, window, cx)
    });
    cx.update(|cx| {
        if cx.has_global::<desktop_gpui::chat::voice::Voice>() {
            cx.remove_global::<desktop_gpui::chat::voice::Voice>();
        }
    });
    click(cx, window, 858., 561.);
    capture(cx, window, out, "chat-voice-unavailable");
    cx.update(|cx| {
        cx.set_global(desktop_gpui::chat::voice::Voice(std::sync::Arc::new(
            StandInVoice,
        )))
    });
    click(cx, window, 618., 559.);
    click(cx, window, 858., 561.);
    capture(cx, window, out, "chat-voice-recording");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx);
        chat.event(ChatEvent::Open, window, cx)
    });
    write(cx, window, "Summarize the weekly sync");
    capture(cx, window, out, "chat-composer-typed");
    type_text(cx, window, &["shift-enter"]);
    write(cx, window, "and list the owners");
    capture(cx, window, out, "chat-composer-multiline");
    type_text(cx, window, &["secondary-a", "backspace"]);
    write(cx, window, "Prep for @");
    capture(cx, window, out, "chat-mention-empty");
    type_text(cx, window, &["enter"]);
    write(cx, window, "and @");
    type_text(cx, window, &["down", "enter"]);
    capture(cx, window, out, "chat-mention-chips");
    type_text(cx, window, &["secondary-a", "backspace"]);
    write(cx, window, "@wee");
    capture(cx, window, out, "chat-mention-search");
    type_text(cx, window, &["secondary-a", "backspace"]);
    let files = tempfile::tempdir().unwrap();
    let photo = files.path().join("whiteboard.png");
    image::RgbImage::from_pixel(16, 16, image::Rgb([59, 130, 246]))
        .save(&photo)
        .unwrap();
    let notes = files.path().join("Q3 planning notes and owners.pdf");
    std::fs::write(&notes, b"%PDF-1.4").unwrap();
    write(cx, window, "Review ");
    pointer(cx, window, 300., 562.);
    file_drop(cx, window, (300., 562.), vec![photo, notes]);
    capture(cx, window, out, "chat-attachments");
    type_text(cx, window, &["secondary-a", "backspace"]);
    write(cx, window, "Prep for @");
    type_text(cx, window, &["enter"]);
    write(cx, window, "and @");
    type_text(cx, window, &["down", "enter"]);
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::OpenRightPanel, window, cx)
    });
    capture(cx, window, out, "chat-right-typed");
    chat(cx, window, |chat, window, cx| {
        chat.composer()
            .update(cx, |composer, cx| composer.clear(cx));
        chat.select_group("g-launch".into(), cx);
        chat.event(ChatEvent::Open, window, cx)
    });
    pointer(cx, window, 455., 300.);
    capture(cx, window, out, "chat-thread-hover");
    wheel(cx, window, (500., 300.), 134.);
    capture(cx, window, out, "chat-thread-table");
    click(cx, window, 789., 332.);
    capture(cx, window, out, "chat-table-copy");
    click(cx, window, 815., 332.);
    capture(cx, window, out, "chat-table-download");
    click(cx, window, 815., 332.);
    click(cx, window, 841., 332.);
    capture(cx, window, out, "chat-table-fullscreen");
    type_text(cx, window, &["escape"]);
    drag(cx, window, (258., 146.), (545., 198.));
    capture(cx, window, out, "chat-selection");
    chat(cx, window, |chat, _, cx| {
        chat.select_group("g-hiring".into(), cx);
    });
    capture(cx, window, out, "chat-code");
    chat(cx, window, |chat, _, cx| {
        chat.preview_reply("", "", None, cx);
    });
    capture(cx, window, out, "chat-thinking");
    chat(cx, window, |chat, _, cx| {
        chat.preview_reply(
            "Checking the debrief notes for owners",
            "The debrief raised **two** questions about",
            None,
            cx,
        );
    });
    capture(cx, window, out, "chat-streaming");
    chat(cx, window, |chat, _, cx| {
        chat.preview_reply(
            "",
            "The debrief raised **two** questions about",
            Some(Ok(())),
            cx,
        );
    });
    capture(cx, window, out, "chat-stopped");
    chat(cx, window, |chat, _, cx| {
        chat.preview_reply(
            "",
            "",
            Some(Err(
                "Request failed: the prompt (5120 tokens) exceeds the context length of 4096"
                    .into(),
            )),
            cx,
        );
    });
    pointer(cx, window, 300., 520.);
    capture(cx, window, out, "chat-error");
    chat(cx, window, |chat, window, cx| {
        chat.new_chat(cx);
        chat.event(ChatEvent::Close, window, cx)
    });
    open(cx, window, Route::Session(SessionId("s-critique".into())));
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(cx, window, out, "chat-summary-suggestions");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    let standup = SessionId("s-standup".into());
    set_live(
        cx,
        Some(LiveMeeting::new(standup.clone(), SessionMode::Active)),
    );
    open(cx, window, Route::Session(standup));
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(cx, window, out, "chat-live-suggestions");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    set_live(cx, None);
    sql(
        runtime,
        "UPDATE app_settings SET value_json = '\"openai\"' WHERE id = 'current_llm_provider'",
    );
    open(cx, window, Route::Home);
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(cx, window, out, "chat-missing-key");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    sql(
        runtime,
        "UPDATE app_settings SET value_json = '\"ollama\"' WHERE id = 'current_llm_provider'",
    );
    cx.update(|cx| {
        window
            .update(cx, |root, window, cx| {
                let chat = root.workspace().read(cx).chat().clone();
                chat.update(cx, |chat, cx| chat.event(ChatEvent::Open, window, cx))
            })
            .unwrap()
    });
    cx.advance_clock(Duration::from_millis(60));
    cx.run_until_parked();
    capture(cx, window, out, "chat-reveal");
    settle(cx);
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    sql(
        runtime,
        "DELETE FROM app_settings WHERE id IN ('current_stt_provider', 'current_stt_model')",
    );
}

fn wheel(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    at: (f32, f32),
    y: f32,
) {
    input(
        cx,
        window,
        [PlatformInput::Scroll(ScrollEvent {
            position: point(px(at.0), px(at.1)),
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        })],
    );
}

struct StandInVoice;

impl desktop_gpui::chat::voice::VoiceInput for StandInVoice {
    fn start(
        &self,
    ) -> (
        Box<dyn desktop_gpui::chat::voice::VoiceRecording>,
        futures::future::BoxFuture<'static, desktop_runtime::Result<()>>,
    ) {
        (Box::new(StandInVoice), Box::pin(async { Ok(()) }))
    }
}

impl desktop_gpui::chat::voice::VoiceRecording for StandInVoice {
    fn stop(
        self: Box<Self>,
    ) -> futures::future::BoxFuture<'static, desktop_runtime::Result<String>> {
        Box::pin(async { Ok("and the release dates".into()) })
    }
}

fn script(runtime: &RuntimeHandle, script: &'static str) {
    let reply = runtime
        .submit(move |services| async move {
            sqlx::raw_sql(sqlx::AssertSqlSafe(script))
                .execute(services.db.pool())
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
}

fn sql(runtime: &RuntimeHandle, statement: &'static str) {
    let reply = runtime
        .submit(move |services| async move {
            services
                .executor
                .execute(statement.into(), vec![])
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
}

fn write(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, text: &str) {
    let window: AnyWindowHandle = window.into();
    for character in text.chars() {
        let keystroke = gpui::Keystroke {
            modifiers: Modifiers::default(),
            key: character.to_lowercase().to_string(),
            key_char: Some(character.to_string()),
        };
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_keystroke(keystroke, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    settle(cx);
}

fn drag(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    from: (f32, f32),
    to: (f32, f32),
) {
    let (from, to) = (point(px(from.0), px(from.1)), point(px(to.0), px(to.1)));
    input(
        cx,
        window,
        [
            PlatformInput::MouseMove(MouseMoveEvent {
                position: from,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            PlatformInput::MouseMove(MouseMoveEvent {
                position: to,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: to,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        ],
    );
}

fn file_drop(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    at: (f32, f32),
    paths: Vec<PathBuf>,
) {
    let position = point(px(at.0), px(at.1));
    input(
        cx,
        window,
        [
            PlatformInput::FileDrop(gpui::FileDropEvent::Entered {
                position,
                paths: gpui::ExternalPaths(paths.into()),
            }),
            PlatformInput::FileDrop(gpui::FileDropEvent::Pending { position }),
            PlatformInput::FileDrop(gpui::FileDropEvent::Submit { position }),
        ],
    );
}

fn chat(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    action: impl FnOnce(&mut ChatView, &mut gpui::Window, &mut gpui::Context<ChatView>),
) {
    cx.update(|cx| {
        window
            .update(cx, |root, window, cx| {
                let chat = root.workspace().read(cx).chat().clone();
                chat.update(cx, |chat, cx| action(chat, window, cx))
            })
            .unwrap()
    });
    settle(cx);
}

fn seed(runtime: &RuntimeHandle, out: &std::path::Path) {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/screens");
    let mut files = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
        .collect::<Vec<_>>();
    files.sort();
    let scripts = files
        .iter()
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect::<Vec<_>>();
    let copy = out.join("library.sqlite");
    let _ = std::fs::remove_file(&copy);
    let copy = copy.to_string_lossy().into_owned();
    let reply = runtime
        .submit(move |services| async move {
            let failed = |error: sqlx::Error| ServiceError::Failed(error.to_string().into());
            for script in scripts {
                sqlx::raw_sql(sqlx::AssertSqlSafe(script))
                    .execute(services.db.pool())
                    .await
                    .map_err(failed)?;
            }
            sqlx::query("VACUUM INTO ?")
                .bind(copy)
                .execute(services.db.pool())
                .await
                .map_err(failed)?;
            Ok(())
        })
        .unwrap();
    futures::executor::block_on(reply.receive()).unwrap();
}

fn open(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, route: Route) {
    cx.update(|cx| {
        window
            .update(cx, |root, _, cx| {
                root.workspace()
                    .clone()
                    .update(cx, |workspace, cx| workspace.open_route(route, false, cx))
            })
            .unwrap()
    });
    settle(cx);
}

fn capture(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
    name: &str,
) {
    let window: AnyWindowHandle = window.into();
    cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let image = cx.capture_screenshot(window).unwrap();
    let path = out.join(format!("{name}.png"));
    image.save(&path).unwrap();
    println!("{}", path.display());
}

fn pointer(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, x: f32, y: f32) {
    input(
        cx,
        window,
        [PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(x), px(y)),
            pressed_button: None,
            modifiers: Modifiers::default(),
        })],
    );
}

fn scroll(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, y: f32) {
    input(
        cx,
        window,
        [PlatformInput::Scroll(ScrollEvent {
            position: point(px(500.), px(400.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        })],
    );
}

fn click(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, x: f32, y: f32) {
    let position = point(px(x), px(y));
    input(
        cx,
        window,
        [
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        ],
    );
}

fn type_text(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    keys: &[&'static str],
) {
    let window: AnyWindowHandle = window.into();
    for key in keys {
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            let keystroke = gpui::Keystroke::parse_with_os(key, cx.platform_info().os).unwrap();
            window.dispatch_keystroke(keystroke, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    settle(cx);
}

fn input<const N: usize>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    events: [PlatformInput; N],
) {
    let window: AnyWindowHandle = window.into();
    for event in events {
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_event(event, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    settle(cx);
}

fn settle(cx: &mut HeadlessAppContext) {
    for _ in 0..40 {
        cx.advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn note_windows(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Session(SessionId("s-offsite".into())));
    capture(cx, window, out, "note-conflict");
    click(cx, window, 888., 23.);
    capture(cx, window, out, "note-menu-history");
    click(cx, window, 800., 97.);
    capture(cx, window, out, "version-history");
    type_text(cx, window, &["escape"]);
    let open_window = |cx: &mut HeadlessAppContext, id: &str| {
        let before = cx.update(|cx| cx.windows());
        let id = SessionId(id.into());
        cx.update(|cx| {
            window
                .update(cx, |root, _, cx| {
                    root.workspace().update(cx, |_, cx| {
                        cx.emit(desktop_gpui::workspace::WorkspaceAction::OpenNoteWindow(id))
                    })
                })
                .unwrap()
        });
        settle(cx);
        cx.update(|cx| cx.windows())
            .into_iter()
            .find(|candidate| !before.contains(candidate))
            .expect("the note opens in a new window")
    };
    let note = open_window(cx, "s-sync");
    shoot(cx, note, out, "note-window");
    press(cx, note, 697., 24.);
    shoot(cx, note, out, "note-window-menu");
    press(cx, note, 360., 790.);
    shoot(cx, note, out, "note-window-chat");
    press(cx, note, 654., 592.);
    shoot(cx, note, out, "note-window-chat-right");
    let conflict = open_window(cx, "s-offsite");
    shoot(cx, conflict, out, "note-window-conflict");
    for handle in [note, conflict] {
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
    }
    settle(cx);
}

fn sync_versions(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    out: &std::path::Path,
) {
    open(cx, window, Route::Session(SessionId("s-offsite".into())));
    capture(cx, window, out, "sync-versions-notice");
    click(cx, window, KEPT_VERSION_VIEW.0, KEPT_VERSION_VIEW.1);
    capture(cx, window, out, "sync-versions-view");

    open(cx, window, Route::Settings("app".into()));
}

const KEPT_VERSION_VIEW: Point = (238., 106.);

fn shoot(cx: &mut HeadlessAppContext, window: AnyWindowHandle, out: &std::path::Path, name: &str) {
    cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let image = cx.capture_screenshot(window).unwrap();
    let path = out.join(format!("{name}.png"));
    image.save(&path).unwrap();
    println!("{}", path.display());
}

fn press(cx: &mut HeadlessAppContext, window: AnyWindowHandle, x: f32, y: f32) {
    let position = point(px(x), px(y));
    for event in [
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    ] {
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_event(event, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    settle(cx);
}

type Point = (f32, f32);
fn scroll_content(cx: &mut HeadlessAppContext, window: WindowHandle<ApplicationView>, y: f32) {
    input(
        cx,
        window,
        [PlatformInput::Scroll(ScrollEvent {
            position: point(px(560.), px(400.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        })],
    );
}
