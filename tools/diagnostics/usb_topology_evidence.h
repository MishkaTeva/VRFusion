#pragma once
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace vrfusion_usb {

// H6: pure evidence classifier, NOT an enumerator or bandwidth estimator.
// A future adapter must bind the exact selected Kinect/Android USB devices to
// distinct canonical physical endpoint nodes and independently verify each
// hub/host-controller role. Alias integers are opaque within ONE coherent
// snapshot only; no paths, serials, persistent identity, device speed, network
// state, or actual bus capacity are represented or exported by this helper.
using Alias = std::uint32_t;
using SnapshotId = std::uint64_t;
constexpr std::size_t kMaxTraceNodes = 32;

enum class Role : std::uint8_t { Unknown, PhysicalEndpoint, Hub, HostController };
enum class Relation : std::uint8_t { Unknown, SameNearestHub, SharedController, DifferentControllers };

struct Selection {
    SnapshotId snapshot = 0;
    Alias physicalEndpoint = 0;
    bool exactUnique = false;  // adapter-confirmed identity; no guess by name/VID
};

struct Node {
    SnapshotId snapshot = 0;
    Alias alias = 0;
    Role role = Role::Unknown;
    Alias parent = 0; // normalized terminal controller has parent=0
};

namespace detail {
struct Trace {
    std::array<Node, kMaxTraceNodes> nodes{};
    std::size_t count = 0;
    Alias nearestHub = 0;
    Alias controller = 0;
};

// Input must be an adapter-normalized physical USB tree: endpoint -> one or
// more independently identified hubs -> verified host controller. No unknown,
// arbitrary PnP/software ancestor or incomplete trace is promoted to evidence.
// lookup(alias) returns optional<Node>; failure/stale snapshot means unknown.
template <class Lookup>
std::optional<Trace> TraceBranch(Selection selected, Lookup& lookup) {
    Trace result;
    Alias current = selected.physicalEndpoint;
    for (std::size_t i = 0; i < kMaxTraceNodes; ++i) {
        if (current == 0) return std::nullopt;
        for (std::size_t j = 0; j < result.count; ++j)
            if (result.nodes[j].alias == current) return std::nullopt;
        const auto evidence = lookup(current);
        if (!evidence || evidence->snapshot != selected.snapshot || evidence->alias != current)
            return std::nullopt;
        const Node node = *evidence;
        result.nodes[result.count++] = node;
        if (i == 0) {
            if (node.role != Role::PhysicalEndpoint) return std::nullopt;
        } else if (node.role == Role::Hub) {
            if (result.nearestHub == 0) result.nearestHub = node.alias;
        } else if (node.role == Role::HostController) {
            if (result.nearestHub == 0 || node.parent != 0) return std::nullopt;
            result.controller = node.alias;
            return result;
        } else {
            return std::nullopt;
        }
        current = node.parent;
    }
    return std::nullopt;
}
} // namespace detail

// Only a category leaves this function. SameNearestHub means the first
// independently observed hub is the same in both chains (possibly a root hub).
// SharedController means distinct nearest hubs but the same controller. Even
// DifferentControllers does NOT prove independent bandwidth, speed, or ports;
// do not recommend physical relocation from this category alone.
template <class Lookup>
Relation Classify(Selection kinect, Selection phone, Lookup&& lookup) {
    if (!kinect.exactUnique || !phone.exactUnique || kinect.snapshot == 0 ||
        kinect.snapshot != phone.snapshot || kinect.physicalEndpoint == 0 ||
        phone.physicalEndpoint == 0 || kinect.physicalEndpoint == phone.physicalEndpoint)
        return Relation::Unknown;
    const auto left = detail::TraceBranch(kinect, lookup);
    const auto right = detail::TraceBranch(phone, lookup);
    if (!left || !right) return Relation::Unknown;
    // Reject a contradictory lookup within the advertised snapshot. Repeated
    // ancestors must have identical role and parent on BOTH traces.
    for (std::size_t i = 0; i < left->count; ++i) {
        const Node& a = left->nodes[i];
        for (std::size_t j = 0; j < right->count; ++j) {
            const Node& b = right->nodes[j];
            if (a.alias == b.alias && (a.role != b.role || a.parent != b.parent))
                return Relation::Unknown;
        }
    }
    if (left->controller != right->controller) return Relation::DifferentControllers;
    return left->nearestHub == right->nearestHub
        ? Relation::SameNearestHub : Relation::SharedController;
}

} // namespace vrfusion_usb
