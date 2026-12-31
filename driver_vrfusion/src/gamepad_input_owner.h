#pragma once
#include "pad_route.h"
#include "system_menu_chord.h"

namespace vrfusion {
// One GamepadThread owns this adapter. No remote command, settings, menu
// renderer, or input acquisition. The driver supplies a verified local lease.
// The local owner must explicitly validate a keymap with Back/Start
// reserved (unmapped), and tie opt-in to a verified current local scope.
class GamepadInputOwner {
public:
    struct Decision {
        bool publishGame=false;
        bool mappedNeutral=false; // effective release proof for CompleteNeutral
        bool menuRequested=false; // candidate only; CompleteNeutral returns confirmed visibility
        bool optInAccepted=false;
    };
    template<class Mapping>
    Decision Begin(bool connected,bool observedTransition,bool newEpoch,
                   bool explicitLocalOptIn,uint64_t now,
                   const PhysicalPadInput& physical,const Mapping& mapping) noexcept {
        pendingMenu_=false; // an older frame may never authorize a later publication
        // These are the exact physical indexes from ReadPhysicalPadInput.
        const bool active=explicitLocalOptIn&&mapping.buttons[6]==0&&mapping.buttons[7]==0;
        const auto neutral=[&] {
            return MapPadInput(physical,mapping,true).Neutral()&&
                   MapPadInput(physical,mapping,false).Neutral();
        };
        // Keep the legacy fast path: no mapping for the release proof when
        // game publication is allowed. Existing publication performs mapping.
        if(!active&&!active_&&!releaseChord_) {
            const bool game=gate_.Begin(connected,observedTransition,newEpoch);
            return {game,!game&&neutral(),false,false};
        }
        const bool mappedNeutral=neutral();
        const bool back=physical.buttons[6]>0.5f;
        const bool start=physical.buttons[7]>0.5f;
        const bool ownershipChanged=active!=active_;
        // Reserved physical chord buttons can be unmapped now, but become
        // mapped again after disabling. Do not let a still-held chord count
        // as a neutral release even on the now-disabled path.
        if(active_&&!active) releaseChord_=true;
        const bool mapChanged=active&&active_&&mapping.version!=version_;
        // The chord itself checks clock validity once armed. Also fence
        // samples *before* arming; a stale timestamp cannot prove release.
        const bool clockBoundary=hasOptInStamp_&&
            (now<lastOptInStamp_||now-lastOptInStamp_>SystemMenuChord::kMaxGapMs);
        const bool menuBoundary=ownershipChanged||mapChanged||clockBoundary||
            ((active||releaseChord_)&&(observedTransition||newEpoch||!connected));
        if(menuBoundary) {
            menu_.Reset();
            armed_=false;
        }
        active_=active;
        version_=mapping.version;
        hasOptInStamp_=active||releaseChord_;
        lastOptInStamp_=now;
        bool suppressed=false;
        bool menuRequested=false;
        // Never start a chord from a held frame on a newly selected route.
        // Initial arming uses the very same G2 release acknowledgment.
        if(active_&&armed_&&!menuBoundary) {
            const auto menu=menu_.Evaluate({true,connected,false,now,back,start,!mappedNeutral});
            suppressed=menu.suppressGameInput;
            menuRequested=menu.menuOpen;
        }
        // G2 is the only publication/re-arm authority. Menu ownership and
        // changes are simply additional barrier inputs. In particular a
        // canceled partial chord cannot expose held non-chord mapped actions.
        const bool game=gate_.Begin(connected,observedTransition||menuBoundary||suppressed,newEpoch);
        pendingMenu_=menuRequested&&!game;
        return {game,mappedNeutral&&(!(active_||releaseChord_)||(!back&&!start)),menuRequested,active_};
    }
    // Confirm only a current candidate after both actual controller neutral
    // publications. A failed publication retires the chord, not just its UI.
    bool CompleteNeutral(bool mappedNeutral,bool bothPublished) noexcept {
        const bool show=pendingMenu_&&bothPublished;
        if(pendingMenu_&&!bothPublished){menu_.Reset();armed_=false;}
        pendingMenu_=false;
        gate_.CompleteNeutral(mappedNeutral,bothPublished);
        if(!gate_.Waiting()) {
            releaseChord_=false;
            if(active_&&!armed_) armed_=true;
        }
        return show;
    }
    bool Waiting() const noexcept {return gate_.Waiting();}
private:
    PadRouteInputGate gate_;
    SystemMenuChord menu_;
    bool active_=false,armed_=false,hasOptInStamp_=false,releaseChord_=false,pendingMenu_=false;
    uint64_t version_=0,lastOptInStamp_=0;
};
}
