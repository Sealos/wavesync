pub mod account;
mod account_view;
pub mod assets;
pub mod catalog_remote;
mod controls;
pub(crate) mod dictation_shortcut;
mod insights;
pub mod local;
pub(crate) mod locale;
pub(crate) mod navigation;
pub mod onboarding;
mod pages;
mod preferences_view;
pub(crate) use preferences_view::GENERAL_SETTINGS_KEYS;
pub(crate) mod provider_catalog;
mod provider_models;
pub(crate) mod providers;
pub mod services;
pub mod settings;
mod surface_view;

use std::sync::Arc;

use gpui::{
    Context, Div, Entity, EventEmitter, Focusable, KeyDownEvent, Pixels, Render, SharedString,
    Subscription, Window, WindowAppearance, div, prelude::*, px,
};

use crate::{
    contracts::{LaneContext, ProductEvent, ProductRoute},
    ui::{
        components::{Button, ButtonVariant},
        input::{InputEvent, TextInput},
        theme::{Theme, radius, system_font, theme},
    },
    workspace::resource_list as workspace_list,
};

use crate::ui::a11y::Accessible;
use onboarding::OnboardingView;
use preferences_view::PreferencesView;
use services::{ProductServices, Scope, Surface, UnavailableServices};
use surface_view::SurfaceView;

