#include "usb_topology_evidence.h"
#include <cassert>
#include <iostream>
#include <vector>

namespace {
using namespace vrfusion_usb;
constexpr SnapshotId kSnapshot = 7;
constexpr Selection kKinect{kSnapshot, 1, true};
constexpr Selection kPhone{kSnapshot, 2, true};

Node row(Alias id, Role role, Alias parent, SnapshotId snapshot = kSnapshot) {
    return {snapshot, id, role, parent};
}
Relation classify(const std::vector<Node>& fixture, Selection kinect = kKinect,
                  Selection phone = kPhone) {
    return Classify(kinect, phone, [&](Alias alias) -> std::optional<Node> {
        std::optional<Node> found;
        for (const Node& n : fixture) if (n.alias == alias) {
            if (found) return std::nullopt; // ambiguous adapter evidence
            found = n;
        }
        return found;
    });
}
}

int main() {
    using namespace vrfusion_usb;
    const auto k = row(1, Role::PhysicalEndpoint, 10);
    const auto p = row(2, Role::PhysicalEndpoint, 10);
    const auto h = row(10, Role::Hub, 20);
    const auto c = row(20, Role::HostController, 0);
    const std::vector<Node> sameHub{k, p, h, c};
    assert(classify(sameHub) == Relation::SameNearestHub);
    assert(classify({c, h, p, k}, kPhone, kKinect) == Relation::SameNearestHub);
    assert(classify({k, row(2, Role::PhysicalEndpoint, 11), h, row(11, Role::Hub, 20), c})
           == Relation::SharedController);
    // Common upstream hub is not necessarily the nearest hub for both.
    assert(classify({k, row(2, Role::PhysicalEndpoint, 11), row(10, Role::Hub, 12),
                     row(11, Role::Hub, 12), row(12, Role::Hub, 20), c})
           == Relation::SharedController);
    assert(classify({k, row(2, Role::PhysicalEndpoint, 11), h, row(11, Role::Hub, 21),
                     c, row(21, Role::HostController, 0)}) == Relation::DifferentControllers);

    // Selection ambiguity/identity and cross-snapshot mismatch: no lookup.
    auto never = [](Alias) -> std::optional<Node> { assert(false); return std::nullopt; };
    assert(Classify(kKinect, {kSnapshot, 1, true}, never) == Relation::Unknown);
    assert(Classify(kKinect, {kSnapshot, 2, false}, never) == Relation::Unknown);
    assert(Classify(kKinect, {kSnapshot + 1, 2, true}, never) == Relation::Unknown);
    assert(Classify({0, 1, true}, {0, 2, true}, never) == Relation::Unknown);
    assert(Classify(kKinect, {kSnapshot, 0, true}, never) == Relation::Unknown);
    // Missing/stale/malformed/ambiguous roles and incomplete chains fail closed.
    assert(classify({k, p, h}) == Relation::Unknown);
    assert(classify({k, p, row(10, Role::Hub, 20, kSnapshot + 1), c}) == Relation::Unknown);
    assert(classify({k, p, row(10, Role::Unknown, 20), c}) == Relation::Unknown);
    assert(classify({k, p, row(10, Role::PhysicalEndpoint, 20), c}) == Relation::Unknown);
    assert(classify({row(1, Role::Hub, 10), p, h, c}) == Relation::Unknown);
    assert(classify({k, p, h, row(20, Role::HostController, 30)}) == Relation::Unknown);
    assert(classify({row(1, Role::PhysicalEndpoint, 20), p, h, c}) == Relation::Unknown);
    assert(classify({k, p, h, c, h}) == Relation::Unknown);
    assert(classify({k, p, row(10, Role::Hub, 10), c}) == Relation::Unknown);
    assert(classify({k, p, row(10, Role::Hub, 11), row(11, Role::Hub, 10), c}) == Relation::Unknown);
    assert(classify({k, p, row(10, Role::Hub, 0), c}) == Relation::Unknown);
    assert(Classify(kKinect, kPhone, [](Alias a) -> std::optional<Node> {
        return row(a + 1, Role::PhysicalEndpoint, 10);
    }) == Relation::Unknown);

    // The same hub alias with a different parent on the second lookup cannot
    // turn inconsistent evidence into a claim of separate controllers.
    int hubReads = 0;
    assert(Classify(kKinect, kPhone, [&](Alias a) -> std::optional<Node> {
        if (a == 1) return k;
        if (a == 2) return p;
        if (a == 10) return row(10, Role::Hub, ++hubReads == 1 ? 20u : 21u);
        if (a == 20 || a == 21) return row(a, Role::HostController, 0);
        return std::nullopt;
    }) == Relation::Unknown);
    // At most kMaxTraceNodes per endpoint; exact boundary succeeds, one more fails.
    std::vector<Node> deep{k, p};
    constexpr Alias kTerminal = 10 + static_cast<Alias>(kMaxTraceNodes) - 2;
    for (Alias a = 10; a < kTerminal; ++a) deep.push_back(row(a, Role::Hub, a + 1));
    deep.push_back(row(kTerminal, Role::HostController, 0));
    assert(classify(deep) == Relation::SameNearestHub);
    deep.back() = row(kTerminal, Role::Hub, kTerminal + 1);
    deep.push_back(row(kTerminal + 1, Role::HostController, 0));
    assert(classify(deep) == Relation::Unknown);
    std::cout << "USB_TOPOLOGY_EVIDENCE_PASS\n";
}
