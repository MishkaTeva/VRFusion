#pragma once
#include "primary_handoff.h"

namespace vrfusion {
// Offline only. One coordinator for the lifetime of the driver's ImuSession.
// Serialize all calls under the same driver mutex. No packet, UI status,
// install identifier or correlated GET response can mint owner evidence.
// A future launcher adapter must pin its authenticated control snapshot for
// each call, keep audio disabled and publish neutral state synchronously.
class PrimaryTransfer {
public:
    using Role = PrimaryHandoff::Role;
    enum class Stage { Idle, Selected, Neutral, Ready, Active, Fault };
    enum class Decision { None, Select, Activate };
    // Opaque local handles. Route and session change on reconnect, including
    // reconnects to the same IP. Never use raw device IDs or log credentials.
    struct Endpoint {
        uint64_t phone, route, session;
        std::string ip;
        bool operator==(const Endpoint& b) const {
            return phone == b.phone && route == b.route && session == b.session && ip == b.ip;
        }
    };
    struct Selection {
        uint64_t request;
        Endpoint oldOwner, target;
        Role role;
        std::string oldEpoch;
        uint64_t oldRevision;
        bool operator==(const Selection& b) const {
            return request == b.request && oldOwner == b.oldOwner && target == b.target &&
                   role == b.role && oldEpoch == b.oldEpoch && oldRevision == b.oldRevision;
        }
    };
    struct Grant {
        Selection selected;
        std::string newNonce, newEpoch;
        uint64_t observed, deadline;
        bool operator==(const Grant& b) const {
            return selected == b.selected && newNonce == b.newNonce && newEpoch == b.newEpoch &&
                   observed == b.observed && deadline == b.deadline;
        }
    };
    struct Ack {
        uint64_t request, generation, decoder;
        Endpoint target;
        std::string epoch;
        uint64_t observed, deadline;
        bool ready;
        bool operator==(const Ack& b) const {
            return request == b.request && generation == b.generation && decoder == b.decoder &&
                   target == b.target && epoch == b.epoch && observed == b.observed &&
                   deadline == b.deadline && ready == b.ready;
        }
    };
    // No production implementation until both authenticated phone ownership
    // and decoder publication are available. Missing/ambiguous = nullptr.
    // Current must independently verify operator intent, exact owned (never
    // manual) phone sessions, a single authorized route and the old owner at
    // selection. After revocation it must require old tracking stopped before
    // returning a decoder receipt. Never infer ownership from a route alone.
    struct Authority {
        virtual const Grant* Current() const noexcept = 0;
        virtual const Ack* Decoder() const noexcept = 0;
        virtual bool AudioOff() const noexcept = 0;
        virtual bool OldStopped(uint64_t request, uint64_t generation) const noexcept = 0;
        virtual ~Authority() = default;
    };

    PrimaryTransfer(ImuSession& session, const Authority& owner)
        : session_(session), policy_(session), owner_(owner) {}
    PrimaryTransfer(const PrimaryTransfer&) = delete;
    PrimaryTransfer& operator=(const PrimaryTransfer&) = delete;
    Stage State() const { return stage_; }

    std::optional<uint64_t> Begin(const Selection& choice, Decision action, uint64_t now) {
        if (busy_ || stage_ != Stage::Idle || !Advance(now) || action != Decision::Select ||
            choice.role != Role::Primary || choice.request <= lastRequest_ ||
            !Valid(choice.oldOwner) || !Valid(choice.target) ||
            choice.oldOwner.phone == choice.target.phone ||
            choice.oldOwner.route == choice.target.route ||
            choice.oldOwner.session == choice.target.session ||
            choice.oldOwner.ip != session_.IpText() || choice.oldEpoch != session_.Epoch() ||
            choice.oldRevision != session_.AuthorityRevision()) return {};
        const Grant* current = owner_.Current();
        if (!current || !(current->selected == choice) || !owner_.AudioOff() ||
            !session_.CanUseNewNonce(current->newNonce) ||
            !session_.CanUseNewEpoch(current->newEpoch)) return {};
        // Prepare reserves both identities on the shared session, so ordinary
        // Bind and future coordinators also see abandoned proposals.
        lastRequest_ = choice.request;
        Grant snapshot = *current;
        auto id = policy_.Prepare({choice.role, choice.target.ip, snapshot.newNonce,
                                   snapshot.newEpoch, snapshot.observed, snapshot.deadline}, now, true);
        if (!id) { Forget(); return {}; }
        static_assert(std::is_nothrow_move_constructible_v<Grant>);
        grant_.emplace(std::move(snapshot));
        generation_ = *id;
        stage_ = Stage::Selected;
        return id;
    }

    template<class Reset>
    bool Revoke(uint64_t id, const std::string& oldNonce, uint64_t now, Reset&& reset) {
        if (!Check(id, Stage::Selected, now)) return false;
        busy_ = true;
        const bool ok = policy_.RevokeOld(id, oldNonce, now, reset);
        busy_ = false;
        if (!ok) return Abort(now);
        stage_ = Stage::Neutral;
        return true;
    }

    bool Accept(uint64_t id, const Ack& ack, uint64_t now) {
        if (!Check(id, Stage::Neutral, now)) return false;
        const auto& choice = grant_->selected;
        if (ack.generation != id || ack.request != choice.request) return false;
        if (!ack.decoder || !(ack.target == choice.target) || ack.epoch != grant_->newEpoch ||
            !Confirmed(ack)) return Abort(now);
        ack_ = ack;
        if (!policy_.DecoderReady({id, ack.target.ip, ack.epoch, ack.observed,
                                   ack.deadline, ack.ready}, now)) return Abort(now);
        stage_ = Stage::Ready;
        return true;
    }