#[derive(Clone, Debug)]
pub struct OpenWorkspaceSection(pub &'static str);

pub struct OpenSettingsPage(pub &'static str);

pub struct RestartToUpdate;

pub struct ProductPane {
    pub context: LaneContext,
    pub route: ProductRoute,
    services: Arc<dyn ProductServices>,
    scope: Scope,
    search: Entity<TextInput>,
    shortcut_search: Entity<TextInput>,
    shortcut_search_button: gpui::FocusHandle,
    preferences: Option<Entity<PreferencesView>>,
    preferences_root: Option<Entity<crate::i18n::LocalizedRoot<PreferencesView>>>,
    providers: Vec<Entity<providers::ProviderView>>,
    service: Option<Entity<SurfaceView>>,
    permissions: Option<(Entity<SurfaceView>, Subscription)>,
    local_models: Option<(Entity<local::view::LocalSettingsView>, [Subscription; 2])>,
    add_model: bool,
    active: navigation::Page,
    onboarding: Option<Entity<OnboardingView>>,
    onboarding_root: Option<Entity<crate::i18n::LocalizedRoot<OnboardingView>>>,
    notice: String,
    insights: Option<Entity<insights::InsightsView>>,
    imports: Option<Entity<local::imports_view::ImportsView>>,
    _search_subscription: Subscription,
    _shortcut_search_subscriptions: [Subscription; 2],
    _download_subscriptions: Vec<Subscription>,
    service_subscription: Option<Subscription>,
    settings_subscription: Option<Subscription>,
    open_page_subscription: Option<Subscription>,
    restart_subscription: Option<Subscription>,
    _locale_subscription: Subscription,
}

impl ProductPane {
    pub fn new(
        context: LaneContext,
        route: ProductRoute,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_services(
            context,
            route,
            Arc::new(UnavailableServices),
            Scope::default(),
            window,
            cx,
        )
    }

    pub fn with_services(
        context: LaneContext,
        route: ProductRoute,
        services: Arc<dyn ProductServices>,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            TextInput::new(crate::i18n::t("Search settings...", cx), cx)
                .inline()
                .label("Search settings")
        });
        let subscription = cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, InputEvent::Changed | InputEvent::Rejected) {
                this.open_search_match(cx);
                cx.notify();
            }
        });
        let shortcut_search = cx.new(|cx| {
            TextInput::new(crate::i18n::t("Search shortcuts", cx), cx)
                .inline()
                .label("Search shortcuts")
        });
        let shortcut_search_subscriptions = [
            cx.subscribe(&shortcut_search, |this, input, _, cx| {
                this.cancel_shortcut_capture(cx);
                let query = input.read(cx).buffer.text.clone();
                this.filter_shortcuts(query, cx);
            }),
            cx.on_focus_in(&shortcut_search.focus_handle(cx), window, |this, _, cx| {
                this.cancel_shortcut_capture(cx)
            }),
        ];
        let locale_subscription = cx.observe_global::<crate::i18n::LocaleState>(|this, cx| {
            let placeholder = crate::i18n::t("Search settings...", cx);
            this.search
                .update(cx, |input, _| input.set_placeholder(placeholder));
            let placeholder = crate::i18n::t("Search shortcuts", cx);
            this.shortcut_search
                .update(cx, |input, _| input.set_placeholder(placeholder));
            cx.notify();
        });
        let providers: Vec<_> = cx
            .try_global::<crate::meeting::config::ProviderServices>()
            .cloned()
            .map(|services| {
                (0..2)
                    .map(|_| cx.new(|cx| providers::ProviderView::new(services.clone(), cx)))
                    .collect()
            })
            .unwrap_or_default();
        let download_subscriptions = providers
            .iter()
            .map(|view| {
                cx.subscribe(
                    view,
                    |this, view, providers::DownloadModel(model): &providers::DownloadModel, cx| {
                        this.download_model(view, model.clone(), cx)
                    },
                )
            })
            .collect();
        let mut this = Self {
            context,
            route: route.clone(),
            services,
            scope,
            search,
            shortcut_search,
            shortcut_search_button: cx.focus_handle(),
            preferences: None,
            preferences_root: None,
            providers,
            service: None,
            permissions: None,
            local_models: None,
            add_model: false,
            active: navigation::page("app"),
            onboarding: None,
            onboarding_root: None,
            notice: String::new(),
            insights: None,
            imports: None,
            _search_subscription: subscription,
            _shortcut_search_subscriptions: shortcut_search_subscriptions,
            _download_subscriptions: download_subscriptions,
            service_subscription: None,
            settings_subscription: None,
            open_page_subscription: None,
            restart_subscription: None,
            _locale_subscription: locale_subscription,
        };
        this.open_route(route, window, cx);
        this
    }

    #[cfg(test)]
    pub(crate) fn search(&self) -> &Entity<TextInput> {
        &self.search
    }

    pub fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.show_unsaved_provider(cx)
            || self
                .preferences
                .as_ref()
                .is_some_and(|view| view.read(cx).has_unsaved(cx))
            || self.surface_busy(cx)
        {
            self.notice =
                "Save or restore your edits and wait for pending work before leaving.".into();
            cx.notify();
            false
        } else {
            true
        }
    }

    pub fn open_route(&mut self, route: ProductRoute, window: &mut Window, cx: &mut Context<Self>) {
        self.route = route.clone();
        self.scope.session_id = match &route {
            ProductRoute::Export(id) => Some(id.clone()),
            _ => None,
        };
        self.onboarding = None;
        self.onboarding_root = None;
        let (page, surface) = match route {
            ProductRoute::Settings => ("app", None),
            ProductRoute::Transcription => ("transcription", None),
            ProductRoute::Intelligence => ("intelligence", None),
            ProductRoute::Permissions => ("privacy", None),
            ProductRoute::Export(_) => ("app", Some(Surface::Exports)),
            ProductRoute::Import => ("imports", None),
            ProductRoute::Models => ("transcription", None),
            ProductRoute::Integrations => ("developers", Some(Surface::Developers)),
            ProductRoute::Calendar => ("calendar", Some(Surface::Calendar)),
            ProductRoute::Onboarding => {
                let view = cx.new(|cx| {
                    OnboardingView::new(
                        self.services.clone(),
                        self.context.runtime.clone(),
                        window,
                        cx,
                    )
                });
                self.service_subscription =
                    Some(cx.subscribe(&view, |_, _, event: &ProductEvent, cx| {
                        cx.emit(event.clone())
                    }));
                let root = cx.new(|cx| {
                    crate::i18n::LocalizedRoot::with_id("onboarding-locale-root", view.clone(), cx)
                });
                self.onboarding = Some(view);
                self.onboarding_root = Some(root);
                cx.notify();
                return;
            }
        };
        self.active = navigation::page(page);
        self.show_surface(surface, cx);
    }

    pub fn navigate_section(&mut self, section: &str, cx: &mut Context<Self>) {
        self.select_page(navigation::page(section), cx);
    }

    pub fn active_section(&self) -> &'static str {
        self.active.id
    }

    pub fn cancel_shortcut_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(preferences) = &self.preferences {
            preferences.update(cx, |view, cx| view.cancel_shortcut_capture(cx));
        }
    }

    #[cfg(test)]
    pub(crate) fn start_recording_shortcut_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(preferences) = &self.preferences {
            preferences.update(cx, |view, cx| {
                view.set_shortcut_capture(Some(preferences_view::ShortcutCapture::Recording), cx);
                cx.notify();
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn is_capturing_shortcut(&self, cx: &gpui::App) -> bool {
        self.preferences
            .as_ref()
            .is_some_and(|preferences| preferences.read(cx).shortcut_capture.is_some())
    }

    fn show_surface(&mut self, surface: Option<Surface>, cx: &mut Context<Self>) {
        if let Some(previous) = self.service.take() {
            previous.update(cx, |view, cx| view.suspend(cx));
        }
        if let Some((previous, _)) = self.permissions.take() {
            previous.update(cx, |view, cx| view.suspend(cx));
        }
        self.service_subscription = None;
        if let Some(surface) = surface {
            if let Some(preferences) = &self.preferences {
                preferences.update(cx, |view, cx| view.suspend(cx));
            }
            let view = cx
                .new(|cx| SurfaceView::new(self.services.clone(), surface, self.scope.clone(), cx));
            self.service_subscription =
                Some(cx.subscribe(&view, |_, _, event: &ProductEvent, cx| {
                    cx.emit(event.clone())
                }));
            self.service = Some(view);
        } else {
            if navigation::AiPage::of(self.active).is_some() {
                let kinds = [
                    crate::meeting::config::ProviderKind::Stt,
                    crate::meeting::config::ProviderKind::Llm,
                ];
                for (providers, kind) in self.providers.iter().zip(kinds) {
                    providers.update(cx, |view, cx| {
                        view.select_kind(kind, cx);
                        view.refresh(cx);
                    });
                }
            }
            if self.preferences.is_none() {
                let storage_locations = self.services.storage_locations();
                let view = cx.new(|cx| {
                    PreferencesView::new(self.context.runtime.clone(), storage_locations, cx)
                });
                self.settings_subscription = Some(cx.subscribe(
                    &view,
                    |_, _, error: &desktop_runtime::ServiceError, cx| {
                        cx.emit(ProductEvent::Failed(error.clone()))
                    },
                ));
                self.open_page_subscription = Some(cx.subscribe(
                    &view,
                    |this, _, OpenSettingsPage(id): &OpenSettingsPage, cx| {
                        this.select_page(navigation::page(id), cx)
                    },
                ));
                self.restart_subscription =
                    Some(cx.subscribe(&view, |_, _, _: &RestartToUpdate, cx| {
                        cx.emit(RestartToUpdate)
                    }));
                let root = cx.new(|cx| {
                    crate::i18n::LocalizedRoot::with_id("settings-locale-root", view.clone(), cx)
                });
                self.preferences = Some(view);
                self.preferences_root = Some(root);
            }
            if let Some(view) = &self.preferences {
                view.update(cx, |view, cx| view.select(self.active.id, cx));
            }
            if self.active.id == "privacy" {
                let view = cx.new(|cx| {
                    SurfaceView::new(
                        self.services.clone(),
                        Surface::Permissions,
                        self.scope.clone(),
                        cx,
                    )
                });
                let subscription = cx.subscribe(&view, |_, _, event: &ProductEvent, cx| {
                    cx.emit(event.clone())
                });
                self.permissions = Some((view, subscription));
            }
        }
        self.show_local_models(cx);
        self.notice.clear();
        cx.notify();
    }

    fn ai_providers(&self) -> Option<&Entity<providers::ProviderView>> {
        let page = navigation::AiPage::of(self.active)?;
        let index = navigation::AiPage::ALL.iter().position(|ai| *ai == page)?;
        self.providers.get(index)
    }

    fn drop_drafts(&mut self, cx: &mut Context<Self>) {
        self.add_model = false;
        if let Some(view) = self.ai_providers() {
            view.update(cx, |view, cx| view.drop_draft(cx));
        }
        if let Some((view, _)) = &self.local_models {
            view.update(cx, |view, cx| view.drop_model_draft(cx));
        }
    }

    fn open_add_model(&mut self, cx: &mut Context<Self>) {
        self.drop_drafts(cx);
        self.add_model = true;
        cx.notify();
    }

    fn show_local_models(&mut self, cx: &mut Context<Self>) {
        let page = navigation::AiPage::of(self.active).filter(|_| self.service.is_none());
        let language = page == Some(navigation::AiPage::Intelligence);
        if page.is_some()
            && let Some((view, _)) = &self.local_models
        {
            view.update(cx, |view, cx| view.show_models(language, cx));
            return;
        }
        if page.is_some() == self.local_models.is_some() {
            return;
        }
        self.add_model = false;
        if let Some((view, _)) = self.local_models.take() {
            view.update(cx, |view, _| view.suspend());
            return;
        }
        let view = cx.new(|cx| {
            let mut view = local::view::LocalSettingsView::new(
                self.services.clone(),
                Surface::Models,
                self.scope.clone(),
                cx,
            );
            view.show_models(language, cx);
            view
        });
        let subscriptions = [
            cx.subscribe(&view, |_, _, event: &ProductEvent, cx| {
                cx.emit(event.clone())
            }),
            cx.subscribe(&view, |this, _, _: &local::view::ModelsChanged, cx| {
                for view in &this.providers {
                    view.update(cx, |view, cx| view.reload_saved(cx));
                }
            }),
        ];
        self.local_models = Some((view, subscriptions));
    }

    fn download_model(
        &mut self,
        view: Entity<providers::ProviderView>,
        model: String,
        cx: &mut Context<Self>,
    ) {
        let reply = self.services.perform(
            Surface::Models,
            services::Request {
                scope: self.scope.clone(),
                generation: 0,
                cancel: Default::default(),
            },
            services::Mutation {
                operation: local::operation(
                    "download",
                    "Download",
                    services::Action::DownloadModel,
                    Some(&model),
                ),
                fields: Arc::from([]),
            },
        );
        cx.spawn(async move |_, cx| {
            if let Err(error) = reply.await {
                view.update(cx, |view, cx| {
                    view.download_failed(&model, error.to_string(), cx)
                });
            }
        })
        .detach();
    }

    fn surface_busy(&self, cx: &gpui::App) -> bool {
        self.service
            .iter()
            .chain(self.permissions.as_ref().map(|(view, _)| view))
            .any(|view| view.read(cx).has_unsaved(cx))
            || self
                .local_models
                .as_ref()
                .is_some_and(|(view, _)| view.read(cx).has_unsaved())
    }

    fn show_unsaved_provider(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(index) = self
            .providers
            .iter()
            .position(|view| view.read(cx).has_unsaved_besides_adding(cx))
        else {
            return false;
        };
        if navigation::AiPage::of(self.active).is_some() {
            let id = navigation::AiPage::ALL[index].id();
            self.active = navigation::page(id);
            if let Some(view) = &self.preferences {
                view.update(cx, |view, cx| view.select(id, cx));
            }
            self.show_local_models(cx);
        }
        true
    }

    fn select_page(&mut self, page: navigation::Page, cx: &mut Context<Self>) {
        if page != self.active {
            self.drop_drafts(cx);
        }
        if page != self.active && self.show_unsaved_provider(cx) {
            self.notice = "Save or restore provider edits before changing pages.".into();
            cx.notify();
            return;
        }
        if self.surface_busy(cx) {
            self.notice =
                "Finish the current operation or restore form edits before changing pages.".into();
            cx.notify();
            return;
        }
        self.insights = None;
        self.imports = None;
        let surface = match page.id {
            "developers" => Some(Surface::Developers),
            _ if navigation::opens_workspace(page) => {
                cx.emit(OpenWorkspaceSection(page.id));
                cx.notify();
                return;
            }
            _ => None,
        };
        if page != self.active {
            self.clear_shortcut_search(cx);
        }
        self.active = page;
        self.show_surface(surface, cx);
        self.open_search_match(cx);
    }

    fn open_search_match(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).buffer.text.clone();
        let page = self.active;
        let locale = crate::i18n::current_locale(cx);
        if !navigation::opens_advanced(page, &query, locale) {
            return;
        }
        if let Some(view) = &self.service {
            view.update(cx, |view, cx| view.open_advanced(cx));
        } else if let Some(view) = &self.preferences {
            view.update(cx, |view, cx| view.open_advanced(page.id, cx));
        }
    }
}

impl EventEmitter<ProductEvent> for ProductPane {}
impl EventEmitter<OpenWorkspaceSection> for ProductPane {}
impl EventEmitter<RestartToUpdate> for ProductPane {}

const SIDEBAR_WIDTH: Pixels = px(224.);
const CONTENT_TOP: Pixels = px(18.);

fn nav_item(
    id: &'static str,
    active: bool,
    colors: &Theme,
    surface: gpui::Hsla,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(34.))
        .flex_shrink_0()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(radius::FULL)
        .border_1()
        .border_color(gpui::transparent_black())
        .text_sm()
        .line_height(px(20.))
        .cursor_pointer()
        .when_else(
            active,
            |row| {
                row.border_color(colors.border)
                    .bg(surface)
                    .text_color(colors.foreground)
                    .font_weight(crate::ui::theme::MEDIUM)
            },
            |row| {
                row.text_color(colors.muted_foreground)
                    .hover(|style| style.bg(surface.opacity(0.7)).text_color(colors.foreground))
            },
        )
}

