use gpui::{AnyElement, Context, Div, SharedString, Stateful, div, prelude::*, px};

use super::{ProductPane, controls};
use crate::ui::a11y::Accessible;

const LOCAL_USER: &str = "00000000-0000-0000-0000-000000000000";

fn heading(text: crate::i18n::LocalizedText) -> Stateful<Div> {
    div()
        .id(text.text)
        .a11y_heading(text.text, 3)
        .a11y_language(text.locale)
        .text_sm()
        .line_height(px(20.))
        .font(crate::ui::theme::heading_font())
        .child(text.text)
}

fn container(
    title: crate::i18n::LocalizedText,
    description: Option<AnyElement>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_start()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(heading(title))
                .when_some(description, |view, description| view.child(description)),
        )
        .when_some(action, |view, action| {
            view.child(div().flex_shrink_0().child(action))
        })
}

fn section(title: crate::i18n::LocalizedText) -> Div {
    div()
        .mb_2()
        .child(controls::section_title(title.text).a11y_language(title.locale))
}

impl ProductPane {
    pub(super) fn hub_page(
        &mut self,
        colors: &crate::ui::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        Some(match self.active.id {
            "developers" => div()
                .flex()
                .flex_col()
                .gap_8()
                .child(self.page_links(
                    "Connected apps",
                    &[
                        ("calendar", "Calendars"),
                        ("imports", "Import notes"),
                        ("automations", "Automations"),
                    ],
                    colors,
                    cx,
                ))
                .children(self.service.clone()),
            "imports" => {
                let runtime = self.context.runtime.clone();
                let view = self.imports.get_or_insert_with(|| {
                    cx.new(|cx| super::local::imports_view::ImportsView::new(runtime, cx))
                });
                div().child(view.clone())
            }
            "insights" => {
                let runtime = self.context.runtime.clone();
                let view = self.insights.get_or_insert_with(|| {
                    cx.new(|cx| super::insights::InsightsView::new(runtime, LOCAL_USER.into(), cx))
                });
                div().child(view.clone())
            }
            _ => return None,
        })
    }

    fn page_links(
        &self,
        heading: &'static str,
        links: &[(&'static str, &'static str)],
        colors: &crate::ui::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = crate::i18n::t_resolved("Open", cx);
        let repeated = links.len() > 1;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(section(crate::i18n::t_resolved(heading, cx)))
            .children(links.iter().map(|&(id, msgid)| {
                let title = crate::i18n::t_resolved(msgid, cx);
                let (name, name_locale) = if title.locale == open.locale {
                    (format!("{}, {}", title.text, open.text), open.locale)
                } else {
                    (format!("{msgid}, Open"), crate::i18n::SOURCE_LOCALE)
                };
                container(
                    title,
                    None,
                    Some(
                        crate::i18n::locale_scope(
                            SharedString::from(format!("locale:page-link-{id}")),
                            open.locale,
                            (if repeated {
                                controls::text_button
                            } else {
                                controls::outline_button
                            })(
                                SharedString::from(format!("page-link-{id}")),
                                open.text,
                                true,
                                colors,
                                Some(Box::new(cx.listener(move |this, _, _, cx| {
                                    this.select_page(super::navigation::page(id), cx)
                                }))),
                            )
                            .a11y_button(name)
                            .a11y_language(name_locale)
                            .debug_selector(move || format!("page-link-{id}")),
                        )
                        .into_any_element(),
                    ),
                )
            }))
    }
}
