#pragma once
#include "imu_session.h"
#include <limits>
#include <optional>
#include <type_traits>
#include <utility>

namespace vrfusion {
// Staged policy for a future explicitly approved primary handoff. No transport
// or remote command is exposed here. Every call, including ordinary ImuSession
// accesses, must be serialized by the existing driver's g_imuSessionMutex.
// Evidence is supplied by the owning, trusted coordinator, never by a phone
// claiming its own role. A companion is never a primary or microphone grant.
class PrimaryHandoff {
public:
    enum class Role { Primary, Companion };
    enum class Phase { Idle, Prepared, Neutral, DecoderReady, ResetFailed, Exhausted };
    struct Candidate {
        Role role;
        std::string ip, nonce, epoch;
        uint64_t observed, deadline;
    };
    struct DecoderProof {
        uint64_t generation;
        std::string ip, epoch;
        uint64_t observed, deadline;
        bool ready;
    };
    static constexpr uint64_t kMaxEvidenceMs=5000;
    explicit PrimaryHandoff(ImuSession& session):session_(session) {}
    PrimaryHandoff(const PrimaryHandoff&)=delete;
    PrimaryHandoff& operator=(const PrimaryHandoff&)=delete;
    Phase State() const { return phase_; }

    // Only an explicit, fresh candidate precheck can start a transaction.
    // Preparation leaves the currently live primary untouched.
    std::optional<uint64_t> Prepare(Candidate candidate,uint64_t now,bool explicitSelection) {
        if(!Tick(now)||phase_!=Phase::Idle||!explicitSelection||candidate.role!=Role::Primary)
            return {};
        uint32_t ip=0;
        if(session_.AuthorityRevision()>=(std::numeric_limits<uint64_t>::max)()-2||!session_.Allows(session_.Ip(),now)||!ValidImuProofHex(session_.Epoch(),32)||
           !ParseImuSessionIp(candidate.ip,ip)||ip==session_.Ip()||
           !ValidImuProofHex(candidate.nonce,32)||!session_.CanUseNewNonce(candidate.nonce)||
           !session_.CanUseNewEpoch(candidate.epoch)||candidate.epoch==candidate.nonce||
           !Fresh(candidate.observed,candidate.deadline,now))
            return {};
        if(generation_==(std::numeric_limits<uint64_t>::max)()) {
            phase_=Phase::Exhausted;
            return {};
        }
        std::string oldEpoch(session_.Epoch());
        candidate_=std::move(candidate);
        oldIp_=session_.Ip();
        oldEpoch_=std::move(oldEpoch);
        authorityRevision_=session_.AuthorityRevision();
        ++generation_;
        phase_=Phase::Prepared;
        return generation_;
    }

    // The existing reset action must synchronously clear old pose, liveness
    // and source-dependent settings before releasing the driver mutex.
    // True means reset was actually completed, including required publication.
    // A false reset leaves no primary authorization but physical/display state
    // is unverified. Retire this coordinator object rather than claim neutral.
    // Reset must not mutate lease authority or reenter the coordinator.
    // The existing void/possibly throwing driver reset is not wired here.
    template<class Reset>
    bool RevokeOld(uint64_t generation,const std::string& exactOldNonce,uint64_t now,Reset&& reset) {
        static_assert(std::is_nothrow_invocable_v<Reset&,uint64_t> &&
                      std::is_same_v<std::invoke_result_t<Reset&,uint64_t>,bool>,
                      "reset must be nonthrowing and return actual bool success");
        if(!Tick(now)||generation!=generation_||phase_!=Phase::Prepared) return false;
        if(!LiveCandidate(now)||!session_.CanUseNewNonce(candidate_->nonce)||
           !session_.CanUseNewEpoch(candidate_->epoch)||!session_.Allows(session_.Ip(),now)||
           session_.Ip()!=oldIp_||session_.Epoch()!=oldEpoch_||!session_.Unbind(exactOldNonce,now)) {
            Clear();
            return false;
        }
        const auto revokedRevision=session_.AuthorityRevision();
        if(!RunReset(reset,now)||session_.AuthorityRevision()!=revokedRevision||session_.Bound()) {
            Clear();
            phase_=Phase::ResetFailed;
            return false;
        }
        authorityRevision_=revokedRevision;
        revokedAt_=now;
        phase_=Phase::Neutral;
        return true;
    }

    // A staged decoder proof is tied to this transaction AND the proposed
    // new epoch. It must come after revocation and cannot renew precheck TTL.
    bool DecoderReady(const DecoderProof& proof,uint64_t now) {
        if(!Tick(now)||proof.generation!=generation_||phase_!=Phase::Neutral) return false;
        if(!LiveCandidate(now)||session_.Bound()||!proof.ready||proof.ip!=candidate_->ip||
           proof.epoch!=candidate_->epoch||proof.observed<=revokedAt_||
           !Fresh(proof.observed,proof.deadline,now)) {
            Clear();
            return false;
        }
        decoderDeadline_=proof.deadline;
        phase_=Phase::DecoderReady;
        return true;
    }