impl ProductPane {
    fn sidebar(
        &self,
        colors: &Theme,
        surface: gpui::Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let query = self.search.read(cx).buffer.text.clone();
        let searching = !query.is_empty();
        let locale = crate::i18n::current_locale(cx);
        let focused = self.search.focus_handle(cx).is_focused(window);
        let mut groups: Vec<(&'static str, Vec<navigation::Page>)> = Vec::new();
        for page in navigation::PAGES
            .iter()
            .copied()
            .filter(|page| navigation::in_sidebar(*page))
            .filter(|page| navigation::matches(*page, &query, locale))
        {
            match groups.iter_mut().find(|(group, _)| *group == page.group) {
                Some((_, pages)) => pages.push(page),
                None => groups.push((page.group, vec![page])),
            }
        }
        groups.sort_by_key(|(group, _)| navigation::GROUPS.iter().position(|name| name == group));
        let muted = colors.muted_foreground;
        let go_home = crate::i18n::t_resolved("Go home", cx);
        let clear_search = crate::i18n::t_resolved("Clear search", cx);
        let no_results = crate::i18n::t_resolved("No results found.", cx);
        let settings_nav_label = crate::i18n::t_resolved("Settings", cx);
        let inset = crate::zoom::window_controls_top(cx);
        let header = div()
            .h(inset + px(31.))
            .flex_shrink_0()
            .pt(inset)
            .pl(crate::zoom::window_controls_gutter(cx) - px(8.))
            .flex()
            .items_start()
            .child(
                div()
                    .id("settings-back")
                    .debug_selector(|| "settings-back".into())
                    .a11y_button(go_home.text)
                    .a11y_language(go_home.locale)
                    .group("settings-back")
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(radius::FULL)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.accent))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.can_close(cx) {
                            cx.emit(ProductEvent::NavigateWorkspace);
                        }
                    }))
                    .child(
                        controls::icon("workspace/ArrowLeft02Icon.svg", 16., muted)
                            .group_hover("settings-back", |style| {
                                style.text_color(colors.foreground)
                            }),
                    ),
            )
            .child(crate::platform::windows::title_area());
        let search = div().pb_3().flex_shrink_0().child(
            controls::search_field(focused, self.search.clone(), colors)
                .when(!focused, |view| view.bg(gpui::transparent_black()))
                .w_full()
                .h(px(32.))
                .px(px(9.))
                .text_size(px(14.))
                .when(searching, |view| {
                    view.child(
                        div()
                            .id("clear-settings-search")
                            .a11y_button(clear_search.text)
                            .a11y_language(clear_search.locale)
                            .group("clear-settings-search")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search
                                    .update(cx, |search, cx| search.set_text(String::new(), cx));
                                cx.notify();
                            }))
                            .child(
                                controls::icon("product/XIcon.svg", 16., muted)
                                    .group_hover("clear-settings-search", |style| {
                                        style.text_color(colors.foreground)
                                    }),
                            ),
                    )
                }),
        );
        let list = div()
            .flex()
            .flex_col()
            .gap_6()
            .pb_8()
            .when(groups.is_empty(), |view| {
                view.child(
                    div()
                        .px_3()
                        .py_8()
                        .flex()
                        .flex_col()
                        .items_center()
                        .text_color(muted)
                        .child(controls::icon("Search01Icon.svg", 32., muted.opacity(0.7)).mb_2())
                        .child(
                            div()
                                .id("settings-no-results")
                                .a11y_text(no_results.text)
                                .a11y_language(no_results.locale)
                                .text_sm()
                                .child(no_results.text),
                        ),
                )
            })
            .children(groups.into_iter().map(|(group, pages)| {
                let group_label = crate::i18n::t_resolved(group, cx);
                div()
                    .id(group)
                    .a11y_group(gpui::Role::List, group_label.text)
                    .a11y_language(group_label.locale)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_size(px(11.))
                            .line_height(px(16.5))
                            .font(crate::ui::theme::heading_font())
                            .text_color(muted.opacity(0.6))
                            .child(group_label.text.to_uppercase()),
                    )
                    .children(pages.into_iter().map(|page| {
                        let active = page.id == self.active.id;
                        let tint = if active { colors.foreground } else { muted };
                        let group = SharedString::from(format!("settings-nav-{}", page.id));
                        let page_label = crate::i18n::t_resolved(page.label, cx);
                        nav_item(page.id, active, colors, surface)
                            .a11y_row(page_label.text, active)
                            .a11y_language(page_label.locale)
                            .group(group.clone())
                            .on_click(cx.listener(move |this, _, _, cx| this.select_page(page, cx)))
                            .child(
                                controls::icon(page.icon, 15., tint).group_hover(group, |style| {
                                    style.text_color(colors.foreground)
                                }),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(page_label.text))
                    }))
            }));
        div()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .flex_shrink_0()
            .px_2()
            .flex()
            .flex_col()
            .child(header)
            .child(search)
            .child(
                div()
                    .id("settings-navigation")
                    .a11y_group(gpui::Role::Navigation, settings_nav_label.text)
                    .a11y_language(settings_nav_label.locale)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    fn title(&self, cx: &gpui::App) -> &'static str {
        match self.service.as_ref().map(|view| view.read(cx).surface) {
            Some(surface) => surface.title(),
            None => match self.active.id {
                "insights" => "Your insights",
                _ => self.active.label,
            },
        }
    }

    fn header(&self, colors: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let title = crate::i18n::t_resolved(self.title(cx), cx);
        let add = crate::i18n::t_resolved("Add model", cx);
        let action = if navigation::AiPage::of(self.active).is_some() && self.service.is_none() {
            Some(
                Button::new("add-model", ButtonVariant::Outline, colors)
                    .child(controls::icon(
                        "editor/PlusIcon.svg",
                        14.,
                        colors.foreground,
                    ))
                    .label(add.text)
                    .a11y_language(add.locale)
                    .debug_selector(|| "add-model".into())
                    .on_click(cx.listener(|this, _, _, cx| this.open_add_model(cx)))
                    .into_any_element(),
            )
        } else {
            None
        };
        let (action, stacked) = if self.service.is_none() && self.active.id == "shortcuts" {
            let (action, stacked) = self.shortcut_search(colors, window, cx);
            (Some(action), stacked)
        } else {
            (action, None)
        };
        let inset = crate::zoom::window_controls_top(cx);
        let header = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .child(
                crate::platform::windows::title_area()
                    .flex_auto()
                    .h(px(48.))
                    .pt(inset)
                    .pl_5()
                    .child(
                        div().h(px(28.)).flex().items_center().child(
                            controls::page_title(title.text)
                                .debug_selector(|| "settings-title".into())
                                .a11y_language(title.locale),
                        ),
                    ),
            )
            .children(action.map(|action| {
                div()
                    .ml_auto()
                    .h(px(48.))
                    .pt(inset)
                    .pl_3()
                    .pr_5()
                    .child(action)
            }));
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(header)
            .children(stacked.map(|row| div().px_5().pb_2().child(row)))
    }

    fn clear_shortcut_search(&mut self, cx: &mut Context<Self>) {
        self.shortcut_search
            .update(cx, |search, cx| search.set_text(String::new(), cx));
        self.filter_shortcuts(String::new(), cx);
    }

    fn filter_shortcuts(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(preferences) = &self.preferences {
            preferences.update(cx, |view, cx| {
                view.shortcut_query = query;
                cx.notify();
            });
        }
        cx.notify();
    }

    fn shortcut_search(
        &self,
        colors: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (gpui::AnyElement, Option<gpui::AnyElement>) {
        let label = crate::i18n::t_resolved("Search shortcuts", cx);
        let clear = crate::i18n::t_resolved("Clear search", cx);
        let searching = !self.shortcut_search.read(cx).buffer.text.is_empty();
        let focused = self.shortcut_search.focus_handle(cx).is_focused(window);
        let expanded = focused || searching;
        let stacked = expanded && window.viewport_size().width < px(716.);
        let muted = colors.muted_foreground;
        let hover = colors.accent;
        let button = div()
            .id("shortcut-search-button")
            .debug_selector(|| "shortcut-search-button".into())
            .a11y_button(label.text)
            .a11y_language(label.locale)
            .track_focus(&self.shortcut_search_button.clone().tab_stop(!expanded))
            .size(px(28.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(radius::FULL)
            .cursor_pointer()
            .when(!expanded, |button| {
                button
                    .hover(move |style| style.bg(hover))
                    .focus_visible(move |style| style.bg(hover))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.cancel_shortcut_capture(cx);
                this.shortcut_search
                    .update(cx, |input, cx| input.focus_handle(cx).focus(window, cx));
                cx.notify();
            }))
            .child(controls::icon(
                "Search01Icon.svg",
                16.,
                if expanded { muted } else { colors.foreground },
            ));
        if !expanded {
            return (button.into_any_element(), None);
        }
        let field = div()
            .id("shortcut-search")
            .debug_selector(|| "shortcut-search".into())
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.cancel_shortcut_capture(cx)))
            .h(px(32.))
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .text_sm()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.cancel_shortcut_capture(cx);
                    this.clear_shortcut_search(cx);
                    this.shortcut_search_button.focus(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(20.))
                    .line_height(px(20.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(self.shortcut_search.clone()),
            )
            .when(searching, |field| {
                field.child(
                    div()
                        .id("clear-shortcut-search")
                        .a11y_button(clear.text)
                        .a11y_language(clear.locale)
                        .group("clear-shortcut-search")
                        .size(px(20.))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(radius::FULL)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_shortcut_search(cx);
                            this.shortcut_search
                                .update(cx, |search, cx| search.focus_handle(cx).focus(window, cx));
                        }))
                        .child(
                            controls::icon("product/XIcon.svg", 13., muted)
                                .group_hover("clear-shortcut-search", |style| {
                                    style.text_color(colors.foreground)
                                }),
                        ),
                )
            });
        if stacked {
            let field = field
                .w_full()
                .pl_3()
                .pr_1()
                .rounded(radius::FULL)
                .when(focused, |field| field.bg(colors.muted));
            return (button.into_any_element(), Some(field.into_any_element()));
        }
        let field = div()
            .w(px(192.))
            .h(px(32.))
            .flex()
            .items_center()
            .rounded(radius::FULL)
            .border_1()
            .border_color(if focused { colors.ring } else { colors.input })
            .child(button)
            .child(field.flex_1().pr_1());
        (field.into_any_element(), None)
    }

    fn notice(&self, colors: &Theme) -> Option<gpui::Stateful<Div>> {
        (!self.notice.is_empty()).then(|| {
            div()
                .id("settings-notice")
                .debug_selector(|| "settings-notice".into())
                .a11y_status(self.notice.clone(), true)
                .text_sm()
                .text_color(colors.destructive)
                .child(self.notice.clone())
        })
    }

    fn page(&mut self, colors: &Theme, cx: &mut Context<Self>) -> Div {
        let preferences = self.service.is_none()
            && matches!(
                self.active.id,
                "app" | "notifications" | "shortcuts" | "meetings" | "privacy" | "dictation"
            );
        if preferences && let Some(view) = self.preferences.clone() {
            let permissions = self.permissions.as_ref().map(|(view, _)| view.clone());
            let notice = self.notice(colors);
            let page = div().flex().flex_col().gap_8();
            if let Some(localized) = self.preferences_root.clone() {
                return page.child(localized).children(notice).children(permissions);
            }
            return page.child(view).children(notice).children(permissions);
        }
        let surface = self.service.as_ref().map(|view| view.read(cx).surface);
        if matches!(surface, None | Some(Surface::Developers))
            && let Some(page) = self.hub_page(colors, cx)
        {
            return page;
        }
        div()
            .flex()
            .flex_col()
            .gap_6()
            .children(self.notice(colors))
            .when_some(self.service.clone(), |view, service| view.child(service))
            .when_some(
                navigation::AiPage::of(self.active).filter(|_| self.service.is_none()),
                |view, page| {
                    let subtitle = crate::i18n::t_resolved(page.subtitle(), cx);
                    let local_models = self
                        .local_models
                        .as_ref()
                        .map(|(view, _)| view.clone())
                        .filter(|view| !view.read(cx).shows_nothing());
                    let content = match page {
                        navigation::AiPage::Voice => {
                            let vocabulary = self
                                .preferences_root
                                .clone()
                                .map(|root| root.into_any_element())
                                .or_else(|| {
                                    self.preferences.clone().map(|view| view.into_any_element())
                                });
                            div()
                                .flex()
                                .flex_col()
                                .gap_10()
                                .children(self.providers.first().cloned())
                                .children(local_models)
                                .children(vocabulary)
                        }
                        navigation::AiPage::Intelligence => div()
                            .flex()
                            .flex_col()
                            .gap_10()
                            .children(self.providers.get(1).cloned())
                            .children(local_models),
                    };
                    view.child(
                        controls::description(subtitle.text, colors).a11y_language(subtitle.locale),
                    )
                    .child(content)
                },
            )
    }
}

