//! Browsing a provider must never change the renderer's selected runtime.
use super::{EffectChoice, EffectRequest, Panel, VideoEffect};
use openplayer_plugin_sdk::FrameGenerationFactor;
use std::collections::BTreeMap;

#[derive(Default)]
pub(in crate::player::player_view::plugins) struct Providers {
    // The render path only reads this slot. Forms and verification tasks stay
    // keyed by provider, even while a different provider is on screen.
    pub(super) active: Option<Panel>,
    others: BTreeMap<String, Panel>,
    pub(in crate::player::player_view::plugins) viewed: String,
    // Keep the last working request, not a second GPU session, until first output.
    pub(super) rollback: Option<EffectRequest>,
    previous: String,
}

impl EffectChoice {
    pub(in crate::player::player_view::plugins) fn factor(self) -> Option<FrameGenerationFactor> {
        match self {
            Self::FrameGeneration(factor) => Some(factor),
            Self::NeuralRendering => None,
        }
    }
}

pub(super) fn preference_key(effect: VideoEffect) -> &'static str {
    match effect {
        VideoEffect::FrameGeneration => "host:last-interpolator",
        VideoEffect::NeuralRendering => "host:last-filter",
    }
}

impl Providers {
    pub(in crate::player::player_view::plugins) fn checking(&self) -> Option<&Panel> {
        self.active
            .iter()
            .chain(self.others.values())
            .find(|p| p.checking.is_some())
    }

    pub(super) fn all_mut(&mut self) -> impl Iterator<Item = &mut Panel> {
        self.active.iter_mut().chain(self.others.values_mut())
    }

    pub(in crate::player::player_view::plugins) fn retain(
        &mut self,
        keep: impl Fn(&Panel) -> bool,
    ) {
        self.others.retain(|_, panel| keep(panel));
        if self.active.as_ref().is_some_and(|p| !keep(p)) {
            self.active = None;
            self.restore();
        }
        if !self.others.contains_key(&self.previous) {
            self.rollback = None;
        }
    }

    pub(super) fn insert(&mut self, panel: Panel) {
        if self
            .active
            .as_ref()
            .is_some_and(|p| p.plugin == panel.plugin)
        {
            self.active = Some(panel);
            self.rollback = None;
        } else {
            if panel.plugin == self.previous {
                self.rollback = None;
            }
            self.others.insert(panel.plugin.clone(), panel);
        }
    }

    pub(in crate::player::player_view::plugins) fn get(&self, id: &str) -> Option<&Panel> {
        self.active
            .as_ref()
            .filter(|p| p.plugin == id)
            .or_else(|| self.others.get(id))
    }

    pub(super) fn get_mut(&mut self, id: &str) -> Option<&mut Panel> {
        self.active
            .as_mut()
            .filter(|p| p.plugin == id)
            .or_else(|| self.others.get_mut(id))
    }

    pub(in crate::player::player_view::plugins) fn viewed(&self) -> Option<&Panel> {
        self.get(&self.viewed)
    }

    pub(in crate::player::player_view::plugins) fn viewed_mut(&mut self) -> Option<&mut Panel> {
        let id = &self.viewed;
        self.active
            .as_mut()
            .filter(|p| &p.plugin == id)
            .or_else(|| self.others.get_mut(id))
    }

    pub(super) fn stop_viewed(&mut self) {
        if self
            .active
            .as_ref()
            .is_some_and(|p| p.plugin == self.viewed)
        {
            self.rollback = None;
        }
        if let Some(p) = self.viewed_mut() {
            p.stop();
            p.error = None;
        }
    }

    pub(super) fn cancel_other_checks(&mut self) {
        for p in self.active.iter_mut().chain(self.others.values_mut()) {
            if p.plugin != self.viewed {
                p.checking = None;
            }
        }
    }

    fn promote(&mut self, id: &str) {
        if let Some(next) = self.others.remove(id)
            && let Some(mut old) = self.active.replace(next)
        {
            old.stop();
            self.others.insert(old.plugin.clone(), old);
        }
    }

    pub(super) fn activate(&mut self, id: &str, request: EffectRequest) {
        if let Some(p) = &mut self.active
            && p.plugin != id
            && p.frame.is_some()
        {
            self.previous.clone_from(&p.plugin);
            self.rollback = p.requested.take();
        }
        self.promote(id);
        if let Some(p) = &mut self.active {
            p.requested = Some(request);
            p.error = None;
            p.frame = None;
        }
    }

    pub(super) fn restore(&mut self) {
        if let Some(request) = self.rollback.take() {
            let id = std::mem::take(&mut self.previous);
            if self.get(&id).is_some() {
                self.activate(&id, request);
            }
        }
    }
}
