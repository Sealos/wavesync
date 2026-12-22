use std::sync::Arc;

use gpui::{Context, Entity, EventEmitter, Render, Window, div, prelude::*};

use crate::contracts::ProductEvent;

use super::{
    local::{developers_view::DevelopersView, view::LocalSettingsView},
    services::{ProductServices, Scope, Surface},
};

enum Mounted {
    Local(Entity<LocalSettingsView>),
    Developers(Entity<DevelopersView>),
}

pub struct SurfaceView {
    pub surface: Surface,
    mounted: Mounted,
}

impl EventEmitter<ProductEvent> for SurfaceView {}

impl SurfaceView {
    pub fn new(
        services: Arc<dyn ProductServices>,
        surface: Surface,
        scope: Scope,
        cx: &mut Context<Self>,
    ) -> Self {
        let mounted = if surface == Surface::Developers {
            Mounted::Developers(cx.new(DevelopersView::new))
        } else {
            let view = cx.new(|cx| LocalSettingsView::new(services, surface, scope, cx));
            cx.subscribe(&view, |_, _, event: &ProductEvent, cx| {
                cx.emit(event.clone())
            })
            .detach();
            Mounted::Local(view)
        };
        Self { surface, mounted }
    }

    pub fn has_unsaved(&self, cx: &gpui::App) -> bool {
        match &self.mounted {
            Mounted::Local(view) => view.read(cx).has_unsaved(),
            Mounted::Developers(_) => false,
        }
    }

    pub fn open_advanced(&mut self, cx: &mut Context<Self>) {
        if let Mounted::Developers(view) = &self.mounted {
            view.update(cx, |view, cx| view.open_advanced(cx));
        }
    }

    pub fn suspend(&mut self, cx: &mut Context<Self>) {
        if let Mounted::Local(view) = &self.mounted {
            view.update(cx, |view, _| view.suspend());
        }
    }
}

impl Render for SurfaceView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.mounted {
            Mounted::Local(view) => div().child(view.clone()),
            Mounted::Developers(view) => div().child(view.clone()),
        }
    }
}