impl ProductPane {
    fn add_model_dialog(
        &self,
        colors: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let page = navigation::AiPage::of(self.active)
            .filter(|_| self.add_model && self.service.is_none())?;
        let models = self
            .local_models
            .as_ref()
            .map(|(view, _)| view.read(cx).addable_models())
            .unwrap_or_default();
        let title = crate::i18n::t_resolved("Add model", cx);
        let group = |label: &'static str, cx: &mut Context<Self>| {
            div()
                .px_2()
                .pt_3()
                .pb_1()
                .text_xs()
                .line_height(px(16.))
                .font(crate::ui::theme::heading_font())
                .text_color(colors.muted_foreground)
                .child(crate::i18n::t(label, cx))
        };
        let entry = |id: String, name: SharedString| {
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id.clone())
                .a11y_button(name.clone())
                .h(px(32.))
                .px_2()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .rounded(radius::MD)
                .text_sm()
                .cursor_pointer()
                .hover(|style| style.bg(colors.accent))
                .child(name)
        };
        let empty = models.is_empty().then(|| {
            controls::description(
                crate::i18n::t("No on-device models to add.", cx).to_owned(),
                colors,
            )
        });
        let model_group = (!models.is_empty()).then(|| group("On-device models", cx));
        let model_entries = models
            .into_iter()
            .map(|row| {
                let id = row.id.clone();
                entry(format!("add-model-{id}"), row.title.to_string().into()).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.add_model = false;
                        if let Some((view, _)) = &this.local_models {
                            view.update(cx, |view, cx| view.add_model(id.clone(), cx));
                        }
                        cx.notify();
                    }),
                )
            })
            .collect::<Vec<_>>();
        let dialog = workspace_list::glass_dialog(*colors)
            .w(px(360.))
            .bg(colors.background)
            .a11y_dialog_language(title.text, title.locale)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .font(crate::ui::theme::heading_font())
                            .child(title.text),
                    )
                    .child(controls::description(
                        crate::i18n::t(page.subtitle(), cx).to_owned(),
                        colors,
                    )),
            )
            .child(
                div()
                    .id("add-model-options")
                    .debug_selector(|| "add-model-options".into())
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(empty)
                    .children(model_group)
                    .children(model_entries),
            )
            .child(div().flex().justify_end().child(
                workspace_list::dialog_button("dialog-cancel", "Cancel", false, *colors).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.add_model = false;
                        cx.notify();
                    }),
                ),
            ));
        Some(workspace_list::modal(window, dialog.into_any_element()))
    }
}