    template<class Reset>
    bool Activate(uint64_t id, const Selection& choice, Decision action, uint64_t now, Reset&& reset) {
        static_assert(std::is_nothrow_invocable_v<Reset&, uint64_t> &&
                      std::is_same_v<std::invoke_result_t<Reset&, uint64_t>, bool>);
        if (!Check(id, Stage::Ready, now)) return false;
        if (action != Decision::Activate || !(choice == grant_->selected) || !Confirmed(*ack_))
            return Abort(now);
        busy_ = true;
        // Recheck the same grant, audio gate, decoder receipt and old-stop
        // confirmation before the policy releases its exact-owner rollback.
        const bool ok = policy_.Activate(id, now, true, [&](uint64_t at) noexcept {
            return reset(at) && Live(at) && Confirmed(*ack_);
        });
        busy_ = false;
        if (!ok) return Abort(now);
        activeRevision_ = session_.AuthorityRevision();
        stage_ = Stage::Active;
        return true;
    }

    // Poll on every owner change and timeout. Active tracking is bounded
    // by the original grant and driver TTL; no implicit renewal or mic grant.
    template<class Reset>
    void Poll(uint64_t now, Reset&& reset) {
        if (busy_ || !grant_) return;
        if (stage_ == Stage::Active) {
            if (!Advance(now) || !Live(now) || !Owns() || !session_.LeftMs(now) ||
                !DecoderLive(now) || !owner_.OldStopped(grant_->selected.request, generation_))
                Stop(generation_, now, reset);
        } else {
            (void)Check(generation_, stage_, now);
        }
    }

    // Before revoke, Stop cancels the transfer only. After activation it
    // retires only this exact lease, never an intervening external owner.
    template<class Reset>
    bool Stop(uint64_t id, uint64_t now, Reset&& reset) {
        static_assert(std::is_nothrow_invocable_v<Reset&, uint64_t> &&
                      std::is_same_v<std::invoke_result_t<Reset&, uint64_t>, bool>);
        if (busy_ || !grant_ || id != generation_) return false;
        if (now < lastNow_) now = lastNow_;
        lastNow_ = now;
        if (stage_ != Stage::Active) {
            Abort(now);
            return stage_ == Stage::Idle;
        }
        if (!Owns()) { Forget(); return false; }
        if (!session_.Expire(now) && !session_.Unbind(grant_->newNonce, now)) {
            Forget();
            stage_ = Stage::Fault;
            return false;
        }
        const auto revision = session_.AuthorityRevision();
        busy_ = true;
        const bool ok = reset(now);
        busy_ = false;
        Forget();
        if (!ok || session_.Bound() || session_.AuthorityRevision() != revision)
            stage_ = Stage::Fault;
        return stage_ == Stage::Idle;
    }

private:
    static bool Valid(const Endpoint& endpoint) {
        uint32_t ip = 0;
        return endpoint.phone && endpoint.route && endpoint.session &&
               ParseImuSessionIp(endpoint.ip, ip);
    }
    bool Owns() const {
        return session_.AuthorityRevision() == activeRevision_ &&
               session_.IpText() == grant_->selected.target.ip && session_.Epoch() == grant_->newEpoch;
    }
    bool Advance(uint64_t now) {
        if (now < lastNow_) return false;
        lastNow_ = now;
        return true;
    }
    bool Live(uint64_t now) const {
        const auto* current = owner_.Current();
        return current && *current == *grant_ && owner_.AudioOff() && now < grant_->deadline;
    }
    // After activation only a newer receipt for the same decoder can extend
    // its readiness. Never extend the operator grant. Reject rollback/ABA.
    bool DecoderLive(uint64_t now) {
        const auto* next = owner_.Decoder();
        if (!next || !next->ready || next->request != ack_->request ||
            next->generation != generation_ || next->decoder != ack_->decoder ||
            !(next->target == ack_->target) || next->epoch != ack_->epoch ||
            now >= ack_->deadline || next->observed < ack_->observed ||
            next->observed > now || now >= next->deadline ||
            next->deadline - next->observed > PrimaryHandoff::kMaxEvidenceMs ||
            (next->observed == ack_->observed && next->deadline != ack_->deadline)) return false;
        ack_->observed = next->observed;
        ack_->deadline = next->deadline;
        return true;
    }
    bool Confirmed(const Ack& ack) const {
        const auto* current = owner_.Decoder();
        return current && *current == ack && owner_.OldStopped(ack.request, generation_);
    }
    bool Check(uint64_t id, Stage expected, uint64_t now) {
        if (busy_ || stage_ != expected || id != generation_ || !grant_) return false;
        if (!Advance(now) || !Live(now)) return Abort(lastNow_);
        policy_.Poll(now);
        if (policy_.State() == PrimaryHandoff::Phase::Idle ||
            (expected == Stage::Ready && !Confirmed(*ack_))) return Abort(now);
        return true;
    }
    bool Abort(uint64_t now) {
        policy_.Cancel(generation_, now);
        Forget();
        return false;
    }
    void Forget() {
        grant_.reset();
        ack_.reset();
        stage_ = policy_.State() == PrimaryHandoff::Phase::Idle ? Stage::Idle : Stage::Fault;
    }

    ImuSession& session_;
    PrimaryHandoff policy_;
    const Authority& owner_;
    std::optional<Grant> grant_;
    std::optional<Ack> ack_;
    Stage stage_ = Stage::Idle;
    uint64_t lastRequest_ = 0, generation_ = 0, lastNow_ = 0, activeRevision_ = 0;
    bool busy_ = false;
};
}
