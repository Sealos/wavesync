use desktop_runtime::{Result, RuntimeHandle};
use futures::future::BoxFuture;
use gpui::{
    AnyElement, ClipboardItem, Context, Div, Entity, Global, Render, SharedString, Subscription,
    Window, div, prelude::*, px,
};
use sqlx::SqlitePool;

use super::webhooks::{self, WebhookInfo};
use crate::i18n;
use crate::ui::a11y::Accessible;
use crate::ui::components::{Button, ButtonVariant};
use crate::{
    application::toasts,
    product::controls,
    ui::{
        input::{InputEvent, TextInput},
        theme::{Theme, monospace_font, radius, theme},
    },
};

#[derive(Clone)]
pub struct Developers {
    pub runtime: RuntimeHandle,
}

impl Global for Developers {}

impl Developers {
    fn db<T: Send + 'static, F>(
        &self,
        work: impl FnOnce(SqlitePool) -> F + Send + 'static,
    ) -> BoxFuture<'static, Result<T>>
    where
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let runtime = self.runtime.clone();
        Box::pin(async move {
            runtime
                .service(move |services| work(services.db.pool().clone()))?
                .receive()
                .await
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Success,
    Error,
}

pub struct DevelopersView {
    webhooks: Vec<WebhookInfo>,
    created_secret: Option<String>,
    creating_webhook: bool,
    testing: bool,
    webhook_url: Entity<TextInput>,
    loaded_local: bool,
    advanced: bool,
    _subscriptions: Vec<Subscription>,
}

impl DevelopersView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let webhook_url =
            cx.new(|cx| TextInput::new("https://example.com/webhooks/wavesync", cx).inline());
        let subscriptions = vec![
            cx.subscribe(&webhook_url, |this, _, event, cx| match event {
                InputEvent::Submitted => this.create_webhook(cx),
                _ => cx.notify(),
            }),
            cx.observe_global::<i18n::LocaleState>(|_, cx| cx.notify()),
            cx.observe_global::<Developers>(|this, cx| this.load_local(cx)),
        ];
        let mut view = Self {
            webhooks: Vec::new(),
            created_secret: None,
            creating_webhook: false,
            testing: false,
            webhook_url,
            loaded_local: false,
            advanced: false,
            _subscriptions: subscriptions,
        };
        view.load_local(cx);
        view
    }

    pub fn open_advanced(&mut self, cx: &mut Context<Self>) {
        if !self.advanced {
            self.advanced = true;
            cx.notify();
        }
    }

    fn advanced_toggle(&self, colors: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let label = i18n::t_resolved("Advanced", cx);
        controls::disclosure(
            "advanced-developers",
            label.text,
            self.advanced,
            colors,
            cx.listener(|this, _, _, cx| {
                this.advanced = !this.advanced;
                cx.notify();
            }),
        )
        .a11y_language(label.locale)
        .into_any_element()
    }

    fn run<T: 'static>(
        &mut self,
        work: BoxFuture<'static, Result<T>>,
        done: impl FnOnce(&mut Self, Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                done(this, result, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toast(&mut self, tone: Tone, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        match tone {
            Tone::Success => toasts::success(message, cx),
            Tone::Error => toasts::error(message, cx),
        }
    }

    fn toast_resolved(
        &mut self,
        tone: Tone,
        text: impl Into<SharedString>,
        locale: &'static str,
        cx: &mut Context<Self>,
    ) {
        let toast = match tone {
            Tone::Success => toasts::Toast::success(text),
            Tone::Error => toasts::Toast::error(text),
        };
        toasts::show(toast.locale(locale), cx);
    }

    fn copy(&mut self, text: String, message: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let resolved = i18n::t_resolved(message, cx);
        self.toast_resolved(Tone::Success, resolved.text, resolved.locale, cx);
    }

    fn load_local(&mut self, cx: &mut Context<Self>) {
        if cx.has_global::<Developers>() && !std::mem::replace(&mut self.loaded_local, true) {
            self.load_webhooks(cx);
        }
    }

    fn load_webhooks(&mut self, cx: &mut Context<Self>) {
        let Some(developers) = cx.try_global::<Developers>().cloned() else {
            return;
        };
        self.run(
            developers.db(|pool| async move { webhooks::list(&pool).await }),
            |this, result, _| {
                if let Ok(list) = result {
                    this.webhooks = list;
                }
            },
            cx,
        );
    }

    fn create_webhook(&mut self, cx: &mut Context<Self>) {
        let Some(developers) = cx.try_global::<Developers>().cloned() else {
            return;
        };
        let url = self.webhook_url.read(cx).buffer.text.trim().to_owned();
        if url.is_empty() || self.creating_webhook {
            return;
        }
        self.webhook_url
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.creating_webhook = true;
        self.run(
            developers.db(move |pool| async move { webhooks::create(&pool, &url, &[]).await }),
            |this, result, cx| {
                this.creating_webhook = false;
                match result {
                    Ok(created) => {
                        this.created_secret = Some(created.secret);
                        this.load_webhooks(cx);
                    }
                    Err(error) => this.toast(Tone::Error, error.to_string(), cx),
                }
            },
            cx,
        );
    }

    fn webhook_action(&mut self, id: String, action: WebhookAction, cx: &mut Context<Self>) {
        let Some(developers) = cx.try_global::<Developers>().cloned() else {
            return;
        };
        if action == WebhookAction::Test {
            self.testing = true;
        }
        self.run(
            developers.db(move |pool| async move {
                match action {
                    WebhookAction::Delete => webhooks::delete(&pool, &id).await.map(|()| None),
                    WebhookAction::SetActive(active) => {
                        webhooks::set_active(&pool, &id, active).await.map(|_| None)
                    }
                    WebhookAction::Test => webhooks::test(&pool, &id).await.map(Some),
                }
            }),
            move |this, result, cx| {
                if action == WebhookAction::Test {
                    this.testing = false;
                }
                match result {
                    Ok(Some(delivery)) if delivery.delivered => {
                        let (message, locale) = i18n::tf_resolved(
                            "Test delivered ({0})",
                            &[("0", &delivery.status.to_string())],
                            cx,
                        );
                        this.toast_resolved(Tone::Success, message, locale, cx);
                        this.load_webhooks(cx);
                    }
                    Ok(Some(delivery)) => {
                        let (message, locale) = i18n::tf_resolved(
                            "Test failed ({0})",
                            &[("0", &delivery.status.to_string())],
                            cx,
                        );
                        this.toast_resolved(Tone::Error, message, locale, cx);
                        this.load_webhooks(cx);
                    }
                    Ok(None) => this.load_webhooks(cx),
                    Err(error) => this.toast(Tone::Error, error.to_string(), cx),
                }
            },
            cx,
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
enum WebhookAction {
    Delete,
    SetActive(bool),
    Test,
}

fn small(colors: &Theme) -> Div {
    div()
        .text_xs()
        .line_height(px(16.))
        .text_color(colors.muted_foreground)
}

fn code(text: impl Into<SharedString>, colors: &Theme, cx: &gpui::App) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .px(px(6.))
        .py(px(2.))
        .rounded(radius::SM)
        .bg(colors.muted)
        .font_family(monospace_font(cx))
        .text_xs()
        .line_height(px(16.))
        .whitespace_nowrap()
        .child(text.into())
}

fn input_box(input: Entity<TextInput>, max_width: f32, colors: &Theme) -> Div {
    div()
        .flex_1()
        .max_w(px(max_width))
        .h(px(32.))
        .px_3()
        .flex()
        .items_center()
        .rounded(radius::FULL)
        .border_1()
        .border_color(colors.input)
        .text_sm()
        .overflow_hidden()
        .child(div().w_full().child(input))
}

impl DevelopersView {
    fn created(
        &self,
        id: &'static str,
        notice: &'static str,
        value: String,
        copied: &'static str,
        colors: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let copy = i18n::t_resolved("Copy", cx);
        div()
            .mt_3()
            .p_3()
            .rounded(radius::LG)
            .border_1()
            .border_color(colors.border)
            .bg(colors.muted.opacity(0.3))
            .child(small(colors).child(i18n::t(notice, cx)))
            .child(
                div()
                    .mt_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(code(value.clone(), colors, cx))
                    .child(
                        Button::new(id, ButtonVariant::Ghost, colors)
                            .a11y_button(copy.text)
                            .a11y_language(copy.locale)
                            .child(controls::icon(
                                "product/CopyIcon.svg",
                                14.,
                                colors.foreground,
                            ))
                            .child(copy.text)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy(value.clone(), copied, cx);
                                this.created_secret = None;
                            })),
                    ),
            )
    }

    fn webhooks_section(&self, colors: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(controls::section_title(i18n::t("Webhooks", cx)))
            .child(
                div()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(input_box(self.webhook_url.clone(), 448., colors))
                            .child(
                                Button::new("add-webhook", ButtonVariant::Outline, colors)
                                    .disabled(self.creating_webhook)
                                    .child(i18n::t("Add webhook", cx))
                                    .when(!self.creating_webhook, |button| {
                                        button.on_click(
                                            cx.listener(|this, _, _, cx| this.create_webhook(cx)),
                                        )
                                    }),
                            ),
                    )
                    .when_some(self.created_secret.clone(), |view, secret| {
                        view.child(self.created(
                            "copy-signing-secret",
                            "Copy this signing secret now — it is only shown once.",
                            secret,
                            "Signing secret copied",
                            colors,
                            cx,
                        ))
                    })
                    .when(!self.webhooks.is_empty(), |view| {
                        view.child(
                            div().mt_3().flex().flex_col().gap(px(6.)).children(
                                self.webhooks
                                    .iter()
                                    .map(|webhook| self.webhook_row(webhook, colors, cx)),
                            ),
                        )
                    }),
            )
    }

    fn webhook_row(&self, webhook: &WebhookInfo, colors: &Theme, cx: &mut Context<Self>) -> Div {
        let mut status = Vec::new();
        if !webhook.active {
            status.extend([
                i18n::t("Paused", cx).to_string(),
                i18n::t("not receiving events", cx).to_string(),
            ]);
        }
        status.push(if webhook.events.is_empty() {
            i18n::t("All events", cx).to_string()
        } else {
            webhook.events.join(", ")
        });
        if webhook.last_delivery_at.is_some() {
            status.push(
                i18n::tf(
                    "Last delivery {0}",
                    &[("0", &webhook.last_delivery_status.to_string())],
                    cx,
                )
                .to_string(),
            );
        }
        let (id, active) = (webhook.id.clone(), webhook.active);
        let key = |name: &str| SharedString::from(format!("webhook-{name}-{}", webhook.id));
        let toggle_label = i18n::t_resolved(if active { "Pause" } else { "Enable" }, cx);
        let test_label = i18n::t_resolved("Test", cx);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .text_sm()
            .line_height(px(20.))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .when(!active, |view| {
                                view.text_color(colors.muted_foreground).line_through()
                            })
                            .child(webhook.url.clone()),
                    )
                    .child(small(colors).child(status.join(" · "))),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(key("toggle"), ButtonVariant::Ghost, colors)
                            .a11y_button(toggle_label.text)
                            .a11y_language(toggle_label.locale)
                            .child(toggle_label.text)
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, _, cx| {
                                    this.webhook_action(
                                        id.clone(),
                                        WebhookAction::SetActive(!active),
                                        cx,
                                    )
                                }
                            })),
                    )
                    .child(
                        Button::new(key("test"), ButtonVariant::Ghost, colors)
                            .disabled(self.testing)
                            .a11y_button(test_label.text)
                            .a11y_language(test_label.locale)
                            .child(test_label.text)
                            .when(!self.testing, |button| {
                                let id = id.clone();
                                button.on_click(cx.listener(move |this, _, _, cx| {
                                    this.webhook_action(id.clone(), WebhookAction::Test, cx)
                                }))
                            }),
                    )
                    .child(
                        Button::new(key("delete"), ButtonVariant::Ghost, colors)
                            .child(controls::icon(
                                "product/TrashIcon.svg",
                                14.,
                                colors.destructive,
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.webhook_action(id.clone(), WebhookAction::Delete, cx)
                            })),
                    ),
            )
    }
}

impl Render for DevelopersView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(window);
        let advanced = self.advanced.then(|| {
            div()
                .debug_selector(|| "integrations-advanced".into())
                .flex()
                .flex_col()
                .gap_8()
                .child(self.webhooks_section(&colors, cx))
        });
        div().child(controls::disclosure_section(
            self.advanced_toggle(&colors, cx),
            advanced,
        ))
    }
}