impl Render for ProductPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(onboarding) = self.onboarding_root.clone() {
            return div().size_full().child(onboarding);
        }
        if let Some(onboarding) = self.onboarding.clone() {
            return div().size_full().child(onboarding);
        }
        let colors = theme(window);
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let surface = if dark { colors.accent } else { colors.card };
        let sidebar = self.sidebar(&colors, surface, window, cx);
        let header = self.header(&colors, window, cx);
        let page = self.page(&colors, cx);
        let add_model = self.add_model_dialog(&colors, window, cx);
        div()
            .relative()
            .size_full()
            .flex()
            .bg(colors.background)
            .text_color(colors.foreground)
            .font_family(system_font(cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.add_model {
                        this.add_model = false;
                    } else {
                        this.search
                            .update(cx, |search, cx| search.set_text(String::new(), cx));
                    }
                    cx.notify();
                }
            }))
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .bg(surface)
                    .border_l_1()
                    .border_color(colors.border)
                    .child(header)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("product-content")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .px_5()
                                    .pt(CONTENT_TOP)
                                    .pb_6()
                                    .child(page),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .h(CONTENT_TOP)
                                    .bg(gpui::linear_gradient(
                                        180.,
                                        gpui::linear_color_stop(surface, 0.),
                                        gpui::linear_color_stop(surface.opacity(0.), 1.),
                                    )),
                            ),
                    ),
            )
            .children(add_model)
    }
}

