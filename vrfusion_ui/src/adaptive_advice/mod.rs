//! J6. An explicit, local dashboard subscription. No transport, persistence,
//! settings or driver commands. Only VRAM V2 currently carries a verified
//! native producer generation, epoch, sequence and monotonic sample time.
//! Stage duration is not encoder failure, driver publication rate is not
//! network health, and Kinect presence is not a skeleton freshness receipt.
use crate::stage_telemetry::{self, AdviceGap, AdviceReceipt, Session, VramPressure};
use crate::text::Text;
use eframe::egui;
use std::sync::Arc;
mod policy;
use policy::{Advice, Arbiter, Evidence};

#[derive(Default)]
pub(super) struct Card {
    active: bool,
    scope: Option<Arc<()>>,
    route: Option<u64>,
    route_observed: bool,
    route_floor: Option<u64>,
    policy: Arbiter,
    last: Option<(u64, u64)>,
    notice: Option<Text>,
}

impl Card {
    pub(super) fn enabled(&self) -> bool {
        self.active
    }

    pub(super) fn hide(&mut self) {
        self.active = false;
        self.notice = None;
        // A toggle is not a session boundary. Keep cooldown and high-water marks.
    }

    // Sample the host clock after observing the route. An in-flight report
    // from before the change can arrive with a higher sequence number. Both
    // its producer time and sequence must cross the fence before re-enabling.
    fn observe_route(&mut self, route: Option<u64>, now: u64) {
        // Establish a baseline on the very first observation, then fence
        // every transition (including unknown and ABA) even before opt-in.
        // A scope only identifies an accepted producer, not route history.
        if self.route_observed && self.route != route {
            self.route_floor = Some(self.route_floor.unwrap_or(0).max(now));
        }
        self.route = route;
        self.route_observed = true;
    }

    fn update(
        &mut self,
        start: bool,
        route: Option<u64>,
        native: bool,
        now: u64,
        read: impl FnOnce() -> Result<AdviceReceipt, AdviceGap>,
    ) -> Text {
        self.observe_route(route, now);
        if route.is_none() {
            self.hide();
            return Text::AdviceOwner;
        }
        if !native {
            self.hide();
            return Text::AdvicePath;
        }
        let receipt = match read() {
            Ok(receipt) => receipt,
            Err(reason) => {
                self.hide();
                return match reason {
                    AdviceGap::Owner => Text::AdviceOwner,
                    AdviceGap::Stale => Text::AdviceStale,
                    AdviceGap::Ambiguous => Text::AdviceConflict,
                    AdviceGap::Missing => Text::AdviceMissing,
                };
            }
        };
        let matches = self
            .scope
            .as_ref()
            .is_some_and(|scope| Arc::ptr_eq(scope, &receipt.scope));
        if let Some(floor) = self.route_floor {
            if !start
                || receipt.emitted <= floor
                || (matches
                    && self.last.is_some_and(|(seq, emitted)| {
                        receipt.sequence <= seq || receipt.emitted <= emitted
                    }))
            {
                self.hide();
                return Text::AdviceRoute;
            }
            self.route_floor = None;
        }
        if !matches {
            if !start {
                self.hide();
                return Text::AdviceChanged;
            }
            self.scope = Some(receipt.scope);
            self.policy = Arbiter::default();
            self.last = None;
        }
        self.active = true;
        let stamp = (receipt.sequence, receipt.emitted);
        if self
            .last
            .is_some_and(|prev| prev != stamp && (stamp.0 <= prev.0 || stamp.1 <= prev.1))
        {
            self.hide();
            return Text::AdviceConflict;
        }
        self.last = Some(stamp);
        let evidence = Evidence {
            vram: Some(receipt.pressure),
            ..Default::default()
        };
        match self.policy.observe(receipt.emitted, evidence) {
            Some(Advice::Cool) => Text::AdviceCool,
            Some(Advice::LowerFps) => Text::AdviceFps,
            Some(Advice::PausePip) => Text::AdvicePip,
            Some(Advice::LowerScale) => Text::AdviceScale,
            Some(Advice::CheckCodec) => Text::AdviceCodec,
            Some(Advice::LowerBitrate) => Text::AdviceBitrate,
            Some(Advice::UserDefaults) => Text::AdviceDefaults,
            None if receipt.pressure == VramPressure::Unknown => Text::AdviceMissing,
            None => Text::AdvicePartial,
        }
    }

