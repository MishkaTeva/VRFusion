#pragma once
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace vrfusion {

// J7/M2 bounded SDK-session selection. A tracking ID is not a biometric or
// a persistent person identity. No wire fields, saved IDs or profile writes.
struct KinectBodyCandidate {
    bool tracked=false;
    std::uint32_t id=0;
};
struct KinectBodyDecision {
    std::optional<std::size_t> index;
    bool invalidate=false; // neutral/lost now, rather than take another body
};

enum class KinectSelectionState { Waiting, Selected, ReselectRequired };
enum class KinectSelectionOutcome { None, Selected, Empty, Ambiguous, InvalidId, Foreign, Duplicate, InvalidClock, Terminal };
enum class KinectSelectionTerminal { None, Gap, InvalidClock, Disconnect };

class KinectBodySelection {
    using State=KinectSelectionState;
    State state_=State::Waiting;
    KinectSelectionOutcome outcome_=KinectSelectionOutcome::None;
    KinectSelectionTerminal terminal_=KinectSelectionTerminal::None;
    int lastMatchCount_=-1; // no pre-existing identity to compare
    std::uint32_t selected_=0;
    std::uint64_t lastAccepted_=0;
    std::uint64_t lastChecked_=0; // includes rejected frames and no-frame polls
    void RequireReselect(KinectSelectionTerminal reason) {
        state_=State::ReselectRequired;selected_=0;lastAccepted_=lastChecked_=0;terminal_=reason;
    }
public:
    // Same strict elapsed boundary as the existing driver body freshness.
    static constexpr std::uint64_t kMaxGapMs=1150;

    KinectSelectionState SelectionState() const {return state_;}
    KinectSelectionOutcome Outcome() const {return outcome_;}
    KinectSelectionTerminal Terminal() const {return terminal_;}
    int LastMatchCount() const {return lastMatchCount_;}

    bool Expire(std::uint64_t now) {
        if(state_==State::Selected) {
            // Equal ticks are possible. Only accepted frames renew the grace period.
            if(now<lastChecked_)RequireReselect(KinectSelectionTerminal::InvalidClock);
            else if(now-lastAccepted_>=kMaxGapMs)RequireReselect(KinectSelectionTerminal::Gap);
            else lastChecked_=now;
        }
        return state_==State::ReselectRequired;
    }
    bool Disconnect() {
        if(state_==State::Selected)RequireReselect(KinectSelectionTerminal::Disconnect);
        return state_==State::ReselectRequired;
    }

    template<std::size_t N> KinectBodyDecision Observe(
            const std::array<KinectBodyCandidate,N>& candidates,std::uint64_t now) {
        lastMatchCount_=-1;
        if(Expire(now)){outcome_=KinectSelectionOutcome::Terminal;return {std::nullopt,true};}
        if(now==0){outcome_=KinectSelectionOutcome::InvalidClock;return {};}
        std::size_t tracked=0, matches=0, candidateIndex=0, matchIndex=0;
        for(std::size_t i=0;i<N;++i) {
            if(!candidates[i].tracked)continue;
            ++tracked;candidateIndex=i;
            if(state_==State::Selected&&candidates[i].id==selected_) {++matches;matchIndex=i;}
        }
        if(state_==State::Waiting) {
            // No arbitrary first-slot or nearest-person selection in an ambiguous frame.
            if(tracked!=1||candidates[candidateIndex].id==0) {
                outcome_=tracked==0?KinectSelectionOutcome::Empty:
                    (tracked>1?KinectSelectionOutcome::Ambiguous:KinectSelectionOutcome::InvalidId);
                return {};
            }
            state_=State::Selected;selected_=candidates[candidateIndex].id;lastAccepted_=lastChecked_=now;
            outcome_=KinectSelectionOutcome::Selected;
            return {candidateIndex,false};
        }
        lastMatchCount_=static_cast<int>(matches);
        if(matches==1) {
            lastAccepted_=now;outcome_=KinectSelectionOutcome::Selected;return {matchIndex,false};
        }
        // Missing original with a different/invalid/duplicate tracked body is
        // immediately neutral, but never changes the selected ID. An empty
        // frame retains only the original bounded legacy lost-pose grace.
        outcome_=tracked==0?KinectSelectionOutcome::Empty:
            (matches>1?KinectSelectionOutcome::Duplicate:KinectSelectionOutcome::Foreign);
        return {std::nullopt,tracked!=0};
    }
};

} // namespace vrfusion
