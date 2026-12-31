#pragma once

// P4/S5: offline net head-yaw observation, NOT a measurement of cable twist.
// Input is independently confirmed physical-floor yaw, never recentered UI yaw.
// No driver, SteamVR state, haptics, warning threshold, or cable action is wired.
#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion::physical_yaw {
struct Scope {
    std::uint64_t session{}, sensor{}, floor{}, physical_basis{}, pose_epoch{};
    constexpr bool valid() const noexcept {
        return session && sensor && floor && physical_basis && pose_epoch;
    }
    constexpr bool operator==(const Scope& b) const noexcept {
        return session==b.session && sensor==b.sensor && floor==b.floor &&
            physical_basis==b.physical_basis && pose_epoch==b.pose_epoch;
    }
};
struct Sample {
    Scope scope{};
    std::uint64_t observed_ms{};
    double yaw_degrees{}, absolute_error_degrees{};
    bool measured_physical_basis=false, basis_stable=false, drift_bound_valid=false;
    // Producer must independently bound angular travel over the interval;
    // two wrapped endpoints alone cannot prove that no complete lap occurred.
    bool rate_bound_valid=false;
};
struct Observation {
    double net_head_turns{}, absolute_error_turns{};
};

class Preview {
public:
    Preview()=default;
    Preview(const Preview&)=delete;
    Preview& operator=(const Preview&)=delete;
    static constexpr std::uint64_t kMaxGapMs=100, kFreshMs=100, kMaxDurationMs=300000;
    static constexpr double kMaxRateDegreesPerSecond=720., kMaxErrorDegrees=5.;

    // Must be a fresh, explicit confirmation after the user checks the cable,
    // and enabled only for the selected wired profile. Confirmation IDs are
    // one-use increasing values from the same owner; not authentication.
    bool reset(bool wired_opt_in, bool user_confirmed, std::uint64_t confirmation,
               const Sample& seed, std::uint64_t now) noexcept {
        active_=false;
        const bool clock_ok=time(now);
        if (!confirmation || confirmation<=last_confirmation_) return false;
        last_confirmation_=confirmation;
        if (!wired_opt_in || !user_confirmed || !clock_ok || !valid(seed,now)) return false;
        scope_=seed.scope; start_ms_=last_ms_=seed.observed_ms;
        previous_yaw_=seed.yaw_degrees; previous_error_=baseline_error_=seed.absolute_error_degrees;
        accumulated_=0.; active_=true;
        return true;
    }

    // An explicit stop, missing sample, unconfirmed basis, route/epoch change,
    // rollback, or ambiguous gap retires the observation until a fresh reset.
    void stop() noexcept { active_=false; }
    bool observe(bool wired_opt_in, const Sample& sample, std::uint64_t now) noexcept {
        if (!time(now) || !active_ || !wired_opt_in || !valid(sample,now) ||
            !(sample.scope==scope_) || sample.observed_ms<last_ms_ ||
            now-start_ms_>=kMaxDurationMs) return retire();
        if (sample.observed_ms==last_ms_) {
            // A duplicate may be received again, but cannot change the yaw,
            // uncertainty, or freshness of previously accepted evidence.
            return sample.yaw_degrees==previous_yaw_ &&
                sample.absolute_error_degrees==previous_error_ ? true : retire();
        }
        const auto dt=sample.observed_ms-last_ms_;
        if (dt>=kMaxGapMs) return retire();
        const double uncertainty=previous_error_+sample.absolute_error_degrees;
        const double physical_limit=kMaxRateDegreesPerSecond*static_cast<double>(dt)/1000.;
        // The accepted bound must rule out a second possible wrap, even with
        // the worst allowed endpoint errors. Reject rather than guess.
        if (physical_limit+uncertainty>=180.) return retire();
        const double delta=std::remainder(sample.yaw_degrees-previous_yaw_,360.);
        if (!std::isfinite(delta) || std::abs(delta)>physical_limit+uncertainty) return retire();
        accumulated_+=delta;
        if (!std::isfinite(accumulated_)) return retire();
        previous_yaw_=sample.yaw_degrees; previous_error_=sample.absolute_error_degrees;
        last_ms_=sample.observed_ms;
        return true;
    }

    // Called with current owner evidence on every presentation; no cached
    // number after loss. This is net rotation, not distance travelled, cable
    // tension, or proof that it is safe to move.
    std::optional<Observation> read(bool wired_opt_in, const Scope& current,
                                    bool basis_current, std::uint64_t now) noexcept {
        if (!time(now) || !active_ || !wired_opt_in || !basis_current || !(current==scope_) ||
            now<last_ms_ || now-last_ms_>=kFreshMs || now-start_ms_>=kMaxDurationMs) {
            retire(); return std::nullopt;
        }
        return Observation{accumulated_/360.,(baseline_error_+previous_error_)/360.};
    }

private:
    static bool valid(const Sample& s,std::uint64_t now) noexcept {
        return s.scope.valid() && s.observed_ms && now>=s.observed_ms && now-s.observed_ms<kFreshMs &&
            s.measured_physical_basis && s.basis_stable && s.drift_bound_valid && s.rate_bound_valid &&
            std::isfinite(s.yaw_degrees) && s.yaw_degrees>=-180. && s.yaw_degrees<180. &&
            std::isfinite(s.absolute_error_degrees) && s.absolute_error_degrees>=0. &&
            s.absolute_error_degrees<=kMaxErrorDegrees;
    }
    bool time(std::uint64_t now) noexcept {
        if (!now || now<clock_high_water_) return false;
        clock_high_water_=now; return true;
    }
    bool retire() noexcept { active_=false; return false; }
    Scope scope_{};
    std::uint64_t clock_high_water_{}, last_confirmation_{}, start_ms_{}, last_ms_{};
    double previous_yaw_{}, previous_error_{}, baseline_error_{}, accumulated_{};
    bool active_=false;
};
} // namespace vrfusion::physical_yaw