    pub(super) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        en: bool,
        available: bool,
        owner: Option<&Session>,
        route: Option<u64>,
        native: bool,
    ) -> egui::Response {
        if !available {
            self.hide();
        }
        let label = if self.active {
            Text::AdviceOff
        } else {
            Text::AdviceRead
        };
        let response = ui.add_enabled(available, egui::Button::new(label.get(en)));
        let clicked = response.clicked();
        let now = stage_telemetry::ticks();
        self.observe_route(route, now);
        if clicked && self.active {
            self.hide();
        } else if clicked || self.active {
            self.notice = Some(self.update(clicked, route, native, now, || {
                owner
                    .ok_or(AdviceGap::Owner)?
                    .advice_receipt(stage_telemetry::ticks)
            }));
        }
        if let Some(message) = self.notice {
            ui.label(message.get(en));
        }
        ui.small(Text::AdviceLimits.get(en));
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage_telemetry::OwnedExit;
    #[test]
    fn bilingual_card_requires_an_explicit_click_and_retires_on_stdout_loss() {
        for en in [false, true] {
            let ctx = egui::Context::default();
            let mut card = Card::default();
            let owner = Session::default();
            let now = stage_telemetry::ticks();
            owner.record("VRFUSION_STAGE_OWNER_V1 ff 2", now);
            owner.record(
                &format!("VRFUSION_VRAM_V2 ff 2 1 {now} high 920 0 1 1 END_VRAM"),
                now,
            );
            let mut draw = |events| {
                let mut center = egui::Pos2::ZERO;
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(740., 250.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            center = card
                                .ui(ui, en, true, Some(&owner), Some(7), true)
                                .rect
                                .center();
                        });
                    },
                );
                assert!(out.platform_output.copied_text.is_empty());
                let shown = |key: Text| {
                    out.shapes.iter().any(|s| {
                        matches!(&s.shape,
                    egui::Shape::Text(t) if t.galley.text()==key.get(en))
                    })
                };
                (
                    center,
                    shown(Text::AdviceRead),
                    shown(Text::AdviceScale),
                    shown(Text::AdviceOwner),
                )
            };
            let (pos, read, advice, _) = draw(vec![]);
            assert!(read && !advice);
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            assert!(!draw(vec![egui::Event::PointerMoved(pos), click(true)]).2);
            assert!(draw(vec![click(false)]).2);
            owner.retire_stdout();
            let (_, _, advice, unknown) = draw(vec![]);
            assert!(!advice && unknown);
        }
    }
    fn owner() -> Session {
        let session = Session::default();
        session.record("VRFUSION_STAGE_OWNER_V1 ff 2", 100);
        session.record("VRFUSION_VRAM_V2 ff 2 1 100 high 950 120 1 1 END_VRAM", 150);
        session
    }
    fn view(card: &mut Card, session: &Session, start: bool, now: u64) -> Text {
        card.update(start, Some(7), true, now, || session.advice_receipt(|| now))
    }
    #[test]
    fn exact_owner_aba_epoch_route_and_stop() {
        let mut card = Card::default();
        let s = owner();
        assert!(matches!(view(&mut card, &s, true, 200), Text::AdviceScale));
        assert!(matches!(
            view(&mut card, &owner(), false, 201),
            Text::AdviceChanged
        ));
        assert!(!card.enabled());
        view(&mut card, &s, true, 202);
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 4", 203);
        s.record("VRFUSION_VRAM_V2 ff 4 2 204 high 950 120 1 1 END_VRAM", 204);
        assert!(matches!(
            view(&mut card, &s, false, 205),
            Text::AdviceChanged
        ));
        view(&mut card, &s, true, 206);
        s.clear();
        s.record("VRFUSION_STAGE_OWNER_V1 ff 4", 207);
        s.record("VRFUSION_VRAM_V2 ff 4 2 204 high 950 120 1 1 END_VRAM", 208);
        assert!(matches!(
            view(&mut card, &s, false, 209),
            Text::AdviceChanged
        ));
        view(&mut card, &s, true, 210);
        assert!(matches!(
            card.update(false, Some(8), true, 211, || s.advice_receipt(|| 211)),
            Text::AdviceRoute
        ));
        view(&mut card, &s, true, 212);
        s.finish(OwnedExit::Clean);
        assert!(matches!(view(&mut card, &s, false, 213), Text::AdviceOwner));
        assert!(!card.enabled());
    }
    #[test]
    fn route_change_needs_a_new_producer_stamp_and_keeps_cooldown() {
        let s = owner();
        let mut card = Card::default();
        assert!(matches!(view(&mut card, &s, true, 200), Text::AdviceScale));
        let route_b = |card: &mut Card, start, now| {
            card.update(start, Some(8), true, now, || s.advice_receipt(|| now))
        };
        assert!(matches!(route_b(&mut card, false, 210), Text::AdviceRoute));
        assert!(matches!(route_b(&mut card, true, 211), Text::AdviceRoute));
        assert!(!card.enabled());
        // Arrives after the switch, but was produced at the boundary.
        s.record("VRFUSION_VRAM_V2 ff 2 2 210 high 950 120 1 1 END_VRAM", 212);
        assert!(matches!(route_b(&mut card, true, 213), Text::AdviceRoute));
        s.record("VRFUSION_VRAM_V2 ff 2 3 214 high 950 120 1 1 END_VRAM", 214);
        assert!(matches!(route_b(&mut card, true, 215), Text::AdviceScale));
        // B -> A cannot reuse B's still fresh report, even across a toggle.
        card.hide();
        assert!(matches!(view(&mut card, &s, true, 216), Text::AdviceRoute));
        assert!(matches!(view(&mut card, &s, true, 217), Text::AdviceRoute));
        s.record("VRFUSION_VRAM_V2 ff 2 4 218 normal 100 0 0 0 END_VRAM", 218);
        assert!(matches!(
            view(&mut card, &s, true, 219),
            Text::AdvicePartial
        ));
        let hot = Evidence {
            thermal: policy::Thermal::Hot,
            ..Default::default()
        };
        assert_eq!(card.policy.observe(3099, hot), None);
        assert_eq!(card.policy.observe(3100, hot), Some(Advice::LowerFps));
    }

    #[test]
    fn first_opt_in_after_route_change_requires_post_transition_receipt() {
        let s = owner();
        let mut card = Card::default();
        card.observe_route(Some(7), 200);
        card.observe_route(Some(8), 210);
        assert!(card.scope.is_none());
        let route_b = |card: &mut Card, now| {
            card.update(true, Some(8), true, now, || s.advice_receipt(|| now))
        };
        assert!(matches!(route_b(&mut card, 211), Text::AdviceRoute));
        assert!(!card.enabled());
        assert!(card.scope.is_none());
        s.record("VRFUSION_VRAM_V2 ff 2 2 210 high 950 120 1 1 END_VRAM", 212);
        assert!(matches!(route_b(&mut card, 213), Text::AdviceRoute));
        s.record("VRFUSION_VRAM_V2 ff 2 3 214 high 950 120 1 1 END_VRAM", 214);
        assert!(matches!(route_b(&mut card, 215), Text::AdviceScale));
        assert!(card.enabled());
    }

    #[test]
    fn pre_opt_in_unknown_and_aba_transitions_keep_the_latest_fence() {
        let s = owner();
        let mut card = Card::default();
        card.observe_route(Some(7), 200);
        card.observe_route(Some(8), 210);
        card.observe_route(None, 220);
        card.observe_route(Some(7), 230);
        assert!(card.scope.is_none());
        assert!(matches!(view(&mut card, &s, true, 231), Text::AdviceRoute));
        s.record("VRFUSION_VRAM_V2 ff 2 2 230 high 950 120 1 1 END_VRAM", 231);
        assert!(matches!(view(&mut card, &s, true, 232), Text::AdviceRoute));
        s.record("VRFUSION_VRAM_V2 ff 2 3 233 high 950 120 1 1 END_VRAM", 233);
        assert!(matches!(view(&mut card, &s, true, 234), Text::AdviceScale));

        let s = owner();
        let mut card = Card::default();
        // An explicitly observed unknown route is not an unobserved route.
        card.observe_route(None, 200);
        card.observe_route(Some(7), 210);
        assert!(matches!(view(&mut card, &s, true, 211), Text::AdviceRoute));
        s.record("VRFUSION_VRAM_V2 ff 2 2 212 high 950 120 1 1 END_VRAM", 212);
        assert!(matches!(view(&mut card, &s, true, 213), Text::AdviceScale));
    }

    #[test]
    fn no_repaint_refresh_no_fallback_to_old_pressure() {
        let s = owner();
        let mut card = Card::default();
        assert!(matches!(view(&mut card, &s, true, 2599), Text::AdviceScale));
        assert!(matches!(
            view(&mut card, &s, false, 2600),
            Text::AdviceStale
        ));
        assert!(!card.enabled());
        assert!(matches!(view(&mut card, &s, true, 2500), Text::AdviceStale));
        let s = owner();
        assert!(matches!(view(&mut card, &s, true, 99), Text::AdviceStale));
        // A genuine host-clock regression retires the whole old launcher's
        // video advice lifetime, including subsequent valid producer data.
        s.record("VRFUSION_VRAM_V2 ff 2 2 201 normal 100 0 0 0 END_VRAM", 201);
        assert!(matches!(view(&mut card, &s, true, 202), Text::AdviceStale));
        // An independently owned launcher can still prove new evidence.
        let s = owner();
        s.record("VRFUSION_VRAM_V2 ff 2 1 110 normal 100 0 0 0 END_VRAM", 200);
        assert!(matches!(
            view(&mut card, &s, true, 200),
            Text::AdviceConflict
        ));
        s.record("VRFUSION_VRAM_V2 ff 2 2 201 normal 100 0 0 0 END_VRAM", 201);
        assert!(matches!(
            view(&mut card, &s, true, 202),
            Text::AdvicePartial
        ));
        s.record("VRFUSION_STAGE_OWNER_V1 ab 2", 203);
        assert!(matches!(
            view(&mut card, &s, false, 203),
            Text::AdviceConflict
        ));
        assert!(matches!(
            card.update(true, None, true, 204, || unreachable!()),
            Text::AdviceOwner
        ));
        assert!(matches!(
            card.update(true, Some(7), false, 205, || unreachable!()),
            Text::AdvicePath
        ));
    }
}