    // No implicit activation on decoder-ready; the coordinator must present
    // an explicit approval for THIS generation. There is deliberately no mic
    // grant. On failed bind/epoch verification never restore the old nonce.
    template<class Reset>
    bool Activate(uint64_t generation,uint64_t now,bool explicitActivation,Reset&& reset) {
        static_assert(std::is_nothrow_invocable_v<Reset&,uint64_t> &&
                      std::is_same_v<std::invoke_result_t<Reset&,uint64_t>,bool>,
                      "reset must be nonthrowing and return actual bool success");
        if(!Tick(now)||generation!=generation_||phase_!=Phase::DecoderReady||
           !explicitActivation) return false;
        if(!LiveCandidate(now)||now>=decoderDeadline_||session_.Bound()||
           now>(std::numeric_limits<uint64_t>::max)()-ImuSession::kTtlMs) {
            Clear();
            return false;
        }
        bool changed=false;
        bool bound=false;
        try {
            bound=session_.Bind(candidate_->ip,candidate_->nonce,now,changed,candidate_->epoch);
        } catch (...) {
            // ImuSession stages its potentially throwing copies before
            // publishing a lease. Its optional epoch allocation fails empty.
            Clear();
            return false;
        }
        const bool valid=bound&&changed&&session_.Epoch()==candidate_->epoch;
        if(bound&&!valid) session_.Unbind(candidate_->nonce,now);
        const auto boundRevision=session_.AuthorityRevision();
        const bool resetOk=!bound||RunReset(reset,now);
        const bool unchanged=session_.AuthorityRevision()==boundRevision;
        const bool exact=valid&&unchanged&&session_.Allows(session_.Ip(),now)&&
            session_.IpText()==candidate_->ip&&session_.Epoch()==candidate_->epoch;
        if(bound&&(!resetOk||!unchanged||(valid&&!exact))) {
            // Still under the same driver mutex; retire only this exact new
            // nonce, if it is still our unchanged live owner. Never overwrite
            // a competing lease created by an erroneous reset implementation.
            if(exact) session_.Unbind(candidate_->nonce,now);
            Clear();
            phase_=Phase::ResetFailed;
            return false;
        }
        Clear();
        return exact;
    }

    // Cancel/timeout only abandons the current staged generation. Before
    // revocation old ownership survives; afterward it remains unbound. Never
    // undo a newer external owner and never resurrect a retired nonce.
    bool Cancel(uint64_t generation,uint64_t now) {
        if(!Tick(now)||generation!=generation_||phase_==Phase::Idle||
           phase_==Phase::Exhausted||phase_==Phase::ResetFailed) return false;
        Clear();
        return true;
    }
    void Poll(uint64_t now) { (void)Tick(now); }

private:
    static bool Fresh(uint64_t observed,uint64_t deadline,uint64_t now) {
        return observed<=now&&now<deadline&&deadline-observed<=kMaxEvidenceMs;
    }
    bool LiveCandidate(uint64_t now) const {
        return candidate_&&Fresh(candidate_->observed,candidate_->deadline,now);
    }
    template<class Reset>
    bool RunReset(Reset& reset,uint64_t now) noexcept {
        callbackActive_=true;
        const bool ok=reset(now);
        callbackActive_=false;
        return ok;
    }
    bool Tick(uint64_t now) {
        if(callbackActive_) return false;
        if(now<lastNow_) {
            Clear();
            return false;
        }
        lastNow_=now;
        if(candidate_&&(session_.AuthorityRevision()!=authorityRevision_||!LiveCandidate(now)||(phase_==Phase::DecoderReady&&now>=decoderDeadline_))) {
            Clear();
            return false;
        }
        return phase_!=Phase::Exhausted&&phase_!=Phase::ResetFailed;
    }
    void Clear() {
        candidate_.reset();
        oldIp_=0;
        oldEpoch_.clear();
        revokedAt_=decoderDeadline_=authorityRevision_=0;
        if(phase_!=Phase::Exhausted&&phase_!=Phase::ResetFailed) phase_=Phase::Idle;
    }

    ImuSession& session_;
    std::optional<Candidate> candidate_;
    Phase phase_=Phase::Idle;
    uint64_t generation_=0,lastNow_=0,revokedAt_=0,decoderDeadline_=0,authorityRevision_=0;
    bool callbackActive_=false;
    uint32_t oldIp_=0;
    std::string oldEpoch_;
};
}