#[cfg(test)]
mod tests {
    use desktop_runtime::{Profile, RuntimeHandle};
    use gpui::{Modifiers, TestAppContext};

    use super::*;

    #[gpui::test]
    fn the_settings_title_lines_up_with_the_back_arrow(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();

        let (pane, cx) = cx.add_window_view(|window, cx| {
            ProductPane::new(
                LaneContext {
                    runtime: runtime.clone(),
                },
                ProductRoute::Settings,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(900.), px(1600.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();

        let back = cx.debug_bounds("settings-back").expect("the back arrow");
        let title = cx
            .debug_bounds("settings-title")
            .expect("the header's title");
        assert_eq!(
            title.center().y,
            back.center().y,
            "{title:?} beside {back:?}"
        );
        assert!(title.left() > back.right());
        assert_eq!(
            back.left(),
            cx.update(|_, cx| crate::zoom::window_controls_gutter(cx))
        );

        drop(pane);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn privacy_and_data_shows_why_leaving_was_blocked(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();

        let (pane, cx) = cx.add_window_view(|window, cx| {
            ProductPane::new(
                LaneContext {
                    runtime: runtime.clone(),
                },
                ProductRoute::Permissions,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(900.), px(1600.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert_eq!(pane.read_with(cx, |pane, _| pane.active.id), "privacy");

        pane.update(cx, |pane, cx| {
            pane.notice =
                "Finish the current operation or restore form edits before changing pages.".into();
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-notice").is_some());

        drop(pane);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn hub_pages_open_their_linked_pages(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();

        for (route, hub, link, selector) in [
            (
                ProductRoute::Integrations,
                "developers",
                "calendar",
                "page-link-calendar",
            ),
            (
                ProductRoute::Integrations,
                "developers",
                "imports",
                "page-link-imports",
            ),
            (
                ProductRoute::Integrations,
                "developers",
                "automations",
                "page-link-automations",
            ),
        ] {
            let (pane, cx) = cx.add_window_view(|window, cx| {
                ProductPane::new(
                    LaneContext {
                        runtime: runtime.clone(),
                    },
                    route,
                    window,
                    cx,
                )
            });
            let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
            let recorded = opened.clone();
            let _subscription = cx.update(|_, cx| {
                cx.subscribe(&pane, move |_, OpenWorkspaceSection(section), _| {
                    recorded.lock().unwrap().push(*section);
                })
            });
            cx.simulate_resize(gpui::size(px(900.), px(4000.)));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.run_until_parked();
            assert_eq!(pane.read_with(cx, |pane, _| pane.active.id), hub);
            let button = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{hub} links to {link}"));
            cx.simulate_click(button.center(), Modifiers::none());
            cx.run_until_parked();
            if navigation::opens_workspace(navigation::page(link)) {
                assert_eq!(*opened.lock().unwrap(), vec![link]);
                assert_eq!(pane.read_with(cx, |pane, _| pane.active.id), hub);
            } else {
                assert_eq!(pane.read_with(cx, |pane, _| pane.active.id), link);
            }
            drop(pane);
        }

        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn searching_for_webhooks_opens_integrations_advanced_group(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();

        let (pane, cx) = cx.add_window_view(|window, cx| {
            ProductPane::new(
                LaneContext {
                    runtime: runtime.clone(),
                },
                ProductRoute::Integrations,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(900.), px(4000.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("integrations-advanced").is_none());

        pane.update(cx, |pane, cx| {
            pane.search
                .update(cx, |search, cx| search.set_text("webhooks".into(), cx));
            pane.open_search_match(cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("integrations-advanced").is_some());

        pane.update(cx, |pane, cx| {
            pane.search
                .update(cx, |search, cx| search.set_text("short".into(), cx));
            pane.select_page(navigation::page("shortcuts"), cx);
            pane.start_recording_shortcut_capture(cx);
        });
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.run_until_parked();
        };
        let shown = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
            cx.debug_bounds(selector).is_some()
        };
        draw(cx);
        assert!(shown(cx, "shortcut-keys:Bold"));

        let button = cx.debug_bounds("shortcut-search-button").unwrap();
        cx.simulate_click(button.center(), Modifiers::none());
        draw(cx);
        assert!(!pane.read_with(cx, |pane, cx| pane.is_capturing_shortcut(cx)));
        cx.simulate_input("code block");
        draw(cx);
        assert!(shown(cx, "shortcut-keys:Code block"));
        assert!(!shown(cx, "shortcut-keys:Bold"));

        let search = if cfg!(target_os = "macos") {
            "⌘k"
        } else {
            "ctrl+k"
        };
        pane.update(cx, |pane, cx| pane.clear_shortcut_search(cx));
        cx.simulate_input(search);
        draw(cx);
        assert!(shown(cx, "shortcut-keys:Search"));
        assert!(!shown(cx, "shortcut-keys:Find"));

        pane.update(cx, |pane, cx| pane.clear_shortcut_search(cx));
        cx.simulate_input("no such shortcut");
        draw(cx);
        assert!(cx.debug_bounds("shortcut-search-empty").is_some());
        assert!(!shown(cx, "shortcut-keys:Search"));

        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(shown(cx, "shortcut-keys:Bold"));
        assert!(cx.debug_bounds("shortcut-search-empty").is_none());
        cx.update(|window, cx| {
            let pane = pane.read(cx);
            assert!(pane.shortcut_search_button.is_focused(window));
            assert_eq!(pane.search.read(cx).buffer.text, "short");
        });

        let button = cx.debug_bounds("shortcut-search-button").unwrap();
        cx.simulate_click(button.center(), Modifiers::none());
        cx.simulate_input("bold");
        draw(cx);
        assert!(!shown(cx, "shortcut-keys:Italic"));
        pane.update(cx, |pane, cx| {
            pane.select_page(navigation::page("app"), cx);
            pane.select_page(navigation::page("shortcuts"), cx);
        });
        draw(cx);
        assert!(
            shown(cx, "shortcut-keys:Italic"),
            "the search resets when the page changes"
        );

        pane.update(cx, |pane, cx| {
            pane.shortcut_search
                .update(cx, |input, cx| input.set_text("bold".into(), cx));
            pane.filter_shortcuts("bold".into(), cx);
        });
        cx.update(|window, cx| {
            let preferences = pane.read(cx).preferences.clone().unwrap();
            let focus = preferences.read(cx).recording_shortcut_focus.clone();
            focus.focus(window, cx);
        });
        pane.update(cx, |pane, cx| pane.start_recording_shortcut_capture(cx));
        draw(cx);
        let field = cx.debug_bounds("shortcut-search").unwrap();
        cx.simulate_click(field.center(), Modifiers::none());
        draw(cx);
        assert!(
            !pane.read_with(cx, |pane, cx| pane.is_capturing_shortcut(cx)),
            "focusing the search field ends an assignment"
        );
        drop(pane);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }
}
